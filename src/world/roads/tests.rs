//! Tests for road network generation.

use super::*;

const SEED: u64 = 2024;

/// An exact-integer summary of a network's sites: position (rounded to
/// millimetres) and kind. Comparable with plain `==` without needing
/// `RoadNetwork`/`Site` themselves to implement `PartialEq` just for
/// tests - paired with [`edge_endpoints`] for the edges themselves.
fn network_signature(network: &RoadNetwork) -> Vec<(i64, i64, SiteKindTag)> {
    network
        .sites
        .iter()
        .map(|s| {
            (
                (s.pos.x * 1000.0).round() as i64,
                (s.pos.y * 1000.0).round() as i64,
                SiteKindTag::from(s.kind),
            )
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SiteKindTag {
    Pass,
    Ford,
    ValleyFloor,
}
impl From<SiteKind> for SiteKindTag {
    fn from(kind: SiteKind) -> Self {
        match kind {
            SiteKind::Pass => SiteKindTag::Pass,
            SiteKind::Ford => SiteKindTag::Ford,
            SiteKind::ValleyFloor => SiteKindTag::ValleyFloor,
        }
    }
}

fn edge_endpoints(network: &RoadNetwork) -> Vec<(usize, usize)> {
    network.edges.iter().map(|e| (e.a, e.b)).collect()
}

#[test]
fn generation_is_bit_for_bit_deterministic() {
    let terrain = Terrain::new(SEED);
    let a = generate(&terrain, &GRADED);
    let b = generate(&terrain, &GRADED);
    assert_eq!(
        network_signature(&a),
        network_signature(&b),
        "two runs against the same seed picked different sites"
    );
    assert_eq!(
        edge_endpoints(&a),
        edge_endpoints(&b),
        "two runs against the same seed picked different edges"
    );
}

#[test]
fn different_seeds_do_not_always_pick_identical_networks() {
    let a = generate(&Terrain::new(SEED), &GRADED);
    let b = generate(&Terrain::new(SEED + 1), &GRADED);
    assert!(
        network_signature(&a) != network_signature(&b) || edge_endpoints(&a) != edge_endpoints(&b),
        "two different seeds produced exactly the same network - suspiciously seed-independent"
    );
}

/// #31's own acceptance criterion: no route ever proposes a grade a
/// profile's own `max_grade` forbids, across a real spread of seeds -
/// checked directly against the simplified polyline actually kept, not
/// just the raw A* search that produced it (simplification could in
/// principle straight-line across a grade the raw staircase avoided).
#[test]
fn networks_never_climb_a_face_the_profile_forbids() {
    // A handful of seeds, not the issue's full 50 - each one pays for a
    // real `Terrain::new` (erosion + biomes), and this already runs
    // twice per seed (once per profile). `--road-stats` on an explicit
    // seed is the tool for a deeper one-off check; this is the fast
    // regression gate `cargo test` pays for on every run.
    for seed in 0..6u64 {
        let terrain = Terrain::new(seed * 97 + 3);
        for profile in [&GRADED, &TRACK] {
            let network = generate(&terrain, profile);
            for edge in &network.edges {
                for pair in edge.polyline.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    let length = a.distance(b);
                    if length < 1e-3 {
                        continue;
                    }
                    let rise = (terrain.height(b.x, b.y) - terrain.height(a.x, a.y)).abs();
                    let grade = rise / length;
                    assert!(
                        grade <= profile.max_grade + 1e-3,
                        "{} profile, seed {seed}: simplified edge segment grade {grade:.3} \
                         exceeds max_grade {}",
                        profile.name,
                        profile.max_grade
                    );
                }
            }
        }
    }
}

/// #31's other acceptance criterion: a network with more than four sites
/// should circulate rather than radiate from one hub. Checked over a
/// spread of seeds rather than asserted on every single one - terrain is
/// under no obligation to offer a loop-closing Gabriel edge that also
/// clears `GRADED`'s `max_grade`, so this demands it holds on most seeds
/// tried.
///
/// 18 seeds here, not the issue's full 50 - see
/// `networks_never_climb_a_face_the_profile_forbids`'s comment on the
/// same tradeoff. `--road-stats` against an explicit seed is how to
/// check any specific one by hand.
#[test]
fn most_multi_site_networks_contain_a_loop() {
    let mut checked = 0;
    let mut looped = 0;
    for seed in 0..18u64 {
        let terrain = Terrain::new(seed * 733 + 11);
        let network = generate(&terrain, &GRADED);
        if network.sites.len() <= 4 {
            continue;
        }
        checked += 1;
        // A tree over n sites has exactly n-1 edges; any more than that
        // means at least one edge closes a cycle somewhere in the graph.
        if network.edges.len() > network.sites.len() - 1 {
            looped += 1;
        }
    }
    assert!(
        checked >= 6,
        "too few seeds produced more than four sites ({checked}) to judge this on"
    );
    assert!(
        looped * 100 >= checked * 80,
        "only {looped}/{checked} multi-site seeds contained a loop, expected most of them to"
    );
}

#[test]
// Both sides are `const`, so clippy sees this as pointless - it's a
// regression test pinning the profiles' relative ordering, not a runtime
// check, and belongs in the test suite next to the rest of that ordering
// rather than as a silent `const _: () = assert!(...)` no one runs.
#[allow(clippy::assertions_on_constants)]
fn track_tolerates_steeper_ground_than_graded() {
    assert!(
        TRACK.max_grade > GRADED.max_grade,
        "a track that merely wears a line into the ground should tolerate a steeper grade \
         than a road that cuts and fills to stay gentle"
    );
}

#[test]
fn douglas_peucker_collapses_a_straight_line_to_its_endpoints() {
    let points: Vec<Vec2> = (0..20).map(|i| Vec2::new(i as f32 * 5.0, 0.0)).collect();
    let simplified = simplify(&points, SIMPLIFY_EPSILON);
    assert_eq!(
        simplified,
        vec![points[0], points[points.len() - 1]],
        "a perfectly straight run should collapse to just its two endpoints"
    );
}

#[test]
fn douglas_peucker_keeps_a_real_corner() {
    let mut points: Vec<Vec2> = (0..10).map(|i| Vec2::new(i as f32 * 5.0, 0.0)).collect();
    for i in 0..10 {
        points.push(Vec2::new(45.0, i as f32 * 5.0));
    }
    let simplified = simplify(&points, SIMPLIFY_EPSILON);
    assert!(
        simplified.len() >= 3,
        "a route with a genuine right-angle turn simplified away to a straight line"
    );
}

#[test]
fn gabriel_graph_excludes_an_edge_with_a_site_in_the_way() {
    let sites = vec![
        Site {
            pos: Vec2::new(-100.0, 0.0),
            kind: SiteKind::Pass,
            cell: (0, 0),
        },
        Site {
            pos: Vec2::new(100.0, 0.0),
            kind: SiteKind::Pass,
            cell: (0, 0),
        },
        Site {
            pos: Vec2::new(0.0, 0.0),
            kind: SiteKind::Pass,
            cell: (0, 0),
        },
    ];
    let edges = gabriel_edges(&sites);
    assert!(
        !edges.contains(&(0, 1)),
        "a site sitting exactly between two others should block their direct Gabriel edge"
    );
    assert!(edges.contains(&(0, 2)));
    assert!(edges.contains(&(1, 2)));
}

#[test]
fn union_find_reports_an_edge_within_the_same_set_as_redundant() {
    let mut uf = UnionFind::new(4);
    assert!(uf.union(0, 1));
    assert!(uf.union(1, 2));
    assert!(!uf.union(0, 2), "0 and 2 were already joined via 1");
    assert!(uf.union(2, 3));
}
