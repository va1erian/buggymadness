//! The screens between picking a track and racing it: the car, then the time of day, shown on a turntable.
//!
//! Both screens share one state, [`Showroom`], and one scene ([`stage`]): a
//! car on a turntable under the sky of the hour being looked at. The flow is
//! pure - presses and seconds in, a [`Flow`] out - so it is tested without a
//! window; [`screens`] wires it to the game, [`draw`] draws it.
//!
//! Neither screen knows how many choices there are: the cars come from
//! `carmodel::Car::ALL` (with `Car::showcase` for their words), the times
//! from `conditions::PRESETS`.

use crate::conditions::PRESETS;

mod carousel;
mod draw;
mod screens;
mod stage;

#[cfg(test)]
mod tests;

pub(crate) use carousel::{ease_in_out, ease_out, Carousel, HourSweep, SLIDE};
pub(super) use draw::STEPS;
pub(super) use screens::touch_buttons;
pub(super) use stage::Stage;

/// Seconds the confirm takes to play out before the next screen.
pub(crate) const CONFIRM: f32 = 0.3;

/// Which screen: the steps after the track, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Car,
    Time,
}

impl Step {
    /// Where the step stands among all of them, the track's included: the
    /// track is `0`.
    pub(crate) fn number(self) -> usize {
        match self {
            Step::Car => 1,
            Step::Time => 2,
        }
    }
}

/// What a screen is told: a menu press, from whatever device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Press {
    Left,
    Right,
    Confirm,
    Back,
}

/// What the game does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flow {
    Stay,
    /// The car is chosen: on to the time.
    Chosen(Step),
    /// Back to an earlier step.
    Back(Step),
    /// Back to the track picker.
    Title,
    /// Everything is chosen: race.
    Race,
}

/// Both screens' state: what is chosen, and the clocks the animation runs on.
#[derive(Clone, Debug)]
pub(crate) struct Showroom {
    pub(crate) cars: Carousel,
    pub(crate) times: Carousel,
    /// The hour the scene is lit at, sweeping between choices.
    pub(crate) hour: HourSweep,
    /// The hour the race would run at now: the car screen shows it.
    saved_hour: f32,
    /// Seconds since the screen showing opened.
    pub(crate) opened: f32,
    /// Seconds since Confirm, while it plays out.
    pub(crate) leaving: Option<f32>,
    /// Seconds since the left and the right were last pressed, for the
    /// arrows' kick.
    pub(crate) kicks: [f32; 2],
    /// Seconds the screens have run, for the turntable and idle motion.
    pub(crate) clock: f32,
    /// The last frame's length, for the eye's adaptation.
    pub(crate) frame_dt: f32,
    /// For `--menu-tour`: choices are shown but not saved, and nothing races.
    pub(crate) dry_run: bool,
}

impl Default for Showroom {
    fn default() -> Self {
        Self::open(0, 1, crate::conditions::DEFAULT, 15.75)
    }
}

impl Showroom {
    /// Opened on the car screen: car `car` of `cars` chosen, conditions
    /// preset `conditions`, the scene lit at the hour the race is set for.
    pub(crate) fn open(car: usize, cars: usize, conditions: usize, hour: f32) -> Self {
        Self {
            cars: Carousel::new(cars, car),
            times: Carousel::new(PRESETS.len(), conditions),
            hour: HourSweep::new(hour),
            saved_hour: hour,
            opened: 0.0,
            leaving: None,
            kicks: [1.0; 2],
            clock: 0.0,
            frame_dt: 0.0,
            dry_run: false,
        }
    }

    /// The carousel `step` chooses with.
    pub(crate) fn carousel(&self, step: Step) -> &Carousel {
        match step {
            Step::Car => &self.cars,
            Step::Time => &self.times,
        }
    }

    /// The hour preset `index` runs at.
    fn preset_hour(index: usize) -> f32 {
        PRESETS[index % PRESETS.len()].hour
    }

    /// A press on `step`'s screen. Once Confirm is pressed the choice is
    /// made, and nothing more is taken until the next screen.
    pub(crate) fn press(&mut self, step: Step, press: Press) -> Flow {
        if self.leaving.is_some() {
            return Flow::Stay;
        }
        match press {
            Press::Left | Press::Right => {
                let (delta, kick) = if press == Press::Left {
                    (-1, 0)
                } else {
                    (1, 1)
                };
                self.kicks[kick] = 0.0;
                match step {
                    Step::Car => self.cars.step(delta),
                    Step::Time => {
                        self.times.step(delta);
                        self.hour.aim(Self::preset_hour(self.times.index()));
                    }
                }
                Flow::Stay
            }
            Press::Confirm => {
                self.leaving = Some(0.0);
                Flow::Stay
            }
            Press::Back => match step {
                Step::Car => Flow::Title,
                Step::Time => {
                    self.enter(Step::Car);
                    Flow::Back(Step::Car)
                }
            },
        }
    }

    /// Runs the clocks on `dt` seconds, finishing a confirm once it has
    /// played out.
    pub(crate) fn tick(&mut self, step: Step, dt: f32) -> Flow {
        let dt = dt.max(0.0);
        self.cars.tick(dt);
        self.times.tick(dt);
        self.hour.tick(dt);
        self.opened += dt;
        self.clock += dt;
        self.frame_dt = dt;
        for kick in &mut self.kicks {
            *kick = (*kick + dt).min(1.0);
        }
        let Some(leaving) = &mut self.leaving else {
            return Flow::Stay;
        };
        *leaving += dt;
        if *leaving < CONFIRM {
            return Flow::Stay;
        }
        self.leaving = None;
        match step {
            Step::Car => {
                self.enter(Step::Time);
                Flow::Chosen(Step::Car)
            }
            Step::Time => Flow::Race,
        }
    }

    /// Opens `step`'s screen: its entrance plays again, and the sky sweeps
    /// to the hour it shows.
    fn enter(&mut self, step: Step) {
        self.opened = 0.0;
        self.hour.aim(match step {
            Step::Car => self.saved_hour,
            Step::Time => Self::preset_hour(self.times.index()),
        });
    }
}
