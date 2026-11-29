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

#[test]
fn a_pavement_follows_the_ground_but_never_climbs_a_bank() {
    use super::street::paving_height;
    // On the ground beside the road, a kerb's height up.
    assert!((paving_height(10.1, 10.0) - 10.19).abs() < 1e-5);
    assert!((paving_height(9.2, 10.0) - 9.29).abs() < 1e-5);
    // Into a bank: held near the road's level, so it runs under the ground
    // rather than floating over the slope.
    assert!(paving_height(14.0, 10.0) < 14.0);
    assert!(paving_height(14.0, 10.0) < 10.5);
}
