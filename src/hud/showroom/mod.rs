//! Drawing the track, car and time screens' interface over their scene: header, steps, arrows, the choice's name and words.

use super::touch::snap_size;
use super::*;

mod frame;
mod icons;
mod layout;
mod track;
mod trackmap;

use icons::{faded, sky_arc, sky_icon};
pub use layout::{select_layout, SelectLayout};
pub use track::{draw_track, TrackFacts, TrackMap, TrackName, TrackView};

/// Seconds the interface takes to come in when a screen opens.
const ENTRANCE: f32 = 0.5;
/// Seconds an arrow's kick takes to settle.
const KICK: f32 = 0.25;
/// What the bands behind the words are shaded to.
const SHADE: Color = Color::new(0.02, 0.03, 0.05, 0.86);

/// One choice: its name, and for a time of day its hour, for its icon.
pub struct SelectItem<'a> {
    pub name: &'a str,
    pub hour: Option<f32>,
}

/// Everything the car and time screens draw over their scene, for one frame.
pub struct SelectView<'a> {
    pub layout: SelectLayout,
    /// The header, in two parts: "SELECT " and "CAR".
    pub title: [&'a str; 2],
    /// Every step, the track's first, and which this is.
    pub steps: &'a [&'a str],
    pub step: usize,
    /// The track being raced, under the steps.
    pub track: String,
    pub items: Vec<SelectItem<'a>>,
    pub selected: usize,
    /// The item sliding out, and which way: `1` for a step on.
    pub previous: usize,
    pub direction: f32,
    /// How far the slide has got, eased: `1` settled.
    pub slide: f32,
    /// The selected item's line under its name.
    pub subtitle: &'a str,
    /// Its facts, label and value, side by side - or none, for a strip of
    /// every item instead.
    pub facts: &'a [(&'a str, &'a str)],
    /// The hour the scene is lit at, on the time screen.
    pub hour: Option<f32>,
    /// Seconds since the screen opened.
    pub opened: f32,
    /// How far the confirm has played, `0..1`, once pressed.
    pub leaving: Option<f32>,
    /// Seconds since each arrow was pressed.
    pub kicks: [f32; 2],
    /// Seconds the screens have run, for the arrows' pulse.
    pub clock: f32,
    pub help: String,
    pub fonts: &'a Fonts,
}

/// Draws the screen's interface.
pub fn draw_select(view: &SelectView) {
    let l = &view.layout;
    let width = screen_width();
    let enter = ease_out(view.opened / ENTRANCE);
    frame::draw_shades(l, 1.0);
    let header = frame::Header {
        title: view.title,
        steps: view.steps,
        step: view.step,
        track: &view.track,
    };
    frame::draw_header(l, &header, enter, view.fonts);
    if view.items.len() >= 2 {
        frame::draw_arrows(l, view.kicks, view.clock, enter);
    }
    let lift = (1.0 - enter) * 40.0 * l.scale;
    draw_name(view, lift, enter);
    if view.facts.is_empty() {
        draw_strip(view, lift, enter);
    } else {
        draw_facts(view, lift, enter);
    }
    if let Some(hour) = view.hour {
        let r = 52.0 * l.scale;
        let centre = Vec2::new(width - r * 1.5, l.stage.bottom() - r * 0.2);
        sky_arc(centre, r, hour, faded(INK, 0.55 * enter));
    }
    frame::draw_help(l, &view.help, enter, view.fonts);
    if let Some(t) = view.leaving {
        frame::draw_flash(t);
    }
}

/// Quick out, slow in: `0..1` to `0..1`.
fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// The largest font size up to `size` at which `s` is no wider than `room`.
fn fit(s: &str, size: f32, room: f32, fonts: &Fonts) -> f32 {
    let size = snap_size(size);
    let wide = text_width(s, size, fonts);
    if wide <= room {
        return size;
    }
    snap_size(size * room / wide.max(1.0))
}

/// The position among the choices, then the choice's name, sliding in
/// from the side it was stepped towards, and the line under it.
fn draw_name(view: &SelectView, lift: f32, enter: f32) {
    let l = &view.layout;
    let s = l.scale;
    let width = screen_width();
    let count = view.items.len();
    let top = l.info.y + lift;
    // Pips, one a choice, and "2 / 6".
    let pip_y = top + 14.0 * s;
    let counter = format!("{} / {count}", view.selected + 1);
    let counter_size = snap_size(18.0 * s.max(0.9));
    let pip_gap = 16.0 * s;
    let pips_w = if count <= 16 {
        count as f32 * pip_gap
    } else {
        0.0
    };
    let counter_w = text_width(&counter, counter_size, view.fonts);
    let mut x = (width - pips_w - counter_w - pip_gap) * 0.5;
    if count <= 16 {
        for index in 0..count {
            let (r, colour) = if index == view.selected {
                (5.0 * s, ACCENT)
            } else {
                (3.0 * s, faded(DIM, 0.6))
            };
            draw_circle(x + pip_gap * 0.5, pip_y, r, faded(colour, enter));
            x += pip_gap;
        }
        x += pip_gap;
    }
    text(
        &counter,
        x,
        pip_y + counter_size * 0.35,
        counter_size,
        faded(DIM, enter),
        view.fonts,
    );

    // The name, the outgoing one sliding away under it.
    let size = snap_size((l.info.h * 0.36).min(84.0 * s.max(1.0)));
    let baseline = pip_y + 12.0 * s + size * 0.8;
    let travel = 260.0 * s;
    let draw = |index: usize, offset: f32, alpha: f32| {
        let Some(item) = view.items.get(index) else {
            return;
        };
        let name = item.name.to_uppercase();
        let name_size = fit(&name, size, width * 0.7, view.fonts);
        let w = text_width(&name, name_size, view.fonts);
        let colour = faded(INK, alpha * enter);
        text(
            &name,
            (width - w) * 0.5 + offset,
            baseline,
            name_size,
            colour,
            view.fonts,
        );
    };
    // The old one is gone before the new one is all there, so the two
    // never read as one word.
    if view.slide < 1.0 && view.previous != view.selected {
        let out = 1.0 - (view.slide / 0.55).min(1.0);
        draw(view.previous, -view.direction * view.slide * travel, out);
    }
    draw(
        view.selected,
        view.direction * (1.0 - view.slide) * travel,
        arriving(view),
    );
    if let Some(t) = view.leaving {
        // The confirm: a bar sweeping out under the name.
        let w = width * 0.6 * ease_out(t * 1.6);
        draw_rectangle((width - w) * 0.5, baseline + 10.0 * s, w, 5.0 * s, ACCENT);
    }

    // The line under it: the clock first, on the time screen.
    let line_y = baseline + 34.0 * s;
    let clock = view.hour.map(clock_text);
    let line = match &clock {
        Some(clock) => format!("{clock}    {}", view.subtitle),
        None => view.subtitle.to_owned(),
    };
    let line_size = fit(&line, 24.0 * s.max(0.8), width * 0.9, view.fonts);
    let line_w = text_width(&line, line_size, view.fonts);
    let lx = (width - line_w) * 0.5;
    let alpha = enter * arriving(view);
    text(&line, lx, line_y, line_size, faded(DIM, alpha), view.fonts);
    if let Some(clock) = &clock {
        // The clock over its own part of the line, brighter.
        text(
            clock,
            lx,
            line_y,
            line_size,
            faded(ACCENT, enter),
            view.fonts,
        );
    }
}

/// How far the selected choice's words have faded in: not until the old
/// name has all but gone, so the two never read as one.
fn arriving(view: &SelectView) -> f32 {
    ((view.slide - 0.35) / 0.65).clamp(0.0, 1.0)
}

/// `18:30` for `18.5`.
fn clock_text(hour: f32) -> String {
    let minutes = (hour.rem_euclid(24.0) * 60.0).round() as i32 % (24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// Where the words below the name start.
fn below_name(view: &SelectView, lift: f32) -> f32 {
    let l = &view.layout;
    let s = l.scale;
    let size = snap_size((l.info.h * 0.36).min(84.0 * s.max(1.0)));
    l.info.y + lift + 26.0 * s + size * 0.8 + 34.0 * s + 22.0 * s
}

/// The facts, label over value, in a row across the middle.
fn draw_facts(view: &SelectView, lift: f32, enter: f32) {
    let s = view.layout.scale;
    let width = screen_width();
    let top = below_name(view, lift);
    let gap = 48.0 * s;
    let label_size = snap_size(16.0 * s.max(1.0));
    let mut value_size = snap_size(24.0 * s.max(0.8));
    let widths = |value_size: f32| -> Vec<f32> {
        view.facts
            .iter()
            .map(|(label, value)| {
                text_width(label, label_size, view.fonts)
                    .max(text_width(value, value_size, view.fonts))
            })
            .collect()
    };
    let mut columns = widths(value_size);
    let total = |c: &[f32]| c.iter().sum::<f32>() + gap * (c.len() as f32 - 1.0);
    while total(&columns) > width * 0.92 && value_size > 16.0 {
        value_size = snap_size(value_size - 2.0);
        columns = widths(value_size);
    }
    let alpha = enter * arriving(view);
    let mut x = (width - total(&columns)) * 0.5;
    for ((label, value), w) in view.facts.iter().zip(&columns) {
        text(label, x, top, label_size, faded(ACCENT, alpha), view.fonts);
        let vy = top + value_size * 1.15;
        text(value, x, vy, value_size, faded(INK, alpha), view.fonts);
        x += w + gap;
    }
}

/// Every choice in a row, the selected one boxed - or, with more than fit,
/// a carousel scrolling round under a fixed box.
fn draw_strip(view: &SelectView, lift: f32, enter: f32) {
    let s = view.layout.scale;
    let width = screen_width();
    let count = view.items.len();
    if count == 0 {
        return;
    }
    let top = below_name(view, lift) - 12.0 * s;
    let label_size = snap_size(18.0 * s.max(0.9));
    let icon = 11.0 * s.max(0.8);
    let widest = view
        .items
        .iter()
        .map(|item| text_width(item.name, label_size, view.fonts))
        .fold(0.0, f32::max);
    let pitch = widest + icon * 2.0 + 34.0 * s;
    let fits = pitch * count as f32 <= width * 0.94;
    // Where the box is, in items from the first: sliding from the previous
    // choice, the short way round.
    let n = count as f32;
    let from = view.previous as f32;
    let mut gap = view.selected as f32 - from;
    if !fits {
        gap = (gap + n * 0.5).rem_euclid(n) - n * 0.5;
    }
    let at = from + gap * view.slide;
    let centre_x = width * 0.5;
    let x_of = |index: f32| {
        if fits {
            centre_x + (index - (n - 1.0) * 0.5) * pitch
        } else {
            let offset = (index - at + n * 0.5).rem_euclid(n) - n * 0.5;
            centre_x + offset * pitch
        }
    };
    let h = 34.0 * s.max(0.8);
    let box_x = x_of(at);
    draw_rectangle(
        box_x - pitch * 0.5 + 3.0 * s,
        top,
        pitch - 6.0 * s,
        h,
        faded(ACCENT, 0.16 * enter),
    );
    draw_rectangle_lines(
        box_x - pitch * 0.5 + 3.0 * s,
        top,
        pitch - 6.0 * s,
        h,
        2.0 * s.max(1.0),
        faded(ACCENT, enter),
    );
    for (index, item) in view.items.iter().enumerate() {
        let x = x_of(index as f32);
        if x < -pitch || x > width + pitch {
            continue;
        }
        let near = 1.0 - ((x - centre_x).abs() / (width * 0.5)).min(1.0) * 0.6;
        let selected = index == view.selected;
        let alpha = enter * if fits { 1.0 } else { near };
        let colour = if selected { ACCENT } else { DIM };
        let w = text_width(item.name, label_size, view.fonts) + icon * 2.4;
        let left = x - w * 0.5;
        let mid = top + h * 0.5;
        if let Some(hour) = item.hour {
            sky_icon(hour, Vec2::new(left + icon, mid), icon, alpha);
        }
        let ty = mid + label_size * 0.35;
        text(
            item.name,
            left + icon * 2.4,
            ty,
            label_size,
            faded(colour, alpha),
            view.fonts,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_read_as_a_clock() {
        assert_eq!(clock_text(18.5), "18:30");
        assert_eq!(clock_text(15.75), "15:45");
        assert_eq!(clock_text(5.0), "05:00");
        assert_eq!(clock_text(23.999), "00:00");
    }
}
