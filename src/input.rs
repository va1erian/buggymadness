//! Keyboard and gamepad input mapped to driver controls.

use macroquad::prelude::*;

use gilrs::{Axis, Button, Gilrs};

use crate::vehicle::Controls;

/// Maps the keyboard to normalised driver inputs.
///
/// Steering and pitch share the same keys: on the ground they steer and drive,
/// in the air they roll and pitch the chassis.
///
/// Several keys are accepted per action because the backend reports layout
/// keycodes, not physical positions. On AZERTY the key where QWERTY has `W` is
/// labelled `Z`, and the one where QWERTY has `A` is `Q`, so a QWERTY-only
/// mapping leaves a French keyboard unable to accelerate or turn left. Arrow
/// keys work on every layout and are the reliable fallback.
pub(crate) fn read_controls(gilrs: Option<&Gilrs>) -> Controls {
    /// WASD, ZQSD (AZERTY), and the arrow keys.
    const FORWARD: &[KeyCode] = &[KeyCode::W, KeyCode::Z, KeyCode::Up];
    const BACKWARD: &[KeyCode] = &[KeyCode::S, KeyCode::Down];
    const LEFT: &[KeyCode] = &[KeyCode::A, KeyCode::Q, KeyCode::Left];
    const RIGHT: &[KeyCode] = &[KeyCode::D, KeyCode::Right];

    let axis = |positive: &[KeyCode], negative: &[KeyCode]| {
        let mut value = 0.0;
        if positive.iter().any(|&key| is_key_down(key)) {
            value += 1.0;
        }
        if negative.iter().any(|&key| is_key_down(key)) {
            value -= 1.0;
        }
        value
    };

    let throttle = axis(FORWARD, BACKWARD);
    let keyboard = Controls {
        throttle,
        steer: axis(RIGHT, LEFT),
        handbrake: is_key_down(KeyCode::Space),
        boost: is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift),
        // Nose up on throttle, nose down on brake - the natural mapping when you
        // are already holding the accelerator off a jump.
        air_pitch: throttle,
    };

    let Some(gamepad) = read_gamepad_controls(gilrs) else {
        return keyboard;
    };

    // Keyboard and gamepad simply add: either one alone drives normally, and
    // pressing both at once just saturates at full deflection instead of one
    // silently overriding the other.
    let throttle = (keyboard.throttle + gamepad.throttle).clamp(-1.0, 1.0);
    Controls {
        throttle,
        steer: (keyboard.steer + gamepad.steer).clamp(-1.0, 1.0),
        handbrake: keyboard.handbrake || gamepad.handbrake,
        boost: keyboard.boost || gamepad.boost,
        air_pitch: throttle,
    }
}

/// Maps the first connected gamepad to normalised driver inputs, or `None` if
/// no backend is available or no pad is connected.
///
/// Steering comes from the left stick's analog deflection. Throttle and brake
/// are the analog triggers rather than digital buttons, so easing off the gas
/// into a corner works the way it does with a real pedal. The shoulder
/// buttons are left free for handbrake and boost, matching the arcade-racer
/// convention of "triggers accelerate, bumpers do everything else".
fn read_gamepad_controls(gilrs: Option<&Gilrs>) -> Option<Controls> {
    /// Small stick deflections are noise, not intent - every physical stick
    /// rests slightly off-centre.
    const DEADZONE: f32 = 0.15;

    let gilrs = gilrs?;
    let (_, gamepad) = gilrs.gamepads().find(|(_, pad)| pad.is_connected())?;

    let deadzone = |value: f32| if value.abs() < DEADZONE { 0.0 } else { value };
    let trigger = |button| {
        gamepad
            .button_data(button)
            .map(|data| data.value())
            .unwrap_or(0.0)
    };

    let steer = deadzone(gamepad.value(Axis::LeftStickX));
    let throttle = trigger(Button::RightTrigger2) - trigger(Button::LeftTrigger2);

    Some(Controls {
        throttle,
        steer,
        handbrake: gamepad.is_pressed(Button::LeftTrigger),
        boost: gamepad.is_pressed(Button::RightTrigger),
        air_pitch: throttle,
    })
}
