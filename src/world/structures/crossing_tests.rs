//! Tests for laps that cross themselves: the two levels, the ground under the deck, placement, and the gates.

use macroquad::math::Vec3;

use super::*;
use crate::world::road_geometry::{self_crossings, Levels, LEVEL_GAP, LEVEL_REACH};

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

/// The deck runs on as a viaduct while the upper stretch stands high over
/// the ground: just past either end it is low enough for an embankment.
/// Seed 688171511's upper stretch climbs past the crossing on a fill 30 m
/// over the plain the lower road crosses: an earth bank there would stand
/// either side of the road beneath as a sheer wall.
#[test]
fn the_deck_runs_on_over_a_tall_fill() {
    for seed in [CROSSING_SEED, 18, 688171511] {
        let terrain = Terrain::new(seed);
        let deck = terrain
            .structures()
            .overpasses()
            .next()
            .expect("an overpass");
        for approach in &deck.approaches {
            let past = &approach[1];
            let ground = ground_across(&terrain, past)
                .into_iter()
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(
                past.height - ground < BRIDGE_DROP + 0.5,
                "seed {seed}: the deck ends {:.1} m over the ground at {:?}",
                past.height - ground,
                past.pos
            );
        }
    }
}

/// The ground drawn under a deck stays under its slab, and just past its
/// edge it is the ground there - not the natural ground, which beside a
/// lower road in a cutting stands metres over it.
#[test]
fn the_ground_round_a_deck_meets_the_ground_beside_it() {
    for seed in [CROSSING_SEED, 18] {
        let terrain = Terrain::new(seed);
        let deck = terrain
            .structures()
            .overpasses()
            .next()
            .expect("an overpass");
        // Past either end the ground is the approach's own.
        let inner = &deck.sections[1..deck.sections.len() - 1];
        for s in inner.iter().step_by(2) {
            for side in [-1.0f32, 1.0] {
                let inside = s.pos + s.normal * side * (s.extent - 0.5);
                let soffit = s.height - DECK_DEPTH;
                let under = terrain.cover_height(inside.x, inside.y);
                assert!(
                    under <= soffit,
                    "seed {seed}: ground {under:.1} over the soffit {soffit:.1} at {inside:?}"
                );
                let past = s.pos + s.normal * side * (s.extent + 0.5);
                let (drawn, stamped) = (
                    terrain.cover_height(past.x, past.y),
                    terrain.height(past.x, past.y),
                );
                assert!(
                    (drawn - stamped).abs() < 0.01,
                    "seed {seed}: ground drawn {drawn:.1} beside the deck, stamped {stamped:.1}, at {past:?}"
                );
            }
        }
    }
}

/// A bridge the deck runs over is taken into the deck - the deck clears
/// the river under it - and none is left on the lower stretch's ramps;
/// where taking it in would bring the deck to the start, it is cut back to
/// clear of the deck instead.
#[test]
fn a_crossing_makes_room_among_the_other_structures() {
    // Sections every 2 m round a 2 km lap.
    let along: Vec<f32> = (0..=1000).map(|k| k as f32 * 2.0).collect();
    let length = 2000.0;
    let bridge = Kind::Bridge { over_water: true };
    let levels = Levels {
        deck: (300, 340),
        under: (700, 770),
        crossing: 320,
    };

    let mut room = levels;
    let mut planned = vec![
        (bridge, 330, 360),
        (Kind::Jump, 720, 730),
        (Kind::Tunnel, 760, 800),
        (Kind::Tunnel, 500, 550),
    ];
    room.make_room(&mut planned, &along, length);
    assert_eq!(room.deck, (300, 360), "the bridge is taken into the deck");
    assert_eq!(
        planned,
        vec![(Kind::Tunnel, 772, 800), (Kind::Tunnel, 500, 550)],
        "the jump on the ramps goes, the tunnel is cut back off them"
    );

    // Taking this one in would run the deck to within START_CLEAR of the
    // start: the bridge is cut back to its own side instead.
    let mut room = levels;
    let mut planned = vec![(bridge, 40, 310)];
    room.make_room(&mut planned, &along, length);
    assert_eq!(room.deck, levels.deck);
    assert_eq!(planned, vec![(bridge, 40, 298)]);
}

/// With every lap a figure eight, no other structure shares a deck's
/// ground, no deck reaches the start, and every crossing has its deck.
/// Slow, run with `--ignored`.
#[test]
#[ignore]
fn figure_eights_keep_their_decks_to_themselves() {
    use crate::world::{GenParams, WorldScale, WorldSpec};
    let params = GenParams::default()
        .apply_overrides("crossing=1")
        .expect("a knob");
    for seed in 1..=24u64 {
        let terrain = Terrain::with_spec(seed, WorldSpec::new(WorldScale::active(), params));
        let ring = terrain.race_circuit().expect("a circuit");
        let crossings = self_crossings(&ring[..ring.len() - 1]).len();
        let decks = terrain.structures().overpasses().count();
        assert_eq!(
            crossings, decks,
            "seed {seed}: {crossings} crossings, {decks} decks"
        );
        let Some(deck) = terrain.structures().overpasses().next() else {
            continue;
        };
        let length: f32 = ring.windows(2).map(|w| w[0].distance(w[1])).sum();
        assert!(
            deck.start > START_CLEAR && deck.end < length - START_CLEAR,
            "seed {seed}: deck {:.0}-{:.0} m on a {length:.0} m lap",
            deck.start,
            deck.end
        );
        let shared = terrain
            .structures()
            .list
            .iter()
            .filter(|s| !s.is_overpass() && !s.is_underpass())
            .find(|s| s.sections.iter().any(|c| deck.footprint(c.pos).is_some()));
        assert!(
            shared.is_none(),
            "seed {seed}: {:?} under the deck",
            shared.map(|s| (s.kind, s.start, s.end))
        );
    }
}
