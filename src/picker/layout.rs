//! Where the picker's header, its nine tiles and its footer sit on a screen of a given size.
//!
//! A pure function of the screen, shared by the drawing and the touch
//! hit-testing, so the two always agree on where a tile is.

use macroquad::math::Rect;

use super::{COLUMNS, TILES};
use crate::input::ui_scale;

/// The picker screen, carved up.
pub(crate) struct Layout {
    /// The title and the page's seeds.
    pub(crate) header: Rect,
    /// The tiles, row by row.
    pub(crate) tiles: [Rect; TILES],
    /// What is left below the grid: the help text, or the touch buttons.
    pub(crate) footer: Rect,
}

/// The touch footer's height, in 720-line pixels: an action row over a
/// keypad row, and the gaps round them.
pub(crate) const TOUCH_FOOTER: f32 = 190.0;

/// The layout for a `width` by `height` screen; `touch` leaves room for the
/// on-screen buttons.
pub(crate) fn layout(width: f32, height: f32, touch: bool) -> Layout {
    let u = ui_scale(height);
    let header_h = (height * 0.12).max(60.0 * u.min(1.5));
    let footer_h = if touch {
        TOUCH_FOOTER * u
    } else {
        (height * 0.1).max(56.0)
    };
    let margin = (width.min(height) * 0.02).max(6.0);
    let gap = margin;
    let grid = Rect::new(
        margin,
        header_h,
        width - margin * 2.0,
        (height - header_h - footer_h - gap).max(30.0),
    );
    let rows = TILES / COLUMNS;
    let tile_w = (grid.w - gap * (COLUMNS - 1) as f32) / COLUMNS as f32;
    let tile_h = (grid.h - gap * (rows - 1) as f32) / rows as f32;
    let tiles = std::array::from_fn(|i| {
        let (column, row) = ((i % COLUMNS) as f32, (i / COLUMNS) as f32);
        Rect::new(
            grid.x + column * (tile_w + gap),
            grid.y + row * (tile_h + gap),
            tile_w,
            tile_h,
        )
    });
    Layout {
        header: Rect::new(0.0, 0.0, width, header_h),
        tiles,
        footer: Rect::new(0.0, height - footer_h, width, footer_h),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_fit_between_header_and_footer_without_overlap() {
        for (w, h) in [
            (1280.0, 720.0),
            (1920.0, 1080.0),
            (1080.0, 2400.0),
            (720.0, 1280.0),
            (2400.0, 1080.0),
        ] {
            for touch in [false, true] {
                let l = layout(w, h, touch);
                for (i, a) in l.tiles.iter().enumerate() {
                    assert!(a.x >= 0.0 && a.right() <= w, "{w}x{h}: off the side");
                    assert!(a.y >= l.header.bottom() - 0.01, "{w}x{h}: under the header");
                    assert!(a.bottom() <= l.footer.y + 0.01, "{w}x{h}: into the footer");
                    assert!(a.w > 100.0 && a.h > 60.0, "{w}x{h}: tile too small");
                    for b in &l.tiles[i + 1..] {
                        assert!(a.intersect(*b).is_none(), "{w}x{h}: tiles overlap");
                    }
                }
            }
        }
    }
}
