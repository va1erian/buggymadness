//! Measuring a course for the track screen: its length and checkpoints, how much is dirt, how high it climbs and how much it turns.

use macroquad::prelude::*;

use crate::game::Game;
use crate::hud::TrackFacts;

/// The lap's highest point above its lowest, from heights along it.
pub(super) fn climb(heights: &[f32]) -> f32 {
    let (lo, hi) = heights
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &h| (lo.min(h), hi.max(h)));
    if hi < lo {
        0.0
    } else {
        hi - lo
    }
}

/// How many of the line's points a bend is measured over: about 50 m at
/// the fly-over's spacing, so the line's own small kinks do not count.
const SPAN: usize = 4;

/// How much a closed lap through `line` turns, in degrees a kilometre of
/// `length_m`: every bend counted, whichever way it goes.
pub(super) fn twist(line: &[Vec2], length_m: f32) -> f32 {
    twist_over(line, length_m, SPAN)
}

/// [`twist`], each bend measured between chords `span` points long.
pub(super) fn twist_over(line: &[Vec2], length_m: f32, span: usize) -> f32 {
    let n = line.len();
    let span = span.max(1);
    if n < 3 * span || length_m <= 0.0 {
        return 0.0;
    }
    let turned: f32 = (0..n)
        .filter_map(|i| {
            let a = line[(i + span) % n] - line[i];
            let b = line[(i + 2 * span) % n] - line[(i + span) % n];
            (a.length() > 1.0e-3 && b.length() > 1.0e-3).then(|| a.angle_between(b).abs())
        })
        .sum();
    // Every bend is counted once from each of the `span` points before it.
    turned.to_degrees() / span as f32 / (length_m / 1000.0)
}

impl Game {
    /// The facts of the course loaded, along `line` - the fly-over's.
    pub(in crate::game) fn measure_track(&self, line: &[Vec2], length_m: f32) -> TrackFacts {
        let terrain = &self.terrain;
        let heights: Vec<f32> = line.iter().map(|p| terrain.height(p.x, p.y)).collect();
        let structures = &terrain.structures().list;
        let count = |test: fn(&crate::world::structures::Structure) -> bool| {
            structures.iter().filter(|s| test(s)).count()
        };
        TrackFacts {
            seed: self.seed,
            length_m,
            checkpoints: self.course.flags.len(),
            dirt: terrain.race_dirt().share(),
            climb_m: climb(&heights),
            twist: twist(line, length_m),
            towns: terrain.towns().len(),
            tunnels: count(|s| s.is_tunnel()),
            bridges: count(|s| s.is_bridge()),
            jumps: count(|s| s.is_jump()),
        }
    }
}
