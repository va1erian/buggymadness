//! The car and time screens' drawn shapes: shaded bands, arrows, the sun and the moon, the sky's arc.

use std::f32::consts::{PI, TAU};

use macroquad::models::{Mesh, Vertex};
use macroquad::prelude::*;

/// A sun up from about this hour to about this one - `gfx::daylight`'s,
/// near enough for an icon.
const SUNRISE: f32 = 5.0;
const SUNSET: f32 = 19.0;

const SUN: Color = Color::new(1.0, 0.80, 0.30, 1.0);
const MOON: Color = Color::new(0.86, 0.90, 1.0, 1.0);

/// `colour` with its alpha scaled by `alpha`.
pub(super) fn faded(colour: Color, alpha: f32) -> Color {
    Color::new(
        colour.r,
        colour.g,
        colour.b,
        colour.a * alpha.clamp(0.0, 1.0),
    )
}

/// A rectangle shaded from `top` to `bottom`, in one draw.
pub(super) fn gradient(r: Rect, top: Color, bottom: Color) {
    let vertex = |x: f32, y: f32, c: Color| Vertex::new(x, y, 0.0, 0.0, 0.0, c);
    draw_mesh(&Mesh {
        vertices: vec![
            vertex(r.x, r.y, top),
            vertex(r.right(), r.y, top),
            vertex(r.right(), r.bottom(), bottom),
            vertex(r.x, r.bottom(), bottom),
        ],
        indices: vec![0, 1, 2, 0, 2, 3],
        texture: None,
    });
}

/// An arrowhead at `centre`, `size` tall, pointing left (`-1`) or right
/// (`1`): a bold chevron, as two thick strokes.
pub(super) fn chevron(centre: Vec2, size: f32, direction: f32, colour: Color) {
    let half = size * 0.5;
    let tip = centre + Vec2::new(direction * half * 0.5, 0.0);
    let back = centre - Vec2::new(direction * half * 0.5, 0.0);
    let thickness = size * 0.16;
    for y in [-half, half] {
        draw_line(back.x, back.y + y, tip.x, tip.y, thickness, colour);
    }
    // A round joint where the strokes meet, so the tip is not notched.
    draw_circle(tip.x, tip.y, thickness * 0.5, colour);
}

/// Whether the sun is up at `hour`, as far as an icon cares.
pub(super) fn sun_up(hour: f32) -> bool {
    (SUNRISE..SUNSET).contains(&hour.rem_euclid(24.0))
}

/// A sun: a disc and its rays.
pub(super) fn sun(centre: Vec2, radius: f32, alpha: f32) {
    let colour = faded(SUN, alpha);
    draw_circle(centre.x, centre.y, radius * 0.55, colour);
    for i in 0..8 {
        let a = i as f32 / 8.0 * TAU;
        let d = Vec2::new(a.cos(), a.sin());
        let (from, to) = (centre + d * radius * 0.75, centre + d * radius);
        draw_line(from.x, from.y, to.x, to.y, radius * 0.14, colour);
    }
}

/// The moon - always full in this game's sky - with a mark or two on it.
pub(super) fn moon(centre: Vec2, radius: f32, alpha: f32) {
    draw_circle(centre.x, centre.y, radius * 0.7, faded(MOON, alpha));
    let mark = faded(Color::new(0.62, 0.68, 0.80, 1.0), alpha);
    draw_circle(
        centre.x - radius * 0.22,
        centre.y - radius * 0.12,
        radius * 0.18,
        mark,
    );
    draw_circle(
        centre.x + radius * 0.2,
        centre.y + radius * 0.22,
        radius * 0.12,
        mark,
    );
}

/// The sun by day or the moon by night, for `hour`.
pub(super) fn sky_icon(hour: f32, centre: Vec2, radius: f32, alpha: f32) {
    if sun_up(hour) {
        sun(centre, radius, alpha);
    } else {
        moon(centre, radius, alpha);
    }
}

/// How far across the sky the sun (or by night the moon) has got at
/// `hour`: `0` rising on the left, `1` setting on the right.
pub(super) fn arc_fraction(hour: f32) -> f32 {
    let hour = hour.rem_euclid(24.0);
    if sun_up(hour) {
        (hour - SUNRISE) / (SUNSET - SUNRISE)
    } else {
        (hour - SUNSET).rem_euclid(24.0) / (24.0 - SUNSET + SUNRISE)
    }
}

/// The sky's half circle over a horizon line, `radius` wide round
/// `centre`, with the sun or the moon where it stands at `hour`.
pub(super) fn sky_arc(centre: Vec2, radius: f32, hour: f32, colour: Color) {
    const SEGMENTS: usize = 40;
    let thickness = (radius * 0.018).max(1.5);
    let point = |t: f32| {
        let a = PI * (1.0 - t);
        centre + Vec2::new(a.cos(), -a.sin()) * radius
    };
    for i in 0..SEGMENTS {
        let (a, b) = (
            point(i as f32 / SEGMENTS as f32),
            point((i + 1) as f32 / SEGMENTS as f32),
        );
        // Dashed: every other segment.
        if i % 2 == 0 {
            draw_line(a.x, a.y, b.x, b.y, thickness, colour);
        }
    }
    let ends = radius * 1.15;
    draw_line(
        centre.x - ends,
        centre.y,
        centre.x + ends,
        centre.y,
        thickness,
        colour,
    );
    sky_icon(hour, point(arc_fraction(hour)), radius * 0.2, 1.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_and_moon_cross_the_arc_left_to_right() {
        assert!(sun_up(12.0) && !sun_up(23.0) && !sun_up(3.0));
        assert!((arc_fraction(12.0) - 0.5).abs() < 1.0e-4);
        assert!(arc_fraction(6.0) < arc_fraction(15.0));
        assert!(arc_fraction(20.0) < arc_fraction(23.0));
        assert!(arc_fraction(23.0) < arc_fraction(3.0));
        for step in 0..240 {
            let t = arc_fraction(step as f32 * 0.1);
            assert!((0.0..=1.0).contains(&t));
        }
    }
}
