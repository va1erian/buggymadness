//! Tests for settlement siting and layout.

use super::*;
use crate::world::roads::{self, GRADED};

fn network_for(seed: u64) -> (Terrain, RoadNetwork) {
    let terrain = Terrain::new(seed);
    let network = roads::generate(&terrain, &GRADED);
    (terrain, network)
}

#[test]
fn generation_is_bit_for_bit_deterministic() {
    let (terrain, network) = network_for(2024);
    let a = generate(&terrain, &network, &GRADED);
    let b = generate(&terrain, &network, &GRADED);
    assert_eq!(
        a.len(),
        b.len(),
        "two runs picked a different number of settlements"
    );
    for (sa, sb) in a.iter().zip(b.iter()) {
        assert_eq!(sa.anchor, sb.anchor, "two runs picked different anchors");
        assert_eq!(
            sa.blocks.len(),
            sb.blocks.len(),
            "two runs kept a different number of blocks for the same anchor"
        );
    }
}

/// Every settlement's anchor must be a point actually on the network it
/// grew from - "every settlement connects to the network it grew from,"
/// checked directly rather than trusted from construction.
#[test]
fn every_settlement_anchor_lies_on_the_network_it_grew_from() {
    let mut checked_any = false;
    for seed in 0..8u64 {
        let (terrain, network) = network_for(seed * 401 + 13);
        for settlement in generate(&terrain, &network, &GRADED) {
            checked_any = true;
            let on_network = network.edges.iter().any(|edge| {
                edge.polyline
                    .windows(2)
                    .any(|pair| point_segment_distance(settlement.anchor, pair[0], pair[1]) < 1.0)
            });
            assert!(
                on_network,
                "settlement anchor {:?} is not within 1 m of any road edge",
                settlement.anchor
            );
        }
    }
    assert!(
        checked_any,
        "no settlement was generated across any tried seed"
    );
}

/// #34's own acceptance criterion: no parcel footprint overlaps the
/// road corridor it grew from or open water.
#[test]
fn no_parcel_footprint_overlaps_a_road_or_water() {
    let mut footprints_checked = 0usize;
    for seed in 0..8u64 {
        let (terrain, network) = network_for(seed * 401 + 13);
        let profile = &GRADED;
        let clearance = profile.half_width;
        for settlement in generate(&terrain, &network, profile) {
            for block in &settlement.blocks {
                for parcel in &block.parcels {
                    footprints_checked += 1;
                    for corner in &parcel.footprint {
                        assert!(
                            !terrain.is_underwater(corner.x, corner.y),
                            "a parcel footprint corner is underwater at {corner:?}"
                        );
                    }
                    assert!(
                        !overlaps_road_or_water(&terrain, &network, clearance, &parcel.footprint),
                        "a parcel footprint overlaps the road corridor it grew from"
                    );
                }
            }
        }
    }
    assert!(
        footprints_checked > 20,
        "too few parcel footprints checked ({footprints_checked}) to judge this on"
    );
}

#[test]
fn subdivide_terminates_and_never_exceeds_the_depth_cap() {
    let huge = Rect {
        centre_u: 0.0,
        centre_v: 0.0,
        half_u: 500.0,
        half_v: 500.0,
    };
    let parts = subdivide(huge, TARGET_FRONTAGE, MAX_SUBDIVIDE_DEPTH);
    assert!(!parts.is_empty());
    // 2^depth is the most pieces a full binary split could produce;
    // this is a sanity ceiling, not a tight bound.
    assert!(parts.len() <= (1 << MAX_SUBDIVIDE_DEPTH));
}

#[test]
fn subdivide_leaves_a_small_rect_untouched() {
    let small = Rect {
        centre_u: 0.0,
        centre_v: 0.0,
        half_u: 6.0,
        half_v: 6.0,
    };
    let parts = subdivide(small, TARGET_FRONTAGE, MAX_SUBDIVIDE_DEPTH);
    assert_eq!(
        parts.len(),
        1,
        "a rect already under target frontage should not split"
    );
}

#[test]
fn inset_past_the_rectangles_own_half_extent_returns_none() {
    let rect = Rect {
        centre_u: 0.0,
        centre_v: 0.0,
        half_u: 3.0,
        half_v: 3.0,
    };
    assert!(rect.inset(5.0).is_none());
    assert!(rect.inset(1.0).is_some());
}
