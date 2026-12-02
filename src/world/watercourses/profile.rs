//! Turning a drainage trace into a river: a smooth course, a width that
//! grows with its catchment and a water surface that never climbs.

use macroquad::math::Vec2;

use super::trace::Trace;
use super::*;
use crate::config::WATER_LEVEL;

/// Spacing of a river's points along its course, in metres.
const STEP: f32 = 4.0;
/// Narrowest and widest a river's half-width gets, in metres.
const MIN_HALF_WIDTH: f32 = 2.5;
const MAX_HALF_WIDTH: f32 = 16.0;
/// Half-width at the wet threshold's catchment, growing with the square
/// root of the catchment past it, in metres.
const HALF_WIDTH_SCALE: f32 = 2.4;
/// How far the water stands below the lowest ground across its bed, in
/// metres: the banks always show.
const FREEBOARD: f32 = 0.35;
/// Deepest cut a river may make through ground standing in its way, below
/// the banks it would otherwise have, in metres. A river that would have to
/// trench deeper ends there instead: its water soaks away into a pit the
/// routing surface had filled.
const MAX_TRENCH: f32 = 6.0;
/// Least and most a river runs at, in metres a second.
const MIN_SPEED: f32 = 0.6;
const MAX_SPEED: f32 = 4.5;
/// Most of a massif's mask a river may run through: the drainage was routed
/// before the ridges were raised, so inside one it ignores them.
const MAX_MASSIF: f32 = 0.02;

/// Half-width of a river draining `area` grid cells, in metres.
pub(super) fn half_width_for(area: f32) -> f32 {
    (HALF_WIDTH_SCALE * (area / WET_THRESHOLD).sqrt()).clamp(MIN_HALF_WIDTH, MAX_HALF_WIDTH)
}

/// Depth of a river's bed below its surface at its middle, in metres.
pub(super) fn depth_for(half_width: f32) -> f32 {
    0.45 + half_width * 0.09
}

/// The part of `trace` a river runs along: from its source, or from where it
/// leaves the last massif it crosses, to its end. `None` if too little is
/// left.
pub(super) fn usable(trace: &Trace, field: &WorldField) -> Option<Vec<(Vec2, f32)>> {
    let start = trace
        .points
        .iter()
        .rposition(|(p, _)| field.massif_at(p.x, p.y) > MAX_MASSIF)
        .map_or(0, |i| i + 1);
    let points = trace.points[start..].to_vec();
    // From a source cut by a massif, the river flows out of the mountains
    // already wide; that is where its water comes from.
    (points.len() >= 6).then_some(points)
}

/// Smooths a grid-stepped path (the D8 trace turns only by multiples of 45
/// degrees) and resamples it every [`STEP`] metres, ends kept in place.
pub(super) fn smooth_course(points: &[(Vec2, f32)]) -> Vec<(Vec2, f32)> {
    let mut path: Vec<(Vec2, f32)> = points.to_vec();
    for _ in 0..4 {
        let prev = path.clone();
        for i in 1..path.len() - 1 {
            path[i].0 = prev[i - 1].0 * 0.25 + prev[i].0 * 0.5 + prev[i + 1].0 * 0.25;
        }
    }
    let mut out = vec![path[0]];
    let mut carried = 0.0;
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let len = a.0.distance(b.0);
        let mut at = STEP - carried;
        while at < len {
            let t = at / len;
            out.push((a.0.lerp(b.0, t), a.1 + (b.1 - a.1) * t));
            at += STEP;
        }
        carried = (carried + len) % STEP;
    }
    let end = path[path.len() - 1];
    if out.last().is_some_and(|l| l.0.distance(end.0) > STEP * 0.4) {
        out.push(end);
    } else if let Some(last) = out.last_mut() {
        *last = end;
    }
    out
}

/// A river along a smoothed `course`: a width from its catchment, and a
/// surface following the lowest ground across its bed, blurred and held
/// never to rise. It ends early where it reaches the lake plane (the lake
/// takes over) or would have to trench through more than [`MAX_TRENCH`].
/// `ground` is the full terrain height before the river is carved.
pub(super) fn river_along(course: &[(Vec2, f32)], ground: &dyn Fn(Vec2) -> f32) -> River {
    let n = course.len();
    let half_widths = blur(
        &course
            .iter()
            .map(|&(_, a)| half_width_for(a))
            .collect::<Vec<_>>(),
        3,
    );
    let lowest: Vec<f32> = (0..n)
        .map(|i| {
            let p = course[i].0;
            let dir = direction(course, i);
            let across = Vec2::new(-dir.y, dir.x) * half_widths[i];
            [
                p,
                p + across,
                p - across,
                p + across * 0.5,
                p - across * 0.5,
            ]
            .into_iter()
            .map(ground)
            .fold(f32::INFINITY, f32::min)
        })
        .collect();
    let lowest = blur(&lowest, 2);

    let mut points: Vec<RiverPoint> = Vec::with_capacity(n);
    let mut surface = f32::INFINITY;
    for i in 0..n {
        let bank = lowest[i] - FREEBOARD;
        surface = surface.min(bank);
        if bank - surface > MAX_TRENCH {
            break;
        }
        let at_lake = surface <= WATER_LEVEL;
        points.push(RiverPoint {
            pos: course[i].0,
            half_width: half_widths[i],
            surface: surface.max(WATER_LEVEL),
            depth: depth_for(half_widths[i]),
            speed: 0.0,
            travel: 0.0,
        });
        if at_lake {
            break;
        }
    }
    River { points }
}

/// Gives each point its speed - from the fall of the surface to the next -
/// and the time the water takes to reach it from the source.
pub(super) fn set_flow(river: &mut River) {
    let n = river.points.len();
    let mut speeds = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
        let run = river.points[a].pos.distance(river.points[b].pos).max(0.1);
        let fall = (river.points[a].surface - river.points[b].surface).max(0.0);
        let slope = fall / run;
        // Wider water carries more and runs a little faster on the same fall.
        let size = (river.points[i].half_width / MAX_HALF_WIDTH).sqrt();
        speeds.push((0.5 + 9.0 * slope.sqrt() + 0.6 * size).clamp(MIN_SPEED, MAX_SPEED));
    }
    let speeds = blur(&speeds, 2);
    let mut travel = 0.0;
    for i in 0..n {
        if i > 0 {
            let ds = river.points[i].pos.distance(river.points[i - 1].pos);
            travel += ds * 2.0 / (speeds[i] + speeds[i - 1]);
        }
        river.points[i].speed = speeds[i];
        river.points[i].travel = travel;
    }
}

/// Unit direction of the course at point `i`.
fn direction(course: &[(Vec2, f32)], i: usize) -> Vec2 {
    let (a, b) = (i.saturating_sub(1), (i + 1).min(course.len() - 1));
    (course[b].0 - course[a].0).normalize_or(Vec2::X)
}

/// A box blur of `values`, `radius` either side, clamped at the ends.
fn blur(values: &[f32], radius: usize) -> Vec<f32> {
    let n = values.len();
    (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(radius), (i + radius).min(n - 1));
            values[a..=b].iter().sum::<f32>() / (b - a + 1) as f32
        })
        .collect()
}
