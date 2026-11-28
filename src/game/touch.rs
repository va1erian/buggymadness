//! Each screen's touch buttons, and drawing them with the driving pad.
//!
//! The buttons stand in for keys and pad buttons - see `input::Tap` - so the
//! screens' own update code handles a tap exactly as the press it mirrors.

use super::pause::PauseItem;
use super::*;
use crate::hud;
use crate::input::{button_row, race_layout, ui_scale, Device, MenuAction, Tap, TouchButton};

/// The title screen: a seed keypad, then mode, random, options and preview.
fn title_buttons(width: f32, height: f32) -> Vec<TouchButton> {
    let u = ui_scale(height);
    let digits: Vec<(String, Tap)> = "1234567890"
        .chars()
        .map(|c| (c.to_string(), Tap::Digit(c)))
        .chain(std::iter::once(("DEL".to_owned(), Tap::Erase)))
        .collect();
    let gap = 10.0 * u;
    let key_w = ((width - 40.0 * u - gap * 10.0) / 11.0).min(110.0 * u);
    let top = height * 0.56;
    let mut all = button_row(width, top, Vec2::new(key_w, 80.0 * u), gap, digits);
    let mut actions = button_row(
        width,
        top + 100.0 * u,
        Vec2::new(210.0 * u, 80.0 * u),
        20.0 * u,
        vec![
            ("MODE".into(), Tap::Menu(MenuAction::Right)),
            ("RANDOM".into(), Tap::Menu(MenuAction::Alternate)),
            ("OPTIONS".into(), Tap::Menu(MenuAction::Back)),
            ("PREVIEW".into(), Tap::Menu(MenuAction::Confirm)),
        ],
    );
    if let Some(preview) = actions.last_mut() {
        preview.primary = true;
    }
    all.extend(actions);
    all
}

/// A row of big buttons at `y`, the first one primary.
fn menu_row(width: f32, height: f32, y: f32, items: Vec<(&str, Tap)>) -> Vec<TouchButton> {
    let u = ui_scale(height);
    let items = items.into_iter().map(|(l, t)| (l.to_owned(), t)).collect();
    let mut row = button_row(width, y, Vec2::new(230.0 * u, 80.0 * u), 20.0 * u, items);
    if let Some(first) = row.first_mut() {
        first.primary = true;
    }
    row
}

/// The options screen: a d-pad and the confirm, clear and back buttons along
/// the bottom, since the rows themselves are too small to aim a thumb at.
fn options_buttons(width: f32, height: f32) -> Vec<TouchButton> {
    let u = ui_scale(height);
    let items = [
        ("UP", MenuAction::Up),
        ("DOWN", MenuAction::Down),
        ("LEFT", MenuAction::Left),
        ("RIGHT", MenuAction::Right),
        ("OK", MenuAction::Confirm),
        ("CLEAR", MenuAction::Alternate),
        ("BACK", MenuAction::Back),
    ]
    .map(|(label, action)| (label.to_owned(), Tap::Menu(action)))
    .to_vec();
    let w = ((width - 40.0 * u - 6.0 * 12.0 * u) / 7.0).min(150.0 * u);
    button_row(
        width,
        height - 84.0 * u,
        Vec2::new(w, 64.0 * u),
        12.0 * u,
        items,
    )
}

impl Game {
    /// The touch buttons on the screen showing now.
    pub(super) fn touch_buttons(&self) -> Vec<TouchButton> {
        let (width, height) = (screen_width(), screen_height());
        let u = ui_scale(height);
        match self.screen {
            Screen::Title => title_buttons(width, height),
            Screen::Loading => Vec::new(),
            Screen::Preview => menu_row(
                width,
                height,
                height - 56.0 - 100.0 * u,
                vec![
                    ("RACE", Tap::Menu(MenuAction::Confirm)),
                    ("ANOTHER SEED", Tap::Menu(MenuAction::Alternate)),
                    ("BACK", Tap::Menu(MenuAction::Back)),
                ],
            ),
            Screen::Racing if self.paused => menu_row(
                width,
                height,
                height * 0.45,
                PauseItem::ALL
                    .iter()
                    .enumerate()
                    .map(|(i, item)| (item.short_label(), Tap::Item(i)))
                    .collect(),
            ),
            Screen::Racing if self.demo => Vec::new(),
            Screen::Racing => race_layout(width, height).buttons,
            Screen::Results => menu_row(
                width,
                height,
                height * 0.76,
                vec![
                    ("SAME SEED", Tap::Menu(MenuAction::Confirm)),
                    ("NEW SEED", Tap::Menu(MenuAction::Alternate)),
                    ("MENU", Tap::Menu(MenuAction::Back)),
                ],
            ),
            Screen::Options => options_buttons(width, height),
        }
    }

    /// The touch buttons, and the driving pad mid-race, while the
    /// touchscreen is in use.
    pub(super) fn draw_touch(&self) {
        if self.input.device() != Device::Touch {
            return;
        }
        if self.screen == Screen::Racing && !self.paused && !self.demo {
            let layout = race_layout(screen_width(), screen_height());
            let touch = self.input.touch();
            let held = [layout.gas, layout.brake, layout.boost, layout.drift]
                .map(|circle| touch.is_held(&circle));
            let pad = hud::DrivePad {
                layout: &layout,
                stick: touch.stick(),
                held,
            };
            hud::draw_drive_pad(&pad, &self.fonts);
        }
        hud::draw_touch_buttons(&self.touch_buttons(), &self.fonts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_overlap(buttons: &[TouchButton], w: f32, h: f32) {
        for (i, a) in buttons.iter().enumerate() {
            assert!(a.rect.x >= 0.0 && a.rect.right() <= w && a.rect.bottom() <= h);
            for b in &buttons[i + 1..] {
                assert!(a.rect.intersect(b.rect).is_none(), "{w}x{h} overlap");
            }
        }
    }

    #[test]
    fn keypad_and_options_buttons_fit_without_overlap() {
        for (w, h) in [(1280.0, 720.0), (960.0, 720.0), (2400.0, 1080.0)] {
            no_overlap(&title_buttons(w, h), w, h);
            no_overlap(&options_buttons(w, h), w, h);
        }
    }

    #[test]
    fn every_digit_has_a_key() {
        let buttons = title_buttons(1280.0, 720.0);
        for digit in '0'..='9' {
            assert!(buttons.iter().any(|b| b.tap == Tap::Digit(digit)));
        }
    }
}
