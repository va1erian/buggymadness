//! Crack-free subdivision of road-corridor cells into finer fans.

use super::*;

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
pub(in crate::chunks) const CORRIDOR_SUBDIVISION_DEPTH: u32 = 1;

/// One grid vertex, carried alongside its own fractional `(column, row)`
/// position so [`subdivide_corridor_cell`] can compute a new interior
/// point's position as a plain average of its parents' - the same
/// `vertex_at` closure `build_chunk` already threads through this function
/// then re-derives the world position from.
pub(in crate::chunks) type CellVertex = (u16, f32, f32);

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
pub(in crate::chunks) fn subdivide_corridor_cell(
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
pub(in crate::chunks) fn tangent_biased_split(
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
pub(in crate::chunks) fn nearest_road_tangent(centrelines: &[Vec<Vec2>], pos: Vec2) -> Vec2 {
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
pub(in crate::chunks) fn fan_triangle(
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
