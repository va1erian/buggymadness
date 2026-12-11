//! The options screen (and the custom generation screen, drawn the same way) and the track preview's overlay.

use super::*;

/// One row of the options screen.
pub enum OptionsRow {
    /// A setting stepped with left and right.
    Value {
        label: &'static str,
        value: String,
    },
    /// An action and what is bound to each of its slots, keyboard first.
    Binding {
        label: &'static str,
        slots: Vec<String>,
    },
    Button(&'static str),
}

/// Everything the options screen draws, snapshotted for one frame.
pub struct OptionsView<'a> {
    /// The heading.
    pub title: &'static str,
    pub rows: Vec<OptionsRow>,
    pub selected: usize,
    /// The selected binding slot, on a binding row.
    pub column: usize,
    /// How many of the slots are keyboard ones; the rest are the pad's.
    pub key_slots: usize,
    /// Waiting for a key or pad input to bind to the selected slot.
    pub listening: bool,
    /// A line over the help: the connected gamepad, say.
    pub note: String,
    /// The footer: how to drive the screen, or finish a rebind.
    pub help: String,
    /// Laid out for the touchscreen: the row of touch buttons along the
    /// bottom says how to drive it, so the help gives way to them.
    pub touch: bool,
    pub fonts: &'a Fonts,
}

pub fn draw_options(view: &OptionsView) {
    let (width, height) = (screen_width(), screen_height());
    let fonts = view.fonts;
    draw_overlay();
    // Rows end clear of the note and the help at the bottom. More rows than
    // that holds at full height take a smaller heading first, then close up.
    let buttons = 84.0 * crate::input::ui_scale(height);
    let bottom = if view.touch {
        height - buttons - 36.0
    } else {
        height - 92.0
    };
    let rows = view.rows.len().max(1) as f32;
    let roomy = height * 0.1 + 70.0 + 12.0 + rows * 34.0 <= bottom;
    let (title_y, title_size, top) = if roomy {
        (height * 0.1, 62.0, height * 0.1 + 70.0)
    } else {
        (height * 0.06 + 20.0, 44.0, height * 0.06 + 44.0)
    };
    centred_text(view.title, title_y, title_size, ACCENT, fonts);

    let label_x = (width * 0.5 - 520.0).max(24.0);
    let slot_x = label_x + 300.0;
    let slot_w = ((width - slot_x - 24.0) / 5.0).clamp(80.0, 150.0);
    let row_h = ((bottom - top - 12.0) / rows).clamp(20.0, 34.0);
    let size = (row_h * 0.75).min(22.0);

    // Column headings over the binding slots.
    let slot_count = view.rows.iter().find_map(|row| match row {
        OptionsRow::Binding { slots, .. } => Some(slots.len()),
        _ => None,
    });
    for column in 0..slot_count.unwrap_or(0) {
        let heading = if column < view.key_slots {
            format!("KEY {}", column + 1)
        } else {
            format!("PAD {}", column - view.key_slots + 1)
        };
        text(
            &heading,
            slot_x + column as f32 * slot_w + 8.0,
            top - 6.0,
            18.0,
            DIM,
            fonts,
        );
    }

    for (index, row) in view.rows.iter().enumerate() {
        let y = top + 12.0 + index as f32 * row_h;
        let selected = index == view.selected;
        if selected {
            draw_rectangle(
                label_x - 12.0,
                y - 4.0,
                width - 2.0 * (label_x - 12.0),
                row_h - 4.0,
                Color::new(1.0, 1.0, 1.0, 0.08),
            );
        }
        let ink = if selected { INK } else { DIM };
        let baseline = y + row_h * 0.6;
        match row {
            OptionsRow::Value { label, value } => {
                text(label, label_x, baseline, size, ink, fonts);
                let shown = if selected {
                    format!("<  {value}  >")
                } else {
                    value.clone()
                };
                text(&shown, slot_x + 8.0, baseline, size, ACCENT, fonts);
            }
            OptionsRow::Binding { label, slots } => {
                text(label, label_x, baseline, size, ink, fonts);
                for (column, slot) in slots.iter().enumerate() {
                    let x = slot_x + column as f32 * slot_w;
                    let active = selected && column == view.column;
                    if active {
                        let colour = if view.listening { ACCENT } else { INK };
                        draw_rectangle_lines(x, y - 2.0, slot_w - 8.0, row_h - 8.0, 2.0, colour);
                    }
                    let shown = if active && view.listening {
                        "..."
                    } else {
                        slot
                    };
                    let colour = if slot == "-" { DIM } else { ink };
                    text(shown, x + 8.0, baseline, size - 2.0, colour, fonts);
                }
            }
            OptionsRow::Button(label) => {
                text(
                    label,
                    label_x,
                    baseline,
                    size,
                    if selected { ACCENT } else { ink },
                    fonts,
                );
            }
        }
    }

    if view.touch {
        centred_text(&view.note, height - buttons - 10.0, 20.0, DIM, fonts);
    } else {
        centred_text(&view.note, height - 70.0, 20.0, DIM, fonts);
        centred_text(&view.help, height - 38.0, 22.0, DIM, fonts);
    }
}

/// What the track preview's overlay shows.
pub struct PreviewInfo<'a> {
    pub seed: u64,
    /// The towns the circuit runs through, in lap order.
    pub towns: Vec<&'a str>,
    pub length_m: f32,
    pub stops: usize,
    pub target_noun: &'a str,
    pub best: Option<f32>,
    pub minimap: Minimap<'a>,
    /// The footer: how to race the track or pick another.
    pub help: String,
    pub fonts: &'a Fonts,
}

/// The overlay over the track preview's fly-over: what the course is, a map
/// of it with the camera on it, and how to commit to it or go back.
pub fn draw_preview(info: &PreviewInfo) {
    let (width, height) = (screen_width(), screen_height());
    let fonts = info.fonts;

    draw_panel(0.0, 0.0, width, 92.0);
    centred_text(
        &format!("ROAD RACE  -  SEED {}", info.seed),
        52.0,
        40.0,
        ACCENT,
        fonts,
    );
    let mut summary = format!(
        "{:.1} km    {} {}s",
        info.length_m / 1000.0,
        info.stops,
        info.target_noun
    );
    if let Some(best) = info.best {
        summary.push_str(&format!("    best {}", format_time(best)));
    }
    centred_text(&summary, 80.0, 22.0, DIM, fonts);
    if !info.towns.is_empty() {
        centred_text(
            &format!("through {}", info.towns.join(", ")),
            124.0,
            22.0,
            ACCENT,
            fonts,
        );
    }

    let size = (height * 0.36).clamp(180.0, 320.0);
    draw_minimap(&info.minimap, width - size - 16.0, 108.0, size);

    draw_panel(0.0, height - 56.0, width, 56.0);
    centred_text(&info.help, height - 20.0, 24.0, INK, fonts);
}
