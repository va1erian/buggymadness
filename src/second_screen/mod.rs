//! The second screen: where the bird's-eye view of the race goes on a handheld with two displays.
//!
//! The game draws its sky view into a small offscreen target and hands the
//! pixels to a sink - on Android, the surface of a `Presentation` on the
//! other display (see `android/java/MainActivity.java`). On other platforms
//! there is no second display, so nothing is drawn unless `SKY_PREVIEW=1`
//! asks for the view as an inset, for looking at it on a desktop.

use macroquad::prelude::*;

#[cfg(target_os = "android")]
mod android;
mod sink;

/// Longest side, in pixels, the sky view is rendered at. The display scales it
/// up; it is small because the pass is a second run over the visible world.
const LONG_SIDE: f32 = 320.0;
/// The sky view is redrawn every this many frames.
const EVERY: u32 = 4;
/// Metres above the car the view looks down from.
const HEIGHT: f32 = 150.0;
/// Vertical field of view of the sky camera, radians.
const FOV: f32 = 0.9;
/// Size of the desktop preview, standing in for the bottom display.
const PREVIEW_SIZE: (f32, f32) = (640.0, 480.0);

/// Whether the live sky view is drawn at all. Off: it costs a hitch every
/// few frames on the Duo (see `docs/performance.md`) and is to be replaced by a
/// cheap prerendered map.
const ENABLED: bool = false;

/// Whether the desktop preview inset was asked for.
fn preview() -> bool {
    !cfg!(target_os = "android") && std::env::var("SKY_PREVIEW").is_ok_and(|v| v != "0")
}

/// What the second screen needs from the game each frame.
#[derive(Default)]
pub struct SkyView {
    frames: u32,
}

impl SkyView {
    /// The size to render this frame at, or `None` if there is no screen to
    /// show it on or this frame is skipped.
    pub fn wanted(&mut self) -> Option<(u32, u32)> {
        if !ENABLED {
            return None;
        }
        if preview() {
            // An inset has to be redrawn every frame to stay on screen.
            return Some(target_size(PREVIEW_SIZE.0, PREVIEW_SIZE.1));
        }
        let (w, h) = sink::display_size()?;
        self.frames = self.frames.wrapping_add(1);
        if !self.frames.is_multiple_of(EVERY) {
            return None;
        }
        Some(target_size(w, h))
    }

    /// The camera that looks straight down at `car`, with `heading` (a
    /// horizontal direction) at the top of the screen.
    pub fn camera(car: Vec3, heading: Vec3, size: (u32, u32), far: f32) -> Camera3D {
        let up = Vec3::new(heading.x, 0.0, heading.z).normalize_or(Vec3::NEG_Z);
        Camera3D {
            position: car + Vec3::Y * HEIGHT,
            target: car,
            up,
            fovy: FOV,
            aspect: Some(size.0 as f32 / size.1 as f32),
            z_near: 1.0,
            z_far: far,
            ..Default::default()
        }
    }

    /// Sends a finished frame to the second screen, or insets it on the
    /// desktop preview.
    pub fn present(&self, target: &RenderTarget) {
        if preview() {
            let (w, h) = (screen_width() * 0.3, screen_width() * 0.3 * 0.75);
            let (x, y) = (screen_width() - w - 12.0, screen_height() - h - 12.0);
            draw_texture_ex(
                &target.texture,
                x,
                y,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(w, h)),
                    flip_y: true,
                    ..Default::default()
                },
            );
            draw_rectangle_lines(x, y, w, h, 2.0, WHITE);
        } else {
            let image = target.texture.get_texture_data();
            sink::submit(image.width as u32, image.height as u32, &image.bytes);
        }
    }
}

/// The render size for a display of `w` by `h` pixels: its aspect, with the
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
    fn camera_looks_down_with_heading_up() {
        let c = SkyView::camera(Vec3::ZERO, Vec3::new(1.0, 0.3, 0.0), (400, 300), 2000.0);
        assert_eq!(c.target, Vec3::ZERO);
        assert_eq!(c.position.y, HEIGHT);
        assert_eq!(c.up, Vec3::X);
    }
}
