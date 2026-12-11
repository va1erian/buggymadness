//! Each set piece's path, landform and zones, built from a point on the lap.

use super::sculpt::{Cliff, Ridge};
use super::*;
use crate::noise::Rng;

const SALT: u64 = 0x5E79_1ECE_0000_0001;

/// Radius of the corners where the lap turns off its own line onto a set
/// piece and back, in metres.
const JOIN_RADIUS: f32 = 34.0;

/// A `kind` of set piece leaving the lap at point `i`, or `None` if there is
/// no room for one there. Its shape is seeded from the terrain seed alone, so
/// every candidate point is offered the same set piece; of its two mirror
/// images, the one that scores better is kept.
pub(super) fn build(terrain: &Terrain, lap: &Lap, i: usize, kind: Kind) -> Option<Claim> {
    let mut rng = Rng::new(terrain.seed ^ SALT ^ (kind as u64 + 1).wrapping_mul(0x9E37_79B9));
    let shape = match kind {
        Kind::Hairpin => Shape::Hairpin {
            tongue: rng.range(150.0, 190.0),
        },
        Kind::Corkscrew => Shape::Corkscrew {
            drop: rng.range(15.0, 19.0),
        },
        Kind::Switchbacks => Shape::Switchbacks {
            tiers: if rng.next_f32() < 0.5 { 4 } else { 5 },
        },
        Kind::Cave => {
            let (length, site) = super::cave::site(terrain.seed, terrain.generation().cave_chance)?;
            return super::cave::build(terrain, lap, i, length, &site);
        }
    };
    [1.0f32, -1.0]
        .into_iter()
        .filter_map(|side| shape.build(terrain, lap, i, side))
        .reduce(|a, b| if b.score > a.score { b } else { a })
}

enum Shape {
    Hairpin { tongue: f32 },
    Corkscrew { drop: f32 },
    Switchbacks { tiers: usize },
}

impl Shape {
    fn build(&self, terrain: &Terrain, lap: &Lap, i: usize, side: f32) -> Option<Claim> {
        match *self {
            Shape::Hairpin { tongue } => hairpin(terrain, lap, i, side, tongue),
            Shape::Corkscrew { drop } => corkscrew(terrain, lap, i, side, drop),
            Shape::Switchbacks { tiers } => switchbacks(terrain, lap, i, side, tiers),
        }
    }
}

/// The lap's frame at point `i`, heading for point `j`, with its origin
/// `ahead` metres along: the corner where a set piece leaves the lap's line.
fn frame(lap: &Lap, i: usize, j: usize, ahead: f32) -> Zone {
    let (a, b) = (lap.points[i], lap.points[j]);
    let axis = (b - a).normalize_or_zero();
    Zone::boxed(a + axis * ahead, axis, (0.0, 0.0), (0.0, 0.0))
}

/// How good the natural ground under `path` is to build on: lower and
/// gentler is better, mountains worst.
pub(super) fn ground(terrain: &Terrain, path: &[Vec2]) -> f32 {
    let (mut steep, mut massif, mut count) = (0.0, 0.0, 0.0);
    for p in path.iter().step_by(4) {
        steep += terrain.steepness(p.x, p.y);
        massif += terrain.field().massif_at(p.x, p.y);
        count += 1.0;
    }
    -(steep / count) * 20.0 - (massif / count) * 20.0
}

/// How much the natural ground climbs from `a` to `b`, in metres.
fn rise(terrain: &Terrain, a: Vec2, b: Vec2) -> f32 {
    terrain.height(b.x, b.y) - terrain.height(a.x, a.y)
}

/// The lap turns off up a spur `tongue` metres long, round a hairpin at its
/// end and back down beside itself to rejoin its own line.
fn hairpin(terrain: &Terrain, lap: &Lap, i: usize, side: f32, tongue: f32) -> Option<Claim> {
    const LEAD: f32 = 60.0;
    const SPACING: f32 = 60.0;
    let j = lap.chord(i, 2.0 * LEAD + SPACING)?;
    let frame = frame(lap, i, j, LEAD);
    let at = |u: f32, w: f32| frame.world(Vec2::new(u, w * side));
    let nodes = [
        lap.points[i],
        at(0.0, 0.0),
        at(0.0, tongue),
        at(SPACING, tongue),
        at(SPACING, 0.0),
        lap.points[j],
    ];
    let bend = SPACING * 0.5;
    let radii = [0.0, JOIN_RADIUS, bend, bend, JOIN_RADIUS, 0.0];
    let path = round_corners(&nodes, &radii, STEP);
    let height = 0.09 * tongue;
    let samples: Vec<(Vec2, f32)> = path
        .iter()
        .map(|&p| {
            let depth = frame.local(p).y * side;
            (p, height * smoothstep((depth - 15.0) / (tongue - 15.0)))
        })
        .filter(|s| s.1 > 0.05)
        .collect();
    let sculpt = Sculpt::Ridge(Ridge::new(samples, 30.0, 125.0));
    let zone = Zone::boxed(
        frame.origin,
        frame.axis,
        (-30.0, SPACING + 30.0),
        sided((-10.0, tongue + 35.0), side),
    )
    .allowing(bend - 2.0, 0.13, 4);
    let score = ground(terrain, &path) + rise(terrain, nodes[1], nodes[2]).clamp(-10.0, 20.0) * 0.1;
    Some(Claim {
        lo: i,
        hi: j,
        guard: (lap.s[i], lap.s[j]),
        raises: Vec::new(),
        footprint: Zone::boxed(
            frame.origin,
            frame.axis,
            (-45.0, SPACING + 45.0),
            sided((-5.0, tongue + 70.0), side),
        ),
        zones: vec![zone],
        sculpt: Some(sculpt),
        feature: Some(Feature {
            kind: Kind::Hairpin,
            zone,
            height,
            hairpins: 1,
            cave: None,
        }),
        town: None,
        path,
        score,
    })
}

/// A climb to a blind crest, then a sharp turn one way and straight into a
/// sharper one the other, dropping `drop` metres steeply through both.
fn corkscrew(terrain: &Terrain, lap: &Lap, i: usize, side: f32, drop: f32) -> Option<Claim> {
    /// From where it leaves the lap's line to the crest, in metres.
    const CREST: f32 = 110.0;
    const RADIUS: f32 = 30.0;
    /// Between the two turns.
    const LINK: f32 = 54.0;
    /// Over how far the climb to the crest and the drop from it run.
    const CLIMB: f32 = 320.0;
    const FALL: f32 = 130.0;
    let turn = 65f32.to_radians();
    let j = lap.chord(i, 330.0)?;
    let frame = frame(lap, i, j, 0.0);
    let crest = frame.world(Vec2::new(CREST, 0.0));
    let second = frame.world(Vec2::new(
        CREST + LINK * turn.cos(),
        LINK * turn.sin() * side,
    ));
    let nodes = [lap.points[i], crest, second, lap.points[j]];
    let path = round_corners(&nodes, &[0.0, RADIUS, RADIUS, 0.0], STEP);
    // Height by distance to the crest, before it along the lap and the path,
    // and after it along the path.
    let before = |x: f32| drop * (1.0 - smoothstep((x - 10.0) / CLIMB));
    let climb = lap.walk(i, 220.0, false);
    let mut samples: Vec<(Vec2, f32)> = climb
        .iter()
        .copied()
        .step_by(2)
        .map(|(k, x)| (lap.points[k], before(x + CREST)))
        .collect();
    let mut y = 0.0;
    for (k, &p) in path.iter().enumerate() {
        if k > 0 {
            y += p.distance(path[k - 1]);
        }
        let h = if y < CREST {
            before(CREST - y)
        } else {
            drop * (1.0 - smoothstep((y - CREST) / FALL))
        };
        if h > 0.05 {
            samples.push((p, h));
        }
    }
    let sculpt = Sculpt::Ridge(Ridge::new(samples, 25.0, 115.0));
    let reach = frame.local(second);
    let zone = Zone::boxed(
        frame.origin,
        frame.axis,
        (CREST - 25.0, reach.x + 70.0),
        sided((-30.0, reach.y * side + 30.0), side),
    )
    .allowing(RADIUS - 3.0, 0.19, 2);
    let score = ground(terrain, &path) - rise(terrain, nodes[0], nodes[3]).clamp(-15.0, 10.0) * 0.1;
    Some(Claim {
        lo: i,
        hi: j,
        // The climb behind is guarded by its landform: nothing else may be
        // built where the ridge would lift it.
        guard: (lap.s[i] - 60.0, lap.s[j]),
        raises: spans(lap, &climb),
        footprint: Zone::boxed(
            frame.origin,
            frame.axis,
            (CREST - 40.0, reach.x + 80.0),
            sided((-40.0, reach.y * side + 40.0), side),
        ),
        zones: vec![zone],
        sculpt: Some(sculpt),
        feature: Some(Feature {
            kind: Kind::Corkscrew,
            zone,
            height: drop,
            hairpins: 0,
            cave: None,
        }),
        town: None,
        path,
        score,
    })
}

/// The lap climbs a cliff in `tiers` switchbacks and runs on along the high
/// ground behind it, which falls gently away along the lap.
fn switchbacks(terrain: &Terrain, lap: &Lap, i: usize, side: f32, tiers: usize) -> Option<Claim> {
    const LEAD: f32 = 80.0;
    const SPACING: f32 = 56.0;
    const WIDTH: f32 = 140.0;
    /// How steeply the climb rises along the road, rise over run.
    const CLIMB_GRADE: f32 = 0.085;
    let top = (tiers - 1) as f32 * SPACING;
    let height = CLIMB_GRADE * (tiers - 1) as f32 * (WIDTH + SPACING);
    let j = lap.chord(i, 2.0 * LEAD + top)?;
    let frame = frame(lap, i, j, LEAD);
    let cliff = Cliff {
        frame,
        side,
        tiers,
        spacing: SPACING,
        width: WIDTH,
        height,
    };
    let corners = cliff.nodes();
    let mut nodes = vec![lap.points[i]];
    nodes.extend(corners.iter().map(|&l| frame.world(l)));
    nodes.push(lap.points[j]);
    let mut radii = vec![SPACING * 0.5; nodes.len()];
    let last = radii.len() - 1;
    radii[0] = 0.0;
    radii[1] = JOIN_RADIUS;
    radii[last - 1] = JOIN_RADIUS;
    radii[last] = 0.0;
    let path = round_corners(&nodes, &radii, STEP);

    // The high ground behind the cliff: level with its top where the lap
    // leaves it, falling away along the lap from there.
    let plateau = 14.0 * height;
    let mut samples: Vec<(Vec2, f32)> = path
        .iter()
        .filter(|&&p| frame.local(p).x > top + 10.0)
        .map(|&p| (p, height))
        .collect();
    let behind = lap.walk(j, plateau, true);
    samples.extend(
        behind
            .iter()
            .copied()
            .step_by(3)
            .map(|(k, x)| (lap.points[k], height * (1.0 - smoothstep(x / plateau)))),
    );
    let ridge = Ridge::new(samples, 40.0, 170.0);
    let zone = Zone::boxed(
        frame.origin,
        frame.axis,
        (-35.0, top + 35.0),
        (-WIDTH * 0.5 - 30.0, WIDTH * 0.5 + 30.0),
    )
    .allowing(SPACING * 0.5 - 2.0, 0.12, 3);
    let footprint = cliff.face();
    let score =
        ground(terrain, &path) + rise(terrain, nodes[0], nodes[last]).clamp(-20.0, 30.0) * 0.05;
    Some(Claim {
        lo: i,
        hi: j,
        // The ridge behind is guarded by its landform, as the corkscrew's
        // climb is.
        guard: (lap.s[i], lap.s[j] + 120.0),
        raises: spans(lap, &behind),
        footprint,
        zones: vec![zone],
        sculpt: Some(Sculpt::Cliff { cliff, ridge }),
        feature: Some(Feature {
            kind: Kind::Switchbacks,
            zone,
            height,
            hairpins: tiers - 1,
            cave: None,
        }),
        town: None,
        path,
        score,
    })
}
