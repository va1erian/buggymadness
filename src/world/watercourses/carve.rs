//! Carving each river's bed and banks into the coarse height residual.

use super::*;

/// How far past a river's edge its banks are shaped, in metres.
const BANK: f32 = 7.0;
/// Width of the bank held at full weight past the water's edge, in metres:
/// enough to keep the ground over the water there whatever lay under it.
const BANK_HELD: f32 = 1.5;
/// Height of the bank's top over the water at the water's edge, and how
/// steeply it rises from there, in metres and metres per metre.
const BANK_LIP: f32 = 0.3;
const BANK_SLOPE: f32 = 0.35;

/// What one river wants the ground at a grid node to be, and how much.
#[derive(Clone, Copy)]
struct Want {
    weight: f32,
    height: f32,
}

/// Carves every river into `field`'s height residual: across the water a
/// rounded bed down to the river's depth at its middle, past its edge a bank
/// rising from just over the water and fading back into the ground. Each
/// river sets the ground outright (a channel through a pit gets levees, one
/// through a rise a cutting), so the water always has banks to sit between.
/// Where two rivers want the same node - at a confluence - the stronger
/// claim wins and then the lower one, whatever order they come in.
///
/// `ground` is the full terrain height of a field.
pub(super) fn carve(
    field: &mut WorldField,
    rivers: &[River],
    ground: &dyn Fn(&WorldField, Vec2) -> f32,
) {
    let grid = field.height_residual();
    let resolution = grid.resolution();
    let spacing = grid.spacing();
    let (x0, z0) = grid.world_pos(0, 0);
    let origin = Vec2::new(x0, z0);
    let mut wants: Vec<Option<Want>> = vec![None; resolution * resolution];
    for river in rivers {
        for pair in river.points.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let reach = a.half_width.max(b.half_width) + BANK;
            let lo = a.pos.min(b.pos) - Vec2::splat(reach);
            let hi = a.pos.max(b.pos) + Vec2::splat(reach);
            let index = |v: f32, o: f32| ((v - o) / spacing).clamp(0.0, (resolution - 1) as f32);
            let (x0, x1) = (
                index(lo.x, origin.x).floor() as usize,
                index(hi.x, origin.x).ceil() as usize,
            );
            let (z0, z1) = (
                index(lo.y, origin.y).floor() as usize,
                index(hi.y, origin.y).ceil() as usize,
            );
            let d = b.pos - a.pos;
            let len2 = d.length_squared().max(1e-6);
            for iz in z0..=z1 {
                for ix in x0..=x1 {
                    let p = origin + Vec2::new(ix as f32 * spacing, iz as f32 * spacing);
                    let t = ((p - a.pos).dot(d) / len2).clamp(0.0, 1.0);
                    let off = p.distance(a.pos + d * t);
                    let half_width = a.half_width + (b.half_width - a.half_width) * t;
                    let surface = a.surface + (b.surface - a.surface) * t;
                    let depth = a.depth + (b.depth - a.depth) * t;
                    let Some(want) = shape(off, half_width, surface, depth) else {
                        continue;
                    };
                    let slot = &mut wants[iz * resolution + ix];
                    let better = slot.is_none_or(|w| {
                        want.weight > w.weight
                            || (want.weight == w.weight && want.height < w.height)
                    });
                    if better {
                        *slot = Some(want);
                    }
                }
            }
        }
    }
    // Every change is worked out against the ground before any of it is
    // carved, then written.
    let mut changes = Vec::new();
    for iz in 0..resolution {
        for ix in 0..resolution {
            let Some(want) = wants[iz * resolution + ix] else {
                continue;
            };
            let p = origin + Vec2::new(ix as f32 * spacing, iz as f32 * spacing);
            changes.push((ix, iz, (want.height - ground(field, p)) * want.weight));
        }
    }
    let residual = field.height_residual_mut();
    for (ix, iz, delta) in changes {
        let cm = residual.get_at(ix, iz) as f32 + delta * 100.0;
        residual.set_at(
            ix,
            iz,
            cm.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16,
        );
    }
}

/// The ground a river of `half_width` with its surface at `surface` and
/// `depth` of water at its middle wants `off` metres from its centreline.
fn shape(off: f32, half_width: f32, surface: f32, depth: f32) -> Option<Want> {
    if off < half_width {
        let across = off / half_width;
        return Some(Want {
            weight: 1.0,
            height: surface - depth * (1.0 - across * across),
        });
    }
    let past = off - half_width;
    if past >= BANK {
        return None;
    }
    let fade = ((past - BANK_HELD) / (BANK - BANK_HELD)).clamp(0.0, 1.0);
    Some(Want {
        weight: 1.0 - fade * fade * (3.0 - 2.0 * fade),
        height: surface + BANK_LIP + past * BANK_SLOPE,
    })
}
