//! The custom generation screen: a preset, then every generation knob stepped with left and right.
//!
//! It edits the tuning's "Generation" group (see [`crate::world::GenParams`]),
//! which is saved with the rest of the tuning on leaving. Nothing is grown
//! here: back on the title, the picker sees the params' new fingerprint and
//! grows its nine tiles afresh.

use super::*;
use crate::hud::{OptionsRow, OptionsView};
use crate::input::MenuAction;
use crate::world::{GenParams, KNOBS};

/// The screen's rows, top to bottom.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Row {
    Preset,
    Knob(usize),
    Reset,
    Back,
}

impl Row {
    fn all() -> Vec<Row> {
        std::iter::once(Row::Preset)
            .chain((0..KNOBS.len()).map(Row::Knob))
            .chain([Row::Reset, Row::Back])
            .collect()
    }
}

/// Where the cursor is.
#[derive(Default)]
pub(crate) struct GenerationMenu {
    row: usize,
    /// Whether any knob changed, so the tuning is saved on leaving.
    changed: bool,
}

/// The preset `step` along from `params` (from the first if they are none),
/// wrapping.
fn stepped_preset(params: &GenParams, step: i32) -> GenParams {
    let count = GenParams::PRESETS.len() as i32;
    let at = GenParams::PRESETS
        .iter()
        .position(|(_, p)| p == params)
        .map_or(if step > 0 { -1 } else { 0 }, |i| i as i32);
    GenParams::PRESETS[(at + step).rem_euclid(count) as usize].1
}

/// What a preset's name reads as on screen.
fn preset_label(params: &GenParams) -> String {
    params
        .preset_name()
        .map_or("CUSTOM".to_owned(), |name| name.replace('-', " "))
        .to_uppercase()
}

/// What the picker's header says when the params are not the default ones.
pub(super) fn badge(params: &GenParams) -> Option<String> {
    (*params != GenParams::DEFAULT).then(|| match params.preset_name() {
        Some(_) => format!("GEN: {}", preset_label(params)),
        None => "GEN: CUSTOM".to_owned(),
    })
}

impl Game {
    pub(super) fn open_generation(&mut self) {
        self.generation = GenerationMenu::default();
        self.screen = Screen::Generation;
    }

    pub(super) fn update_generation(&mut self) {
        let rows = Row::all();
        let delta = i32::from(self.input.menu(MenuAction::Down))
            - i32::from(self.input.menu(MenuAction::Up));
        self.generation.row = pause::wrap_step(self.generation.row, rows.len(), delta);
        let row = rows[self.generation.row];
        let step = i32::from(self.input.menu(MenuAction::Right))
            - i32::from(self.input.menu(MenuAction::Left));
        let params = self.tuning.saved_gen_params();
        let confirm = self.input.menu(MenuAction::Confirm);
        let edited = match row {
            Row::Preset if step != 0 => Some(stepped_preset(&params, step)),
            Row::Preset if confirm => Some(stepped_preset(&params, 1)),
            Row::Knob(i) if step != 0 || confirm => {
                let knob = &KNOBS[i];
                let value = (knob.get)(&params);
                // A switch flips either way; a number steps, and Confirm
                // steps it up, wrapping at the top.
                let next = if knob.max - knob.min <= knob.step {
                    knob.max + knob.min - value
                } else if step != 0 {
                    value + step as f32 * knob.step
                } else if value + knob.step > knob.max + 1e-3 {
                    knob.min
                } else {
                    value + knob.step
                };
                Some(params.with(i, next))
            }
            Row::Knob(i) if self.input.menu(MenuAction::Alternate) => {
                Some(params.with(i, (KNOBS[i].get)(&GenParams::DEFAULT)))
            }
            Row::Reset if confirm => Some(GenParams::DEFAULT),
            Row::Back if confirm => {
                self.close_generation();
                return;
            }
            _ => None,
        };
        if let Some(edited) = edited.filter(|e| *e != params) {
            self.tuning.set_gen_params(&edited);
            self.generation.changed = true;
        }
        if self.input.menu(MenuAction::Back) {
            self.close_generation();
        }
    }

    fn close_generation(&mut self) {
        if std::mem::take(&mut self.generation.changed) {
            self.tuning.save();
        }
        self.screen = Screen::Title;
    }

    /// What the custom generation screen shows this frame.
    fn generation_view(&self) -> OptionsView<'_> {
        let params = self.tuning.saved_gen_params();
        let rows = Row::all()
            .into_iter()
            .map(|row| match row {
                Row::Preset => OptionsRow::Value {
                    label: "PRESET",
                    value: preset_label(&params),
                },
                Row::Knob(i) => OptionsRow::Value {
                    label: KNOBS[i].label,
                    value: KNOBS[i].format((KNOBS[i].get)(&params)),
                },
                Row::Reset => OptionsRow::Button("RESET TO DEFAULTS"),
                Row::Back => OptionsRow::Button("BACK"),
            })
            .collect();
        let note = if GenParams::overridden() {
            "--gen / --gen-params on the command line win over these for this run".to_owned()
        } else {
            "the track picker regrows its tiles with these on the way back".to_owned()
        };
        OptionsView {
            title: "CUSTOM GENERATION",
            rows,
            selected: self.generation.row,
            column: 0,
            key_slots: 0,
            listening: false,
            note,
            help: help::generation(self.input.device()),
            touch: self.input.device() == crate::input::Device::Touch,
            fonts: &self.fonts,
        }
    }

    /// The screen over the title's plain backdrop: no world is loaded for
    /// it, and none is grown while it shows.
    pub(super) fn draw_generation_screen(&mut self) {
        clear_background(Color::new(0.05, 0.06, 0.08, 1.0));
        crate::hud::draw_options(&self.generation_view());
        self.draw_touch();
        if let Some((label, remaining)) = &self.message {
            crate::hud::draw_banner(label, *remaining, &self.fonts);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_step_round_and_wrap() {
        let first = GenParams::PRESETS[0].1;
        let last = GenParams::PRESETS[GenParams::PRESETS.len() - 1].1;
        assert_eq!(stepped_preset(&first, 1), GenParams::PRESETS[1].1);
        assert_eq!(stepped_preset(&first, -1), last);
        assert_eq!(stepped_preset(&last, 1), first);
        // Custom params step to the first preset, or back to the last.
        let custom = GenParams::DEFAULT.with(0, 4000.0);
        assert_eq!(stepped_preset(&custom, 1), first);
        assert_eq!(stepped_preset(&custom, -1), last);
    }

    #[test]
    fn only_non_default_params_get_a_badge() {
        assert_eq!(badge(&GenParams::DEFAULT), None);
        assert_eq!(
            badge(&GenParams::QUIET_COUNTRY).as_deref(),
            Some("GEN: QUIET COUNTRY")
        );
        assert_eq!(
            badge(&GenParams::DEFAULT.with(2, 0.5)).as_deref(),
            Some("GEN: CUSTOM")
        );
    }
}
