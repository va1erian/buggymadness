//! Where the car and time screens put things on a window of any shape: header, the car's band, the words, the arrows.

use macroquad::prelude::*;

use crate::input::ui_scale;

/// The car and time screens' regions, top to bottom: the header, the band
/// the car stands in (with an arrow at either side of it), the words about
/// the choice, and the footer - the help line, or the touch buttons.
#[derive(Clone, Copy, Debug)]
pub struct SelectLayout {
    pub header: Rect,
    pub stage: Rect,
    pub info: Rect,
    pub footer: Rect,
    /// The arrows, which are also what a thumb taps.
    pub left: Rect,
    pub right: Rect,
    /// Text scale: `1` on a 720-line window, less on a narrow one.
    pub scale: f32,
    /// The touch buttons' scale - see [`ui_scale`].
    pub touch_scale: f32,
}

/// The layout for a `width` by `height` window, with room for the touch
/// buttons along the bottom if `touch`.
pub fn select_layout(width: f32, height: f32, touch: bool) -> SelectLayout {
    let scale = (height / 720.0).min(width / 1000.0).clamp(0.5, 2.5);
    let u = ui_scale(height);
    let header_h = 80.0 * scale;
    let footer_h = if touch { 92.0 * u } else { 46.0 * scale };
    // Room for the words, never more than half the window.
    let info_h = (200.0 * scale).min((height - header_h - footer_h) * 0.5);
    let info = Rect::new(0.0, height - footer_h - info_h, width, info_h);
    let stage = Rect::new(0.0, header_h, width, (info.y - header_h).max(1.0));
    let arrow_w = (width * 0.1)
        .clamp(60.0 * scale, 200.0 * scale)
        .max(70.0 * u);
    SelectLayout {
        header: Rect::new(0.0, 0.0, width, header_h),
        stage,
        info,
        footer: Rect::new(0.0, height - footer_h, width, footer_h),
        left: Rect::new(0.0, stage.y, arrow_w, stage.h),
        right: Rect::new(width - arrow_w, stage.y, arrow_w, stage.h),
        scale,
        touch_scale: u,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_region_fits_the_window_in_order() {
        for (w, h) in [
            (1280.0, 720.0),
            (960.0, 720.0),
            (2400.0, 1080.0),
            (800.0, 360.0),
            (1080.0, 2400.0),
            (1350.0, 1800.0),
        ] {
            for touch in [false, true] {
                let l = select_layout(w, h, touch);
                for r in [l.header, l.stage, l.info, l.footer, l.left, l.right] {
                    assert!(r.x >= 0.0 && r.y >= 0.0, "{w}x{h}");
                    assert!(r.right() <= w + 0.01 && r.bottom() <= h + 0.01, "{w}x{h}");
                }
                assert!(l.header.bottom() <= l.stage.y + 0.01);
                assert!(l.stage.bottom() <= l.info.y + 0.01);
                assert!(l.info.bottom() <= l.footer.y + 0.01);
                assert!(l.stage.h > h * 0.2, "the car has room at {w}x{h}");
                assert!(l.left.intersect(l.right).is_none());
            }
        }
    }
}
