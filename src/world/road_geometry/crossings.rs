//! Where the circuit crosses a river: the height it must keep over the
//! water, and the ramps either side of a jump.

use super::*;
use crate::world::structures::JUMP_MAX_GAP;

/// Clearance of the road over a river it bridges, in metres: room for the
/// deck slab and air under it.
const BRIDGE_CLEARANCE: f32 = 3.2;
/// Clearance of the road over a river it jumps, at the lips, in metres:
/// the banks stand a little over the water, and the ramps go on top.
const JUMP_CLEARANCE: f32 = 1.0;
/// Grade of the approach the clearance is held to either side of a
/// crossing: gentler than the circuit's limit, so the hump it makes is
/// never what the grade relaxation has to fight.
const APPROACH_GRADE: f32 = 0.08;
/// How far either side of a crossing the road must run straight for it to
/// be jumped, in metres, and how far it may turn over that distance, in
/// radians: a car has to arrive square to the lip and land square.
const JUMP_STRAIGHT: f32 = 24.0;
const JUMP_MAX_TURN: f32 = 0.65;
/// How far past a river's edge a station still counts as crossing it, in
/// metres: stations are four metres apart, and the narrowest river is five
/// wide.
const WET_MARGIN: f32 = 1.0;

/// Rise of a jump's kicker over the road at its lip, and the length it
/// rises over, in metres.
const KICK: f32 = 1.4;
const KICK_LENGTH: f32 = 14.0;
/// Rise of a jump's landing ramp over the road at the far bank, and the
/// length it falls back over, in metres.
const LANDING: f32 = 0.8;
const LANDING_LENGTH: f32 = 16.0;

/// One crossing of a river by the loop of stations `xz`.
pub(crate) struct Crossing {
    /// First and last station on (or just by) the water.
    pub(crate) first: usize,
    pub(crate) last: usize,
    /// Height the road must keep at the crossing.
    pub(crate) floor: f32,
    /// Whether it is narrow and straight enough to be jumped.
    pub(crate) jumpable: bool,
}

/// Every crossing of a river by the closed loop of stations `xz` (the last
/// not repeating the first), each with the height the road must keep there:
/// clear of a bridge's deck over a wide one, or level with the banks over
/// one narrow enough, on a straight enough stretch, to be jumped.
pub(crate) fn river_crossings(terrain: &Terrain, xz: &[Vec2]) -> Vec<Crossing> {
    let n = xz.len();
    let hits: Vec<Option<f32>> = xz
        .iter()
        .map(|&p| {
            terrain
                .watercourses()
                .at(p, WET_MARGIN)
                .map(|hit| hit.surface)
        })
        .collect();
    let mut crossings = Vec::new();
    let mut i = 0;
    // Start past any crossing running over the loop's seam, and take it last.
    let offset = (0..n).find(|&k| hits[k].is_none()).unwrap_or(0);
    while i < n {
        let at = (i + offset) % n;
        let Some(surface) = hits[at] else {
            i += 1;
            continue;
        };
        let first = at;
        let mut last = at;
        let mut highest = surface;
        while i + 1 < n {
            let next = (i + 1 + offset) % n;
            let Some(s) = hits[next] else { break };
            highest = highest.max(s);
            last = next;
            i += 1;
        }
        i += 1;
        let span = |a: usize, b: usize| ((b + n - a) % n) as f32 * RESAMPLE_STEP;
        // Not where a river meets a lake: its water spreads there.
        let jumpable = terrain.generation().jumps
            && span(first, last) + 2.0 * WET_MARGIN <= JUMP_MAX_GAP - 5.0
            && highest > crate::config::WATER_LEVEL + 0.5
            && straight(xz, first, last);
        let clearance = if jumpable {
            JUMP_CLEARANCE
        } else {
            BRIDGE_CLEARANCE
        };
        crossings.push(Crossing {
            first,
            last,
            floor: highest + clearance,
            jumpable,
        });
    }
    crossings
}

/// Whether the loop runs straight from [`JUMP_STRAIGHT`] before station
/// `first` to as far past `last`: the way in to the lip and the way on from
/// the landing point within [`JUMP_MAX_TURN`] of each other. Measured on
/// chords, not summed station by station - the relaxed stations zigzag by
/// a hair, and summing that reads as a bend.
fn straight(xz: &[Vec2], first: usize, last: usize) -> bool {
    let n = xz.len();
    let reach = (JUMP_STRAIGHT / RESAMPLE_STEP) as usize;
    let at = |k: usize| xz[k % n];
    let way_in = at(first + n) - at(first + n - reach);
    let way_on = at(last + reach) - at(last);
    let across = at(last + reach) - at(first + n - reach);
    let turn = |a: Vec2, b: Vec2| a.perp_dot(b).atan2(a.dot(b)).abs();
    turn(way_in, way_on) <= JUMP_MAX_TURN && turn(way_in, across) <= JUMP_MAX_TURN * 0.6
}

/// Raises `heights` (one per station of the loop) to every crossing's
/// floor, falling away from each at [`APPROACH_GRADE`] - the most of every
/// such cone and the profile, so the grade stays within bounds.
pub(crate) fn hold_over_rivers(heights: &mut [f32], crossings: &[Crossing]) {
    let n = heights.len();
    for crossing in crossings {
        let width = (crossing.last + n - crossing.first) % n;
        for (k, height) in heights.iter_mut().enumerate() {
            // Stations from the crossing, either way round the loop.
            let after = (k + n - crossing.last) % n;
            let before = (crossing.first + n - k) % n;
            let inside = (k + n - crossing.first) % n <= width;
            let away = if inside { 0 } else { after.min(before) };
            let floor = crossing.floor - away as f32 * RESAMPLE_STEP * APPROACH_GRADE;
            *height = height.max(floor);
        }
    }
}

/// Builds each jump's ramps into `sections` (a closed loop, the last a copy
/// of the first): from `KICK_LENGTH` before its first section the road rises
/// ever more steeply to a lip [`KICK`] over it there, and past its last it
/// lands [`LANDING`] over the road, easing back down to it. `jumps` gives
/// each jump's first and last section.
pub(crate) fn build_ramps(sections: &mut [CrossSection], jumps: &[(usize, usize)]) {
    let n = sections.len();
    let along = crate::world::settlements::arc_lengths(sections);
    for &(first, last) in jumps {
        for k in 0..n {
            let rise = if k <= first {
                let d = along[first] - along[k];
                (d < KICK_LENGTH).then(|| KICK * (1.0 - d / KICK_LENGTH).powi(2))
            } else if k >= last {
                let d = along[k] - along[last];
                (d < LANDING_LENGTH).then(|| LANDING * (1.0 - d / LANDING_LENGTH).powi(2))
            } else {
                None
            };
            if let Some(rise) = rise {
                sections[k].height += rise;
            }
        }
    }
    // The loop's seam: its last section is its first again.
    if n > 1 {
        sections[n - 1].height = sections[0].height;
    }
}

/// Raises each bridge in `bridges` (first and last section) that crosses a
/// river to [`BRIDGE_CLEARANCE`] over it, falling away at
/// [`APPROACH_GRADE`] either side, in `sections` (a closed loop, the last a
/// copy of the first). The stations were held over each river as the jump
/// or the bridge they expected; where the plan built a bridge over a
/// crossing they held low for a jump, this keeps its deck out of the water.
pub(crate) fn hold_bridges_over_rivers(
    terrain: &Terrain,
    sections: &mut [CrossSection],
    bridges: &[(usize, usize)],
) {
    let n = sections.len();
    if n < 2 {
        return;
    }
    let along = crate::world::settlements::arc_lengths(sections);
    let length = along[n - 1];
    for &(first, last) in bridges {
        let surface = sections[first..=last]
            .iter()
            .filter_map(|s| terrain.watercourses().at(s.pos, WET_MARGIN))
            .map(|hit| hit.surface)
            .fold(f32::NEG_INFINITY, f32::max);
        if !surface.is_finite() {
            continue;
        }
        let floor = surface + BRIDGE_CLEARANCE;
        let (a, b) = (along[first], along[last]);
        for k in 0..n - 1 {
            let s = along[k];
            let away = if s >= a && s <= b {
                0.0
            } else {
                let before = (a - s).rem_euclid(length);
                let after = (s - b).rem_euclid(length);
                before.min(after)
            };
            let height = floor - away * APPROACH_GRADE;
            sections[k].height = sections[k].height.max(height);
        }
    }
    sections[n - 1].height = sections[0].height;
}
