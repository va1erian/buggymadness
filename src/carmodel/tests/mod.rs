//! Tests for the car model language: the built-in models read, mistakes
//! are caught with their line, and placements put geometry where they say.

use macroquad::math::Vec3;

use super::*;

mod blocks;
mod props;

/// The least a model can be: everything required, one shape apiece. What
/// tests add goes into the `carrier` part, which a strut model leaves empty.
const MINIMAL: &str = "vehicle-model 1
title Test
suspension strut damper=0.2
anchor front_shock_top 0.5,0.2,-1.4
anchor rear_shock_top 0.5,0.2,1.4
part wheel
lathe  0,0.42 0.1,0.42
part wheel_far
lathe  0,0.42 0.1,0.42
part damper
rod r=0.02  0,0,0 0.2,0,0
part foot
rod r=0.02  0,0,0 0.05,0,0
part body
box half=0.1,0.1,0.1
part carrier
";

/// [`MINIMAL`] with `extra` added at the end, in the carrier part.
fn model(extra: &str) -> Model {
    let text = format!("{MINIMAL}{extra}");
    parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn error_of(extra: &str) -> String {
    match parse(&format!("{MINIMAL}{extra}")) {
        Ok(_) => panic!("`{extra}` should have been rejected"),
        Err(e) => e,
    }
}

/// The line `extra`'s first line lands on.
fn line_after_minimal() -> usize {
    MINIMAL.lines().count() + 1
}

/// What a test added: the carrier part's vertices.
fn built(model: &Model) -> &[macroquad::models::Vertex] {
    &model.part(Slot::Carrier).vertices
}

#[test]
fn the_built_in_models_read() {
    for car in Car::ALL {
        let model = parse(&car.built_in()).unwrap_or_else(|e| panic!("{}: {e}", car.name()));
        assert!(!model.title.is_empty());
        for slot in [Slot::Body, Slot::Paint, Slot::Wheel, Slot::WheelFar] {
            assert!(
                !model.part(slot).vertices.is_empty(),
                "{}: no {}",
                car.name(),
                slot.name()
            );
        }
    }
}

#[test]
fn a_model_needs_its_header_title_suspension_and_parts() {
    assert!(parse("").unwrap_err().contains("empty"));
    assert!(parse("title x\n").unwrap_err().contains("vehicle-model 1"));
    let without = |line: &str| MINIMAL.replace(line, "");
    assert!(parse(&without("title Test\n"))
        .unwrap_err()
        .contains("title"));
    assert!(parse(&without("suspension strut damper=0.2\n"))
        .unwrap_err()
        .contains("suspension"));
    assert!(parse(&without("anchor rear_shock_top 0.5,0.2,1.4\n"))
        .unwrap_err()
        .contains("rear_shock_top"));
    assert!(parse(&without("rod r=0.02  0,0,0 0.05,0,0\n"))
        .unwrap_err()
        .contains("foot"));
}

#[test]
fn mistakes_name_their_line() {
    let n = line_after_minimal();
    for (extra, says) in [
        ("tub r=0.1  0,0,0 1,0,0\n", "unknown statement `tub`"),
        ("tube r=0.1  0,0,0 nowhere\n", "no point called `nowhere`"),
        (
            "tube r=0.1 colour=red  0,0,0 1,0,0\n",
            "unknown argument `colour`",
        ),
        ("tube r=0.1 r=0.2  0,0,0 1,0,0\n", "`r` given twice"),
        ("tube  0,0,0 1,0,0\n", "`r` is required"),
        ("tube r=-1  0,0,0 1,0,0\n", "above zero"),
        ("tube r=0.1  0,0 1,0,0\n", "3 comma-separated"),
        ("colour mauve\n", "no colour called `mauve`"),
        (
            "box half=0.1,0.1,0.1 rot=wobble\n",
            "no point called `wobble`",
        ),
        ("part chassis\n", "no part called `chassis`"),
        ("end\n", "without a `group`"),
        ("use lamp\n", "nothing has been defined as `lamp`"),
        (
            "loft closed  | 0,0,0 1,0,0 0,1,0\n",
            "at least two sections",
        ),
        (
            "loft closed  | 0,0,0 1,0,0 0,1,0 | 0,0,1 1,0,1\n",
            "same number of points",
        ),
        ("loft  | z=0 0,0 1,0 | 0,1 1,1 1,2\n", "has no depth"),
    ] {
        let error = error_of(extra);
        assert!(error.starts_with(&format!("line {n}:")), "{extra}: {error}");
        assert!(error.contains(says), "{extra}: {error}");
    }
}

#[test]
fn a_name_is_given_once_and_never_a_keyword() {
    assert!(error_of("let a 1\npoint a 0,0,0\n").contains("not a new name"));
    assert!(error_of("let box 1\n").contains("not a new name"));
    assert!(error_of("let wheel_radius 1\n").contains("not a new name"));
}

#[test]
fn blocks_must_close() {
    assert!(error_of("group at=0,1,0\n").contains("no `end`"));
    assert!(error_of("define lamp\n").contains("no `end`"));
    assert!(error_of("define a\ndefine b\nend\nend\n").contains("cannot hold another"));
    // A definition that uses itself runs out of depth instead of the stack.
    let error = error_of("define a\nuse a\nend\nuse a\n");
    assert!(error.contains("nest too deep"), "{error}");
}

#[test]
fn values_read_names_products_offsets_and_mirrors() {
    let m = model(
        "let w 0.5
point p w,1,-2
anchor a ~p+0,0.5,0
anchor b p+w*2,0,0
",
    );
    assert_eq!(m.anchor("a"), Some(Vec3::new(-0.5, 1.5, -2.0)));
    assert_eq!(m.anchor("b"), Some(Vec3::new(1.5, 1.0, -2.0)));
}

#[test]
fn indented_lines_continue_a_statement_unless_they_start_one() {
    let wrapped = model("sweep r=0.01\n  0,0,0 1,0,0\n  2,0,0\n");
    let flat = model("sweep r=0.01  0,0,0 1,0,0 2,0,0\n");
    assert_eq!(built(&wrapped).len(), built(&flat).len());
    // An indented keyword starts a statement of its own: a group's body.
    let grouped = model("group at=1,0,0\n  sweep r=0.01  0,0,0 1,0,0 2,0,0\nend\n");
    assert_eq!(built(&grouped).len(), built(&flat).len());
}

/// A mirrored shape is the shape plus its exact mirror image, with every
/// triangle still wound to face the way its vertices' normals say.
#[test]
fn mirror_adds_a_mirror_image_facing_out() {
    let once = model("poly  0.2,0,0 0.4,0,0 0.4,0.2,0 normal=0,0,1\n");
    let both = model("poly mirror  0.2,0,0 0.4,0,0 0.4,0.2,0 normal=0,0,1\n");
    let (one, two) = (built(&once), built(&both));
    assert_eq!(two.len(), one.len() * 2);
    for (a, b) in one.iter().zip(&two[one.len()..]) {
        assert_eq!(b.position, a.position * Vec3::new(-1.0, 1.0, 1.0));
    }
    let b = both.part(Slot::Carrier);
    for t in b.indices.as_chunks::<3>().0 {
        let [p, q, r] = [0, 1, 2].map(|k| b.vertices[t[k] as usize].position);
        let winding = (q - p).cross(r - p);
        let normal = b.vertices[t[0] as usize].normal.truncate();
        assert!(winding.dot(normal) > 0.0, "a triangle faces inwards");
    }
}

#[test]
fn around_spins_copies_round_the_axis() {
    let m = model("poly around=4  0,1,0 0.1,1,0 0.1,1,0.1 normal=0,1,0\n");
    let v = built(&m);
    assert_eq!(v.len(), 12);
    // Every copy stays at radius 1 from the X axis, a quarter turn apart.
    for p in v.iter().map(|v| v.position) {
        assert!((p.y.hypot(p.z) - 1.0).abs() < 0.01, "{p}");
    }
    assert!(v.iter().any(|v| v.position.z > 0.99));
    assert!(v.iter().any(|v| v.position.y < -0.99));
}

#[test]
fn groups_place_their_shapes_and_anchors() {
    let m = model(
        "group at=0,-1,0 scale=2 rot=0,90,0
  anchor tip 1,0,0
  rod r=0.1  0,0,0 1,0,0
end
",
    );
    // A quarter turn about Y takes +X to -Z; the scale doubles it.
    let tip = m.anchor("tip").unwrap();
    assert!((tip - Vec3::new(0.0, -1.0, -2.0)).length() < 1e-4, "{tip}");
    let reach = built(&m)
        .iter()
        .map(|v| v.position.z)
        .fold(f32::MAX, f32::min);
    assert!((reach + 2.0).abs() < 1e-3, "{reach}");
}

#[test]
fn a_definition_is_built_wherever_it_is_used() {
    let m = model(
        "define stud
  rod r=0.01  0,0,0 0,0.1,0
end
use stud at=1,0,0
use stud at=-1,0,0 mirror
",
    );
    let one = model("rod r=0.01  0,0,0 0,0.1,0\n");
    assert_eq!(built(&m).len(), built(&one).len() * 3);
    let xs: Vec<f32> = built(&m).iter().map(|v| v.position.x).collect();
    assert!(xs.iter().any(|&x| x > 0.95) && xs.iter().any(|&x| x < -0.95));
}

#[test]
fn paint_shapes_go_to_the_paint_part_in_white() {
    let m = model("colour 0.2,0.3,0.4\nbox paint half=0.1,0.1,0.1\n");
    let paint = &m.part(Slot::Paint).vertices;
    assert!(!paint.is_empty());
    assert!(paint.iter().all(|v| v.color == [255, 255, 255, 255]));
}

#[test]
fn every_shape_builds_finite_unit_normals() {
    let m = model(
        "tube r=0.1  0,0,0 1,0,0
rod r=0.1 r_to=0.05  0,0,0 0,1,0
sweep r=0.05 bend=0.2  0,0,0 1,0,0 1,1,0
sweep r=0.05 closed  0,0,0 1,0,0 1,1,0
hoop normal=0,0,1 radius=0.2 r=0.02
lathe axis=0,1,0 arc=0,90  0,0.1 0.1,0.2 0.2,0
box half=0.1,0.2,0.3 bevel=0.02 rot=10,20,30
box half=0.1,0.2,0.3
bar 0,0,0 0,0,1 w=0.1 t=0.05 w_to=0.05 up=1,0,0 face=white end=white
poly  0,0,0 1,0,0 1,1,0 0,1,0
loft closed caps smooth half
  | z=0 0,0 0.5,0 0.5,0.5 0,0.5
  | z=1 0,0 0.4,0 0.4,0.4 0,0.4
",
    );
    let b = m.part(Slot::Carrier);
    assert!(b.indices.iter().all(|&i| (i as usize) < b.vertices.len()));
    for v in &b.vertices {
        assert!(v.position.is_finite());
        let n = v.normal.truncate().length();
        assert!((n - 1.0).abs() < 0.02, "normal length {n}");
    }
}

/// An `_aim` anchor is a direction: a group turns it but does not move or
/// scale it.
#[test]
fn aim_anchors_turn_but_do_not_move() {
    let m = model(
        "group at=0,-0.6,0 scale=1.3 rot=0,90,0
  anchor exhaust_tip 0,0,1
  anchor exhaust_aim 0,0,1
end
",
    );
    let aim = m.anchor("exhaust_aim").unwrap();
    assert!((aim - Vec3::X).length() < 1e-5, "{aim}");
    let tip = m.anchor("exhaust_tip").unwrap();
    assert!((tip - Vec3::new(1.3, -0.6, 0.0)).length() < 1e-5, "{tip}");
}

/// What a group or a definition sets is put back when it closes.
#[test]
fn groups_and_definitions_keep_their_settings_to_themselves() {
    let m = model(
        "colour 0.2,0.2,0.2
define dark
  colour 0.9,0.9,0.9
  part paint
end
use dark
group
  colour 0.5,0.5,0.5
end
poly  0,0,0 1,0,0 1,1,0
",
    );
    let v = built(&m);
    assert!(!v.is_empty(), "the poly went to another part");
    assert!(v.iter().all(|v| v.color[0] == 51), "{:?}", v[0].color);
}

#[test]
fn unclosed_blocks_name_the_line_they_opened_on() {
    let n = line_after_minimal();
    assert!(error_of("define lamp\n").starts_with(&format!("line {n}:")));
    let error = error_of("box half=0.1,0.1,0.1\ngroup at=0,1,0\n");
    assert!(error.starts_with(&format!("line {}:", n + 1)), "{error}");
}

/// Shapes and copies too big for a part are refused before they are built,
/// never overflowing the `u16` indices on the way.
#[test]
fn oversized_shapes_are_refused_not_built() {
    for extra in [
        "sweep r=0.1 sides=256 steps=256 bend=0.1  0,0,0 1,0,0 1,1,0\n",
        "rod r=0.01 sides=256 around=256  0,0,0 1,0,0\n",
        "group around=256 mirror\n  rod r=0.01 sides=64  0,0,0 1,0,0\nend\n",
    ] {
        let error = error_of(extra);
        assert!(error.contains("vertices"), "{extra}: {error}");
    }
}

/// A car whose parts each fit but which together overflow one mesh is
/// refused too, since the CPU path draws a whole car as one.
#[test]
fn a_car_too_big_for_one_mesh_is_refused() {
    let error = error_of("part paint\nrod r=0.01 sides=60 around=175  0,0,0 1,0,0\n");
    assert!(error.contains("one mesh"), "{error}");
}

#[test]
fn numbers_stay_finite() {
    assert!(error_of("let a 1e30*1e30\n").contains("too large"));
}
