//! Set pieces and towns spliced into the routed lap.
//!
//! The routed loop ([`super::generate`]) is a tour of the country, kept to
//! gentle bends and grades. A race wants a few stretches that are anything
//! but, and towns whose streets the lap actually turns through, so once the
//! loop is chosen [`plan`] claims stretches of it and replaces each with a
//! designed path:
//!
//! - **Towns** ([`crate::world::settlements::plan_town`]): a street grid laid
//!   across the lap, which leaves its own line to run along the grid's
//!   avenues and turn down its cross streets on square, kerbed corners.
//! - **Switchbacks**: the lap climbs a cliff in a stack of tiers joined by
//!   hairpins, each tier on its own bench with a near-sheer band of rock
//!   between, and runs on along a ridge that falls gently away from the top.
//! - **A corkscrew**: a climb to a blind crest, then a sharp left-right (or
//!   right-left) dropping steeply away through both turns.
//! - **A hairpin**: the lap turns off up a spur, swings round a hairpin at
//!   its end and comes back down beside itself.
//!
//! The landforms under the set pieces do not have to exist already: each
//! carries a [`Sculpt`] raised into the ground before the lap is built on
//! it. Each stretch also carries [`Zone`]s that let the lap turn tighter,
//! climb steeper and blur its height profile less than the rest of the lap.
//! Every claim is checked against every other stretch of the lap - nothing
//! else may run through its ground or over its landform - and against every
//! other claim.

use macroquad::math::Vec2;

use crate::config::WATER_LEVEL;
use crate::terrain::Terrain;
use crate::world::settlements::{self, TownPlan};

mod pieces;
mod sculpt;
#[cfg(test)]
mod tests;
mod zone;

pub(crate) use sculpt::{apply as apply_sculpts, Sculpt};
pub(crate) use zone::{sided, smoothstep, Zone};

/// Spacing of the dense lap the claims are cut from, in metres.
pub(crate) const STEP: f32 = 4.0;
/// Spacing of the lap points tried as the start of a claim.
const TRY_EVERY: usize = 3;
/// Lap kept between two claims, at least, in metres.
const GAP: f32 = 80.0;
/// How close another stretch of the lap may come to a claim's path, at
/// least, in metres.
const CLEARANCE: f32 = 48.0;
/// Arc either side of a claim within which the lap is joining it anyway, and
/// is not held to [`CLEARANCE`].
const JOINING: f32 = 90.0;
/// Most another stretch of the lap may be lifted by a claim's landform.
const MAX_LIFT: f32 = 1.5;
/// How many towns a lap gets, at most.
const MAX_TOWNS: usize = 3;

/// What a set piece is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Hairpin,
    Corkscrew,
    Switchbacks,
}

impl Kind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Kind::Hairpin => "hairpin",
            Kind::Corkscrew => "corkscrew",
            Kind::Switchbacks => "switchbacks",
        }
    }
}

/// One set piece on the lap.
#[derive(Clone, Debug)]
pub(crate) struct Feature {
    pub(crate) kind: Kind,
    /// Where it is, and what it allows the lap.
    pub(crate) zone: Zone,
    /// How far it climbs or drops, in metres.
    pub(crate) height: f32,
    /// Hairpin bends in it.
    pub(crate) hairpins: usize,
}

/// The lap with its set pieces and towns spliced in, and everything the
/// world needs to build them.
#[derive(Default)]
pub(crate) struct Layout {
    /// A closed loop, [`STEP`] metres apart; the last point joins the first.
    pub(crate) points: Vec<Vec2>,
    pub(crate) zones: Vec<Zone>,
    pub(crate) features: Vec<Feature>,
    pub(crate) towns: Vec<TownPlan>,
    pub(crate) sculpts: Vec<Sculpt>,
}

impl Layout {
    /// How much the set pieces raise the ground at `p`, in metres.
    pub(crate) fn lift(&self, p: Vec2) -> f32 {
        self.sculpts.iter().map(|s| s.delta(p)).sum()
    }
}

/// The routed lap as a dense polyline, with arc lengths.
pub(crate) struct Lap {
    pub(crate) points: Vec<Vec2>,
    pub(crate) s: Vec<f32>,
}

impl Lap {
    pub(crate) fn new(points: &[Vec2]) -> Self {
        let points = crate::world::road_geometry::fit_closed(points, STEP);
        let mut s = vec![0.0];
        for pair in points.windows(2) {
            s.push(s.last().unwrap() + pair[0].distance(pair[1]));
        }
        Self { points, s }
    }

    pub(crate) fn len(&self) -> usize {
        self.points.len()
    }

    /// The first point at least `distance` along the lap past `i`, without
    /// running past its last point.
    pub(crate) fn ahead(&self, i: usize, distance: f32) -> Option<usize> {
        (i..self.len()).find(|&j| self.s[j] - self.s[i] >= distance)
    }

    /// The last point at least `distance` back along the lap from `i`.
    pub(crate) fn behind(&self, i: usize, distance: f32) -> Option<usize> {
        (0..=i).rev().find(|&j| self.s[i] - self.s[j] >= distance)
    }

    /// The lap points within `distance` of point `i` along the lap, going
    /// `forward` or back and round the loop past its ends, each with its
    /// distance from `i`.
    pub(crate) fn walk(&self, i: usize, distance: f32, forward: bool) -> Vec<(usize, f32)> {
        let n = self.len();
        let mut out = Vec::new();
        let (mut k, mut d) = (i, 0.0);
        for _ in 1..n {
            let next = if forward {
                (k + 1) % n
            } else {
                (k + n - 1) % n
            };
            d += self.points[k].distance(self.points[next]);
            if d > distance {
                break;
            }
            out.push((next, d));
            k = next;
        }
        out
    }

    /// The first point at least `chord` metres in a straight line from `i`,
    /// if the lap gets there within `1.6 * chord` of arc.
    pub(crate) fn chord(&self, i: usize, chord: f32) -> Option<usize> {
        let a = self.points[i];
        (i + 1..self.len())
            .take_while(|&j| self.s[j] - self.s[i] <= chord * 1.6)
            .find(|&j| self.points[j].distance(a) >= chord)
    }
}

/// A stretch of the lap claimed by a set piece or a town: lap points
/// `lo..=hi` are replaced by `path`, which starts at the first and ends at
/// the last.
pub(crate) struct Claim {
    pub(crate) lo: usize,
    pub(crate) hi: usize,
    pub(crate) path: Vec<Vec2>,
    /// The arc-length span of the original lap no other claim may touch -
    /// the replaced stretch and whatever else of the lap the claim builds
    /// on (a switchback's ridge, a corkscrew's climb).
    pub(crate) guard: (f32, f32),
    /// Spans of the original lap's arc length the claim's landform is meant
    /// to raise: a corkscrew's climb, the ridge behind a cliff.
    pub(crate) raises: Vec<(f32, f32)>,
    /// The ground no other stretch of the lap may run through.
    pub(crate) footprint: Zone,
    pub(crate) zones: Vec<Zone>,
    pub(crate) sculpt: Option<Sculpt>,
    pub(crate) feature: Option<Feature>,
    pub(crate) town: Option<TownPlan>,
    /// Higher is better.
    pub(crate) score: f32,
}

/// Claims stretches of the routed lap `points` for towns and set pieces and
/// splices them in. Every choice is seeded from the terrain seed and made in
/// a fixed order, so the same seed lays out the same lap.
pub(crate) fn plan(terrain: &Terrain, points: &[Vec2]) -> Layout {
    let lap = Lap::new(points);
    if lap.len() < 64 {
        return Layout {
            points: lap.points,
            ..Layout::default()
        };
    }
    // The big towns first, as they need the most room; then the set pieces;
    // then villages wherever there is still room.
    use settlements::Kind::{City, Town, Village};
    let order = [
        Plan::Town(City),
        Plan::Town(Town),
        Plan::Piece(Kind::Switchbacks),
        Plan::Piece(Kind::Hairpin),
        Plan::Piece(Kind::Corkscrew),
        Plan::Town(Village),
        Plan::Town(Village),
    ];
    let mut claims: Vec<Claim> = Vec::new();
    for step in order {
        let claim = match step {
            Plan::Town(kind) => {
                let towns = claims.iter().filter_map(|c| c.town.as_ref());
                if towns.clone().count() >= MAX_TOWNS
                    || (kind != Village && towns.clone().any(|t| t.kind == kind))
                {
                    continue;
                }
                let taken: Vec<String> = towns.map(|t| t.name.clone()).collect();
                best(terrain, &lap, &claims, &|i| {
                    settlements::plan_town(terrain, &lap, i, kind, &taken)
                })
            }
            Plan::Piece(kind) => best(terrain, &lap, &claims, &|i| {
                pieces::build(terrain, &lap, i, kind)
            }),
        };
        claims.extend(claim);
    }
    splice(lap, claims)
}

/// One step of [`plan`].
#[derive(Clone, Copy)]
enum Plan {
    Town(settlements::Kind),
    Piece(Kind),
}

/// The best-scoring claim `build` makes from any lap point that fits with
/// `claims`.
fn best(
    terrain: &Terrain,
    lap: &Lap,
    claims: &[Claim],
    build: &(dyn Fn(usize) -> Option<Claim> + Sync),
) -> Option<Claim> {
    // Candidates are tried on a few threads: each only reads, and the best
    // is chosen by score and then by lap position, so the pick does not
    // depend on scheduling.
    let starts: Vec<usize> = (1..lap.len() - 1).step_by(TRY_EVERY).collect();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let chunk = starts.len().div_ceil(threads).max(1);
    let found: Vec<Option<(usize, Claim)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = starts
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    let mut best: Option<(usize, Claim)> = None;
                    for &i in part {
                        let Some(claim) = build(i) else { continue };
                        if fits(terrain, lap, claims, &claim).is_err() {
                            continue;
                        }
                        if best
                            .as_ref()
                            .is_none_or(|(_, b)| claim.score.total_cmp(&b.score).is_gt())
                        {
                            best = Some((i, claim));
                        }
                    }
                    best
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("set piece planning thread panicked"))
            .collect()
    });
    found
        .into_iter()
        .flatten()
        .reduce(|a, b| {
            if b.1.score.total_cmp(&a.1.score).is_gt() {
                b
            } else {
                a
            }
        })
        .map(|(_, claim)| claim)
}

/// Whether `claim` can be built: on dry ground inside the arena, clear of
/// every other claim, and with no other stretch of the lap running through
/// its ground, too close to its path or over its landform - or why not.
fn fits(terrain: &Terrain, lap: &Lap, claims: &[Claim], claim: &Claim) -> Result<(), &'static str> {
    let n = lap.len();
    if claim.lo == 0 || claim.hi + 1 >= n || claim.lo >= claim.hi || claim.path.len() < 2 {
        return Err("ends");
    }
    let length = lap.s[n - 1];
    let (g0, g1) = claim.guard;
    if g0 < 0.0 || g1 > length {
        return Err("ends");
    }
    for other in claims {
        let apart = g1 + GAP <= other.guard.0 || g0 >= other.guard.1 + GAP;
        if !apart || claim.footprint.overlaps(&other.footprint, 40.0) {
            return Err("other claim");
        }
        // Neither may build its landform under the other's path or ground.
        let lifts = |sculpt: &Option<Sculpt>, points: &[Vec2]| {
            sculpt
                .as_ref()
                .is_some_and(|s| points.iter().any(|&p| s.delta(p) > MAX_LIFT))
        };
        let under = |a: &Claim, b: &Claim| {
            let path: Vec<Vec2> = b.path.iter().step_by(4).copied().collect();
            lifts(&a.sculpt, &path) || lifts(&a.sculpt, &area(&b.footprint))
        };
        // Nor may either's path run through the other's ground or beside
        // its path: a town has no landform to catch that by.
        let crosses = claim.path.iter().step_by(2).any(|&p| {
            other.footprint.contains(p, 20.0)
                || other
                    .path
                    .iter()
                    .step_by(2)
                    .any(|q| q.distance_squared(p) < CLEARANCE * CLEARANCE)
        });
        if crosses {
            return Err("path crosses another claim");
        }
        if under(claim, other) || under(other, claim) {
            return Err("landform under another");
        }
    }
    let lift = |p: Vec2| {
        claim.sculpt.as_ref().map_or(0.0, |s| s.delta(p))
            + claims
                .iter()
                .filter_map(|c| c.sculpt.as_ref())
                .map(|s| s.delta(p))
                .sum::<f32>()
    };
    let limit = terrain.field().height_residual().half_extent() - 150.0;
    for &p in claim.path.iter().step_by(2) {
        if p.x.abs() > limit || p.y.abs() > limit {
            return Err("arena");
        }
        if terrain.height(p.x, p.y) + lift(p) < WATER_LEVEL + 1.5 {
            return Err("water");
        }
    }
    let (lo, hi) = claim.footprint.bounds();
    let (lo, hi) = (lo - CLEARANCE, hi + CLEARANCE);
    let path: Vec<Vec2> = claim.path.iter().step_by(2).copied().collect();
    for (j, &p) in lap.points.iter().enumerate().step_by(2) {
        let s = lap.s[j];
        if s >= g0 && s <= g1 {
            continue;
        }
        let raised = claim.raises.iter().any(|&(a, b)| s >= a && s <= b);
        if let Some(sculpt) = claim.sculpt.as_ref().filter(|_| !raised) {
            if sculpt.delta(p) > MAX_LIFT {
                return Err("lifts the lap");
            }
        }
        if s > g0 - JOINING && s < g1 + JOINING {
            continue;
        }
        if p.cmplt(lo).any() || p.cmpgt(hi).any() {
            continue;
        }
        if claim.footprint.contains(p, 25.0)
            || path
                .iter()
                .any(|q| q.distance_squared(p) < CLEARANCE * CLEARANCE)
        {
            return Err("lap too close");
        }
    }
    Ok(())
}

/// The arc-length spans the lap points `walked` (from [`Lap::walk`]) cover,
/// split where they run round past the loop's ends.
pub(crate) fn spans(lap: &Lap, walked: &[(usize, f32)]) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    let mut prev: Option<usize> = None;
    for &(k, _) in walked {
        let s = lap.s[k];
        match (prev, out.last_mut()) {
            (Some(p), Some(span)) if p.abs_diff(k) == 1 => {
                span.0 = span.0.min(s);
                span.1 = span.1.max(s);
            }
            _ => out.push((s, s)),
        }
        prev = Some(k);
    }
    out
}

/// Points spread over `zone`'s box, for checking what lies under it.
fn area(zone: &Zone) -> Vec<Vec2> {
    const SAMPLES: usize = 6;
    (0..(SAMPLES + 1) * (SAMPLES + 1))
        .map(|k| {
            let t =
                Vec2::new((k % (SAMPLES + 1)) as f32, (k / (SAMPLES + 1)) as f32) / SAMPLES as f32;
            zone.world(Vec2::new(
                zone.u.0 + (zone.u.1 - zone.u.0) * t.x,
                zone.w.0 + (zone.w.1 - zone.w.0) * t.y,
            ))
        })
        .collect()
}

/// The lap with every claim's path in place of the stretch it replaces.
fn splice(lap: Lap, mut claims: Vec<Claim>) -> Layout {
    claims.sort_by_key(|c| c.lo);
    let mut layout = Layout::default();
    let mut next = 0;
    for claim in claims {
        layout.points.extend_from_slice(&lap.points[next..claim.lo]);
        layout.points.extend(claim.path);
        next = claim.hi + 1;
        layout.zones.extend(claim.zones);
        layout.features.extend(claim.feature);
        layout.towns.extend(claim.town);
        layout.sculpts.extend(claim.sculpt);
    }
    layout.points.extend_from_slice(&lap.points[next..]);
    // Joins can leave two points almost on top of each other.
    layout.points.dedup_by(|a, b| a.distance(*b) < 0.5);
    layout
}

/// `nodes` as a polyline every `step` metres, each interior node's corner
/// rounded into an arc of the radius given for it (`0.0` leaves it sharp).
/// A radius too big for the legs either side is cut down to fit.
pub(crate) fn round_corners(nodes: &[Vec2], radii: &[f32], step: f32) -> Vec<Vec2> {
    let n = nodes.len();
    let mut out = vec![nodes[0]];
    let push_line = |out: &mut Vec<Vec2>, to: Vec2| {
        let from = *out.last().unwrap();
        let count = (from.distance(to) / step).ceil().max(1.0) as usize;
        for k in 1..=count {
            out.push(from.lerp(to, k as f32 / count as f32));
        }
    };
    for i in 1..n - 1 {
        let (a, b, c) = (nodes[i - 1], nodes[i], nodes[i + 1]);
        let (din, dout) = ((b - a).normalize_or_zero(), (c - b).normalize_or_zero());
        let turn = din.perp_dot(dout).atan2(din.dot(dout));
        if radii[i] <= 0.0 || turn.abs() < 1e-3 {
            push_line(&mut out, b);
            continue;
        }
        let room = (b.distance(a) * 0.5).min(b.distance(c) * 0.5);
        let tangent = (radii[i] * (turn.abs() * 0.5).tan()).min(room);
        let radius = tangent / (turn.abs() * 0.5).tan();
        push_line(&mut out, b - din * tangent);
        let centre = b - din * tangent + din.perp() * radius * turn.signum();
        let count = ((radius * turn.abs()) / step).ceil().max(1.0) as usize;
        let from = out.last().copied().unwrap() - centre;
        for k in 1..=count {
            out.push(centre + Vec2::from_angle(turn * k as f32 / count as f32).rotate(from));
        }
    }
    push_line(&mut out, nodes[n - 1]);
    out
}
