//! The track screen in the game: reading presses, generating another seed's world without leaving the screen, the fly-over, the touch buttons.

use macroquad::prelude::*;

use super::{next_seed, SeedPick, TrackFlow, TrackPress};
use crate::game::showroom::Press;
use crate::game::worldgen::{ring_caches, spawn_world};
use crate::game::{Game, Screen};
use crate::input::{button_row, MenuAction, Tap, TouchButton};
use crate::noise::Rng;

/// The track screen's touch buttons: the arrows either side (drawn by the
/// screen itself), then back, another seed and on along the bottom - only
/// back while `waiting` for its first world.
pub(in crate::game) fn touch_buttons(width: f32, height: f32, waiting: bool) -> Vec<TouchButton> {
    let layout = crate::hud::select_layout(width, height, true);
    let u = layout.touch_scale;
    let w = ((width - 80.0 * u) / 3.0).min(230.0 * u);
    let top = layout.footer.y + 14.0 * u;
    if waiting {
        let back = ("BACK".to_owned(), Tap::Menu(MenuAction::Back));
        return button_row(width, top, Vec2::new(w, 64.0 * u), 20.0 * u, vec![back]);
    }
    let mut buttons = vec![
        TouchButton::new(layout.left, "<", Tap::Menu(MenuAction::Left)),
        TouchButton::new(layout.right, ">", Tap::Menu(MenuAction::Right)),
    ];
    let mut row = button_row(
        width,
        top,
        Vec2::new(w, 64.0 * u),
        20.0 * u,
        vec![
            ("BACK".to_owned(), Tap::Menu(MenuAction::Back)),
            ("RANDOM".to_owned(), Tap::Menu(MenuAction::Alternate)),
            ("NEXT".to_owned(), Tap::Menu(MenuAction::Confirm)),
        ],
    );
    if let Some(next) = row.last_mut() {
        next.primary = true;
    }
    buttons.extend(row);
    buttons
}

impl Game {
    /// The fly-over: choose the track, step through the seeds, or go back to
    /// the title.
    pub(in crate::game) fn update_preview(&mut self, dt: f32) {
        let mut presses: Vec<TrackPress> = [
            (MenuAction::Left, TrackPress::Previous),
            (MenuAction::Right, TrackPress::Next),
            (MenuAction::Alternate, TrackPress::Random),
            (MenuAction::Confirm, TrackPress::Confirm),
            (MenuAction::Back, TrackPress::Back),
        ]
        .into_iter()
        .filter(|&(action, _)| self.input.menu(action))
        .map(|(_, press)| press)
        .collect();
        // A swipe across the screen: a finger moving left brings on the next.
        match self.input.swiped() {
            Some(1) => presses.push(TrackPress::Next),
            Some(-1) => presses.push(TrackPress::Previous),
            _ => {}
        }
        for press in presses {
            if self.track_press(press) {
                return;
            }
        }
        if self.loading.is_some() {
            self.loading_progress();
            self.poll_track_world();
            if self.screen != Screen::Preview {
                return;
            }
        }
        let flow = self.track.tick(dt);
        if self.follow_track(flow) {
            return;
        }
        if self.track.busy() {
            // The fly-over holds still, and streams nothing, while the next
            // world grows: the cores are its.
            return;
        }
        let Some(preview) = &mut self.preview else {
            self.screen = Screen::Title;
            return;
        };
        preview.update(&self.terrain, dt);
        let eye = preview.camera3d(1.0).position;
        self.stream_around(eye);
    }

    /// Acts on one press; true if it left the screen.
    fn track_press(&mut self, press: TrackPress) -> bool {
        let committed = self.track.leaving.is_some();
        let flow = self.track.press(press);
        let confirmed = !committed && self.track.leaving.is_some();
        if press == TrackPress::Confirm && confirmed && self.bindings.rumble {
            self.input.rumble(0.45, 120);
        }
        self.follow_track(flow)
    }

    /// Does what the screen's flow says; true if the screen changed.
    fn follow_track(&mut self, flow: TrackFlow) -> bool {
        match flow {
            TrackFlow::Stay => false,
            TrackFlow::Generate(pick) => {
                let random = Rng::from_clock().next_u64();
                let seed = next_seed(self.seed, pick, random);
                if seed != self.seed {
                    let direction = if pick == SeedPick::Previous { -1 } else { 1 };
                    self.generate_for_track(seed, direction);
                }
                false
            }
            TrackFlow::Chosen => {
                self.open_select();
                true
            }
            TrackFlow::Title => {
                // A world still growing is let go: its thread finishes on
                // its own and the world is dropped with it.
                self.loading = None;
                self.loading_shown = 0.0;
                // The title draws the world from the start line too.
                self.prime_start();
                self.seed_input = self.seed.to_string();
                self.preview = None;
                self.screen = Screen::Title;
                true
            }
        }
    }

    /// Starts `seed`'s world growing on its own thread, staying on the
    /// screen while it does.
    fn generate_for_track(&mut self, seed: u64, direction: i32) {
        self.track.begin_change(seed, direction);
        self.seed_input = seed.to_string();
        self.loading_shown = 0.0;
        self.preview_after_load = true;
        let (near, far) = ring_caches(&self.tuning, seed);
        let spec = self.tuning.world_spec();
        self.loading = Some(spawn_world(seed, spec, near, far, self.sun()));
    }

    /// Takes the next track's world once it is ready, and shows it.
    fn poll_track_world(&mut self) {
        match self.finished_world() {
            None => {}
            Some(Ok(world)) => {
                self.install_world(world);
                self.begin_race(true);
            }
            Some(Err(())) => {
                self.track.abandon();
                self.seed_input = self.seed.to_string();
                self.banner("WORLD GENERATION FAILED", 4.0);
            }
        }
    }

    /// Back from the car screen: the track screen again, as it was left.
    pub(in crate::game) fn back_to_track(&mut self) {
        if self.preview.is_some() {
            self.track.reopen();
            self.screen = Screen::Preview;
        } else {
            self.screen = Screen::Title;
        }
    }

    /// Opens the track screen on `seed` - at once if it is the world loaded,
    /// else once it has grown - for `--menu-tour`: what is chosen after it
    /// is raced, but never saved.
    pub(crate) fn tour_track(&mut self, seed: u64) {
        self.showroom.dry_run = true;
        self.start_race(seed, true);
    }

    /// The seed of the world loaded - for `--menu-tour`.
    pub(crate) fn tour_seed(&self) -> u64 {
        self.seed
    }

    /// A press on the track screen - for `--menu-tour`.
    pub(in crate::game) fn tour_track_press(&mut self, press: Press) {
        let press = match press {
            Press::Left => TrackPress::Previous,
            Press::Right => TrackPress::Next,
            Press::Confirm => TrackPress::Confirm,
            Press::Back => TrackPress::Back,
        };
        self.track_press(press);
    }

    /// Whether the track screen is waiting on a world - for `--menu-tour`.
    pub(crate) fn tour_generating(&self) -> bool {
        self.loading.is_some() || self.screen == Screen::Loading
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_touch_buttons_fit_without_overlap() {
        for (w, h) in [
            (1280.0, 720.0),
            (800.0, 600.0),
            (2400.0, 1080.0),
            (800.0, 360.0),
            (1080.0, 2400.0),
        ] {
            let waiting = touch_buttons(w, h, true);
            assert_eq!(waiting.len(), 1, "only back while the first world grows");
            assert!(waiting[0].rect.bottom() <= h + 0.01);
            let buttons = touch_buttons(w, h, false);
            for (i, a) in buttons.iter().enumerate() {
                assert!(a.rect.x >= 0.0 && a.rect.right() <= w + 0.01, "{w}x{h}");
                assert!(a.rect.bottom() <= h + 0.01, "{w}x{h}");
                for b in &buttons[i + 1..] {
                    assert!(a.rect.intersect(b.rect).is_none(), "{w}x{h} overlap");
                }
            }
            let taps: Vec<Tap> = buttons.iter().map(|b| b.tap).collect();
            for action in [
                MenuAction::Left,
                MenuAction::Right,
                MenuAction::Alternate,
                MenuAction::Confirm,
                MenuAction::Back,
            ] {
                assert!(taps.contains(&Tap::Menu(action)));
            }
        }
    }
}
