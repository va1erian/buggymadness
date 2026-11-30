//! Tests for prop models and materials: the built-in props read, a prop
//! keeps to its own parts, and a material marks what it covers.

use super::*;

#[test]
fn the_built_in_props_read_and_stand_on_the_ground() {
    for name in crate::carmodel::prop_names() {
        let model = load_prop(name).unwrap_or_else(|| panic!("no prop `{name}`"));
        assert!(!model.title.is_empty());
        assert!(
            model.min.y.abs() < 0.05 && model.max.y > 0.5,
            "{name} should stand on y = 0: {:?}..{:?}",
            model.min,
            model.max
        );
    }
}

#[test]
fn a_prop_has_no_suspension_and_only_its_own_parts() {
    let prop = |body: &str| parse_prop(&format!("prop-model 1\ntitle Test\n{body}"));
    assert!(prop("box half=1,1,1").is_ok());
    assert!(prop("suspension strut damper=0.2\nbox half=1,1,1").is_err());
    assert!(prop("part wheel\nbox half=1,1,1").is_err());
    assert!(prop("").is_err(), "a prop with no shapes");
    assert!(parse("prop-model 1\ntitle Test\nbox half=1,1,1").is_err());
    assert!(parse_prop(MINIMAL).is_err());
}

#[test]
fn a_material_marks_the_shapes_after_it_until_its_group_closes() {
    let model = parse_prop(
        "prop-model 1\ntitle Test\nbox half=1,1,1\ngroup\nmaterial timber\nbox half=1,1,1 at=3,0,0\nend\nbox half=1,1,1 at=6,0,0",
    )
    .unwrap();
    let alpha = |x: f32| {
        model
            .body
            .vertices
            .iter()
            .find(|v| (v.position.x - x).abs() < 0.5)
            .map(|v| v.color[3])
            .unwrap()
    };
    assert_eq!(alpha(0.0), 255);
    assert_eq!(alpha(3.0), (0.3f32 * 255.0).round() as u8);
    assert_eq!(alpha(6.0), 255);
    assert!(error_of("material timber").contains(&format!("line {}", line_after_minimal())));
}
