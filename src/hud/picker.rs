//! Drawing the title screen's track picker: the header, nine tiles and the help under them.

use super::touch::snap_size;
use super::*;

/// How far a tile's track has got.
#[derive(Clone, Copy, PartialEq)]
pub enum TileStatus {
    Waiting,
    Building,
    Ready,
    Failed,
}

/// One tile, as the game sees it.
pub struct PickerTile<'a> {
    pub rect: Rect,
    pub seed: u64,
    pub thumbnail: Option<&'a Texture2D>,
    /// What the track has: its length, towns, civil works - a line each.
    pub lines: Vec<String>,
    pub best: Option<f32>,
    pub status: TileStatus,
    pub selected: bool,
}

/// The whole picker screen.
pub struct PickerView<'a> {
    pub header: Rect,
    pub footer: Rect,
    pub tiles: Vec<PickerTile<'a>>,
    /// The page's seeds, or the seed being typed.
    pub seeds: String,
    /// Whether a seed is being typed, for the caret.
    pub typing: bool,
    /// Said in the header when the tracks are not generated the default
    /// way, e.g. "GEN: TUNNELS AND CAVES".
    pub badge: Option<String>,
    /// The controls, a line each; empty on a touchscreen, whose buttons say it.
    pub help: Vec<String>,
    /// Seconds, for the spinners.
    pub time: f32,
}

const TILE_FACE: Color = Color::new(0.09, 0.10, 0.14, 1.0);
/// Where a picture will go, while it is being made.
const THUMB_BLANK: Color = Color::new(0.05, 0.06, 0.08, 1.0);
const THUMB_ASPECT: f32 = 4.0 / 3.0;
/// The height a tile's words take at the smallest font size: the seed and
/// up to five lines under it.
const WORDS_MIN_H: f32 = 16.0 * 8.0;

/// Where a tile's picture goes and where its text starts: the picture on
/// the left of a wide tile, on top of a tall one.
fn split(r: Rect) -> (Rect, Rect) {
    let pad = (r.h.min(r.w) * 0.05).clamp(4.0, 14.0);
    let inner = Rect::new(r.x + pad, r.y + pad, r.w - pad * 2.0, r.h - pad * 2.0);
    if inner.w / inner.h > 1.5 {
        let w = (inner.h * THUMB_ASPECT).min(inner.w * 0.55);
        let thumb = Rect::new(inner.x, inner.y, w, w / THUMB_ASPECT);
        let text = Rect::new(inner.x + w + pad, inner.y, inner.w - w - pad, inner.h);
        (thumb, text)
    } else {
        // Room for the words at the smallest size first; the picture gets
        // the rest.
        let h = (inner.w / THUMB_ASPECT)
            .min(inner.h - WORDS_MIN_H)
            .max(inner.h * 0.3);
        let w = h * THUMB_ASPECT;
        let thumb = Rect::new(inner.x + (inner.w - w) * 0.5, inner.y, w, h);
        let text = Rect::new(inner.x, inner.y + h + pad, inner.w, inner.h - h - pad);
        (thumb, text)
    }
}

pub fn draw_picker(view: &PickerView, fonts: &Fonts) {
    draw_header(view, fonts);

    // Faces, then every picture, then every word: a texture switch is a
    // draw call, and a handheld feels each one.
    for tile in &view.tiles {
        let r = tile.rect;
        draw_rectangle(r.x, r.y, r.w, r.h, TILE_FACE);
        let (thumb, _) = split(r);
        if tile.thumbnail.is_none() {
            draw_rectangle(thumb.x, thumb.y, thumb.w, thumb.h, THUMB_BLANK);
        }
    }
    for tile in &view.tiles {
        if let Some(texture) = tile.thumbnail {
            let (thumb, _) = split(tile.rect);
            draw_texture_ex(
                texture,
                thumb.x,
                thumb.y,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(thumb.w, thumb.h)),
                    ..Default::default()
                },
            );
        }
    }
    for tile in &view.tiles {
        draw_tile_words(tile, view.time, fonts);
    }

    let lines = view.help.len().max(1) as f32;
    let help_size = snap_size((view.footer.h / lines * 0.42).min(24.0));
    for (index, line) in view.help.iter().enumerate() {
        let y = view.footer.y + view.footer.h * (index as f32 + 0.7) / lines;
        let colour = if index == 0 { INK } else { DIM };
        centred_text(line, y, help_size, colour, fonts);
    }
}

/// The title and the page's seeds: side by side if they fit, else stacked.
fn draw_header(view: &PickerView, fonts: &Fonts) {
    let h = view.header;
    let margin = h.h * 0.3;
    let caret = if view.typing && (view.time * 2.0) as i64 % 2 == 0 {
        "_"
    } else {
        ""
    };
    let seeds = format!("{}{caret}", view.seeds);
    if let Some(badge) = &view.badge {
        // Small, over the seeds, in the corner: it never crowds the title.
        let size = snap_size((h.h * 0.22).min(24.0));
        let w = text_width(badge, size, fonts);
        let x = (h.right() - w - margin).max(h.x + margin);
        text(badge, x, h.y + h.h * 0.26, size, GOOD, fonts);
    }
    let title_size = snap_size((h.h * 0.55).min(84.0));
    let seeds_size = snap_size((h.h * 0.4).min(48.0));
    let title_w = text_width("BUGGY MADNESS", title_size, fonts);
    let seeds_w = text_width(&seeds, seeds_size, fonts);
    if title_w + seeds_w + margin * 3.0 <= h.w {
        let y = h.y + h.h * 0.68;
        text("BUGGY MADNESS", h.x + margin, y, title_size, ACCENT, fonts);
        text(
            &seeds,
            h.right() - seeds_w - margin,
            y,
            seeds_size,
            INK,
            fonts,
        );
        return;
    }
    // Too narrow - a phone held upright: shrink each to the width, one
    // over the other.
    let fit = |size: f32, width: f32| snap_size(size * ((h.w - margin * 2.0) / width).min(1.0));
    let title_size = fit(title_size, title_w);
    let seeds_size = fit(seeds_size * 0.8, seeds_w);
    centred_text("BUGGY MADNESS", h.y + h.h * 0.48, title_size, ACCENT, fonts);
    centred_text(&seeds, h.y + h.h * 0.88, seeds_size, INK, fonts);
}

/// A tile's text, spinner and selection frame.
fn draw_tile_words(tile: &PickerTile, time: f32, fonts: &Fonts) {
    let r = tile.rect;
    let (thumb, words) = split(r);
    match tile.status {
        TileStatus::Waiting | TileStatus::Building => {
            spinner(thumb.center(), thumb.h * 0.18, time, tile.status);
        }
        TileStatus::Failed => {
            let size = snap_size(thumb.h * 0.15);
            let w = text_width("FAILED", size, fonts);
            let c = thumb.center();
            text("FAILED", c.x - w * 0.5, c.y, size, DIM, fonts);
        }
        TileStatus::Ready => {}
    }

    // Seed headline, the lines, then the record: fitted to the room left.
    let rows = tile.lines.len() as f32 + 2.6;
    let body = snap_size((words.h / rows / 1.2).min(words.w / 12.0).min(28.0));
    let head = snap_size((body * 1.5).min(54.0));
    let mut y = words.y + head;
    let colour = if tile.selected { ACCENT } else { INK };
    text(&format!("#{}", tile.seed), words.x, y, head, colour, fonts);
    y += head * 0.25;
    for line in &tile.lines {
        y += body * 1.2;
        text(line, words.x, y, body, DIM, fonts);
    }
    if let Some(best) = tile.best {
        y += body * 1.2;
        text(
            &format!("best {}", format_time(best)),
            words.x,
            y,
            body,
            GOOD,
            fonts,
        );
    } else if tile.status == TileStatus::Building {
        y += body * 1.2;
        text("generating", words.x, y, body, DIM, fonts);
    }

    if tile.selected {
        let t = (r.h.min(r.w) * 0.025).clamp(3.0, 8.0);
        draw_rectangle_lines(r.x - t * 0.5, r.y - t * 0.5, r.w + t, r.h + t, t, ACCENT);
    }
}

/// A ring of dots chasing round while a track grows; still and dim while
/// it waits its turn.
fn spinner(centre: Vec2, radius: f32, time: f32, status: TileStatus) {
    const DOTS: usize = 8;
    let lead = (time * 10.0) as usize % DOTS;
    for i in 0..DOTS {
        let angle = i as f32 / DOTS as f32 * std::f32::consts::TAU;
        let p = centre + Vec2::new(angle.cos(), angle.sin()) * radius;
        let alpha = match status {
            TileStatus::Building => 1.0 - ((i + DOTS - lead) % DOTS) as f32 / DOTS as f32,
            _ => 0.25,
        };
        draw_circle(
            p.x,
            p.y,
            radius * 0.16,
            Color::new(ACCENT.r, ACCENT.g, ACCENT.b, alpha),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_sits_inside_its_tile_beside_or_above_the_words() {
        for r in [
            Rect::new(10.0, 10.0, 400.0, 140.0),
            Rect::new(10.0, 10.0, 330.0, 500.0),
        ] {
            let (thumb, words) = split(r);
            assert!(thumb.x >= r.x && thumb.right() <= r.right());
            assert!(thumb.y >= r.y && thumb.bottom() <= r.bottom());
            assert!((thumb.w / thumb.h - THUMB_ASPECT).abs() < 0.01);
            assert!(words.intersect(thumb).is_none());
            assert!(words.right() <= r.right() + 0.01 && words.bottom() <= r.bottom() + 0.01);
        }
    }
}
