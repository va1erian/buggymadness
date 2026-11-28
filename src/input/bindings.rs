//! Which keys and gamepad inputs drive each action, and saving that to disk.

use std::fs;
use std::path::PathBuf;

use macroquad::prelude::KeyCode;

use super::keys::{key_from_name, key_name};
use super::pad::PadInput;

const FILE_NAME: &str = "bindings.txt";
/// The line in the bindings file that holds the rumble setting.
const RUMBLE: &str = "rumble";

/// Keyboard keys an action can be bound to at once.
pub(crate) const KEY_SLOTS: usize = 3;
/// Gamepad inputs an action can be bound to at once.
pub(crate) const PAD_SLOTS: usize = 2;

/// Something the player does, independent of which key or button does it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Throttle,
    Brake,
    SteerLeft,
    SteerRight,
    Handbrake,
    Boost,
    Respawn,
    Camera,
    Pause,
}

impl Action {
    pub(crate) const ALL: [Action; 9] = [
        Action::Throttle,
        Action::Brake,
        Action::SteerLeft,
        Action::SteerRight,
        Action::Handbrake,
        Action::Boost,
        Action::Respawn,
        Action::Camera,
        Action::Pause,
    ];

    /// The name written to the bindings file.
    fn name(self) -> &'static str {
        match self {
            Action::Throttle => "throttle",
            Action::Brake => "brake",
            Action::SteerLeft => "steer_left",
            Action::SteerRight => "steer_right",
            Action::Handbrake => "handbrake",
            Action::Boost => "boost",
            Action::Respawn => "respawn",
            Action::Camera => "camera",
            Action::Pause => "pause",
        }
    }

    /// What the options screen calls it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Action::Throttle => "THROTTLE / PITCH UP",
            Action::Brake => "BRAKE / PITCH DOWN",
            Action::SteerLeft => "STEER / ROLL LEFT",
            Action::SteerRight => "STEER / ROLL RIGHT",
            Action::Handbrake => "HANDBRAKE",
            Action::Boost => "BOOST",
            Action::Respawn => "RESPAWN",
            Action::Camera => "CAMERA",
            Action::Pause => "PAUSE",
        }
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|&a| a == self)
            .expect("every action is in ALL")
    }
}

/// The keys and pad inputs bound to one action. Empty slots stay where they
/// are rather than closing up, so the options screen's columns stay put.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Binding {
    pub(crate) keys: [Option<KeyCode>; KEY_SLOTS],
    pub(crate) pads: [Option<PadInput>; PAD_SLOTS],
}

/// Every action's binding, and the one other controller setting.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bindings {
    actions: [Binding; Action::ALL.len()],
    /// Whether big hits shake the gamepad.
    pub(crate) rumble: bool,
}

impl Default for Bindings {
    /// WASD and ZQSD (AZERTY) and the arrow keys all drive, because the
    /// backend reports layout keycodes, not physical positions: a QWERTY-only
    /// mapping leaves a French keyboard unable to accelerate or turn left.
    ///
    /// On a pad the analog triggers are throttle and brake, so easing off the
    /// gas into a corner works the way a real pedal does, and the bumpers are
    /// left free for handbrake and boost - the arcade-racer convention.
    fn default() -> Self {
        use KeyCode as K;
        use PadInput as P;
        let bind = |keys: &[K], pads: &[P]| {
            let mut binding = Binding {
                keys: [None; KEY_SLOTS],
                pads: [None; PAD_SLOTS],
            };
            for (slot, &key) in binding.keys.iter_mut().zip(keys) {
                *slot = Some(key);
            }
            for (slot, &pad) in binding.pads.iter_mut().zip(pads) {
                *slot = Some(pad);
            }
            binding
        };
        Self {
            actions: [
                bind(&[K::W, K::Z, K::Up], &[P::RightTrigger]),
                bind(&[K::S, K::Down], &[P::LeftTrigger]),
                bind(&[K::A, K::Q, K::Left], &[P::LeftStickLeft, P::DPadLeft]),
                bind(&[K::D, K::Right], &[P::LeftStickRight, P::DPadRight]),
                bind(&[K::Space], &[P::LeftBumper]),
                bind(&[K::LeftShift, K::RightShift], &[P::RightBumper]),
                bind(&[K::R], &[P::Select]),
                bind(&[K::C], &[P::North]),
                bind(&[K::P], &[P::Start]),
            ],
            rumble: true,
        }
    }
}

impl Bindings {
    pub(crate) fn get(&self, action: Action) -> &Binding {
        &self.actions[action.index()]
    }

    /// Binds `key` to `action`'s keyboard slot `slot`, taking it off any other
    /// action first so one key never fires two of them.
    pub(crate) fn set_key(&mut self, action: Action, slot: usize, key: KeyCode) {
        for binding in &mut self.actions {
            for bound in &mut binding.keys {
                if *bound == Some(key) {
                    *bound = None;
                }
            }
        }
        self.actions[action.index()].keys[slot] = Some(key);
    }

    /// Binds `input` to `action`'s pad slot `slot`, taking it off any other
    /// action first.
    pub(crate) fn set_pad(&mut self, action: Action, slot: usize, input: PadInput) {
        for binding in &mut self.actions {
            for bound in &mut binding.pads {
                if *bound == Some(input) {
                    *bound = None;
                }
            }
        }
        self.actions[action.index()].pads[slot] = Some(input);
    }

    pub(crate) fn clear_key(&mut self, action: Action, slot: usize) {
        self.actions[action.index()].keys[slot] = None;
    }

    pub(crate) fn clear_pad(&mut self, action: Action, slot: usize) {
        self.actions[action.index()].pads[slot] = None;
    }

    /// The keys bound to `action`, as "W / Z / UP", for help text.
    pub(crate) fn describe_keys(&self, action: Action) -> String {
        let names: Vec<&str> = self
            .get(action)
            .keys
            .iter()
            .flatten()
            .filter_map(|&key| key_name(key))
            .collect();
        if names.is_empty() {
            "(unbound)".to_owned()
        } else {
            names.join(" / ")
        }
    }

    /// The pad inputs bound to `action`, as "LS LEFT / D-LEFT", for help text.
    pub(crate) fn describe_pads(&self, action: Action) -> String {
        let names: Vec<&str> = self
            .get(action)
            .pads
            .iter()
            .flatten()
            .map(|pad| pad.label())
            .collect();
        if names.is_empty() {
            "(unbound)".to_owned()
        } else {
            names.join(" / ")
        }
    }

    /// Loads the saved bindings, falling back to the default for any action
    /// the file is missing or garbles - an older file still works, and a
    /// broken one cannot leave the buggy undriveable.
    pub(crate) fn load() -> Self {
        match fs::read_to_string(path()) {
            Ok(text) => Self::parse(&text),
            Err(_) => Self::default(),
        }
    }

    pub(crate) fn save(&self) {
        if let Err(error) = fs::write(path(), self.serialise()) {
            eprintln!("could not write {}: {error}", path().display());
        }
    }

    /// One line per action: its name, then each key slot and each pad slot,
    /// `-` for an empty one. Plain text, like the records and tuning files,
    /// so it can be fixed by hand.
    pub(crate) fn serialise(&self) -> String {
        let mut text = String::from("# buggymadness controls: action, keys, then pad inputs\n");
        for (action, binding) in Action::ALL.iter().zip(&self.actions) {
            text.push_str(action.name());
            for key in binding.keys {
                text.push(' ');
                text.push_str(key.and_then(key_name).unwrap_or("-"));
            }
            for pad in binding.pads {
                text.push(' ');
                text.push_str(pad.map_or("-", PadInput::name));
            }
            text.push('\n');
        }
        text.push_str(RUMBLE);
        text.push_str(if self.rumble { " on\n" } else { " off\n" });
        text
    }

    pub(crate) fn parse(text: &str) -> Self {
        let mut bindings = Self::default();
        for line in text.lines() {
            let mut fields = line.split_whitespace();
            if line.split_whitespace().next() == Some(RUMBLE) {
                // Anything but a clear "on" or "off" keeps the default.
                match fields.nth(1) {
                    Some("on") => bindings.rumble = true,
                    Some("off") => bindings.rumble = false,
                    _ => {}
                }
                continue;
            }
            let Some(action) = fields
                .next()
                .and_then(|name| Action::ALL.into_iter().find(|a| a.name() == name))
            else {
                continue;
            };
            let fields: Vec<&str> = fields.collect();
            if fields.len() != KEY_SLOTS + PAD_SLOTS {
                continue;
            }
            let mut binding = Binding {
                keys: [None; KEY_SLOTS],
                pads: [None; PAD_SLOTS],
            };
            for (slot, name) in binding.keys.iter_mut().zip(&fields[..KEY_SLOTS]) {
                *slot = key_from_name(name);
            }
            for (slot, name) in binding.pads.iter_mut().zip(&fields[KEY_SLOTS..]) {
                *slot = PadInput::from_name(name);
            }
            bindings.actions[action.index()] = binding;
        }
        bindings
    }
}

fn path() -> PathBuf {
    crate::storage::data_path(FILE_NAME)
}
