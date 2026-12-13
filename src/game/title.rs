//! The title screen: picking a track from the picker's grid, by pad, keyboard or touch.

use super::*;
use crate::input::{HoldRepeat, MenuAction, Tap};

/// Seeds are at most this many digits - far more variety than anyone will
/// ever need, and still readable on screen.
const SEED_DIGITS: usize = 12;
/// Seconds after the last digit typed before the picker turns to the seed,
/// so typing "1000" does not set three pages growing on the way.
const TYPING_PAUSE: f32 = 0.35;

impl Game {
    pub(super) fn update_title(&mut self, dt: f32) {
        let mut typed = false;
        while let Some(character) = get_char_pressed() {
            if character.is_ascii_digit() && self.seed_input.len() < SEED_DIGITS {
                self.seed_input.push(character);
                typed = true;
            }
        }
        let tapped: Vec<char> = self.input.tapped_digits().collect();
        for digit in tapped {
            if self.seed_input.len() < SEED_DIGITS {
                self.seed_input.push(digit);
                typed = true;
            }
        }
        if is_key_pressed(KeyCode::Backspace) || self.input.tapped(Tap::Erase) {
            self.seed_input.pop();
            typed = true;
        }
        if typed {
            self.seed_typed = Some(0.0);
        }
        if let Some(waited) = &mut self.seed_typed {
            *waited += dt;
            if *waited > TYPING_PAUSE {
                self.apply_typed_seed();
            }
        } else if self.parsed_seed() != self.picker.base() {
            // Back from a race on another seed: show it.
            self.picker.show_seed(self.parsed_seed());
            self.seed_input = self.picker.base().to_string();
        }

        self.page_title(dt);
        for (action, dx, dy) in [
            (MenuAction::Left, -1, 0),
            (MenuAction::Right, 1, 0),
            (MenuAction::Up, 0, -1),
            (MenuAction::Down, 0, 1),
        ] {
            if self.input.menu(action) {
                self.picker.step(dx, dy);
                self.seed_input = self.picker.base().to_string();
            }
        }
        for index in 0..crate::picker::TILES {
            if self.input.tapped(Tap::Item(index)) {
                self.picker.select(index);
            }
        }
        if self.input.menu(MenuAction::Alternate) {
            self.seed_typed = None;
            self.picker
                .set_base(Rng::from_clock().next_u64() % 1_000_000_000);
            self.seed_input = self.picker.base().to_string();
        }
        if self.input.menu(MenuAction::Confirm) {
            if self.seed_typed.is_some() {
                self.apply_typed_seed();
            }
            // On to the track screen's fly-over, then the car and the time of
            // day; the last of those races it.
            self.race_picked();
            return;
        }
        if is_key_pressed(KeyCode::O) || self.input.menu(MenuAction::Back) {
            self.open_options();
            return;
        }
        if self.input.menu(MenuAction::Custom) {
            self.open_generation();
            return;
        }
        self.feed_picker(dt);
    }

    fn parsed_seed(&self) -> u64 {
        self.seed_input.parse().unwrap_or(0)
    }

    /// Turns the picker to the seed typed.
    fn apply_typed_seed(&mut self) {
        self.seed_typed = None;
        self.picker.set_base(self.parsed_seed());
    }

    /// Pages with the page buttons, a swipe, or holding a page button down
    /// to wind through the seeds - one page, then faster and bigger steps.
    /// Only a hold that starts here counts, so a bumper still held from the
    /// race does not turn the page on arrival.
    fn page_title(&mut self, dt: f32) {
        let held = |repeat: &HoldRepeat, action| {
            self.input.menu_held(action) && (repeat.holding() || self.input.menu(action))
        };
        let (held_back, held_on) = (
            held(&self.seed_repeat.0, MenuAction::PagePrev),
            held(&self.seed_repeat.1, MenuAction::PageNext),
        );
        let back = self.seed_repeat.0.tick(held_back, dt) as i64;
        let on = self.seed_repeat.1.tick(held_on, dt) as i64;
        let tapped = |action| i64::from(self.input.tapped(Tap::Menu(action)));
        let pages = on - back + tapped(MenuAction::PageNext) - tapped(MenuAction::PagePrev)
            + i64::from(self.input.swiped().unwrap_or(0));
        if pages != 0 {
            self.seed_typed = None;
            self.picker.page(pages);
            self.seed_input = self.picker.base().to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
