//! Road-corridor emission: the ribbon's vertices, and how a track vertex is packed.

use super::*;

mod subdivide;
pub(super) use subdivide::*;

/// Emits a chunk's [`ribbon::Corridor`] into its mesh: one vertex per welded
/// position (grid corners reuse the vertex the main grid already made, so
/// untouched neighbouring cells share it), each sampled from the same
/// terrain functions as any other vertex.
///
/// A road vertex is always the drivable surface - packed gravel, or a deck
/// where the ground beneath was water - never the cut/fill classes the
/// stamp records: those describe the *embankment*, and drawn along the road
/// itself they read as bands of rock and earth striping the carriageway.
///
/// A [`Kind::Cover`] vertex - the ground over a tunnel or under a bridge -
/// comes from `natural_at` instead: the natural ground, as if no road had
/// been stamped there.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_corridor(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u16>,
    vertex_at: &mut impl FnMut(f32, f32, Option<(u8, f32)>) -> Vertex,
    natural_at: &mut impl FnMut(f32, f32) -> Vertex,
    terrain: &Terrain,
    corridor: &ribbon::Corridor,
    race: Option<&ribbon::Ribbon>,
    (origin_x, origin_z): (f32, f32),
    (cell, cells): (f32, usize),
) {
    let stride = cells + 1;
    let origin = Vec2::new(origin_x, origin_z);
    // Race ribbon rows anywhere near this tile, for placing track vertices.
    let race_rows = race
        .map(|r| r.rows_near(origin, origin + Vec2::splat(cell * cells as f32), 20.0))
        .unwrap_or_default();
    // Where the lap passes under itself, a track vertex is placed on the
    // stretch it was drawn for, not whichever runs nearest.
    let (lower_rows, race_rows): (Vec<usize>, Vec<usize>) = race_rows
        .into_iter()
        .partition(|&row| race.is_some_and(|r| r.is_lower(row)));
    let index_of: Vec<u16> = corridor
        .built
        .vertices
        .iter()
        .map(|v| {
            let (column, row) = (v.pos.x / cell, v.pos.y / cell);
            if v.kind == Kind::Terrain {
                let (nearest_column, nearest_row) = (column.round(), row.round());
                let on_corner = (column - nearest_column).abs() < 1e-3
                    && (row - nearest_row).abs() < 1e-3
                    && (0.0..=cells as f32).contains(&nearest_column)
                    && (0.0..=cells as f32).contains(&nearest_row);
                if on_corner {
                    return (nearest_row as usize * stride + nearest_column as usize) as u16;
                }
            }
            if v.kind == Kind::Cover {
                vertices.push(natural_at(column, row));
                return (vertices.len() - 1) as u16;
            }
            let forced = (v.kind == Kind::Road).then(|| {
                let under = terrain
                    .field()
                    .overlay()
                    .sample(origin_x + v.pos.x, origin_z + v.pos.y);
                // Only the earthwork, and whether it is a town street (drawn
                // as asphalt), matter to how a road vertex is drawn.
                let earthwork =
                    if road_geometry::earthwork(under.surface) == road_geometry::ROAD_BRIDGE {
                        road_geometry::ROAD_BRIDGE
                    } else {
                        road_geometry::ROAD_FLAT
                    };
                let pavement = match road_geometry::pavement(under.surface) {
                    Some(road_geometry::Pavement::Street) => road_geometry::Pavement::Street,
                    _ => road_geometry::Pavement::Tarmac,
                };
                (road_geometry::road_class(earthwork, pavement), 1.0)
            });
            if let (Kind::Lower(second_half), Some(race)) = (v.kind, race) {
                vertices.push(lower_vertex(
                    vertex_at(column, row, Some((road_geometry::ROAD_FLAT, 1.0))),
                    terrain,
                    race,
                    origin + v.pos,
                    &lower_rows,
                    second_half,
                ));
                return (vertices.len() - 1) as u16;
            }
            if let (Kind::Track(second_half), Some(race)) = (v.kind, race) {
                let mut vertex = vertex_at(column, row, Some((road_geometry::ROAD_FLAT, 1.0)));
                let world = origin + v.pos;
                if let Some(at) = race.locate(world, &race_rows) {
                    let dirt = terrain.race_dirt().dirtiness(at.s);
                    vertex = track_vertex(vertex, at, race.length(), second_half, dirt);
                    let shade = terrain.structures().tunnel_shade(at.s);
                    if shade > 0.0 {
                        vertex = tunnel_vertex(vertex, shade);
                    }
                }
                vertices.push(vertex);
                return (vertices.len() - 1) as u16;
            }
            vertices.push(vertex_at(column, row, forced));
            (vertices.len() - 1) as u16
        })
        .collect();

    // The ribbon module winds counter-clockwise in `(x, z)`; the terrain
    // grid's front faces are clockwise there.
    for [a, b, c] in &corridor.built.triangles {
        indices.extend_from_slice(&[
            index_of[*a as usize],
            index_of[*c as usize],
            index_of[*b as usize],
        ]);
    }
}

/// A race-track vertex of the lap's lower stretch where it passes under
/// itself (`Kind::Lower`): `vertex`, made for the stamped ground at `world`
/// (the deck, where it is over it), moved down onto the ground under the
/// deck there and shaded.
fn lower_vertex(
    mut vertex: Vertex,
    terrain: &Terrain,
    race: &ribbon::Ribbon,
    world: Vec2,
    rows: &[usize],
    second_half: bool,
) -> Vertex {
    // Only under the deck is the stamped ground not this road's own.
    let deck = terrain.structures().footprint(world);
    let lower = match deck.filter(|s| s.is_overpass()) {
        Some(_) => {
            let lower = terrain.cover_height(world.x, world.y);
            vertex.position.y += lower - terrain.height(world.x, world.y);
            vertex.normal = terrain
                .cover_normal(world.x, world.y)
                .extend(vertex.normal.w);
            lower
        }
        None => terrain.height(world.x, world.y),
    };
    let Some(at) = race.locate(world, rows) else {
        return vertex;
    };
    let dirt = terrain.race_dirt().dirtiness(at.s);
    vertex = track_vertex(vertex, at, race.length(), second_half, dirt);
    match terrain.structures().under_deck(world, lower + 1.0) {
        Some(_) => tunnel_vertex(vertex, UNDER_DECK_SHADE),
        None => vertex,
    }
}

/// How much of the daylight the road under a deck loses.
const UNDER_DECK_SHADE: f32 = 0.5;

/// Steps [`tunnel_vertex`] quantises a tunnel's shade to.
const SHADE_STEPS: f32 = 8.0;

/// Darkens a race-track vertex under a tunnel: `shade` (`0..1`, see
/// [`crate::world::structures::Structures::tunnel_shade`]) takes the sun off
/// it and rides in `normal.w` alongside the sun visibility - as
/// `-1 - sun - 2 * step`, `step` the shade in [`SHADE_STEPS`] whole steps, so
/// the shader can take both back out (see `shaders::world`).
pub(super) fn tunnel_vertex(mut vertex: Vertex, shade: f32) -> Vertex {
    let sun = (-1.0 - vertex.normal.w).clamp(0.0, 1.0) * (1.0 - shade);
    let step = (shade.clamp(0.0, 1.0) * SHADE_STEPS).round();
    vertex.normal.w = -1.0 - sun.min(0.99) - 2.0 * step;
    vertex
}

pub(super) fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Turns an ordinary road vertex into a race-track one: see the vertex
/// conventions in [`crate::shaders`]. The texture coordinate - normally
/// baked sky and sun - carries the point's lateral offset and arc length,
/// so the shader can paint lines, kerbs and the start grid; the sun
/// visibility moves into the normal's `w` (as `-1 - sun`, which also flags
/// the vertex as track); sky openness is taken as open. The colour carries
/// the road's signed curvature in green, for where kerbs go, and its alpha -
/// a road material code on any other road vertex, which the track shading
/// never reads - how much of the surface is dirt (`dirt`, `0..1`, see
/// [`crate::world::circuit::DirtSectors::dirtiness`]), scaled by `0.85` to
/// stay inside the shader's `material < 0.9` road range.
pub(super) fn track_vertex(
    mut vertex: Vertex,
    at: ribbon::TrackPoint,
    length: f32,
    second_half: bool,
    dirt: f32,
) -> Vertex {
    let sun = vertex.uv.y;
    // Keep each half of the lap's arc length continuous: see `Kind::Track`.
    let s = if second_half && at.s < length * 0.25 {
        at.s + length
    } else if !second_half && at.s > length * 0.75 {
        at.s - length
    } else {
        at.s
    };
    vertex.uv = Vec2::new(at.lateral, s);
    vertex.normal.w = -1.0 - sun.clamp(0.0, 1.0);
    let curvature = (0.5 + at.curvature * 12.0).clamp(0.0, 1.0);
    vertex.color = [
        vertex.color[0],
        (curvature * 255.0).round() as u8,
        vertex.color[2],
        (dirt.clamp(0.0, 1.0) * 0.85 * 255.0).round() as u8,
    ];
    vertex
}
