//! Tests for the set pieces and the lap's way through towns.

use super::sculpt::Cliff;
use super::*;
use crate::route::Route;

/// Rounded corners are true arcs of the asked radius, tangent to both legs.
#[test]
fn a_rounded_corner_is_an_arc_of_its_radius() {
    let nodes = [Vec2::ZERO, Vec2::new(100.0, 0.0), Vec2::new(100.0, 100.0)];
    let path = round_corners(&nodes, &[0.0, 30.0, 0.0], 2.0);
    assert_eq!(path[0], nodes[0]);
    assert!(path.last().unwrap().distance(nodes[2]) < 1e-3);
    let centre = Vec2::new(70.0, 30.0);
    let on_arc: Vec<&Vec2> = path.iter().filter(|p| p.x > 70.5 && p.y < 29.5).collect();
    assert!(on_arc.len() > 5);
    for p in on_arc {
        assert!(
            (p.distance(centre) - 30.0).abs() < 0.05,
            "{p} is off the arc"
        );
    }
    for pair in path.windows(2) {
        assert!(pair[0].distance(pair[1]) <= 2.01);
    }
}

#[test]
fn zones_know_what_they_hold_and_what_they_touch() {
    let axis = Vec2::new(0.6, 0.8);
    let zone = Zone::boxed(Vec2::new(10.0, 5.0), axis, (-20.0, 40.0), (-5.0, 5.0));
    assert!(zone.contains(zone.world(Vec2::new(39.0, 4.0)), 0.0));
    assert!(!zone.contains(zone.world(Vec2::new(41.0, 0.0)), 0.5));
    assert!((zone.outside(zone.world(Vec2::new(0.0, 8.0))) - 3.0).abs() < 1e-3);
    let near = Zone::boxed(
        zone.world(Vec2::new(0.0, 12.0)),
        axis,
        (-5.0, 5.0),
        (-5.0, 5.0),
    );
    assert!(!zone.overlaps(&near, 1.0));
    assert!(zone.overlaps(&near, 3.0));
}

fn cliff() -> Cliff {
    Cliff {
        frame: Zone::boxed(Vec2::ZERO, Vec2::X, (0.0, 0.0), (0.0, 0.0)),
        side: 1.0,
        tiers: 4,
        spacing: 56.0,
        width: 140.0,
        height: 44.0,
    }
}

/// Each switchback sits on a level bench at the height its road climbs to,
/// and between benches the ground stands up steeply: the cliff.
#[test]
fn switchbacks_climb_benches_cut_in_a_cliff() {
    let cliff = cliff();
    let nodes = cliff.nodes();
    assert_eq!(nodes.len(), 8);
    assert_eq!(nodes[0], Vec2::ZERO);
    assert_eq!(*nodes.last().unwrap(), Vec2::new(cliff.top(), 0.0));
    // Following the unrounded centreline, the ground only ever climbs.
    let mut last = -1.0;
    for pair in nodes.windows(2) {
        for k in 0..=20 {
            let h = cliff.delta(pair[0].lerp(pair[1], k as f32 / 20.0));
            assert!(h >= last - 0.05, "the climb drops to {h} after {last}");
            last = h;
        }
    }
    assert!((last - cliff.height).abs() < 0.5);
    // Across a bench the ground is level; between two tiers it is steep.
    let bench = cliff.delta(Vec2::new(56.0 + 6.0, 0.0)) - cliff.delta(Vec2::new(56.0 - 6.0, 0.0));
    assert!(bench.abs() < 0.3, "a bench tilts by {bench}");
    let face =
        (cliff.delta(Vec2::new(84.0 + 4.0, 60.0)) - cliff.delta(Vec2::new(84.0 - 4.0, 60.0))) / 8.0;
    assert!(face > 0.8, "the face between tiers is only a {face} slope");
    // Out to the side the cliff is sheer, and far off it is gone.
    let middle = cliff.top() * 0.5;
    let sheer = (cliff.delta(Vec2::new(middle + 5.0, 140.0))
        - cliff.delta(Vec2::new(middle - 5.0, 140.0)))
        / 10.0;
    assert!(sheer > 1.0, "the cliff's wing is only a {sheer} slope");
    assert_eq!(cliff.delta(Vec2::new(middle, 1000.0)), 0.0);
    assert_eq!(cliff.delta(Vec2::new(-100.0, 0.0)), 0.0);
}

/// Seeds the world-level tests build.
const SEEDS: [u64; 3] = [2, 3, 4];

/// Every set piece is on the lap, the lap really turns as tight through it
/// as it was designed to, and nowhere climbs steeper than its own stretch
/// allows - read back from the stamped ground the buggy drives on.
#[test]
fn set_pieces_are_built_into_the_lap_as_designed() {
    let mut kinds = Vec::new();
    for seed in SEEDS {
        let terrain = Terrain::new(seed);
        let circuit = terrain.race_circuit().expect("a circuit");
        let route = Route::new(circuit.to_vec(), true).unwrap();
        for feature in terrain.circuit_features() {
            kinds.push(feature.kind);
            let inside: Vec<Vec2> = circuit
                .iter()
                .copied()
                .filter(|&p| feature.zone.contains(p, 0.0))
                .collect();
            assert!(
                inside.len() > 10,
                "seed {seed}: the lap misses its {}",
                feature.kind.label()
            );
            // How sharply it turns over 12 m at its tightest.
            let n = circuit.len();
            let sharpest = (0..n)
                .filter(|&i| feature.zone.contains(circuit[i], 0.0))
                .map(|i| {
                    let (a, b, c) = (circuit[(i + n - 3) % n], circuit[i], circuit[(i + 3) % n]);
                    let (t1, t2) = ((b - a).normalize(), (c - b).normalize());
                    t1.perp_dot(t2).atan2(t1.dot(t2)).abs() / (a.distance(b) + b.distance(c)) * 2.0
                })
                .fold(0.0f32, f32::max);
            let radius = 1.0 / sharpest;
            let wanted = match feature.kind {
                Kind::Hairpin | Kind::Switchbacks => 32.0,
                Kind::Corkscrew => 40.0,
                // A cave runs straight through its massif.
                Kind::Cave => continue,
            };
            assert!(
                radius < wanted,
                "seed {seed}: the {} only turns at a {radius:.0} m radius",
                feature.kind.label()
            );
        }
        // A jump's kicker and landing are meant to be steep.
        let ramps: Vec<Vec2> = terrain
            .structures()
            .list
            .iter()
            .filter(|s| s.is_jump())
            .flat_map(|s| s.sections_ends().map(|end| end.pos))
            .collect();
        let mut s = 0.0;
        while s < route.length() {
            let (a, b) = (route.at(s).0, route.at(s + 8.0).0);
            if ramps.iter().any(|r| r.distance(a) < 40.0) {
                s += 4.0;
                continue;
            }
            let grade = (terrain.height(b.x, b.y) - terrain.height(a.x, a.y)).abs()
                / a.distance(b).max(1e-3);
            let allowed = terrain
                .circuit_features()
                .iter()
                .filter(|f| f.zone.contains(a, 45.0))
                .map(|f| f.zone.max_grade)
                .fold(crate::world::road_geometry::CIRCUIT_MAX_GRADE, f32::max);
            assert!(
                grade <= allowed + 0.01,
                "seed {seed}: the lap climbs {:.1}% at {a}, {:.1}% allowed",
                grade * 100.0,
                allowed * 100.0
            );
            s += 4.0;
        }
    }
    for kind in [Kind::Hairpin, Kind::Corkscrew, Kind::Switchbacks] {
        assert!(
            kinds.contains(&kind),
            "no {} on any seed tried",
            kind.label()
        );
    }
}

/// The lap turns through a town's grid on square corners rather than
/// running straight down one street: a town or city's stretch of it turns
/// through at least two quarter turns.
#[test]
fn the_lap_turns_through_a_towns_streets() {
    let mut turned = 0;
    for seed in SEEDS {
        let terrain = Terrain::new(seed);
        let circuit = terrain.race_circuit().expect("a circuit");
        for town in terrain.towns() {
            assert!(
                !town.streets.is_empty(),
                "{} has no side streets",
                town.name
            );
            if town.kind == settlements::Kind::Village {
                continue;
            }
            let route = Route::new(town.spine.iter().map(|p| p.pos).collect(), false).unwrap();
            let mut turning = 0.0;
            let mut s = 0.0;
            while s + 8.0 < route.length() {
                turning += route.at(s).1.angle_between(route.at(s + 8.0).1).abs();
                s += 8.0;
            }
            assert!(
                turning > 2.6,
                "{} only turns {:.0} degrees through its streets",
                town.name,
                turning.to_degrees()
            );
            turned += 1;
            assert!(circuit.len() > 100);
        }
    }
    assert!(turned > 0, "no town or city on any seed tried");
}
