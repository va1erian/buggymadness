//! A rock bore or a cave: its rock surface, meshed from its density field
//! (see [`crate::world::caves`]), and the lamps or crystals that light it.
//!
//! The light is baked into the rock: each vertex carries how much lamp or
//! crystal light reaches it, as a part-emissive colour (the world shader
//! mixes `normal.w` of a vertex's own colour over its lit one), and almost
//! no sky and no sun - daylight comes no further than the lined stub behind
//! each portal. The same lights go to the light grid ([`crate::lightgrid`])
//! too, which lights what the bake cannot: the road and the cars on it.
//!
//! The rock is textured in the world shader with miniscent's rock (see
//! `shaders::cave`), which it asks for with a sun visibility of
//! [`CAVE_ROCK`]: it would be `0` anyway.

use macroquad::models::Vertex;

use super::*;
use crate::noise::Rng;
use crate::world::caves::{Bore, Fitting};
use crate::world::structures::Structure;

mod fittings;
mod nets;
#[cfg(test)]
mod tests;

/// Sky a cave's rock still sees, deep inside and at the stubs: next to none
/// deep in, so rock no lamp reaches is barely there.
const SKY_DEEP: f32 = 0.015;
const SKY_STUB: f32 = 0.4;
/// The sun visibility that marks a vertex as cave rock for the world shader,
/// which reads it as none.
const CAVE_ROCK: f32 = -1.0;
/// Most of a vertex's colour the baked light may take over.
const MOST_GLOW: f32 = 0.7;
/// A fitting's light in the light grid: as bright as a tunnel lamp's, and
/// carrying this many times its baked reach, which is only to half.
const GRID_POWER: f32 = 3.0;
const GRID_REACH: f32 = 2.0;

const ROCK: Vec3 = Vec3::new(0.42, 0.39, 0.35);
const FLOOR: Vec3 = Vec3::new(0.33, 0.30, 0.26);

/// How many times its half-light reach a baked light is gone by entirely:
/// pools of light with dark between, rather than every lamp in the cave
/// adding up to a glow over all of it.
const BAKE_CUTOFF: f32 = 2.5;

/// One light baked into the rock: where, what colour, and how far it
/// carries before it has fallen to half, in metres.
#[derive(Clone, Copy)]
struct Lamp {
    at: Vec3,
    colour: Vec3,
    reach: f32,
}

pub(super) fn build(batch: &mut Batcher, tunnel: &Structure) {
    let Some(bore) = &tunnel.cave else { return };
    let mut rng = Rng::new(bore.seed ^ 0xC1A5);
    let hue = fittings::crystal_hue(bore.seed);
    let mut lamps = Vec::new();
    // The fittings first, so the rock knows what lights it.
    for fixture in &bore.fixtures {
        let at = bore.frames.world(fixture.at.x, fixture.at.y, fixture.at.z);
        let builder = batch.next(at);
        lamps.extend(fittings::build(builder, bore, fixture, hue, &mut rng));
    }
    for lamp in &lamps {
        batch.light(crate::lights::Light {
            pos: lamp.at,
            colour: lamp.colour,
            switched: false,
            halo: 0.4,
            power: GRID_POWER,
            reach: lamp.reach * GRID_REACH,
        });
    }
    let samples = nets::Samples::new(bore);
    let mut first = 0;
    while first + 1 < samples.n[0] {
        let (points, quads) = nets::slab(&samples, first);
        if !quads.is_empty() {
            let centre = points.iter().copied().sum::<Vec3>() / points.len().max(1) as f32;
            let builder = batch.next(bore.frames.world(centre.x, centre.y, centre.z));
            rock(builder, bore, &lamps, &points, &quads);
        }
        first += 10;
    }
}

/// The triangles and meshes `build` makes of `tunnel`'s rock and fittings,
/// for `--structure-stats`.
pub(crate) fn budget(tunnel: &Structure) -> (usize, usize) {
    let mut batch = Batcher::new();
    build(&mut batch, tunnel);
    batch.flush();
    batch.triangles()
}

/// Adds one slab of the net to `builder`, lit by `lamps`.
fn rock(
    builder: &mut MeshBuilder,
    bore: &Bore,
    lamps: &[Lamp],
    points: &[Vec3],
    quads: &[[usize; 4]],
) {
    let base = builder.vertices.len();
    let mut normals = Vec::with_capacity(points.len());
    for &p in points {
        let grad = bore.gradient(p.x, p.y, p.z);
        let normal = (-bore.frames.direction(p.x, grad)).normalize_or(Vec3::Y);
        normals.push(normal);
        let world = bore.frames.world(p.x, p.y, p.z);
        let grain = crate::world::caves::noise(p * 0.35, bore.seed ^ 0x51);
        let albedo = ROCK.lerp(FLOOR, smoothstep(0.55, 0.85, normal.y)) * (0.78 + 0.44 * grain);
        let light = lamps.iter().fold(Vec3::ZERO, |sum, lamp| {
            let to = lamp.at - world;
            let d = to.length().max(0.1);
            let facing = (to / d).dot(normal).max(0.0) * 0.8 + 0.2;
            let gone = 1.0 - smoothstep(lamp.reach, lamp.reach * BAKE_CUTOFF, d);
            sum + lamp.colour * facing * gone / (1.0 + (d / lamp.reach).powi(2))
        });
        // Compressed, so a wall a dozen lights reach is lit, not blown out,
        // and squared, so what little reaches far off falls away to dark.
        let strength = light.max_element();
        let glow = (1.0 - (-0.55 * strength).exp()).powi(2) * MOST_GLOW;
        let tint = light / strength.max(1e-3);
        let colour = albedo * tint * 1.7;
        let sky = SKY_DEEP + (SKY_STUB - SKY_DEEP) * (1.0 - bore.inside(p.x));
        let mut vertex = Vertex::new(
            world.x,
            world.y,
            world.z,
            sky,
            CAVE_ROCK,
            Color::new(colour.x.min(1.0), colour.y.min(1.0), colour.z.min(1.0), 1.0),
        );
        vertex.normal = normal.extend(glow);
        builder.vertices.push(vertex);
    }
    for q in quads {
        let corners = q.map(|v| builder.vertices[base + v].position);
        let open: Vec3 = q.iter().map(|&v| normals[v]).sum();
        let q = if nets::orient(corners, open) {
            *q
        } else {
            [q[0], q[3], q[2], q[1]]
        };
        let i = q.map(|v| (base + v) as u16);
        builder
            .indices
            .extend_from_slice(&[i[0], i[1], i[2], i[0], i[2], i[3]]);
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
