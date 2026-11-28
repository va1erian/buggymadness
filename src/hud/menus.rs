//! Title, loading, results and field-inspector screens.

use super::*;

/// Title screen with the seed being typed in, and `help` - the controls,
/// one line each, worded for the device in hand - under it.
pub fn draw_title(
    mode: Mode,
    seed_input: &str,
    best: Option<f32>,
    blink: bool,
    help: &[String],
    fonts: &Fonts,
) {
    let height = screen_height();
    draw_overlay();

    centred_text("BUGGY MADNESS", height * 0.22, 84.0, ACCENT, fonts);
    centred_text(mode.tagline(), height * 0.29, 26.0, DIM, fonts);
    centred_text(
        &format!("< {} >", mode.label()),
        height * 0.37,
        36.0,
        ACCENT,
        fonts,
    );

    let cursor = if blink { "_" } else { " " };
    centred_text(
        &format!("SEED  {seed_input}{cursor}"),
        height * 0.45,
        48.0,
        INK,
        fonts,
    );
    match best {
        Some(best) => centred_text(
            &format!("best on this seed  {}", format_time(best)),
            height * 0.51,
            26.0,
            GOOD,
            fonts,
        ),
        None => centred_text(
            "no record on this seed yet",
            height * 0.51,
            26.0,
            DIM,
            fonts,
        ),
    }

    // The menu line, a gap, then the driving controls; the last line is
    // the smaller footnote about rebinding.
    let last = help.len().saturating_sub(1);
    for (index, line) in help.iter().enumerate() {
        let y = if index == 0 {
            0.64
        } else {
            0.68 + index as f32 * 0.04
        };
        let size = if index == last && index > 0 {
            22.0
        } else {
            24.0
        };
        centred_text(line, height * y, size, DIM, fonts);
    }
}

/// Every size passed to `text`/`centred_text`/`text_width` in the HUD; a new
/// size added anywhere belongs here too.
pub(super) const FONT_SIZES: &[u16] = &[
    16, 18, 20, 22, 24, 26, 28, 30, 32, 36, 40, 44, 48, 54, 56, 62, 72, 84, 88,
];

/// Rasterises every printable ASCII glyph at every size the HUD draws text
/// at, up front. macroquad otherwise does it the first time each glyph
/// appears at each size - the first "CHECKPOINT 7" banner, say - and the
/// atlas update that comes with it stalled that frame for 20 ms.
pub fn warm_font(fonts: &Fonts) {
    let glyphs: Vec<char> = (' '..='~').collect();
    for font in [fonts.display(), fonts.body()] {
        let font = font.cloned().unwrap_or_else(get_default_font);
        for &size in FONT_SIZES {
            font.populate_font_cache(&glyphs, size);
        }
    }
}

/// The loading screen, while a world is generated: what is happening, and
/// a bar for how far along it is.
pub fn draw_loading(seed: u64, stage: &str, fraction: f32, time: f32, fonts: &Fonts) {
    clear_background(Color::new(0.05, 0.06, 0.08, 1.0));
    let (width, height) = (screen_width(), screen_height());
    centred_text("BUGGY MADNESS", height * 0.34, 72.0, ACCENT, fonts);
    centred_text(
        &format!("generating seed {seed}"),
        height * 0.42,
        28.0,
        DIM,
        fonts,
    );
    let dots = ".".repeat(1 + (time * 2.5) as usize % 3);
    centred_text(
        &format!("{stage}{dots:<3}"),
        height * 0.55,
        30.0,
        INK,
        fonts,
    );

    let bar_w = (width * 0.4).clamp(240.0, 640.0);
    let (x, y, h) = ((width - bar_w) * 0.5, height * 0.6, 10.0);
    draw_rectangle(x, y, bar_w, h, Color::new(1.0, 1.0, 1.0, 0.12));
    draw_rectangle(x, y, bar_w * fraction.clamp(0.0, 1.0), h, ACCENT);
}

/// Results screen shown once the last flag is taken.
/// "1st", "2nd", "3rd", "4th"...
pub fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

pub fn draw_results(
    position: Option<(usize, usize)>,
    time: f32,
    best: Option<f32>,
    record: bool,
    splits: &[f32],
    help: &str,
    fonts: &Fonts,
) {
    let height = screen_height();
    draw_overlay();

    let headline = match position {
        Some((1, _)) => "YOU WIN!".to_string(),
        Some((place, field)) => format!("FINISHED {} OF {field}", ordinal(place).to_uppercase()),
        None => "COURSE COMPLETE".to_string(),
    };
    let colour = if matches!(position, Some((1, _))) {
        GOOD
    } else {
        INK
    };
    centred_text(&headline, height * 0.16, 62.0, colour, fonts);
    centred_text(&format_time(time), height * 0.29, 88.0, ACCENT, fonts);

    if record {
        centred_text("NEW RECORD", height * 0.36, 40.0, GOOD, fonts);
    } else if let Some(best) = best {
        centred_text(
            &format!("best {}   (+{:.2}s)", format_time(best), time - best),
            height * 0.36,
            28.0,
            DIM,
            fonts,
        );
    }

    // Splits, laid out in columns so a long course still fits on one screen.
    let columns = 4;
    let start_y = height * 0.46;
    for (index, split) in splits.iter().enumerate() {
        let column = index % columns;
        let row = index / columns;
        let x = screen_width() * 0.5 - 380.0 + column as f32 * 200.0;
        let y = start_y + row as f32 * 30.0;
        text(
            &format!("{:>2}  {}", index + 1, format_time(*split)),
            x,
            y,
            24.0,
            DIM,
            fonts,
        );
    }

    centred_text(help, height * 0.86, 26.0, DIM, fonts);
}

/// The pause menu: its entries, the selected one picked out, and `help`.
pub struct PauseView {
    pub items: Vec<&'static str>,
    pub selected: usize,
    pub help: String,
}

pub(super) fn draw_pause(view: &PauseView, fonts: &Fonts) {
    let height = screen_height();
    draw_overlay();
    centred_text("PAUSED", height * 0.32, 72.0, INK, fonts);
    for (index, item) in view.items.iter().enumerate() {
        let y = height * 0.42 + index as f32 * 44.0;
        if index == view.selected {
            centred_text(&format!("> {item} <"), y, 36.0, ACCENT, fonts);
        } else {
            centred_text(item, y, 30.0, DIM, fonts);
        }
    }
    centred_text(&view.help, height * 0.78, 24.0, DIM, fonts);
}

/// A transient notice - a gamepad coming or going - over a menu screen,
/// fading out over its last half second.
pub fn draw_banner(label: &str, remaining: f32, fonts: &Fonts) {
    let alpha = (remaining / 0.5).clamp(0.0, 1.0);
    let width_px = text_width(label, 28.0, fonts);
    let x = (screen_width() - width_px) * 0.5;
    draw_rectangle(
        x - 16.0,
        12.0,
        width_px + 32.0,
        44.0,
        Color::new(PANEL.r, PANEL.g, PANEL.b, PANEL.a * alpha),
    );
    let colour = Color::new(ACCENT.r, ACCENT.g, ACCENT.b, alpha);
    text(label, x, 44.0, 28.0, colour, fonts);
}

/// HUD for the F4 field inspector: which layer is showing and how to move
/// between them. Deliberately plain - this is a debugging tool, not something
/// a player driving the course is meant to see.
pub fn draw_field_view_hud(layer_label: &str, fonts: &Fonts) {
    let width = screen_width();
    let height = screen_height();

    draw_panel(0.0, 0.0, width, 56.0);
    centred_text(
        &format!("FIELD VIEW - {layer_label}"),
        38.0,
        30.0,
        ACCENT,
        fonts,
    );

    draw_panel(0.0, height - 40.0, width, 40.0);
    text(
        "F4 close field view    Tab next layer",
        16.0,
        height - 14.0,
        18.0,
        DIM,
        fonts,
    );
}
