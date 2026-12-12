//! What lights a rock bore or a cave: lamp posts along the road,
//! floodlights on a chamber's walls, or glowing crystal clusters.

use super::*;
use crate::world::caves::Fixture;

/// Height of a lamp post's arm over the road, and how far it reaches out
/// over the road, in metres.
const POST_HEIGHT: f32 = 5.6;
const ARM: f32 = 1.8;
const LAMP: Vec3 = Vec3::new(1.0, 0.86, 0.62);
const FLOOD: Vec3 = Vec3::new(1.0, 0.93, 0.78);

/// The colour a cave's crystals glow, from its seed.
pub(super) fn crystal_hue(seed: u64) -> Vec3 {
    const HUES: [Vec3; 4] = [
        Vec3::new(0.35, 0.90, 1.0),
        Vec3::new(0.78, 0.48, 1.0),
        Vec3::new(0.45, 1.0, 0.62),
        Vec3::new(1.0, 0.72, 0.32),
    ];
    HUES[(seed >> 17) as usize % HUES.len()]
}

/// Adds `fixture` to `builder`, and returns the light it sheds.
pub(super) fn build(
    builder: &mut MeshBuilder,
    bore: &Bore,
    fixture: &Fixture,
    hue: Vec3,
    rng: &mut Rng,
) -> Option<Lamp> {
    let frames = &bore.frames;
    let (s, l) = (fixture.at.x, fixture.at.y);
    match fixture.fitting {
        Fitting::Post => {
            let side = l.signum();
            let foot = frames.world(s, l, -0.3);
            let top = frames.world(s, l, POST_HEIGHT);
            let head = frames.world(s, l - side * ARM, POST_HEIGHT - 0.15);
            let along = frames.at(s).tangent;
            builder.with_light(SKY_DEEP, 0.0, |builder| {
                oriented_box(
                    builder,
                    (foot + top) * 0.5,
                    along,
                    Vec3::new(0.1, (top.y - foot.y) * 0.5, 0.1),
                    STEEL,
                );
                oriented_box(
                    builder,
                    (top + head) * 0.5 + Vec3::Y * 0.1,
                    along,
                    Vec3::new(ARM * 0.5, 0.06, 0.08),
                    STEEL,
                );
            });
            builder.glowing(|builder| {
                oriented_box(builder, head, along, Vec3::new(0.35, 0.07, 0.6), LAMP);
            });
            Some(Lamp {
                at: head - Vec3::Y * 0.5,
                colour: LAMP * 1.1,
                reach: 6.0,
            })
        }
        Fitting::Flood => {
            let at = frames.world(s, l, fixture.at.z);
            let facing = frames.direction(s, fixture.facing).normalize_or(Vec3::Y);
            let spin = Quat::from_rotation_arc(Vec3::Z, facing);
            builder.with_light(SKY_DEEP, 0.0, |builder| {
                builder.box_at(at, spin, Vec3::ZERO, Vec3::new(0.45, 0.3, 0.25), STEEL, 1.0);
            });
            builder.glowing(|builder| {
                builder.box_at(
                    at,
                    spin,
                    Vec3::new(0.0, 0.0, 0.27),
                    Vec3::new(0.38, 0.23, 0.03),
                    FLOOD,
                    1.0,
                );
            });
            Some(Lamp {
                at: at + facing * 1.5,
                colour: FLOOD * 1.2,
                reach: 9.0,
            })
        }
        Fitting::Crystals => {
            let at = frames.world(s, l, fixture.at.z);
            let facing = frames.direction(s, fixture.facing).normalize_or(Vec3::Y);
            let count = 4 + (rng.next_f32() * 4.0) as usize;
            let size = fixture.size;
            builder.glowing(|builder| {
                for k in 0..count {
                    let tilt = Vec3::new(
                        rng.range(-0.6, 0.6),
                        rng.range(-0.6, 0.6),
                        rng.range(-0.6, 0.6),
                    );
                    let dir = (facing + tilt).normalize_or(facing);
                    let length = rng.range(0.5, 2.0) * size * if k == 0 { 1.4 } else { 1.0 };
                    let thick = rng.range(0.08, 0.22) * size.sqrt();
                    let spin = Quat::from_rotation_arc(Vec3::Y, dir)
                        * Quat::from_rotation_y(rng.range(0.0, 1.5));
                    let root = at + tilt * 0.4 - facing * 0.2;
                    let shade = rng.range(0.75, 1.0);
                    builder.box_at(
                        root,
                        spin,
                        Vec3::new(0.0, length * 0.5, 0.0),
                        Vec3::new(thick, length * 0.5, thick),
                        hue * shade,
                        1.0,
                    );
                }
            });
            Some(Lamp {
                at: at + facing * 1.2,
                colour: hue * (0.9 + 0.5 * size),
                reach: 4.5,
            })
        }
    }
}
