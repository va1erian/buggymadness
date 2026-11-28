//! Which device the player last touched, pad hotplug notices and held-input repeat.

/// The kind of device the player used most recently, so on-screen help can
/// name the buttons they are actually holding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Device {
    #[default]
    Keyboard,
    Pad,
    /// A touchscreen: the on-screen buttons and driving pad are showing.
    Touch,
}

/// The device to show prompts for after a frame in which a key was pressed
/// (`key`) or a pad input was (`pad`). Nothing pressed keeps the current one,
/// so resting hands do not flip the prompts back and forth; the pad wins a
/// tie, being the rarer and more deliberate of the two.
pub(crate) fn next_device(current: Device, key: bool, pad: bool) -> Device {
    match (key, pad) {
        (_, true) => Device::Pad,
        (true, false) => Device::Keyboard,
        (false, false) => current,
    }
}

/// A gamepad coming or going, for a banner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PadEvent {
    Connected(String),
    Disconnected {
        name: String,
        /// Whether it was the pad being read - losing it mid-race pauses.
        active: bool,
    },
}

/// Turns a held input into repeated steps, the way a held key repeats in a
/// text field: one step on the press, then after a pause a steady stream
/// that speeds up, and whose steps grow, the longer it is held - so a seed
/// can be walked one at a time or wound through thousands.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HoldRepeat {
    /// How long the input has been held, or `None` while it is up.
    held_for: Option<f32>,
    /// `held_for` at which the next repeat fires.
    next_at: f32,
}

/// Hold this long before the first repeat.
const REPEAT_DELAY: f32 = 0.4;

impl HoldRepeat {
    /// Whether a hold is under way - one that started with a fresh press.
    pub(crate) fn holding(&self) -> bool {
        self.held_for.is_some()
    }

    /// Advances by `dt` with the input `held` or not, and returns how big a
    /// step to take this frame - 0 for none.
    pub(crate) fn tick(&mut self, held: bool, dt: f32) -> u64 {
        if !held {
            self.held_for = None;
            return 0;
        }
        let Some(held_for) = self.held_for else {
            self.held_for = Some(0.0);
            self.next_at = REPEAT_DELAY;
            return 1;
        };
        let held_for = held_for + dt;
        self.held_for = Some(held_for);
        if held_for < self.next_at {
            return 0;
        }
        // Ten repeats a second at first, thirty after a couple of seconds.
        let interval = if held_for < 2.0 { 0.1 } else { 1.0 / 30.0 };
        self.next_at = (self.next_at + interval).max(held_for);
        match held_for {
            t if t < 2.5 => 1,
            t if t < 5.0 => 10,
            t if t < 8.0 => 100,
            _ => 1000,
        }
    }
}
