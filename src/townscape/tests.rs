//! Tests for the towns' meshes.

use super::*;

/// Every town on a seed turns into meshes, and none of them is too big for
/// one draw call or for `u16` indices.
#[test]
fn every_town_builds_into_meshes_that_fit_a_draw_call() {
    let terrain = Terrain::new(2);
    assert!(!terrain.towns().is_empty(), "seed 2 should have towns");
    let townscape = Townscape::build(&terrain);
    assert!(townscape.vertex_count() > 0);
    for section in &townscape.sections {
        assert!(
            section.mesh.vertices.len() < u16::MAX as usize,
            "a town mesh has {} vertices",
            section.mesh.vertices.len()
        );
        assert!(section.mesh.vertices.len() <= MESH_BUDGET + 4_000);
    }
    let first = &terrain.towns()[0];
    let eye = Vec3::new(first.centre.x, 0.0, first.centre.y);
    assert!(townscape.meshes_near(eye).count() > 0);
}
