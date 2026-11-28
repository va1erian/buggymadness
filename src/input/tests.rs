//! Tests for the bindings file, how bound inputs become driver controls, and prompts.

use macroquad::prelude::KeyCode;

use super::*;

#[test]
fn bindings_survive_a_save_and_load() {
    let mut bindings = Bindings::default();
    bindings.set_key(Action::Boost, 2, KeyCode::B);
    bindings.set_pad(Action::Handbrake, 1, PadInput::West);
    bindings.clear_key(Action::Throttle, 1);
    assert_eq!(Bindings::parse(&bindings.serialise()), bindings);
}

#[test]
fn a_missing_or_garbled_line_keeps_the_default() {
    let text = "throttle X - - RightTrigger -\nbrake nonsense\nwho_knows A B C - -\n";
    let parsed = Bindings::parse(text);
    let defaults = Bindings::default();
    assert_eq!(parsed.get(Action::Throttle).keys[0], Some(KeyCode::X));
    assert_eq!(parsed.get(Action::Brake), defaults.get(Action::Brake));
    assert_eq!(parsed.get(Action::Pause), defaults.get(Action::Pause));
}

#[test]
fn binding_a_key_takes_it_off_every_other_action() {
    let mut bindings = Bindings::default();
    bindings.set_key(Action::Camera, 0, KeyCode::W);
    assert!(!bindings
        .get(Action::Throttle)
        .keys
        .contains(&Some(KeyCode::W)));
    assert_eq!(bindings.get(Action::Camera).keys[0], Some(KeyCode::W));
}

#[test]
fn every_default_key_can_be_saved() {
    let bindings = Bindings::default();
    for action in Action::ALL {
        for key in bindings.get(action).keys.iter().flatten() {
            assert!(
                key_name(*key).is_some(),
                "{action:?} has unsaveable {key:?}"
            );
        }
    }
}

#[test]
fn every_pad_input_round_trips_its_name() {
    for input in PadInput::ALL {
        assert_eq!(PadInput::from_name(input.name()), Some(input));
    }
}

#[test]
fn analog_pad_inputs_reach_the_controls_unrounded() {
    let bindings = Bindings::default();
    let value = |action| {
        binding_value(
            bindings.get(action),
            |_| false,
            |pad| match pad {
                PadInput::RightTrigger => 0.4,
                PadInput::LeftStickLeft => 0.25,
                _ => 0.0,
            },
        )
    };
    let controls = controls_from(value);
    assert!((controls.throttle - 0.4).abs() < 1e-6);
    assert!((controls.steer + 0.25).abs() < 1e-6);
    assert!(!controls.boost);
}

#[test]
fn opposing_keys_cancel() {
    let bindings = Bindings::default();
    let value = |action| {
        binding_value(
            bindings.get(action),
            |key| matches!(key, KeyCode::W | KeyCode::S | KeyCode::A),
            |_| 0.0,
        )
    };
    let controls = controls_from(value);
    assert_eq!(controls.throttle, 0.0);
    assert_eq!(controls.steer, -1.0);
}

#[test]
fn prompts_follow_the_device_last_pressed() {
    let mut device = Device::Keyboard;
    device = next_device(device, false, true);
    assert_eq!(device, Device::Pad);
    // Hands off everything: the prompts stay put.
    device = next_device(device, false, false);
    assert_eq!(device, Device::Pad);
    device = next_device(device, true, false);
    assert_eq!(device, Device::Keyboard);
    assert_eq!(next_device(Device::Keyboard, true, true), Device::Pad);
}

#[test]
fn menu_prompts_use_each_devices_names() {
    assert_eq!(MenuAction::Confirm.label(Device::Keyboard), "ENTER");
    assert_eq!(MenuAction::Confirm.label(Device::Pad), "A");
    assert_eq!(MenuAction::Back.label(Device::Pad), "B");
    assert_eq!(MenuAction::Alternate.label(Device::Pad), "Y");
    assert_eq!(MenuAction::Back.label(Device::Keyboard), "ESC");
}

#[test]
fn the_rumble_setting_is_saved_and_read_tolerantly() {
    let mut bindings = Bindings::default();
    assert!(bindings.rumble);
    bindings.rumble = false;
    let text = bindings.serialise();
    assert!(text.contains("rumble off"));
    assert!(!Bindings::parse(&text).rumble);
    // An older file without the line, or a garbled one, keeps it on.
    assert!(Bindings::parse("throttle W - - RightTrigger -\n").rumble);
    assert!(Bindings::parse("rumble maybe\n").rumble);
    assert!(Bindings::parse("rumble\n").rumble);
}

#[test]
fn pad_help_names_the_pad_bindings() {
    let bindings = Bindings::default();
    assert_eq!(bindings.describe_pads(Action::Throttle), "RT");
    assert_eq!(
        bindings.describe_pads(Action::SteerLeft),
        "LS LEFT / D-LEFT"
    );
    let mut cleared = bindings.clone();
    cleared.clear_pad(Action::Boost, 0);
    assert_eq!(cleared.describe_pads(Action::Boost), "(unbound)");
}

#[test]
fn android_pad_keys_map_by_position_and_fit_the_bitmask() {
    use super::pad::android_input;
    assert_eq!(android_input(96), Some(PadInput::South));
    assert_eq!(android_input(97), Some(PadInput::East));
    assert_eq!(android_input(108), Some(PadInput::Start));
    assert_eq!(android_input(21), Some(PadInput::DPadLeft));
    // KEYCODE_BACK stays with the system's own handling.
    assert_eq!(android_input(4), None);
    // The bridge keeps held inputs as one bit each in a u32.
    assert!(PadInput::ALL.len() <= 32);
}

#[test]
fn touch_controls_add_to_the_bound_ones() {
    let bound = Controls {
        throttle: 1.0,
        steer: -0.5,
        ..Default::default()
    };
    let touch = Controls {
        throttle: 1.0,
        steer: 0.25,
        boost: true,
        ..Default::default()
    };
    let both = with_touch(bound, Some(touch));
    assert_eq!(both.throttle, 1.0);
    assert_eq!(both.steer, -0.25);
    assert!(both.boost && !both.handbrake);
    assert_eq!(both.air_pitch, 1.0);
    assert_eq!(with_touch(bound, None).steer, -0.5);
}
