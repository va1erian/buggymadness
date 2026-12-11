//! Tests for laps that cross themselves: the two levels, the ground under the deck, placement, and the gates.

use macroquad::math::Vec3;

use super::*;
use crate::world::road_geometry::{self_crossings, LEVEL_GAP, LEVEL_REACH};

/// Seed 16 lays its lap out as a figure eight that crosses itself.
const CROSSING_SEED: u64 = 16;

/// The one point where `terrain`'s lap crosses itself, and the direction of
/// each stretch through it: the deck's first.
fn crossing(terrain: &Terrain) -> (Vec2, Vec2, Vec2) {
    let deck = terrain
        .structures()
        .overpasses()
        .next()
        .expect("an overpass");
    let under = terrain
        .structures()
        .underpasses()
        .next()
        .expect("an underpass");
    let ring = terrain.race_circuit().expect("a circuit");
    let crossings = self_crossings(&ring[..ring.len() - 1]);
    assert_eq!(crossings.len(), 1, "the lap crosses itself once");
    let p = crossings[0].point;
    let heading = |s: &Structure| s.locate(p).expect("at the crossing").normal.perp();
    (p, heading(deck), heading(under))
}

#[test]
fn a_crossing_parts_its_two_roads_by_a_deck_and_clearance() {
    let terrain = Terrain::new(CROSSING_SEED);
    let (p, over, under) = crossing(&terrain);
    let (deck, lower) = (terrain.road_height(p, over), terrain.road_height(p, under));
    assert!(
        deck - lower >= LEVEL_GAP - 0.2,
        "only {:.2} m between the deck and the road under it",
        deck - lower
    );
    assert!(
        (terrain.height(p.x, p.y) - deck).abs() < 0.05,
        "the overlay holds the deck"
    );
    assert!(
        (terrain.cover_height(p.x, p.y) - lower).abs() < 0.3,
        "the ground under the deck is the lower road: {:.2} against {lower:.2}",
        terrain.cover_height(p.x, p.y)
    );
    // A body picks its road by its height, and drives on tarmac either way.
    let on_deck = terrain.ground(p.x, p.y, deck + 0.5);
    let below = terrain.ground(p.x, p.y, lower + 0.5);
    assert!((on_deck - deck).abs() < 0.05, "on the deck: {on_deck:.2}");
    assert!((below - lower).abs() < 0.3, "under it: {below:.2}");
    assert!(terrain.ground_normal(p.x, p.y, lower + 0.5).y > 0.95);
    assert_eq!(
        crate::world::road_geometry::pavement(terrain.ground_surface(p.x, p.y, lower + 0.5)),
        Some(crate::world::road_geometry::Pavement::Tarmac)
    );
}

#[test]
fn both_stretches_hold_the_grade_over_their_ramps() {
    let terrain = Terrain::new(CROSSING_SEED);
    let (p, _, _) = crossing(&terrain);
    let ring = terrain.race_circuit().expect("a circuit");
    let route = crate::route::Route::new(ring.to_vec(), true).expect("a route");
    // Where each pass goes through the crossing, along the lap.
    let passes: Vec<f32> = (0..route.length() as usize)
        .map(|s| s as f32)
        .filter(|&s| route.at(s).0.distance(p) < 0.6)
        .collect();
    assert!(passes.len() >= 2, "the lap passes the crossing twice");
    for &centre in &passes {
        let mut s = centre - LEVEL_REACH - 20.0;
        while s < centre + LEVEL_REACH + 20.0 {
            let ((a, da), (b, db)) = (route.at(s), route.at(s + 4.0));
            let rise = terrain.road_height(b, db) - terrain.road_height(a, da);
            let grade = rise.abs() / a.distance(b).max(1e-3);
            assert!(
                grade < 0.11,
                "{grade:.3} grade {:.0} m from the crossing",
                s - centre
            );
            s += 2.0;
        }
    }
}

/// A car under the deck stands on the road beneath it everywhere, its
/// body's corners as much as its wheels - along the deck's edge, where the
/// overlay blends from the deck down to the lower road, too. (That blend
/// once stopped the autopilot dead under a deck.)
#[test]
fn the_road_under_a_deck_has_no_kerb_at_the_deck_edge() {
    for seed in [CROSSING_SEED, 18] {
        let terrain = Terrain::new(seed);
        let (p, _, under) = crossing(&terrain);
        let mut d = -30.0;
        while d < 30.0 {
            for offset in [-4.0f32, -2.0, 0.0, 2.0, 4.0] {
                let q = p + under * d + under.perp() * offset;
                let road = terrain.road_height(q, under);
                for lift in [0.3f32, 1.0, 2.0] {
                    let ground = terrain.ground(q.x, q.y, road + lift);
                    assert!(
                        (ground - road).abs() < 0.3,
                        "seed {seed}: ground {ground:.2} over a road at {road:.2}, {d} m along"
                    );
                }
            }
            d += 0.25;
        }
    }
}

#[test]
fn a_car_put_down_at_a_crossing_lands_on_the_road_it_faces() {
    let terrain = Terrain::new(CROSSING_SEED);
    let (p, over, under) = crossing(&terrain);
    for dir in [over, under] {
        let heading = crate::vehicle::heading_towards(dir.x, dir.y);
        let mut car = crate::vehicle::Vehicle::new(Vec3::ZERO, heading);
        car.place(&terrain, p, heading);
        let road = terrain.road_height(p, dir);
        assert!(
            (car.pos.y - road - 1.6).abs() < 0.05,
            "put down at {:.2} over a road at {road:.2}",
            car.pos.y
        );
    }
}

#[test]
fn no_gate_stands_at_a_crossing_and_walls_leave_the_road_under_it_open() {
    let terrain = Terrain::new(CROSSING_SEED);
    let (p, _, under) = crossing(&terrain);
    let course = crate::course::Course::generate(&terrain);
    for flag in &course.flags {
        let at = Vec2::new(flag.pos.x, flag.pos.z);
        assert!(
            at.distance(p) > 40.0,
            "a gate {:.0} m from the crossing",
            at.distance(p)
        );
    }
    // A car on the road under the deck meets no parapet.
    let lower = terrain.road_height(p, under);
    for offset in [-6.0f32, 0.0, 6.0] {
        let at = p + under.perp() * offset;
        assert!(
            terrain
                .structures()
                .walls
                .contact(at, lower + 0.8, 1.05)
                .is_none(),
            "a wall {offset} m across the road under the deck"
        );
    }
    // Its piers stand beside the road, not on it.
    let piers = terrain.structures().piers();
    assert!(!piers.is_empty(), "the deck has piers");
    let road = terrain.structures().underpasses().next().unwrap();
    for (pier, _) in piers {
        let at = road.locate(pier).unwrap();
        assert!(at.lateral.abs() > HALF_WIDTH + 1.0, "a pier on the road");
    }
}

#[test]
fn a_lap_that_does_not_draw_a_figure_eight_never_crosses_itself() {
    let seed = 1;
    assert!(!crate::world::circuit::figure_eight::chosen(
        seed,
        &crate::world::GenParams::DEFAULT
    ));
    let terrain = Terrain::new(seed);
    let ring = terrain.race_circuit().expect("a circuit");
    assert!(self_crossings(&ring[..ring.len() - 1]).is_empty());
    assert_eq!(terrain.structures().overpasses().count(), 0);
}

/// On every seed, wherever the lap crosses itself it does so on a deck -
/// never at grade. Slow, run with `--ignored`.
#[test]
#[ignore]
fn every_self_crossing_is_an_overpass() {
    for seed in 1..=24u64 {
        let terrain = Terrain::new(seed);
        let ring = terrain.race_circuit().expect("a circuit");
        let crossings = self_crossings(&ring[..ring.len() - 1]).len();
        let decks = terrain.structures().overpasses().count();
        assert_eq!(
            crossings, decks,
            "seed {seed}: {crossings} crossings, {decks} decks"
        );
        // No tunnel - a cave's bore least of all - near either pass.
        for crossing in self_crossings(&ring[..ring.len() - 1]) {
            let near = terrain.structures().tunnels().any(|tunnel| {
                tunnel
                    .sections
                    .iter()
                    .any(|s| s.pos.distance(crossing.point) < LEVEL_REACH)
            });
            assert!(!near, "seed {seed}: a tunnel at the crossing");
        }
    }
}
