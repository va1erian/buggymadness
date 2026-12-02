//! Watercourses: rivers with running water in them, at whatever height the
//! land carries them.
//!
//! The erosion pass routes drainage across the whole arena (see
//! [`super::erosion`]); every channel whose catchment clears a threshold is a
//! dry wash. Past a second, larger threshold ([`WET_THRESHOLD`]) a channel
//! holds water: [`trace`] follows each one downstream from its source to a
//! lake, the arena's edge or the river it joins, and [`build`] - run once
//! the massifs are raised, so it sees the ground's full height - turns each
//! trace into a [`River`]:
//!
//! - a smooth course resampled every few metres,
//! - a half-width growing with the square root of its catchment, from a
//!   brook a few metres across to a river tens of metres wide,
//! - a water surface just under the lowest ground across its bed, blurred
//!   along it and held never to rise downstream; a tributary's surface meets
//!   its river's at the confluence,
//! - a speed from the fall of that surface, and the time the water takes to
//!   get from the source to each point, which the water shader scrolls by.
//!
//! Each river then carves its bed and banks into the coarse height residual
//! ([`carve`]), so every pass after it - the road network, the circuit and
//! its bridges and jumps, the towns - sees the channel as ground, and
//! [`Terrain::natural_height`](crate::terrain::Terrain::natural_height)
//! includes it. A river ends where it reaches the lake plane (the lake takes
//! over), where it would have to trench deep through a rise in its way (its
//! water soaks into the pit the routing surface filled), and well short of
//! the arena's edge, where the residual fades out.
//!
//! [`Watercourses::at`] answers "is there river water here, and how high and
//! which way is it running" for the physics, the scenery and the renderer.

use std::collections::HashMap;

use macroquad::math::Vec2;

use crate::terrain::{pregen_height, AnalyticParams};
use crate::world::WorldField;

mod carve;
mod profile;
#[cfg(test)]
mod tests;
mod trace;

pub(crate) use trace::{trace, Trace};

/// Upstream drainage area, in grid cells, above which a channel carries
/// water rather than being a dry wash: about a twelfth of a square kilometre
/// on the 4 m grid, a dozen times what makes a channel worth carving at all
/// ([`super::erosion::RIVER_THRESHOLD`]).
pub(crate) const WET_THRESHOLD: f32 = 5_000.0;
/// How far short of the arena's edge a river stops, in metres: well inside
/// the band where the height residual fades back to nothing.
pub(crate) const EDGE_STOP: f32 = 360.0;
/// Bucket size of the lookup index, in metres.
const BUCKET: f32 = 16.0;
/// Furthest past a river's edge [`Watercourses::at`] is ever asked to look.
pub(crate) const MAX_MARGIN: f32 = 12.0;

/// One point along a river.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RiverPoint {
    pub(crate) pos: Vec2,
    /// Half the width of the water, in metres.
    pub(crate) half_width: f32,
    /// Height of the water's surface.
    pub(crate) surface: f32,
    /// Depth of the bed under the surface at the river's middle.
    pub(crate) depth: f32,
    /// How fast the water runs, in metres a second.
    pub(crate) speed: f32,
    /// Seconds the water takes to get here from the source.
    pub(crate) travel: f32,
}

/// One river, from its source downstream.
#[derive(Clone, Debug, Default)]
pub(crate) struct River {
    pub(crate) points: Vec<RiverPoint>,
}

impl River {
    /// Its length along its course, in metres.
    pub(crate) fn length(&self) -> f32 {
        self.points
            .windows(2)
            .map(|p| p[0].pos.distance(p[1].pos))
            .sum()
    }
}

/// Where a point sits on a river: see [`Watercourses::at`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct RiverHit {
    /// Height of the water's surface there.
    pub(crate) surface: f32,
    /// Half the river's width there.
    pub(crate) half_width: f32,
    /// Offset from the river's centreline, positive to the left of the way
    /// it runs.
    pub(crate) lateral: f32,
    /// Unit direction the water runs in.
    pub(crate) flow: Vec2,
    /// Its speed at the centreline, in metres a second.
    pub(crate) speed: f32,
}

impl RiverHit {
    /// Velocity of the water at the point: full speed mid-stream, slowing
    /// towards the banks, nothing past them.
    pub(crate) fn current(&self) -> Vec2 {
        let across = (self.lateral / self.half_width.max(0.1)).abs().min(1.0);
        self.flow * (self.speed * (1.0 - across * across))
    }
}

/// Every river in a world, and an index to find them by position.
#[derive(Default)]
pub(crate) struct Watercourses {
    pub(crate) rivers: Vec<River>,
    /// The segments (river, `k` joining points `k` and `k + 1`) passing
    /// within [`MAX_MARGIN`] of each [`BUCKET`]-sized square.
    index: HashMap<(i32, i32), Vec<(u32, u32)>>,
}

fn bucket(p: Vec2) -> (i32, i32) {
    ((p.x / BUCKET).floor() as i32, (p.y / BUCKET).floor() as i32)
}

impl Watercourses {
    fn new(rivers: Vec<River>) -> Self {
        let mut index: HashMap<(i32, i32), Vec<(u32, u32)>> = HashMap::new();
        for (r, river) in rivers.iter().enumerate() {
            for (k, pair) in river.points.windows(2).enumerate() {
                let reach = pair[0].half_width.max(pair[1].half_width) + MAX_MARGIN;
                let lo = bucket(pair[0].pos.min(pair[1].pos) - Vec2::splat(reach));
                let hi = bucket(pair[0].pos.max(pair[1].pos) + Vec2::splat(reach));
                for bx in lo.0..=hi.0 {
                    for bz in lo.1..=hi.1 {
                        index
                            .entry((bx, bz))
                            .or_default()
                            .push((r as u32, k as u32));
                    }
                }
            }
        }
        Self { rivers, index }
    }

    /// The river `p` is on, or within `margin` metres of the edge of (at
    /// most [`MAX_MARGIN`]): of several, the one it is furthest inside.
    pub(crate) fn at(&self, p: Vec2, margin: f32) -> Option<RiverHit> {
        self.at_besides(p, margin, usize::MAX)
    }

    /// [`Self::at`], for any river but the one numbered `besides`: where a
    /// tributary runs into the river it joins.
    pub(crate) fn at_besides(&self, p: Vec2, margin: f32, besides: usize) -> Option<RiverHit> {
        let candidates = self.index.get(&bucket(p))?;
        let mut best: Option<(f32, RiverHit)> = None;
        for &(r, k) in candidates {
            if r as usize == besides {
                continue;
            }
            let points = &self.rivers[r as usize].points;
            let (a, b) = (&points[k as usize], &points[k as usize + 1]);
            let d = b.pos - a.pos;
            let len2 = d.length_squared();
            if len2 < 1e-6 {
                continue;
            }
            let t = ((p - a.pos).dot(d) / len2).clamp(0.0, 1.0);
            let offset = p - (a.pos + d * t);
            let half_width = a.half_width + (b.half_width - a.half_width) * t;
            let outside = offset.length() - half_width;
            if outside > margin.min(MAX_MARGIN) || best.as_ref().is_some_and(|(o, _)| outside >= *o)
            {
                continue;
            }
            let flow = d / len2.sqrt();
            best = Some((
                outside,
                RiverHit {
                    surface: a.surface + (b.surface - a.surface) * t,
                    half_width,
                    lateral: offset.dot(Vec2::new(-flow.y, flow.x)),
                    flow,
                    speed: a.speed + (b.speed - a.speed) * t,
                },
            ));
        }
        best.map(|(_, hit)| hit)
    }

    /// Total length of every river, in metres.
    pub(crate) fn total_length(&self) -> f32 {
        self.rivers.iter().map(River::length).sum()
    }
}

/// Builds the rivers along `traces` and carves them into `field`. Run after
/// the massifs are raised (the biome pass), so the height they are laid
/// against is the ground's full height, and before anything is routed or
/// stamped over them.
pub(crate) fn build(field: &mut WorldField, seed: u64, traces: &[Trace]) -> Watercourses {
    let params = AnalyticParams::derive(seed, field.scale());
    let mut rivers: Vec<River> = Vec::with_capacity(traces.len());
    // Index of each trace's river in `rivers`, for its tributaries to join.
    let mut built: Vec<Option<usize>> = Vec::with_capacity(traces.len());
    {
        let ground = |p: Vec2| pregen_height(field, &params, seed, p.x, p.y);
        for trace in traces {
            let Some(points) = profile::usable(trace, field) else {
                built.push(None);
                continue;
            };
            let course = profile::smooth_course(&points);
            let mut river = profile::river_along(&course, &ground);
            if river.points.len() < 4 {
                built.push(None);
                continue;
            }
            let whole = river.points.len() == course.len();
            if let (true, Some((into, _))) = (whole, trace.joins) {
                join(&mut river, built[into].map(|i| &rivers[i]));
            }
            profile::set_flow(&mut river);
            built.push(Some(rivers.len()));
            rivers.push(river);
        }
    }
    carve::carve(field, &rivers, &|f: &WorldField, p: Vec2| {
        pregen_height(f, &params, seed, p.x, p.y)
    });
    Watercourses::new(rivers)
}

/// Brings a tributary's last point onto the river it flows into, and its
/// surface down (or up) to meet that river's there, the rest of it held
/// never to rise downstream.
fn join(tributary: &mut River, into: Option<&River>) {
    let Some(into) = into else { return };
    let Some(end) = tributary.points.last().copied() else {
        return;
    };
    let Some(meet) = into
        .points
        .iter()
        .min_by(|a, b| a.pos.distance(end.pos).total_cmp(&b.pos.distance(end.pos)))
        .filter(|m| m.pos.distance(end.pos) < 8.0)
        .copied()
    else {
        return;
    };
    let n = tributary.points.len();
    tributary.points[n - 1].pos = meet.pos;
    tributary.points[n - 1].surface = meet.surface;
    for i in (0..n - 1).rev() {
        let below = tributary.points[i + 1].surface;
        tributary.points[i].surface = tributary.points[i].surface.max(below);
    }
}
