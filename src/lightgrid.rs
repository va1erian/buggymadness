//! Every lamp near the camera sorted into a grid of cells, packed into a texture the world shader reads.
//!
//! A pixel is lit only by the lamps listed in its own cell - every lamp
//! whose reach touches the cell - so however many lamps the world holds, a
//! pixel pays for a few, and none of them is left out for being further
//! than another: there is no ranking to pop in and out of. This is forward
//! shading clustered in world space, on the ground plane, which a GLES2
//! handheld can afford where a deferred renderer's extra targets and
//! passes are not.
//!
//! The texture is `CELLS * 2` texels wide and `CELLS * slots` high: cell
//! `(x, z)`'s `k`-th lamp is the texel pair at `(2x, z * slots + k)`.
//!
//! - The first holds the lamp's position: `r` and `g` its offset across
//!   and along from the cell's centre (`±OFFSET_RANGE`), `b` and `a` its
//!   height as sixteen bits from `HEIGHT_BASE` over `HEIGHT_RANGE`.
//! - The second holds its light: `rgb` the square root of its colour times
//!   its power over `POWER_RANGE`, and `a` its reach over `REACH_RANGE`
//!   in seven bits, plus 128 for a lamp that comes on at dusk.
//!
//! A cell's lamps come first and an empty slot (`a` of zero) ends them.
//! See `shaders::lighting::lamp_grid` for the decoding.

use macroquad::prelude::*;

use crate::lights::Light;

/// Cells across the grid, each way.
pub const CELLS: usize = 160;
/// A cell's side, in metres: the grid covers `CELLS * CELL` around its centre.
pub const CELL: f32 = 6.0;
/// The furthest a lamp may sit from a cell's centre, across or along.
pub const OFFSET_RANGE: f32 = 32.0;
/// The heights a lamp may stand at: `HEIGHT_BASE` and the `HEIGHT_RANGE` above.
pub const HEIGHT_BASE: f32 = -1024.0;
pub const HEIGHT_RANGE: f32 = 4096.0;
/// The brightest colour-times-power a lamp may throw.
pub const POWER_RANGE: f32 = 16.0;
/// The longest reach a lamp may have, in metres.
pub const REACH_RANGE: f32 = 30.0;
/// How fast a lamp's light falls off with distance squared - the shader's.
pub const FALLOFF: f32 = 0.08;
/// How far the camera may get from the grid's centre before it is built
/// again round it, in metres. The build takes a few frames on another
/// thread, through which the camera goes on: so this leaves the grid
/// reaching past [`FADE_TO`] all the while, 400 m at 300 km/h.
pub const RECENTRE: f32 = 80.0;
/// The lamps' light fades out between these distances from the camera:
/// inside what the grid covers wherever the camera is, so the grid being
/// rebuilt round it changes nothing that can be seen.
pub const FADE_FROM: f32 = 330.0;
pub const FADE_TO: f32 = 380.0;

/// The grid's texels for the lamps round `centre` (snapped to a cell),
/// `slots` a cell. Where more lamps reach a cell than it has slots, the
/// ones that light it least are left out - those at the edge of their
/// reach, whose light there is all but gone.
pub struct Grid {
    /// The world `x, z` of the grid's first cell's corner.
    pub origin: Vec2,
    /// RGBA, row by row.
    pub texels: Vec<u8>,
}

impl Grid {
    pub fn width() -> usize {
        CELLS * 2
    }

    pub fn height(slots: usize) -> usize {
        CELLS * slots
    }

    /// The corner of the grid centred, to the nearest cell, on `centre`.
    pub fn origin_for(centre: Vec2) -> Vec2 {
        let half = CELLS as f32 * CELL * 0.5;
        ((centre - Vec2::splat(half)) / CELL).floor() * CELL
    }

    pub fn build(lights: &[Light], centre: Vec2, slots: usize) -> Self {
        let origin = Self::origin_for(centre);
        // Each cell's lamps, with how much each lights it at most.
        let mut cells: Vec<Vec<(f32, &Light)>> = vec![Vec::new(); CELLS * CELLS];
        for light in lights {
            let reach = light.reach.min(REACH_RANGE);
            let strength = (light.colour * light.power).max_element();
            if reach <= 0.0 || strength <= 0.0 {
                continue;
            }
            let at = Vec2::new(light.pos.x, light.pos.z) - origin;
            let lo = ((at - Vec2::splat(reach)) / CELL).floor().max(Vec2::ZERO);
            let hi = ((at + Vec2::splat(reach)) / CELL)
                .floor()
                .min(Vec2::splat(CELLS as f32 - 1.0));
            for z in lo.y as usize..=hi.y as usize {
                for x in lo.x as usize..=hi.x as usize {
                    let corner = Vec2::new(x as f32, z as f32) * CELL;
                    let nearest = at.clamp(corner, corner + Vec2::splat(CELL));
                    let d2 = nearest.distance_squared(at);
                    let edge = (1.0 - d2 / (reach * reach)).max(0.0);
                    let centre = corner + Vec2::splat(CELL * 0.5);
                    if edge <= 0.0 || (at - centre).abs().max_element() >= OFFSET_RANGE {
                        continue;
                    }
                    let light_there = strength * edge * edge / (1.0 + d2 * FALLOFF);
                    cells[z * CELLS + x].push((light_there, light));
                }
            }
        }
        let mut texels = vec![0; Self::width() * Self::height(slots) * 4];
        for (index, cell) in cells.iter_mut().enumerate() {
            if cell.is_empty() {
                continue;
            }
            cell.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
            let (x, z) = (index % CELLS, index / CELLS);
            let centre = origin + (Vec2::new(x as f32, z as f32) + 0.5) * CELL;
            for (k, (_, light)) in cell.iter().take(slots).enumerate() {
                let row = z * slots + k;
                let at = (row * Self::width() + 2 * x) * 4;
                texels[at..at + 8].copy_from_slice(&encode(light, centre));
            }
        }
        Self { origin, texels }
    }
}

/// A unit value as a byte, rounded.
fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The texel pair for `light`, in the cell centred on `centre`.
fn encode(light: &Light, centre: Vec2) -> [u8; 8] {
    let offset = (Vec2::new(light.pos.x, light.pos.z) - centre) / (2.0 * OFFSET_RANGE) + 0.5;
    let height = ((light.pos.y - HEIGHT_BASE) / HEIGHT_RANGE).clamp(0.0, 1.0);
    let height = (height * 65535.0).round() as u16;
    let light_rgb = (light.colour * light.power / POWER_RANGE).max(Vec3::ZERO);
    let light_rgb = Vec3::new(light_rgb.x.sqrt(), light_rgb.y.sqrt(), light_rgb.z.sqrt());
    let reach = ((light.reach / REACH_RANGE).clamp(0.0, 1.0) * 127.0)
        .round()
        .max(1.0) as u8;
    [
        byte(offset.x),
        byte(offset.y),
        (height >> 8) as u8,
        (height & 0xff) as u8,
        byte(light_rgb.x),
        byte(light_rgb.y),
        byte(light_rgb.z),
        reach + if light.switched { 128 } else { 0 },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lamp(x: f32, z: f32) -> Light {
        Light {
            pos: Vec3::new(x, 7.5, z),
            colour: Vec3::new(1.0, 0.86, 0.55),
            switched: true,
            halo: 1.0,
            power: 6.0,
            reach: 22.0,
        }
    }

    /// The lamps listed in the cell holding world point `p`, decoded.
    fn lamps_at(grid: &Grid, slots: usize, p: Vec2) -> Vec<(Vec3, f32, bool)> {
        let c = ((p - grid.origin) / CELL).floor();
        let (x, z) = (c.x as usize, c.y as usize);
        let centre = grid.origin + (c + 0.5) * CELL;
        (0..slots)
            .map(|k| {
                let at = ((z * slots + k) * Grid::width() + 2 * x) * 4;
                &grid.texels[at..at + 8]
            })
            .take_while(|t| t[7] != 0)
            .map(|t| {
                let unit = |b: u8| b as f32 / 255.0;
                let height = ((t[2] as u16) << 8 | t[3] as u16) as f32 / 65535.0;
                let pos = Vec3::new(
                    centre.x + (unit(t[0]) - 0.5) * 2.0 * OFFSET_RANGE,
                    HEIGHT_BASE + height * HEIGHT_RANGE,
                    centre.y + (unit(t[1]) - 0.5) * 2.0 * OFFSET_RANGE,
                );
                let reach = (t[7] & 127) as f32 / 127.0 * REACH_RANGE;
                (pos, reach, t[7] >= 128)
            })
            .collect()
    }

    #[test]
    fn a_lamp_is_listed_where_it_reaches_and_decodes_back() {
        let grid = Grid::build(&[lamp(10.0, 20.0)], Vec2::ZERO, 4);
        let near = lamps_at(&grid, 4, Vec2::new(12.0, 25.0));
        assert_eq!(near.len(), 1);
        let (pos, reach, switched) = near[0];
        assert!(pos.distance(Vec3::new(10.0, 7.5, 20.0)) < 0.2, "{pos}");
        assert!((reach - 22.0).abs() < 0.3);
        assert!(switched);
        assert!(
            lamps_at(&grid, 4, Vec2::new(10.0, 60.0)).is_empty(),
            "out of reach"
        );
    }

    #[test]
    fn every_lamp_of_a_long_street_lights_its_own_stretch() {
        // A lamp every 25 m for 400 m: all of them, not the nearest few.
        let street: Vec<Light> = (0..17)
            .map(|k| lamp(k as f32 * 25.0 - 200.0, 4.0))
            .collect();
        let grid = Grid::build(&street, Vec2::ZERO, 4);
        for light in &street {
            let under = lamps_at(&grid, 4, Vec2::new(light.pos.x, light.pos.z));
            let listed = under.iter().any(|(p, _, _)| p.distance(light.pos) < 0.2);
            assert!(
                listed,
                "the lamp at {} lights the street under it",
                light.pos.x
            );
        }
    }

    #[test]
    fn a_crowded_cell_keeps_the_lamps_that_light_it_most() {
        let crowd: Vec<Light> = (0..10).map(|k| lamp(1.0 + k as f32 * 2.0, 1.0)).collect();
        let grid = Grid::build(&crowd, Vec2::ZERO, 3);
        let kept = lamps_at(&grid, 3, Vec2::new(1.0, 1.0));
        assert_eq!(kept.len(), 3);
        assert!(
            kept.iter().all(|(p, _, _)| p.x < 8.0),
            "the nearest: {kept:?}"
        );
    }
}
