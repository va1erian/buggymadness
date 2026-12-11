//! Tests for a cave's mesh: modest, and under the hill.

use super::*;
use crate::terrain::{Terrain, HILL_REACH};

/// A cave's rock is a few tens of thousands of triangles at most, every
/// vertex under the hill by more than [`HILL_REACH`].
#[test]
fn a_caves_mesh_is_modest_and_stays_under_the_hill() {
    let terrain = Terrain::new(16);
    let tunnel = terrain
        .structures()
        .tunnels()
        .find(|t| t.cave.is_some())
        .expect("seed 16 has a cave");
    let bore = tunnel.cave.as_ref().unwrap();
    let samples = nets::Samples::new(bore);
    let (mut triangles, mut first) = (0, 0);
    while first + 1 < samples.n[0] {
        let (points, quads) = nets::slab(&samples, first);
        triangles += quads.len() * 2;
        for p in &points {
            let world = bore.frames.world(p.x, p.y, p.z);
            let hill = terrain.natural_height(world.x, world.z);
            assert!(
                world.y < hill - HILL_REACH,
                "a vertex of the cave {:.2} m under the hill",
                hill - world.y
            );
        }
        first += 10;
    }
    assert!(triangles > 2_000, "only {triangles} triangles of cave");
    assert!(triangles < 60_000, "{triangles} triangles of cave");
    let mut batch = Batcher::new();
    build(&mut batch, tunnel);
    assert!(batch.vertex_count() > 1_000);
}
