//! The circuit's civil works as meshes: tunnel linings and portals, bridge
//! decks, parapets, piers and abutments, the faces of a jump's ramps, and
//! the barriers, signs and cones closing its side roads.
//!
//! Where each one is, and what of it is solid, is decided during world
//! generation by [`crate::world::structures`]; this only draws it. The
//! meshes are batched with the towns' (see [`crate::townscape`]), so they are
//! culled, shadowed and reflected the same way - every surface here is a
//! plain lit one, with no facade code.

use macroquad::prelude::*;

use crate::mesh::MeshBuilder;
use crate::terrain::Terrain;
use crate::townscape::Batcher;
use crate::world::road_geometry::CrossSection;

mod bridge;
mod cave;
mod closure;
mod jump;
#[cfg(test)]
mod tests;
mod tunnel;

pub(crate) use cave::budget as cave_budget;

const CONCRETE: Vec3 = Vec3::new(0.60, 0.58, 0.55);
const STONE: Vec3 = Vec3::new(0.52, 0.49, 0.44);
const STEEL: Vec3 = Vec3::new(0.22, 0.24, 0.26);
const SIGN_RED: Vec3 = Vec3::new(0.80, 0.06, 0.05);
const SIGN_WHITE: Vec3 = Vec3::new(0.94, 0.94, 0.92);
const AMBER: Vec3 = Vec3::new(1.0, 0.62, 0.12);

/// Adds every tunnel, bridge and fork closure along `terrain`'s circuit to
/// `batch`.
pub(crate) fn build(batch: &mut Batcher, terrain: &Terrain) {
    let structures = terrain.structures();
    for structure in &structures.list {
        if structure.is_underpass() {
            // Its deck and piers are its overpass's.
            continue;
        }
        if structure.is_tunnel() {
            tunnel::build(batch, terrain, structure);
            batch.flush();
            cave::build(batch, structure);
        } else if structure.is_jump() {
            jump::build(batch, terrain, structure);
        } else {
            bridge::build(batch, terrain, structure);
        }
        batch.flush();
    }
    // One mesh per fork's closure, so each is culled on its own...
    for fork in &structures.forks {
        closure::build(batch, terrain, fork);
        batch.flush();
    }
    // ...but a town's closed streets, always in sight together, share meshes
    // (as many as the vertex budget asks for): they come town by town, so a
    // closure far from the last starts the next town's.
    let mut last: Option<Vec2> = None;
    for street in &structures.closed_streets {
        let at = street.closure().pos;
        if last.is_some_and(|p| p.distance(at) > TOWN_SPAN) {
            batch.flush();
        }
        last = Some(at);
        closure::build(batch, terrain, street);
    }
    batch.flush();
}

/// Farther apart than this, two closed streets are in different towns, in
/// metres: wider than a city's grid.
const TOWN_SPAN: f32 = 450.0;

/// The point `lateral` metres across `section` (along its normal) and `up`
/// metres over its road height.
fn at(section: &CrossSection, lateral: f32, up: f32) -> Vec3 {
    let p = section.pos + section.normal * lateral;
    Vec3::new(p.x, section.height + up, p.y)
}

/// `p` lifted to `y`.
fn lift(p: Vec2, y: f32) -> Vec3 {
    Vec3::new(p.x, y, p.y)
}

/// A quad whose lit side faces `toward`, whichever way its corners run.
fn face(builder: &mut MeshBuilder, q: [Vec3; 4], colour: Vec3, toward: Vec3) {
    let normal = (q[1] - q[0]).cross(q[3] - q[0]);
    if normal.dot(toward) >= 0.0 {
        builder.quad(q[0], q[1], q[2], q[3], colour, 1.0);
    } else {
        builder.quad(q[0], q[3], q[2], q[1], colour, 1.0);
    }
}

/// A box centred on `centre`, its local `z` running along `along` (a
/// horizontal direction) and `x` across it; `half` its half extents.
fn oriented_box(builder: &mut MeshBuilder, centre: Vec3, along: Vec2, half: Vec3, colour: Vec3) {
    let spin = Quat::from_rotation_y(along.x.atan2(along.y));
    builder.box_at(centre, spin, Vec3::ZERO, half, colour, 1.0);
}

/// A flat disc of `radius` round `centre`, upright and facing `facing` (a
/// horizontal direction).
fn disc(builder: &mut MeshBuilder, centre: Vec3, facing: Vec2, radius: f32, colour: Vec3) {
    const SIDES: usize = 20;
    let normal = Vec3::new(facing.x, 0.0, facing.y);
    let right = normal.cross(Vec3::Y).normalize_or(Vec3::X);
    let rim = |k: usize| {
        let a = k as f32 / SIDES as f32 * std::f32::consts::TAU;
        centre + (right * a.cos() + Vec3::Y * a.sin()) * radius
    };
    for k in 0..SIDES {
        let (a, b) = (rim(k), rim(k + 1));
        if (a - centre).cross(b - centre).dot(normal) >= 0.0 {
            builder.triangle(centre, a, b, colour, 1.0);
        } else {
            builder.triangle(centre, b, a, colour, 1.0);
        }
    }
}

/// A ring between `inner` and `outer` radii round `centre`, as [`disc`].
fn ring(builder: &mut MeshBuilder, centre: Vec3, facing: Vec2, radii: (f32, f32), colour: Vec3) {
    const SIDES: usize = 20;
    let normal = Vec3::new(facing.x, 0.0, facing.y);
    let right = normal.cross(Vec3::Y).normalize_or(Vec3::X);
    let rim = |k: usize, r: f32| {
        let a = k as f32 / SIDES as f32 * std::f32::consts::TAU;
        centre + (right * a.cos() + Vec3::Y * a.sin()) * r
    };
    for k in 0..SIDES {
        let q = [
            rim(k, radii.0),
            rim(k, radii.1),
            rim(k + 1, radii.1),
            rim(k + 1, radii.0),
        ];
        face(builder, q, colour, normal);
    }
}
