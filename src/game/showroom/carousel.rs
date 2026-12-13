//! A wrap-around choice from a list, remembering its last change for the slide from one item to the next.

use super::super::pause::wrap_step;

/// Seconds a change of item takes to slide in.
pub(crate) const SLIDE: f32 = 0.32;

/// Seconds the sky takes to sweep from one hour to another.
pub(crate) const SWEEP: f32 = 0.5;

/// Clocks stop counting here, so one left on a screen for days stays finite.
const LONG: f32 = 1.0e4;

/// Slow in, slow out: `0..1` to `0..1`.
pub(crate) fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) * 0.5
    }
}

/// Quick out, slow in: `0..1` to `0..1`.
pub(crate) fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Which of `count` items is chosen, and the step that chose it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Carousel {
    count: usize,
    index: usize,
    /// The item before the last step, sliding out while the new one slides in.
    previous: usize,
    /// `1` for the last step on (to the right), `-1` for one back.
    direction: i32,
    /// Seconds since the last step; [`SLIDE`] or more once it has settled.
    since: f32,
}

impl Carousel {
    /// `count` items (at least one), `index` chosen and settled.
    pub(crate) fn new(count: usize, index: usize) -> Self {
        let count = count.max(1);
        let index = index % count;
        Self {
            count,
            index,
            previous: index,
            direction: 1,
            since: SLIDE,
        }
    }

    pub(crate) fn index(&self) -> usize {
        self.index
    }

    pub(crate) fn previous(&self) -> usize {
        self.previous
    }

    pub(crate) fn direction(&self) -> i32 {
        self.direction
    }

    /// Moves `delta` items along, wrapping round either end, and starts the
    /// slide - from wherever a slide still running has got to.
    pub(crate) fn step(&mut self, delta: i32) {
        if delta == 0 || self.count < 2 {
            return;
        }
        self.previous = self.index;
        self.index = wrap_step(self.index, self.count, delta);
        self.direction = delta.signum();
        self.since = 0.0;
    }

    pub(crate) fn tick(&mut self, dt: f32) {
        self.since = (self.since + dt.max(0.0)).min(LONG);
    }

    /// How far the slide has got, eased: `0` just stepped, `1` settled.
    pub(crate) fn progress(&self) -> f32 {
        ease_in_out(self.since / SLIDE)
    }

    /// Seconds since the last step.
    pub(crate) fn since(&self) -> f32 {
        self.since
    }
}

/// The hour shown, sweeping from one to another rather than snapping.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HourSweep {
    from: f32,
    to: f32,
    since: f32,
}

impl HourSweep {
    /// Holding still at `hour`.
    pub(crate) fn new(hour: f32) -> Self {
        Self {
            from: hour,
            to: hour,
            since: SWEEP,
        }
    }

    /// Starts sweeping to `hour` from the hour showing now, the short way
    /// round the clock.
    pub(crate) fn aim(&mut self, hour: f32) {
        if (hour - self.to).abs() < 1.0e-4 {
            return;
        }
        self.from = self.value();
        self.to = hour;
        self.since = 0.0;
    }

    pub(crate) fn tick(&mut self, dt: f32) {
        self.since = (self.since + dt.max(0.0)).min(LONG);
    }

    /// The hour showing, `0..24`.
    pub(crate) fn value(&self) -> f32 {
        let gap = (self.to - self.from + 12.0).rem_euclid(24.0) - 12.0;
        (self.from + gap * ease_in_out(self.since / SWEEP)).rem_euclid(24.0)
    }

    /// The hour being swept to.
    #[cfg(test)]
    pub(crate) fn target(&self) -> f32 {
        self.to
    }
}
