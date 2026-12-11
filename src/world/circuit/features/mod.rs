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
use crate::world::caves::CaveSite;
use crate::world::settlements::{self, TownPlan};

mod cave;
mod fit;
mod lap;
mod pieces;
mod sculpt;
#[cfg(test)]
mod tests;
mod zone;

pub(crate) use cave::bore_lift;
use fit::best;
pub(crate) use lap::{round_corners, spans, Lap};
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

/// What a set piece is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Hairpin,
    Corkscrew,
    Switchbacks,
    /// A massif the lap tunnels through, with caverns inside.
    Cave,
}

impl Kind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Kind::Hairpin => "hairpin",
            Kind::Corkscrew => "corkscrew",
            Kind::Switchbacks => "switchbacks",
            Kind::Cave => "cave",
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
    /// A cave's look, and the massif its lap runs under.
    pub(crate) cave: Option<CaveSite>,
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
    let layout = plan_with(terrain, points, true);
    // A cave is kept only if the lap's road, as its profile will come out
    // with every set piece in place, runs deep enough under its massif.
    if cave::holds(terrain, &layout) {
        layout
    } else {
        plan_with(terrain, points, false)
    }
}

/// [`plan`], with or without a cave.
fn plan_with(terrain: &Terrain, points: &[Vec2], caves: bool) -> Layout {
    let lap = Lap::new(points);
    if lap.len() < 64 {
        return Layout {
            points: lap.points,
            ..Layout::default()
        };
    }
    // The big towns first, as they need the most room; then the set pieces,
    // a cave first (it needs a long straight run);
    // then villages wherever there is still room.
    use settlements::Kind::{City, Town, Village};
    let order = [
        Plan::Town(City),
        Plan::Town(Town),
        Plan::Piece(Kind::Cave),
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
                if towns.clone().count() >= terrain.generation().max_towns
                    || (kind != Village && towns.clone().any(|t| t.kind == kind))
                {
                    continue;
                }
                let taken: Vec<String> = towns.map(|t| t.name.clone()).collect();
                best(terrain, &lap, &claims, &|i| {
                    settlements::plan_town(terrain, &lap, i, kind, &taken)
                })
            }
            Plan::Piece(Kind::Cave) if !caves => continue,
            Plan::Piece(kind) if !allowed(terrain.generation(), kind) => continue,
            Plan::Piece(kind) => best(terrain, &lap, &claims, &|i| {
                pieces::build(terrain, &lap, i, kind)
            }),
        };
        claims.extend(claim);
    }
    splice(lap, claims)
}

/// Whether the params let the lap take a set piece of `kind`.
fn allowed(params: &crate::world::GenParams, kind: Kind) -> bool {
    match kind {
        Kind::Switchbacks => params.switchbacks,
        Kind::Hairpin => params.hairpin,
        Kind::Corkscrew => params.corkscrew,
        Kind::Cave => true,
    }
}

/// One step of [`plan`].
#[derive(Clone, Copy)]
enum Plan {
    Town(settlements::Kind),
    Piece(Kind),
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
