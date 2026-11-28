//! Tests for terrain adaptation under settlements.

use super::*;
use crate::world::roads::{self, GRADED};
use crate::world::settlements;

fn settlements_for(seed: u64) -> (Terrain, Vec<Settlement>) {
    let terrain = Terrain::new(seed);
    let network = roads::generate(&terrain, &GRADED);
    let settlements = settlements::generate(&terrain, &network, &GRADED);
    (terrain, settlements)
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
    let (terrain, settlements) = settlements_for(2024);
    let a = adapt(&terrain, &settlements);
    let b = adapt(&terrain, &settlements);
    assert_eq!(
        overlay_hash(&a),
        overlay_hash(&b),
        "two adaptation runs against the same settlements produced different overlays"
    );
}

#[test]
fn adapting_a_real_settlement_actually_writes_something() {
    let mut found_parcels = false;
    for seed in 0..8u64 {
        let (terrain, settlements) = settlements_for(seed * 401 + 13);
        if settlements.iter().any(|s| !s.blocks.is_empty()) {
            found_parcels = true;
            let overlay = adapt(&terrain, &settlements);
            assert!(
                !overlay.is_empty(),
                "adapting a settlement with real blocks left the overlay empty"
            );
        }
    }
    assert!(
        found_parcels,
        "no seed tried produced a settlement with any blocks"
    );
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

/// No parcel footprint the adaptation pass reads has already been
/// allowed to overlap a road corridor or open water -
/// `crate::world::settlements` guarantees that before this pass ever
/// runs (its own `no_parcel_footprint_overlaps_a_road_or_water` test
/// checks it directly) - so nothing here should ever be asked to pad
/// over water. Checked here as a real regression test against this
/// module's own input rather than trusted from that guarantee alone.
#[test]
fn no_footprint_fed_to_adaptation_sits_over_water() {
    let mut footprints_checked = 0usize;
    for seed in 0..8u64 {
        let (terrain, settlements) = settlements_for(seed * 401 + 13);
        for settlement in &settlements {
            for block in &settlement.blocks {
                for parcel in &block.parcels {
                    footprints_checked += 1;
                    for corner in &parcel.footprint {
                        assert!(
                            !terrain.is_underwater(corner.x, corner.y),
                            "a parcel footprint fed to terrain adaptation is underwater"
                        );
                    }
                }
            }
        }
    }
    assert!(
        footprints_checked > 20,
        "too few footprints checked ({footprints_checked}) to judge this on"
    );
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
/// termination guarantee `crate::world::settlements::subdivide` makes
/// for its own recursive split, checked here the same way.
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
