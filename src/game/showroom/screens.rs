//! The car and time screens in the game: reading presses, acting on the flow, saving the choices, the touch buttons.

use macroquad::prelude::*;

use super::{Flow, Press, Showroom, Step};
use crate::carmodel::Car;
use crate::conditions::{self, PRESETS};
use crate::game::{Game, Screen};
use crate::input::{button_row, MenuAction, Tap, TouchButton};

/// The car and time screens' touch buttons: the arrows either side of the
/// car (drawn by the screen itself), then back and on along the bottom.
pub(in crate::game) fn touch_buttons(step: Step, width: f32, height: f32) -> Vec<TouchButton> {
    let layout = crate::hud::select_layout(width, height, true);
    let u = layout.touch_scale;
    let mut buttons = vec![
        TouchButton::new(layout.left, "<", Tap::Menu(MenuAction::Left)),
        TouchButton::new(layout.right, ">", Tap::Menu(MenuAction::Right)),
    ];
    let next = match step {
        Step::Car => "NEXT",
        Step::Time => "RACE",
    };
    let w = ((width - 60.0 * u) / 2.0).min(230.0 * u);
    let mut row = button_row(
        width,
        layout.footer.y + 14.0 * u,
        Vec2::new(w, 64.0 * u),
        20.0 * u,
        vec![
            ("BACK".to_owned(), Tap::Menu(MenuAction::Back)),
            (next.to_owned(), Tap::Menu(MenuAction::Confirm)),
        ],
    );
    if let Some(confirm) = row.last_mut() {
        confirm.primary = true;
    }
    buttons.extend(row);
    buttons
}

impl Game {
    /// Opens the car screen on the track loaded, with the car and the
    /// conditions last chosen picked.
    pub(in crate::game) fn open_select(&mut self) {
        let conditions = match crate::gfx::time_override() {
            Some(hour) => conditions::nearest(hour),
            None => conditions::saved(self.tuning.conditions),
        };
        let dry_run = self.showroom.dry_run;
        self.showroom = Showroom::open(
            self.car().index(),
            Car::ALL.len(),
            conditions,
            self.tuning.time_of_day,
        );
        self.showroom.dry_run = dry_run;
        self.screen = Screen::Select(Step::Car);
    }

    pub(in crate::game) fn update_select(&mut self, step: Step, dt: f32) {
        let mut presses: Vec<Press> = [
            (MenuAction::Left, Press::Left),
            (MenuAction::Right, Press::Right),
            (MenuAction::Confirm, Press::Confirm),
            (MenuAction::Back, Press::Back),
        ]
        .into_iter()
        .filter(|&(action, _)| self.input.menu(action))
        .map(|(_, press)| press)
        .collect();
        // A swipe across the car: a finger moving left brings on the next.
        match self.input.swiped() {
            Some(1) => presses.push(Press::Right),
            Some(-1) => presses.push(Press::Left),
            _ => {}
        }
        for press in presses {
            if self.select_press(step, press) {
                return;
            }
        }
        let flow = self.showroom.tick(step, dt);
        self.follow(flow);
    }

    /// Acts on one press on `step`'s screen; true if it left the screen.
    fn select_press(&mut self, step: Step, press: Press) -> bool {
        let committed = self.showroom.leaving.is_some();
        let flow = self.showroom.press(step, press);
        if press == Press::Confirm && !committed && self.bindings.rumble {
            self.input.rumble(0.45, 120);
        }
        self.follow(flow)
    }

    /// A press on the screen showing - for `--menu-tour`, which has no
    /// hands.
    pub(crate) fn tour_press(&mut self, press: Press) {
        match self.screen {
            Screen::Select(step) => {
                self.select_press(step, press);
            }
            Screen::Preview => self.tour_track_press(press),
            _ => {}
        }
    }

    /// The time of day the time screen has chosen - for `--menu-tour`.
    pub(crate) fn tour_choice(&self) -> &'static str {
        PRESETS[self.showroom.times.index()].name
    }

    /// Does what the screens' flow says; true if the screen changed. A dry
    /// run (the tour) chooses and races alike, but saves nothing.
    fn follow(&mut self, flow: Flow) -> bool {
        let dry_run = self.showroom.dry_run;
        match flow {
            Flow::Stay => return false,
            Flow::Chosen(_) => {
                Car::forget_chosen();
                self.tuning.car = self.showroom.cars.index() as f32;
                if !dry_run {
                    self.tuning.save();
                }
                self.screen = Screen::Select(Step::Time);
            }
            Flow::Back(step) => self.screen = Screen::Select(step),
            Flow::Title => self.back_to_track(),
            Flow::Race => {
                let index = self.showroom.times.index();
                PRESETS[index].apply(&mut self.tuning);
                self.tuning.conditions = index as f32;
                if !dry_run {
                    self.tuning.save();
                }
                // The track screen has the world loaded: this relights it.
                self.start_race(self.seed, false);
            }
        }
        true
    }

    /// The car on show: the one chosen on the car screen, while these
    /// screens are up.
    pub(in crate::game) fn showroom_car(&self) -> Car {
        Car::from_index(self.showroom.cars.index())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_touch_buttons_fit_without_overlap() {
        for (w, h) in [
            (1280.0, 720.0),
            (960.0, 720.0),
            (2400.0, 1080.0),
            (800.0, 360.0),
            (1080.0, 2400.0),
        ] {
            for step in [Step::Car, Step::Time] {
                let buttons = touch_buttons(step, w, h);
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
                    MenuAction::Confirm,
                    MenuAction::Back,
                ] {
                    assert!(taps.contains(&Tap::Menu(action)));
                }
            }
        }
    }
}
