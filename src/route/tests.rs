//! Tests for route planning.

use super::*;

fn square() -> Route {
    let corners = vec![
        Vec2::new(0.0, 0.0),
        Vec2::new(100.0, 0.0),
        Vec2::new(100.0, 100.0),
        Vec2::new(0.0, 100.0),
    ];
    Route::new(corners, true).unwrap()
}

#[test]
fn a_closed_route_gains_its_closing_segment() {
    let route = square();
    assert!((route.length() - 400.0).abs() < 1e-3);
}

#[test]
fn arc_length_wraps_on_a_closed_route_and_clamps_on_an_open_one() {
    let closed = square();
    let (wrapped, _) = closed.at(450.0);
    let (direct, _) = closed.at(50.0);
    assert!(wrapped.distance(direct) < 1e-3);

    let open = Route::new(vec![Vec2::ZERO, Vec2::new(10.0, 0.0)], false).unwrap();
    assert_eq!(open.at(-5.0).0, Vec2::ZERO);
    assert_eq!(open.at(99.0).0, Vec2::new(10.0, 0.0));
}

#[test]
fn direction_follows_the_segment() {
    let route = square();
    assert!(route.at(50.0).1.distance(Vec2::X) < 1e-4);
    assert!(route.at(150.0).1.distance(Vec2::Y) < 1e-4);
}

#[test]
fn nearest_only_looks_inside_its_window() {
    let route = square();
    // (0, 1) is beside the start, and also beside the very end of the lap.
    let pos = Vec2::new(0.0, 1.0);
    let early = route.nearest(pos, 0.0, 50.0);
    let late = route.nearest(pos, 350.0, 400.0);
    assert!(early < 5.0, "early window found s = {early}");
    assert!(late > 395.0, "late window found s = {late}");
}

#[test]
fn a_degenerate_polyline_is_no_route() {
    assert!(Route::new(vec![Vec2::ZERO, Vec2::ZERO], false).is_none());
    assert!(Route::new(vec![Vec2::ZERO], true).is_none());
}

/// A graph over `lines`, one link per line, joining the given site pair.
fn graph_of<'a>(links: &[(usize, usize)], lines: &'a [Vec<Vec2>]) -> Graph<'a> {
    let links: Vec<Link> = links
        .iter()
        .zip(lines)
        .map(|(&(a, b), line)| Link {
            a,
            b,
            length: line.windows(2).map(|w| w[0].distance(w[1])).sum(),
        })
        .collect();
    let nodes = links.iter().map(|l| l.a.max(l.b) + 1).max().unwrap();
    let mut adjacent = vec![Vec::new(); nodes];
    for (i, l) in links.iter().enumerate() {
        adjacent[l.a].push(i);
        adjacent[l.b].push(i);
    }
    Graph {
        links,
        adjacent,
        lines: lines.iter().map(|l| l.as_slice()).collect(),
    }
}

#[test]
fn dijkstra_finds_the_short_way_round() {
    // A triangle a-b-c with a long direct a-c link: the lap must not use
    // the link it was asked to go round.
    let lines = [
        vec![Vec2::new(0.0, 0.0), Vec2::new(400.0, 0.0)],
        vec![Vec2::new(400.0, 0.0), Vec2::new(400.0, 400.0)],
        vec![Vec2::new(0.0, 0.0), Vec2::new(400.0, 400.0)],
    ];
    let graph = graph_of(&[(0, 1), (1, 2), (0, 2)], &lines);

    let lap = graph.best_lap().expect("a triangle has a lap");
    assert!((lap.length() - 1365.0).abs() < 1.0);
}

#[test]
fn a_square_lap_does_not_run_alongside_itself() {
    let square = Route::new(
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(300.0, 0.0),
            Vec2::new(300.0, 300.0),
            Vec2::new(0.0, 300.0),
        ],
        true,
    )
    .unwrap();
    assert!(!square.runs_alongside_itself());
}

#[test]
fn a_lap_that_is_a_spur_out_and_back_runs_alongside_itself() {
    // Out along one road and back along another 10 m away: the shape of the
    // lap that a checkpoint on the return leg could be taken from the
    // outbound one.
    let spur = Route::new(
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(1000.0, 0.0),
            Vec2::new(1000.0, 10.0),
            Vec2::new(0.0, 10.0),
        ],
        true,
    )
    .unwrap();
    assert!(spur.runs_alongside_itself());
}

#[test]
fn a_v_shaped_tip_is_a_cusp_and_a_right_angle_is_not() {
    // A long thin wedge: the lap turns almost all the way round at the tip.
    let wedge = Route::new(
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(300.0, 0.0),
            Vec2::new(0.0, 30.0),
        ],
        true,
    )
    .unwrap();
    assert!(wedge.has_cusp());

    let square = square();
    assert!(!square.has_cusp());
}
#[test]
fn a_hairpin_with_wide_legs_is_fine() {
    let hairpin = Route::new(
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(400.0, 0.0),
            Vec2::new(400.0, 120.0),
            Vec2::new(0.0, 120.0),
        ],
        true,
    )
    .unwrap();
    assert!(!hairpin.runs_alongside_itself());
}

#[test]
fn the_planner_prefers_a_clean_lap_to_one_nearer_the_target_length() {
    // Two separate networks. One is a spur lap right on the target length,
    // two parallel roads 10 m apart; the other is a square lap well off it.
    // The square is the one worth racing.
    let lines = [
        vec![Vec2::new(5000.0, 5000.0), Vec2::new(5300.0, 5000.0)],
        vec![Vec2::new(5300.0, 5000.0), Vec2::new(5300.0, 5300.0)],
        vec![Vec2::new(5300.0, 5300.0), Vec2::new(5000.0, 5300.0)],
        vec![Vec2::new(5000.0, 5300.0), Vec2::new(5000.0, 5000.0)],
        vec![Vec2::new(0.0, 0.0), Vec2::new(1000.0, 0.0)],
        vec![Vec2::new(0.0, 10.0), Vec2::new(1000.0, 10.0)],
    ];
    let graph = graph_of(&[(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (4, 5)], &lines);

    let lap = graph.best_lap().expect("the square is a lap");
    assert!(
        (lap.length() - 1200.0).abs() < 1.0,
        "picked a lap of {} m",
        lap.length()
    );
}

#[test]
fn the_planner_still_returns_a_lap_when_every_lap_has_a_defect() {
    // Only the spur: a poor lap, but a lap, and better than none.
    let lines = [
        vec![Vec2::new(0.0, 0.0), Vec2::new(1000.0, 0.0)],
        vec![Vec2::new(0.0, 10.0), Vec2::new(1000.0, 10.0)],
    ];
    let graph = graph_of(&[(0, 1), (0, 1)], &lines);

    let lap = graph.best_lap().expect("a defective lap is still a lap");
    assert!(lap.runs_alongside_itself());
}
