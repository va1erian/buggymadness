//! Watertightness tests: the race circuit's chunks share every seam vertex exactly.

use super::*;
use crate::gfx::sun_direction;
use std::collections::{BTreeSet, HashMap};

/// Every chunk any part of the race circuit's corridor touches.
fn circuit_chunks(terrain: &Terrain, spec: ChunkSpec) -> BTreeSet<ChunkId> {
    let mut out = BTreeSet::new();
    let Some(circuit) = terrain.race_circuit() else {
        return out;
    };
    for pair in circuit.windows(2) {
        let steps = (pair[0].distance(pair[1]) / 4.0).ceil().max(1.0) as usize;
        for k in 0..steps {
            let p = pair[0].lerp(pair[1], k as f32 / steps as f32);
            for (dx, dz) in [
                (0.0, 0.0),
                (25.0, 0.0),
                (-25.0, 0.0),
                (0.0, 25.0),
                (0.0, -25.0),
            ] {
                out.insert(world_to_chunk(
                    spec.tile_size,
                    Vec3::new(p.x + dx, 0.0, p.y + dz),
                ));
            }
        }
    }
    out
}

/// An undirected edge between two positions quantised to a millimetre.
type EdgeKey = ((i64, i64), (i64, i64));

/// Edges used by only one triangle that are not on the chunk's border,
/// and edges used by more than two: holes and folds.
///
/// Over a tunnel or under a bridge the mesh has two layers at once: the
/// road, and the natural ground drawn over or under it
/// (`ribbon::Kind::Cover`). So folds are counted within a layer - a triangle
/// with a corner nearer the ground drawn there (`Terrain::cover_height`)
/// than the ground stamped is the cover. (At a deck's ends the ground
/// under it comes within a metre of the road, inside the slab.) Holes are still looked for across both, by position alone.
fn defects(terrain: &Terrain, mesh: &Mesh, min: Vec2, max: Vec2) -> (Vec<(Vec2, Vec2)>, usize) {
    let key = |p: Vec3| ((p.x * 1000.0).round() as i64, (p.z * 1000.0).round() as i64);
    let mut edges: HashMap<EdgeKey, usize> = HashMap::new();
    let mut big: HashMap<(bool, EdgeKey), usize> = HashMap::new();
    for tri in mesh.indices.chunks(3) {
        let vs: Vec<&Vertex> = tri.iter().map(|&i| &mesh.vertices[i as usize]).collect();
        // Skirt walls hang straight down; they are not surface.
        if vs.iter().any(|v| v.normal.y < -0.99) {
            continue;
        }
        let flat = |v: &Vertex| Vec2::new(v.position.x, v.position.z);
        let (a, b, c) = (flat(vs[0]), flat(vs[1]), flat(vs[2]));
        let area = (b - a).perp_dot(c - a).abs() * 0.5;
        let longest = a.distance(b).max(b.distance(c)).max(c.distance(a));
        // Overlap only matters where it is wider than a sliver: two copies
        // of a hair-thin triangle over identical vertices cannot even
        // z-fight visibly.
        if area > 1e-4 && 2.0 * area / longest.max(1e-6) > 0.012 {
            let cover = vs.iter().any(|v| {
                let p = v.position;
                let (road, under) = (terrain.height(p.x, p.z), terrain.cover_height(p.x, p.z));
                (road - under).abs() > 0.05 && (p.y - under).abs() < (p.y - road).abs()
            });
            for i in 0..3 {
                let (a, b) = (key(vs[i].position), key(vs[(i + 1) % 3].position));
                *big.entry((cover, (a.min(b), a.max(b)))).or_default() += 1;
            }
        }
        for i in 0..3 {
            let (a, b) = (key(vs[i].position), key(vs[(i + 1) % 3].position));
            if a == b {
                continue;
            }
            *edges.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    let on_border = |k: (i64, i64)| {
        let p = Vec2::new(k.0 as f32 / 1000.0, k.1 as f32 / 1000.0);
        (
            (p.x - min.x).abs() < 0.003,
            (p.x - max.x).abs() < 0.003,
            (p.y - min.y).abs() < 0.003,
            (p.y - max.y).abs() < 0.003,
        )
    };
    let mut open = Vec::new();
    let mut folds = 0;
    for (&(a, b), &count) in &edges {
        let length = Vec2::new((a.0 - b.0) as f32, (a.1 - b.1) as f32).length() / 1000.0;
        let layers = [false, true].map(|cover| big.get(&(cover, (a, b))).copied().unwrap_or(0));
        if layers.iter().any(|&count| count > 2) && length > 0.01 {
            folds += 1;
        }
        if count == 1 {
            let (ba, bb) = (on_border(a), on_border(b));
            let same_side = (ba.0 && bb.0) || (ba.1 && bb.1) || (ba.2 && bb.2) || (ba.3 && bb.3);
            if !same_side {
                open.push((
                    Vec2::new(a.0 as f32 / 1000.0, a.1 as f32 / 1000.0),
                    Vec2::new(b.0 as f32 / 1000.0, b.1 as f32 / 1000.0),
                ));
            }
        }
    }
    (open, folds)
}

fn check(seed: u64) {
    let terrain = Terrain::new(seed);
    let sun = sun_direction(20.0, 55.0);
    let spec = ChunkSpec {
        scenery: false,
        ..ChunkSpec::LOD0
    };
    let chunks = circuit_chunks(&terrain, spec);
    assert!(
        chunks.len() > 20,
        "seed {seed}: only {} circuit chunks",
        chunks.len()
    );
    let size = spec.tile_size;
    let mut meshes: HashMap<ChunkId, Mesh> = HashMap::new();
    let mut problems = Vec::new();
    for &id in &chunks {
        let mesh = build_chunk(&terrain, spec, id, sun, Vec3::ZERO);
        let min = Vec2::new(id.0 as f32 * size, id.1 as f32 * size);
        let (open, folds) = defects(&terrain, &mesh, min, min + Vec2::splat(size));
        // Millimetre slivers at the weld tolerance are sub-pixel at any
        // distance; a crack a centimetre long is not.
        // A hairline crack opens between two vertices a hair apart that
        // just missed the weld (see `ribbon::WELD_TOLERANCE`): sub-pixel,
        // and unavoidable for any weld threshold. A real hole has no such
        // pair at its ends.
        let points: Vec<Vec2> = mesh
            .vertices
            .iter()
            .map(|v| Vec2::new(v.position.x, v.position.z))
            .collect();
        let hairline = |e: Vec2| {
            points
                .iter()
                .any(|&p| p.distance(e) > 1e-4 && p.distance(e) < 0.003)
        };
        let open: Vec<(Vec2, Vec2)> = open
            .into_iter()
            .filter(|&(a, b)| a.distance(b) > 0.01 && !hairline(a) && !hairline(b))
            .collect();
        if !open.is_empty() || folds > 0 {
            problems.push(format!(
                "chunk {id:?}: {} open edges (first {:?}), {folds} folded",
                open.len(),
                open.first()
            ));
        }
        meshes.insert(id, mesh);
    }
    // Seams between neighbouring circuit chunks.
    for &(cx, cz) in &chunks {
        for (dx, dz) in [(1, 0), (0, 1)] {
            let other = (cx + dx, cz + dz);
            let (Some(a), Some(b)) = (meshes.get(&(cx, cz)), meshes.get(&other)) else {
                continue;
            };
            // Vertices on the seam, and (as partners) every vertex within
            // a hair of it: a partner a millimetre inside its own chunk
            // still closes the seam to a sub-pixel hairline.
            let seam = |mesh: &Mesh, within: f32| -> Vec<Vec2> {
                mesh.vertices
                    .iter()
                    .filter(|v| v.normal.y > -0.99)
                    .map(|v| v.position)
                    .filter(|p| {
                        if dx == 1 {
                            (p.x - (cx + 1) as f32 * size).abs() < within
                        } else {
                            (p.z - (cz + 1) as f32 * size).abs() < within
                        }
                    })
                    .map(|p| Vec2::new(p.x, p.z))
                    .collect()
            };
            for (from, to) in [
                (seam(a, 0.0005), seam(b, 0.003)),
                (seam(b, 0.0005), seam(a, 0.003)),
            ] {
                for &v in &from {
                    let v_on = if dx == 1 { v.y } else { v.x };
                    let nearest = to
                        .iter()
                        .map(|w| w.distance(v))
                        .fold(f32::INFINITY, f32::min);
                    let v = v_on;
                    if nearest > 0.006 {
                        problems.push(format!(
                            "seam ({cx},{cz})-{other:?}: vertex at {v} unmatched (nearest {nearest:.3})"
                        ));
                    }
                }
            }
        }
    }
    assert!(
        problems.is_empty(),
        "seed {seed}: {} defects:\n{}",
        problems.len(),
        problems
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// The race circuit's corridor is watertight: no hole inside any chunk it
/// runs through, and every neighbouring pair agrees on its seam.
#[test]
fn the_circuit_corridor_has_no_holes() {
    check(1000);
}

/// And where the lap passes over itself: the deck, the road under it and
/// the ground round both.
#[test]
fn a_crossing_corridor_has_no_holes() {
    check(18);
}

/// The same over more seeds; slow, run with `--ignored`.
#[test]
#[ignore]
fn the_circuit_corridor_has_no_holes_on_many_seeds() {
    for seed in [1, 2, 3, 7, 42, 4] {
        check(seed);
    }
}
