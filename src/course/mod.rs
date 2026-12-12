//! Course layout and race timing.
//!
//! Every race is run on the seed's circuit: the start grid and every
//! checkpoint lie along a [`Route`] - the race circuit laid out for the seed
//! (see [`crate::world::circuit`]), or failing that a lap out of the road
//! network - so the whole race is run on the road, through every town the
//! circuit passes. Checkpoints must be taken in order.

use macroquad::math::{Vec2, Vec3};

use crate::config::{FLAG_PICKUP_HEIGHT, FLAG_PICKUP_RADIUS, JUMP_RUN_UP};
use crate::route::{self, Route};
use crate::terrain::Terrain;
use crate::world::road_geometry::LEVEL_REACH;

/// What the HUD calls the checkpoints.
pub const TARGET_NOUN: &str = "checkpoint";

/// Distance between checkpoints on a road race, in metres.
const CHECKPOINT_SPACING: f32 = 180.0;
/// How far behind the start line the grid reaches, and so how much road there
/// must be behind it: six rows of two, which is a full fleet.
const GRID_DEPTH: f32 = 60.0;
/// Gap between grid rows, and how far each column sits off the road's centre,
/// in metres.
pub const GRID_ROW: f32 = 7.0;
pub const GRID_LANE: f32 = 3.5;
/// How far outside the stretch between two checkpoints a driver's position on
/// the route is still searched for, in metres. Just over the pickup radius: a
/// driver that has taken a checkpoint can be that far short of its exact
/// position along the road, and any more would, on a there-and-back, reach the
/// mirrored other leg of the same road and aim the wrong way down it.
const ROUTE_SLACK: f32 = FLAG_PICKUP_RADIUS + 1.0;
/// The same, behind the start line, where the whole starting grid waits.
const GRID_SLACK: f32 = GRID_DEPTH;

/// Length of each stretch of road [`RouteGuide::turns`] reports a turn for, in
/// metres, and how many of them there are: 90 m of road ahead.
pub const TURN_STEP: f32 = 10.0;
pub const TURN_STEPS: usize = 9;

/// Where to steer and how hard the road ahead turns; see
/// [`Course::route_guide`].
pub struct RouteGuide {
    /// A point on the road ahead to steer at.
    pub aim: Vec2,
    /// How far the road turns, in radians and regardless of direction, over
    /// each successive [`TURN_STEP`] metres ahead: `0` is straight on, and a
    /// bend is these adding up. Per stretch rather than in total, so a tight
    /// corner a little way off isn't averaged away by the straight before it.
    pub turns: [f32; TURN_STEPS],
    /// Direction of travel along the road where the driver is.
    pub dir: Vec2,
    /// How far the driver is from the centreline, positive towards
    /// `(-dir.y, dir.x)` (the side [`Course::grid_slot`] calls right).
    pub lateral: f32,
}

pub struct Flag {
    /// Base of the flagpole, sitting on the ground.
    pub pos: Vec3,
    /// Time on the clock when this flag was taken, if it has been.
    pub split: Option<f32>,
    /// How far along the course's [`Route`] this checkpoint sits, in metres.
    pub route_s: f32,
}

pub struct Course {
    /// The checkpoints, in order; the last is the finish.
    pub flags: Vec<Flag>,
    /// Index of the flag currently being hunted.
    pub next: usize,
    /// Where the buggy starts, and which way it faces.
    pub start: Vec3,
    pub start_heading: f32,
    /// The road the race is run on.
    pub route: Route,
    /// Where the start line sits along `route`, in metres.
    pub start_s: f32,
    /// The stretches along `route` taken up by a jump - its gap and the run
    /// up to it - in metres, on two laps' worth of arc length: a car is never
    /// put back down in one, where it could not reach the speed to clear it.
    jumps: Vec<(f32, f32)>,
    /// The stretches along `route` that ramp up onto and over a crossing's
    /// deck, where the lap passes over itself, in metres - what a map draws
    /// over the road beneath.
    pub over: Vec<(f32, f32)>,
}

/// How far past a jump's landing a checkpoint is kept, in metres: over the
/// gap a car flies too high to take one.
const JUMP_FLAG_CLEAR: f32 = 12.0;

/// The stretches of `route` a jump takes up, from [`JUMP_RUN_UP`] before its
/// lip to just past its landing - see [`Course`]'s `jumps`.
fn jump_spans(route: &Route, terrain: &Terrain) -> Vec<(f32, f32)> {
    let length = route.length();
    let mut spans = Vec::new();
    for jump in terrain.structures().jumps() {
        let ends = jump.sections_ends();
        let lip = route.nearest(ends[0].pos, 0.0, length);
        // A race run on the road network rather than the circuit never
        // comes to the circuit's jumps.
        if route.at(lip).0.distance(ends[0].pos) > 4.0 {
            continue;
        }
        let landing = route.nearest(ends[1].pos, lip, lip + 60.0);
        for lap in [0.0, length] {
            spans.push((lap + lip - JUMP_RUN_UP, lap + landing + 2.0));
        }
    }
    spans
}

impl Course {
    /// The stretches over each crossing's deck ([`Course::over`]) as lines
    /// to draw on top of the lap, a point every 4 m.
    pub fn over_lines(&self) -> Vec<Vec<Vec2>> {
        self.over
            .iter()
            .map(|&(from, to)| {
                let steps = ((to - from) / 4.0).ceil().max(1.0) as usize;
                (0..=steps)
                    .map(|k| {
                        self.route
                            .at(from + (to - from) * k as f32 / steps as f32)
                            .0
                    })
                    .collect()
            })
            .collect()
    }
}

/// A stretch of the lap, from and to, in metres along it.
type Span = (f32, f32);

/// The stretches of `route` over each crossing's deck (see [`Course`]'s
/// `over`), and both stretches' ramps there on two laps' worth of arc
/// length, where no checkpoint stands.
fn level_spans(route: &Route, terrain: &Terrain) -> (Vec<Span>, Vec<Span>) {
    let length = route.length();
    let structures = terrain.structures();
    let (mut over, mut levels) = (Vec::new(), Vec::new());
    for structure in structures.overpasses().chain(structures.underpasses()) {
        let ends = structure.sections_ends();
        let first = route.nearest(ends[0].pos, 0.0, length);
        if route.at(first).0.distance(ends[0].pos) > 4.0 {
            continue;
        }
        let mut last = route.nearest(ends[1].pos, first, first + structure.length() + 40.0);
        let mut first = first;
        let reach = if structure.is_overpass() {
            // A deck carried on as a viaduct is drawn over the road beneath
            // only where it passes over it, and keeps its checkpoints off
            // only round there.
            let under: Vec<Vec2> = structures
                .underpasses()
                .flat_map(|u| u.sections.iter().map(|s| s.pos))
                .collect();
            let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
            let mut s = first - OVER_RUN;
            while s <= last + OVER_RUN {
                if over_the_road(route.at(s).0, &under) {
                    lo = lo.min(s);
                    hi = hi.max(s);
                }
                s += 2.0;
            }
            if lo <= hi {
                (first, last) = (lo + OVER_RUN, hi - OVER_RUN);
            }
            over.push((first - OVER_RUN, last + OVER_RUN));
            LEVEL_REACH
        } else {
            0.0
        };
        for lap in [0.0, length] {
            levels.push((lap + first - reach - 10.0, lap + last + reach + 10.0));
        }
    }
    (over, levels)
}

/// How far past each end of a deck a map draws its stretch over the road
/// beneath, in metres.
const OVER_RUN: f32 = 14.0;

/// Whether a point of a deck is near enough the road beneath (`under`, its
/// points) for a map to draw it over that road.
pub(crate) fn over_the_road(p: Vec2, under: &[Vec2]) -> bool {
    under.iter().any(|q| q.distance(p) < 30.0)
}

/// Arc lengths along `route` of every checkpoint, in order, for a race that
/// starts at `start_s`.
///
/// A lap is spaced evenly once round from the start line, finishing on it. A
/// there-and-back is the same road driven twice, so its turnaround is made a
/// checkpoint of its own and each leg is spaced separately: spaced evenly
/// across both, two checkpoints either side of the turn could land on the same
/// bit of road, and taking one would take the other and skip the U-turn.
fn checkpoint_stops(route: &Route, start_s: f32) -> Vec<f32> {
    let spread = |from: f32, to: f32, count: usize| {
        (1..=count).map(move |k| from + (to - from) * k as f32 / count as f32)
    };
    let length = route.length();
    if route.is_closed() {
        let count = ((length / CHECKPOINT_SPACING).round() as usize).clamp(6, 16);
        return spread(start_s, start_s + length, count).collect();
    }

    let turn = length / 2.0;
    let leg_count = |leg: f32| ((leg / CHECKPOINT_SPACING).round() as usize).max(2);
    spread(start_s, turn, leg_count(turn - start_s))
        .chain(spread(turn, length, leg_count(turn)))
        .collect()
}

/// What happened to the race this frame.
#[derive(Clone, Copy, PartialEq)]
pub enum Progress {
    None,
    FlagTaken,
    Finished,
}

impl Course {
    /// Lays out the race on `terrain`: the seed's circuit, or a lap (or a
    /// there-and-back) out of its road network, or - on a seed with neither,
    /// which no seed tried so far has been - a plain ring round the arena's
    /// centre, so a course always comes back.
    ///
    /// The start line and every checkpoint sit on the route's centreline, and
    /// the last checkpoint is the finish: the start line again on a lap, the
    /// far end of the road on a there-and-back. Nothing here is random - the
    /// circuit is already a pure function of the seed.
    pub fn generate(terrain: &Terrain) -> Self {
        let route = route::plan(terrain).unwrap_or_else(route::fallback_ring);
        Self::on_route(route, terrain)
    }

    /// The race laid out along `route`.
    fn on_route(route: Route, terrain: &Terrain) -> Self {
        let start_s = GRID_DEPTH;
        let jumps = jump_spans(&route, terrain);
        let (over, levels) = level_spans(&route, terrain);
        let flags = checkpoint_stops(&route, start_s)
            .into_iter()
            .map(|s| {
                // Not on a jump's ramps or over its gap, where a flying car
                // would pass over it: just past the landing instead.
                let s = jumps
                    .iter()
                    .map(|&(from, to)| (from + JUMP_RUN_UP - 16.0, to + JUMP_FLAG_CLEAR))
                    .find(|&(from, to)| s > from && s < to)
                    .map_or(s, |(_, to)| to);
                // Nor where the lap passes over itself: just past it.
                let s = levels
                    .iter()
                    .find(|&&(from, to)| s > from && s < to)
                    .map_or(s, |&(_, to)| to);
                let (at, dir) = route.at(s);
                Flag {
                    pos: Vec3::new(at.x, terrain.road_height(at, dir), at.y),
                    split: None,
                    route_s: s,
                }
            })
            .collect();

        let (start_xz, forward) = route.at(start_s);
        Self {
            flags,
            next: 0,
            start: Vec3::new(
                start_xz.x,
                terrain.road_height(start_xz, forward) + 1.1,
                start_xz.y,
            ),
            start_heading: crate::vehicle::heading_towards(forward.x, forward.y),
            route,
            start_s,
            jumps,
            over,
        }
    }

    /// Where CPU driver `index` starts, and which way it faces: in staggered
    /// pairs on the road behind the start line, so a whole fleet never spawns
    /// stacked on top of itself.
    pub fn grid_slot(&self, terrain: &Terrain, index: usize) -> (Vec3, f32) {
        let side = if index.is_multiple_of(2) { 1.0 } else { -1.0 };
        let back = ((index / 2) as f32 + 1.0) * GRID_ROW;
        let (centre, forward) = self.route.at(self.start_s - back);
        let right = Vec2::new(-forward.y, forward.x);
        let (xz, heading) = (
            centre + right * GRID_LANE * side,
            crate::vehicle::heading_towards(forward.x, forward.y),
        );
        (
            Vec3::new(xz.x, terrain.road_height(xz, forward) + 1.1, xz.y),
            heading,
        )
    }

    /// What a driver at `pos` hunting flag `next` needs to stay on the road:
    /// where to aim, `lookahead` metres further along it, and how the road
    /// turns over the next [`TURN_STEPS`] x [`TURN_STEP`] metres. `None` when
    /// there is no such checkpoint.
    ///
    /// The aim never runs past the flag itself, so a driver that overshoots is
    /// pointed back at it rather than on down the road. The turns look past the
    /// flag, though: a hairpin just beyond a checkpoint is still one to slow
    /// down for.
    pub fn route_guide(
        &self,
        pos: Vec2,
        next: usize,
        lookahead: f32,
        offset: f32,
    ) -> Option<RouteGuide> {
        let route = &self.route;
        let flag = self.flags.get(next)?;
        let (from, behind) = match next {
            0 => (self.start_s, GRID_SLACK),
            _ => (self.flags[next - 1].route_s, ROUTE_SLACK),
        };
        let s = route.nearest(pos, from - behind, flag.route_s + ROUTE_SLACK);

        let mut turns = [0.0; TURN_STEPS];
        let mut heading = route.at(s).1;
        for (i, turn) in turns.iter_mut().enumerate() {
            let ahead = route.at(s + (i + 1) as f32 * TURN_STEP).1;
            *turn = heading.dot(ahead).clamp(-1.0, 1.0).acos();
            heading = ahead;
        }

        // On a lap the next gate spans the road, so a driver may aim on past
        // it; on a there-and-back the turnaround must not be cut.
        let aim_s = if route.is_closed() {
            s + lookahead
        } else {
            (s + lookahead).min(flag.route_s)
        };
        let (aim, aim_dir) = route.at(aim_s);
        let (here, dir) = route.at(s);
        let right = Vec2::new(-dir.y, dir.x);
        Some(RouteGuide {
            aim: aim + Vec2::new(-aim_dir.y, aim_dir.x) * offset,
            turns,
            dir,
            lateral: (pos - here).dot(right),
        })
    }

    /// Where a driver hunting checkpoint `next` from `pos` should be put back
    /// down after a crash: on the centreline a few metres back from where it
    /// got to, facing along the road. `None` on a course with no checkpoints.
    pub fn track_spot(&self, pos: Vec2, next: usize) -> Option<(Vec2, f32)> {
        let route = &self.route;
        let next = next.min(self.flags.len().saturating_sub(1));
        let lo = if next == 0 {
            self.start_s - GRID_SLACK
        } else {
            self.flags[next - 1].route_s
        };
        let s = (route.nearest(pos, lo, self.flags.get(next)?.route_s) - 6.0).max(lo);
        // Never on a jump's run-up: from there it cannot be cleared.
        let s = self
            .jumps
            .iter()
            .find(|&&(from, to)| s > from && s < to)
            .map_or(s, |&(from, _)| from);
        let (at, dir) = route.at(s);
        Some((at, crate::vehicle::heading_towards(dir.x, dir.y)))
    }

    pub fn finished(&self) -> bool {
        self.next >= self.flags.len()
    }

    /// The flag being hunted, or `None` once the course is complete.
    pub fn target(&self) -> Option<&Flag> {
        self.flags.get(self.next)
    }

    /// Whether a buggy at `pos` is close enough to flag `index` to take it.
    pub fn reached(&self, index: usize, pos: Vec3) -> bool {
        let Some(flag) = self.flags.get(index) else {
            return false;
        };
        let horizontal = Vec2::new(pos.x - flag.pos.x, pos.z - flag.pos.z).length();
        let vertical = (pos.y - flag.pos.y).abs();
        horizontal <= FLAG_PICKUP_RADIUS && vertical <= FLAG_PICKUP_HEIGHT
    }

    /// Tests the buggy against the active flag and advances the course.
    pub fn update(&mut self, buggy: Vec3, clock: f32) -> Progress {
        if !self.reached(self.next, buggy) {
            return Progress::None;
        }

        self.flags[self.next].split = Some(clock);
        self.next += 1;
        if self.finished() {
            Progress::Finished
        } else {
            Progress::FlagTaken
        }
    }
}

#[cfg(test)]
mod tests;
