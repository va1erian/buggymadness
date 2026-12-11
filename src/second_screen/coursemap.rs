//! The course map: a still backdrop of the circuit plus the moving markers laid over it each frame.

use macroquad::prelude::*;

use super::basemap::{self, Scene};
use super::frame::{Canvas, Frame};

/// Pixels of margin round the circuit.
const PAD: f32 = 18.0;
const INK: [u8; 3] = [20, 20, 30];
const TARGET: [u8; 3] = [255, 70, 200];

/// Where everything that moves is, in world ground coordinates (x, z).
#[derive(Default)]
pub struct Markers {
    pub player: Vec2,
    pub rivals: Vec<(Vec2, [u8; 3])>,
    /// The checkpoint being hunted.
    pub target: Option<Vec2>,
}

/// The finished map of one course.
pub struct CourseMap {
    frame: Frame,
    base: Canvas,
    /// The base with the markers on, the thing that is shown.
    shown: Canvas,
    /// Every marker's pixel last time, to tell when anything moved.
    last: Vec<(i32, i32)>,
}

impl CourseMap {
    /// Draws the backdrop of a lap, `w` by `h` pixels. `height` gives the
    /// ground height, `roads` the road centrelines, `buildings` where towns
    /// stand; `lap` is the circuit as a closed polyline, `over` its
    /// stretches over a crossing's deck.
    pub fn build(
        w: u32,
        h: u32,
        lap: &[Vec2],
        over: &[Vec<Vec2>],
        roads: &[Vec<Vec2>],
        buildings: &[Vec2],
        height: &dyn Fn(Vec2) -> f32,
    ) -> Option<CourseMap> {
        let frame = Frame::fit(lap, w, h, PAD)?;
        let scene = Scene {
            height,
            roads,
            buildings,
            lap,
            over,
        };
        let base = basemap::paint(&frame, &scene);
        Some(CourseMap {
            frame,
            shown: base.clone(),
            base,
            last: Vec::new(),
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.frame.w, self.frame.h)
    }

    /// The image with the markers drawn on, top row first.
    pub fn image(&self) -> &[u8] {
        &self.shown.rgba
    }

    /// Lays `markers` over the backdrop. Returns whether the picture changed,
    /// i.e. some marker moved to another pixel, and so is worth showing again.
    pub fn compose(&mut self, markers: &Markers) -> bool {
        let pixel = |p: Vec2| {
            let q = self.frame.to_pixel(p);
            (q.x.round() as i32, q.y.round() as i32)
        };
        let mut now = vec![pixel(markers.player)];
        now.extend(markers.rivals.iter().map(|&(p, _)| pixel(p)));
        now.extend(markers.target.map(pixel));
        if now == self.last {
            return false;
        }
        self.last = now;

        self.shown.rgba.copy_from_slice(&self.base.rgba);
        let at = |p: Vec2| {
            let (x, y) = pixel(p);
            Vec2::new(x as f32, y as f32)
        };
        if let Some(t) = markers.target {
            self.shown.disc(at(t), 5.0, INK);
            self.shown.disc(at(t), 3.5, TARGET);
        }
        for &(p, rgb) in &markers.rivals {
            self.shown.disc(at(p), 4.0, INK);
            self.shown.disc(at(p), 2.8, rgb);
        }
        self.shown.disc(at(markers.player), 6.0, INK);
        self.shown.disc(at(markers.player), 4.5, [255, 255, 255]);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> CourseMap {
        let lap = [
            Vec2::new(0.0, 0.0),
            Vec2::new(200.0, 0.0),
            Vec2::new(200.0, 100.0),
            Vec2::new(0.0, 100.0),
        ];
        CourseMap::build(160, 120, &lap, &[], &[], &[], &|_| 5.0).unwrap()
    }

    #[test]
    fn markers_land_where_the_world_says() {
        let mut m = map();
        let markers = Markers {
            player: Vec2::new(100.0, 50.0),
            rivals: vec![(Vec2::new(0.0, 0.0), [10, 200, 10])],
            target: Some(Vec2::new(200.0, 100.0)),
        };
        assert!(m.compose(&markers));
        let f = m.frame;
        let at = |p: Vec2| {
            let q = f.to_pixel(p);
            (q.x.round() as u32, q.y.round() as u32)
        };
        let px = |p: Vec2| {
            let (x, y) = at(p);
            m.shown.get(x, y)
        };
        assert_eq!(px(Vec2::new(100.0, 50.0)), [255, 255, 255]);
        assert_eq!(px(Vec2::new(0.0, 0.0)), [10, 200, 10]);
        assert_eq!(px(Vec2::new(200.0, 100.0)), TARGET);
        // North-west is up and to the left of south-east.
        assert!(at(Vec2::new(0.0, 0.0)).0 < at(Vec2::new(200.0, 100.0)).0);
        assert!(at(Vec2::new(0.0, 0.0)).1 < at(Vec2::new(200.0, 100.0)).1);
    }

    #[test]
    fn only_pixel_sized_moves_count_as_changes() {
        let mut m = map();
        let mut markers = Markers {
            player: Vec2::new(100.0, 50.0),
            ..Default::default()
        };
        assert!(m.compose(&markers));
        assert!(!m.compose(&markers), "same place, nothing to show");
        markers.player.x += 0.1; // a tenth of a metre is a fraction of a pixel
        assert!(!m.compose(&markers));
        markers.player.x += 20.0;
        assert!(m.compose(&markers));
    }

    #[test]
    fn moving_leaves_no_trail() {
        let mut m = map();
        let mut markers = Markers {
            player: Vec2::new(100.0, 50.0),
            ..Default::default()
        };
        m.compose(&markers);
        markers.player = Vec2::new(10.0, 90.0);
        m.compose(&markers);
        let q = m.frame.to_pixel(Vec2::new(100.0, 50.0));
        assert_eq!(
            m.shown.get(q.x as u32, q.y as u32),
            m.base.get(q.x as u32, q.y as u32)
        );
    }
}
