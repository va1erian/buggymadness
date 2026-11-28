//! The Android gamepad backend: `android/java/MainActivity.java` calls the
//! JNI functions here as the pad's key and motion events arrive.
//!
//! miniquad forwards only keyboard keys and touches, and gilrs has no Android
//! backend, so pads get their own channel. The UI thread writes plain atomics
//! and the game thread reads them once a frame, through [`Backend::poll`].

// JNI finds native methods by exact symbol name, `Java_<package>_<class>_<method>`,
// so these names cannot be snake case.
#![allow(non_snake_case)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use super::pad::{android_input, stick_value};
use super::{pad_index, PadEvent, PadInput, PadPoll};

/// Held pad inputs, one bit per [`PadInput::ALL`] index.
static HELD: AtomicU32 = AtomicU32::new(0);
/// Inputs that went down since the last poll, so a tap shorter than a frame
/// still registers.
static PRESSED: AtomicU32 = AtomicU32::new(0);
static CONNECTED: AtomicBool = AtomicBool::new(false);
/// `f32` bits, in Android's own conventions (y down): left stick x and y,
/// right stick x and y, left and right trigger, hat x and y.
static AXES: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];

/// What the pad is called in a banner - Android does not pass the name over.
const NAME: &str = "gamepad";

pub(super) struct Backend {
    connected: bool,
}

impl Backend {
    pub(super) fn new() -> Self {
        Self { connected: false }
    }

    pub(super) fn poll(
        &mut self,
        values: &mut [f32; PadInput::ALL.len()],
        events: &mut VecDeque<PadEvent>,
    ) -> PadPoll {
        let connected = CONNECTED.load(Ordering::Relaxed);
        let switched = connected != self.connected;
        if switched {
            events.push_back(if connected {
                PadEvent::Connected(NAME.to_owned())
            } else {
                PadEvent::Disconnected {
                    name: NAME.to_owned(),
                    active: true,
                }
            });
            self.connected = connected;
        }
        let down = HELD.load(Ordering::Relaxed) | PRESSED.swap(0, Ordering::Relaxed);
        let axis = |i: usize| f32::from_bits(AXES[i].load(Ordering::Relaxed));
        let (lx, ly, rx, ry) = (axis(0), axis(1), axis(2), axis(3));
        let (hat_x, hat_y) = (axis(6), axis(7));
        let on = |held: bool| -> f32 {
            if held {
                1.0
            } else {
                0.0
            }
        };
        for (value, input) in values.iter_mut().zip(PadInput::ALL) {
            let button = on(down & (1 << pad_index(input)) != 0);
            *value = match input {
                // Pads with analog triggers move an axis; others press a key.
                PadInput::LeftTrigger => button.max(axis(4)),
                PadInput::RightTrigger => button.max(axis(5)),
                // Many pads report the d-pad as a hat rather than keys.
                PadInput::DPadUp => button.max(on(hat_y < -0.5)),
                PadInput::DPadDown => button.max(on(hat_y > 0.5)),
                PadInput::DPadLeft => button.max(on(hat_x < -0.5)),
                PadInput::DPadRight => button.max(on(hat_x > 0.5)),
                PadInput::LeftStickUp => stick_value(-ly),
                PadInput::LeftStickDown => stick_value(ly),
                PadInput::LeftStickLeft => stick_value(-lx),
                PadInput::LeftStickRight => stick_value(lx),
                PadInput::RightStickUp => stick_value(-ry),
                PadInput::RightStickDown => stick_value(ry),
                PadInput::RightStickLeft => stick_value(-rx),
                PadInput::RightStickRight => stick_value(rx),
                _ => button,
            };
        }
        PadPoll {
            connected,
            switched,
        }
    }

    /// Android pads rumble through the system vibrator service, which the
    /// activity does not expose; impacts stay silent there.
    pub(super) fn rumble(&mut self, _strength: f32, _ms: u32) {}

    pub(super) fn pad_name(&self) -> Option<String> {
        self.connected.then(|| NAME.to_owned())
    }
}

/// `QuadNative.padButton(int keycode, boolean down)`. Returns whether the key
/// is a pad input the game reads, so the activity knows to swallow it.
#[no_mangle]
pub extern "C" fn Java_quad_1native_QuadNative_padButton(
    _env: *mut c_void,
    _class: *mut c_void,
    keycode: i32,
    down: u8,
) -> u8 {
    let Some(input) = android_input(keycode) else {
        return 0;
    };
    let bit = 1u32 << pad_index(input);
    if down != 0 {
        HELD.fetch_or(bit, Ordering::Relaxed);
        PRESSED.fetch_or(bit, Ordering::Relaxed);
    } else {
        HELD.fetch_and(!bit, Ordering::Relaxed);
    }
    CONNECTED.store(true, Ordering::Relaxed);
    1
}

/// `QuadNative.padAxes(...)`, from a joystick `MotionEvent`.
// The argument list is the Java method's signature, fixed by JNI.
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub extern "C" fn Java_quad_1native_QuadNative_padAxes(
    _env: *mut c_void,
    _class: *mut c_void,
    left_x: f32,
    left_y: f32,
    right_x: f32,
    right_y: f32,
    left_trigger: f32,
    right_trigger: f32,
    hat_x: f32,
    hat_y: f32,
) {
    let values = [
        left_x,
        left_y,
        right_x,
        right_y,
        left_trigger,
        right_trigger,
        hat_x,
        hat_y,
    ];
    for (slot, value) in AXES.iter().zip(values) {
        slot.store(value.to_bits(), Ordering::Relaxed);
    }
    CONNECTED.store(true, Ordering::Relaxed);
}

/// `QuadNative.padConnected(boolean)`, from the activity's input device
/// listener as pads come and go.
#[no_mangle]
pub extern "C" fn Java_quad_1native_QuadNative_padConnected(
    _env: *mut c_void,
    _class: *mut c_void,
    connected: u8,
) {
    CONNECTED.store(connected != 0, Ordering::Relaxed);
    if connected == 0 {
        HELD.store(0, Ordering::Relaxed);
        for slot in &AXES {
            slot.store(0, Ordering::Relaxed);
        }
    }
}
