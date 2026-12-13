//! Tests for the car and time screens' flow, choices and animation clocks.

use super::carousel::SWEEP;
use super::*;

const FRAME: f32 = 1.0 / 60.0;

/// Ticks `showroom` on `step` for `seconds`, returning the first flow that
/// is not [`Flow::Stay`].
fn run(showroom: &mut Showroom, step: Step, seconds: f32) -> Flow {
    let mut flow = Flow::Stay;
    let mut t = 0.0;
    while t < seconds && flow == Flow::Stay {
        flow = showroom.tick(step, FRAME);
        t += FRAME;
    }
    flow
}

#[test]
fn choices_wrap_round_both_ends() {
    let mut cars = Carousel::new(3, 2);
    cars.step(1);
    assert_eq!(cars.index(), 0);
    assert_eq!(cars.previous(), 2);
    assert_eq!(cars.direction(), 1);
    cars.step(-1);
    assert_eq!(cars.index(), 2);
    assert_eq!(cars.direction(), -1);
    // One item has nowhere to go, and nothing slides.
    let mut one = Carousel::new(1, 0);
    one.step(1);
    assert_eq!(one.index(), 0);
    assert_eq!(one.progress(), 1.0);
    // An index past the end is taken round.
    assert_eq!(Carousel::new(2, 5).index(), 1);
}

#[test]
fn a_slide_eases_in_over_its_time_and_settles() {
    let mut cars = Carousel::new(2, 0);
    assert_eq!(cars.progress(), 1.0, "settled when opened");
    cars.step(1);
    assert_eq!(cars.progress(), 0.0);
    let mut last = 0.0;
    let mut t = 0.0;
    while t < SLIDE - FRAME {
        cars.tick(FRAME);
        t += FRAME;
        let p = cars.progress();
        assert!(p >= last && p < 1.0, "monotonic, not done early");
        last = p;
    }
    cars.tick(2.0 * FRAME);
    assert_eq!(cars.progress(), 1.0);
    // Eased: slow at both ends.
    assert!(ease_in_out(0.1) < 0.1 && ease_in_out(0.9) > 0.9);
    assert!((ease_in_out(0.5) - 0.5).abs() < 1.0e-6);
    assert!(ease_out(0.2) > 0.2);
}

#[test]
fn the_hour_sweeps_the_short_way_round_midnight() {
    let mut hour = HourSweep::new(23.0);
    hour.aim(5.5);
    hour.tick(SWEEP * 0.5);
    let mid = hour.value();
    assert!(
        !(5.6..22.9).contains(&mid),
        "through midnight, not noon: {mid}"
    );
    hour.tick(SWEEP);
    assert!((hour.value() - 5.5).abs() < 1.0e-4);
    // Retargeted mid-sweep, it carries on from where it has got to.
    let mut hour = HourSweep::new(12.0);
    hour.aim(18.0);
    hour.tick(SWEEP * 0.5);
    let at = hour.value();
    hour.aim(6.0);
    assert!((hour.value() - at).abs() < 1.0e-4, "no jump");
}

#[test]
fn confirm_leads_from_car_to_time_to_race() {
    let mut showroom = Showroom::open(0, 2, 0, 15.75);
    assert_eq!(showroom.press(Step::Car, Press::Right), Flow::Stay);
    assert_eq!(showroom.cars.index(), 1);
    assert_eq!(showroom.press(Step::Car, Press::Confirm), Flow::Stay);
    // Committed: nothing changes the choice while the confirm plays.
    assert_eq!(showroom.press(Step::Car, Press::Left), Flow::Stay);
    assert_eq!(showroom.press(Step::Car, Press::Back), Flow::Stay);
    assert_eq!(showroom.cars.index(), 1);
    assert_eq!(run(&mut showroom, Step::Car, 1.0), Flow::Chosen(Step::Car));
    assert_eq!(showroom.opened, 0.0, "the time screen's entrance plays");
    // The sky sweeps to the preset shown.
    assert_eq!(showroom.hour.target(), PRESETS[0].hour);
    showroom.press(Step::Time, Press::Left);
    assert_eq!(showroom.times.index(), PRESETS.len() - 1);
    assert_eq!(showroom.hour.target(), PRESETS[PRESETS.len() - 1].hour);
    showroom.press(Step::Time, Press::Confirm);
    assert_eq!(run(&mut showroom, Step::Time, CONFIRM * 0.5), Flow::Stay);
    assert_eq!(run(&mut showroom, Step::Time, 1.0), Flow::Race);
}

#[test]
fn back_returns_a_step_with_the_choices_kept() {
    let mut showroom = Showroom::open(1, 3, 2, 15.75);
    showroom.press(Step::Car, Press::Right);
    showroom.press(Step::Car, Press::Confirm);
    run(&mut showroom, Step::Car, 1.0);
    showroom.press(Step::Time, Press::Right);
    let (car, time) = (showroom.cars.index(), showroom.times.index());
    assert_eq!(
        showroom.press(Step::Time, Press::Back),
        Flow::Back(Step::Car)
    );
    assert_eq!(showroom.cars.index(), car);
    assert_eq!(showroom.times.index(), time);
    // The car screen shows the car at the hour the race is set for.
    assert_eq!(showroom.hour.target(), 15.75);
    assert_eq!(showroom.press(Step::Car, Press::Back), Flow::Title);
}

#[test]
fn the_arrows_kick_when_pressed_and_settle() {
    let mut showroom = Showroom::open(0, 2, 0, 12.0);
    assert_eq!(showroom.kicks, [1.0, 1.0]);
    showroom.press(Step::Car, Press::Left);
    assert_eq!(showroom.kicks[0], 0.0);
    run(&mut showroom, Step::Car, 2.0);
    assert_eq!(showroom.kicks, [1.0, 1.0]);
}

#[test]
fn the_steps_are_numbered_after_the_track() {
    assert_eq!(Step::Car.number(), 1);
    assert_eq!(Step::Time.number(), 2);
}
