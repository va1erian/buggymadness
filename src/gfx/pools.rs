//! The caves' underground pools, drawn as still water by the rivers' shader
//! with its underground flag set, so they take no sky and no sun.

use super::*;
use crate::world::caves::Bore;

/// Spacing of a pool's grid, along and across, in metres.
const STEP: f32 = 1.5;
/// What the shader reads as the pool's current, in metres a second: next to
/// nothing (it runs its clock slow underground, too).
const DRIFT: f32 = 0.12;
/// Metres of pool per second of the shader's travel time - its ripples'
/// own scale, so they come out about a metre across.
const SCALE: f32 = 1.6;

/// One mesh per cave pool along `terrain`'s circuit.
pub(super) fn meshes(terrain: &Terrain) -> Vec<Mesh> {
    terrain
        .structures()
        .tunnels()
        .filter_map(|t| t.cave.as_deref())
        .filter_map(pool)
        .collect()
}

/// A grid over `bore`'s pool's basin at its water's level. Every vertex
/// carries the basin's floor under it, so the shader stops the water where
/// the floor comes up through it.
fn pool(bore: &Bore) -> Option<Mesh> {
    let pool = bore.pool?;
    let (na, nb) = (
        (2.2 * pool.half.x / STEP).ceil() as usize,
        (2.2 * pool.half.y / STEP).ceil() as usize,
    );
    let mut vertices = Vec::with_capacity((na + 1) * (nb + 1));
    for i in 0..=na {
        for j in 0..=nb {
            let s = pool.s + pool.half.x * 1.1 * (2.0 * i as f32 / na as f32 - 1.0);
            let l = pool.l + pool.half.y * 1.1 * (2.0 * j as f32 / nb as f32 - 1.0);
            let p = bore.frames.world(s, l, pool.level);
            let bed = bore.frames.world(s, l, bore.floor(s, l)).y;
            let flow = bore.frames.at(s).tangent;
            let state = Color::new(DRIFT / 5.0, 0.0, (pool.half.y / 20.0).min(1.0), 1.0);
            let mut vertex = Vertex::new(p.x, p.y, p.z, s / SCALE, l - pool.l, state);
            // `normal.y` is the rivers' shader's underground flag.
            vertex.normal = Vec4::new(flow.x, 1.0, flow.y, bed);
            vertices.push(vertex);
        }
    }
    let mut indices = Vec::with_capacity(na * nb * 6);
    let row = (nb + 1) as u16;
    for i in 0..na as u16 {
        for j in 0..nb as u16 {
            let (a, b) = (i * row + j, i * row + j + 1);
            let (c, d) = (a + row, b + row);
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    Some(Mesh {
        vertices,
        indices,
        texture: None,
    })
}
