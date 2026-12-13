//! Drawing the track screen's interface over its fly-over, in the car and time screens' look: the seed sliding and rolling, the facts counting up, the generating state, the map drawing itself.

use super::super::touch::snap_size;
use super::super::*;
use super::frame::{self, Header};
use super::icons::faded;
use super::trackmap::{draw_bar, draw_map, map_rect};
use super::{ease_out, fit, SelectLayout, ENTRANCE};

/// Dirt's colour on the surface bar.
const DIRT: Color = Color::new(0.72, 0.52, 0.32, 1.0);
/// A climb this high, in metres, fills its bar.
const CLIMB_FULL: f32 = 200.0;
/// The corners' bar runs from this much turning, in degrees a kilometre,
/// to this: the generator's laps turn between about 500 and 750.
const TWIST_EMPTY: f32 = 400.0;
const TWIST_FULL: f32 = 800.0;

/// What a track is like, measured once when its world is ready.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrackFacts {
    pub seed: u64,
    /// One lap, in metres.
    pub length_m: f32,
    pub checkpoints: usize,
    /// The share of the lap on dirt, `0..1`.
    pub dirt: f32,
    /// The lap's highest point above its lowest, in metres.
    pub climb_m: f32,
    /// How much the lap turns, in degrees a kilometre.
    pub twist: f32,
    pub towns: usize,
    pub tunnels: usize,
    pub bridges: usize,
    pub jumps: usize,
}

/// The seed in the big type: rolling from one number to the next, the old
/// one sliding away as the new one comes.
#[derive(Clone, Copy, Debug)]
pub struct TrackName {
    pub from: u64,
    pub to: u64,
    /// How far the roll has got, eased: `1` settled.
    pub roll: f32,
    /// Whether `from` was showing and slides away; else the new one rolls
    /// up from it alone.
    pub previous: bool,
    /// `1` for a step on, `-1` for one back.
    pub direction: f32,
}

/// The course's map: its line from the start, and how much of it is drawn.
pub struct TrackMap<'a> {
    pub line: &'a [Vec2],
    /// Where the fly-over's camera is.
    pub camera: Vec2,
    /// How much of the lap is drawn, `0..1`.
    pub reveal: f32,
}

/// Everything the track screen draws over its fly-over, for one frame.
pub struct TrackView<'a> {
    pub layout: SelectLayout,
    /// Every step, the track's first.
    pub steps: &'a [&'a str],
    pub name: TrackName,
    /// The track showing, once its world is ready.
    pub facts: Option<TrackFacts>,
    /// The towns the lap runs through, in order.
    pub towns: Vec<&'a str>,
    pub best: Option<f32>,
    /// How far the facts have come in, `0..1` eased.
    pub info_in: f32,
    /// How far they have gone out, for a change of seed, `0..1` eased.
    pub info_out: f32,
    /// How far the numbers have counted up, `0..1`.
    pub count: f32,
    /// Which way the facts slide: `1` for a step on, `-1` back, `0` none.
    pub direction: f32,
    /// How far the generating state has come in, `0..1`, with what is being
    /// built and how far it has got.
    pub generating: f32,
    pub stage: &'a str,
    pub fraction: f32,
    pub map: Option<TrackMap<'a>>,
    /// How dark the fly-over behind is veiled, `0..1`.
    pub veil: f32,
    /// Seconds since the screen opened.
    pub opened: f32,
    /// How far the confirm has played, `0..1`, once pressed.
    pub leaving: Option<f32>,
    /// Seconds since each arrow was pressed.
    pub kicks: [f32; 2],
    /// Whether the arrows to the other seeds show: not while the first
    /// world grows.
    pub arrows: bool,
    /// Seconds the screen has run, for the arrows' pulse and the spinner.
    pub clock: f32,
    pub help: String,
    pub fonts: &'a Fonts,
}

/// Draws the track screen's interface.
pub fn draw_track(view: &TrackView) {
    let l = &view.layout;
    let (width, height) = (screen_width(), screen_height());
    if view.veil > 0.0 {
        draw_rectangle(
            0.0,
            0.0,
            width,
            height,
            Color::new(0.02, 0.03, 0.05, 0.8 * view.veil.min(1.0)),
        );
    }
    // Staggered: the header, then the map, then the words.
    let enter = ease_out(view.opened / ENTRANCE);
    let enter_map = ease_out((view.opened - 0.1) / ENTRANCE);
    let enter_words = ease_out((view.opened - 0.18) / ENTRANCE);
    frame::draw_shades(l, 1.0);
    let track = format!("TRACK #{}", view.name.to);
    let header = Header {
        title: ["SELECT ", "TRACK"],
        steps: view.steps,
        step: 0,
        track: &track,
    };
    frame::draw_header(l, &header, enter, view.fonts);
    if view.arrows {
        frame::draw_arrows(l, view.kicks, view.clock, enter);
    }
    let rect = map_rect(l);
    draw_map(
        Rect::new(
            rect.x + (1.0 - enter_map) * rect.w * 0.4,
            rect.y,
            rect.w,
            rect.h,
        ),
        view.map.as_ref(),
        enter_map,
        (1.0 - view.info_out) * enter_map,
        view.generating * enter_map,
        view.clock,
    );
    let lift = (1.0 - enter_words) * 40.0 * l.scale;
    let baseline = draw_name(view, lift, enter_words);
    let line_y = baseline + 34.0 * l.scale;
    let facts_y = line_y + 30.0 * l.scale;
    // The facts slide out one way for a change of seed and the new ones in
    // from the other.
    let travel = 220.0 * l.scale;
    let shift =
        -view.direction * view.info_out * travel + view.direction * (1.0 - view.info_in) * travel;
    let alpha = enter_words * view.info_in * (1.0 - view.info_out);
    if let Some(facts) = &view.facts {
        draw_line_under(view, facts, line_y, shift, alpha);
        draw_facts(view, facts, facts_y, shift, alpha);
    }
    if view.generating > 0.0 {
        draw_generating(view, line_y, facts_y, view.generating * enter_words);
    }
    if let Some(t) = view.leaving {
        // The confirm: a bar sweeping out under the name.
        let w = width * 0.6 * ease_out(t * 1.6);
        let s = l.scale;
        draw_rectangle((width - w) * 0.5, baseline + 10.0 * s, w, 5.0 * s, ACCENT);
    }
    frame::draw_help(l, &view.help, enter, view.fonts);
    if let Some(t) = view.leaving {
        frame::draw_flash(t);
    }
}

/// `from` rolled `t` of the way to `to`.
pub(super) fn rolled(from: u64, to: u64, t: f32) -> u64 {
    let (from, to) = (from as f64, to as f64);
    (from + (to - from) * f64::from(t.clamp(0.0, 1.0))).round() as u64
}

/// "ROAD RACE" over the seed, which slides and rolls; returns the name's
/// baseline.
fn draw_name(view: &TrackView, lift: f32, enter: f32) -> f32 {
    let l = &view.layout;
    let s = l.scale;
    let width = screen_width();
    let top = l.info.y + lift;
    let kicker_y = top + 14.0 * s;
    let kicker_size = snap_size(18.0 * s.max(0.9));
    let kicker = "ROAD RACE";
    let kicker_w = text_width(kicker, kicker_size, view.fonts);
    text(
        kicker,
        (width - kicker_w) * 0.5,
        kicker_y + kicker_size * 0.35,
        kicker_size,
        faded(ACCENT, enter),
        view.fonts,
    );

    let name = view.name;
    let size = snap_size((l.info.h * 0.36).min(84.0 * s.max(1.0)));
    let baseline = kicker_y + 12.0 * s + size * 0.8;
    let travel = 260.0 * s;
    let draw = |seed: u64, offset: f32, alpha: f32| {
        let label = format!("SEED {seed}");
        let label_size = fit(&label, size, width * 0.7, view.fonts);
        let w = text_width(&label, label_size, view.fonts);
        text(
            &label,
            (width - w) * 0.5 + offset,
            baseline,
            label_size,
            faded(INK, alpha * enter),
            view.fonts,
        );
    };
    if name.previous && name.roll < 1.0 && name.from != name.to {
        // The old one is gone before the new one is all there.
        let out = 1.0 - (name.roll / 0.55).min(1.0);
        draw(name.from, -name.direction * name.roll * travel, out);
        let arriving = ((name.roll - 0.35) / 0.65).clamp(0.0, 1.0);
        let shown = rolled(name.from, name.to, name.roll);
        draw(shown, name.direction * (1.0 - name.roll) * travel, arriving);
    } else {
        draw(rolled(name.from, name.to, name.roll), 0.0, 1.0);
    }
    baseline
}

/// "3.8 km lap    16 checkpoints    through ..." under the name, the
/// numbers counting up.
fn draw_line_under(view: &TrackView, facts: &TrackFacts, y: f32, shift: f32, alpha: f32) {
    let s = view.layout.scale;
    let width = screen_width();
    let count = view.count;
    let km = facts.length_m / 1000.0 * count;
    let checkpoints = (facts.checkpoints as f32 * count).round() as usize;
    let mut line = format!("{km:.1} km lap    {checkpoints} checkpoints");
    if !view.towns.is_empty() {
        line.push_str(&format!("    through {}", view.towns.join(", ")));
    }
    let size = fit(&line, 24.0 * s.max(0.8), width * 0.9, view.fonts);
    let w = text_width(&line, size, view.fonts);
    let x = (width - w) * 0.5 + shift;
    text(&line, x, y, size, faded(DIM, alpha), view.fonts);
    if let Some(best) = view.best {
        let best = format!("best {}", format_time(best));
        let small = snap_size(size * 0.85);
        let bw = text_width(&best, small, view.fonts);
        let by = y - size * 1.25;
        text(&best, x + w - bw, by, small, faded(GOOD, alpha), view.fonts);
    }
}

/// How far column `index` of the facts has counted up: each a little after
/// the one before it, the last of four done as the count is.
fn stagger(count: f32, index: usize) -> f32 {
    const LAG: f32 = 0.08;
    const LAST: f32 = LAG * 3.0;
    ((count - LAG * index as f32) / (1.0 - LAST)).clamp(0.0, 1.0)
}

/// The facts in a row: surface, elevation and corners as bars, then the
/// civil works.
fn draw_facts(view: &TrackView, facts: &TrackFacts, top: f32, shift: f32, alpha: f32) {
    let s = view.layout.scale;
    let width = screen_width();
    let label_size = snap_size(16.0 * s.max(1.0));
    let mut value_size = snap_size(22.0 * s.max(0.8));
    let c: Vec<f32> = (0..4).map(|i| stagger(view.count, i)).collect();
    let tarmac = ((1.0 - facts.dirt) * 100.0 * c[0]).round();
    let corners = match facts.twist {
        t if t < 560.0 => "flowing",
        t if t < 650.0 => "twisty",
        _ => "tight",
    };
    let works = [
        (facts.tunnels, "tunnel"),
        (facts.bridges, "bridge"),
        (facts.jumps, "jump"),
    ]
    .iter()
    .map(|&(n, noun)| {
        let n = (n as f32 * c[3]).round() as usize;
        format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
    })
    .collect::<Vec<_>>()
    .join("  ");
    let columns: [(&str, String, Option<f32>); 4] = [
        ("SURFACE", format!("{tarmac:.0}% tarmac"), Some(facts.dirt)),
        (
            "ELEVATION",
            format!("{:.0} m", facts.climb_m * c[1]),
            Some(facts.climb_m / CLIMB_FULL),
        ),
        (
            "CORNERS",
            corners.to_owned(),
            Some((facts.twist - TWIST_EMPTY) / (TWIST_FULL - TWIST_EMPTY)),
        ),
        ("ON THE WAY", works, None),
    ];
    let bar_w = 110.0 * s;
    let gap = 40.0 * s;
    let widths = |value_size: f32| -> Vec<f32> {
        columns
            .iter()
            .map(|(label, value, bar)| {
                let words = text_width(label, label_size, view.fonts)
                    .max(text_width(value, value_size, view.fonts));
                if bar.is_some() {
                    words.max(bar_w)
                } else {
                    words
                }
            })
            .collect()
    };
    let mut w = widths(value_size);
    let total = |w: &[f32]| w.iter().sum::<f32>() + gap * (w.len() as f32 - 1.0);
    while total(&w) > width * 0.92 && value_size > 14.0 {
        value_size = snap_size(value_size - 2.0);
        w = widths(value_size);
    }
    let mut x = (width - total(&w)) * 0.5 + shift;
    for (index, ((label, value, bar), cw)) in columns.iter().zip(&w).enumerate() {
        text(label, x, top, label_size, faded(ACCENT, alpha), view.fonts);
        let vy = top + value_size * 1.15;
        text(value, x, vy, value_size, faded(INK, alpha), view.fonts);
        if let Some(fill) = bar {
            let r = Rect::new(x, vy + 8.0 * s, cw.min(bar_w * 1.4), 5.0 * s.max(0.8));
            if index == 0 {
                // Tarmac then dirt, the dirt growing in from the right.
                draw_bar(r, 1.0, faded(INK, 0.8 * alpha), alpha);
                let d = fill * c[index];
                let dr = Rect::new(r.right() - r.w * d, r.y, r.w * d, r.h);
                draw_rectangle(dr.x, dr.y, dr.w, dr.h, faded(DIRT, alpha));
            } else {
                draw_bar(r, fill * c[index], faded(ACCENT, alpha), alpha);
            }
        }
        x += cw + gap;
    }
}

/// What is being built for the next track, and how far it has got: in
/// place of the facts while the world grows.
fn draw_generating(view: &TrackView, line_y: f32, facts_y: f32, alpha: f32) {
    let s = view.layout.scale;
    let width = screen_width();
    let dots = ".".repeat(1 + (view.clock * 2.5) as usize % 3);
    let line = format!("GENERATING  -  {}{dots:<3}", view.stage);
    let size = fit(&line, 22.0 * s.max(0.8), width * 0.9, view.fonts);
    // Measured without the dots, so the line does not shuffle as they count.
    let w = text_width(&line.replace('.', " "), size, view.fonts);
    text(
        &line,
        (width - w) * 0.5,
        line_y,
        size,
        faded(INK, alpha),
        view.fonts,
    );
    let bar_w = (width * 0.4).clamp(200.0 * s, 560.0 * s);
    let r = Rect::new((width - bar_w) * 0.5, facts_y + 6.0 * s, bar_w, 8.0 * s);
    draw_bar(r, view.fraction, faded(ACCENT, alpha), alpha);
    // A glint running along the bar, so a long stage still looks alive.
    let glint = (view.clock * 0.8).fract();
    let gx = r.x + r.w * view.fraction.clamp(0.0, 1.0) * glint;
    draw_rectangle(gx, r.y, 18.0 * s, r.h, faded(WHITE, 0.35 * alpha));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_roll_from_one_to_the_next() {
        assert_eq!(rolled(1000, 1001, 0.0), 1000);
        assert_eq!(rolled(1000, 1001, 1.0), 1001);
        assert_eq!(rolled(1001, 1000, 1.0), 1000);
        assert_eq!(rolled(0, 482_913_771, 1.0), 482_913_771);
        let mid = rolled(0, 1000, 0.5);
        assert_eq!(mid, 500);
        assert_eq!(rolled(7, 9, 3.0), 9, "clamped");
    }

    #[test]
    fn the_columns_count_up_one_after_another() {
        assert_eq!(stagger(0.0, 0), 0.0);
        assert!(stagger(0.3, 0) > stagger(0.3, 3));
        for index in 0..4 {
            assert_eq!(stagger(1.0, index), 1.0, "all there at the end");
        }
    }
}
