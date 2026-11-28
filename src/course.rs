//! Course layout and race timing.
//!
//! A course is a run of flags laid out from the world seed, so the same seed
//! always gives the same circuit on the same terrain. Flags must be taken in
//! order; each one lights up a beacon you can see from a long way off.
//!
//! There are two [`Mode`]s. A flag rally scatters the flags on a ring over open
//! country. A road race lays everything - the start grid and every checkpoint -
//! along a [`Route`] picked out of the road network instead, so the whole race
//! is run on tarmac.

use macroquad::math::{Quat, Vec2, Vec3};

use crate::config::{FLAG_PICKUP_HEIGHT, FLAG_PICKUP_RADIUS, WATER_LEVEL};
use crate::noise::Rng;
use crate::route::{self, Route};
use crate::terrain::Terrain;

/// Which kind of race a course is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Mode {
    /// Flags on a ring over open country.
    #[default]
    Flags,
    /// A race against CPU drivers through checkpoint gates round the circuit.
    Road,
}

impl Mode {
    pub fn next(self) -> Self {
        match self {
            Mode::Flags => Mode::Road,
            Mode::Road => Mode::Flags,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Flags => "FLAG RALLY",
            Mode::Road => "ROAD RACE",
        }
    }

    pub fn tagline(self) -> &'static str {
        match self {
            Mode::Flags => "collect every flag, in order, as fast as you can",
            Mode::Road => "race the field round the circuit, through every gate",
        }
    }

    /// What the things being collected are called.
    pub fn target(self) -> &'static str {
        match self {
            Mode::Flags => "flag",
            Mode::Road => "checkpoint",
        }
    }
}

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
    /// How far along the course's [`Route`] this flag sits, in metres. `0.0`
    /// when the course has no route.
    pub route_s: f32,
}

pub struct Course {
    pub mode: Mode,
    pub flags: Vec<Flag>,
    /// Index of the flag currently being hunted.
    pub next: usize,
    /// Where the buggy starts, and which way it faces.
    pub start: Vec3,
    pub start_heading: f32,
    /// The road the race is run on, for a road race.
    pub route: Option<Route>,
    /// Where the start line sits along `route`, in metres.
    pub start_s: f32,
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
    /// Lays out a course of the given kind for `seed` on `terrain`.
    ///
    /// A road race needs a network with something worth racing on; a seed
    /// whose roads give none falls back to a flag rally, so a course always
    /// comes back. Check [`Course::mode`] to see which one you got.
    pub fn generate_for(mode: Mode, seed: u64, terrain: &Terrain) -> Self {
        match mode {
            Mode::Flags => Self::generate(seed, terrain),
            Mode::Road => {
                Self::generate_road(terrain).unwrap_or_else(|| Self::generate(seed, terrain))
            }
        }
    }

    /// Lays out a road race on `terrain`'s road network, or `None` if the
    /// network has no lap or run long enough to race.
    ///
    /// The start line and every checkpoint sit on the route's centreline, and
    /// the last checkpoint is the finish: the start line again on a lap, the
    /// far end of the road on a there-and-back. Nothing here is random - the
    /// road network is already a pure function of the seed.
    pub fn generate_road(terrain: &Terrain) -> Option<Self> {
        let route = route::plan(terrain)?;
        let start_s = GRID_DEPTH;

        let flags = checkpoint_stops(&route, start_s)
            .into_iter()
            .map(|s| {
                let at = route.at(s).0;
                Flag {
                    pos: Vec3::new(at.x, terrain.height(at.x, at.y), at.y),
                    split: None,
                    route_s: s,
                }
            })
            .collect();

        let (start_xz, forward) = route.at(start_s);
        Some(Self {
            mode: Mode::Road,
            flags,
            next: 0,
            start: Vec3::new(
                start_xz.x,
                terrain.height(start_xz.x, start_xz.y) + 1.1,
                start_xz.y,
            ),
            start_heading: crate::vehicle::heading_towards(forward.x, forward.y),
            route: Some(route),
            start_s,
        })
    }

    /// Where CPU driver `index` starts, and which way it faces: fanned out
    /// sideways from the player on a flag rally, and in staggered pairs on the
    /// road behind the start line in a road race, so a whole fleet never
    /// spawns stacked on top of itself.
    pub fn grid_slot(&self, terrain: &Terrain, index: usize) -> (Vec3, f32) {
        let side = if index.is_multiple_of(2) { 1.0 } else { -1.0 };
        let (xz, heading) = match &self.route {
            Some(route) => {
                let back = ((index / 2) as f32 + 1.0) * GRID_ROW;
                let (centre, forward) = route.at(self.start_s - back);
                let right = Vec2::new(-forward.y, forward.x);
                (
                    centre + right * GRID_LANE * side,
                    crate::vehicle::heading_towards(forward.x, forward.y),
                )
            }
            None => {
                let right = Quat::from_rotation_y(self.start_heading) * Vec3::X;
                let lane = ((index / 2) as f32 + 1.0) * 4.0 * side;
                let at = self.start + right * lane;
                (Vec2::new(at.x, at.z), self.start_heading)
            }
        };
        (
            Vec3::new(xz.x, terrain.height(xz.x, xz.y) + 1.1, xz.y),
            heading,
        )
    }

    /// What a driver at `pos` hunting flag `next` needs to stay on the road:
    /// where to aim, `lookahead` metres further along it, and how the road
    /// turns over the next [`TURN_STEPS`] x [`TURN_STEP`] metres. `None` when
    /// the course has no route (or no such flag) and the driver should just
    /// head for the flag.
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
        let route = self.route.as_ref()?;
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
    /// down after a crash on a road race: on the centreline a few metres back
    /// from where it got to, facing along the road. `None` off a road race.
    pub fn track_spot(&self, pos: Vec2, next: usize) -> Option<(Vec2, f32)> {
        let route = self.route.as_ref()?;
        let next = next.min(self.flags.len().saturating_sub(1));
        let lo = if next == 0 {
            self.start_s - GRID_SLACK
        } else {
            self.flags[next - 1].route_s
        };
        let s = route.nearest(pos, lo, self.flags.get(next)?.route_s) - 6.0;
        let (at, dir) = route.at(s.max(lo));
        Some((at, crate::vehicle::heading_towards(dir.x, dir.y)))
    }

    /// Lays out a circuit for `seed` on `terrain`.
    ///
    /// Flags are spaced around a jittered ring so the route always comes back to
    /// where it started, then each one is nudged to a spot that is out of the
    /// water and not on a cliff face - a flag you cannot stop at is no fun.
    pub fn generate(seed: u64, terrain: &Terrain) -> Self {
        let mut rng = Rng::new(seed ^ 0x00C0_1152);
        let count = 8 + (rng.next_u64() % 5) as usize;
        let mean_radius = rng.range(150.0, 240.0);
        let phase = rng.range(0.0, std::f32::consts::TAU);

        let mut flags = Vec::with_capacity(count);
        for i in 0..count {
            let even = i as f32 / count as f32 * std::f32::consts::TAU;
            // Jitter stays inside half a segment so the ring never doubles back
            // on itself and the route reads as a loop.
            let angle = phase + even + rng.range(-0.4, 0.4) * std::f32::consts::TAU / count as f32;
            let radius = mean_radius * rng.range(0.72, 1.3);
            let ideal = Vec2::new(angle.sin() * radius, angle.cos() * radius);
            flags.push(Flag {
                pos: place_flag(terrain, ideal, &mut rng),
                split: None,
                route_s: 0.0,
            });
        }

        // Start just short of the first flag, facing it, on drivable ground.
        let first = flags[0].pos;
        let inward = -Vec2::new(first.x, first.z).normalize_or_zero();
        let start_xz = Vec2::new(first.x, first.z) + inward * 45.0;
        let start = place_start(terrain, start_xz, &mut rng);
        let to_first = Vec2::new(first.x - start.x, first.z - start.z);

        Self {
            mode: Mode::Flags,
            flags,
            next: 0,
            start: start + Vec3::Y * 1.1,
            start_heading: crate::vehicle::heading_towards(to_first.x, to_first.y),
            route: None,
            start_s: 0.0,
        }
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

/// What a candidate site has to satisfy.
struct Siting {
    /// Minimum height above the water plane, in metres.
    clearance: f32,
    /// Steepness at or below which the search stops looking.
    good_enough: f32,
    attempts: u32,
    /// How far the search wanders per attempt.
    spread: f32,
}

/// Somewhere to plant a flag: dry, and flat enough to stop at.
fn place_flag(terrain: &Terrain, ideal: Vec2, rng: &mut Rng) -> Vec3 {
    place(
        terrain,
        ideal,
        rng,
        Siting {
            clearance: 2.5,
            good_enough: 0.30,
            attempts: 48,
            spread: 2.2,
        },
    )
}

/// Somewhere to start: much stricter than a flag.
///
/// The buggy is dropped here and left to settle through a three second
/// countdown with the controls locked. On a slope it simply slides, and on a
/// lake shore it slides *in* - so the start line demands genuinely flat ground
/// well clear of the water, and is allowed to wander further to find it.
fn place_start(terrain: &Terrain, ideal: Vec2, rng: &mut Rng) -> Vec3 {
    place(
        terrain,
        ideal,
        rng,
        Siting {
            clearance: 7.0,
            good_enough: 0.10,
            attempts: 90,
            spread: 3.4,
        },
    )
}

/// Finds a spot near `ideal` meeting `siting` as closely as it can.
///
/// Candidates are scored rather than filtered, so the search always returns
/// something: if the whole area is a lake or a cliff it still picks the least
/// bad option instead of dropping the buggy underwater.
fn place(terrain: &Terrain, ideal: Vec2, rng: &mut Rng, siting: Siting) -> Vec3 {
    /// How much worse a wet site counts as, in units of steepness. Well above
    /// the 0..1 steepness range, so dry land always wins.
    const WATER_PENALTY: f32 = 10.0;

    let score = |p: Vec2| {
        let mut score = terrain.steepness(p.x, p.y);
        let clearance = terrain.height(p.x, p.y) - WATER_LEVEL;
        if clearance < siting.clearance {
            // Ramp the penalty with depth so the search walks uphill out of a
            // lake rather than picking arbitrarily among wet candidates.
            score += WATER_PENALTY - clearance.min(siting.clearance);
        }
        score
    };

    let mut best = ideal;
    let mut best_score = score(ideal);

    for attempt in 1..siting.attempts {
        // Search outwards: progressively wider offsets from the ideal spot.
        let spread = attempt as f32 * siting.spread;
        let candidate = ideal + Vec2::new(rng.range(-spread, spread), rng.range(-spread, spread));
        let candidate_score = score(candidate);
        if candidate_score < best_score {
            best_score = candidate_score;
            best = candidate;
        }
        if best_score < siting.good_enough {
            break;
        }
    }

    Vec3::new(best.x, terrain.height(best.x, best.y), best.y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::road_geometry::{ROAD_BRIDGE, ROAD_FLAT};

    /// A seed whose roads close into a lap, so the road course is the lap kind.
    const SEED: u64 = 1;

    fn is_road(terrain: &Terrain, pos: Vec3) -> bool {
        (ROAD_FLAT..=ROAD_BRIDGE).contains(&terrain.surface_class(pos.x, pos.z))
    }

    #[test]
    fn a_road_race_is_laid_out_entirely_on_the_road() {
        let terrain = Terrain::new(SEED);
        let course = Course::generate_for(Mode::Road, SEED, &terrain);
        assert_eq!(course.mode, Mode::Road, "this seed should have a route");

        assert!(
            is_road(&terrain, course.start),
            "start line is off the road"
        );
        for (index, flag) in course.flags.iter().enumerate() {
            assert!(
                is_road(&terrain, flag.pos),
                "checkpoint {index} is off the road"
            );
        }
        // Tuning allows up to 12 CPU drivers; every grid slot must be on tarmac.
        for index in 0..12 {
            let (pos, _) = course.grid_slot(&terrain, index);
            assert!(is_road(&terrain, pos), "grid slot {index} is off the road");
        }
    }

    #[test]
    fn checkpoints_run_in_order_along_the_route() {
        let terrain = Terrain::new(SEED);
        let course = Course::generate_for(Mode::Road, SEED, &terrain);
        let route = course.route.as_ref().expect("a road race has a route");

        let mut previous = course.start_s;
        for flag in &course.flags {
            assert!(flag.route_s > previous, "checkpoints are out of order");
            previous = flag.route_s;
        }
        if route.is_closed() {
            // A lap finishes back on the start line.
            let last = course.flags.last().unwrap().pos;
            let gap = Vec2::new(last.x - course.start.x, last.z - course.start.z).length();
            assert!(gap < 1.0, "lap finishes {gap} m from the start line");
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_road_course() {
        let terrain = Terrain::new(SEED);
        let a = Course::generate_for(Mode::Road, SEED, &terrain);
        let b = Course::generate_for(Mode::Road, SEED, &terrain);
        assert_eq!(a.flags.len(), b.flags.len());
        for (x, y) in a.flags.iter().zip(&b.flags) {
            assert_eq!(x.pos, y.pos);
        }
        assert_eq!(a.start, b.start);
    }

    #[test]
    fn a_flag_rally_has_no_route_and_keeps_its_old_grid() {
        let terrain = Terrain::new(SEED);
        let course = Course::generate_for(Mode::Flags, SEED, &terrain);
        assert_eq!(course.mode, Mode::Flags);
        assert!(course.route.is_none());
        assert!(
            course.route_guide(Vec2::ZERO, 0, 20.0, 0.0).is_none(),
            "a flag rally has no road to aim along"
        );

        // Slot 0 sits four metres to the player's right, as it always has.
        let (pos, heading) = course.grid_slot(&terrain, 0);
        let right = Quat::from_rotation_y(course.start_heading) * Vec3::X;
        assert!((pos.x - (course.start.x + right.x * 4.0)).abs() < 1e-3);
        assert!((pos.z - (course.start.z + right.z * 4.0)).abs() < 1e-3);
        assert_eq!(heading, course.start_heading);
    }

    #[test]
    fn the_aim_never_runs_past_the_turnaround_of_a_there_and_back() {
        let course = course_over(out_and_back());
        let index = course
            .flags
            .iter()
            .position(|f| (f.route_s - 1000.0).abs() < 1e-3)
            .unwrap();

        // Sitting near the turnaround with a long lookahead: the aim stays on
        // the tip rather than pointing on back down the return leg.
        let aim = course
            .route_guide(Vec2::new(990.0, 0.0), index, 500.0, 0.0)
            .expect("a road race has a guide")
            .aim;
        assert!(aim.distance(Vec2::new(1000.0, 0.0)) < 1.0, "aimed at {aim}");
    }

    /// A road 1 km straight out along +x and back again, as a there-and-back
    /// route is: the same polyline twice.
    fn out_and_back() -> Route {
        Route::new(vec![Vec2::ZERO, Vec2::new(1000.0, 0.0), Vec2::ZERO], false).unwrap()
    }

    /// A course over `route` with flags at its checkpoint stops, no terrain.
    fn course_over(route: Route) -> Course {
        let flags = checkpoint_stops(&route, GRID_DEPTH)
            .into_iter()
            .map(|s| {
                let at = route.at(s).0;
                Flag {
                    pos: Vec3::new(at.x, 0.0, at.y),
                    split: None,
                    route_s: s,
                }
            })
            .collect();
        Course {
            mode: Mode::Road,
            flags,
            next: 0,
            start: Vec3::ZERO,
            start_heading: 0.0,
            route: Some(route),
            start_s: GRID_DEPTH,
        }
    }

    #[test]
    fn a_there_and_back_makes_its_turnaround_a_checkpoint() {
        let route = out_and_back();
        let stops = checkpoint_stops(&route, GRID_DEPTH);

        assert!(
            stops.iter().any(|&s| (s - 1000.0).abs() < 1e-3),
            "no checkpoint at the turnaround: {stops:?}"
        );
        assert!((stops.last().unwrap() - route.length()).abs() < 1e-3);

        // No two consecutive checkpoints may be close enough that taking one
        // takes the other too - which would skip the U-turn.
        for pair in stops.windows(2) {
            let (a, b) = (route.at(pair[0]).0, route.at(pair[1]).0);
            assert!(
                a.distance(b) > 2.0 * FLAG_PICKUP_RADIUS,
                "checkpoints at {} and {} overlap",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn a_driver_past_the_turnaround_aims_back_along_the_return_leg() {
        let course = course_over(out_and_back());
        let turn = course
            .flags
            .iter()
            .position(|f| (f.route_s - 1000.0).abs() < 1e-3)
            .unwrap();

        // 40 m back down the road from the tip, having taken the turnaround
        // checkpoint. The outbound leg is the same road at the same spot, so a
        // search that reached it would aim at a point behind the car.
        let aim = course
            .route_guide(Vec2::new(960.0, 0.0), turn + 1, 20.0, 0.0)
            .unwrap()
            .aim;
        assert!(aim.x < 960.0, "aimed back at the turnaround: {aim}");
    }

    #[test]
    fn modes_cycle() {
        assert_eq!(Mode::Flags.next(), Mode::Road);
        assert_eq!(Mode::Road.next(), Mode::Flags);
    }
}
