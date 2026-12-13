//! Tests for the track screen's flow, its change of seed and its animation clocks, and the course measures.

use macroquad::prelude::*;

use super::facts::{climb, twist, twist_over};
use super::*;

const FRAME: f32 = 1.0 / 60.0;
/// The interface's entrance, as `hud::showroom` plays it.
const ENTRANCE_SECONDS: f32 = 0.5;

fn facts(seed: u64) -> TrackFacts {
    TrackFacts {
        seed,
        length_m: 3800.0,
        checkpoints: 16,
        ..Default::default()
    }
}

/// Ticks `show` for `seconds`, returning the first flow that is not
/// [`TrackFlow::Stay`].
fn run(show: &mut TrackShow, seconds: f32) -> TrackFlow {
    let mut flow = TrackFlow::Stay;
    let mut t = 0.0;
    while t < seconds && flow == TrackFlow::Stay {
        flow = show.tick(FRAME);
        t += FRAME;
    }
    flow
}

/// A screen opened on `seed` with its world ready and everything settled.
fn settled(seed: u64) -> TrackShow {
    let mut show = TrackShow::default();
    show.wait(seed);
    show.arrive(facts(seed));
    run(&mut show, 3.0);
    show
}

#[test]
fn seeds_step_either_way_or_jump_at_random() {
    assert_eq!(next_seed(1000, SeedPick::Next, 7), 1001);
    assert_eq!(next_seed(1000, SeedPick::Previous, 7), 999);
    assert_eq!(next_seed(0, SeedPick::Previous, 7), 0, "nothing before 0");
    assert_eq!(next_seed(1000, SeedPick::Random, 4_000_000_123), 123);
}

#[test]
fn the_screen_waits_with_its_seed_rolling_then_the_track_comes_in() {
    let mut show = TrackShow::default();
    show.wait(1000);
    assert!(show.busy() && !show.ready());
    assert_eq!(show.info_out(), 1.0, "nothing to show yet");
    assert_eq!(show.press(TrackPress::Confirm), TrackFlow::Stay);
    assert!(show.leaving.is_none(), "no track to choose yet");
    run(&mut show, 0.5);
    assert!(show.generating() > 0.9, "says it is generating");
    assert!(show.roll() > 0.0 && show.name.to == 1000 && !show.name.previous);
    show.arrive(facts(1000));
    assert!(show.ready());
    assert_eq!(show.veil(), 1.0, "the fly-over comes up from black");
    assert_eq!(
        (show.info_in(), show.count(), show.reveal()),
        (0.0, 0.0, 0.0)
    );
    run(&mut show, 0.2);
    assert!(show.veil() < 1.0 && show.info_in() > 0.0);
    run(&mut show, 3.0);
    assert_eq!(
        (show.info_in(), show.count(), show.reveal()),
        (1.0, 1.0, 1.0)
    );
    assert_eq!(show.veil(), 0.0);
}

#[test]
fn a_change_of_seed_plays_out_round_the_wait() {
    let mut show = settled(1000);
    assert_eq!(
        show.press(TrackPress::Next),
        TrackFlow::Generate(SeedPick::Next)
    );
    assert_eq!(show.kicks[1], 0.0, "the right arrow kicks");
    show.begin_change(1001, 1);
    assert_eq!(show.direction, 1);
    assert_eq!((show.name.from, show.name.to), (1000, 1001));
    assert!(show.name.previous);
    // The facts go out, the fly-over dims, then it says it is generating.
    run(&mut show, OUT * 0.5);
    let half = show.info_out();
    assert!(half > 0.0 && half < 1.0);
    assert!(show.generating() < 0.5);
    run(&mut show, OUT);
    assert_eq!(show.info_out(), 1.0);
    assert!((show.veil() - VEIL).abs() < 1.0e-4);
    run(&mut show, 0.5);
    assert_eq!(show.generating(), 1.0);
    // Busy: neither another seed nor a confirm is taken.
    assert_eq!(show.press(TrackPress::Previous), TrackFlow::Stay);
    assert_eq!(show.press(TrackPress::Random), TrackFlow::Stay);
    show.press(TrackPress::Confirm);
    assert!(show.leaving.is_none());
    // The world is ready: the veil lifts from where it was, the new facts
    // come in and count up.
    show.arrive(facts(1001));
    assert!(!show.busy());
    assert!((show.veil() - VEIL).abs() < 1.0e-4, "no jump in the veil");
    assert_eq!(show.info_out(), 0.0);
    assert_eq!(show.count(), 0.0);
    run(&mut show, IN * 0.5);
    let partway = show.info_in();
    assert!(partway > 0.0 && partway < 1.0);
    run(&mut show, 3.0);
    assert_eq!(show.facts.map(|f| f.seed), Some(1001));
    assert_eq!(show.count(), 1.0);
}

#[test]
fn a_failed_change_brings_the_old_track_back() {
    let mut show = settled(1000);
    show.press(TrackPress::Previous);
    show.begin_change(999, -1);
    run(&mut show, 1.0);
    show.abandon();
    assert!(show.ready());
    assert_eq!(show.name.to, 1000);
    assert_eq!(show.direction, 1, "back the way it went");
    run(&mut show, 3.0);
    assert_eq!(show.info_in(), 1.0);
    assert_eq!(show.veil(), 0.0);
}

#[test]
fn confirm_plays_out_then_goes_on_to_the_car() {
    let mut show = settled(1000);
    assert_eq!(show.press(TrackPress::Confirm), TrackFlow::Stay);
    assert!(show.leaving.is_some());
    // Committed: nothing more is taken.
    assert_eq!(show.press(TrackPress::Next), TrackFlow::Stay);
    assert_eq!(show.press(TrackPress::Back), TrackFlow::Stay);
    assert_eq!(run(&mut show, CONFIRM * 0.5), TrackFlow::Stay);
    assert_eq!(run(&mut show, 1.0), TrackFlow::Chosen);
    assert!(show.leaving.is_none());
}

#[test]
fn back_leaves_at_once_and_coming_back_plays_the_entrance_again() {
    let mut show = settled(1000);
    assert_eq!(show.press(TrackPress::Back), TrackFlow::Title);
    show.reopen();
    assert_eq!(show.opened, 0.0);
    assert_eq!(show.info_in(), 0.0, "the facts come in again");
    assert_eq!(show.veil(), 1.0, "and the fly-over up from black");
    assert!(show.ready());
    assert_eq!(show.name.to, 1000);
    run(&mut show, 3.0);
    assert_eq!(show.roll(), 1.0);
}

#[test]
fn the_clocks_stay_finite_and_ignore_time_running_backwards() {
    let mut show = settled(5);
    let before = show.clock;
    show.tick(-1.0);
    assert_eq!(show.clock, before);
    for _ in 0..10 {
        show.tick(1.0e6);
    }
    assert!(show.clock.is_finite() && show.clock <= 1.0e4);
    assert_eq!(show.kicks, [1.0, 1.0]);
}

#[test]
fn a_long_frame_does_not_skip_the_track_coming_in() {
    let mut show = TrackShow::default();
    show.wait(1000);
    show.arrive(facts(1000));
    // The frame that installed the world, held up for most of a second.
    show.tick(0.7);
    assert!(show.info_in() < 1.0 && show.opened < ENTRANCE_SECONDS);
    assert!(show.reveal() < 0.5, "the map still draws itself");
}

#[test]
fn a_course_is_measured_for_its_climb_and_its_bends() {
    assert_eq!(climb(&[]), 0.0);
    assert_eq!(climb(&[3.0, -2.0, 10.0]), 12.0);
    // A square lap of 4 km turns a full circle: 90 degrees a kilometre.
    let square = [
        Vec2::new(0.0, 0.0),
        Vec2::new(1000.0, 0.0),
        Vec2::new(1000.0, 1000.0),
        Vec2::new(0.0, 1000.0),
    ];
    assert!((twist_over(&square, 4000.0, 1) - 90.0).abs() < 1.0e-2);
    // The same square sampled every 10 m: measured over chords, it still
    // turns a full circle, give or take the corners' rounding.
    let side = |from: Vec2, to: Vec2| (0..100).map(move |i| from.lerp(to, i as f32 / 100.0));
    let fine: Vec<Vec2> = side(square[0], square[1])
        .chain(side(square[1], square[2]))
        .chain(side(square[2], square[3]))
        .chain(side(square[3], square[0]))
        .collect();
    assert!((twist(&fine, 4000.0) - 90.0).abs() < 1.0);
    // A wiggle shorter than the chords is not a bend.
    let wiggle: Vec<Vec2> = fine
        .iter()
        .enumerate()
        .map(|(i, p)| *p + Vec2::splat(if i % 2 == 0 { 0.5 } else { -0.5 }))
        .collect();
    assert!(twist(&wiggle, 4000.0) < 120.0);
    // A straight line has no bends, a short one nothing to measure.
    let straight: Vec<Vec2> = (0..10).map(|i| Vec2::new(i as f32, 0.0)).collect();
    assert!(twist(&straight[..2], 100.0) == 0.0);
    assert_eq!(twist(&square, 0.0), 0.0);
}
