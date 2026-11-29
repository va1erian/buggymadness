//! Town street grids: where a town's streets run, the way the lap turns
//! through them, and the side streets it leaves to be built.
//!
//! A town is laid out as a grid in a frame along the lap: avenues running
//! the way the lap does, cross streets square to them. The lap comes in
//! along one avenue and leaves along one, and between them it turns down a
//! cross street to another avenue once or twice - a jog of square, kerbed
//! corners, as a street circuit has. Every stretch of the grid the lap does
//! not take is a side street of its own, stamped and paved, and lined with
//! buildings like the lap itself.

use macroquad::math::Vec2;

use super::*;
use crate::world::circuit::features::{round_corners, smoothstep, Claim, Lap, Zone, STEP};
use crate::world::road_geometry::{self, CIRCUIT_MAX_GRADE};
use crate::world::Overlay;

/// Radius of the lap's corners where it turns from one street into another,
/// in metres.
pub(crate) const CORNER: f32 = 28.0;
/// Lap either side of the grid over which it runs onto its first avenue and
/// off its last, in metres.
const LEAD: f32 = 70.0;
/// Shortest side street worth building, in metres.
const SHORTEST: f32 = 30.0;
/// How far a side street keeps from any other stretch of the lap.
const LAP_CLEAR: f32 = 35.0;

const SALT: u64 = 0x57EE_7681_D000_0001;

impl Kind {
    /// Half the grid's length along the lap, and half its width across it.
    fn grid_half(self) -> Vec2 {
        match self {
            Kind::Village => Vec2::new(85.0, 70.0),
            Kind::Town => Vec2::new(130.0, 100.0),
            Kind::City => Vec2::new(185.0, 135.0),
        }
    }

    /// Spacing of the cross streets, and of the avenues.
    fn blocks(self) -> Vec2 {
        match self {
            Kind::Village => Vec2::new(80.0, 60.0),
            Kind::Town => Vec2::new(82.0, 66.0),
            Kind::City => Vec2::new(88.0, 70.0),
        }
    }

    /// Most the ground may rise and fall across the grid, in metres.
    fn max_relief(self) -> f32 {
        match self {
            Kind::Village => 28.0,
            Kind::Town => 34.0,
            Kind::City => 40.0,
        }
    }
}

/// A town's street grid and the lap's way through it.
#[derive(Clone, Debug)]
pub(crate) struct TownPlan {
    pub(crate) kind: Kind,
    pub(crate) name: String,
    /// The grid's frame and extent: `u` along the avenues, `w` along the
    /// cross streets.
    pub(crate) frame: Zone,
    /// `w` of each avenue, increasing.
    pub(crate) avenues: Vec<f32>,
    /// `u` of each cross street, increasing.
    pub(crate) cross: Vec<f32>,
    /// The corners of the lap's way through, in the frame, from where it
    /// comes in at one end of the grid to where it leaves at the other.
    pub(crate) track: Vec<Vec2>,
}

/// A side street of a town, ready to be added to the world.
pub(crate) struct Street {
    pub(crate) stations: Vec<Vec2>,
    pub(crate) sections: Vec<CrossSection>,
    pub(crate) overlay: Overlay,
}

/// A town of `kind` laid across the lap at point `i`, as a claim on the lap,
/// or `None` if the ground there will not take one. `taken` are the names
/// already used.
pub(crate) fn plan_town(
    terrain: &Terrain,
    lap: &Lap,
    i: usize,
    kind: Kind,
    taken: &[String],
) -> Option<Claim> {
    let (half, block) = (kind.grid_half(), kind.blocks());
    let n = lap.len();
    // Along the way the lap runs through, not the way it happens to wiggle
    // at this point: from where it is a little past the grid behind to
    // where it is a little past it ahead.
    let reach = half.x * 1.1;
    let centre = lap.points[i];
    let back = (0..i)
        .rev()
        .find(|&k| lap.points[k].distance(centre) >= reach)?;
    let ahead = (i..n).find(|&k| lap.points[k].distance(centre) >= reach)?;
    let axis = (lap.points[ahead] - lap.points[back]).normalize_or_zero();
    let frame = Zone::boxed(centre, axis, (-half.x, half.x), (-half.y, half.y));
    let inside = |k: usize| frame.contains(lap.points[k], 0.0);
    let (mut entry, mut exit) = (i, i);
    while entry > 0 && inside(entry - 1) {
        entry -= 1;
    }
    while exit + 1 < n && inside(exit + 1) {
        exit += 1;
    }
    if entry == 0 || exit + 1 == n || lap.s[exit] - lap.s[entry] > 4.0 * half.x {
        return None;
    }
    let (le, lx) = (
        frame.local(lap.points[entry]),
        frame.local(lap.points[exit]),
    );
    if (le.x + half.x).abs() > 8.0 || (lx.x - half.x).abs() > 8.0 {
        return None;
    }
    let score = ground_score(terrain, &frame, kind)?;

    // Avenues placed so both the way in and the way out sit near one.
    let wrap = |v: f32| v - (v / block.y).round() * block.y;
    let offset = le.y + wrap(lx.y - le.y) * 0.5;
    let avenues: Vec<f32> = (-8..=8)
        .map(|k| offset + k as f32 * block.y)
        .filter(|v| v.abs() <= half.y - 15.0)
        .collect();
    let nearest = |v: f32| {
        (0..avenues.len())
            .min_by(|&a, &b| (avenues[a] - v).abs().total_cmp(&(avenues[b] - v).abs()))
    };
    let (ae, ax) = (nearest(le.y)?, nearest(lx.y)?);
    let count = (2.0 * half.x / block.x).floor() as usize;
    let first = -half.x + (2.0 * half.x - (count.max(1) - 1) as f32 * block.x) * 0.5;
    let cross: Vec<f32> = (0..count).map(|m| first + m as f32 * block.x).collect();

    let mut rng = Rng::new(terrain.seed ^ SALT ^ (kind as u64 + 1).wrapping_mul(0x9E37_79B9));
    let mut name = town_name(&mut rng, kind);
    while taken.contains(&name) {
        name = town_name(&mut rng, kind);
    }
    let sequence: Vec<usize> = if ae != ax {
        vec![ae, ax]
    } else if kind == Kind::Village {
        vec![ae]
    } else {
        let sides = if rng.next_f32() < 0.5 {
            [1, -1]
        } else {
            [-1, 1]
        };
        let neighbour = sides
            .iter()
            .map(|&d| ae as i32 + d)
            .find(|&a| a >= 0 && (a as usize) < avenues.len())?;
        vec![ae, neighbour as usize, ae]
    };
    let jogs = sequence.len() - 1;
    if jogs > cross.len() {
        return None;
    }
    let turns: Vec<usize> = (1..=jogs)
        .map(|k| ((k * (cross.len() + 1)) as f32 / (jogs + 1) as f32).round() as usize - 1)
        .collect();
    if turns.windows(2).any(|t| t[0] >= t[1]) || turns.iter().any(|&m| m >= cross.len()) {
        return None;
    }
    let mut track = vec![Vec2::new(-half.x, avenues[sequence[0]])];
    for (k, &m) in turns.iter().enumerate() {
        track.push(Vec2::new(cross[m], avenues[sequence[k]]));
        track.push(Vec2::new(cross[m], avenues[sequence[k + 1]]));
    }
    track.push(Vec2::new(half.x, avenues[sequence[jogs]]));

    let lo = lap.behind(entry, LEAD)?;
    let hi = lap.ahead(exit, LEAD)?;
    let mut nodes = vec![lap.points[lo]];
    nodes.extend(track.iter().map(|&l| frame.world(l)));
    nodes.push(lap.points[hi]);
    // Running onto the grid and off it must not be a corner of its own.
    for (a, b) in [
        (nodes[0], nodes[1]),
        (nodes[nodes.len() - 2], nodes[nodes.len() - 1]),
    ] {
        if (b - a).normalize_or_zero().dot(axis) < 0.82 {
            return None;
        }
    }
    let mut radii = vec![CORNER; nodes.len()];
    let last = radii.len() - 1;
    for k in [0, 1, last - 1, last] {
        radii[k] = 0.0;
    }
    let path = round_corners(&nodes, &radii, STEP);
    let plan = TownPlan {
        kind,
        name,
        frame,
        avenues,
        cross,
        track,
    };
    let zone = Zone::boxed(
        centre,
        axis,
        (-half.x + 15.0, half.x - 15.0),
        (-half.y, half.y),
    )
    .allowing(CORNER - 3.0, CIRCUIT_MAX_GRADE, 8);
    Some(Claim {
        lo,
        hi,
        path,
        guard: (lap.s[lo], lap.s[hi]),
        raises: Vec::new(),
        footprint: Zone::boxed(
            centre,
            axis,
            (-half.x - 20.0, half.x + 20.0),
            (-half.y - 20.0, half.y + 20.0),
        ),
        zones: vec![zone],
        sculpt: None,
        feature: None,
        town: Some(plan),
        score: score + jogs as f32 * 0.5,
    })
}

/// How good the ground under `frame` is for a town, higher is better, or
/// `None` if it is wet or too rough for one at all.
fn ground_score(terrain: &Terrain, frame: &Zone, kind: Kind) -> Option<f32> {
    const SAMPLES: usize = 8;
    let (mut lowest, mut highest) = (f32::MAX, f32::MIN);
    let (mut steep, mut habitable, mut massif) = (0.0, 0.0, 0.0);
    let mut count = 0.0;
    for a in 0..=SAMPLES {
        for b in 0..=SAMPLES {
            let t = Vec2::new(a as f32, b as f32) / SAMPLES as f32;
            let l = Vec2::new(
                frame.u.0 + (frame.u.1 - frame.u.0) * t.x,
                frame.w.0 + (frame.w.1 - frame.w.0) * t.y,
            );
            let p = frame.world(l);
            if terrain.is_underwater(p.x, p.y) {
                return None;
            }
            let h = terrain.height(p.x, p.y);
            lowest = lowest.min(h);
            highest = highest.max(h);
            steep += terrain.steepness(p.x, p.y);
            habitable += habitability(terrain, p);
            massif += terrain.field().massif_at(p.x, p.y);
            count += 1.0;
        }
    }
    let relief = highest - lowest;
    if relief > kind.max_relief() {
        return None;
    }
    Some(
        10.0 - steep / count * 20.0 - relief * 0.12 + habitable / count * 2.0
            - massif / count * 20.0,
    )
}

/// One stretch of a grid line the lap does not take, in the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Run {
    from: Vec2,
    to: Vec2,
}

impl TownPlan {
    /// Every stretch of the grid the lap does not take, each running from a
    /// corner or crossing on the lap (where it has one) outwards.
    fn side_runs(&self) -> Vec<Run> {
        let (hu, hv) = (self.frame.u.1, self.frame.w.1);
        let legs: Vec<(Vec2, Vec2)> = self.track.windows(2).map(|p| (p[0], p[1])).collect();
        let on_leg = |p: Vec2| {
            legs.iter().any(|&(a, b)| {
                let (lo, hi) = (a.min(b) - Vec2::splat(0.5), a.max(b) + Vec2::splat(0.5));
                p.cmpge(lo).all() && p.cmple(hi).all()
            })
        };
        let mut lines: Vec<Vec<Vec2>> = Vec::new();
        for &v in &self.avenues {
            let mut stops = vec![-hu];
            stops.extend(&self.cross);
            stops.push(hu);
            lines.push(stops.into_iter().map(|u| Vec2::new(u, v)).collect());
        }
        for &u in &self.cross {
            let mut stops = vec![-hv];
            stops.extend(&self.avenues);
            stops.push(hv);
            lines.push(stops.into_iter().map(|v| Vec2::new(u, v)).collect());
        }
        let mut runs = Vec::new();
        for stops in lines {
            let mut start: Option<Vec2> = None;
            for pair in stops.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let taken = on_leg((a + b) * 0.5);
                if start.is_some() && (taken || on_leg(a)) {
                    runs.push(Run {
                        from: start.take().unwrap(),
                        to: a,
                    });
                }
                if !taken && start.is_none() {
                    start = Some(a);
                }
            }
            if let Some(from) = start {
                runs.push(Run {
                    from,
                    to: *stops.last().unwrap(),
                });
            }
        }
        // Each runs out from the lap, where it touches it.
        for run in &mut runs {
            if !on_leg(run.from) && on_leg(run.to) {
                std::mem::swap(&mut run.from, &mut run.to);
            }
        }
        runs.retain(|r| r.from.distance(r.to) >= SHORTEST);
        runs
    }
}

/// The side streets of `plan`, stamped, against the stamped circuit
/// `circuit`: every one meets the lap at the lap's own height and rides the
/// town's smoothed ground between, all by the one height function so two
/// side streets that cross agree where they meet.
pub(crate) fn lay(terrain: &Terrain, plan: &TownPlan, circuit: &[CrossSection]) -> Vec<Street> {
    let near: Vec<&CrossSection> = circuit
        .iter()
        .filter(|c| plan.frame.contains(c.pos, 60.0))
        .collect();
    let away: Vec<Vec2> = circuit
        .iter()
        .step_by(3)
        .filter(|c| !plan.frame.contains(c.pos, 15.0))
        .map(|c| c.pos)
        .collect();
    let ground = |p: Vec2| {
        let mut sum = 0.0;
        for dz in [-14.0, 0.0, 14.0] {
            for dx in [-14.0, 0.0, 14.0] {
                sum += terrain.natural_height(p.x + dx, p.y + dz);
            }
        }
        sum / 9.0
    };
    let height = |p: Vec2| {
        let Some((d, h)) = near
            .iter()
            .map(|c| (c.pos.distance(p), c.height))
            .min_by(|a, b| a.0.total_cmp(&b.0))
        else {
            return ground(p);
        };
        h + (ground(p) - h) * smoothstep((d - 14.0) / 40.0)
    };
    let mut streets = Vec::new();
    for run in plan.side_runs() {
        let (a, b) = (plan.frame.world(run.from), plan.frame.world(run.to));
        let count = (a.distance(b) / 8.0).ceil().max(2.0) as usize;
        let path: Vec<Vec2> = (0..=count)
            .map(|k| a.lerp(b, k as f32 / count as f32))
            .collect();
        let clear = path.iter().all(|&p| {
            !terrain.is_underwater(p.x, p.y)
                && away
                    .iter()
                    .all(|q| q.distance_squared(p) > LAP_CLEAR * LAP_CLEAR)
        });
        if !clear {
            continue;
        }
        let stations = road_geometry::street_stations(&path, &height);
        if stations.len() < 4 {
            continue;
        }
        let mut overlay = Overlay::new();
        let sections = road_geometry::stamp_street(terrain, &stations, &mut overlay);
        streets.push(Street {
            stations: stations.iter().map(|s| s.pos).collect(),
            sections,
            overlay,
        });
    }
    streets
}
