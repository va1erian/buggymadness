//! Lamps placed with the world's static geometry, and the halos drawn round them.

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
    for light in lights {
        let to = light.pos - eye;
        let distance = to.length();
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
