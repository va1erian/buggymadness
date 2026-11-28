//! Tests for terrain adaptation under the towns' buildings.

use super::*;
use crate::world::settlements;

/// A seed's building footprints, from the towns along its circuit.
fn footprints_for(seed: u64) -> (Terrain, Vec<[Vec2; 4]>) {
    let terrain = Terrain::new(seed);
    let footprints = settlements::footprints(terrain.towns());
    (terrain, footprints)
}

fn overlay_hash(overlay: &Overlay) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hasher;
    let mut hasher = DefaultHasher::new();
    overlay.hash_into(&mut hasher);
    hasher.finish()
}

#[test]
fn adaptation_is_bit_for_bit_deterministic() {
    let (terrain, footprints) = footprints_for(2);
    assert!(!footprints.is_empty());
    let a = adapt(&terrain, &footprints);
    let b = adapt(&terrain, &footprints);
    assert!(
        !a.is_empty(),
        "padding real buildings left the overlay empty"
    );
    assert_eq!(
        overlay_hash(&a),
        overlay_hash(&b),
        "two adaptation runs against the same footprints produced different overlays"
    );
}

/// A pad's soft edge never eats into a neighbour's level interior: two
/// footprints side by side each keep their own floor flat.
#[test]
fn neighbouring_pads_keep_their_own_level_floors() {
    let terrain = Terrain::new(2);
    let at = |x: f32| {
        [
            Vec2::new(x - 4.0, -4.0),
            Vec2::new(x + 4.0, -4.0),
            Vec2::new(x + 4.0, 4.0),
            Vec2::new(x - 4.0, 4.0),
        ]
    };
    let (left, right) = (at(-4.5), at(4.5));
    let overlay = adapt(&terrain, &[left, right]);
    for (footprint, probe) in [(left, -7.0f32), (right, 7.0)] {
        let cell = overlay.get(probe, 0.0).expect("a pad cell");
        assert_eq!(
            cell.weight, 1.0,
            "the pad at x={probe} lost its full weight"
        );
        let corners = footprint.map(|c| terrain.height(c.x, c.y));
        let spread = corners.iter().cloned().fold(f32::MIN, f32::max)
            - corners.iter().cloned().fold(f32::MAX, f32::min);
        if spread <= TERRACE_HEIGHT_RANGE {
            let level = corners.iter().sum::<f32>() / 4.0;
            assert!((cell.height - level).abs() < 1e-4);
        }
    }
}

/// "Sample terrain at the footprint corners and choose one pad height" -
/// every cell inside a stamped, unterraced pad should carry exactly
/// that one height, not a gradient across the footprint.
#[test]
fn a_pads_interior_is_perfectly_flat() {
    let terrain = Terrain::new(2024);
    // A synthetic footprint well inside the arena and away from any
    // real terrain feature - this test is about the stamp's own shape,
    // not site selection, so it doesn't need a real settlement.
    let corners = [
        Vec2::new(-5.0, -5.0),
        Vec2::new(5.0, -5.0),
        Vec2::new(5.0, 5.0),
        Vec2::new(-5.0, 5.0),
    ];
    let mut overlay = Overlay::new();
    stamp_pad(&terrain, corners, &mut overlay);

    let expected = corners
        .iter()
        .map(|c| terrain.height(c.x, c.y))
        .sum::<f32>()
        / 4.0;
    for &(x, z) in &[(0.0, 0.0), (3.0, -2.0), (-4.0, 4.0)] {
        let cell = overlay
            .get(x, z)
            .unwrap_or_else(|| panic!("no cell stamped at ({x}, {z}), expected pad interior"));
        assert_eq!(cell.weight, 1.0, "an interior point should be full weight");
        assert!(
            (cell.height - expected).abs() < 1e-3,
            "interior height {} did not match the single pad height {expected}",
            cell.height
        );
    }
}

/// No footprint the adaptation pass is fed sits over water.
#[test]
fn no_footprint_fed_to_adaptation_sits_over_water() {
    let (terrain, footprints) = footprints_for(3);
    assert!(footprints.len() > 20, "too few footprints to judge this on");
    for footprint in &footprints {
        for corner in footprint {
            assert!(
                !terrain.is_underwater(corner.x, corner.y),
                "a footprint fed to terrain adaptation is underwater"
            );
        }
    }
}

#[test]
fn splitting_a_footprint_along_u_preserves_its_total_area() {
    let corners = [
        Vec2::new(0.0, 0.0),
        Vec2::new(20.0, 0.0),
        Vec2::new(20.0, 10.0),
        Vec2::new(0.0, 10.0),
    ];
    let (a, b) = split_along_u(corners);
    let area = |c: [Vec2; 4]| c[0].distance(c[1]) * c[1].distance(c[2]);
    assert!((area(a) + area(b) - area(corners)).abs() < 1e-3);
    assert!((area(a) - area(b)).abs() < 1e-3, "u-split should be even");
}

#[test]
fn splitting_a_footprint_along_v_preserves_its_total_area() {
    let corners = [
        Vec2::new(0.0, 0.0),
        Vec2::new(20.0, 0.0),
        Vec2::new(20.0, 10.0),
        Vec2::new(0.0, 10.0),
    ];
    let (a, b) = split_along_v(corners);
    let area = |c: [Vec2; 4]| c[0].distance(c[1]) * c[1].distance(c[2]);
    assert!((area(a) + area(b) - area(corners)).abs() < 1e-3);
    assert!((area(a) - area(b)).abs() < 1e-3, "v-split should be even");
}

/// A footprint whose corners are all level should never be terraced -
/// "terrace genuinely steep sites," not gently sloped or flat ones.
#[test]
fn a_flat_footprint_is_never_terraced() {
    assert_eq!(
        terrace_decision([10.0, 10.0, 10.0, 10.0], 8.0, 6.0, MAX_TERRACE_DEPTH),
        TerraceSplit::None
    );
    // Sloped, but within the tolerance - still one pad.
    assert_eq!(
        terrace_decision([10.0, 10.3, 10.5, 10.2], 8.0, 6.0, MAX_TERRACE_DEPTH),
        TerraceSplit::None
    );
}

/// A footprint whose corners genuinely disagree on height should
/// terrace, splitting along whichever axis carries the bigger
/// gradient - the issue's own "terrace genuinely steep sites rather
/// than forcing one pad."
#[test]
fn a_steep_footprint_terraces_along_its_steeper_axis() {
    // u- edge (corners 0, 3) low, u+ edge (corners 1, 2) high: the
    // gradient runs along u, so the split should cut across it.
    assert_eq!(
        terrace_decision([0.0, 5.0, 5.0, 0.0], 8.0, 6.0, MAX_TERRACE_DEPTH),
        TerraceSplit::AlongU
    );
    // v- edge (corners 0, 1) low, v+ edge (corners 2, 3) high.
    assert_eq!(
        terrace_decision([0.0, 0.0, 5.0, 5.0], 8.0, 6.0, MAX_TERRACE_DEPTH),
        TerraceSplit::AlongV
    );
}

/// Regardless of how steep, [`terrace_decision`] must stop once either
/// the depth cap or [`MIN_TERRACE_HALF`] says to - the closed-form
/// termination guarantee the recursion relies on.
#[test]
fn terracing_stops_at_the_depth_cap_and_the_minimum_half_extent() {
    let steep = [0.0, 5.0, 5.0, 0.0];
    assert_eq!(
        terrace_decision(steep, 8.0, 6.0, 0),
        TerraceSplit::None,
        "depth 0 should never split, however steep"
    );
    assert_eq!(
        terrace_decision(steep, MIN_TERRACE_HALF, 6.0, MAX_TERRACE_DEPTH),
        TerraceSplit::None,
        "a footprint already at the minimum half-extent should never split further"
    );
}

#[test]
fn smoothstep_has_zero_derivative_at_both_ends_of_its_ramp() {
    let eps = 1e-4;
    assert!((smoothstep(eps) - smoothstep(0.0)) / eps < 1e-2);
    assert!((smoothstep(1.0) - smoothstep(1.0 - eps)) / eps < 1e-2);
}
