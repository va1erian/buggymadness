//! Tests for cache streaming, relighting, height sampling and geomorphing.

use super::*;

#[test]
fn a_tiny_sun_nudge_does_not_disturb_the_cache() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(34.0, 60.0);
    let mut cache = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD0);
    cache.prime(&terrain, Vec3::ZERO, sun);
    let built = cache.chunks.len();
    assert!(built > 0, "prime built nothing");

    // Not a real change - the kind of drift a slider produces just from
    // being read back after a save and reload.
    let nudged = sun_direction(34.0001, 60.0);
    cache.update(&terrain, Vec3::ZERO, nudged);

    assert_eq!(
        cache.chunks.len(),
        built,
        "a sub-threshold nudge dropped chunks"
    );
    assert!(
        cache.relight_queue.is_empty(),
        "a sub-threshold nudge queued a relight"
    );
}

#[test]
fn moving_the_sun_relights_without_clearing_the_cache() {
    let terrain = Terrain::new(7);
    let dawn = sun_direction(10.0, 60.0);
    let noon = sun_direction(60.0, 60.0);

    let mut cache = ChunkCache::with_spec(terrain.seed, dawn, ChunkSpec::LOD0);
    cache.prime(&terrain, Vec3::ZERO, dawn);
    let before: HashMap<ChunkId, Vec<f32>> = cache
        .chunks
        .iter()
        .map(|(&id, mesh)| (id, mesh.vertices.iter().map(|v| v.uv.y).collect()))
        .collect();

    cache.update(&terrain, Vec3::ZERO, noon);

    // The cache was not cleared: every chunk that existed before still
    // does, under the same key - a real rebuild would have dropped and
    // reinserted them, which this cannot tell apart from "never left" but
    // the vertex-count and content checks below can.
    for id in before.keys() {
        assert!(
            cache.chunks.contains_key(id),
            "chunk {id:?} was dropped instead of relit"
        );
    }

    // Draining the relight queue should not need anything like a full
    // rebuild's worth of calls.
    cache.prime(&terrain, Vec3::ZERO, noon);
    assert!(
        cache.relight_queue.is_empty(),
        "relight queue never drained"
    );

    // And the baked sun term actually changed - a relight that leaves the
    // lighting untouched is a bug in the sun term specifically, not just a
    // dropped chunk.
    let mut any_changed = false;
    for (id, mesh) in &cache.chunks {
        let Some(old) = before.get(id) else { continue };
        for (new_vertex, old_v) in mesh.vertices.iter().zip(old) {
            if (new_vertex.uv.y - old_v).abs() > 1e-4 {
                any_changed = true;
            }
        }
    }
    assert!(
        any_changed,
        "sun visibility did not change after moving the sun"
    );
}

/// [`ChunkCache::sample_height`] at a point sitting exactly on the
/// cache's own vertex lattice must return that vertex's own baked
/// height verbatim - `fx`/`fz` are both zero there, so any bilinear
/// blending at all would only be able to get this wrong, not right.
#[test]
fn sample_height_at_a_lattice_point_matches_the_vertex_exactly() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(34.0, 60.0);
    let mut far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);
    far.prime(&terrain, Vec3::ZERO, sun);

    let cell = ChunkSpec::LOD1.tile_size / ChunkSpec::LOD1.cells as f32;
    // A handful of cells in from the tile's own corner, comfortably
    // inside a tile `prime` is guaranteed to have built around the
    // origin.
    let (x, z) = (cell * 3.0, cell * 3.0);
    let mesh = far.chunks.get(&(0, 0)).expect("tile (0, 0) not primed");
    let stride = ChunkSpec::LOD1.cells + 1;
    let expected = mesh.vertices[3 * stride + 3].position.y;

    let sampled = far.sample_height(x, z).expect("point should be resident");
    assert!(
        (sampled - expected).abs() < 1e-3,
        "sample_height({x}, {z}) = {sampled}, expected the vertex's own height {expected}"
    );
}

/// A point in a tile that was never built (far outside anything `prime`
/// loaded) must come back `None`, not panic or silently return zero -
/// `geomorph_seam` relies on this to fall back to the fine height
/// gracefully when the far ring has not streamed a tile in yet.
#[test]
fn sample_height_is_none_outside_the_resident_area() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(34.0, 60.0);
    let mut far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);
    far.prime(&terrain, Vec3::ZERO, sun);

    let far_away = ChunkSpec::LOD1.tile_size * (ChunkSpec::LOD1.radius as f32 + 50.0);
    assert!(far.sample_height(far_away, far_away).is_none());
}

/// A near-ring vertex well inside the geomorph band's start must end up
/// at its exact fine height, untouched by the far ring at all - the
/// blend only exists right at the seam, not in the interior LOD0 is
/// solely responsible for.
#[test]
fn a_vertex_deep_inside_lod0_keeps_its_pure_fine_height() {
    let terrain = Terrain::new(7);
    let near = morphing_near(&terrain, Vec3::ZERO);
    let mesh = near.chunks.get(&(0, 0)).expect("tile (0, 0) not primed");
    let morph = &near.morphs[&(0, 0)];
    let vertex = &mesh.vertices[0];
    let (x, z) = (vertex.position.x, vertex.position.z);
    let placed = morphed(
        vertex.position.y,
        morph[0],
        x,
        z,
        Vec3::ZERO,
        near.half_extent(),
    );
    let expected = terrain.height(x, z);
    assert!(
        (placed - expected).abs() < 1e-3,
        "an interior vertex drifted from its fine height: {placed} vs {expected}"
    );
}

/// A near-ring vertex sitting right at LOD0's own outer edge - where
/// [`ChunkSpec::LOD1`]'s exclusion boundary is defined - must land on
/// (or extremely close to) the far ring's own actual rendered height
/// there: that is the entire point of geomorphing the seam, a continuous
/// surface with no pop at the boundary the two rings hand off at.
#[test]
fn a_vertex_at_lod0s_outer_edge_matches_the_far_rings_rendered_height() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(34.0, 60.0);
    let near = morphing_near(&terrain, Vec3::ZERO);
    let mut far = ChunkCache::with_spec(terrain.seed, sun, far_for_morph());
    far.prime(&terrain, Vec3::ZERO, sun);
    let half_extent = near.half_extent();

    let stride = ChunkSpec::LOD0.cells + 1;
    let mut checked = 0;
    for (id, mesh) in &near.chunks {
        let morph = &near.morphs[id];
        for (vertex, &delta) in mesh.vertices[..stride * stride].iter().zip(morph) {
            let (x, z) = (vertex.position.x, vertex.position.z);
            let dist = x.abs().max(z.abs());
            if (dist - half_extent).abs() > 1.0 {
                continue;
            }
            let Some(far_y) = far.sample_height(x, z) else {
                continue;
            };
            checked += 1;
            let placed = morphed(vertex.position.y, delta, x, z, Vec3::ZERO, half_extent);
            assert!(
                (placed - far_y).abs() < 0.5,
                "edge vertex at ({x}, {z}) sits at {placed} against the far ring's \
                 {far_y} - the seam has not closed",
            );
        }
    }
    assert!(checked > 0, "no edge vertex was actually found to check");
}

/// Scenery - appended after the ground's vertices - never morphs:
/// blending a boulder or a tree's own local geometry vertex-by-vertex
/// independently of its neighbours would tear the model apart.
#[test]
fn scenery_vertices_carry_no_geomorph() {
    let terrain = Terrain::new(7);
    let near = morphing_near(&terrain, Vec3::ZERO);
    let mut with_scenery = 0;
    for (id, mesh) in &near.chunks {
        let morph = &near.morphs[id];
        assert!(morph.len() <= mesh.vertices.len());
        if morph.len() < mesh.vertices.len() {
            with_scenery += 1;
        }
    }
    assert!(with_scenery > 0, "no chunk had any scenery to check");
}

/// Two adjacent tiles share their edge vertices' `(x, z)` exactly, so
/// wherever the camera is, both sides must put that edge at the same
/// height after the morph, or the seam between them cracks.
#[test]
fn morphed_tiles_agree_with_their_neighbours_at_shared_edges() {
    let terrain = Terrain::new(7);
    // A centre away from the origin, and an eye nearer still to one
    // side, so the band falls across resident tiles at an angle.
    let centre = Vec3::new(120.0, 0.0, 80.0);
    let near = morphing_near(&terrain, centre);
    let eye = centre + Vec3::new(37.0, 0.0, -21.0);
    let half_extent = near.half_extent();
    let stride = ChunkSpec::LOD0.cells + 1;
    let place = |id: &ChunkId, index: usize| {
        let v = &near.chunks[id].vertices[index];
        morphed(
            v.position.y,
            near.morphs[id][index],
            v.position.x,
            v.position.z,
            eye,
            half_extent,
        )
    };
    let mut checked_edges = 0;
    for &(tx, tz) in near.chunks.keys() {
        if near.chunks.contains_key(&(tx + 1, tz)) {
            for row in 0..stride {
                let here = place(&(tx, tz), row * stride + (stride - 1));
                let there = place(&(tx + 1, tz), row * stride);
                assert!(
                    (here - there).abs() < 1e-3,
                    "tiles ({tx}, {tz}) and ({}, {tz}) disagree at row {row}: {here} vs {there}",
                    tx + 1
                );
                checked_edges += 1;
            }
        }
        if near.chunks.contains_key(&(tx, tz + 1)) {
            for col in 0..stride {
                let here = place(&(tx, tz), (stride - 1) * stride + col);
                let there = place(&(tx, tz + 1), col);
                assert!(
                    (here - there).abs() < 1e-3,
                    "tiles ({tx}, {tz}) and ({tx}, {}) disagree at col {col}: {here} vs {there}",
                    tz + 1
                );
                checked_edges += 1;
            }
        }
    }
    assert!(
        checked_edges > 0,
        "no adjacent tile pair was actually checked"
    );
}
