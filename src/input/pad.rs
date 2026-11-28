//! Gamepad inputs: every button, trigger and stick direction as one bindable value.

#[cfg(not(target_os = "android"))]
use gilrs::{Axis, Button, Gamepad};

/// One thing on a gamepad that can be bound to an action. Sticks are split
/// into their four directions so a stick and a button bind the same way, and
/// every input reads as a value from 0 (at rest) to 1 (fully pressed) - the
/// triggers and sticks analog, the buttons on or off.
///
/// Named by position (`South` is A on an Xbox pad, cross on a PlayStation
/// one), the way gilrs reports them; [`PadInput::label`] gives the Xbox names
/// most people know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PadInput {
    South,
    East,
    North,
    West,
    LeftBumper,
    RightBumper,
    LeftTrigger,
    RightTrigger,
    Select,
    Start,
    LeftStickPress,
    RightStickPress,
    DPadUp,
    DPadDown,
    DPadLeft,
    DPadRight,
    LeftStickUp,
    LeftStickDown,
    LeftStickLeft,
    LeftStickRight,
    RightStickUp,
    RightStickDown,
    RightStickLeft,
    RightStickRight,
}

/// Small stick deflections are noise, not intent - every physical stick
/// rests slightly off-centre.
const DEADZONE: f32 = 0.15;

impl PadInput {
    pub(crate) const ALL: [PadInput; 24] = [
        PadInput::South,
        PadInput::East,
        PadInput::North,
        PadInput::West,
        PadInput::LeftBumper,
        PadInput::RightBumper,
        PadInput::LeftTrigger,
        PadInput::RightTrigger,
        PadInput::Select,
        PadInput::Start,
        PadInput::LeftStickPress,
        PadInput::RightStickPress,
        PadInput::DPadUp,
        PadInput::DPadDown,
        PadInput::DPadLeft,
        PadInput::DPadRight,
        PadInput::LeftStickUp,
        PadInput::LeftStickDown,
        PadInput::LeftStickLeft,
        PadInput::LeftStickRight,
        PadInput::RightStickUp,
        PadInput::RightStickDown,
        PadInput::RightStickLeft,
        PadInput::RightStickRight,
    ];

    /// The name written to the bindings file.
    pub(crate) fn name(self) -> &'static str {
        match self {
            PadInput::South => "South",
            PadInput::East => "East",
            PadInput::North => "North",
            PadInput::West => "West",
            PadInput::LeftBumper => "LeftBumper",
            PadInput::RightBumper => "RightBumper",
            PadInput::LeftTrigger => "LeftTrigger",
            PadInput::RightTrigger => "RightTrigger",
            PadInput::Select => "Select",
            PadInput::Start => "Start",
            PadInput::LeftStickPress => "LeftStickPress",
            PadInput::RightStickPress => "RightStickPress",
            PadInput::DPadUp => "DPadUp",
            PadInput::DPadDown => "DPadDown",
            PadInput::DPadLeft => "DPadLeft",
            PadInput::DPadRight => "DPadRight",
            PadInput::LeftStickUp => "LeftStickUp",
            PadInput::LeftStickDown => "LeftStickDown",
            PadInput::LeftStickLeft => "LeftStickLeft",
            PadInput::LeftStickRight => "LeftStickRight",
            PadInput::RightStickUp => "RightStickUp",
            PadInput::RightStickDown => "RightStickDown",
            PadInput::RightStickLeft => "RightStickLeft",
            PadInput::RightStickRight => "RightStickRight",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|input| input.name() == name)
    }

    /// What the options screen shows, in Xbox terms.
    pub(crate) fn label(self) -> &'static str {
        match self {
            PadInput::South => "A",
            PadInput::East => "B",
            PadInput::North => "Y",
            PadInput::West => "X",
            PadInput::LeftBumper => "LB",
            PadInput::RightBumper => "RB",
            PadInput::LeftTrigger => "LT",
            PadInput::RightTrigger => "RT",
            PadInput::Select => "VIEW",
            PadInput::Start => "MENU",
            PadInput::LeftStickPress => "LS",
            PadInput::RightStickPress => "RS",
            PadInput::DPadUp => "D-UP",
            PadInput::DPadDown => "D-DOWN",
            PadInput::DPadLeft => "D-LEFT",
            PadInput::DPadRight => "D-RIGHT",
            PadInput::LeftStickUp => "LS UP",
            PadInput::LeftStickDown => "LS DOWN",
            PadInput::LeftStickLeft => "LS LEFT",
            PadInput::LeftStickRight => "LS RIGHT",
            PadInput::RightStickUp => "RS UP",
            PadInput::RightStickDown => "RS DOWN",
            PadInput::RightStickLeft => "RS LEFT",
            PadInput::RightStickRight => "RS RIGHT",
        }
    }

    /// How far this input is pressed on `gamepad`, 0 to 1.
    #[cfg(not(target_os = "android"))]
    pub(crate) fn value(self, gamepad: &Gamepad<'_>) -> f32 {
        let button = |button: Button| {
            gamepad
                .button_data(button)
                .map(|data| data.value())
                .unwrap_or_else(|| f32::from(u8::from(gamepad.is_pressed(button))))
        };
        let stick = |axis: Axis, sign: f32| stick_value(gamepad.value(axis) * sign);
        match self {
            PadInput::South => button(Button::South),
            PadInput::East => button(Button::East),
            PadInput::North => button(Button::North),
            PadInput::West => button(Button::West),
            PadInput::LeftBumper => button(Button::LeftTrigger),
            PadInput::RightBumper => button(Button::RightTrigger),
            PadInput::LeftTrigger => button(Button::LeftTrigger2),
            PadInput::RightTrigger => button(Button::RightTrigger2),
            PadInput::Select => button(Button::Select),
            PadInput::Start => button(Button::Start),
            PadInput::LeftStickPress => button(Button::LeftThumb),
            PadInput::RightStickPress => button(Button::RightThumb),
            PadInput::DPadUp => button(Button::DPadUp),
            PadInput::DPadDown => button(Button::DPadDown),
            PadInput::DPadLeft => button(Button::DPadLeft),
            PadInput::DPadRight => button(Button::DPadRight),
            // gilrs reports stick Y positive upwards.
            PadInput::LeftStickUp => stick(Axis::LeftStickY, 1.0),
            PadInput::LeftStickDown => stick(Axis::LeftStickY, -1.0),
            PadInput::LeftStickLeft => stick(Axis::LeftStickX, -1.0),
            PadInput::LeftStickRight => stick(Axis::LeftStickX, 1.0),
            PadInput::RightStickUp => stick(Axis::RightStickY, 1.0),
            PadInput::RightStickDown => stick(Axis::RightStickY, -1.0),
            PadInput::RightStickLeft => stick(Axis::RightStickX, -1.0),
            PadInput::RightStickRight => stick(Axis::RightStickX, 1.0),
        }
    }
}

/// One direction of a stick axis, `along` that direction: past the deadzone
/// and rescaled so the edge of the deadzone reads 0 rather than jumping
/// straight to 0.15.
pub(super) fn stick_value(along: f32) -> f32 {
    ((along - DEADZONE) / (1.0 - DEADZONE)).clamp(0.0, 1.0)
}

/// The pad input an Android `KeyEvent.KEYCODE_*` reports, if any - Android
/// delivers a pad's buttons through the same key events as a keyboard.
#[cfg(any(target_os = "android", test))]
pub(super) fn android_input(keycode: i32) -> Option<PadInput> {
    Some(match keycode {
        19 => PadInput::DPadUp,
        20 => PadInput::DPadDown,
        21 => PadInput::DPadLeft,
        22 => PadInput::DPadRight,
        // DPAD_CENTER: the "OK" on TV remotes and some pads.
        23 | 96 => PadInput::South,
        97 => PadInput::East,
        99 => PadInput::West,
        100 => PadInput::North,
        102 => PadInput::LeftBumper,
        103 => PadInput::RightBumper,
        104 => PadInput::LeftTrigger,
        105 => PadInput::RightTrigger,
        106 => PadInput::LeftStickPress,
        107 => PadInput::RightStickPress,
        108 => PadInput::Start,
        109 => PadInput::Select,
        _ => return None,
    })
}
