//! Keyboard and gamepad input mapped to driver controls and menu actions.
//!
//! Gameplay never asks about a key or a button directly: it asks about an
//! [`Action`], and [`Bindings`] says which keys and pad inputs perform it.
//! Menus ask about a [`MenuAction`], which has fixed keys and pad buttons so
//! a bad rebind can never lock the player out of the options screen.

use std::collections::VecDeque;

use macroquad::prelude::*;

use gilrs::{EventType, GamepadId, Gilrs};

use crate::vehicle::Controls;

mod bindings;
mod device;
mod keys;
mod pad;
mod rumble;
#[cfg(test)]
mod tests;

pub(crate) use bindings::{Action, Binding, Bindings, KEY_SLOTS, PAD_SLOTS};
pub(crate) use device::{next_device, Device, HoldRepeat, PadEvent};
pub(crate) use keys::key_name;
pub(crate) use pad::PadInput;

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
}

impl MenuAction {
    fn keys(self) -> &'static [KeyCode] {
        match self {
            MenuAction::Up => &[KeyCode::Up],
            MenuAction::Down => &[KeyCode::Down],
            MenuAction::Left => &[KeyCode::Left],
            MenuAction::Right => &[KeyCode::Right],
            MenuAction::Confirm => &[KeyCode::Enter, KeyCode::KpEnter],
            MenuAction::Back => &[KeyCode::Escape],
            MenuAction::Alternate => &[KeyCode::Tab],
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
        }
    }

    /// What help text calls this action's main key or button on `device`.
    pub(crate) fn label(self, device: Device) -> &'static str {
        match device {
            Device::Pad => self.pads()[0].label(),
            Device::Keyboard => match self {
                MenuAction::Up => "UP",
                MenuAction::Down => "DOWN",
                MenuAction::Left => "LEFT",
                MenuAction::Right => "RIGHT",
                MenuAction::Confirm => "ENTER",
                MenuAction::Back => "ESC",
                MenuAction::Alternate => "TAB",
            },
        }
    }
}

/// The keyboard, read live from macroquad, and the first connected gamepad,
/// sampled once per frame by [`Input::begin_frame`] so every caller that
/// frame sees the same presses.
pub(crate) struct Input {
    /// `None` when no gamepad backend works on this machine - the game is
    /// keyboard-only then, not broken.
    gilrs: Option<Gilrs>,
    /// The pad being read, while one is connected.
    pad: Option<GamepadId>,
    /// Every pad input's value this frame, in [`PadInput::ALL`] order.
    values: [f32; PadInput::ALL.len()],
    /// Which inputs were held last frame, for edge detection.
    held_before: [bool; PadInput::ALL.len()],
    /// The device pressed most recently, for prompts.
    device: Device,
    /// Pads connected or disconnected and not yet announced.
    events: VecDeque<PadEvent>,
    rumble: rumble::Rumble,
}

impl Input {
    pub(crate) fn new() -> Self {
        Self {
            gilrs: Gilrs::new().ok(),
            pad: None,
            values: [0.0; PadInput::ALL.len()],
            held_before: [false; PadInput::ALL.len()],
            device: Device::Keyboard,
            events: VecDeque::new(),
            rumble: rumble::Rumble::default(),
        }
    }

    /// Samples the gamepad for this frame. Call once, before anything asks
    /// about input.
    pub(crate) fn begin_frame(&mut self) {
        for (before, &value) in self.held_before.iter_mut().zip(&self.values) {
            *before = value > PRESS_THRESHOLD;
        }
        self.values = [0.0; PadInput::ALL.len()];
        let key_pressed = !get_keys_pressed().is_empty();
        let Some(gilrs) = &mut self.gilrs else {
            self.device = next_device(self.device, key_pressed, false);
            return;
        };
        // Draining the event queue is what keeps gilrs's per-pad state
        // current; the comings and goings are kept for a banner.
        while let Some(event) = gilrs.next_event() {
            let name = || gilrs.gamepad(event.id).name().to_owned();
            match event.event {
                EventType::Connected => self.events.push_back(PadEvent::Connected(name())),
                EventType::Disconnected => {
                    let active = self.pad == Some(event.id);
                    if active {
                        self.rumble.stop();
                    }
                    self.events.push_back(PadEvent::Disconnected {
                        name: name(),
                        active,
                    });
                }
                _ => {}
            }
        }
        let gamepad = gilrs
            .gamepads()
            .find(|(_, pad)| pad.is_connected())
            .map(|(id, _)| id);
        if gamepad != self.pad {
            // A different pad (or none): nothing it holds is a fresh press.
            self.held_before = [true; PadInput::ALL.len()];
            self.pad = gamepad;
        }
        if let Some(id) = self.pad {
            let gamepad = gilrs.gamepad(id);
            for (value, input) in self.values.iter_mut().zip(PadInput::ALL) {
                *value = input.value(&gamepad);
            }
        }
        let pad_pressed = self.any_pad_pressed().is_some();
        self.device = match self.pad {
            Some(_) => next_device(self.device, key_pressed, pad_pressed),
            None => Device::Keyboard,
        };
    }

    /// The next pad connection or disconnection not yet announced.
    pub(crate) fn take_event(&mut self) -> Option<PadEvent> {
        self.events.pop_front()
    }

    /// The device the player last pressed something on - always the
    /// keyboard while no pad is connected.
    pub(crate) fn device(&self) -> Device {
        self.device
    }

    /// A short force-feedback pulse on the pad being read, `strength` 0 to
    /// 1, lasting `ms`. Does nothing without a pad that supports it.
    pub(crate) fn rumble(&mut self, strength: f32, ms: u32) {
        if let (Some(gilrs), Some(id)) = (&mut self.gilrs, self.pad) {
            self.rumble.pulse(gilrs, id, strength, ms, get_time());
        }
    }

    /// The name of the gamepad being read, if one is connected.
    pub(crate) fn pad_name(&self) -> Option<String> {
        let (gilrs, id) = (self.gilrs.as_ref()?, self.pad?);
        Some(gilrs.gamepad(id).name().to_owned())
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
        binding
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
        action.keys().iter().any(|&key| is_key_pressed(key))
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
