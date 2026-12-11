//! The second screen: where a course map of the race goes on a handheld with two displays.
//!
//! Once per race the whole circuit is drawn on the CPU into a small still
//! image - relief, water, roads, towns, the lap (see [`CourseMap`]). Each
//! frame after that only the cars are laid over it, and the result is handed
//! to a sink - on Android, the surface of a `Presentation` on the other
//! display (see `android/java/MainActivity.java`) - when something moved.
//! There is no GPU work and no readback. On other platforms there is no second
//! display, so nothing is drawn unless `SKY_PREVIEW=1` asks for the map as an
//! inset, for looking at it on a desktop.

use macroquad::prelude::*;

#[cfg(target_os = "android")]
mod android;
mod basemap;
mod coursemap;
mod frame;
#[cfg(any(target_os = "android", test))]
mod rows;
mod sink;

use coursemap::CourseMap;
pub use coursemap::Markers;

/// Longest side, in pixels, the map is drawn at. The display scales it up.
const LONG_SIDE: f32 = 320.0;
/// The map is posted at most this often, in seconds, however fast the cars move.
const MIN_GAP: f64 = 1.0 / 20.0;
/// Size of the desktop preview's stand-in display, as a share of the window's width.
const PREVIEW_WIDTH: f32 = 0.3;
/// The desktop preview's stand-in display, in pixels.
const PREVIEW_DISPLAY: (f32, f32) = (640.0, 480.0);

/// Whether the desktop preview inset was asked for.
fn preview() -> bool {
    static PREVIEW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PREVIEW.get_or_init(|| {
        !cfg!(target_os = "android") && std::env::var("SKY_PREVIEW").is_ok_and(|v| v != "0")
    })
}

/// What the second screen needs from the game.
#[derive(Default)]
pub struct SecondScreen {
    map: Option<CourseMap>,
    /// When the map was last posted, in seconds of game time.
    posted: f64,
    /// The inset's texture, on the desktop.
    texture: Option<Texture2D>,
    /// A change not yet posted, held back by [`MIN_GAP`].
    dirty: bool,
    /// The sink's window the map was last posted to: a new one starts blank.
    window: u32,
    /// Which still picture [`Self::show_still`] last showed, by its caller's id.
    still: Option<u64>,
}

/// A still map of the lap `lap`, `w` by `h` RGBA pixels, top row first - the
/// course map's backdrop with no markers, for a thumbnail, with the stretches
/// `over` the lap drawn on top where it passes over itself. `None` for an
/// empty lap.
pub(crate) fn still_map(
    w: u32,
    h: u32,
    lap: &[Vec2],
    over: &[Vec<Vec2>],
    roads: &[Vec<Vec2>],
    buildings: &[Vec2],
    height: &dyn Fn(Vec2) -> f32,
) -> Option<Vec<u8>> {
    CourseMap::build(w, h, lap, over, roads, buildings, height).map(|m| m.image().to_vec())
}

impl SecondScreen {
    /// Forgets the map: a new race has a new circuit.
    pub fn reset(&mut self) {
        self.map = None;
        self.texture = None;
        self.still = None;
    }

    /// Shows a still `w` by `h` RGBA picture instead of the course map - the
    /// title screen's selected track. `id` names the picture: it is posted
    /// only when that changes, or the sink has a new window.
    pub fn show_still(&mut self, id: u64, w: u32, h: u32, rgba: &[u8]) {
        if self.wanted().is_none() {
            return;
        }
        self.map = None;
        let window = sink::generation();
        let fresh = self.still != Some(id) || window != self.window;
        self.window = window;
        if preview() {
            if fresh || self.texture.is_none() {
                let t = Texture2D::from_rgba8(w as u16, h as u16, rgba);
                t.set_filter(FilterMode::Linear);
                self.texture = Some(t);
            }
            self.still = Some(id);
            if let Some(texture) = &self.texture {
                draw_inset(texture, w, h);
            }
        } else if fresh {
            self.still = Some(id);
            sink::submit(w, h, rgba);
        }
    }

    /// The size to draw the map at, or `None` if there is no screen to show it on.
    pub fn wanted(&self) -> Option<(u32, u32)> {
        if preview() {
            return Some(target_size(PREVIEW_DISPLAY.0, PREVIEW_DISPLAY.1));
        }
        let (w, h) = sink::display_size()?;
        Some(target_size(w, h))
    }

    /// Whether the map exists at `size`.
    pub fn has_map(&self, size: (u32, u32)) -> bool {
        self.map.as_ref().is_some_and(|m| m.size() == size)
    }

    /// Draws the map of the lap `lap`, `size` pixels across.
    pub fn build(
        &mut self,
        size: (u32, u32),
        lap: &[Vec2],
        over: &[Vec<Vec2>],
        roads: &[Vec<Vec2>],
        buildings: &[Vec2],
        height: &dyn Fn(Vec2) -> f32,
    ) {
        self.map = CourseMap::build(size.0, size.1, lap, over, roads, buildings, height);
        self.texture = None;
        self.dirty = true;
    }

    /// Shows the map with `markers` on it: posts it to the second screen if
    /// anything moved since the last post, or insets it on the desktop preview.
    pub fn show(&mut self, markers: &Markers) {
        let Some(map) = self.map.as_mut() else {
            return;
        };
        self.dirty |= map.compose(markers);
        let window = sink::generation();
        if window != self.window {
            self.window = window;
            self.dirty = true;
        }
        let (w, h) = map.size();
        if preview() {
            let texture = self.texture.get_or_insert_with(|| {
                let t = Texture2D::from_rgba8(w as u16, h as u16, map.image());
                t.set_filter(FilterMode::Linear);
                t
            });
            if std::mem::take(&mut self.dirty) {
                texture.update(&Image {
                    bytes: map.image().to_vec(),
                    width: w as u16,
                    height: h as u16,
                });
            }
            draw_inset(texture, w, h);
        } else if self.dirty && get_time() - self.posted >= MIN_GAP {
            self.dirty = false;
            self.posted = get_time();
            sink::submit(w, h, map.image());
        }
    }
}

/// The desktop preview's inset: `texture`, `w` by `h`, bottom-right of the window.
fn draw_inset(texture: &Texture2D, w: u32, h: u32) {
    let (dw, dh) = (
        screen_width() * PREVIEW_WIDTH,
        screen_width() * PREVIEW_WIDTH * h as f32 / w as f32,
    );
    let (x, y) = (screen_width() - dw - 12.0, screen_height() - dh - 12.0);
    draw_texture_ex(
        texture,
        x,
        y,
        WHITE,
        DrawTextureParams {
            dest_size: Some(vec2(dw, dh)),
            ..Default::default()
        },
    );
    draw_rectangle_lines(x, y, dw, dh, 2.0, WHITE);
}

/// The map size for a display of `w` by `h` pixels: its aspect, with the
/// long side at most [`LONG_SIDE`].
fn target_size(w: f32, h: f32) -> (u32, u32) {
    let scale = (LONG_SIDE / w.max(h)).min(1.0);
    (((w * scale) as u32).max(1), ((h * scale) as u32).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_keeps_aspect_and_caps_the_long_side() {
        assert_eq!(target_size(1280.0, 960.0), (320, 240));
        assert_eq!(target_size(160.0, 120.0), (160, 120));
        assert_eq!(target_size(960.0, 1280.0), (240, 320));
    }

    #[test]
    fn a_degenerate_display_still_gets_a_pixel() {
        assert_eq!(target_size(1.0, 1.0), (1, 1));
        assert_eq!(target_size(0.0, 0.0), (1, 1));
        assert_eq!(target_size(5000.0, 1.0), (320, 1));
    }
}
