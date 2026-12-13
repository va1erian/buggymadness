//! Each screen's touch buttons, and drawing them with the driving pad.
//!
//! The buttons stand in for keys and pad buttons - see `input::Tap` - so the
//! screens' own update code handles a tap exactly as the press it mirrors.

use super::pause::PauseItem;
use super::*;
use crate::hud;
use crate::input::{button_row, race_layout, ui_scale, Device, MenuAction, Tap, TouchButton};

/// The title screen: the picker's tiles (tap to select), then along the
/// bottom the page, random, options and race buttons over a seed keypad.
fn title_buttons(width: f32, height: f32) -> Vec<TouchButton> {
    let u = ui_scale(height);
    let layout = crate::picker::layout::layout(width, height, true);
    let mut all: Vec<TouchButton> = layout
        .tiles
        .iter()
        .enumerate()
        .map(|(i, &rect)| TouchButton::new(rect, "", Tap::Item(i)))
        .collect();
    let top = layout.footer.y + 10.0 * u;
    let fit = |count: f32, gap: f32, most: f32| {
        ((width - 40.0 * u - gap * (count - 1.0)) / count).min(most)
    };
    let gap = 16.0 * u;
    let mut actions = button_row(
        width,
        top,
        Vec2::new(fit(6.0, gap, 210.0 * u), 76.0 * u),
        gap,
        vec![
            ("<".into(), Tap::Menu(MenuAction::PagePrev)),
            ("RANDOM".into(), Tap::Menu(MenuAction::Alternate)),
            ("CUSTOM".into(), Tap::Menu(MenuAction::Custom)),
            ("OPTIONS".into(), Tap::Menu(MenuAction::Back)),
            ("NEXT".into(), Tap::Menu(MenuAction::Confirm)),
            (">".into(), Tap::Menu(MenuAction::PageNext)),
        ],
    );
    if let Some(next) = actions.get_mut(4) {
        next.primary = true;
    }
    all.extend(actions);
    let digits: Vec<(String, Tap)> = "1234567890"
        .chars()
        .map(|c| (c.to_string(), Tap::Digit(c)))
        .chain(std::iter::once(("DEL".to_owned(), Tap::Erase)))
        .collect();
    let key_gap = 10.0 * u;
    let key = Vec2::new(fit(11.0, key_gap, 110.0 * u), 70.0 * u);
    all.extend(button_row(width, top + 90.0 * u, key, key_gap, digits));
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

/// The options screen (and the custom generation screen): a d-pad and the
/// confirm, `alternate` (clear, or default) and back buttons along the
/// bottom, since the rows themselves are too small to aim a thumb at.
fn options_buttons(width: f32, height: f32, alternate: &str) -> Vec<TouchButton> {
    let u = ui_scale(height);
    let items = [
        ("UP", MenuAction::Up),
        ("DOWN", MenuAction::Down),
        ("LEFT", MenuAction::Left),
        ("RIGHT", MenuAction::Right),
        ("OK", MenuAction::Confirm),
        (alternate, MenuAction::Alternate),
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
        match self.screen {
            Screen::Title => title_buttons(width, height),
            Screen::Loading if self.preview_after_load => {
                super::track_screen::touch_buttons(width, height, true)
            }
            Screen::Loading => Vec::new(),
            Screen::Preview => super::track_screen::touch_buttons(width, height, false),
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
            Screen::Options => options_buttons(width, height, "CLEAR"),
            Screen::Generation => options_buttons(width, height, "DEFAULT"),
            Screen::Select(step) => super::showroom::touch_buttons(step, width, height),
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
        let mut buttons = self.touch_buttons();
        match self.screen {
            // The picker draws its own tiles.
            Screen::Title => buttons.retain(|b| !matches!(b.tap, Tap::Item(_))),
            // And the track, car and time screens their own arrows.
            Screen::Select(_) | Screen::Preview | Screen::Loading => buttons
                .retain(|b| !matches!(b.tap, Tap::Menu(MenuAction::Left | MenuAction::Right))),
            _ => {}
        }
        hud::draw_touch_buttons(&buttons, &self.fonts);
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
        for (w, h) in [
            (1280.0, 720.0),
            (960.0, 720.0),
            (2400.0, 1080.0),
            (1920.0, 1080.0),
            (1080.0, 2400.0),
            (720.0, 1280.0),
        ] {
            no_overlap(&title_buttons(w, h), w, h);
            no_overlap(&options_buttons(w, h, "DEFAULT"), w, h);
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
