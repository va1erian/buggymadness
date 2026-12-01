//! LOD seam handling: the downward skirt, and where the near ring and its scenery fade.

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

/// Width, in world metres, of the strip just inside the near ring's outer
/// edge - a square of half-width `half_extent` - whose vertices blend into
/// the far ring instead of holding their own fine shape right up to the
/// boundary: see [`morph_targets`].
///
/// A share of the ring's reach rather than a fixed width, so the fine
/// ground's detail thins out over a distance that looks the same whether
/// the ring ends 250 m out (a handheld) or 640 m. It used to be 16 m, over
/// which the near ring visibly grew out of the far one as it arrived.
pub(crate) fn geomorph_band(half_extent: f32) -> f32 {
    (half_extent * 0.3).clamp(16.0, 160.0)
}

/// Where scenery shrinks away, as `(start, width)` in metres from the
/// streaming centre: a prop is whole up to `start` and gone `width` further.
///
/// It has to be gone before its tile can change under it. A tile carries
/// scenery only while its centre is within `scenery_radius` (see
/// [`scenery_here`]), so a prop may lose its tile's scenery from half a
/// tile's diagonal inside that; and the ring's own tiles come and go at
/// `half_extent`. The margins cover the few frames a rebuilt tile takes to
/// arrive.
pub(crate) fn scenery_fade(spec: ChunkSpec, half_extent: f32) -> (f32, f32) {
    let diagonal = spec.tile_size * std::f32::consts::FRAC_1_SQRT_2;
    let end = (spec.scenery_radius - diagonal - 12.0)
        .min(half_extent - 16.0)
        .max(1.0);
    let width = (end * 0.22).clamp(1.0, 110.0);
    (end - width, width)
}

/// Where trees shrink away when the far ring carries them on, as
/// [`scenery_fade`] gives it for the other props: both rings' trees are
/// gone before a far tile `far_tile_size` across, `tree_radius` out, can
/// lose its stand-ins.
pub(crate) fn tree_fade(tree_radius: f32, far_tile_size: f32) -> (f32, f32) {
    let diagonal = far_tile_size * std::f32::consts::FRAC_1_SQRT_2;
    let end = (tree_radius - diagonal - 24.0).max(1.0);
    let width = (end * 0.2).clamp(1.0, 300.0);
    (end - width, width)
}
