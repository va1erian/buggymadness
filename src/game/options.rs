//! The options screen: race settings and rebinding every control.

use super::*;
use crate::carmodel::Car;
use crate::hud::{OptionsRow, OptionsView};
use crate::input::{key_name, Action, MenuAction, KEY_SLOTS, PAD_SLOTS};

/// Most rivals the options screen offers - the tuning panel's own limit.
const MAX_RIVALS: f32 = 12.0;

/// The options screen's rows, top to bottom.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Row {
    Car,
    Rivals,
    Rumble,
    Bind(Action),
    Reset,
    Back,
}

impl Row {
    fn all() -> Vec<Row> {
        [Row::Car, Row::Rivals, Row::Rumble]
            .into_iter()
            .chain(Action::ALL.into_iter().map(Row::Bind))
            .chain([Row::Reset, Row::Back])
            .collect()
    }
}

/// Where the cursor is, and whether the screen is waiting for a key or pad
/// input to bind.
#[derive(Default)]
pub(crate) struct OptionsMenu {
    row: usize,
    /// Which binding slot is selected: the keyboard ones first, then the pad.
    column: usize,
    listening: bool,
    /// When the current rebind started, by `get_time`.
    listening_since: f64,
    /// Whether anything on the tuning side changed, so it is saved on leaving.
    tuning_changed: bool,
    /// Opened from the pause menu, so leaving goes back to the paused race.
    from_race: bool,
}

const COLUMNS: usize = KEY_SLOTS + PAD_SLOTS;

/// How long a rebind waits for an input before cancelling itself.
const LISTEN_SECONDS: f64 = 5.0;

impl Game {
    pub(crate) fn open_options(&mut self) {
        self.options = OptionsMenu::default();
        self.screen = Screen::Options;
    }

    /// Opens the options over a paused race, which they return to.
    pub(super) fn open_options_from_race(&mut self) {
        self.open_options();
        self.options.from_race = true;
    }

    pub(crate) fn update_options(&mut self) {
        let rows = Row::all();
        let row = rows[self.options.row];

        if self.options.listening {
            self.listen_for_binding(row);
            return;
        }

        let delta = i32::from(self.input.menu(MenuAction::Down))
            - i32::from(self.input.menu(MenuAction::Up));
        self.options.row = pause::wrap_step(self.options.row, rows.len(), delta);
        let step = i32::from(self.input.menu(MenuAction::Right))
            - i32::from(self.input.menu(MenuAction::Left));
        match row {
            Row::Rivals if step != 0 => {
                let count = &mut self.tuning.cpu_driver_count;
                *count = (count.round() + step as f32).clamp(0.0, MAX_RIVALS);
                self.options.tuning_changed = true;
            }
            Row::Car if step != 0 => self.step_car(step),
            Row::Rumble if step != 0 => self.toggle_rumble(),
            Row::Bind(_) if step != 0 => {
                self.options.column =
                    (self.options.column as i32 + step).rem_euclid(COLUMNS as i32) as usize;
            }
            _ => {}
        }

        if self.input.menu(MenuAction::Confirm) {
            match row {
                Row::Car => self.step_car(1),
                Row::Rivals => {}
                Row::Rumble => self.toggle_rumble(),
                Row::Bind(_) => {
                    self.options.listening = true;
                    self.options.listening_since = get_time();
                }
                Row::Reset => {
                    // Controls only: the rumble setting is a preference,
                    // not a binding.
                    let rumble = self.bindings.rumble;
                    self.bindings = Bindings::default();
                    self.bindings.rumble = rumble;
                    self.bindings.save();
                }
                Row::Back => self.close_options(),
            }
        }
        let clear = self.input.menu(MenuAction::Alternate)
            || is_key_pressed(KeyCode::Delete)
            || is_key_pressed(KeyCode::Backspace);
        if let (Row::Bind(action), true) = (row, clear) {
            match self.options.column {
                c if c < KEY_SLOTS => self.bindings.clear_key(action, c),
                c => self.bindings.clear_pad(action, c - KEY_SLOTS),
            }
            self.bindings.save();
        }
        if self.input.menu(MenuAction::Back) {
            self.close_options();
        }
    }

    /// Waits for the key (or pad input, in a pad column) to bind to the
    /// selected slot. Escape cancels - it can never be bound, so it always
    /// gets the player back out - and so does B in a key column.
    fn listen_for_binding(&mut self, row: Row) {
        let Row::Bind(action) = row else {
            self.options.listening = false;
            return;
        };
        let column = self.options.column;
        // In a key column the pad's Back cancels too, so a player with only
        // a pad in hand is never stuck waiting for a key.
        let pad_cancel = column < KEY_SLOTS && self.input.menu(MenuAction::Back);
        // A pad column cannot cancel on B - B has to be bindable - so a
        // rebind nobody finishes gives up on its own instead.
        let timed_out = get_time() - self.options.listening_since > LISTEN_SECONDS;
        if is_key_pressed(KeyCode::Escape) || pad_cancel || timed_out {
            self.options.listening = false;
            return;
        }
        if column < KEY_SLOTS {
            if let Some(key) = get_last_key_pressed().filter(|&key| key_name(key).is_some()) {
                self.bindings.set_key(action, column, key);
                self.bindings.save();
                self.options.listening = false;
            }
        } else if let Some(input) = self.input.any_pad_pressed() {
            self.bindings.set_pad(action, column - KEY_SLOTS, input);
            self.bindings.save();
            self.options.listening = false;
        }
    }

    /// Moves the car choice `step` along the list, wrapping, from the car
    /// on screen - which `--car` may have picked; from here on the saved
    /// choice decides.
    fn step_car(&mut self, step: i32) {
        let count = Car::ALL.len() as i32;
        let next = (self.car().index() as i32 + step).rem_euclid(count);
        Car::forget_chosen();
        self.tuning.car = next as f32;
        self.options.tuning_changed = true;
    }

    /// Turns rumble on or off, with a buzz to show it working when on.
    fn toggle_rumble(&mut self) {
        self.bindings.rumble = !self.bindings.rumble;
        self.bindings.save();
        if self.bindings.rumble {
            self.input.rumble(0.6, 200);
        }
    }

    fn close_options(&mut self) {
        if std::mem::take(&mut self.options.tuning_changed) {
            self.tuning.save();
        }
        self.screen = if std::mem::take(&mut self.options.from_race) {
            Screen::Racing
        } else {
            Screen::Title
        };
    }

    /// What the options screen shows this frame.
    pub(crate) fn options_view(&self) -> OptionsView<'_> {
        let rows = Row::all()
            .into_iter()
            .map(|row| match row {
                Row::Car => OptionsRow::Value {
                    label: "CAR",
                    value: self.car_title().to_uppercase(),
                },
                Row::Rivals => OptionsRow::Value {
                    label: "RIVALS",
                    value: format!("{}", self.tuning.cpu_driver_count.round() as i32),
                },
                Row::Rumble => OptionsRow::Value {
                    label: "RUMBLE",
                    value: if self.bindings.rumble { "ON" } else { "OFF" }.to_owned(),
                },
                Row::Bind(action) => {
                    let binding = self.bindings.get(action);
                    let keys = binding
                        .keys
                        .iter()
                        .map(|key| key.and_then(key_name).unwrap_or("-").to_owned());
                    let pads = binding
                        .pads
                        .iter()
                        .map(|pad| pad.map_or("-", |p| p.label()).to_owned());
                    OptionsRow::Binding {
                        label: action.label(),
                        slots: keys.chain(pads).collect(),
                    }
                }
                Row::Reset => OptionsRow::Button("RESET CONTROLS TO DEFAULTS"),
                Row::Back => OptionsRow::Button("BACK"),
            })
            .collect();
        OptionsView {
            title: "OPTIONS",
            rows,
            selected: self.options.row,
            column: self.options.column,
            key_slots: KEY_SLOTS,
            listening: self.options.listening,
            note: match self.input.pad_name() {
                Some(name) => format!("gamepad: {name}"),
                None => "no gamepad connected".to_owned(),
            },
            help: help::options(
                self.input.device(),
                self.options.listening,
                self.options.column >= KEY_SLOTS,
            ),
            touch: self.input.device() == crate::input::Device::Touch,
            fonts: &self.fonts,
        }
    }
}
