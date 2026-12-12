//! The map's still backdrop: terrain relief and water, roads, towns and the lap, drawn once on the CPU.

use macroquad::prelude::*;

use super::frame::{Canvas, Frame};
use crate::config::WATER_LEVEL;

const SEA_SHALLOW: [f32; 3] = [0.35, 0.58, 0.82];
const SEA_DEEP: [f32; 3] = [0.12, 0.25, 0.5];
const LOWLAND: [f32; 3] = [0.42, 0.62, 0.34];
const HIGHLAND: [f32; 3] = [0.62, 0.55, 0.42];
const PEAK: [f32; 3] = [0.93, 0.93, 0.95];
const ROAD: [u8; 3] = [150, 140, 125];
const ROOF: [u8; 3] = [150, 70, 55];
const LAP_EDGE: [u8; 3] = [25, 25, 35];
const LAP: [u8; 3] = [250, 225, 120];

/// What the backdrop draws, in world terms: the ground's height anywhere, the
/// lesser roads, every building's centre and the lap.
pub struct Scene<'a> {
    pub height: &'a dyn Fn(Vec2) -> f32,
    pub roads: &'a [Vec<Vec2>],
    pub buildings: &'a [Vec2],
    pub lap: &'a [Vec2],
    /// The lap's stretches over a crossing's deck, drawn over the rest.
    pub over: &'a [Vec<Vec2>],
}

/// Draws the backdrop of `scene` into a fresh canvas for `frame`.
pub fn paint(frame: &Frame, scene: &Scene) -> Canvas {
    let mut canvas = Canvas::new(frame.w, frame.h);
    paint_ground(&mut canvas, frame, scene.height);
    let px = |p: &Vec2| frame.to_pixel(*p);
    for road in scene.roads {
        for pair in road.windows(2) {
            canvas.line(px(&pair[0]), px(&pair[1]), 1.0, ROAD);
        }
    }
    for b in scene.buildings {
        canvas.disc(px(b), 0.8, ROOF);
    }
    let lap: Vec<Vec2> = scene.lap.iter().map(px).collect();
    let closed = lap.iter().chain(lap.first());
    let pairs: Vec<(Vec2, Vec2)> = lap.iter().copied().zip(closed.skip(1).copied()).collect();
    for &(a, b) in &pairs {
        canvas.line(a, b, 6.0, LAP_EDGE);
    }
    for &(a, b) in &pairs {
        canvas.line(a, b, 3.5, LAP);
    }
    for stretch in scene.over {
        let line: Vec<Vec2> = stretch.iter().map(px).collect();
        for (width, colour) in [(6.0, LAP_EDGE), (3.5, LAP)] {
            for pair in line.windows(2) {
                canvas.line(pair[0], pair[1], width, colour);
            }
        }
    }
    canvas
}

/// Water, and land tinted by height with the relief lit from the north-west.
fn paint_ground(canvas: &mut Canvas, frame: &Frame, height: &dyn Fn(Vec2) -> f32) {
    let (w, h) = (frame.w as usize, frame.h as usize);
    let heights: Vec<f32> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| height(frame.to_world(x as u32, y as u32)))
        .collect();
    let top = heights.iter().copied().fold(WATER_LEVEL + 1.0, f32::max);
    let at = |x: usize, y: usize| heights[y.min(h - 1) * w + x.min(w - 1)];
    let metres_per_pixel = 1.0 / frame.scale;
    for y in 0..h {
        for x in 0..w {
            let z = at(x, y);
            let rgb = if z < WATER_LEVEL {
                mix(SEA_SHALLOW, SEA_DEEP, ((WATER_LEVEL - z) / 12.0).min(1.0))
            } else {
                let t = ((z - WATER_LEVEL) / (top - WATER_LEVEL)).clamp(0.0, 1.0);
                let tint = if t < 0.5 {
                    mix(LOWLAND, HIGHLAND, t * 2.0)
                } else {
                    mix(HIGHLAND, PEAK, t * 2.0 - 1.0)
                };
                // Ground falling away to the south-east faces the light.
                let lit = at(x.saturating_sub(1), y.saturating_sub(1)) - at(x + 1, y + 1);
                let shade = (1.0 + lit / (2.0 * metres_per_pixel) * 0.8).clamp(0.6, 1.35);
                [tint[0] * shade, tint[1] * shade, tint[2] * shade]
            };
            let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0) as u8;
            canvas.set(x as i32, y as i32, rgb.map(byte));
        }
    }
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        let line = [Vec2::new(0.0, 0.0), Vec2::new(120.0, 90.0)];
        Frame::fit(&line, 120, 90, 4.0).unwrap()
    }

    #[test]
    fn water_is_blue_and_the_lap_is_on_top() {
        let f = frame();
        let height = |p: Vec2| match (p.x < 60.0, p.y > 80.0) {
            (true, _) => WATER_LEVEL - 5.0,
            (false, true) => 300.0,
            _ => 20.0,
        };
        let lap = [Vec2::new(30.0, 45.0), Vec2::new(100.0, 45.0)];
        let scene = Scene {
            height: &height,
            roads: &[],
            buildings: &[],
            lap: &lap,
            over: &[],
        };
        let c = paint(&f, &scene);
        let sea = c.get(8, 10);
        assert!(sea[2] > sea[0], "water should be blue, got {sea:?}");
        let land = c.get(f.w - 10, 6);
        assert!(land[1] > land[2], "land should be green-ish, got {land:?}");
        let on_lap = f.to_pixel(Vec2::new(80.0, 45.0));
        assert_eq!(c.get(on_lap.x as u32, on_lap.y as u32), LAP);
    }

    #[test]
    fn higher_ground_is_lighter() {
        let f = frame();
        let height = |p: Vec2| WATER_LEVEL + 1.0 + p.x * 0.5;
        let scene = Scene {
            height: &height,
            roads: &[],
            buildings: &[],
            lap: &[],
            over: &[],
        };
        let c = paint(&f, &scene);
        let sum = |c: [u8; 3]| c.iter().map(|&v| v as u32).sum::<u32>();
        assert_ne!(sum(c.get(100, 40)), sum(c.get(20, 40)));
    }
}
