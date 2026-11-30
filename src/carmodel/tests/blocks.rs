//! Tests for what buildings brought to the language: sums and quotients,
//! `row`, `stack`, `if`, window panes, and building models built from the
//! sizes the game gives them.

use super::*;
use crate::carmodel::interp::{parse_building, MATERIALS};

/// A prop made of `body`, after the header and a title.
fn prop(body: &str) -> Result<PropModel, String> {
    parse_prop(&format!("prop-model 1\ntitle Test\n{body}"))
}

/// The x of the middle of every box in `model`'s body, in order.
fn box_centres(model: &PropModel) -> Vec<f32> {
    let per_box = prop("box half=1,1,1").unwrap().body.vertices.len();
    model
        .body
        .vertices
        .chunks(per_box)
        .map(|c| {
            let (lo, hi) = c.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| {
                (lo.min(v.position.x), hi.max(v.position.x))
            });
            (lo + hi) * 0.5
        })
        .collect()
}

#[test]
fn numbers_add_subtract_divide_and_take_remainders() {
    let model = prop("let a 3\nlet b a+2*4-1\nlet c b/2\nlet d 7%3\nlet e -a-1e-1\nbox half=1,1,1 at=b+c+d+e,0,0")
        .unwrap();
    // b = 10, c = 5, d = 1, e = -3.1
    assert!((box_centres(&model)[0] - 12.9).abs() < 1e-4);
    let scaled = prop(
        "let r 2
box half=1,1,1 at=r*1e-1+r*2.5e+0,0,0",
    )
    .unwrap();
    assert!(
        (box_centres(&scaled)[0] - 5.2).abs() < 1e-4,
        "exponents after a name"
    );
    assert!(prop("let a 1/0").is_err());
    assert!(prop("let a 1%0").is_err());
}

#[test]
fn a_point_offset_is_only_for_a_points_name() {
    let model = prop("let hx 2\npoint p 1,0,0\nbox half=0.1,0.1,0.1 at=hx+1,0,0\nbox half=0.1,0.1,0.1 at=p+1,0,0").unwrap();
    let centres = box_centres(&model);
    assert!((centres[0] - 3.0).abs() < 1e-4, "a sum: {centres:?}");
    assert!((centres[1] - 2.0).abs() < 1e-4, "an offset: {centres:?}");
}

#[test]
fn a_row_spreads_its_copies_evenly_and_numbers_them() {
    let model = prop(
        "row from=-5,0,0 to=5,0,0 pitch=3 margin=1\n  box half=0.1,0.1,0.1 at=index*0.01,0,0\nend",
    )
    .unwrap();
    // floor((10 - 1) / 3) = 3 copies, in the middle of thirds of the way,
    // each nudged by its own index.
    let centres = box_centres(&model);
    let expected = [-10.0 / 3.0, 0.01, 10.0 / 3.0 + 0.02];
    assert_eq!(centres.len(), 3);
    for (got, want) in centres.iter().zip(expected) {
        assert!((got - want).abs() < 1e-4, "{centres:?}");
    }
    let spaced =
        prop("row from=0,0,0 to=8,0,0 count=4\n  box half=0.1,0.1,0.1 at=spacing,0,0\nend")
            .unwrap();
    assert!(
        (box_centres(&spaced)[0] - 3.0).abs() < 1e-4,
        "spacing 2 plus the first at 1"
    );
}

#[test]
fn a_stack_steps_and_an_if_chooses() {
    let model = prop(
        "stack count=3 step=2,0,0\n  if index > 0.5\n    box half=0.1,0.1,0.1\n  else\n    box half=0.1,0.1,0.1 at=0,0,0\n    box half=0.1,0.1,0.1 at=0,0,0\n  end\nend",
    )
    .unwrap();
    assert_eq!(
        box_centres(&model).len(),
        4,
        "two for the first, one each after"
    );
    assert!(prop("if 1\nbox half=1,1,1\nelse\nelse\nend").is_err());
    assert!(prop("else").is_err());
    assert!(prop("if 1\nbox half=1,1,1").is_err(), "no `end`");
    assert!(prop("if 1 = 2\nend").is_err());
}

#[test]
fn glass_is_only_a_pane_and_a_pane_has_its_own_uv_only_as_glass() {
    assert!(prop("material glass\nbox half=1,1,1").is_err());
    let window = prop("material glass\npane size=1,2").unwrap();
    let uv: Vec<_> = window
        .body
        .vertices
        .iter()
        .map(|v| (v.uv.x, v.uv.y))
        .collect();
    assert_eq!(uv, [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
    let door = prop("material timber\npane size=1,2").unwrap();
    assert!(door
        .body
        .vertices
        .iter()
        .all(|v| v.uv == macroquad::math::Vec2::ONE));
}

#[test]
fn a_building_is_built_from_the_sizes_it_is_given() {
    let model = parse_building(
        "building-model 1\ntitle Shed\nmaterial wall\ncolour wall\nbox half=hx,1,hz",
    )
    .unwrap();
    let build = |hx: f32| {
        model
            .build(
                &[("hx", hx), ("hz", 2.0)],
                &[("wall", Vec3::ONE)],
                &[("wall", 0.7)],
            )
            .unwrap()
    };
    let (title, small) = build(3.0);
    let (_, large) = build(6.0);
    assert_eq!(title, "Shed");
    let reach = |m: &MeshBuilder| {
        m.vertices
            .iter()
            .map(|v| v.position.x)
            .fold(0.0f32, f32::max)
    };
    assert_eq!((reach(&small), reach(&large)), (3.0, 6.0));
    assert_eq!(small.vertices[0].color[3], (0.7f32 * 255.0).round() as u8);
    // Without the sizes it needs, or with a car's parts, it fails.
    assert!(model.build(&[], &[], &[]).is_err());
    assert!(parse_building("building-model 1\ntitle A\npart wheel")
        .unwrap()
        .build(&[], &[], &[])
        .is_err());
    assert!(parse_prop("building-model 1\ntitle A\nbox half=1,1,1").is_err());
}

/// The materials are whole twentieths, each its own - what the town
/// shader tells them apart by.
#[test]
fn every_material_is_its_own_twentieth() {
    let mut seen = Vec::new();
    for (name, alpha) in MATERIALS {
        let code = alpha * 20.0;
        assert!((code - code.round()).abs() < 1e-4, "{name}");
        assert!(!seen.contains(&code.round()), "{name}");
        seen.push(code.round());
    }
    assert!(error_of("material timber").contains("material"));
}
