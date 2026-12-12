//! Keyboard and gamepad input mapped to driver controls and menu actions.
//!
//! Gameplay never asks about a key or a button directly: it asks about an
//! [`Action`], and [`Bindings`] says which keys and pad inputs perform it.
//! Menus ask about a [`MenuAction`], which has fixed keys and pad buttons so
//! a bad rebind can never lock the player out of the options screen.
//!
//! A touchscreen joins in through [`TouchButton`]s, which each screen lays out
//! and hands to [`Input::touch_buttons`]: a tap on one then reads as its
//! menu action or binding, so the screens need no touch logic of their own.

use std::collections::VecDeque;

use macroquad::prelude::*;

use crate::vehicle::Controls;

#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_os = "android"))]
mod backend;
mod bindings;
mod device;
mod keys;
mod pad;
#[cfg(not(target_os = "android"))]
mod rumble;
#[cfg(test)]
mod tests;
mod touch;

pub(crate) use bindings::{Action, Binding, Bindings, KEY_SLOTS, PAD_SLOTS};
pub(crate) use device::{next_device, Device, HoldRepeat, PadEvent};
pub(crate) use keys::key_name;
pub(crate) use pad::PadInput;
pub(crate) use touch::{button_row, race_layout, ui_scale, RaceLayout, Tap, Touch, TouchButton};

#[cfg(target_os = "android")]
use android::Backend;
#[cfg(not(target_os = "android"))]
use backend::Backend;

/// What a pad backend found this frame.
#[derive(Clone, Copy, Debug, Default)]
struct PadPoll {
    connected: bool,
    /// A different pad (or none) from last frame.
    switched: bool,
}

/// An input counts as held, for edge detection and digital actions, past
/// this much travel - halfway down a trigger or across a stick.
const PRESS_THRESHOLD: f32 = 0.5;

/// Menu navigation, the same everywhere: arrows or the d-pad and left stick
/// to move, Enter or A to confirm, Escape or B to go back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    Up,
    Down,
    Left,
    Right,
    Confirm,
    Back,
    /// Clears a binding on the options screen; picks a random seed elsewhere.
    Alternate,
    /// The title's track picker: the page of seeds before or after.
    PagePrev,
    PageNext,
    /// The title's way into the custom generation screen.
    Custom,
}

impl MenuAction {
    fn keys(self) -> &'static [KeyCode] {
        match self {
            MenuAction::Up => &[KeyCode::Up],
            MenuAction::Down => &[KeyCode::Down],
            MenuAction::Left => &[KeyCode::Left],
            MenuAction::Right => &[KeyCode::Right],
            MenuAction::Confirm => &[KeyCode::Enter, KeyCode::KpEnter],
            // Android's Back key or gesture reads as Back too.
            MenuAction::Back => &[KeyCode::Escape, KeyCode::Back],
            MenuAction::Alternate => &[KeyCode::Tab],
            MenuAction::PagePrev => &[KeyCode::PageUp],
            MenuAction::PageNext => &[KeyCode::PageDown],
            MenuAction::Custom => &[KeyCode::G],
        }
    }

    fn pads(self) -> &'static [PadInput] {
        match self {
            MenuAction::Up => &[PadInput::DPadUp, PadInput::LeftStickUp],
            MenuAction::Down => &[PadInput::DPadDown, PadInput::LeftStickDown],
            MenuAction::Left => &[PadInput::DPadLeft, PadInput::LeftStickLeft],
            MenuAction::Right => &[PadInput::DPadRight, PadInput::LeftStickRight],
            MenuAction::Confirm => &[PadInput::South, PadInput::Start],
            MenuAction::Back => &[PadInput::East],
            MenuAction::Alternate => &[PadInput::North],
            MenuAction::PagePrev => &[PadInput::LeftBumper],
            MenuAction::PageNext => &[PadInput::RightBumper],
            MenuAction::Custom => &[PadInput::West],
        }
    }

    /// What help text calls this action's main key or button on `device`.
    pub(crate) fn label(self, device: Device) -> &'static str {
        match device {
            Device::Pad => self.pads()[0].label(),
            Device::Keyboard | Device::Touch => match self {
                MenuAction::Up => "UP",
                MenuAction::Down => "DOWN",
                MenuAction::Left => "LEFT",
                MenuAction::Right => "RIGHT",
                MenuAction::Confirm => "ENTER",
                MenuAction::Back => "ESC",
                MenuAction::Alternate => "TAB",
                MenuAction::PagePrev => "PG UP",
                MenuAction::PageNext => "PG DN",
                MenuAction::Custom => "G",
            },
        }
    }
}

/// The keyboard, read live from macroquad, and the first connected gamepad,
/// sampled once per frame by [`Input::begin_frame`] so every caller that
/// frame sees the same presses.
pub(crate) struct Input {
    /// The pad: gilrs on desktop, the JNI bridge on Android.
    backend: Backend,
    /// Whether a pad is connected.
    connected: bool,
    /// Every pad input's value this frame, in [`PadInput::ALL`] order.
    values: [f32; PadInput::ALL.len()],
    /// Which inputs were held last frame, for edge detection.
    held_before: [bool; PadInput::ALL.len()],
    /// The device pressed most recently, for prompts.
    device: Device,
    /// Pads connected or disconnected and not yet announced.
    events: VecDeque<PadEvent>,
    /// Fingers on the screen.
    touch: Touch,
    /// What the touch buttons tapped this frame did.
    taps: Vec<Tap>,
    /// Whether the touch controls were showing going into this frame.
    touch_shown: bool,
}

impl Input {
    pub(crate) fn new() -> Self {
        let device = Self::default_device();
        Self {
            backend: Backend::new(),
            connected: false,
            values: [0.0; PadInput::ALL.len()],
            held_before: [false; PadInput::ALL.len()],
            device,
            events: VecDeque::new(),
            touch: Touch::default(),
            taps: Vec::new(),
            touch_shown: device == Device::Touch,
        }
    }

    /// Samples the gamepad for this frame. Call once, before anything asks
    /// about input.
    pub(crate) fn begin_frame(&mut self) {
        for (before, &value) in self.held_before.iter_mut().zip(&self.values) {
            *before = value > PRESS_THRESHOLD;
        }
        self.values = [0.0; PadInput::ALL.len()];
        // Android's Back gesture arrives as a key, and keys miniquad cannot
        // name (a phone's side buttons) as `Unknown`; neither means a phone
        // being used by touch has switched to a keyboard.
        let key_pressed = get_keys_pressed()
            .iter()
            .any(|&key| !matches!(key, KeyCode::Back | KeyCode::Unknown));
        let poll = self.backend.poll(&mut self.values, &mut self.events);
        if poll.switched {
            // A different pad (or none): nothing it holds is a fresh press.
            self.held_before = [true; PadInput::ALL.len()];
        }
        self.connected = poll.connected;
        self.touch.poll();
        self.taps.clear();
        self.touch_shown = self.device == Device::Touch;
        let pad_pressed = self.connected && self.any_pad_pressed().is_some();
        self.device = if self.touch.active() {
            Device::Touch
        } else if self.connected {
            next_device(self.device, key_pressed, pad_pressed)
        } else if key_pressed {
            Device::Keyboard
        } else if self.device == Device::Pad {
            // The pad went away: back to whatever the machine is driven by
            // without one.
            Self::default_device()
        } else {
            self.device
        };
    }

    /// A phone starts on its touchscreen, anything else on its keyboard.
    fn default_device() -> Device {
        if cfg!(target_os = "android") {
            Device::Touch
        } else {
            Device::Keyboard
        }
    }

    /// Hit-tests this frame's taps against `buttons`, the current screen's
    /// touch buttons, so [`Input::menu`] and [`Input::pressed`] see them.
    /// Call once a frame, after [`Input::begin_frame`].
    ///
    /// Buttons only take taps while they were showing: the first touch after
    /// a pad or keyboard just brings the controls back, rather than pressing
    /// a button that was not drawn.
    pub(crate) fn touch_buttons(&mut self, buttons: &[TouchButton]) {
        if self.touch_shown {
            self.taps = self.touch.tapped(buttons);
        }
    }

    /// Whether a touch button doing `tap` was tapped this frame.
    pub(crate) fn tapped(&self, tap: Tap) -> bool {
        self.taps.contains(&tap)
    }

    /// Digits tapped on the seed keypad this frame.
    pub(crate) fn tapped_digits(&self) -> impl Iterator<Item = char> + '_ {
        self.taps.iter().filter_map(|tap| match tap {
            Tap::Digit(digit) => Some(*digit),
            _ => None,
        })
    }

    /// A sideways swipe that ended this frame: 1 for a finger moving left
    /// (on to what lies to the right), -1 for one moving right.
    pub(crate) fn swiped(&self) -> Option<i32> {
        self.touch.swipe()
    }

    /// The fingers on the screen, for drawing the driving pad.
    pub(crate) fn touch(&self) -> &Touch {
        &self.touch
    }

    /// The touch driving pad's controls, added to the bound ones while the
    /// touchscreen is in use.
    pub(crate) fn touch_controls(&mut self, layout: &RaceLayout) -> Option<Controls> {
        (self.device == Device::Touch).then(|| self.touch.drive(layout))
    }

    /// Lets go of the touch steering stick - see [`Touch::release_stick`].
    pub(crate) fn release_stick(&mut self) {
        self.touch.release_stick();
    }

    /// The next pad connection or disconnection not yet announced.
    pub(crate) fn take_event(&mut self) -> Option<PadEvent> {
        self.events.pop_front()
    }

    /// Acts as if `device` was the last used - for a tool screenshotting
    /// another device's layout. It holds until another device is used.
    pub(crate) fn assume_device(&mut self, device: Device) {
        self.device = device;
    }

    /// The device the player last pressed something on - always the
    /// keyboard while no pad is connected.
    pub(crate) fn device(&self) -> Device {
        self.device
    }

    /// A short force-feedback pulse on the pad being read, `strength` 0 to
    /// 1, lasting `ms`. Does nothing without a pad that supports it.
    pub(crate) fn rumble(&mut self, strength: f32, ms: u32) {
        self.backend.rumble(strength, ms);
    }

    /// The name of the gamepad being read, if one is connected.
    pub(crate) fn pad_name(&self) -> Option<String> {
        self.backend.pad_name()
    }

    fn pad_value(&self, input: PadInput) -> f32 {
        self.values[pad_index(input)]
    }

    fn pad_pressed(&self, input: PadInput) -> bool {
        let index = pad_index(input);
        self.values[index] > PRESS_THRESHOLD && !self.held_before[index]
    }

    /// The first pad input pressed this frame - for binding one.
    pub(crate) fn any_pad_pressed(&self) -> Option<PadInput> {
        PadInput::ALL
            .into_iter()
            .find(|&input| self.pad_pressed(input))
    }

    /// How far `action` is being performed, 0 to 1: the furthest of every
    /// key and pad input bound to it.
    pub(crate) fn value(&self, bindings: &Bindings, action: Action) -> f32 {
        binding_value(bindings.get(action), is_key_down, |pad| self.pad_value(pad))
    }

    /// Whether `action` was started this frame - the edge, for one-shot
    /// actions like respawning.
    pub(crate) fn pressed(&self, bindings: &Bindings, action: Action) -> bool {
        let binding = bindings.get(action);
        self.tapped(Tap::Game(action))
            || binding
                .keys
                .iter()
                .flatten()
                .any(|&key| is_key_pressed(key))
            || binding
                .pads
                .iter()
                .flatten()
                .any(|&pad| self.pad_pressed(pad))
    }

    pub(crate) fn menu(&self, action: MenuAction) -> bool {
        self.tapped(Tap::Menu(action))
            || action.keys().iter().any(|&key| is_key_pressed(key))
            || action.pads().iter().any(|&pad| self.pad_pressed(pad))
    }

    /// Whether `action` is held down at all, for inputs that repeat.
    pub(crate) fn menu_held(&self, action: MenuAction) -> bool {
        action.keys().iter().any(|&key| is_key_down(key))
            || action
                .pads()
                .iter()
                .any(|&pad| self.pad_value(pad) > PRESS_THRESHOLD)
    }

    /// The driver's inputs this frame.
    pub(crate) fn controls(&self, bindings: &Bindings) -> Controls {
        controls_from(|action| self.value(bindings, action))
    }
}

fn pad_index(input: PadInput) -> usize {
    PadInput::ALL
        .iter()
        .position(|&known| known == input)
        .expect("every pad input is in ALL")
}

/// The furthest any of `binding`'s inputs is pressed, 0 to 1.
fn binding_value(
    binding: &Binding,
    key_down: impl Fn(KeyCode) -> bool,
    pad_value: impl Fn(PadInput) -> f32,
) -> f32 {
    let keys = if binding.keys.iter().flatten().any(|&key| key_down(key)) {
        1.0
    } else {
        0.0
    };
    binding
        .pads
        .iter()
        .flatten()
        .map(|&pad| pad_value(pad))
        .fold(keys, f32::max)
}

/// Builds the driver's controls from each action's value.
///
/// Steering and pitch share inputs: on the ground they steer and drive, in
/// the air they roll and pitch the chassis - nose up on throttle, nose down
/// on brake, the natural mapping when you are already holding the
/// accelerator off a jump. Opposing inputs cancel, so holding both at once
/// is neutral rather than one silently winning.
fn controls_from(value: impl Fn(Action) -> f32) -> Controls {
    let throttle = (value(Action::Throttle) - value(Action::Brake)).clamp(-1.0, 1.0);
    Controls {
        throttle,
        steer: (value(Action::SteerRight) - value(Action::SteerLeft)).clamp(-1.0, 1.0),
        handbrake: value(Action::Handbrake) > PRESS_THRESHOLD,
        boost: value(Action::Boost) > PRESS_THRESHOLD,
        air_pitch: throttle,
    }
}

/// The bound controls with the touch driving pad's added, when it is in use:
/// either alone drives normally, and both at once saturate rather than one
/// overriding the other.
pub(crate) fn with_touch(bound: Controls, touch: Option<Controls>) -> Controls {
    let Some(touch) = touch else {
        return bound;
    };
    let throttle = (bound.throttle + touch.throttle).clamp(-1.0, 1.0);
    Controls {
        throttle,
        steer: (bound.steer + touch.steer).clamp(-1.0, 1.0),
        handbrake: bound.handbrake || touch.handbrake,
        boost: bound.boost || touch.boost,
        air_pitch: throttle,
    }
}
