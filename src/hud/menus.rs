//! Title, loading, results and field-inspector screens.

use super::*;

/// Title screen with the seed being typed in.
pub fn draw_title(
    mode: Mode,
    seed_input: &str,
    best: Option<f32>,
    blink: bool,
    font: Option<&Font>,
) {
    let height = screen_height();
    draw_overlay();

    centred_text("BUGGY MADNESS", height * 0.22, 84.0, ACCENT, font);
    centred_text(mode.tagline(), height * 0.29, 26.0, DIM, font);
    centred_text(
        &format!("< {} >", mode.label()),
        height * 0.37,
        36.0,
        ACCENT,
        font,
    );

    let cursor = if blink { "_" } else { " " };
    centred_text(
        &format!("SEED  {seed_input}{cursor}"),
        height * 0.45,
        48.0,
        INK,
        font,
    );
    match best {
        Some(best) => centred_text(
            &format!("best on this seed  {}", format_time(best)),
            height * 0.51,
            26.0,
            GOOD,
            font,
        ),
        None => centred_text("no record on this seed yet", height * 0.51, 26.0, DIM, font),
    }

    centred_text(
        "[ENTER] drive    [M] mode    [0-9 / BACKSPACE] edit seed    [TAB] random",
        height * 0.64,
        24.0,
        DIM,
        font,
    );
    centred_text(
        "W / S  throttle and brake        A / D  steer",
        height * 0.72,
        24.0,
        DIM,
        font,
    );
    centred_text(
        "SHIFT  boost (recharges)         SPACE  handbrake",
        height * 0.76,
        24.0,
        DIM,
        font,
    );
    centred_text(
        "airborne: W / S pitch, A / D roll",
        height * 0.80,
        24.0,
        DIM,
        font,
    );
    centred_text(
        "R  respawn     C  camera     F1  input debug     F3  noclip     F12  free mouse     ESC  pause",
        height * 0.84,
        24.0,
        DIM,
        font,
    );
    centred_text(
        "AZERTY: Z Q S D and the arrow keys also work",
        height * 0.88,
        22.0,
        DIM,
        font,
    );
}

/// Rasterises every printable ASCII glyph at every size the HUD draws text
/// at, up front. macroquad otherwise does it the first time each glyph
/// appears at each size - the first "CHECKPOINT 7" banner, say - and the
/// atlas update that comes with it stalled that frame for 20 ms.
pub fn warm_font(font: Option<&Font>) {
    // Every size passed to `text`/`centred_text`/`text_width` in this file;
    // a new size added there belongs here too.
    const SIZES: &[u16] = &[
        16, 18, 20, 22, 24, 26, 28, 30, 32, 36, 40, 44, 48, 54, 56, 62, 72, 84, 88,
    ];
    let glyphs: Vec<char> = (' '..='~').collect();
    let font = font.cloned().unwrap_or_else(get_default_font);
    for &size in SIZES {
        font.populate_font_cache(&glyphs, size);
    }
}

/// The loading screen, while a world is generated: what is happening, and
/// a bar for how far along it is.
pub fn draw_loading(seed: u64, stage: &str, fraction: f32, time: f32, font: Option<&Font>) {
    clear_background(Color::new(0.05, 0.06, 0.08, 1.0));
    let (width, height) = (screen_width(), screen_height());
    centred_text("BUGGY MADNESS", height * 0.34, 72.0, ACCENT, font);
    centred_text(
        &format!("generating seed {seed}"),
        height * 0.42,
        28.0,
        DIM,
        font,
    );
    let dots = ".".repeat(1 + (time * 2.5) as usize % 3);
    centred_text(&format!("{stage}{dots:<3}"), height * 0.55, 30.0, INK, font);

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
    font: Option<&Font>,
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
    centred_text(&headline, height * 0.16, 62.0, colour, font);
    centred_text(&format_time(time), height * 0.29, 88.0, ACCENT, font);

    if record {
        centred_text("NEW RECORD", height * 0.36, 40.0, GOOD, font);
    } else if let Some(best) = best {
        centred_text(
            &format!("best {}   (+{:.2}s)", format_time(best), time - best),
            height * 0.36,
            28.0,
            DIM,
            font,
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
            font,
        );
    }

    centred_text(
        "[ENTER] same seed    [TAB] new seed    [M] menu",
        height * 0.86,
        26.0,
        DIM,
        font,
    );
}

/// HUD for the F4 field inspector: which layer is showing and how to move
/// between them. Deliberately plain - this is a debugging tool, not something
/// a player driving the course is meant to see.
pub fn draw_field_view_hud(layer_label: &str, font: Option<&Font>) {
    let width = screen_width();
    let height = screen_height();

    draw_panel(0.0, 0.0, width, 56.0);
    centred_text(
        &format!("FIELD VIEW - {layer_label}"),
        38.0,
        30.0,
        ACCENT,
        font,
    );

    draw_panel(0.0, height - 40.0, width, 40.0);
    text(
        "F4 close field view    Tab next layer",
        16.0,
        height - 14.0,
        18.0,
        DIM,
        font,
    );
}
