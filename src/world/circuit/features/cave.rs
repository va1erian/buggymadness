//! The cave set piece: a massif raised over a straight stretch of the lap,
//! which the lap then runs through as a tunnel with caverns in it.
//!
//! Natural cover deep enough for a cavern is rare, so the cave raises its
//! own: a long ridge over the lap's own line, high enough for a chamber and
//! the rock over it. The lap's height profile reads the ground as it was
//! before the ridge went up ([`bore_lift`]), so the road holds its line under
//! the massif rather than climbing it, and the structure planner finds the
//! deep cover there and bores it - always, whatever its limits on tunnels
//! (see [`crate::world::structures`]).

use super::sculpt::Ridge;
use super::*;
use crate::noise::Rng;
use crate::world::caves::{CaveSite, Light, Style};

/// How often a lap tries for a cave, `0..=1` - a world parameter in all but
/// name.
pub(crate) const CAVE_CHANCE: f32 = 0.25;
/// How far the massif stands over the ground it is raised on, at its crown,
/// in metres: the tallest chamber, the rock over it and the slack the road's
/// blurred profile needs.
pub(crate) const MASSIF_RAISE: f32 = 46.0;
/// Out to how far from the lap's line the massif stands at full height, and
/// by how far it has fallen away to nothing, in metres.
const MASSIF_INNER: f32 = 40.0;
const MASSIF_OUTER: f32 = 108.0;
/// How long a stretch of lap a cave takes, in metres.
const LENGTH: (f32, f32) = (260.0, 330.0);
/// Most the lap may turn where it leaves its own line for the cave's, or
/// rejoins it, in radians.
const MAX_JOIN: f32 = 0.6;
/// Least hill the road is expected to have over it along the middle of the
/// stretch, in metres: a chamber's height and the hill's reach over it.
const LEAST_COVER: f32 = 18.0;

const SALT: u64 = 0xCA7E_5EED_0000_0001;

/// The cave this seed's lap would get, if it tries for one at all: its
/// length and its look, drawn from the terrain seed alone so every candidate
/// point is offered the same cave.
pub(super) fn site(seed: u64) -> Option<(f32, CaveSite)> {
    let mut rng = Rng::new(seed ^ SALT);
    if rng.next_f32() >= CAVE_CHANCE {
        return None;
    }
    let length = rng.range(LENGTH.0, LENGTH.1);
    let style = match rng.next_f32() {
        x if x < 0.36 => Style::Chamber,
        x if x < 0.70 => Style::Chain,
        _ => Style::Pool,
    };
    let light = if rng.next_f32() < 0.5 {
        Light::Lamps
    } else {
        Light::Crystals
    };
    Some((
        length,
        CaveSite {
            style,
            light,
            sculpt: None,
        },
    ))
}

/// A cave of `length` metres from lap point `i`, or `None` if the lap there
/// bends too much or runs over water.
pub(super) fn build(
    terrain: &Terrain,
    lap: &Lap,
    i: usize,
    length: f32,
    site: &CaveSite,
) -> Option<Claim> {
    // Straight through, chord to chord: the routed lap wanders, and the
    // bore is laid out across the road's own frame.
    let j = lap.chord(i, length)?;
    let (from, to) = (lap.points[i], lap.points[j]);
    let axis = (to - from).normalize_or_zero();
    // It leaves the lap's line and rejoins it at no worse than a gentle
    // bend either way.
    let heading = |a: usize, b: usize| (lap.points[b] - lap.points[a]).normalize_or_zero();
    let into = heading(lap.behind(i, 24.0)?, i);
    let out = heading(j, lap.ahead(j, 24.0)?);
    let turning = into.angle_between(axis).abs() + axis.angle_between(out).abs();
    if into.dot(axis) < MAX_JOIN.cos() || out.dot(axis) < MAX_JOIN.cos() {
        return None;
    }
    let path = round_corners(&[from, to], &[0.0, 0.0], STEP);
    // Dry ground under the whole cavern, well clear of the lakes and
    // rivers: the road runs at the ground's own height under the massif.
    let ends = (from, to);
    for (k, &p) in path.iter().enumerate().step_by(4) {
        let normal = (path[(k + 1).min(path.len() - 1)] - path[k.saturating_sub(1)])
            .normalize_or(axis)
            .perp();
        for lateral in [-36.0f32, -18.0, 0.0, 18.0, 36.0] {
            let q = p + normal * lateral;
            let ground = terrain.natural_height(q.x, q.y);
            if ground < WATER_LEVEL + 3.0 || ground < terrain.water_surface(q.x, q.y) + 2.0 {
                return None;
            }
        }
    }
    // The massif: full height along the middle of the stretch, falling away
    // to nothing by its ends, with a slow swell along its crest so it does
    // not read as one long loaf.
    let mut rng = Rng::new(terrain.seed ^ SALT ^ 0x51);
    let phase = rng.range(0.0, std::f32::consts::TAU);
    let mut s = 0.0;
    let mut samples = Vec::new();
    for (k, &p) in path.iter().enumerate() {
        if k > 0 {
            s += p.distance(path[k - 1]);
        }
        if s < MASSIF_OUTER || s > length - MASSIF_OUTER || k % 2 == 1 {
            continue;
        }
        let swell = 1.0 + 0.12 * (s / 55.0 + phase).sin() + 0.06 * (s / 23.0 + 2.0 * phase).sin();
        samples.push((p, MASSIF_RAISE * swell));
    }
    if samples.is_empty() {
        return None;
    }
    let sculpt = Sculpt::Ridge(Ridge::new(samples, MASSIF_INNER, MASSIF_OUTER));
    let chord = ends.0.distance(ends.1);
    let zone = Zone::boxed(ends.0, axis, (0.0, chord), (-40.0, 40.0));
    let footprint = Zone::boxed(ends.0, axis, (40.0, chord - 40.0), (-70.0, 70.0));
    // Lower, gentler ground is better, and a stretch that is straighter.
    let score = pieces::ground(terrain, &path) - turning * 2.0;
    Some(Claim {
        lo: i,
        hi: j,
        guard: (lap.s[i], lap.s[j]),
        raises: Vec::new(),
        footprint,
        zones: vec![zone],
        feature: Some(Feature {
            kind: Kind::Cave,
            zone,
            height: MASSIF_RAISE,
            hairpins: 0,
            cave: Some(CaveSite {
                sculpt: Some(sculpt.clone()),
                ..site.clone()
            }),
        }),
        sculpt: Some(sculpt),
        town: None,
        path,
        score,
    })
}

/// Whether every cave in `layout` has hill enough over its road: the lap's
/// profile, worked out as it will be over the ground with every set piece
/// raised but the caves' massifs, must run at least [`LEAST_COVER`] under
/// the massif wherever it stands near its full height. A cave across a
/// valley between two long climbs has its road held up the valley's sides
/// by the grade limit, and the hill over it comes out too thin to bore.
pub(super) fn holds(terrain: &Terrain, layout: &Layout) -> bool {
    let caves: Vec<&Sculpt> = layout
        .features
        .iter()
        .filter_map(|f| f.cave.as_ref()?.sculpt.as_ref())
        .collect();
    if caves.is_empty() {
        return true;
    }
    let lift = |p: Vec2| caves.iter().map(|s| s.delta(p)).sum::<f32>();
    let ground = |p: Vec2| terrain.height(p.x, p.y) + layout.lift(p) - lift(p);
    let stations = crate::world::road_geometry::stations_over(
        terrain,
        &layout.points,
        &crate::world::circuit::RACE,
        &layout.zones,
        &ground,
    );
    stations
        .iter()
        .filter(|s| lift(s.pos) > MASSIF_RAISE * 0.75)
        .all(|s| ground(s.pos) + lift(s.pos) - s.height >= LEAST_COVER)
}

/// How much the caves' massifs raise the ground at `p`, in metres: what the
/// lap's height profile takes back off the ground, so it runs under them.
pub(crate) fn bore_lift(features: &[Feature], p: Vec2) -> f32 {
    features
        .iter()
        .filter_map(|f| f.cave.as_ref()?.sculpt.as_ref())
        .map(|s| s.delta(p))
        .sum()
}
