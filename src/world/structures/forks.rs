//! Forks: side roads leaving the circuit, as if it had been laid over an
//! existing road network, each closed off a little way in.
//!
//! A fork leaves a straight-ish stretch of the circuit at a shallow angle (a
//! Y, the way two roads part) or square (a T). Where a network road passes
//! within reach, the side road runs on to join it, so it reads as part of the
//! country's own roads; otherwise it bends away out of sight. Either way it is
//! closed where it has just cleared the circuit's edge: a barrier across the
//! whole road and its verges - solid, see [`super::Walls`] - with boards, a
//! "road closed" sign, no-entry signs and a line of cones across the mouth,
//! all built by [`crate::civil`].

use macroquad::math::Vec2;

use super::*;
use crate::noise::Rng;
use crate::world::road_geometry::{self, Station};
use crate::world::Overlay;

/// Least distance from the circuit at which a side road meets a former road,
/// and keeps from it all the way along that road's line, in metres.
const FORMER_MEET: f32 = 55.0;
const FORMER_CLEAR: f32 = 45.0;
/// Spacing of the circuit stations tried as junctions, in sections.
const TRY_EVERY: usize = 9;
/// Least lap between two forks, in metres.
const FORK_SPACING: f32 = 260.0;
/// Clear lap either side of the start line, in metres.
const START_CLEAR: f32 = 220.0;
/// Clear lap either side of a tunnel or bridge, in metres.
const STRUCTURE_CLEAR: f32 = 90.0;
/// How far from a town a side road keeps, in metres.
const TOWN_CLEAR: f32 = 45.0;
/// Most the circuit may turn, in radians, over the stretch either side of a
/// junction: a fork reads best leaving a straight.
const MAX_TURN: f32 = 0.22;
/// Range of distance to a network road a side road runs on to join, in metres.
const JOIN_RANGE: (f32, f32) = (80.0, 300.0);
/// Length of a side road that joins nothing, in metres.
const FREE_LENGTH: f32 = 170.0;
/// Most a side road may sit above or below the natural ground, in metres.
const MAX_EARTHWORK: f32 = 6.0;
/// Closest a side road comes to the circuit past its own junction, in metres.
const CIRCUIT_CLEAR: f32 = 42.0;
/// How far past the circuit's edge a barrier stands, across the side road,
/// in metres.
const CLOSURE_CLEAR: f32 = 5.0;

const SALT: u64 = 0xF0_4C5D_00AD_C105;

/// One side road off the circuit, and where it is closed.
#[derive(Clone, Debug)]
pub(crate) struct Fork {
    /// Arc length of the junction along the circuit.
    pub(crate) s: f32,
    /// Its cross-sections, from the circuit's centreline outwards.
    pub(crate) sections: Vec<CrossSection>,
    /// Index into `sections` of the barrier.
    pub(crate) closure: usize,
    /// Whether it runs on to join a network road.
    pub(crate) joins: bool,
    /// Where cones stand along the circuit's edge, across the side road's
    /// mouth.
    pub(crate) cones: Vec<Vec2>,
}

impl Fork {
    /// The barrier's cross-section.
    pub(crate) fn closure(&self) -> &CrossSection {
        &self.sections[self.closure]
    }

    /// Whether `p` is within `margin` of the barrier.
    pub(crate) fn near_closure(&self, p: Vec2, margin: f32) -> bool {
        let c = self.closure();
        p.distance(c.pos) < c.extent + margin
    }
}

/// A side road ready to be added to the world: the fork, its stations and its
/// own stamp.
pub(crate) struct Spur {
    pub(crate) fork: Fork,
    pub(crate) stations: Vec<Vec2>,
    pub(crate) overlay: Overlay,
}

/// The circuit's forks. `circuit` is its stamped cross-sections, `network` the
/// network roads' centrelines and `former` the network roads left out for
/// coming too near the circuit (their routed polylines); `structures` and the
/// terrain's towns are kept clear of.
///
/// Side roads that rejoin the network come first: one that runs out along a
/// former road's own line, back to the junction it led to, reads as a road
/// the circuit cut, which is the whole point. Dead ends are tried for only
/// while the lap has fewer than [`GenParams::dead_ends`] (a lap with no
/// straight to spare may still get none), and never more than
/// [`GenParams::max_forks`] in all.
///
/// [`GenParams::dead_ends`]: crate::world::GenParams::dead_ends
/// [`GenParams::max_forks`]: crate::world::GenParams::max_forks
pub(crate) fn plan(
    terrain: &Terrain,
    circuit: &[CrossSection],
    structures: &[Structure],
    network: &[Vec<Vec2>],
    former: &[Vec<Vec2>],
) -> Vec<Spur> {
    let n = circuit.len();
    if n < 64 {
        return Vec::new();
    }
    let along = crate::world::settlements::arc_lengths(circuit);
    let length = along[n - 1];
    let mut candidates: Vec<usize> = (0..n - 1)
        .step_by(TRY_EVERY)
        .filter(|&i| {
            let s = along[i];
            s > START_CLEAR
                && s < length - START_CLEAR
                && structures
                    .iter()
                    .all(|st| s < st.start - STRUCTURE_CLEAR || s > st.end + STRUCTURE_CLEAR)
                && !terrain.in_town(circuit[i].pos, 70.0)
                && !terrain.in_feature(circuit[i].pos, 60.0)
                && i >= 15
                && i + 15 < n
                && circuit[i - 15]
                    .normal
                    .angle_between(circuit[i + 15].normal)
                    .abs()
                    < MAX_TURN
        })
        .collect();
    let mut rng = Rng::new(terrain.seed ^ SALT);
    for i in (1..candidates.len()).rev() {
        let j = (rng.next_u64() % (i as u64 + 1)) as usize;
        candidates.swap(i, j);
    }

    let circuit_points: Vec<Vec2> = circuit.iter().step_by(2).map(|c| c.pos).collect();
    let clearance = |p: Vec2| {
        circuit_points
            .iter()
            .map(|c| c.distance(p))
            .fold(f32::INFINITY, f32::min)
    };
    let former: Vec<Vec<(Vec2, f32)>> = former
        .iter()
        .map(|line| {
            densify(line, 8.0)
                .into_iter()
                .map(|p| (p, clearance(p)))
                .collect()
        })
        .collect();
    let context = Context {
        terrain,
        circuit,
        network,
        former: &former,
        circuit_points: &circuit_points,
    };
    let mut spurs: Vec<Spur> = Vec::new();
    for (free, &i) in [false, true]
        .into_iter()
        .flat_map(|free| candidates.iter().map(move |i| (free, i)))
    {
        let params = terrain.generation();
        if spurs.len() >= params.max_forks || (free && spurs.len() >= params.dead_ends) {
            break;
        }
        let s = along[i];
        if spurs.iter().any(|spur| {
            let gap = (spur.fork.s - s).abs();
            gap.min(length - gap) < FORK_SPACING
        }) {
            continue;
        }
        let first_side = if rng.next_f32() < 0.5 { 1.0 } else { -1.0 };
        let shallow = rng.range(30.0, 46.0).to_radians();
        'tries: for side in [first_side, -first_side] {
            for angle in [shallow, std::f32::consts::FRAC_PI_2] {
                if let Some(spur) = context.try_spur(i, s, side, angle, free) {
                    let clear_of_others = spurs.iter().all(|other| {
                        spur.stations
                            .iter()
                            .all(|p| other.stations.iter().all(|q| p.distance(*q) > 50.0))
                    });
                    if clear_of_others {
                        spurs.push(spur);
                        break 'tries;
                    }
                }
            }
        }
    }
    spurs.sort_by(|a, b| a.fork.s.total_cmp(&b.fork.s));
    spurs
}

/// What every side road is fitted against.
struct Context<'a> {
    terrain: &'a Terrain,
    circuit: &'a [CrossSection],
    network: &'a [Vec<Vec2>],
    /// The former roads, densified, each point with its distance from the
    /// circuit.
    former: &'a [Vec<(Vec2, f32)>],
    /// Every other circuit section's centre, for clearance checks.
    circuit_points: &'a [Vec2],
}

impl Context<'_> {
    /// Where a side road leaving `j` along `dir` would run to join the
    /// network, and the height it arrives at: along a former road's own line
    /// back to where it led, or straight to the nearest network road.
    fn join(&self, j: Vec2, dir: Vec2) -> Option<(Vec<Vec2>, f32)> {
        let ahead = |p: Vec2| {
            let d = p.distance(j);
            d > JOIN_RANGE.0 && d < JOIN_RANGE.1 && (p - j).normalize_or_zero().dot(dir) > 0.6
        };
        let lead_in = |p: Vec2| -> Vec<Vec2> {
            let control = j + dir * j.distance(p) * 0.45;
            (0..=16)
                .map(|k| {
                    let t = k as f32 / 16.0;
                    j * (1.0 - t) * (1.0 - t) + control * 2.0 * t * (1.0 - t) + p * t * t
                })
                .collect()
        };
        // A former road: meet it well clear of the circuit, then follow it to
        // whichever end it reaches without coming back near.
        let mut best: Option<(f32, Vec<Vec2>)> = None;
        for line in self.former {
            for (k, &(p, clear)) in line.iter().enumerate() {
                let nearer = best.as_ref().is_none_or(|b| p.distance(j) < b.0);
                if clear < FORMER_MEET || !nearer || !ahead(p) {
                    continue;
                }
                let tails: [Vec<(Vec2, f32)>; 2] = [
                    line[k + 1..].to_vec(),
                    line[..k].iter().rev().copied().collect(),
                ];
                let tail = tails
                    .into_iter()
                    .filter(|tail| tail.len() >= 4 && tail.iter().all(|&(_, c)| c >= FORMER_CLEAR))
                    .max_by_key(Vec::len);
                if let Some(tail) = tail {
                    let mut path = lead_in(p);
                    path.extend(tail.iter().map(|&(q, _)| q));
                    best = Some((p.distance(j), path));
                }
            }
        }
        if let Some((_, path)) = best {
            let end = *path.last()?;
            return Some((path, self.terrain.height(end.x, end.y)));
        }
        let target = self
            .network
            .iter()
            .flatten()
            .copied()
            .filter(|&p| ahead(p))
            .min_by(|a, b| a.distance(j).total_cmp(&b.distance(j)))?;
        Some((lead_in(target), self.terrain.height(target.x, target.y)))
    }

    /// A side road leaving circuit section `i` by `side` at `angle` to the
    /// circuit's direction, or `None` if it would not fit. One that joins
    /// nothing is tried only if `free`.
    fn try_spur(&self, i: usize, s: f32, side: f32, angle: f32, free: bool) -> Option<Spur> {
        let Self {
            terrain,
            circuit,
            circuit_points,
            ..
        } = *self;
        let junction = &circuit[i];
        let tangent = (circuit[i + 1].pos - circuit[i - 1].pos).normalize_or_zero();
        let outward = junction.normal * side;
        let dir = tangent * angle.cos() + outward * angle.sin();
        let j = junction.pos;

        let joined = if free { None } else { Some(self.join(j, dir)?) };
        let joins = joined.is_some();
        let (rough, end_height) = match joined {
            Some((path, height)) => (path, Some(height)),
            None => {
                // Bend further away from the circuit as it goes.
                let away = Vec2::from_angle(side * 0.4).rotate(dir);
                let bent = if away.dot(outward) > dir.dot(outward) {
                    away
                } else {
                    Vec2::from_angle(-side * 0.4).rotate(dir)
                };
                let (end, control) = (j + bent * FREE_LENGTH, j + dir * FREE_LENGTH * 0.5);
                let path = (0..=24)
                    .map(|k| {
                        let t = k as f32 / 24.0;
                        j * (1.0 - t) * (1.0 - t) + control * 2.0 * t * (1.0 - t) + end * t * t
                    })
                    .collect();
                (path, None)
            }
        };

        // Clear of the rest of the circuit, of water and of the towns.
        let mut u = 0.0;
        for pair in rough.windows(2) {
            u += pair[0].distance(pair[1]);
            let p = pair[1];
            let needed = (u * angle.sin() * 0.7).min(CIRCUIT_CLEAR);
            if u > 20.0 && circuit_points.iter().any(|c| c.distance(p) < needed) {
                return None;
            }
            if wet(terrain, p) {
                return None;
            }
            // Every couple of metres along the way, not only at its points,
            // so a bale or a crate between two of them is not run over.
            let steps = (pair[0].distance(p) / 2.0).ceil().max(1.0) as usize;
            if (1..=steps)
                .any(|k| terrain.in_built_up(pair[0].lerp(p, k as f32 / steps as f32), TOWN_CLEAR))
            {
                return None;
            }
        }

        let stations: Vec<Station> =
            road_geometry::spur_stations(terrain, &rough, junction.height, end_height);
        if stations.len() < 8 {
            return None;
        }
        // No deep cut or tall fill: a side road is a modest thing.
        let mut u = 0.0;
        for (k, st) in stations.iter().enumerate() {
            if k > 0 {
                u += st.pos.distance(stations[k - 1].pos);
            }
            let ground = terrain.natural_height(st.pos.x, st.pos.y);
            if u > 25.0 && (st.height - ground).abs() > MAX_EARTHWORK {
                return None;
            }
        }

        let mut overlay = Overlay::new();
        let sections = road_geometry::stamp_spur(terrain, &stations, &mut overlay);
        let closure = closure_at(&sections, circuit_points)?;
        if closure + 4 >= sections.len() {
            return None;
        }
        let cones = mouth_cones(circuit, i, &[side], &sections[..closure]);
        Some(Spur {
            fork: Fork {
                s,
                sections,
                closure,
                joins,
                cones,
            },
            stations: stations.iter().map(|st| st.pos).collect(),
            overlay,
        })
    }
}

/// Where across `sections` - a side road's, from the circuit outwards - its
/// barrier stands: the first section where the side road's near edge has
/// just cleared the circuit's, a point at its edge on the circuit's side a
/// few metres beyond the circuit's edge. `circuit_points` are the circuit's
/// section centres.
pub(super) fn closure_at(sections: &[CrossSection], circuit_points: &[Vec2]) -> Option<usize> {
    let reach = HALF_WIDTH + road_geometry::SHOULDER + CLOSURE_CLEAR;
    // The barrier's wall runs out past the verges (see
    // `Structures::build_walls`): its ends must stay off the circuit too.
    sections.iter().position(|section| {
        [1.0f32, -1.0].iter().all(|&edge| {
            let corner = section.pos + section.normal * (HALF_WIDTH * edge);
            let wall_end = section.pos + section.normal * ((section.extent + 1.0) * edge);
            circuit_points.iter().all(|c| {
                c.distance(corner) > reach
                    && c.distance(wall_end) > HALF_WIDTH + road_geometry::SHOULDER + 1.5
            })
        })
    })
}

/// Cones along the circuit's edge, on `sides` of it, near circuit section
/// `i`, wherever it runs across the carriageway of `mouth` - a side road's
/// sections short of its barrier.
pub(super) fn mouth_cones(
    circuit: &[CrossSection],
    i: usize,
    sides: &[f32],
    mouth: &[CrossSection],
) -> Vec<Vec2> {
    let on_spur = |p: Vec2| {
        mouth.iter().any(|q| {
            let offset = p - q.pos;
            offset.dot(q.normal).abs() < HALF_WIDTH
                && offset.dot(q.normal.perp()).abs() < road_geometry::CROSS_SECTION_STEP * 0.6
        })
    };
    (i.saturating_sub(40)..(i + 40).min(circuit.len()))
        .step_by(2)
        .flat_map(|k| {
            sides
                .iter()
                .map(move |&side| circuit[k].pos + circuit[k].normal * (side * (HALF_WIDTH + 0.9)))
        })
        .filter(|&p| on_spur(p))
        .collect()
}

/// `line` with points added so none are more than `step` apart.
fn densify(line: &[Vec2], step: f32) -> Vec<Vec2> {
    let mut out = Vec::new();
    for pair in line.windows(2) {
        let count = (pair[0].distance(pair[1]) / step).ceil().max(1.0) as usize;
        for k in 0..count {
            out.push(pair[0].lerp(pair[1], k as f32 / count as f32));
        }
    }
    out.extend(line.last());
    out
}
