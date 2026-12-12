//! Following the erosion pass's drainage downstream into watercourse paths.

use macroquad::math::Vec2;

use super::{EDGE_STOP, WET_THRESHOLD};
use crate::config::WATER_LEVEL;

/// One watercourse as the drainage routes it: grid points from its source
/// downstream, before it is smoothed or given a width.
#[derive(Clone, Debug, Default)]
pub(crate) struct Trace {
    /// World position and upstream drainage area (in grid cells) of each
    /// point, source first.
    pub(crate) points: Vec<(Vec2, f32)>,
    /// The earlier trace and its point this one flows into, if it ends at a
    /// confluence rather than in a lake or at the arena's edge.
    pub(crate) joins: Option<(usize, usize)>,
}

/// Shortest trace kept, in grid points: a shorter one is a stub between its
/// source and the river it joins.
const MIN_POINTS: usize = 6;

/// Traces every channel whose drainage clears [`WET_THRESHOLD`] downstream,
/// from its source to a lake, the arena's edge or a confluence with a trace
/// already followed.
///
/// `filled` is the pit-filled routing surface and `down` each cell's D8
/// receiver over it (`u32::MAX` for none), so every step goes strictly
/// downhill and drainage only grows on the way; `ground` is the unfilled
/// height, which says where a trace has reached a lake. Sources are taken highest
/// first, which makes each trace's first point its true source: everything
/// upstream of a wet cell is higher, so it has already been visited. The
/// order is fixed (height, then index), so the traces are too.
pub(crate) fn trace(
    filled: &[f32],
    ground: &[f32],
    down: &[u32],
    area: &[f32],
    resolution: usize,
    spacing: f32,
    origin: Vec2,
) -> Vec<Trace> {
    let mut wet: Vec<usize> = (0..area.len())
        .filter(|&i| area[i] >= WET_THRESHOLD)
        .collect();
    wet.sort_by(|&a, &b| filled[b].total_cmp(&filled[a]).then(a.cmp(&b)));

    let position = |idx: usize| {
        Vec2::new(
            origin.x + (idx % resolution) as f32 * spacing,
            origin.y + (idx / resolution) as f32 * spacing,
        )
    };
    let half = (resolution - 1) as f32 * spacing / 2.0;
    let centre = origin + Vec2::splat(half);
    let inside = |p: Vec2| {
        let d = (p - centre).abs();
        d.x.max(d.y) < half - EDGE_STOP
    };

    // Which trace, and which point of it, each visited cell became.
    let mut visited: Vec<u32> = vec![u32::MAX; area.len()];
    let mut owner: Vec<(u32, u32)> = Vec::new();
    let mut traces: Vec<Trace> = Vec::new();
    for &source in &wet {
        if visited[source] != u32::MAX || !inside(position(source)) {
            continue;
        }
        let id = traces.len();
        let mut trace = Trace::default();
        let mut cell = source;
        loop {
            visited[cell] = owner.len() as u32;
            owner.push((id as u32, trace.points.len() as u32));
            trace.points.push((position(cell), area[cell]));
            if ground[cell] <= WATER_LEVEL {
                break;
            }
            let next = down[cell];
            if next == u32::MAX {
                break;
            }
            let next = next as usize;
            if !inside(position(next)) {
                break;
            }
            if visited[next] != u32::MAX {
                let (t, k) = owner[visited[next] as usize];
                trace.points.push((position(next), area[next]));
                trace.joins = Some((t as usize, k as usize));
                break;
            }
            cell = next;
        }
        // A stub still claims its cells, so nothing retraces them; it is
        // simply not kept as a watercourse.
        if trace.points.len() < MIN_POINTS {
            trace.points.clear();
            trace.joins = None;
        }
        traces.push(trace);
    }
    traces
}
