//! Tests for road-corridor tessellation, materials, split points and normals.

use super::*;

/// #33's own tessellation ask, checked directly: a road-corridor cell
/// must come out of `build_chunk` with more geometry than the plain
/// `2`-triangle diagonal split every ordinary cell gets, and the extra
/// vertices must stay strictly interior (never renumbering, moving or
/// duplicating one of the grid's own shared corners) - see
/// `subdivide_corridor_cell`'s own doc comment for why that is what
/// keeps this crack-free against an un-subdivided neighbour.
#[test]
fn a_road_corridor_gets_finer_tessellation_than_open_ground() {
    let terrain = Terrain::new(11);
    let sun = sun_direction(30.0, 60.0);
    let stride = CHUNK_CELLS + 1;
    let base_vertices = stride * stride;
    let base_triangles = CHUNK_CELLS * CHUNK_CELLS * 2;

    let road_id = a_chunk_id_with_a_road(&terrain, 6);
    let spec = ChunkSpec {
        scenery: false,
        ..ChunkSpec::LOD0
    };
    let mesh = build_chunk(&terrain, spec, road_id, sun, Vec3::ZERO);

    assert!(
        mesh.vertices.len() > base_vertices,
        "chunk {road_id:?} carries a road but built exactly the bare grid's \
         {base_vertices} vertices - corridor cells were not subdivided"
    );
    assert_eq!(
        mesh.indices.len() % 3,
        0,
        "indices are not a whole number of triangles"
    );
    assert!(
        mesh.indices.len() / 3 > base_triangles,
        "chunk {road_id:?} carries a road but built exactly the bare grid's \
         {base_triangles} triangles"
    );

    // Every one of the base grid's own (cells+1)^2 corner vertices must
    // still be present, at its own exact grid position - subdivision
    // adds vertices, it never renumbers or displaces the ones a
    // neighbouring cell might share.
    let cell = CHUNK_SIZE / CHUNK_CELLS as f32;
    let (tx, tz) = road_id;
    let origin_x = tx as f32 * CHUNK_SIZE;
    let origin_z = tz as f32 * CHUNK_SIZE;
    for row in 0..stride {
        for column in 0..stride {
            let index = row * stride + column;
            let expected_x = origin_x + column as f32 * cell;
            let expected_z = origin_z + row as f32 * cell;
            let position = mesh.vertices[index].position;
            assert!(
                (position.x - expected_x).abs() < 1e-3 && (position.z - expected_z).abs() < 1e-3,
                "grid corner ({column}, {row}) moved from its expected position"
            );
        }
    }
}

/// A vertex the mesher actually stamped as a road (per its own overlay
/// query) must carry a material code [`road_geometry::material_code`]
/// recognises as "on road" - i.e. distinctly below
/// [`road_geometry::NOT_ROAD_MATERIAL`], the value every other lit
/// vertex in the game keeps writing to that same channel by default.
/// This is the mesher-side half of #33's shader-switch ask: the
/// fragment shader can only switch its grain on the code if the mesher
/// actually writes something other than "no override" here.
#[test]
fn road_vertices_carry_a_material_code_distinct_from_ordinary_ground() {
    let terrain = Terrain::new(11);
    let sun = sun_direction(30.0, 60.0);
    let road_id = a_chunk_id_with_a_road(&terrain, 6);
    let spec = ChunkSpec {
        scenery: false,
        ..ChunkSpec::LOD0
    };
    let mesh = build_chunk(&terrain, spec, road_id, sun, Vec3::ZERO);

    let mut found_road_material = false;
    for vertex in &mesh.vertices {
        let (x, y, z) = (vertex.position.x, vertex.position.y, vertex.position.z);
        let on_overlay = terrain
            .field()
            .overlay()
            .get(x, z)
            .is_some_and(|cell| cell.weight > 0.0);
        let alpha = vertex.color[3] as f32 / 255.0;
        if on_overlay {
            found_road_material = true;
            assert!(
                alpha < 0.9,
                "vertex at ({x}, {y}, {z}) sits on a stamped road cell but its \
                 material code ({alpha}) reads as ordinary ground"
            );
        }
    }
    assert!(
        found_road_material,
        "no vertex in road chunk {road_id:?} landed on a stamped overlay cell - \
         test fixture did not actually exercise a road"
    );
}

/// [`tangent_biased_split`]'s whole safety argument: whatever the
/// tangent's angle, the resulting point's barycentric weights must stay
/// strictly inside `(0, 1)` - see that function's own doc comment for
/// why anything less (a weight touching `0`) would put the split point
/// on the triangle's own boundary, exactly what would crack against an
/// unsubdivided neighbour the way `subdivide_corridor_cell`'s doc
/// comment warns against. Swept across a full turn rather than a
/// handful of hand-picked angles, since the whole point of the bias
/// formula is that it has no special-cased angle to get right.
#[test]
fn tangent_biased_split_always_stays_strictly_inside_the_triangle() {
    let (a, b, c) = ((0.0, 0.0), (1.0, 0.0), (0.0, 1.0));
    const STEPS: usize = 73; // an awkward, non-round divisor of 360 degrees
    for i in 0..STEPS {
        let angle = i as f32 / STEPS as f32 * std::f32::consts::TAU;
        let tangent = Vec2::new(angle.cos(), angle.sin());
        let (x, y) = tangent_biased_split(a, b, c, tangent);

        // Barycentric weights of (x, y) against (a, b, c): solve
        // x = w_a*a + w_b*b + w_c*c, w_a+w_b+w_c=1, for this
        // particular right-triangle choice of a/b/c that's just
        // w_b = x, w_c = y, w_a = 1 - x - y.
        let (w_b, w_c) = (x, y);
        let w_a = 1.0 - w_b - w_c;
        for (name, w) in [("a", w_a), ("b", w_b), ("c", w_c)] {
            assert!(
                w > 1e-4 && w < 1.0 - 1e-4,
                "angle {angle:.3}: weight {name} = {w} is not strictly \
                 interior - the split point would sit on or outside \
                 the triangle's own boundary"
            );
        }
    }
}

/// A zero tangent (no road segment found at all, e.g. an empty network)
/// must fall back to exactly the plain corner-average centroid this
/// replaced - the same point every corridor cell used before this
/// module knew anything about road direction.
#[test]
fn tangent_biased_split_with_no_tangent_is_the_plain_centroid() {
    let (a, b, c) = ((0.0, 0.0), (2.0, 0.0), (1.0, 3.0));
    let (x, y) = tangent_biased_split(a, b, c, Vec2::ZERO);
    assert!((x - 1.0).abs() < 1e-5 && (y - 1.0).abs() < 1e-5);
}

/// [`nearest_road_tangent`] should return the unit direction of whichever
/// segment is actually closest, not just the closest edge's first
/// segment - a network with more than one edge, and a query point close
/// to the second edge's own segment, is what would catch a version that
/// forgot to compare across edges.
#[test]
fn nearest_road_tangent_picks_the_truly_closest_segment_across_edges() {
    let far_edge = vec![Vec2::new(-100.0, -100.0), Vec2::new(-90.0, -100.0)];
    let near_edge = vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)];
    let centrelines = vec![far_edge, near_edge];

    let tangent = nearest_road_tangent(&centrelines, Vec2::new(5.0, 0.5));
    assert!(
        (tangent - Vec2::new(1.0, 0.0)).length() < 1e-4,
        "expected the near edge's own +X tangent, got {tangent:?}"
    );
}

#[test]
fn nearest_road_tangent_is_zero_for_an_empty_network() {
    assert_eq!(nearest_road_tangent(&[], Vec2::new(1.0, 2.0)), Vec2::ZERO);
}

/// Regression test for #75, the "dark jagged shard" bug: a road-corridor
/// vertex's shading normal must approach the natural, un-smoothed normal
/// *continuously* as `weight` fades towards `0` at the embankment's
/// outer edge, not switch to it the instant weight actually reaches
/// zero. The bug was exactly that hard switch - `blend_road_normal` at
/// `weight` just above zero must stay close to its own value at
/// `weight = 0` (which is `natural` outright), even when `smoothed` and
/// `natural` disagree sharply (steep, chattery ground is precisely
/// where they do).
#[test]
fn blend_road_normal_is_continuous_as_weight_fades_to_zero() {
    let smoothed = Vec3::new(0.6, 0.7, -0.3).normalize();
    // A wildly different "natural" normal - the chattery, near-vertical
    // case that made the discontinuity visible on steep ground.
    let natural = Vec3::new(-0.8, 0.2, 0.5).normalize();

    let at_zero = blend_road_normal(smoothed, natural, 0.0);
    assert!(
        (at_zero - natural).length() < 1e-5,
        "weight 0 should read back as exactly the natural normal"
    );

    let just_above_zero = blend_road_normal(smoothed, natural, 0.01);
    assert!(
        (just_above_zero - at_zero).length() < 0.05,
        "a tiny weight above zero produced a shading normal far from \
         weight-zero's own value ({just_above_zero:?} vs {at_zero:?}) - \
         exactly the hard switch #75 was caused by"
    );

    let at_one = blend_road_normal(smoothed, natural, 1.0);
    assert!(
        (at_one - smoothed).length() < 1e-5,
        "weight 1 should read back as exactly the smoothed normal"
    );
}
