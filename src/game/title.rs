//! The title screen: picking a mode and a seed, by keyboard or gamepad.

use super::*;
use crate::input::{HoldRepeat, MenuAction, Tap};

/// Seeds are at most this many digits - far more variety than anyone will
/// ever need, and still readable on screen.
const SEED_DIGITS: usize = 12;
const MAX_SEED: u64 = 999_999_999_999;

/// The seed text after stepping it `up` (or down) by `step`, stopping at 0
/// and at the largest seed that fits rather than wrapping round. Text that
/// is not a number yet - an empty field - counts as 0.
pub(super) fn step_seed(text: &str, step: u64, up: bool) -> String {
    let seed: u64 = text.parse().unwrap_or(0);
    let seed = if up {
        seed.saturating_add(step).min(MAX_SEED)
    } else {
        seed.saturating_sub(step)
    };
    seed.to_string()
}

impl Game {
    pub(super) fn update_title(&mut self, dt: f32) {
        while let Some(character) = get_char_pressed() {
            if character.is_ascii_digit() && self.seed_input.len() < SEED_DIGITS {
                self.seed_input.push(character);
            }
        }
        let tapped: Vec<char> = self.input.tapped_digits().collect();
        for digit in tapped {
            if self.seed_input.len() < SEED_DIGITS {
                self.seed_input.push(digit);
            }
        }
        if is_key_pressed(KeyCode::Backspace) || self.input.tapped(Tap::Erase) {
            self.seed_input.pop();
        }
        // Up and Down wind the seed, so a pad can pick one without typing.
        // Only a hold that starts here counts: Up is also a throttle key,
        // and still holding it on arriving from a race must not move the
        // seed that was just raced.
        let held = |repeat: &HoldRepeat, action| {
            self.input.menu_held(action) && (repeat.holding() || self.input.menu(action))
        };
        let (held_up, held_down) = (
            held(&self.seed_repeat.0, MenuAction::Up),
            held(&self.seed_repeat.1, MenuAction::Down),
        );
        let up = self.seed_repeat.0.tick(held_up, dt);
        let down = self.seed_repeat.1.tick(held_down, dt);
        if up > 0 {
            self.seed_input = step_seed(&self.seed_input, up, true);
        }
        if down > 0 {
            self.seed_input = step_seed(&self.seed_input, down, false);
        }
        if self.input.menu(MenuAction::Alternate) {
            self.seed_input = (Rng::from_clock().next_u64() % 1_000_000_000).to_string();
        }
        if is_key_pressed(KeyCode::M)
            || self.input.menu(MenuAction::Left)
            || self.input.menu(MenuAction::Right)
        {
            self.mode = self.mode.next();
        }
        if is_key_pressed(KeyCode::O) || self.input.menu(MenuAction::Back) {
            self.open_options();
            return;
        }
        if self.input.menu(MenuAction::Confirm) {
            let seed = self.seed_input.parse().unwrap_or(0);
            self.seed_input = seed.to_string();
            self.start_race(seed, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_step_without_wrapping() {
        assert_eq!(step_seed("41", 1, true), "42");
        assert_eq!(step_seed("", 1, true), "1");
        assert_eq!(step_seed("0", 1, false), "0");
        assert_eq!(step_seed("5", 10, false), "0");
        assert_eq!(step_seed("999999999999", 100, true), "999999999999");
    }

    #[test]
    fn a_held_input_steps_once_then_repeats_faster_and_bigger() {
        let mut repeat = HoldRepeat::default();
        let dt = 1.0 / 60.0;
        assert_eq!(repeat.tick(true, dt), 1, "the press itself steps");
        // Nothing more during the initial delay.
        let early: u64 = (0..20).map(|_| repeat.tick(true, dt)).sum();
        assert_eq!(early, 0);
        // Held a second in all: repeating, one at a time.
        let steps: Vec<u64> = (0..40).map(|_| repeat.tick(true, dt)).collect();
        assert!(steps.iter().filter(|&&s| s > 0).count() >= 4);
        assert!(steps.iter().all(|&s| s <= 1));
        // Held long enough, the steps grow.
        let late: u64 = (0..600).map(|_| repeat.tick(true, dt)).max().unwrap_or(0);
        assert!(late >= 100);
        // Letting go resets it.
        assert_eq!(repeat.tick(false, dt), 0);
        assert_eq!(repeat.tick(true, dt), 1);
    }
}
