//! Road-corridor emission and crack-free subdivision of corridor cells.

use super::*;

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
/// (the deck, under it), moved down onto the ground under the deck, and
/// shaded where the deck is over it.
fn lower_vertex(
    mut vertex: Vertex,
    terrain: &Terrain,
    race: &ribbon::Ribbon,
    world: Vec2,
    rows: &[usize],
    second_half: bool,
) -> Vertex {
    let lower = terrain.cover_height(world.x, world.y);
    vertex.position.y += lower - terrain.height(world.x, world.y);
    vertex.normal = terrain.cover_normal(world.x, world.y).extend(vertex.normal.w);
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

/// How many extra rounds of interior fanning [`subdivide_corridor_cell`]
/// applies inside a road-corridor cell, beyond the first quad-into-4-triangle
/// split every corridor cell already gets. `0` leaves that first split as the
/// whole of it (4 triangles instead of the ordinary 2, one new vertex at the
/// cell's own centre - a real, if modest, sharpening); `1` fans each of those
/// 4 again about its own centroid (12 triangles, 5 new vertices per cell) -
/// see that function's own doc comment for why any depth here is exactly as
/// crack-safe as depth `0`. Picked by hand against `--geom-stats`: depth `1`
/// roughly triples a corridor tile's vertex count over depth `0` while
/// staying a small fraction of the near ring's total budget (see this
/// module's own `corridor_subdivision_stays_within_the_per_mesh_vertex_and_index_budget`
/// test), and reads as meaningfully rounder in a screenshot where depth `0`
/// still shows a facet on the tightest curves.
pub(super) const CORRIDOR_SUBDIVISION_DEPTH: u32 = 1;

/// One grid vertex, carried alongside its own fractional `(column, row)`
/// position so [`subdivide_corridor_cell`] can compute a new interior
/// point's position as a plain average of its parents' - the same
/// `vertex_at` closure `build_chunk` already threads through this function
/// then re-derives the world position from.
pub(super) type CellVertex = (u16, f32, f32);

/// Replaces one grid cell's ordinary 2-triangle diagonal split with a finer
/// fan, for cells the road corridor overlay stamps - see
/// `CORRIDOR_SUBDIVISION_DEPTH`'s own doc comment for the resulting triangle
/// and vertex counts.
///
/// # Why this can never crack against an un-subdivided neighbour
///
/// Every new vertex this function adds is a *strict interior* point: the
/// cell's own four corners (`top_left`/`top_right`/`bottom_left`/
/// `bottom_right`, already pushed into `vertices` by `build_chunk`'s main
/// grid loop) are the only vertices ever shared with a neighbouring cell,
/// and this function never moves or duplicates them. The first split adds
/// one centre point and forms four triangles, each keeping exactly one of
/// the cell's own four boundary edges (`top_left`-`bottom_left` etc.)
/// unbroken - not one of those edges gains a vertex in the middle, so a
/// neighbouring cell that still draws its own ordinary, unsplit diagonal
/// across that same edge sees the identical straight line this cell does.
/// Recursing further (see `fan_triangle`) preserves that guarantee at every
/// depth for the same reason: each recursive step only ever adds a new
/// vertex at the average of a triangle's *current* three corners and keeps
/// each of the original boundary edges as a single edge of one of the three
/// new triangles - the boundary edge is never one of the two edges that meet
/// at the new interior point, so it is never the one split. This is what
/// lets a road corridor's tessellation vary cell-by-cell with no bookkeeping
/// about which neighbouring cells are also subdivided, unlike the LOD0/LOD1
/// seam (`ChunkSpec::skirt`'s own doc comment), which needs exactly that
/// bookkeeping and does not have it yet.
///
/// # Why every point here is forced onto the same road classification
///
/// Every vertex this function (and `fan_triangle`, recursively) creates is
/// passed `Some(forced_road)` rather than being left to make its own
/// `overlay.get` query at its own position - see `vertex_at`'s own doc
/// comment on `forced_road` for why an independent per-vertex query, at the
/// sub-metre spacing subdivision packs into one cell, could inconsistently
/// miss the overlay's own sparse ~0.5 m stamp and silently fall back to
/// natural ground colour and normal for a scattered few vertices - the bug
/// (confirmed by screenshot, `--road-shot`) this was written to fix.
pub(super) fn subdivide_corridor_cell(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u16>,
    vertex_at: &mut impl FnMut(f32, f32, Option<(u8, f32)>) -> Vertex,
    // The `(surface, weight)` this whole cell was already classified under -
    // see `build_chunk`'s own `cell_road` and the `vertex_at` doc comment on
    // why every point this function creates is forced to it rather than
    // re-querying the overlay at its own slightly-offset position.
    forced_road: (u8, f32),
    // `[top_left, top_right, bottom_left, bottom_right]` - grouped into one
    // array (rather than four separate parameters) purely to stay under
    // clippy's `too_many_arguments` lint; the corners are still addressed by
    // name below for clarity.
    corners: [CellVertex; 4],
    // The local road direction at this cell (world `(dx, dz)`, zero if
    // unknown) - see [`tangent_biased_split`], which every recursive
    // interior split below uses instead of a plain corner-average centroid.
    tangent: Vec2,
    depth: u32,
) {
    let [top_left, top_right, bottom_left, bottom_right] = corners;
    let centre_column = (top_left.1 + top_right.1 + bottom_left.1 + bottom_right.1) * 0.25;
    let centre_row = (top_left.2 + top_right.2 + bottom_left.2 + bottom_right.2) * 0.25;
    let centre_index = vertices.len() as u16;
    vertices.push(vertex_at(centre_column, centre_row, Some(forced_road)));
    let centre: CellVertex = (centre_index, centre_column, centre_row);

    // Four triangles, each carrying exactly one of the cell's own boundary
    // edges - see this function's own doc comment for why that is what makes
    // every recursion depth crack-safe. Wound the same way the ordinary
    // 2-triangle split above is (`top_left, bottom_left, top_right` /
    // `top_right, bottom_left, bottom_right`), so a subdivided cell's
    // silhouette still faces the same way as an unsubdivided one.
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        top_left,
        bottom_left,
        centre,
        tangent,
        depth,
    );
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        bottom_left,
        bottom_right,
        centre,
        tangent,
        depth,
    );
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        bottom_right,
        top_right,
        centre,
        tangent,
        depth,
    );
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        top_right,
        top_left,
        centre,
        tangent,
        depth,
    );
}

/// The interior split point [`fan_triangle`] uses instead of a plain
/// corner-average centroid, when `tangent` is a real road direction - see
/// `nearest_road_tangent`. Zero `tangent` (no road found, or the whole
/// network is empty) falls back to the exact centroid, identical to what
/// this replaced.
///
/// Barycentric, not clamped: each vertex's weight is `(1 - BIAS)/3` plus up
/// to `BIAS` extra, redistributed by how *little* its own opposite edge
/// already aligns with the road direction - an edge already running along
/// the road pulls weight away from the vertex facing it, since a new edge
/// from the split point out to that vertex would otherwise cut roughly
/// *across* the road instead of with it. The point this produces still
/// tends to make the interior edges leaving it run more nearly along/across
/// the corridor than an arbitrary grid-diagonal-driven centroid would - the
/// issue's own "diagonal roads waste triangles" complaint, addressed at the
/// one place this mesher can safely vary tessellation shape without
/// touching a cell's own shared boundary (see `subdivide_corridor_cell`'s
/// doc comment on why that boundary can never move).
///
/// Every weight stays at or above `(1.0 - BIAS) / 3.0`, strictly positive
/// for *any* tangent angle whatsoever (each raw alignment term is bounded
/// in `[0, 1]`, so its normalized share can shrink towards `0` but never
/// below it) - the split point is therefore always strictly interior to the
/// triangle, at every recursion depth, exactly the property crack-safety
/// actually needs from whichever point gets chosen here (see
/// `fan_triangle`'s own doc comment).
pub(super) fn tangent_biased_split(
    a: (f32, f32),
    b: (f32, f32),
    c: (f32, f32),
    tangent: Vec2,
) -> (f32, f32) {
    const BIAS: f32 = 0.6;
    let plain = ((a.0 + b.0 + c.0) / 3.0, (a.1 + b.1 + c.1) / 3.0);
    if tangent.length_squared() < 1e-8 {
        return plain;
    }
    let t = tangent.normalize();
    let verts = [a, b, c];
    let mut raw = [0.0f32; 3];
    for (i, r) in raw.iter_mut().enumerate() {
        let p = verts[(i + 1) % 3];
        let q = verts[(i + 2) % 3];
        let edge = Vec2::new(q.0 - p.0, q.1 - p.1);
        let alignment = if edge.length_squared() < 1e-8 {
            0.0
        } else {
            edge.normalize().dot(t).abs()
        };
        *r = 1.0 - alignment;
    }
    let sum: f32 = raw.iter().sum();
    if sum < 1e-6 {
        return plain;
    }
    let weight = [
        (1.0 - BIAS) / 3.0 + BIAS * raw[0] / sum,
        (1.0 - BIAS) / 3.0 + BIAS * raw[1] / sum,
        (1.0 - BIAS) / 3.0 + BIAS * raw[2] / sum,
    ];
    (
        verts[0].0 * weight[0] + verts[1].0 * weight[1] + verts[2].0 * weight[2],
        verts[0].1 * weight[0] + verts[1].1 * weight[1] + verts[2].1 * weight[2],
    )
}

/// The local road direction at world position `pos` - the unit tangent of
/// whichever segment, across every edge in `centrelines` (see
/// [`crate::terrain::Terrain::road_centrelines`]), sits nearest to it.
/// Zero vector if `centrelines` is empty (a seed with no road network).
///
/// Brute-force over every edge's every segment rather than any spatial
/// index: called once per road-corridor *cell* (see `build_chunk`'s own
/// call site), not per vertex, and a corridor cell is already a tiny
/// fraction of a chunk's cells - a few thousand segment-distance checks at
/// worst, nowhere near a per-frame or even a per-chunk-build cost worth
/// indexing against.
pub(super) fn nearest_road_tangent(centrelines: &[Vec<Vec2>], pos: Vec2) -> Vec2 {
    let mut best_dist = f32::INFINITY;
    let mut best_dir = Vec2::ZERO;
    for line in centrelines {
        for pair in line.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let seg = b - a;
            let len = seg.length();
            if len < 1e-6 {
                continue;
            }
            let dir = seg / len;
            let along = (pos - a).dot(dir).clamp(0.0, len);
            let closest = a + dir * along;
            let dist = pos.distance(closest);
            if dist < best_dist {
                best_dist = dist;
                best_dir = dir;
            }
        }
    }
    best_dir
}

/// Recursively fans one triangle about an interior split point `depth`
/// times, emitting `3^depth` leaf triangles - see `subdivide_corridor_cell`'s
/// doc comment for why this never touches (and so never cracks) whichever
/// one of `a`/`b`/`c` is a shared cell-boundary vertex pair. `forced_road` is
/// threaded straight through to every `vertex_at` call this makes, the same
/// way `subdivide_corridor_cell` itself uses it. The split point itself is
/// [`tangent_biased_split`], not a plain corner-average centroid - see that
/// function's own doc comment for why biasing it towards the local road
/// direction is still exactly as crack-safe as the centroid it replaced.
#[allow(clippy::too_many_arguments)]
pub(super) fn fan_triangle(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u16>,
    vertex_at: &mut impl FnMut(f32, f32, Option<(u8, f32)>) -> Vertex,
    forced_road: (u8, f32),
    a: CellVertex,
    b: CellVertex,
    c: CellVertex,
    tangent: Vec2,
    depth: u32,
) {
    if depth == 0 {
        indices.extend_from_slice(&[a.0, b.0, c.0]);
        return;
    }
    let (split_column, split_row) =
        tangent_biased_split((a.1, a.2), (b.1, b.2), (c.1, c.2), tangent);
    let index = vertices.len() as u16;
    vertices.push(vertex_at(split_column, split_row, Some(forced_road)));
    let split = (index, split_column, split_row);

    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        a,
        b,
        split,
        tangent,
        depth - 1,
    );
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        b,
        c,
        split,
        tangent,
        depth - 1,
    );
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        c,
        a,
        split,
        tangent,
        depth - 1,
    );
}
