//! The keyboard keys a control can be bound to, and their names.

use macroquad::prelude::KeyCode;

/// Every key that can be bound, with the name it is saved and shown under.
///
/// A table rather than `KeyCode`'s `Debug` output, which macroquad gives no
/// way to parse back. F1-F4, F9 and F12 are missing on purpose: they are the
/// debug overlays and the screenshot key, and binding a control to one would
/// fire both. Escape is missing too - it cancels a rebind and always pauses.
const KEYS: &[(KeyCode, &str)] = &[
    (KeyCode::A, "A"),
    (KeyCode::B, "B"),
    (KeyCode::C, "C"),
    (KeyCode::D, "D"),
    (KeyCode::E, "E"),
    (KeyCode::F, "F"),
    (KeyCode::G, "G"),
    (KeyCode::H, "H"),
    (KeyCode::I, "I"),
    (KeyCode::J, "J"),
    (KeyCode::K, "K"),
    (KeyCode::L, "L"),
    (KeyCode::M, "M"),
    (KeyCode::N, "N"),
    (KeyCode::O, "O"),
    (KeyCode::P, "P"),
    (KeyCode::Q, "Q"),
    (KeyCode::R, "R"),
    (KeyCode::S, "S"),
    (KeyCode::T, "T"),
    (KeyCode::U, "U"),
    (KeyCode::V, "V"),
    (KeyCode::W, "W"),
    (KeyCode::X, "X"),
    (KeyCode::Y, "Y"),
    (KeyCode::Z, "Z"),
    (KeyCode::Key0, "0"),
    (KeyCode::Key1, "1"),
    (KeyCode::Key2, "2"),
    (KeyCode::Key3, "3"),
    (KeyCode::Key4, "4"),
    (KeyCode::Key5, "5"),
    (KeyCode::Key6, "6"),
    (KeyCode::Key7, "7"),
    (KeyCode::Key8, "8"),
    (KeyCode::Key9, "9"),
    (KeyCode::Up, "UP"),
    (KeyCode::Down, "DOWN"),
    (KeyCode::Left, "LEFT"),
    (KeyCode::Right, "RIGHT"),
    (KeyCode::Space, "SPACE"),
    (KeyCode::Enter, "ENTER"),
    (KeyCode::Tab, "TAB"),
    (KeyCode::Backspace, "BACKSPACE"),
    (KeyCode::LeftShift, "LSHIFT"),
    (KeyCode::RightShift, "RSHIFT"),
    (KeyCode::LeftControl, "LCTRL"),
    (KeyCode::RightControl, "RCTRL"),
    (KeyCode::LeftAlt, "LALT"),
    (KeyCode::RightAlt, "RALT"),
    (KeyCode::CapsLock, "CAPSLOCK"),
    (KeyCode::Comma, "COMMA"),
    (KeyCode::Period, "PERIOD"),
    (KeyCode::Slash, "SLASH"),
    (KeyCode::Semicolon, "SEMICOLON"),
    (KeyCode::Apostrophe, "APOSTROPHE"),
    (KeyCode::LeftBracket, "LBRACKET"),
    (KeyCode::RightBracket, "RBRACKET"),
    (KeyCode::Minus, "MINUS"),
    (KeyCode::Equal, "EQUAL"),
    (KeyCode::Backslash, "BACKSLASH"),
    (KeyCode::GraveAccent, "GRAVE"),
    (KeyCode::Insert, "INSERT"),
    (KeyCode::Delete, "DELETE"),
    (KeyCode::Home, "HOME"),
    (KeyCode::End, "END"),
    (KeyCode::PageUp, "PAGEUP"),
    (KeyCode::PageDown, "PAGEDOWN"),
    (KeyCode::F5, "F5"),
    (KeyCode::F6, "F6"),
    (KeyCode::F7, "F7"),
    (KeyCode::F8, "F8"),
    (KeyCode::F10, "F10"),
    (KeyCode::F11, "F11"),
    (KeyCode::Kp0, "NUM0"),
    (KeyCode::Kp1, "NUM1"),
    (KeyCode::Kp2, "NUM2"),
    (KeyCode::Kp3, "NUM3"),
    (KeyCode::Kp4, "NUM4"),
    (KeyCode::Kp5, "NUM5"),
    (KeyCode::Kp6, "NUM6"),
    (KeyCode::Kp7, "NUM7"),
    (KeyCode::Kp8, "NUM8"),
    (KeyCode::Kp9, "NUM9"),
    (KeyCode::KpEnter, "NUMENTER"),
    (KeyCode::KpAdd, "NUMPLUS"),
    (KeyCode::KpSubtract, "NUMMINUS"),
];

/// The saved and displayed name of `key`, or `None` if it cannot be bound.
pub(crate) fn key_name(key: KeyCode) -> Option<&'static str> {
    KEYS.iter()
        .find(|(code, _)| *code == key)
        .map(|(_, name)| *name)
}

/// The key saved under `name`, if any.
pub(crate) fn key_from_name(name: &str) -> Option<KeyCode> {
    KEYS.iter()
        .find(|(_, known)| *known == name)
        .map(|(code, _)| *code)
}
