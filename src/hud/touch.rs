//! Drawing the touch controls: the driving pad and the screens' buttons.

use super::menus::FONT_SIZES;
use super::*;
use crate::input::{RaceLayout, TouchButton};
use macroquad::math::Circle;

const FACE: Color = Color::new(0.05, 0.06, 0.09, 0.45);
const FACE_LIT: Color = Color::new(1.0, 0.82, 0.20, 0.45);
const EDGE: Color = Color::new(1.0, 1.0, 1.0, 0.45);

/// The largest size [`warm_font`] rasterised that is no bigger than `size`,
/// so a label scaled to the screen does not stall a frame building glyphs.
pub(super) fn snap_size(size: f32) -> f32 {
    FONT_SIZES
        .iter()
        .map(|&s| s as f32)
        .rfind(|&s| s <= size)
        .unwrap_or(FONT_SIZES[0] as f32)
}

fn label_at(label: &str, centre: Vec2, size: f32, colour: Color, fonts: &Fonts) {
    let size = snap_size(size);
    let w = text_width(label, size, fonts);
    text(
        label,
        centre.x - w * 0.5,
        centre.y + size * 0.35,
        size,
        colour,
        fonts,
    );
}

/// The screen's touch buttons, as laid out by the game.
pub fn draw_touch_buttons(buttons: &[TouchButton], fonts: &Fonts) {
    for button in buttons {
        let r = button.rect;
        let (face, ink) = if button.primary {
            (
                Color::new(ACCENT.r, ACCENT.g, ACCENT.b, 0.9),
                Color::new(0.05, 0.06, 0.09, 1.0),
            )
        } else {
            (Color::new(0.05, 0.06, 0.09, 0.7), INK)
        };
        draw_rectangle(r.x, r.y, r.w, r.h, face);
        draw_rectangle_lines(r.x, r.y, r.w, r.h, 3.0, EDGE);
        // As big as the button's height suits, shrunk to fit a long label.
        let wanted = r.h * 0.4;
        let wide = text_width(&button.label, snap_size(wanted), fonts);
        let size = wanted * (r.w * 0.85 / wide.max(1.0)).min(1.0);
        label_at(&button.label, r.center(), size, ink, fonts);
    }
}

/// What the driving pad needs besides its layout.
pub struct DrivePad<'a> {
    pub layout: &'a RaceLayout,
    /// The stick's origin and the thumb, while one is on it.
    pub stick: Option<(Vec2, Vec2)>,
    /// Whether gas, brake, boost and drift are held, in that order.
    pub held: [bool; 4],
}

/// The on-screen driving pad: the steering stick and the four pedals.
pub fn draw_drive_pad(pad: &DrivePad, fonts: &Fonts) {
    let layout = pad.layout;
    let pedals: [(&Circle, &str); 4] = [
        (&layout.gas, "GAS"),
        (&layout.brake, "BRAKE"),
        (&layout.boost, "BOOST"),
        (&layout.drift, "DRIFT"),
    ];
    for ((circle, label), held) in pedals.into_iter().zip(pad.held) {
        let face = if held { FACE_LIT } else { FACE };
        draw_circle(circle.x, circle.y, circle.r, face);
        draw_circle_lines(circle.x, circle.y, circle.r, 3.0, EDGE);
        label_at(label, circle.point(), circle.r * 0.4, INK, fonts);
    }

    let radius = layout.stick_radius;
    let (origin, thumb) = pad.stick.unwrap_or((layout.stick_rest, layout.stick_rest));
    let offset = (thumb - origin).clamp_length_max(radius);
    // Steering only reads the sideways travel, so the knob only moves that way.
    let knob = origin + Vec2::new(offset.x, 0.0);
    draw_circle(origin.x, origin.y, radius, FACE);
    draw_circle_lines(origin.x, origin.y, radius, 3.0, EDGE);
    draw_circle(
        knob.x,
        knob.y,
        radius * 0.45,
        Color::new(1.0, 1.0, 1.0, 0.35),
    );
    if pad.stick.is_none() {
        label_at(
            "STEER",
            origin + Vec2::new(0.0, radius + 28.0),
            24.0,
            DIM,
            fonts,
        );
    }
}
