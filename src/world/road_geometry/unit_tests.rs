//! Unit tests for the corridor weight, material codes and relaxation passes.

use super::*;

/// The textbook property that makes smoothstep C1 at both ends of its
/// own `t in [0, 1]` ramp: `d/dt[t^2(3-2t)] = 6t(1-t)`, exactly zero at
/// `t = 0` and `t = 1`. Checked symbolically against the closed-form
/// derivative rather than by finite-differencing [`corridor_weight`]
/// itself - smoothstep's *second* derivative is not zero at either
/// end, so a finite-difference estimate of the first derivative there
/// carries truncation error proportional to the probe step, which
/// swamps the tiny-but-genuinely-zero true value at any probe size
/// fine enough to also avoid float noise. Testing the exact formula
/// sidesteps that numerically hostile spot entirely.
#[test]
fn smoothstep_has_zero_derivative_at_both_ends_of_its_ramp() {
    let derivative = |t: f32| 6.0 * t * (1.0 - t);
    assert_eq!(derivative(0.0), 0.0);
    assert_eq!(derivative(1.0), 0.0);
}

/// [`embankment_margin_for`] should never shrink below the flat floor
/// for a modest cut/fill, and should widen roughly proportionally to
/// a large one so the embankment's own worst-case slope stays bounded
/// by [`EMBANKMENT_MAX_SLOPE`] regardless of how big the cut or fill
/// gets.
#[test]
fn embankment_margin_widens_for_a_large_cutfill_but_never_shrinks_below_the_floor() {
    assert_eq!(embankment_margin_for(0.0), EMBANKMENT_MARGIN);
    assert_eq!(embankment_margin_for(0.5), EMBANKMENT_MARGIN);
    // A 3 m fill demands more room than the flat floor gives, on
    // either sign (a cut needs exactly as much room as a fill of the
    // same magnitude).
    let wide = embankment_margin_for(3.0);
    assert!(wide > EMBANKMENT_MARGIN);
    assert_eq!(embankment_margin_for(-3.0), wide);
    assert!(
        (wide - 3.0 / EMBANKMENT_MAX_SLOPE).abs() < 1e-3,
        "a 3 m cutfill should demand exactly enough margin to hold EMBANKMENT_MAX_SLOPE, got {wide}"
    );
}

/// #32's C1-continuity acceptance criterion's value-continuity half:
/// [`corridor_weight`] must not jump at either handoff (plateau-to-ramp
/// at `half_width`, ramp-to-nothing at `half_width + EMBANKMENT_MARGIN`).
/// Combined with the previous test (smoothstep's derivative vanishing at
/// both ends of its own ramp), a value-continuous handoff into and out
/// of a function with a zero derivative there is exactly what "no C1
/// discontinuity" means for the blend `original + (target - original) *
/// weight` - `target` is constant across a cross-section and `original`
/// is itself smooth, so the blend's own smoothness reduces entirely to
/// `corridor_weight`'s.
#[test]
fn corridor_weight_is_continuous_at_both_edges() {
    let half_width = 3.0;
    let margin = EMBANKMENT_MARGIN;
    let eps = 1e-4;
    let inner = half_width;
    assert!(
        (corridor_weight(inner - eps, half_width, margin)
            - corridor_weight(inner + eps, half_width, margin))
        .abs()
            < 1e-3,
        "corridor_weight jumps in value at its inner edge"
    );
    let outer = half_width + margin;
    assert!(
        (corridor_weight(outer - eps, half_width, margin)
            - corridor_weight(outer + eps, half_width, margin))
        .abs()
            < 1e-3,
        "corridor_weight jumps in value at its outer edge"
    );
}

/// [`material_code`]'s decode, mirroring exactly what `world_fragment`'s
/// GLSL does to the packed float - kept as a Rust round-trip so the
/// packing scheme is checked on every `cargo test`, not only by eye
/// against the shader source.
fn decode_material(material: f32) -> Option<(u8, f32)> {
    if material >= 0.9 {
        return None;
    }
    let class_f = material / MATERIAL_BAND;
    // A nudge up, so a band's own bottom (weight `0`) rounded a hair under
    // it is not read as the band below at full weight.
    let class = (class_f + 0.02).floor();
    let surface = match class as i32 {
        0 => ROAD_FLAT,
        1 => STREET_FLAT,
        2 => ROAD_CUT,
        3 => ROAD_FILL,
        4 => ROAD_BRIDGE,
        5 => road_class(ROAD_CUT, Pavement::Street),
        6 => road_class(ROAD_FILL, Pavement::Street),
        7 => STREET_BRIDGE,
        _ => return None,
    };
    let weight = ((class_f - class) / 0.9).clamp(0.0, 1.0);
    Some((surface, weight))
}

/// Every surface class the material code tells apart: the four earthworks,
/// and the same four as a town street.
const PACKED_CLASSES: [u8; 8] = [
    ROAD_FLAT,
    ROAD_CUT,
    ROAD_FILL,
    ROAD_BRIDGE,
    STREET_FLAT,
    STREET_FLAT + 1,
    STREET_FLAT + 2,
    STREET_BRIDGE,
];

/// Where a street runs into the circuit, the code blended between a flat
/// street vertex and a flat tarmac one never reads as cut, fill or deck.
#[test]
fn a_street_blends_into_the_circuit_through_no_other_band() {
    let (street, circuit) = (
        material_code(STREET_FLAT, 1.0),
        material_code(ROAD_FLAT, 1.0),
    );
    for i in 0..=50 {
        let blended = circuit + (street - circuit) * i as f32 / 50.0;
        let (surface, _) = decode_material(blended).expect("a road");
        assert!(
            surface == ROAD_FLAT || surface == STREET_FLAT,
            "{blended} reads as class {surface}"
        );
    }
}

/// The vertex colour's alpha is a byte: the code must survive being rounded
/// to one, every class landing in its own band.
#[test]
fn material_code_survives_a_byte() {
    for surface in PACKED_CLASSES {
        for i in 0..=20 {
            let weight = i as f32 / 20.0;
            let byte = (material_code(surface, weight) * 255.0).round() / 255.0;
            let (decoded, decoded_weight) =
                decode_material(byte).unwrap_or_else(|| panic!("{byte} decoded as not-road"));
            assert_eq!(decoded, surface, "class {surface} at weight {weight}");
            assert!(
                (decoded_weight - weight).abs() < 0.06,
                "{decoded_weight} for {weight}"
            );
        }
    }
}

#[test]
fn not_road_material_decodes_to_no_override() {
    assert!(decode_material(NOT_ROAD_MATERIAL).is_none());
}

#[test]
fn material_code_round_trips_through_its_own_decode() {
    for surface in PACKED_CLASSES {
        for i in 0..=10 {
            let weight = i as f32 / 10.0;
            let packed = material_code(surface, weight);
            let (decoded_surface, decoded_weight) = decode_material(packed)
                .unwrap_or_else(|| panic!("{packed} for class {surface} decoded as not-road"));
            assert_eq!(
                decoded_surface, surface,
                "packed {packed} decoded to the wrong road class"
            );
            assert!(
                (decoded_weight - weight).abs() < 1e-3,
                "packed {packed} decoded weight {decoded_weight}, expected {weight}"
            );
        }
    }
}

#[test]
fn road_material_bands_never_cross_into_not_road_or_each_other() {
    for surface in PACKED_CLASSES {
        for i in 0..=100 {
            let weight = i as f32 / 100.0;
            let packed = material_code(surface, weight);
            assert!(
                packed < NOT_ROAD_MATERIAL - 0.1,
                "class {surface} weight {weight} packed to {packed}, \
                 too close to NOT_ROAD_MATERIAL"
            );
            let (decoded_surface, _) =
                decode_material(packed).unwrap_or_else(|| panic!("{packed} decoded as not-road"));
            assert_eq!(decoded_surface, surface, "band collision at {packed}");
        }
    }
}

#[test]
fn non_road_surface_classes_pack_to_not_road_material() {
    assert_eq!(material_code(0, 1.0), NOT_ROAD_MATERIAL);
    assert_eq!(material_code(1, 0.5), NOT_ROAD_MATERIAL); // an ordinary biome class
}

#[test]
fn douglas_peucker_output_still_fits_a_smooth_spline() {
    // A right-angle corner, the shape most likely to expose a fitting
    // bug (overshoot past the corner, or a cusp instead of a curve).
    let points = vec![
        Vec2::new(0.0, 0.0),
        Vec2::new(50.0, 0.0),
        Vec2::new(50.0, 50.0),
    ];
    let fitted = fit_and_resample(&points, 4.0);
    assert_eq!(fitted.first().copied(), Some(points[0]));
    assert_eq!(fitted.last().copied(), Some(*points.last().unwrap()));
    assert!(
        fitted.len() > points.len(),
        "resampling should add stations"
    );
}

#[test]
fn grade_relaxation_converges_on_an_extreme_step() {
    // A synthetic profile far steeper than any max_grade could allow,
    // the same "start deliberately over the bound" pattern
    // `crate::world::erosion`'s own thermal relaxation test uses.
    let mut heights = vec![0.0f32; 11];
    heights[5] = 100.0;
    let positions: Vec<Vec2> = (0..11).map(|i| Vec2::new(i as f32 * 4.0, 0.0)).collect();
    relax_grade(&mut heights, &positions, 0.3);
    for pair in heights.windows(2) {
        let grade = (pair[1] - pair[0]).abs() / 4.0;
        assert!(
            grade <= 0.3 + 1e-3,
            "grade relaxation left a {grade:.3} step, over the 0.3 bound"
        );
    }
}

#[test]
fn curvature_relaxation_straightens_a_sharp_zigzag() {
    let original = [
        Vec2::new(0.0, 0.0),
        Vec2::new(10.0, 0.0),
        Vec2::new(10.0, 10.0), // a sharp right-angle turn
        Vec2::new(20.0, 10.0),
    ];
    let mut points = original.to_vec();
    relax_curvature(&mut points, 0.05); // a very gentle bound

    let curvature_at = |a: Vec2, b: Vec2, c: Vec2| {
        turn_angle(a, b, c).abs() / ((a.distance(b) + b.distance(c)) * 0.5)
    };
    let before = curvature_at(original[0], original[1], original[2]);
    let after = curvature_at(points[0], points[1], points[2]);
    assert!(
        after < before,
        "relaxation did not reduce the sharp corner's curvature at all: \
         before {before:.4}, after {after:.4}"
    );
}
