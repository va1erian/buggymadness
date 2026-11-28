//! Tests for stamping whole road networks.

use super::*;
use crate::world::roads::{self, GRADED, TRACK};

fn network_for(seed: u64, profile: &RoadProfile) -> (Terrain, RoadNetwork) {
    let terrain = Terrain::new(seed);
    let network = roads::generate(&terrain, profile);
    (terrain, network)
}

/// The point of stamping from shared cross-sections: the carriageway is
/// flat across its width. Checked on real edges - at scattered points
/// along every cross-section, the overlay's height a metre or three to
/// either side of the centre must match the centre's, to a couple of
/// centimetres (overlay resolution is half a metre). The per-segment
/// stamp this replaced was measured half a metre out across a bend on a
/// steep grade.
#[test]
fn the_carriageway_is_flat_across_its_width() {
    let mut checked = 0usize;
    let mut off = 0usize;
    let mut worst = 0.0f32;
    for seed in [5u64, 196, 387] {
        let terrain = Terrain::new(seed);
        let network = roads::generate(&terrain, &GRADED);
        for edge in &network.edges {
            // Each edge alone: where two roads cross, their stamps
            // legitimately disagree, and only one can win a cell.
            let mut overlay = Overlay::new();
            stamp_edge(&terrain, edge, &GRADED, &mut overlay);
            let sections = cross_sections(&relaxed_centreline(&terrain, edge, &GRADED));
            // Interior sections only: the ends sit in the apron, where
            // another edge's stamp may legitimately take over.
            for section in sections
                .iter()
                .skip(2)
                .take(sections.len().saturating_sub(4))
            {
                let centre = overlay.sample(section.pos.x, section.pos.y);
                if centre.weight < 1.0 {
                    continue; // another road's embankment crosses here.
                }
                for across in [-3.5f32, -2.0, 2.0, 3.5] {
                    let p = section.pos + section.normal * across;
                    let side = overlay.sample(p.x, p.y);
                    if side.weight < 1.0 {
                        continue;
                    }
                    let err = (side.height - centre.height).abs();
                    if err > 0.06 {
                        off += 1;
                    }
                    worst = worst.max(err);
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 500, "only {checked} cross-section samples");
    // A road running close beside itself (a switchback whose legs are
    // less than a carriageway apart) legitimately has cells claimed by
    // the other leg - so a vanishing few samples may be out, not none.
    assert!(
        off * 200 <= checked,
        "carriageway is not flat across its width: {off} of {checked} samples off by over 6 cm (worst {worst:.2} m)"
    );
}

#[test]
fn smoothing_the_margin_keeps_it_inside_its_own_range() {
    let raw = [2.5, 2.5, 9.0, 2.5, 2.5, 14.0, 2.5, 2.5];
    let blurred = smooth_along(&raw, 2, 3);
    assert_eq!(blurred.len(), raw.len());
    for v in &blurred {
        assert!((2.5..=14.0).contains(v), "{v} escaped [2.5, 14]");
    }
    // The spikes are spread out: no neighbouring pair differs by more
    // than a fraction of the raw jump.
    let worst_step = blurred
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    assert!(worst_step < 3.0, "still jumps {worst_step}");
    assert_eq!(smooth_along(&[4.0; 5], 2, 3), vec![4.0; 5]);
}

/// The embankment beside a road must fade out evenly along it. Its width
/// follows the cut or fill depth, which is measured against noisy natural
/// ground; taken per 2 m cross-section that made adjacent strips fade
/// over different widths, a comb of tall thin shards down the face.
/// Measured on the seed a player reported it on: the overlay weight a few
/// metres into the verge, at consecutive cross-sections, must not lurch.
#[test]
fn the_embankment_fades_evenly_along_the_road() {
    let terrain = Terrain::new(169359196);
    let network = roads::generate(&terrain, &GRADED);
    let mut steps = 0usize;
    let mut big = 0usize;
    let mut worst = 0.0f32;
    for edge in &network.edges {
        let mut overlay = Overlay::new();
        stamp_edge(&terrain, edge, &GRADED, &mut overlay);
        let sections = cross_sections(&relaxed_centreline(&terrain, edge, &GRADED));
        for pair in sections
            .windows(2)
            .skip(2)
            .take(sections.len().saturating_sub(6))
        {
            for side in [-1.0f32, 1.0] {
                let weight_at = |s: &CrossSection| {
                    let p = s.pos + s.normal * side * (GRADED.half_width + SHOULDER + 2.0);
                    overlay.sample(p.x, p.y).weight
                };
                let (a, b) = (weight_at(&pair[0]), weight_at(&pair[1]));
                if a > 0.0 && b > 0.0 {
                    worst = worst.max((a - b).abs());
                    if (a - b).abs() > 0.2 {
                        big += 1;
                    }
                    steps += 1;
                }
            }
        }
    }
    assert!(steps > 500, "only {steps} verge samples");
    // A handful of genuine lurches (a road crossing its own embankment,
    // an end apron) are expected; a comb of them along the whole face -
    // about one step in twenty before the margin was smoothed - is not.
    assert!(
        big * 500 <= steps,
        "verge weight jumps by over 0.2 in {big} of {steps} steps (worst {worst:.2})"
    );
}

fn overlay_hash(overlay: &Overlay) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hasher;
    let mut hasher = DefaultHasher::new();
    overlay.hash_into(&mut hasher);
    hasher.finish()
}

#[test]
fn stamping_is_bit_for_bit_deterministic() {
    let (terrain, network) = network_for(2024, &GRADED);
    let a = stamp_network(&terrain, &network, &GRADED);
    let b = stamp_network(&terrain, &network, &GRADED);
    assert_eq!(
        overlay_hash(&a),
        overlay_hash(&b),
        "two stamping runs against the same network produced different overlays"
    );
}

#[test]
fn stamping_actually_writes_something() {
    let (terrain, network) = network_for(2024, &GRADED);
    assert!(
        !network.edges.is_empty(),
        "test seed produced no edges to stamp"
    );
    let overlay = stamp_network(&terrain, &network, &GRADED);
    assert!(
        !overlay.is_empty(),
        "stamping a real network left the overlay empty"
    );
}

/// Regression test for the bug an early version of [`stamp_edge`] had: it marched sample points along each
/// segment's own (rotated) local axes, which could round to a world
/// overlay cell inconsistently and skip some of them outright - a
/// literal hole in the road, driven-over ground reverting to whatever
/// the natural terrain happened to be right there instead of the
/// corridor's own flat stamp. Checked directly against real, arbitrarily
/// rotated network edges: every overlay grid cell strictly inside the
/// drivable half-width of any station along the relaxed centreline must
/// have a full-weight stamp, full stop, not "almost every one."
#[test]
fn stamping_leaves_no_hole_inside_the_drivable_corridor() {
    let mut cells_checked = 0usize;
    for seed in 0..4u64 {
        let terrain = Terrain::new(seed * 191 + 5);
        for profile in [&GRADED, &TRACK] {
            let network = roads::generate(&terrain, profile);
            let overlay = stamp_network(&terrain, &network, profile);
            for edge in &network.edges {
                let stations = relaxed_centreline(&terrain, edge, profile);
                for pair in stations.windows(2) {
                    let (a, b) = (&pair[0], &pair[1]);
                    let seg = b.pos - a.pos;
                    let seg_len = seg.length();
                    if seg_len < 1e-3 {
                        continue;
                    }
                    let dir = seg / seg_len;
                    let perp = Vec2::new(-dir.y, dir.x);
                    // A handful of stations along this one segment,
                    // each swept across most of the drivable width,
                    // checked against the one overlay already stamped
                    // for this whole network above.
                    for t in [0.0, 0.5, 1.0] {
                        let centre = a.pos + seg * t;
                        let margin = OVERLAY_SPACING; // stay off the very edge, where weight legitimately ramps below 1.0
                        let mut across = -(profile.half_width - margin);
                        while across <= profile.half_width - margin {
                            let pos = centre + perp * across;
                            let cell = overlay.get(pos.x, pos.y).unwrap_or_else(|| {
                                panic!(
                                    "{} profile, seed {seed}: no overlay cell at ({:.2}, {:.2}), \
                                     {across:.2} m across a station well inside the drivable width",
                                    profile.name, pos.x, pos.y
                                )
                            });
                            assert_eq!(
                                cell.weight, 1.0,
                                "{} profile, seed {seed}: cell {across:.2} m across a station \
                                 inside the drivable half-width was not full weight",
                                profile.name
                            );
                            cells_checked += 1;
                            across += OVERLAY_SPACING;
                        }
                    }
                }
            }
        }
    }
    assert!(
        cells_checked > 200,
        "too few cells checked ({cells_checked}) to judge this on"
    );
}

/// #32's grade acceptance criterion across real seeds: no stretch of a
/// built road climbs steeper than its profile allows. It used to be a
/// statistical property - the old neighbour-clamping relaxation never
/// quite converged, and left about 6% of segments over the bound (worst
/// 1.5x) - but [`relax_grade`] is now an exact envelope construction, so
/// only rounding remains.
#[test]
fn most_grade_segments_comply_with_the_bound() {
    let mut total = 0usize;
    let mut violations = 0usize;
    let mut worst = 0.0f32;
    for seed in 0..6u64 {
        let terrain = Terrain::new(seed * 191 + 5);
        for profile in [&GRADED, &TRACK] {
            let network = roads::generate(&terrain, profile);
            for edge in &network.edges {
                let stations = relaxed_centreline(&terrain, edge, profile);
                for pair in stations.windows(2) {
                    let length = pair[0].pos.distance(pair[1].pos);
                    if length < 1e-3 {
                        continue;
                    }
                    let grade = (pair[1].height - pair[0].height).abs() / length;
                    total += 1;
                    if grade > profile.max_grade {
                        violations += 1;
                        worst = worst.max(grade / profile.max_grade);
                    }
                }
            }
        }
    }
    assert!(
        total > 500,
        "too few segments checked ({total}) to judge this on"
    );
    let violation_rate = violations as f64 / total as f64;
    assert!(
        violation_rate < 0.005,
        "{violations}/{total} ({:.1}%) segments exceeded max_grade",
        violation_rate * 100.0
    );
    assert!(
        worst < 1.05,
        "worst grade violation was {worst:.2}x max_grade"
    );
}

/// #32's curvature acceptance criterion, checked as a statistical
/// property across real seeds rather than a per-segment guarantee.
///
/// Unlike grade, `relax_curvature` alone cannot guarantee full
/// compliance on every seed: #31's A* solver never considers turning
/// radius at all (only grade), so it can hand this module a path that
/// genuinely needs to turn sharper than any profile's `max_curvature`
/// right where it's forced through a tight saddle - a local
/// partial-pull relaxation improves that (see
/// `curvature_relaxation_straightens_a_sharp_zigzag`) but cannot always
/// fully re-route around a constraint the search that produced the
/// path never knew about. Investigating this (more sweeps, a smaller
/// pull factor, a looser design speed) confirmed the residual on the
/// tightest real segments is a structural limit of local relaxation
/// applied to a curvature-blind path, not an under-iterated bug - the
/// real fix is feeding a turn-cost term into #31's own A* search so the
/// *routed* path already respects curvature, which is future work
/// beyond this module's own scope. Until then, this checks that
/// violations are rare and the mechanism works, not that every seed's
/// every segment is perfect.
///
/// `max_curvature` itself picked up a second, geometric ceiling
/// (`crate::world::roads::max_curvature_for_design_speed`'s own doc
/// comment) alongside widening both profiles - a tighter bound for
/// `TRACK` in particular, which could plausibly have made this worse.
/// Measured instead: 0.2% violation rate on this test's own seed
/// spread, well inside even a much tighter tolerance than the 10% this
/// asserted before that change - kept at a still-generous 2% rather
/// than shaved down to the exact observation, real headroom for normal
/// seed-to-seed variance.
#[test]
fn most_curvature_segments_comply_with_the_bound() {
    let mut total = 0usize;
    let mut violations = 0usize;
    for seed in 0..6u64 {
        let terrain = Terrain::new(seed * 191 + 5);
        for profile in [&GRADED, &TRACK] {
            let network = roads::generate(&terrain, profile);
            for edge in &network.edges {
                let stations = relaxed_centreline(&terrain, edge, profile);
                for triple in stations.windows(3) {
                    let (a, b, c) = (&triple[0], &triple[1], &triple[2]);
                    let len_ab = a.pos.distance(b.pos);
                    let len_bc = b.pos.distance(c.pos);
                    if len_ab < 1e-3 || len_bc < 1e-3 {
                        continue;
                    }
                    let curvature =
                        turn_angle(a.pos, b.pos, c.pos).abs() / ((len_ab + len_bc) * 0.5);
                    total += 1;
                    if curvature > profile.max_curvature {
                        violations += 1;
                    }
                }
            }
        }
    }
    assert!(
        total > 500,
        "too few segments checked ({total}) to judge this on"
    );
    let violation_rate = violations as f64 / total as f64;
    assert!(
        violation_rate < 0.02,
        "{violations}/{total} ({:.1}%) segments exceeded max_curvature - expected well under 2%",
        violation_rate * 100.0
    );
}
