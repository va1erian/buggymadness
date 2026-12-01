//! Tests for what the near ring morphs into, and for scenery shrinking away.

use super::*;

/// Where a far-ring vertex and a near-ring vertex share a point, the near
/// one's target must be the far one exactly - height, colour, normal and
/// baked light - or the line where the rings meet would show.
#[test]
fn a_near_vertex_morphs_into_the_far_rings_own_vertex() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(34.0, 60.0);
    let near = morphing_near(&terrain, Vec3::ZERO);
    let mut far = ChunkCache::with_spec(terrain.seed, sun, far_for_morph());
    far.prime(&terrain, Vec3::ZERO, sun);
    let far_spec = far_for_morph();
    let cell = far_spec.tile_size / far_spec.cells as f32;
    let far_stride = far_spec.cells + 1;
    let stride = ChunkSpec::LOD0.cells + 1;

    let mut checked = 0;
    for (id, mesh) in &near.chunks {
        let targets = &near.morphs[id];
        for (vertex, target) in mesh.vertices[..stride * stride].iter().zip(targets) {
            let (x, z) = (vertex.position.x, vertex.position.z);
            if x % cell != 0.0 || z % cell != 0.0 || target.offset[3] != MorphVertex::GROUND {
                continue;
            }
            let tile = (
                (x / far_spec.tile_size).floor() as i32,
                (z / far_spec.tile_size).floor() as i32,
            );
            let Some(far_mesh) = far.chunks.get(&tile) else {
                continue;
            };
            let column = ((x - tile.0 as f32 * far_spec.tile_size) / cell).round() as usize;
            let row = ((z - tile.1 as f32 * far_spec.tile_size) / cell).round() as usize;
            let theirs = &far_mesh.vertices[row * far_stride + column];
            checked += 1;
            assert!(
                (vertex.position.y + target.offset[0] - theirs.position.y).abs() < 1e-3,
                "height at ({x}, {z})"
            );
            assert_eq!(target.color[..3], theirs.color[..3], "colour at ({x}, {z})");
            assert!(
                (Vec3::from(target.normal) - theirs.normal.truncate()).length() < 1e-4,
                "normal at ({x}, {z})"
            );
            assert!(
                (target.offset[1] - theirs.uv.x).abs() < 1e-4
                    && (target.offset[2] - theirs.uv.y).abs() < 1e-4,
                "baked light at ({x}, {z}): {:?} against {:?}",
                &target.offset[1..3],
                theirs.uv
            );
        }
    }
    assert!(checked > 100, "only {checked} shared points were checked");
}

/// Every vertex of a prop records where it sits from the prop's foot, so
/// the shader can shrink the whole prop into that point; the ground under
/// it does not.
#[test]
fn scenery_vertices_shrink_towards_their_props_foot() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(34.0, 60.0);
    let id = a_chunk_id_with_scenery(&terrain);
    let chunk = build_chunk_parts(&terrain, ChunkSpec::LOD0, id, sun, Vec3::ZERO);
    let targets = morph_targets(&terrain, far_for_morph(), sun, &chunk, false);
    assert_eq!(targets.len(), chunk.mesh.vertices.len());
    assert!(!chunk.props.is_empty());

    for target in &targets[..chunk.ground] {
        let kind = target.offset[3];
        assert!(kind == MorphVertex::GROUND || kind == MorphVertex::HEIGHT_ONLY);
    }
    let mut covered = chunk.ground;
    for prop in &chunk.props {
        assert_eq!(prop.vertices.start, covered, "props leave no vertex out");
        covered = prop.vertices.end;
        for index in prop.vertices.clone() {
            let target = &targets[index];
            assert_eq!(target.offset[3], MorphVertex::PROP);
            let foot = chunk.mesh.vertices[index].position
                - Vec3::new(target.offset[0], target.offset[1], target.offset[2]);
            assert!((foot - prop.foot).length() < 1e-3);
        }
    }
    assert_eq!(covered, chunk.mesh.vertices.len());
}

/// The race track's vertices carry data, not paint, in their colour and
/// texture coordinate: they follow the far ring's height and nothing else.
#[test]
fn track_vertices_take_the_far_rings_height_only() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(34.0, 60.0);
    let circuit = terrain.race_circuit().expect("seed 7 has a circuit");
    let mut track_vertices = 0;
    // A few tiles along the lap.
    for point in circuit.iter().step_by(circuit.len() / 6 + 1) {
        let id = (
            (point.x / CHUNK_SIZE).floor() as i32,
            (point.y / CHUNK_SIZE).floor() as i32,
        );
        let chunk = build_chunk_parts(&terrain, ChunkSpec::LOD0, id, sun, Vec3::ZERO);
        let targets = morph_targets(&terrain, far_for_morph(), sun, &chunk, false);
        for (vertex, target) in chunk.mesh.vertices[..chunk.ground].iter().zip(&targets) {
            if vertex.normal.w <= -0.5 {
                track_vertices += 1;
                assert_eq!(target.offset[3], MorphVertex::HEIGHT_ONLY);
            }
        }
    }
    assert!(track_vertices > 0, "no track vertex along the circuit");
}

/// A prop must be gone before the tile it stands on can lose its scenery
/// or leave the ring, at any setting of the two distances.
#[test]
fn scenery_has_shrunk_away_before_its_tile_can_change() {
    for (radius, scenery_radius) in [(7, 500.0), (4, 230.0), (2, 640.0), (10, 60.0), (5, 0.0)] {
        let spec = ChunkSpec::lod0_tuned(radius, scenery_radius);
        let half_extent = radius as f32 * spec.tile_size;
        let (start, width) = scenery_fade(spec, half_extent);
        let gone = start + width;
        assert!(start >= 0.0 && width > 0.0);
        assert!(gone <= half_extent, "{gone} past the ring's {half_extent}");
        if scenery_radius > 0.0 {
            let diagonal = spec.tile_size * std::f32::consts::FRAC_1_SQRT_2;
            assert!(
                gone <= (spec.scenery_radius - diagonal).max(1.0),
                "{gone} past where a tile {scenery_radius} m out drops its scenery"
            );
        }
    }
}

/// A window of a lattice reads exactly what the whole tile's lattice does.
#[test]
fn a_lattice_window_matches_the_whole_lattice() {
    let terrain = Terrain::new(7);
    let spec = ChunkSpec::LOD1;
    let sky = |x: f32, z: f32| terrain.sky_openness(x, z);
    let whole = Lattice::build(spec, -512.0, 0.0, sky);
    let window = Lattice::window(spec, -512.0, 0.0, (2, 5), 3, sky);
    for (u, v) in [(2.0, 5.0), (2.4, 5.1), (3.5, 6.75), (4.0, 7.0)] {
        assert_eq!(whole.sample(u, v), window.sample(u, v), "at ({u}, {v})");
    }
}

/// The band is a share of the ring's reach, within limits.
#[test]
fn the_morph_band_scales_with_the_rings_reach() {
    assert!(geomorph_band(256.0) < geomorph_band(448.0));
    assert!(geomorph_band(448.0) > 100.0);
    assert!(geomorph_band(10_000.0) <= 160.0);
    assert!(geomorph_band(10.0) >= 16.0);
}
