//! The track screen's map, drawing its course along the lap with the fly-over's camera on it, its spinner while a world grows, and the facts' bars.

use super::super::*;
use super::icons::faded;
use super::track::TrackMap;
use super::{SelectLayout, SHADE};

/// Where the map goes: the right of the stage, clear of the arrow, as big
/// as the band allows.
pub(super) fn map_rect(l: &SelectLayout) -> Rect {
    let s = l.scale;
    let width = l.stage.w;
    let room = (width * 0.5 - l.right.w).max(80.0 * s);
    let size = (l.stage.h * 0.82).min(room * 0.92).min(360.0 * s.max(1.0));
    Rect::new(
        l.right.x - size - 8.0 * s,
        l.stage.y + (l.stage.h - size) * 0.5,
        size,
        size,
    )
}

/// A thin bar `fill` full, over a faint track.
pub(super) fn draw_bar(r: Rect, fill: f32, colour: Color, alpha: f32) {
    draw_rectangle(r.x, r.y, r.w, r.h, Color::new(1.0, 1.0, 1.0, 0.14 * alpha));
    draw_rectangle(r.x, r.y, r.w * fill.clamp(0.0, 1.0), r.h, colour);
}

/// Where the lap is `reveal` of the way round, and how many whole points
/// of `count` come before it: the drawn line is those, then the tip.
pub(super) fn reveal_tip(count: usize, reveal: f32) -> (usize, f32) {
    if count < 2 {
        return (count, 0.0);
    }
    // The loop closes back to the first point: `count` segments in all.
    let along = reveal.clamp(0.0, 1.0) * count as f32;
    let whole = (along.floor() as usize).min(count);
    (whole, along - whole as f32)
}

/// The map panel at `r`: `enter` fades the panel, `line` the course on it,
/// `generating` the spinner shown while a world grows.
pub(super) fn draw_map(
    r: Rect,
    map: Option<&TrackMap>,
    enter: f32,
    line: f32,
    generating: f32,
    clock: f32,
) {
    if enter <= 0.0 {
        return;
    }
    let s = (r.w / 300.0).max(0.6);
    draw_rectangle(r.x, r.y, r.w, r.h, faded(SHADE, 0.55 * enter));
    // Corner ticks, the arcade frame.
    let tick = 18.0 * s;
    let t = 3.0 * s;
    for (cx, cy, dx, dy) in [
        (r.x, r.y, 1.0, 1.0),
        (r.right(), r.y, -1.0, 1.0),
        (r.x, r.bottom(), 1.0, -1.0),
        (r.right(), r.bottom(), -1.0, -1.0),
    ] {
        let colour = faded(ACCENT, enter);
        draw_line(cx, cy, cx + dx * tick, cy, t, colour);
        draw_line(cx, cy, cx, cy + dy * tick, t, colour);
    }
    if let Some(map) = map.filter(|m| m.line.len() >= 2 && line > 0.0) {
        draw_course(r, map, line * enter, clock, s);
    }
    if generating > 0.0 {
        spinner(r.center(), r.w * 0.12, clock, generating);
    }
}

/// The course scaled into `r`, north up, drawn as far as `map.reveal`, with
/// the start, the pen's tip while it draws, and the camera.
fn draw_course(r: Rect, map: &TrackMap, alpha: f32, clock: f32, s: f32) {
    let points = map.line;
    let (mut lo, mut hi) = (points[0], points[0]);
    for p in points {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    // The bounds of the whole lap, whatever is drawn yet, so it never
    // rescales as it grows.
    let pad = 18.0 * s;
    let span = (hi - lo).max_element().max(1.0);
    let scale = (r.w - pad * 2.0) / span;
    let offset = Vec2::new(
        r.x + pad + ((r.w - pad * 2.0) - (hi.x - lo.x) * scale) * 0.5,
        r.y + pad + ((r.h - pad * 2.0) - (hi.y - lo.y) * scale) * 0.5,
    );
    let to_screen = |p: Vec2| offset + (p - lo) * scale;
    let n = points.len();
    let (whole, part) = reveal_tip(n, map.reveal);
    let width = 3.0 * s;
    let colour = Color::new(0.85, 0.87, 0.92, 0.9 * alpha);
    let point = |i: usize| to_screen(points[i % n]);
    for i in 0..whole {
        let (a, b) = (point(i), point(i + 1));
        draw_line(a.x, a.y, b.x, b.y, width, colour);
        // A round joint, so the bends are not notched.
        draw_circle(b.x, b.y, width * 0.5, colour);
    }
    let tip = if whole < n {
        let (a, b) = (point(whole), point(whole + 1));
        let tip = a.lerp(b, part);
        draw_line(a.x, a.y, tip.x, tip.y, width, colour);
        Some(tip)
    } else {
        None
    };
    // The start line: a bar across the road.
    let start = point(0);
    let along = (point(1) - start).normalize_or_zero();
    let across = Vec2::new(-along.y, along.x) * 7.0 * s;
    draw_line(
        start.x - across.x,
        start.y - across.y,
        start.x + across.x,
        start.y + across.y,
        3.0 * s,
        faded(ACCENT, alpha),
    );
    if let Some(tip) = tip {
        draw_circle(tip.x, tip.y, 4.0 * s, faded(ACCENT, alpha));
    }
    // The camera, a ring pulsing round it.
    let me = to_screen(map.camera);
    let pulse = (clock * 1.6).fract();
    draw_circle_lines(
        me.x,
        me.y,
        (6.0 + pulse * 10.0) * s,
        1.5 * s,
        faded(ACCENT, (1.0 - pulse) * alpha),
    );
    draw_circle(me.x, me.y, 6.5 * s, Color::new(0.05, 0.05, 0.08, alpha));
    draw_circle(me.x, me.y, 5.0 * s, faded(WHITE, alpha));
}

/// A ring of dots chasing round, for a world being grown.
fn spinner(centre: Vec2, radius: f32, clock: f32, alpha: f32) {
    const DOTS: usize = 10;
    let lead = clock * 12.0;
    for i in 0..DOTS {
        let angle = i as f32 / DOTS as f32 * std::f32::consts::TAU;
        let p = centre + Vec2::new(angle.cos(), angle.sin()) * radius;
        let behind = (lead - i as f32).rem_euclid(DOTS as f32) / DOTS as f32;
        let a = (1.0 - behind) * alpha;
        draw_circle(
            p.x,
            p.y,
            radius * (0.1 + 0.06 * (1.0 - behind)),
            faded(ACCENT, a),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::select_layout;

    #[test]
    fn the_line_draws_from_the_start_round_to_it_again() {
        assert_eq!(reveal_tip(100, 0.0), (0, 0.0));
        assert_eq!(reveal_tip(100, 1.0), (100, 0.0));
        let (whole, part) = reveal_tip(100, 0.505);
        assert_eq!(whole, 50);
        assert!((part - 0.5).abs() < 1.0e-3);
        assert_eq!(reveal_tip(1, 0.5), (1, 0.0));
    }

    #[test]
    fn the_map_fits_beside_the_right_arrow_at_any_size() {
        for (w, h) in [
            (1280.0, 720.0),
            (800.0, 600.0),
            (2400.0, 1080.0),
            (800.0, 360.0),
            (1080.0, 2400.0),
        ] {
            for touch in [false, true] {
                let l = select_layout(w, h, touch);
                let r = map_rect(&l);
                assert!(r.x >= w * 0.4, "{w}x{h}: right half");
                assert!(r.right() <= l.right.x + 0.01, "{w}x{h}: clear of the arrow");
                assert!(r.y >= l.stage.y - 0.01 && r.bottom() <= l.stage.bottom() + 0.01);
                assert!(r.w > 40.0, "{w}x{h}: big enough to read");
            }
        }
    }
}
