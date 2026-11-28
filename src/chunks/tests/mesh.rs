//! Tests for built chunk geometry: road surface, seams, budgets and timings.

use super::*;

/// A LOD0 chunk a network road (not the race circuit) runs through: the
/// one holding the middle station of the network's longest road, so the
/// fixture follows the road wherever a change to the world moves it.
fn road_chunk(terrain: &Terrain, spec: ChunkSpec) -> (i32, i32) {
    let skip = usize::from(terrain.race_circuit().is_some());
    let road = terrain.road_centrelines()[skip..]
        .iter()
        .max_by_key(|stations| stations.len())
        .expect("seed 1000 has network roads");
    let mid = road[road.len() / 2];
    (
        (mid.x / spec.tile_size).floor() as i32,
        (mid.y / spec.tile_size).floor() as i32,
    )
}

/// #78 gap 6: the road the buggy drives on is `Terrain::height`, so the
/// ribbon that draws it must not drift from that. Every vertex is sampled
/// from it, which leaves only the flat facets between vertices - checked
/// here by comparing the interpolated mesh surface to the true height at
/// scattered points inside every road triangle of a real chunk.
#[test]
fn the_drawn_road_surface_matches_the_height_physics_reads() {
    let terrain = Terrain::new(1000);
    let spec = ChunkSpec::LOD0;
    let cell = spec.tile_size / spec.cells as f32;
    let id = road_chunk(&terrain, spec);
    let (origin_x, origin_z) = (id.0 as f32 * spec.tile_size, id.1 as f32 * spec.tile_size);
    let margin = Vec2::splat(cell);
    let ribbons = terrain.road_ribbons_in(
        Vec2::new(origin_x, origin_z) - margin,
        Vec2::new(origin_x + spec.tile_size, origin_z + spec.tile_size) + margin,
    );
    let corridor = ribbon::corridor(
        &ribbons,
        &ribbon::Grid {
            origin: Vec2::new(origin_x, origin_z),
            cell,
            cells: spec.cells,
        },
    )
    .expect("road_chunk picks a chunk a road crosses");

    let height_at = |p: Vec2| terrain.height(origin_x + p.x, origin_z + p.y);
    let mut worst = 0.0f32;
    let mut samples = 0;
    for tri in &corridor.built.triangles {
        let v = tri.map(|i| corridor.built.vertices[i as usize]);
        if v.iter().any(|v| v.kind != Kind::Road) {
            continue;
        }
        for (a, b) in [
            (0.2, 0.3),
            (0.5, 0.25),
            (0.1, 0.1),
            (0.33, 0.33),
            (0.6, 0.2),
        ] {
            let c = 1.0 - a - b;
            let p = v[0].pos * a + v[1].pos * b + v[2].pos * c;
            let surface =
                height_at(v[0].pos) * a + height_at(v[1].pos) * b + height_at(v[2].pos) * c;
            let err = (surface - height_at(p)).abs();
            worst = worst.max(err);
            samples += 1;
        }
    }
    assert!(samples > 500, "only {samples} samples");
    // Physics and rendering agree to well under a wheel's contact patch
    // (a few centimetres in practice; the bound leaves room for where two
    // roads' stamps overlap at a junction).
    assert!(
        worst < 0.10,
        "ribbon surface strays {worst:.3} m from Terrain::height"
    );
}

/// Two neighbouring chunks share a seam edge, and each builds its own
/// mesh: a vertex one puts on it that the other lacks is a T-junction,
/// which opens a hairline hole to whatever is beneath (the water plane,
/// in the field). A cell cut at the road outline puts vertices on its
/// edges, so every chunk also cuts the ring of cells just outside it -
/// the way its neighbour will - to learn what to expect there. Checked
/// over a block of chunks a road runs through; every vertex on a seam must
/// have a partner on the other side.
#[test]
fn neighbouring_chunks_put_the_same_vertices_on_their_shared_seam() {
    let terrain = Terrain::new(1000);
    let sun = sun_direction(20.0, 55.0);
    let spec = ChunkSpec {
        scenery: false,
        ..ChunkSpec::LOD0
    };
    let size = spec.tile_size;
    let mut checked = 0;
    for cx in 0..6 {
        for cz in 18..23 {
            let a = build_chunk(&terrain, spec, (cx, cz), sun, Vec3::ZERO);
            for (dx, dz) in [(1, 0), (0, 1)] {
                let b = build_chunk(&terrain, spec, (cx + dx, cz + dz), sun, Vec3::ZERO);
                let seam = |mesh: &Mesh| -> Vec<f32> {
                    mesh.vertices
                        .iter()
                        .map(|v| v.position)
                        .filter(|p| {
                            if dx == 1 {
                                (p.x - (cx + 1) as f32 * size).abs() < 0.003
                            } else {
                                (p.z - (cz + 1) as f32 * size).abs() < 0.003
                            }
                        })
                        .map(|p| if dx == 1 { p.z } else { p.x })
                        .collect()
                };
                let (sa, sb) = (seam(&a), seam(&b));
                for (from, to) in [(&sa, &sb), (&sb, &sa)] {
                    for &v in from {
                        let nearest = to
                            .iter()
                            .map(|&w| (w - v).abs())
                            .fold(f32::INFINITY, f32::min);
                        assert!(
                            nearest < 0.006,
                            "chunk ({cx},{cz}) -> ({},{}): seam vertex at {v} has no partner                                  (nearest {nearest:.3} m)",
                            cx + dx,
                            cz + dz
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    assert!(checked > 1000, "only {checked} seam vertices checked");
}

/// Timing tool (see `docs/performance.md`); run alone with `--ignored`.
#[test]
#[ignore]
fn time_build_phases() {
    let terrain = Terrain::new(1000);
    let sun = sun_direction(20.0, 55.0);
    let spec = ChunkSpec::LOD0;
    let (mut lat, mut scen, mut total) = (0.0, 0.0, 0.0);
    let mut n = 0;
    for cx in 0..6 {
        for cz in 18..22 {
            let (ox, oz) = (cx as f32 * spec.tile_size, cz as f32 * spec.tile_size);
            let t = std::time::Instant::now();
            let _ = Lattice::build(spec, ox, oz, |x, z| terrain.sky_openness(x, z));
            let _ = Lattice::build(spec, ox, oz, |x, z| terrain.sun_visibility(x, z, sun));
            lat += t.elapsed().as_secs_f64() * 1000.0;
            let t = std::time::Instant::now();
            let mut sc = scenery(&terrain, spec, (cx, cz));
            bake_static_lighting(&mut sc, &terrain, sun);
            scen += t.elapsed().as_secs_f64() * 1000.0;
            let t = std::time::Instant::now();
            let _ = build_chunk(&terrain, spec, (cx, cz), sun, Vec3::ZERO);
            total += t.elapsed().as_secs_f64() * 1000.0;
            n += 1;
        }
    }
    let n = n as f64;
    eprintln!(
        "per chunk: lattices {:.1} ms, scenery+bake {:.1} ms, whole build {:.1} ms",
        lat / n,
        scen / n,
        total / n
    );
}

/// Timing tool (see `docs/performance.md`). Flips the process-global
/// `ribbon::set_enabled`, so run it alone: `cargo test --release --
/// --ignored time_road_chunks --nocapture`, never with other tests.
#[test]
#[ignore]
fn time_road_chunks() {
    let terrain = Terrain::new(1000);
    let sun = sun_direction(20.0, 55.0);
    let spec = ChunkSpec::LOD0;
    for enabled in [false, true] {
        ribbon::set_enabled(enabled);
        let mut times = Vec::new();
        let mut verts = 0;
        for cx in 0..8 {
            for cz in 18..24 {
                let t = std::time::Instant::now();
                let mesh = build_chunk(&terrain, spec, (cx, cz), sun, Vec3::ZERO);
                times.push(t.elapsed().as_secs_f64() * 1000.0);
                verts += mesh.vertices.len();
            }
        }
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        eprintln!(
            "ribbon {enabled}: mean {mean:.1} ms  median {:.1}  p90 {:.1}  max {:.1}  ({} chunks, {verts} verts)",
            times[times.len() / 2], times[times.len() * 9 / 10], times[times.len() - 1], times.len()
        );
    }
    ribbon::set_enabled(true);
}

/// The road ribbon cuts the terrain grid along its outline; wherever a
/// cut cell meets an uncut one, every triangle edge must still be shared
/// by two triangles *by position*. A cell edge with one triangle is a
/// T-junction, and on a steep cut face its height error is decimetres -
/// a visible hairline crack. Matched at 2 mm; edges under 25 cm are
/// slivers where the outline crosses a grid line at a shallow angle (a
/// millimetre or so of position, ~1 mm of height) and are not cracks.
#[test]
fn a_road_corridor_leaves_no_t_junctions_in_the_real_mesh() {
    use std::collections::HashMap;
    type Cell = (i64, i64);
    let terrain = Terrain::new(1000);
    let sun = sun_direction(20.0, 55.0);
    let spec = ChunkSpec {
        scenery: false,
        ..ChunkSpec::LOD0
    };
    let key = |v: Vec3| -> Cell { ((v.x * 500.0).round() as i64, (v.z * 500.0).round() as i64) };
    let mut corridor_cells = 0;
    let (cx, cz) = road_chunk(&terrain, spec);
    for id in [(cx, cz), (cx, cz - 1), (cx - 1, cz)] {
        let mesh = build_chunk(&terrain, spec, id, sun, Vec3::ZERO);
        let (origin_x, origin_z) = (id.0 as f32 * spec.tile_size, id.1 as f32 * spec.tile_size);
        let mut edges: HashMap<(Cell, Cell), (u32, Vec3, Vec3)> = HashMap::new();
        for tri in mesh.indices.chunks(3) {
            for k in 0..3 {
                let a = mesh.vertices[tri[k] as usize].position;
                let b = mesh.vertices[tri[(k + 1) % 3] as usize].position;
                let (ka, kb) = (key(a), key(b));
                if ka != kb {
                    edges.entry((ka.min(kb), ka.max(kb))).or_insert((0, a, b)).0 += 1;
                }
            }
        }
        let on_border = |v: Vec3| {
            let (dx, dz) = (v.x - origin_x, v.z - origin_z);
            let edge = spec.tile_size;
            dx.abs() < 0.01
                || dz.abs() < 0.01
                || (dx - edge).abs() < 0.01
                || (dz - edge).abs() < 0.01
        };
        for (count, a, b) in edges.values() {
            let long = (*a - *b).length() > 0.25;
            assert!(
                *count == 2 || !long || (on_border(*a) && on_border(*b)),
                "chunk {id:?}: edge {a:?} -> {b:?} is used by {count} triangle(s)"
            );
        }
        corridor_cells += mesh.vertices.iter().filter(|v| v.color[3] < 230).count();
    }
    assert!(
        corridor_cells > 100,
        "the chosen chunks should contain a road"
    );
}

/// `height_bias_steepness_scale` exists because a flat `height_bias`
/// alone was measured to leave a real, large gap: the far ring's coarse
/// bilinear surface can sit more than ten metres *above* the true
/// heightfield on steep ground - see that field's doc comment for the
/// full reasoning. This pins that measurement down as a regression
/// test: if a future terrain change (a wider amplitude range, a new
/// archetype's ridge term) pushes the worst-case divergence past what
/// LOD1's bias budget (`height_bias` at zero steepness up to
/// `height_bias + height_bias_steepness_scale` at a vertical wall)
/// actually covers, the far ring would start poking through the near
/// ring again exactly like it did before this fix - silently, since
/// nothing else here would catch it.
#[test]
fn lod1s_height_bias_budget_covers_the_worst_measured_terrain_divergence() {
    let cell = ChunkSpec::LOD1.tile_size / ChunkSpec::LOD1.cells as f32;
    let lod1 = ChunkSpec::LOD1;
    let mut overall_max = 0.0f32;
    for seed in [1000u64, 7, 42, 99, 12345, 8675309, 2, 500000, 777, 55555] {
        let terrain = Terrain::new(seed);
        let extent = 900.0f32;
        let step = 3.0f32;
        let mut x = -extent;
        while x <= extent {
            let mut z = -extent;
            while z <= extent {
                let gx0 = (x / cell).floor() * cell;
                let gz0 = (z / cell).floor() * cell;
                let h00 = terrain.height(gx0, gz0);
                let h10 = terrain.height(gx0 + cell, gz0);
                let h01 = terrain.height(gx0, gz0 + cell);
                let h11 = terrain.height(gx0 + cell, gz0 + cell);
                let tx = (x - gx0) / cell;
                let tz = (z - gz0) / cell;
                let interp = h00 * (1.0 - tx) * (1.0 - tz)
                    + h10 * tx * (1.0 - tz)
                    + h01 * (1.0 - tx) * tz
                    + h11 * tx * tz;
                // Positive: the far ring's coarse surface sits above the
                // true ground, which is the only direction that can
                // poke through LOD0.
                let dev = interp - terrain.height(x, z);
                if dev > overall_max {
                    overall_max = dev;
                }
                z += step;
            }
            x += step;
        }
    }
    let bias_budget = lod1.height_bias + lod1.height_bias_steepness_scale;
    assert!(
        overall_max < bias_budget,
        "far ring's coarse surface diverged {overall_max}m above true ground, past LOD1's \
         {bias_budget}m bias budget (height_bias {} + height_bias_steepness_scale {}) - \
         it will poke through the near ring again",
        lod1.height_bias,
        lod1.height_bias_steepness_scale
    );
}

/// A whole chunk's scenery - terrain grid plus boulders, shrubs and any
/// trees rolled into it - must stay within the `u16` index space
/// `MeshBuilder` and `append` both rely on; see `mesh.rs`'s doc comment
/// on why chunk meshes share one buffer instead of one per feature.
#[test]
fn a_built_chunks_geometry_never_overflows_its_u16_index_space() {
    let terrain = Terrain::new(11);
    for radius in 0..6 {
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let mesh = build_chunk(
                    &terrain,
                    ChunkSpec::LOD0,
                    (dx, dz),
                    sun_direction(30.0, 60.0),
                    Vec3::ZERO,
                );
                assert!(
                    mesh.vertices.len() <= u16::MAX as usize + 1,
                    "chunk ({dx}, {dz}) built {} vertices, past the u16 index ceiling",
                    mesh.vertices.len()
                );
            }
        }
    }
}
