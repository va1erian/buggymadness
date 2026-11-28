//! Tests for course layout and progress.

use super::*;
use crate::world::road_geometry::{self, Pavement};

/// A seed whose roads close into a lap, so the road course is the lap kind.
const SEED: u64 = 1;

fn is_road(terrain: &Terrain, pos: Vec3) -> bool {
    road_geometry::pavement(terrain.surface_class(pos.x, pos.z)).is_some()
}

#[test]
fn a_road_race_is_laid_out_entirely_on_the_road() {
    let terrain = Terrain::new(SEED);
    let course = Course::generate_for(Mode::Road, SEED, &terrain);
    assert_eq!(course.mode, Mode::Road, "this seed should have a route");

    assert_eq!(
        road_geometry::pavement(terrain.surface_class(course.start.x, course.start.z)),
        Some(Pavement::Tarmac),
        "start line is not on tarmac"
    );
    for (index, flag) in course.flags.iter().enumerate() {
        assert!(
            is_road(&terrain, flag.pos),
            "checkpoint {index} is off the road"
        );
    }
    // Tuning allows up to 12 CPU drivers; every grid slot must be on tarmac.
    for index in 0..12 {
        let (pos, _) = course.grid_slot(&terrain, index);
        assert!(is_road(&terrain, pos), "grid slot {index} is off the road");
        assert_eq!(
            road_geometry::pavement(terrain.surface_class(pos.x, pos.z)),
            Some(Pavement::Tarmac),
            "grid slot {index} is on a dirt sector"
        );
    }
}

#[test]
fn checkpoints_run_in_order_along_the_route() {
    let terrain = Terrain::new(SEED);
    let course = Course::generate_for(Mode::Road, SEED, &terrain);
    let route = course.route.as_ref().expect("a road race has a route");

    let mut previous = course.start_s;
    for flag in &course.flags {
        assert!(flag.route_s > previous, "checkpoints are out of order");
        previous = flag.route_s;
    }
    if route.is_closed() {
        // A lap finishes back on the start line.
        let last = course.flags.last().unwrap().pos;
        let gap = Vec2::new(last.x - course.start.x, last.z - course.start.z).length();
        assert!(gap < 1.0, "lap finishes {gap} m from the start line");
    }
}

#[test]
fn the_same_seed_gives_the_same_road_course() {
    let terrain = Terrain::new(SEED);
    let a = Course::generate_for(Mode::Road, SEED, &terrain);
    let b = Course::generate_for(Mode::Road, SEED, &terrain);
    assert_eq!(a.flags.len(), b.flags.len());
    for (x, y) in a.flags.iter().zip(&b.flags) {
        assert_eq!(x.pos, y.pos);
    }
    assert_eq!(a.start, b.start);
}

#[test]
fn a_flag_rally_has_no_route_and_keeps_its_old_grid() {
    let terrain = Terrain::new(SEED);
    let course = Course::generate_for(Mode::Flags, SEED, &terrain);
    assert_eq!(course.mode, Mode::Flags);
    assert!(course.route.is_none());
    assert!(
        course.route_guide(Vec2::ZERO, 0, 20.0, 0.0).is_none(),
        "a flag rally has no road to aim along"
    );

    // Slot 0 sits four metres to the player's right, as it always has.
    let (pos, heading) = course.grid_slot(&terrain, 0);
    let right = Quat::from_rotation_y(course.start_heading) * Vec3::X;
    assert!((pos.x - (course.start.x + right.x * 4.0)).abs() < 1e-3);
    assert!((pos.z - (course.start.z + right.z * 4.0)).abs() < 1e-3);
    assert_eq!(heading, course.start_heading);
}

#[test]
fn the_aim_never_runs_past_the_turnaround_of_a_there_and_back() {
    let course = course_over(out_and_back());
    let index = course
        .flags
        .iter()
        .position(|f| (f.route_s - 1000.0).abs() < 1e-3)
        .unwrap();

    // Sitting near the turnaround with a long lookahead: the aim stays on
    // the tip rather than pointing on back down the return leg.
    let aim = course
        .route_guide(Vec2::new(990.0, 0.0), index, 500.0, 0.0)
        .expect("a road race has a guide")
        .aim;
    assert!(aim.distance(Vec2::new(1000.0, 0.0)) < 1.0, "aimed at {aim}");
}

/// A road 1 km straight out along +x and back again, as a there-and-back
/// route is: the same polyline twice.
fn out_and_back() -> Route {
    Route::new(vec![Vec2::ZERO, Vec2::new(1000.0, 0.0), Vec2::ZERO], false).unwrap()
}

/// A course over `route` with flags at its checkpoint stops, no terrain.
fn course_over(route: Route) -> Course {
    let flags = checkpoint_stops(&route, GRID_DEPTH)
        .into_iter()
        .map(|s| {
            let at = route.at(s).0;
            Flag {
                pos: Vec3::new(at.x, 0.0, at.y),
                split: None,
                route_s: s,
            }
        })
        .collect();
    Course {
        mode: Mode::Road,
        flags,
        next: 0,
        start: Vec3::ZERO,
        start_heading: 0.0,
        route: Some(route),
        start_s: GRID_DEPTH,
    }
}

#[test]
fn a_there_and_back_makes_its_turnaround_a_checkpoint() {
    let route = out_and_back();
    let stops = checkpoint_stops(&route, GRID_DEPTH);

    assert!(
        stops.iter().any(|&s| (s - 1000.0).abs() < 1e-3),
        "no checkpoint at the turnaround: {stops:?}"
    );
    assert!((stops.last().unwrap() - route.length()).abs() < 1e-3);

    // No two consecutive checkpoints may be close enough that taking one
    // takes the other too - which would skip the U-turn.
    for pair in stops.windows(2) {
        let (a, b) = (route.at(pair[0]).0, route.at(pair[1]).0);
        assert!(
            a.distance(b) > 2.0 * FLAG_PICKUP_RADIUS,
            "checkpoints at {} and {} overlap",
            pair[0],
            pair[1]
        );
    }
}

#[test]
fn a_driver_past_the_turnaround_aims_back_along_the_return_leg() {
    let course = course_over(out_and_back());
    let turn = course
        .flags
        .iter()
        .position(|f| (f.route_s - 1000.0).abs() < 1e-3)
        .unwrap();

    // 40 m back down the road from the tip, having taken the turnaround
    // checkpoint. The outbound leg is the same road at the same spot, so a
    // search that reached it would aim at a point behind the car.
    let aim = course
        .route_guide(Vec2::new(960.0, 0.0), turn + 1, 20.0, 0.0)
        .unwrap()
        .aim;
    assert!(aim.x < 960.0, "aimed back at the turnaround: {aim}");
}

#[test]
fn modes_cycle() {
    assert_eq!(Mode::Flags.next(), Mode::Road);
    assert_eq!(Mode::Road.next(), Mode::Flags);
}
