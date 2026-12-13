//! The track screen: a fly-over of the course with its facts, where the seed is chosen before the car and the time.
//!
//! Like [`super::showroom`], its state ([`TrackShow`]) is pure - presses and
//! seconds in, a [`TrackFlow`] out - so it is tested without a window;
//! [`screen`] wires it to the game and its world generation, [`view`] draws
//! it, [`facts`] measures a course for it.
//!
//! A change of seed plays in three parts: the facts slide out while the
//! fly-over dims, the screen says what is being generated while the new
//! world grows on its own thread, and the new track's facts slide in, its
//! numbers counting up and its map drawing itself along the lap.

use super::showroom::{ease_in_out, ease_out, CONFIRM};
use crate::hud::TrackFacts;

mod facts;
mod screen;
mod view;

#[cfg(test)]
mod tests;

pub(super) use screen::touch_buttons;

/// Seconds the facts take to slide out when the seed changes.
pub(crate) const OUT: f32 = 0.28;
/// Seconds the next track's facts take to come in once its world is ready.
pub(crate) const IN: f32 = 0.45;
/// Seconds after arriving the numbers start counting, and take to count up.
const COUNT_DELAY: f32 = 0.15;
pub(crate) const COUNT: f32 = 0.9;
/// Seconds the map takes to draw the lap.
pub(crate) const DRAW: f32 = 1.8;
/// Seconds the seed takes to roll to the next.
pub(crate) const ROLL: f32 = 0.6;
/// How dark the fly-over goes while the next world grows.
pub(crate) const VEIL: f32 = 0.6;
/// Clocks stop counting here, so one left on a screen for days stays finite.
const LONG: f32 = 1.0e4;
/// The most one frame moves the animation on: a frame held up by a world
/// being installed must not skip the entrance it starts.
const MAX_STEP: f32 = 0.05;

/// What the track screen is told: a menu press, from whatever device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackPress {
    Previous,
    Next,
    Random,
    Confirm,
    Back,
}

/// Which seed to go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeedPick {
    Previous,
    Next,
    Random,
}

/// What the game does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackFlow {
    Stay,
    /// Generate another seed's world, staying on the screen.
    Generate(SeedPick),
    /// The track is chosen: on to the car.
    Chosen,
    /// Back to the title's grid.
    Title,
}

/// The seed `pick` goes to from `current`; `random` is a fresh random
/// number, for [`SeedPick::Random`].
pub(crate) fn next_seed(current: u64, pick: SeedPick, random: u64) -> u64 {
    match pick {
        SeedPick::Previous => current.saturating_sub(1),
        SeedPick::Next => current.saturating_add(1),
        SeedPick::Random => random % 1_000_000_000,
    }
}

/// A change of seed under way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Change {
    /// Seconds since it was asked for.
    pub(crate) since: f32,
    /// The seed coming.
    pub(crate) seed: u64,
}

/// The seed in the big type, rolling from one number to another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NameRoll {
    pub(crate) from: u64,
    pub(crate) to: u64,
    /// Seconds since it started.
    pub(crate) since: f32,
    /// Whether `from` was on screen, and slides away.
    pub(crate) previous: bool,
}

/// The track screen's state: the track showing, a change under way, and the
/// clocks the animation runs on.
#[derive(Clone, Debug)]
pub(crate) struct TrackShow {
    /// Seconds since the screen opened: the header, the map and the words
    /// come in on it.
    pub(crate) opened: f32,
    /// Seconds since the track showing arrived: its facts come in on it.
    pub(crate) arrived: f32,
    /// The track showing, once its world is ready.
    pub(crate) facts: Option<TrackFacts>,
    pub(crate) change: Option<Change>,
    pub(crate) name: NameRoll,
    /// `1` for a step on, `-1` for one back: which way things slide.
    pub(crate) direction: i32,
    /// How dark the fly-over was when the track arrived, lifting from there.
    veil_from: f32,
    /// Seconds since Confirm, while it plays out.
    pub(crate) leaving: Option<f32>,
    /// Seconds since the left and the right were last pressed.
    pub(crate) kicks: [f32; 2],
    /// Seconds the screen has run, for the pulses and the spinner.
    pub(crate) clock: f32,
}

impl Default for TrackShow {
    fn default() -> Self {
        Self {
            opened: 0.0,
            arrived: 0.0,
            facts: None,
            change: None,
            name: NameRoll {
                from: 0,
                to: 0,
                since: ROLL,
                previous: false,
            },
            direction: 0,
            veil_from: 1.0,
            leaving: None,
            kicks: [1.0; 2],
            clock: 0.0,
        }
    }
}

impl TrackShow {
    /// Opens the screen afresh while `seed`'s world is generated: nothing to
    /// show but the seed, until [`Self::arrive`].
    pub(crate) fn wait(&mut self, seed: u64) {
        *self = Self {
            change: Some(Change { since: OUT, seed }),
            name: NameRoll {
                from: 0,
                to: seed,
                since: 0.0,
                previous: false,
            },
            ..Self::default()
        };
    }

    /// Opens the screen again on the track already showing - back from the
    /// car - with everything coming in again.
    pub(crate) fn reopen(&mut self) {
        self.opened = 0.0;
        self.arrived = 0.0;
        self.leaving = None;
        self.kicks = [1.0; 2];
        self.direction = 0;
        self.veil_from = 1.0;
        self.name = NameRoll {
            from: 0,
            to: self.name.to,
            since: 0.0,
            previous: false,
        };
    }

    /// A press. Nothing more is taken once Confirm is, and another seed is
    /// not asked for while one is still being generated.
    pub(crate) fn press(&mut self, press: TrackPress) -> TrackFlow {
        if self.leaving.is_some() {
            return TrackFlow::Stay;
        }
        let pick = match press {
            TrackPress::Previous => SeedPick::Previous,
            TrackPress::Next => SeedPick::Next,
            TrackPress::Random => SeedPick::Random,
            TrackPress::Confirm => {
                if self.ready() {
                    self.leaving = Some(0.0);
                }
                return TrackFlow::Stay;
            }
            TrackPress::Back => return TrackFlow::Title,
        };
        match pick {
            SeedPick::Previous => self.kicks[0] = 0.0,
            SeedPick::Next => self.kicks[1] = 0.0,
            SeedPick::Random => {}
        }
        if self.change.is_some() {
            return TrackFlow::Stay;
        }
        TrackFlow::Generate(pick)
    }

    /// Whether a track is showing and settled enough to be chosen.
    pub(crate) fn ready(&self) -> bool {
        self.facts.is_some() && self.change.is_none()
    }

    /// Starts the change to `seed`, which is being generated: the facts go
    /// out towards `-direction`, and the seed rolls to the new one.
    pub(crate) fn begin_change(&mut self, seed: u64, direction: i32) {
        self.change = Some(Change { since: 0.0, seed });
        self.direction = direction.signum();
        self.name = NameRoll {
            from: self.name.to,
            to: seed,
            since: 0.0,
            previous: true,
        };
    }

    /// The change could not be made: the track showing comes back in.
    pub(crate) fn abandon(&mut self) {
        let Some(change) = self.change.take() else {
            return;
        };
        let seed = self.facts.map_or(change.seed, |f| f.seed);
        self.veil_from = VEIL;
        self.arrived = 0.0;
        self.direction = -self.direction;
        self.name = NameRoll {
            from: self.name.to,
            to: seed,
            since: 0.0,
            previous: true,
        };
    }

    /// The track `facts` describe is ready and showing: its facts come in.
    pub(crate) fn arrive(&mut self, facts: TrackFacts) {
        self.veil_from = if self.facts.is_none() {
            1.0
        } else {
            self.veil()
        };
        if self.name.to != facts.seed {
            self.name = NameRoll {
                from: self.name.to,
                to: facts.seed,
                since: 0.0,
                previous: self.facts.is_some(),
            };
        }
        self.change = None;
        self.arrived = 0.0;
        self.facts = Some(facts);
    }

    /// Runs the clocks on `dt` seconds; [`TrackFlow::Chosen`] once a confirm
    /// has played out.
    pub(crate) fn tick(&mut self, dt: f32) -> TrackFlow {
        let dt = dt.clamp(0.0, MAX_STEP);
        let run = |clock: &mut f32| *clock = (*clock + dt).min(LONG);
        run(&mut self.opened);
        run(&mut self.arrived);
        run(&mut self.clock);
        run(&mut self.name.since);
        if let Some(change) = &mut self.change {
            run(&mut change.since);
        }
        for kick in &mut self.kicks {
            *kick = (*kick + dt).min(1.0);
        }
        let Some(leaving) = &mut self.leaving else {
            return TrackFlow::Stay;
        };
        *leaving += dt;
        if *leaving < CONFIRM {
            return TrackFlow::Stay;
        }
        self.leaving = None;
        TrackFlow::Chosen
    }

    /// How far the facts have gone out for a change, `0..1` eased.
    pub(crate) fn info_out(&self) -> f32 {
        self.change.map_or(0.0, |c| ease_in_out(c.since / OUT))
    }

    /// How far the track's facts have come in, `0..1` eased.
    pub(crate) fn info_in(&self) -> f32 {
        ease_out(self.arrived / IN)
    }

    /// How far the numbers have counted up, `0..1` eased.
    pub(crate) fn count(&self) -> f32 {
        ease_out((self.arrived - COUNT_DELAY) / COUNT)
    }

    /// How much of the lap the map has drawn, `0..1`: off quickly, slowing
    /// to close the loop.
    pub(crate) fn reveal(&self) -> f32 {
        ease_out(self.arrived / DRAW)
    }

    /// How far the generating state has come in, once the facts are all
    /// but out, `0..1`.
    pub(crate) fn generating(&self) -> f32 {
        self.change
            .map_or(0.0, |c| ease_out((c.since - OUT * 0.6) / 0.3))
    }

    /// How dark the fly-over is veiled, `0..1`: darkening for a change,
    /// lifting once the next track is there.
    pub(crate) fn veil(&self) -> f32 {
        match self.change {
            Some(c) => VEIL * ease_out(c.since / OUT),
            None => self.veil_from * (1.0 - ease_out(self.arrived / (IN * 1.4))),
        }
    }

    /// How far the seed has rolled, `0..1` eased.
    pub(crate) fn roll(&self) -> f32 {
        ease_in_out(self.name.since / ROLL)
    }

    /// Whether a world is being generated for the screen.
    pub(crate) fn busy(&self) -> bool {
        self.change.is_some()
    }
}
