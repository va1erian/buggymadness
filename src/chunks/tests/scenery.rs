//! Tests for scenery scatter, its streaming radius and its baked lighting.

use super::*;

#[test]
fn static_scenery_carries_the_terrains_own_baked_lighting() {
    // The acceptance test for the plumbing itself: a static prop's
    // vertices must actually be sampled from the terrain's own
    // sun_visibility/sky_openness, at that vertex's own position and
    // height - not left at MeshBuilder::push_face's fully-open (1, 1)
    // default, which is what a mover like the buggy or the flags keeps.
    let terrain = Terrain::new(7);
    let sun = sun_direction(20.0, 55.0);
    let mut builder = a_chunk_with_scenery(&terrain);
    bake_static_lighting(&mut builder, &terrain, sun);

    // The long-range halves (a massif's shadow, a valley's slot of sky) are
    // shared across a few metres - see `bake_static_lighting` - so they
    // match a per-vertex sample only closely, not exactly; the near halves
    // bound each term exactly from above.
    const LONG_RANGE_TOLERANCE: f32 = 0.03;
    let mut any_shaded = false;
    for vertex in &builder.vertices {
        let (x, y, z) = (vertex.position.x, vertex.position.y, vertex.position.z);
        let expected_sky = terrain.sky_openness_at(x, z, y);
        let expected_sun = terrain.sun_visibility_at(x, z, y, sun);
        assert!(
            (vertex.uv.x - expected_sky).abs() < LONG_RANGE_TOLERANCE
                && vertex.uv.x <= terrain.sky_openness_near_at(x, z, y) + 1e-5,
            "sky term at ({x}, {y}, {z}) was not sampled from the terrain"
        );
        assert!(
            (vertex.uv.y - expected_sun).abs() < LONG_RANGE_TOLERANCE
                && vertex.uv.y <= terrain.sun_visibility_near_at(x, z, y, sun) + 1e-5,
            "sun term at ({x}, {y}, {z}) was not sampled from the terrain"
        );
        if expected_sun < 0.999 || expected_sky < 0.999 {
            any_shaded = true;
        }
    }
    assert!(
        any_shaded,
        "every sampled scenery vertex came back fully open - the test terrain or sun \
         picked did not actually exercise shading"
    );
}

/// `scenery_here` gates purely on `spec.scenery` before it ever looks at
/// distance - a far ring spec handed an unrestricted (or even zero)
/// `scenery_radius` must still never scatter anything, since it never
/// scatters at all.
#[test]
fn scenery_here_is_false_for_a_spec_with_no_scenery_regardless_of_radius() {
    let spec = ChunkSpec {
        scenery_radius: f32::INFINITY,
        ..ChunkSpec::LOD1
    };
    assert!(!scenery_here(spec, (0, 0), Vec3::ZERO));
}

/// A tile whose footprint sits outside `scenery_radius` must build with
/// no scenery at all - checked against a tile confirmed, via
/// [`a_chunk_id_with_scenery`], to actually carry scenery once nothing
/// cuts it short, so this is testing the radius cutting it off, not
/// coincidentally landing on an empty tile.
#[test]
fn a_tile_beyond_scenery_radius_builds_with_no_scenery() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(20.0, 55.0);
    let id = a_chunk_id_with_scenery(&terrain);
    let terrain_only = terrain_only_vertex_count(&terrain, ChunkSpec::LOD0, id, sun);

    let restricted = ChunkSpec {
        scenery_radius: 0.0,
        ..ChunkSpec::LOD0
    };
    let mesh = build_chunk(&terrain, restricted, id, sun, Vec3::ZERO);
    assert_eq!(
        mesh.vertices.len(),
        terrain_only,
        "tile {id:?} still carried scenery past a scenery_radius of zero"
    );
}

/// The entire reason [`ChunkCache::scenery_scan_cursor`] has to be a
/// continuous scan rather than a one-shot decision at build time: a
/// tile built without scenery because it was outside `scenery_radius`
/// must still gain scenery once the streaming centre drives close
/// enough to it, even though the tile itself never left the near
/// ring's own (much larger) streaming radius the whole time - so
/// nothing else would ever have rebuilt it.
#[test]
fn a_chunk_gains_scenery_once_the_centre_moves_close_enough() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(20.0, 55.0);
    let id = a_chunk_id_with_scenery(&terrain);
    let (tx, tz) = id;
    let tile_centre = Vec3::new(
        (tx as f32 + 0.5) * CHUNK_SIZE,
        0.0,
        (tz as f32 + 0.5) * CHUNK_SIZE,
    );

    let spec = ChunkSpec {
        radius: 10,
        scenery_radius: 10.0,
        ..ChunkSpec::LOD0
    };
    let terrain_only = terrain_only_vertex_count(&terrain, spec, id, sun);
    let mut cache = ChunkCache::with_spec(terrain.seed, sun, spec);
    // Comfortably within the near ring's own 10-tile radius of `id`, but
    // hundreds of metres outside the 10 m scenery_radius.
    let far_centre = tile_centre + Vec3::new(300.0, 0.0, 300.0);
    cache.prime(&terrain, far_centre, sun);
    let before = cache
        .chunks
        .get(&id)
        .expect("tile not resident")
        .vertices
        .len();
    assert_eq!(
        before, terrain_only,
        "tile {id:?} already carried scenery before the centre ever approached it"
    );

    // Right on top of the tile's own centre, well inside scenery_radius.
    // `prime` runs `update` enough times on its own for the continuous
    // re-scan to reach every resident tile at least once.
    cache.prime(&terrain, tile_centre, sun);
    let after = cache
        .chunks
        .get(&id)
        .expect("tile not resident")
        .vertices
        .len();
    assert!(
        after > terrain_only,
        "tile {id:?} still carried no scenery after the centre moved inside \
         scenery_radius of it"
    );
}

/// The other direction of the same mechanism: a tile that already has
/// scenery baked in loses it again once the centre retreats past
/// `scenery_radius` - without this, decreasing the tuning panel's
/// `scenery_view_radius` slider would only ever thin out scenery the
/// player has not yet driven near, not scenery already loaded nearby.
#[test]
fn a_chunk_loses_scenery_once_the_centre_moves_away_again() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(20.0, 55.0);
    let id = a_chunk_id_with_scenery(&terrain);
    let (tx, tz) = id;
    let tile_centre = Vec3::new(
        (tx as f32 + 0.5) * CHUNK_SIZE,
        0.0,
        (tz as f32 + 0.5) * CHUNK_SIZE,
    );

    let spec = ChunkSpec {
        radius: 10,
        scenery_radius: 10.0,
        ..ChunkSpec::LOD0
    };
    let terrain_only = terrain_only_vertex_count(&terrain, spec, id, sun);
    let mut cache = ChunkCache::with_spec(terrain.seed, sun, spec);
    cache.prime(&terrain, tile_centre, sun);
    let with_scenery = cache
        .chunks
        .get(&id)
        .expect("tile not resident")
        .vertices
        .len();
    assert!(
        with_scenery > terrain_only,
        "test setup: tile {id:?} should already carry scenery this close to it"
    );

    let far_centre = tile_centre + Vec3::new(300.0, 0.0, 300.0);
    cache.prime(&terrain, far_centre, sun);
    let after = cache
        .chunks
        .get(&id)
        .expect("tile not resident")
        .vertices
        .len();
    assert_eq!(
        after, terrain_only,
        "tile {id:?} kept its scenery after the centre retreated past scenery_radius"
    );
}

/// No boulder, shrub or tree is placed on a road or its embankment.
#[test]
fn scenery_keeps_off_the_road() {
    let terrain = Terrain::new(1000);
    let spec = ChunkSpec::LOD0;
    let overlay = terrain.field().overlay();
    let mut vertices_checked = 0;
    for cx in 0..6 {
        for cz in 18..23 {
            let builder = scenery(&terrain, spec, (cx, cz));
            for v in builder.vertices.iter().map(|v| v.position) {
                // Only what touches the ground: a canopy may overhang.
                if v.y - terrain.height(v.x, v.z) > 0.6 {
                    continue;
                }
                vertices_checked += 1;
                assert!(
                    overlay.sample(v.x, v.z).weight == 0.0,
                    "scenery vertex at ({:.1}, {:.1}) sits on a road (chunk {cx},{cz})",
                    v.x,
                    v.z
                );
            }
        }
    }
    assert!(
        vertices_checked > 100,
        "only {vertices_checked} scenery vertices"
    );
}

#[test]
fn build_chunk_bakes_lighting_into_its_scenery_not_just_its_terrain_grid() {
    // build_chunk must actually call the baking step above on the scenery
    // it appends, rather than leaving it at the MeshBuilder default -
    // this pins that wiring down, since a chunk that forgot to call
    // bake_static_lighting would still compile and look identical to a
    // reviewer skimming build_chunk's terrain-grid loop.
    let terrain = Terrain::new(7);
    let sun = sun_direction(20.0, 55.0);

    let mut found_prop = false;
    for radius in 0..8 {
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let id = (dx, dz);
                // Not the bare `(cells + 1)^2` grid formula: a road
                // corridor crossing this tile (see
                // `subdivide_corridor_cell`) can add its own extra
                // terrain vertices before scenery is ever appended, and
                // those are lit the ordinary lattice-sampled way, not
                // the direct per-vertex way this test checks scenery
                // against - skipping only past the true terrain/scenery
                // boundary is what keeps this test about scenery lighting
                // specifically.
                let terrain_only = terrain_only_vertex_count(&terrain, ChunkSpec::LOD0, id, sun);
                let mesh = build_chunk(&terrain, ChunkSpec::LOD0, id, sun, Vec3::ZERO);
                for vertex in mesh.vertices.iter().skip(terrain_only) {
                    found_prop = true;
                    let (x, y, z) = (vertex.position.x, vertex.position.y, vertex.position.z);
                    let expected_sun = terrain.sun_visibility_at(x, z, y, sun);
                    assert!(
                        (vertex.uv.y - expected_sun).abs() < 1e-5,
                        "a scenery vertex in the built chunk still carried an \
                         unbaked sun term"
                    );
                }
                if found_prop {
                    return;
                }
            }
        }
    }
    panic!("no scenery found within 8 chunks of the origin");
}

#[test]
fn relighting_a_chunk_also_updates_its_scenerys_sun_term() {
    // relight_chunk exists so a moved sun does not force a full rebuild;
    // now that scenery carries a baked sun term too, leaving it behind on
    // relight would mean a rock or shrub keeps yesterday's shadow forever
    // after the first relight, silently drifting out of sync with the
    // ground under it.
    let terrain = Terrain::new(7);
    let dawn = sun_direction(10.0, 60.0);
    let noon = sun_direction(60.0, 60.0);
    let stride = CHUNK_CELLS + 1;

    let mut id = None;
    let mut mesh = None;
    for radius in 0..8 {
        'search: for dz in -radius..=radius {
            for dx in -radius..=radius {
                let candidate = build_chunk(&terrain, ChunkSpec::LOD0, (dx, dz), dawn, Vec3::ZERO);
                if candidate.vertices.len() > stride * stride {
                    id = Some((dx, dz));
                    mesh = Some(candidate);
                    break 'search;
                }
            }
        }
        if mesh.is_some() {
            break;
        }
    }
    let id = id.expect("no chunk with scenery found within 8 chunks of the origin");
    let mut mesh = mesh.unwrap();
    let before: Vec<f32> = mesh.vertices[stride * stride..]
        .iter()
        .map(|v| v.uv.y)
        .collect();

    relight_chunk(&mut mesh, &terrain, ChunkSpec::LOD0, id, noon);

    let after: Vec<f32> = mesh.vertices[stride * stride..]
        .iter()
        .map(|v| v.uv.y)
        .collect();
    assert_ne!(
        before, after,
        "relighting left every scenery vertex's sun term untouched"
    );

    for (vertex, expected) in mesh.vertices[stride * stride..].iter().zip(&after) {
        let (x, y, z) = (vertex.position.x, vertex.position.y, vertex.position.z);
        let recomputed = terrain.sun_visibility_at(x, z, y, noon);
        assert!(
            (expected - recomputed).abs() < 1e-5,
            "relit scenery sun term did not match a fresh sample"
        );
    }
}

/// A single tree must actually build real geometry, and every index it
/// emits must point at one of its own vertices - the recursive branch
/// structure is the one part of `scenery` complex enough that an
/// off-by-one in the child count or depth could plausibly emit a dangling
/// index instead of just drawing wrong.
#[test]
fn a_tree_produces_well_indexed_geometry() {
    let species = TREE_SPECIES
        .iter()
        .find_map(|s| s.as_ref())
        .expect("at least one archetype should grow trees");
    let mut rng = Rng::new(1234);
    let mut builder = MeshBuilder::new();
    tree(&mut builder, &mut rng, Vec3::ZERO, species);

    assert!(!builder.vertices.is_empty(), "tree produced no geometry");
    assert!(
        !builder.indices.is_empty(),
        "tree produced vertices but no triangles"
    );
    for &index in &builder.indices {
        assert!(
            (index as usize) < builder.vertices.len(),
            "tree emitted an index past its own vertex buffer"
        );
    }
}

/// Mesa and dune are the driest niches on the climate table - see
/// `TREE_SPECIES`'s doc comment - and must never grow a tree no matter
/// how the density roll lands.
#[test]
fn arid_archetypes_have_no_tree_species() {
    assert!(TREE_SPECIES[biomes::ARCHETYPES
        .iter()
        .position(|a| a.name == "mesa")
        .unwrap()]
    .is_none());
    assert!(TREE_SPECIES[biomes::ARCHETYPES
        .iter()
        .position(|a| a.name == "dune")
        .unwrap()]
    .is_none());
}
