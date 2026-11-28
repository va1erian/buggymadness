//! The pause menu, gamepad hotplug banners and impact rumble.

use super::*;
use crate::hud::PauseView;
use crate::input::{Action, Device, MenuAction, PadEvent, Tap};

/// The pause menu's entries, top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PauseItem {
    Resume,
    Restart,
    Options,
    Quit,
}

impl PauseItem {
    pub(super) const ALL: [PauseItem; 4] = [
        PauseItem::Resume,
        PauseItem::Restart,
        PauseItem::Options,
        PauseItem::Quit,
    ];

    fn label(self) -> &'static str {
        match self {
            PauseItem::Resume => "RESUME",
            PauseItem::Restart => "RESTART",
            PauseItem::Options => "OPTIONS",
            PauseItem::Quit => "QUIT TO MENU",
        }
    }

    /// The label on its touch button, which has less room.
    pub(super) fn short_label(self) -> &'static str {
        match self {
            PauseItem::Quit => "QUIT",
            item => item.label(),
        }
    }
}

/// Moves a menu cursor at `index` in a list of `len` by `delta`, wrapping at
/// both ends.
pub(super) fn wrap_step(index: usize, len: usize, delta: i32) -> usize {
    if len == 0 {
        return 0;
    }
    (index as i64 + i64::from(delta)).rem_euclid(len as i64) as usize
}

/// Impacts this hard and up shake the camera, and the pad.
pub(super) const BIG_IMPACT: f32 = 5.0;

/// How hard to rumble for an impact of `impact`: a knock just past
/// [`BIG_IMPACT`] is a light buzz, a big landing or a head-on the full motor.
pub(super) fn rumble_strength(impact: f32) -> f32 {
    ((impact - BIG_IMPACT) / 20.0).clamp(0.0, 1.0) * 0.8 + 0.2
}

impl Game {
    /// Pauses or resumes the race, freeing the cursor from noclip's
    /// mouse-look while paused so it can reach anything outside the window.
    pub(super) fn set_paused(&mut self, paused: bool) {
        if paused && !self.paused {
            self.pause_selected = 0;
        }
        self.paused = paused;
        if self.noclip && !self.mouse_freed {
            set_cursor_grab(!self.paused);
            show_mouse(self.paused);
        }
    }

    /// The pause menu: Up and Down choose, Confirm picks. Back, Escape or
    /// the pause binding resume; the old shortcuts (respawn to restart, M
    /// to quit) still work without moving the cursor.
    pub(super) fn update_pause(&mut self) {
        // The fixed menu inputs come first: a binding sharing a key or button
        // with them (pause on Enter, respawn on Down) must not swallow it.
        let confirm = self.input.menu(MenuAction::Confirm);
        let delta = i32::from(self.input.menu(MenuAction::Down))
            - i32::from(self.input.menu(MenuAction::Up));
        let menu_used = confirm || delta != 0;
        if is_key_pressed(KeyCode::Escape)
            || self.input.menu(MenuAction::Back)
            || (!menu_used && self.input.pressed(&self.bindings, Action::Pause))
        {
            self.set_paused(false);
            return;
        }
        self.pause_selected = wrap_step(self.pause_selected, PauseItem::ALL.len(), delta);
        let tapped = (0..PauseItem::ALL.len()).find(|&i| self.input.tapped(Tap::Item(i)));
        let chosen = if let Some(index) = tapped {
            Some(PauseItem::ALL[index])
        } else if confirm {
            Some(PauseItem::ALL[self.pause_selected])
        } else if menu_used {
            None
        } else if self.input.pressed(&self.bindings, Action::Respawn) {
            Some(PauseItem::Restart)
        } else if is_key_pressed(KeyCode::M) {
            Some(PauseItem::Quit)
        } else {
            None
        };
        match chosen {
            Some(PauseItem::Resume) => self.set_paused(false),
            Some(PauseItem::Restart) => self.start_race(self.seed, false),
            Some(PauseItem::Options) => self.open_options_from_race(),
            Some(PauseItem::Quit) => {
                self.seed_input = self.seed.to_string();
                self.screen = Screen::Title;
            }
            None => {}
        }
    }

    /// What the pause overlay shows, while paused.
    pub(super) fn pause_view(&self) -> Option<PauseView> {
        self.paused.then(|| PauseView {
            // On a touchscreen the items are buttons instead.
            items: if self.input.device() == Device::Touch {
                Vec::new()
            } else {
                PauseItem::ALL.map(PauseItem::label).to_vec()
            },
            selected: self.pause_selected,
            help: help::pause(self.input.device(), &self.bindings),
        })
    }

    /// Announces pads coming and going, and pauses a race whose pad was
    /// pulled out from under the player.
    pub(super) fn handle_pad_events(&mut self) {
        while let Some(event) = self.input.take_event() {
            match event {
                PadEvent::Connected(name) => {
                    self.banner(format!("GAMEPAD CONNECTED: {}", name.to_uppercase()), 2.5);
                }
                PadEvent::Disconnected { name, active } => {
                    self.banner(
                        format!("GAMEPAD DISCONNECTED: {}", name.to_uppercase()),
                        2.5,
                    );
                    if active && self.screen == Screen::Racing && !self.demo {
                        self.set_paused(true);
                    }
                }
            }
        }
    }

    /// A short rumble for a hit of `impact`, if the player wants one.
    pub(super) fn rumble_for(&mut self, impact: f32) {
        if self.bindings.rumble && !self.demo && impact > BIG_IMPACT {
            let strength = rumble_strength(impact);
            self.input.rumble(strength, 90 + (strength * 160.0) as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_cursors_wrap_both_ways() {
        assert_eq!(wrap_step(0, 4, -1), 3);
        assert_eq!(wrap_step(3, 4, 1), 0);
        assert_eq!(wrap_step(1, 4, 0), 1);
        assert_eq!(wrap_step(2, 4, 1), 3);
        assert_eq!(wrap_step(0, 0, 1), 0);
    }

    #[test]
    fn harder_hits_rumble_harder_within_range() {
        let light = rumble_strength(BIG_IMPACT + 0.5);
        let heavy = rumble_strength(40.0);
        assert!(light >= 0.2 && light < heavy);
        assert!((heavy - 1.0).abs() < 1e-6);
    }
}
