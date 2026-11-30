//! The map's pixel frame: how world metres land on the second screen's pixels, and a tiny RGBA canvas.

use macroquad::prelude::*;

/// Maps world ground positions (x, z) to pixels of a `w` by `h` image, north
/// (-z) up, the whole of a bounding box fitted with padding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub w: u32,
    pub h: u32,
    /// World position of the image's top-left corner.
    pub origin: Vec2,
    /// Pixels per metre.
    pub scale: f32,
}

impl Frame {
    /// The frame that fits every point of `line` into a `w` by `h` image with
    /// `pad` pixels spare on each side, centred. `None` for an empty line.
    pub fn fit(line: &[Vec2], w: u32, h: u32, pad: f32) -> Option<Frame> {
        let first = *line.first()?;
        let (lo, hi) = line
            .iter()
            .fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        let span = (hi - lo).max(Vec2::splat(1.0));
        let room = Vec2::new(w as f32 - pad * 2.0, h as f32 - pad * 2.0).max(Vec2::ONE);
        let scale = (room.x / span.x).min(room.y / span.y);
        let centre = (lo + hi) * 0.5;
        let origin = centre - Vec2::new(w as f32, h as f32) * 0.5 / scale;
        Some(Frame {
            w,
            h,
            origin,
            scale,
        })
    }

    /// The pixel (fractional) a world position falls on.
    pub fn to_pixel(self, p: Vec2) -> Vec2 {
        (p - self.origin) * self.scale
    }

    /// The world position at the centre of pixel (`x`, `y`).
    pub fn to_world(self, x: u32, y: u32) -> Vec2 {
        self.origin + Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / self.scale
    }
}

/// An RGBA image, top row first, with a few drawing primitives.
#[derive(Clone)]
pub struct Canvas {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Canvas {
        Canvas {
            w,
            h,
            rgba: vec![255; (w * h * 4) as usize],
        }
    }

    pub fn set(&mut self, x: i32, y: i32, rgb: [u8; 3]) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        self.rgba[i..i + 3].copy_from_slice(&rgb);
    }

    #[cfg(test)]
    pub fn get(&self, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * self.w + x) * 4) as usize;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]]
    }

    /// A filled disc of `radius` pixels centred on `c`.
    pub fn disc(&mut self, c: Vec2, radius: f32, rgb: [u8; 3]) {
        let r = radius.ceil() as i32;
        let (cx, cy) = (c.x.round() as i32, c.y.round() as i32);
        for dy in -r..=r {
            for dx in -r..=r {
                if (dx * dx + dy * dy) as f32 <= radius * radius + 0.25 {
                    self.set(cx + dx, cy + dy, rgb);
                }
            }
        }
    }

    /// A line of the given pixel `width` between two pixel positions.
    pub fn line(&mut self, a: Vec2, b: Vec2, width: f32, rgb: [u8; 3]) {
        let steps = a.distance(b).ceil().max(1.0) as usize;
        for k in 0..=steps {
            self.disc(a.lerp(b, k as f32 / steps as f32), width * 0.5, rgb);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_centres_and_pads_the_whole_line() {
        let line = [Vec2::new(-100.0, 0.0), Vec2::new(100.0, 50.0)];
        let f = Frame::fit(&line, 320, 240, 16.0).unwrap();
        // Width-limited: 200 m into 288 px.
        assert!((f.scale - 1.44).abs() < 1e-4);
        let (a, b) = (f.to_pixel(line[0]), f.to_pixel(line[1]));
        assert!((a.x - 16.0).abs() < 1e-3 && (b.x - 304.0).abs() < 1e-3);
        // Centred vertically, north (smaller z) above south.
        assert!(a.y < b.y);
        assert!(((a.y + b.y) * 0.5 - 120.0).abs() < 1e-3);
    }

    #[test]
    fn world_and_pixel_round_trip() {
        let line = [Vec2::new(5.0, -40.0), Vec2::new(65.0, 90.0)];
        let f = Frame::fit(&line, 160, 120, 8.0).unwrap();
        let p = f.to_world(30, 70);
        let q = f.to_pixel(p);
        assert!((q.x - 30.5).abs() < 1e-3 && (q.y - 70.5).abs() < 1e-3);
    }

    #[test]
    fn empty_line_has_no_frame() {
        assert!(Frame::fit(&[], 10, 10, 1.0).is_none());
    }

    #[test]
    fn canvas_clips_and_draws() {
        let mut c = Canvas::new(8, 8);
        c.set(-1, 3, [0, 0, 0]);
        c.disc(Vec2::new(4.0, 4.0), 1.5, [1, 2, 3]);
        assert_eq!(c.get(4, 4), [1, 2, 3]);
        assert_eq!(c.get(0, 0), [255, 255, 255]);
        c.line(Vec2::new(0.0, 7.0), Vec2::new(7.0, 7.0), 1.0, [9, 9, 9]);
        assert_eq!(c.get(3, 7), [9, 9, 9]);
    }
}

#[cfg(test)]
mod fit_edges {
    use super::*;

    #[test]
    fn one_point_still_gives_a_usable_frame() {
        let frame = Frame::fit(&[Vec2::new(5.0, 5.0)], 100, 80, 4.0).unwrap();
        assert!(frame.scale.is_finite() && frame.scale > 0.0);
        let at = frame.to_pixel(Vec2::new(5.0, 5.0));
        assert!((at - Vec2::new(50.0, 40.0)).length() < 0.01, "{at:?}");
    }

    #[test]
    fn padding_larger_than_the_image_does_not_collapse_the_scale() {
        let line = [Vec2::new(0.0, 0.0), Vec2::new(100.0, 50.0)];
        let frame = Frame::fit(&line, 10, 10, 30.0).unwrap();
        assert!(frame.scale.is_finite() && frame.scale > 0.0);
    }

    #[test]
    fn a_huge_span_fits() {
        let line = [Vec2::new(-1.0e6, -1.0e6), Vec2::new(1.0e6, 1.0e6)];
        let frame = Frame::fit(&line, 320, 240, 8.0).unwrap();
        for p in line {
            let q = frame.to_pixel(p);
            assert!(
                q.x >= -0.5 && q.x <= 320.5 && q.y >= -0.5 && q.y <= 240.5,
                "{q:?}"
            );
        }
    }

    #[test]
    fn world_and_pixel_round_trip() {
        let line = [Vec2::new(-30.0, 10.0), Vec2::new(70.0, 90.0)];
        let frame = Frame::fit(&line, 200, 120, 6.0).unwrap();
        let p = frame.to_world(40, 25);
        let back = frame.to_pixel(p);
        assert!((back - Vec2::new(40.5, 25.5)).length() < 0.001, "{back:?}");
    }
}
