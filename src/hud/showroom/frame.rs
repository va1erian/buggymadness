//! What every step's screen - track, car, time - draws round its content: shaded bands, the header with the steps, the arrows, the help line, the confirm's flash.

use super::super::touch::snap_size;
use super::super::*;
use super::icons::{chevron, faded, gradient};
use super::{ease_out, fit, SelectLayout, KICK, SHADE};

/// The header's words: "SELECT " and "CAR", every step with this one lit,
/// and a line under the steps.
pub(super) struct Header<'a> {
    pub(super) title: [&'a str; 2],
    pub(super) steps: &'a [&'a str],
    pub(super) step: usize,
    pub(super) track: &'a str,
}

/// Shade behind the header and the words, so they read over any sky.
pub(super) fn draw_shades(l: &SelectLayout, alpha: f32) {
    let (width, height) = (screen_width(), screen_height());
    let shade = faded(SHADE, alpha);
    gradient(
        Rect::new(0.0, 0.0, width, l.header.h * 1.6),
        shade,
        faded(shade, 0.0),
    );
    let low = l.info.y - 50.0 * l.scale;
    gradient(
        Rect::new(0.0, low, width, height - low),
        faded(shade, 0.0),
        shade,
    );
}

/// The help line along the bottom, if there is one.
pub(super) fn draw_help(l: &SelectLayout, help: &str, enter: f32, fonts: &Fonts) {
    if help.is_empty() {
        return;
    }
    let width = screen_width();
    let size = fit(help, (20.0 * l.scale).max(16.0), width * 0.94, fonts);
    let y = l.footer.y + l.footer.h * 0.62;
    centred_text(help, y, size, faded(DIM, enter), fonts);
}

/// The confirm's flash over everything, `t` from `0` (pressed) to `1`.
pub(super) fn draw_flash(t: f32) {
    let flash = (1.0 - t).powi(2) * 0.35;
    draw_rectangle(
        0.0,
        0.0,
        screen_width(),
        screen_height(),
        Color::new(1.0, 0.95, 0.85, flash),
    );
}

/// "SELECT CAR" on the left, "TRACK > CAR > TIME" on the right.
pub(super) fn draw_header(l: &SelectLayout, header: &Header, enter: f32, fonts: &Fonts) {
    let s = l.scale;
    let h = l.header;
    let dy = -(1.0 - enter) * h.h;
    let margin = 28.0 * s;
    let [first, second] = header.title;
    let size = snap_size((h.h * 0.55).min(54.0 * s.max(1.0)));
    let first_w = text_width(first, size, fonts);
    let title_w = first_w + text_width(second, size, fonts);
    let x = margin - (1.0 - enter) * 80.0 * s;
    let y = h.y + h.h * 0.62 + dy;
    text(first, x, y, size, INK, fonts);
    text(second, x + first_w, y, size, ACCENT, fonts);
    draw_rectangle(x, y + 8.0 * s, title_w * enter, 4.0 * s, ACCENT);

    // The steps, fitted into what the title leaves.
    let room = h.w - title_w - margin * 3.0;
    let separator = "  >  ";
    let line: String = header.steps.join(separator);
    let size = fit(&line, 22.0 * s.max(0.8), room, fonts);
    let mut sx = h.right() - margin - text_width(&line, size, fonts);
    let sy = h.y + h.h * 0.45 + dy;
    for (index, step) in header.steps.iter().enumerate() {
        let colour = match index.cmp(&header.step) {
            std::cmp::Ordering::Less => INK,
            std::cmp::Ordering::Equal => ACCENT,
            std::cmp::Ordering::Greater => faded(DIM, 0.6),
        };
        text(step, sx, sy, size, colour, fonts);
        sx += text_width(step, size, fonts);
        if index + 1 < header.steps.len() {
            text(separator, sx, sy, size, faded(DIM, 0.6), fonts);
            sx += text_width(separator, size, fonts);
        }
    }
    let small = snap_size(size * 0.8);
    let track_w = text_width(header.track, small, fonts);
    let ty = sy + size * 1.1;
    text(
        header.track,
        h.right() - margin - track_w,
        ty,
        small,
        DIM,
        fonts,
    );
}

/// The arrows either side of the stage, pulsing, kicking out when pressed:
/// `kicks` is seconds since each was, `clock` the screens' running time.
pub(super) fn draw_arrows(l: &SelectLayout, kicks: [f32; 2], clock: f32, enter: f32) {
    let size = (l.left.w * 0.45)
        .min(l.stage.h * 0.22)
        .min(70.0 * l.scale.max(1.0));
    let pulse = 0.7 + 0.3 * (0.5 + 0.5 * (clock * 3.0).sin());
    for (index, (rect, direction)) in [(l.left, -1.0), (l.right, 1.0)].into_iter().enumerate() {
        let kick = 1.0 - ease_out(kicks[index] / KICK);
        let centre = rect.center() + Vec2::new(direction * kick * size * 0.35, 0.0);
        draw_circle(
            centre.x,
            centre.y,
            size * 0.85,
            Color::new(0.0, 0.0, 0.0, 0.16 * enter),
        );
        let alpha = (pulse + kick).min(1.0) * enter;
        chevron(
            centre,
            size * (1.0 + kick * 0.2),
            direction,
            faded(ACCENT, alpha),
        );
    }
}
