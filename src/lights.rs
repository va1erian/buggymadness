//! Lamps placed with the world's static geometry: the few that light the scene each frame, and the halos round them.

use macroquad::models::{Mesh, Vertex};
use macroquad::prelude::*;

use crate::mesh::light_flag;

/// A lamp: a street lamp's head, a tunnel's ceiling light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// The middle of the lamp's lit face.
    pub pos: Vec3,
    /// Its colour, `0..1` a channel: how bright it is goes in the gain of
    /// the surface ([`light_flag`]) and the halo.
    pub colour: Vec3,
    /// Whether it comes on at dusk (`SkyPalette::lamps_on`), like a street
    /// lamp, rather than burning all day, like a tunnel's.
    pub switched: bool,
    /// The radius of the halo round it close by, in metres: small where a
    /// ceiling is close over it.
    pub halo: f32,
    /// How much light it throws on what is round it, over its colour.
    pub power: f32,
    /// How far that light reaches, in metres.
    pub reach: f32,
}

/// The most headlights that light the scene at once: the shader's arrays
/// hold this many (`shaders::lighting::beams`), a tier may read fewer.
/// The lamps, which stand still, light it through `lightgrid` instead.
pub const BEAM_SLOTS: usize = 4;

/// How fast a headlight's light falls off with distance squared: a lens
/// throws it far.
const BEAM_FALLOFF: f32 = 0.012;

/// A headlight: light thrown forward in a cone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beam {
    pub pos: Vec3,
    /// Which way it shines, a unit vector.
    pub dir: Vec3,
    /// The cosine of the cone's half angle: lit inside, dark outside.
    pub cone: f32,
    /// Its colour times its power - nothing when it is off.
    pub light: Vec3,
    pub reach: f32,
}

/// Where a car's headlights shine from, in its body's frame: the middle
/// of its nose, the pair as one beam.
const HEADLIGHT_AT: Vec3 = Vec3::new(0.0, 0.55, -2.0);
/// Their colour times their power, at full.
const HEADLIGHT: Vec3 = Vec3::new(5.0, 4.8, 4.3);

/// The headlights of a car at `pos`, turned by `rot`, `on` as far as they
/// are on: aimed a little down the road ahead.
pub fn headlights(pos: Vec3, rot: Quat, on: f32) -> Beam {
    Beam {
        pos: pos + rot * HEADLIGHT_AT,
        dir: (rot * Vec3::new(0.0, -0.1, -1.0)).normalize(),
        cone: 0.86,
        light: HEADLIGHT * on,
        reach: 60.0,
    }
}

/// The headlights lighting the scene this frame, packed for the world
/// shader: each one's position and reach, its colour times its power and
/// how fast that falls off, and its direction and cone.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Beams {
    pub pos: [Vec4; BEAM_SLOTS],
    pub colour: [Vec4; BEAM_SLOTS],
    pub aim: [Vec4; BEAM_SLOTS],
    pub count: usize,
}

impl Beams {
    /// The lit ones of `beams`, as many as there are slots.
    pub fn pack(beams: &[Beam]) -> Self {
        let mut packed = Self::default();
        for beam in beams.iter().filter(|b| b.light.max_element() > 0.001) {
            if packed.count == BEAM_SLOTS {
                break;
            }
            packed.pos[packed.count] = beam.pos.extend(beam.reach);
            packed.colour[packed.count] = beam.light.extend(BEAM_FALLOFF);
            packed.aim[packed.count] = beam.dir.extend(beam.cone);
            packed.count += 1;
        }
        packed
    }
}

/// Halos are drawn out to here, in metres, fading over the last stretch.
const HALO_REACH: f32 = 420.0;
const HALO_FADE: f32 = 140.0;
/// How much a halo's radius grows a metre further off, so a distant lamp is
/// still a few pixels of light.
const HALO_GROWTH: f32 = 0.004;
/// How bright a halo's centre is over its lamp's colour, and how opaque.
const HALO_GAIN: f32 = 1.0;
const HALO_ALPHA: f32 = 0.45;
/// Segments round a halo's rim.
const HALO_SIDES: usize = 10;

/// Soft discs of light facing the camera, one round each lamp near enough
/// and lit: the glow a lamp throws in the air round it, which the bloom
/// would give on a desktop and nothing gives on a handheld, where there is
/// none. `right` and `up` are the camera's basis; `lamps_on` how far the
/// switched lamps have come on; `boost` scales each halo's size and
/// strength, more than one where there is no bloom to spread it further.
/// `None` when there is nothing to draw.
pub fn halos(
    lights: &[Light],
    eye: Vec3,
    forward: Vec3,
    (right, up): (Vec3, Vec3),
    lamps_on: f32,
    boost: f32,
) -> Option<Mesh> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let flag = light_flag(HALO_GAIN, false);
    // Far to near: a halo writes depth even where it has faded out, which
    // would hide one further off drawn after it.
    let mut order: Vec<(f32, &Light)> = lights
        .iter()
        .map(|l| (l.pos.distance(eye), l))
        .filter(|(d, _)| *d < HALO_REACH)
        .collect();
    order.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    for (distance, light) in order {
        let to = light.pos - eye;
        let on = if light.switched { lamps_on } else { 1.0 };
        let fade = ((HALO_REACH - distance) / HALO_FADE).clamp(0.0, 1.0);
        if on * fade <= 0.01 || to.dot(forward) < 0.0 || vertices.len() + 2 * HALO_SIDES >= 60_000 {
            continue;
        }
        // Pulled towards the eye, so the lamp's own head does not cut it.
        let centre = light.pos - to / distance.max(0.01) * 0.6;
        let radius = (light.halo + distance * HALO_GROWTH) * boost;
        let first = vertices.len() as u16;
        // Deeper than the lamp's own face: the air glows in the saturated
        // heart of its colour, not in tone-mapped white.
        let tint = light.colour * light.colour;
        let vertex = |p: Vec3, alpha: f32| {
            let colour = Color::new(tint.x, tint.y, tint.z, alpha);
            let mut v = Vertex::new(p.x, p.y, p.z, 1.0, 1.0, colour);
            v.normal = Vec4::new(0.0, 1.0, 0.0, flag);
            v
        };
        // A bright core a quarter of the way out, then a faint skirt to
        // nothing at the rim: light falls off steeply away from a source.
        let alpha = (HALO_ALPHA * boost).min(1.0) * on * fade;
        vertices.push(vertex(centre, alpha));
        for (reach, a) in [(0.25, alpha * 0.4), (1.0, 0.0)] {
            for k in 0..HALO_SIDES {
                let angle = k as f32 / HALO_SIDES as f32 * std::f32::consts::TAU;
                let rim = centre + (right * angle.cos() + up * angle.sin()) * radius * reach;
                vertices.push(vertex(rim, a));
            }
        }
        let sides = HALO_SIDES as u16;
        for k in 0..sides {
            let next = (k + 1) % sides;
            let (inner, outer) = (first + 1, first + 1 + sides);
            indices.extend_from_slice(&[first, inner + k, inner + next]);
            indices.extend_from_slice(&[inner + k, outer + k, outer + next]);
            indices.extend_from_slice(&[inner + k, outer + next, inner + next]);
        }
    }
    (!indices.is_empty()).then_some(Mesh {
        vertices,
        indices,
        texture: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lamp(z: f32, switched: bool) -> Light {
        Light {
            pos: Vec3::new(0.0, 5.0, z),
            colour: Vec3::ONE,
            switched,
            halo: 1.0,
            power: 1.0,
            reach: 10.0,
        }
    }

    fn halo_count(lights: &[Light], lamps_on: f32) -> usize {
        halos(
            lights,
            Vec3::ZERO,
            Vec3::Z,
            (Vec3::X, Vec3::Y),
            lamps_on,
            1.0,
        )
        .map_or(0, |m| m.vertices.len() / (2 * HALO_SIDES + 1))
    }

    #[test]
    fn only_lit_lamps_ahead_and_in_reach_get_a_halo() {
        let lights = [
            lamp(30.0, false),
            lamp(30.0, true),
            lamp(-30.0, false),
            lamp(HALO_REACH + 10.0, false),
        ];
        assert_eq!(halo_count(&lights, 0.0), 1, "by day only the tunnel's");
        assert_eq!(halo_count(&lights, 1.0), 2, "at night the street's too");
    }

    #[test]
    fn only_lit_headlights_take_a_slot() {
        let beam = |on: f32| Beam {
            pos: Vec3::Y,
            dir: Vec3::Z,
            cone: 0.8,
            light: Vec3::ONE * on,
            reach: 40.0,
        };
        let packed = Beams::pack(&[beam(0.0), beam(1.0), beam(1.0)]);
        assert_eq!(packed.count, 2);
        assert_eq!(packed.aim[0], Vec4::new(0.0, 0.0, 1.0, 0.8));
        let crowd = vec![beam(1.0); BEAM_SLOTS + 3];
        assert_eq!(Beams::pack(&crowd).count, BEAM_SLOTS);
    }

    #[test]
    fn a_halo_fades_out_from_its_centre() {
        let mesh = halos(
            &[lamp(20.0, false)],
            Vec3::ZERO,
            Vec3::Z,
            (Vec3::X, Vec3::Y),
            0.0,
            1.0,
        )
        .expect("a halo");
        assert!(mesh.vertices[0].color[3] > 0);
        let rim = &mesh.vertices[1 + HALO_SIDES..];
        assert!(rim.iter().all(|v| v.color[3] == 0));
        assert!(mesh.vertices.iter().all(|v| v.normal.w > 1.0));
    }
}
