//! LOD seam handling: the downward skirt and the geomorph towards the far ring.

use super::*;

/// Drops a vertical skirt from every edge vertex of a tile's terrain grid,
/// down to `SKIRT_DEPTH` below its own height, and walls it in with a quad
/// per edge segment.
///
/// This is what stands in for real geomorphing (`#63`'s harder half, still
/// open) at the seam between this tile's tessellation and whatever borders
/// it at a different one: a T-junction crack there is a gap straight through
/// to the sky or the chunk beneath, and a skirt below the true edge means
/// that gap - wherever it actually falls, and however wide - looks like a
/// shadowed drop rather than a hole in the world. Deliberately crude next to
/// a fitted stitch or a height-blended edge: it costs one tile's perimeter
/// in extra quads, needs nothing known about whatever tile is on the other
/// side of the seam, and is never wrong in a way that reads as more broken
/// than the crack it is hiding would have.
///
/// Each skirt vertex's albedo is darkened from its edge vertex's own colour
/// rather than resampling anything - a few metres of vertical drop is not
/// worth another `Terrain` query - but its normal and baked lighting are
/// deliberately *not* carried over too. Both were authored for a horizontal,
/// sun-facing surface; kept on a vertical wall verbatim, the world shader's
/// own lighting can read the wall as *brighter* than the ground it exists to
/// hide, not darker - a lit-up wedge poking out of a hillside is worse than
/// the crack it replaces. Facing every skirt vertex straight down instead
/// guarantees the direct sun term reads as zero no matter where the sun
/// actually sits, so only the (already darkened) albedo and ambient light
/// show through - a flat shadowed drop, which is the entire point.
pub(super) fn add_skirt(vertices: &mut Vec<Vertex>, indices: &mut Vec<u16>, stride: usize) {
    /// How far below the true surface the skirt hangs. Comfortably past the
    /// height difference two independently-sampled analytic surfaces a few
    /// tens of metres apart could plausibly disagree by - see
    /// `AnalyticParams`'s hill amplitude and the chatter octave in
    /// `analytic_height` for the terrain's own bound on that.
    const SKIRT_DEPTH: f32 = 6.0;
    /// Fraction of the true edge's albedo a skirt vertex keeps.
    const DARKEN: f32 = 0.45;

    let darken = |mut vertex: Vertex| -> Vertex {
        for channel in &mut vertex.color[..3] {
            *channel = (*channel as f32 * DARKEN) as u8;
        }
        if vertex.normal.w <= -0.5 {
            // A race-track vertex's alpha holds its dirt share, not a road
            // material code (see `corridor::track_vertex`); once the flag in
            // `normal.w` is cleared below, the shader would read it as one.
            let road: [u8; 4] = Color::new(
                0.0,
                0.0,
                0.0,
                road_geometry::material_code(road_geometry::ROAD_FLAT, 1.0),
            )
            .into();
            vertex.color[3] = road[3];
        }
        vertex.normal = Vec3::NEG_Y.extend(0.0);
        vertex
    };

    let mut wall = |vertices: &mut Vec<Vertex>, a: usize, b: usize| {
        let top_a = darken(vertices[a]);
        let top_b = darken(vertices[b]);
        let mut bottom_a = top_a;
        bottom_a.position.y -= SKIRT_DEPTH;
        let mut bottom_b = top_b;
        bottom_b.position.y -= SKIRT_DEPTH;

        let first = vertices.len() as u16;
        vertices.extend_from_slice(&[top_a, top_b, bottom_b, bottom_a]);
        indices.extend_from_slice(&[first, first + 1, first + 2, first, first + 2, first + 3]);
    };

    for column in 0..stride - 1 {
        wall(vertices, column, column + 1); // Near edge (row 0).
        let far = (stride - 1) * stride;
        wall(vertices, far + column + 1, far + column); // Far edge, last row.
    }
    for row in 0..stride - 1 {
        wall(vertices, (row + 1) * stride, row * stride); // Left edge (column 0).
        let right = stride - 1;
        wall(vertices, row * stride + right, (row + 1) * stride + right); // Right edge.
    }
}

/// Width, in world metres, of the strip just inside the near ring's own
/// outer edge whose vertices blend towards the far ring instead of holding
/// their pure fine height right up to the boundary - see [`morph_deltas`].
pub(crate) const GEOMORPH_BAND: f32 = 16.0;

/// The height the far ring `far` draws at its vertex-grid point `(gx, gz)`:
/// the terrain's height, dipped by the ring's seam bias - see `build_chunk`.
pub(super) fn far_grid_height(terrain: &Terrain, far: ChunkSpec, gx: i32, gz: i32) -> f32 {
    let cell = far.tile_size / far.cells as f32;
    let (px, pz) = (gx as f32 * cell, gz as f32 * cell);
    let steepness = 1.0 - terrain.normal(px, pz).y.clamp(0.0, 1.0);
    terrain.height(px, pz) - (far.height_bias + far.height_bias_steepness_scale * steepness)
}

/// Per-vertex geomorph deltas for a near-ring chunk: how far each ground
/// vertex would have to move to sit on the far ring `far`'s surface. The
/// world shader moves it that far by how deep into the [`GEOMORPH_BAND`] at
/// the near ring's outer edge it lies (see `shaders::world_vertex_retained`),
/// so a straight run towards the seam sees a smooth height ramp instead of
/// the height popping the instant a tile drops from the near ring to the
/// (height-biased-down) far one.
///
/// The delta is a property of the vertex alone - only the blend weight
/// depends on where the camera is, and the shader works that out - so a
/// chunk's deltas are computed once, when it is built, and two tiles that
/// share an edge agree along it by construction. The far surface is read
/// from the terrain at the far ring's own grid points rather than from its
/// meshes, so a near chunk can be built without them. (An earlier version
/// rewrote the vertex heights on the CPU every frame, which cost 3 ms and
/// ruled out keeping the meshes on the GPU.)
///
/// Scenery, past the first `ground` vertices, gets no delta: blending a
/// boulder's or a tree's own vertices independently would tear the model
/// apart, and anything that far out is deep in the fog.
pub(super) fn morph_deltas(
    terrain: &Terrain,
    far: ChunkSpec,
    mesh: &Mesh,
    ground: usize,
) -> Vec<f32> {
    if ground == 0 {
        return Vec::new();
    }
    // The far grid points this tile spans, sampled once each rather than
    // four times per vertex.
    let cell = far.tile_size / far.cells as f32;
    let (min, max) = mesh.vertices[..ground].iter().fold(
        (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
        |(lo, hi), v| {
            let p = Vec2::new(v.position.x, v.position.z);
            (lo.min(p), hi.max(p))
        },
    );
    let (gx0, gz0) = ((min.x / cell).floor() as i32, (min.y / cell).floor() as i32);
    let (gx1, gz1) = (
        (max.x / cell).floor() as i32 + 1,
        (max.y / cell).floor() as i32 + 1,
    );
    let width = (gx1 - gx0 + 1) as usize;
    let mut grid = Vec::with_capacity(width * (gz1 - gz0 + 1) as usize);
    for gz in gz0..=gz1 {
        for gx in gx0..=gx1 {
            grid.push(far_grid_height(terrain, far, gx, gz));
        }
    }
    let at = |gx: i32, gz: i32| grid[(gz - gz0) as usize * width + (gx - gx0) as usize];
    mesh.vertices[..ground]
        .iter()
        .map(|v| {
            let (fx, fz) = (v.position.x / cell, v.position.z / cell);
            let (gx, gz) = (
                (fx.floor() as i32).clamp(gx0, gx1 - 1),
                (fz.floor() as i32).clamp(gz0, gz1 - 1),
            );
            let (tx, tz) = (fx - gx as f32, fz - gz as f32);
            let top = at(gx, gz) * (1.0 - tx) + at(gx + 1, gz) * tx;
            let bottom = at(gx, gz + 1) * (1.0 - tx) + at(gx + 1, gz + 1) * tx;
            top * (1.0 - tz) + bottom * tz - v.position.y
        })
        .collect()
}

/// Where the world shader puts a vertex of height `y` and geomorph delta
/// `morph` at `(x, z)`, for a near ring of half-width `half_extent` round
/// `centre` - the CPU twin of `shaders::world_vertex_retained`, for tests.
#[cfg(test)]
pub(super) fn morphed(y: f32, morph: f32, x: f32, z: f32, centre: Vec3, half_extent: f32) -> f32 {
    let dist = (x - centre.x).abs().max((z - centre.z).abs());
    let w = ((dist - (half_extent - GEOMORPH_BAND)) / GEOMORPH_BAND).clamp(0.0, 1.0);
    y + morph * w * w * (3.0 - 2.0 * w)
}
