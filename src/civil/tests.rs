//! Tests for the civil works meshes.

use super::*;

/// Every tunnel, bridge and closed side road is drawn, with sane geometry.
#[test]
fn every_structure_is_drawn() {
    let terrain = Terrain::new(3);
    let structures = terrain.structures();
    let mut counts = Vec::new();
    for structure in &structures.list {
        let mut batch = Batcher::new();
        if structure.is_tunnel() {
            tunnel::build(&mut batch, &terrain, structure);
        } else if structure.is_jump() {
            jump::build(&mut batch, &terrain, structure);
        } else {
            bridge::build(&mut batch, &terrain, structure);
        }
        counts.push(batch.vertex_count());
    }
    for fork in structures.closures() {
        let mut batch = Batcher::new();
        closure::build(&mut batch, &terrain, fork);
        counts.push(batch.vertex_count());
    }
    assert!(!counts.is_empty());
    assert!(counts.iter().all(|&n| n > 200), "{counts:?}");
}

/// A sign's disc and ring face the way they are asked to.
#[test]
fn a_disc_faces_where_it_is_told() {
    let mut builder = MeshBuilder::new();
    disc(&mut builder, Vec3::ZERO, Vec2::new(1.0, 0.0), 0.5, SIGN_RED);
    ring(
        &mut builder,
        Vec3::ZERO,
        Vec2::new(1.0, 0.0),
        (0.3, 0.5),
        SIGN_WHITE,
    );
    assert!(!builder.vertices.is_empty());
    for v in &builder.vertices {
        assert!(v.normal.x > 0.99, "{:?}", v.normal);
    }
}
