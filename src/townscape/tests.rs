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

/// Every building model builds, for buildings of every shape its uses
/// come in, and every surface of every building and prop is textured: none
/// is left in flat paint.
#[test]
fn every_building_and_prop_is_built_textured() {
    let paint = (crate::carmodel::material_alpha("paint").unwrap() * 255.0).round() as u8;
    let models = building::Models::load();
    let palette = palette::Palette::sample();
    for name in crate::carmodel::building_names() {
        let mut built = 0;
        for sample in building::samples(name) {
            let mut b = crate::mesh::MeshBuilder::new();
            building::build(&mut b, &sample, &palette, &models);
            assert!(
                !b.vertices.is_empty(),
                "{name} built nothing for {sample:?}"
            );
            assert!(
                b.vertices.iter().all(|v| v.color[3] != paint),
                "part of a {:?} from `{name}` is left untextured",
                sample.kind
            );
            built += 1;
        }
        assert!(built > 0, "nothing is built from `{name}`");
    }
    for name in crate::carmodel::prop_names() {
        let model = crate::carmodel::load_prop(name).unwrap();
        for part in [&model.body, &model.paint] {
            assert!(
                part.vertices.iter().all(|v| v.color[3] != paint),
                "part of the {name} prop is left untextured"
            );
        }
    }
}

/// Every prop the outskirts place is drawn from a model about the size of
/// the footprint it collides with, give or take a little - so nothing seen
/// can be driven through.
#[test]
fn every_prop_model_fills_its_footprint() {
    let models = outskirts::Models::load();
    let terrain = Terrain::new(2);
    let mut seen = 0;
    for prop in terrain.towns().iter().flat_map(|t| &t.props) {
        let model = models.get(prop.kind);
        let reach = Vec2::new(model.max.x.max(-model.min.x), model.max.z.max(-model.min.z));
        let ratio = reach / prop.half;
        assert!(
            ratio.min_element() > 0.75 && ratio.max_element() < 1.25,
            "a {:?}'s model reaches {reach} for a footprint of {}",
            prop.kind,
            prop.half
        );
        seen += 1;
    }
    assert!(seen > 0, "seed 2 has no props");
}
