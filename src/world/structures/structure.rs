//! One tunnel or bridge: its sections, its approaches, and finding where a
//! point sits on it.

use std::collections::HashMap;

use super::*;
use crate::world::caves::Bore;

/// Sections of approach kept either side of a structure, for the parapets
/// that run on past a bridge's ends - about 10 m of road.
const APPROACH: usize = 5;
/// How far back along the road [`Structure::run_up`] reaches, in metres.
const RUN_UP: f32 = 80.0;
/// Bucket size of a structure's segment index, in metres.
const BUCKET: f32 = 8.0;
/// How far from its centreline a structure's index reaches, in metres.
const REACH: f32 = HALF_WIDTH + 16.0;

/// One tunnel or bridge along the circuit.
#[derive(Clone, Debug)]
pub(crate) struct Structure {
    pub(crate) kind: Kind,
    /// Arc length along the circuit's cross-sections at its first and last
    /// section, in metres.
    pub(crate) start: f32,
    pub(crate) end: f32,
    /// Index of its first and last cross-section among the circuit's: the
    /// strips `first..last` are the tunnel or the deck.
    pub(crate) first: usize,
    pub(crate) last: usize,
    /// The cross-sections `first..=last`, as stamped.
    pub(crate) sections: Vec<CrossSection>,
    /// The circuit's own sections leading up to it and away from it, each
    /// running outwards from the structure's end (so both start with that
    /// end's section).
    pub(crate) approaches: [Vec<CrossSection>; 2],
    /// The road leading up to it, out to [`RUN_UP`] metres before its first
    /// section, each point with its arc length back from there - for a
    /// jump, the run-up nobody may be put down on.
    pub(crate) run_up: Vec<(Vec2, f32)>,
    /// Arc length past `start` at each of `sections`.
    along: Vec<f32>,
    /// The segments (`k` joining sections `k` and `k + 1`) passing within
    /// [`REACH`] (or a cave's reach) of each [`BUCKET`]-sized square.
    index: HashMap<(i32, i32), Vec<u16>>,
    /// An overpass's ground under its deck: see [`LowerGround`].
    pub(crate) lower: Option<LowerGround>,
    /// A tunnel's inside, unless it is the classic lined bore: see
    /// [`crate::world::caves`].
    pub(crate) cave: Option<Box<Bore>>,
}

/// Where a point sits on a structure: see [`Structure::locate`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct Located {
    /// Arc length past the structure's start; below zero or past its length
    /// beyond either end.
    pub(crate) s: f32,
    /// Offset across it, positive along the sections' normals.
    pub(crate) lateral: f32,
    /// Road height there.
    pub(crate) height: f32,
    /// How far across from the centreline the stamp reaches there.
    pub(crate) extent: f32,
    /// The section normal there.
    pub(crate) normal: Vec2,
}

fn bucket(p: Vec2) -> (i32, i32) {
    ((p.x / BUCKET).floor() as i32, (p.y / BUCKET).floor() as i32)
}

/// The segments of `sections` passing within `reach` of each bucket.
fn index(sections: &[CrossSection], reach: f32) -> HashMap<(i32, i32), Vec<u16>> {
    let mut index: HashMap<(i32, i32), Vec<u16>> = HashMap::new();
    for (k, pair) in sections.windows(2).enumerate() {
        let lo = bucket(pair[0].pos.min(pair[1].pos) - Vec2::splat(reach));
        let hi = bucket(pair[0].pos.max(pair[1].pos) + Vec2::splat(reach));
        for bx in lo.0..=hi.0 {
            for bz in lo.1..=hi.1 {
                index.entry((bx, bz)).or_default().push(k as u16);
            }
        }
    }
    index
}

impl Structure {
    pub(crate) fn new(kind: Kind, sections: &[CrossSection], first: usize, last: usize) -> Self {
        let all = crate::world::settlements::arc_lengths(sections);
        let own: Vec<CrossSection> = sections[first..=last].to_vec();
        let along: Vec<f32> = all[first..=last].iter().map(|s| s - all[first]).collect();
        let approaches = [
            sections[first.saturating_sub(APPROACH)..=first]
                .iter()
                .rev()
                .copied()
                .collect(),
            sections[last..=(last + APPROACH).min(sections.len() - 1)].to_vec(),
        ];
        let index = index(&own, REACH);
        let mut run_up = Vec::new();
        let mut k = first;
        while k > 0 && all[first] - all[k] < RUN_UP {
            run_up.push((sections[k].pos, all[first] - all[k]));
            k -= 1;
        }
        Self {
            run_up,
            kind,
            start: all[first],
            end: all[last],
            first,
            last,
            sections: own,
            approaches,
            along,
            index,
            lower: None,
            cave: None,
        }
    }

    /// Gives a tunnel its rock inside, and widens its footprint to the
    /// floor of its chambers.
    pub(crate) fn set_cave(&mut self, bore: Bore) {
        self.index = index(&self.sections, REACH.max(bore.widest() + 4.0));
        self.cave = Some(Box::new(bore));
    }

    pub(crate) fn is_tunnel(&self) -> bool {
        self.kind == Kind::Tunnel
    }

    pub(crate) fn is_bridge(&self) -> bool {
        matches!(self.kind, Kind::Bridge { .. })
    }

    pub(crate) fn is_jump(&self) -> bool {
        self.kind == Kind::Jump
    }

    pub(crate) fn is_overpass(&self) -> bool {
        self.kind == Kind::Overpass
    }

    pub(crate) fn is_underpass(&self) -> bool {
        self.kind == Kind::Underpass
    }

    pub(crate) fn length(&self) -> f32 {
        self.end - self.start
    }

    /// Its first and last sections, in the order of [`Self::approaches`].
    pub(crate) fn sections_ends(&self) -> [&CrossSection; 2] {
        [&self.sections[0], &self.sections[self.sections.len() - 1]]
    }

    /// Where `p` sits on this structure, if it is within reach of it at all.
    /// Each segment's transverse lines are interpolated across it, so every
    /// point beside the structure falls in exactly one, however tightly it
    /// bends; past either end the end segment is carried on, giving an `s`
    /// below zero or past the length.
    pub(crate) fn locate(&self, p: Vec2) -> Option<Located> {
        let candidates = self.index.get(&bucket(p))?;
        let last = self.sections.len().saturating_sub(2);
        let mut best: Option<(f32, Located)> = None;
        for &k in candidates {
            let k = k as usize;
            let (a, b) = (&self.sections[k], &self.sections[k + 1]);
            let d = b.pos - a.pos;
            let len = d.length();
            if len < 1e-4 {
                continue;
            }
            let raw = (p - a.pos).dot(d) / (len * len);
            let t = match (k == 0, k == last) {
                (true, true) => raw,
                (true, false) => raw.min(1.0),
                (false, true) => raw.max(0.0),
                (false, false) => raw.clamp(0.0, 1.0),
            };
            let at = t.clamp(0.0, 1.0);
            let normal = a.normal.lerp(b.normal, at).normalize_or_zero();
            let offset = p - a.pos.lerp(b.pos, t);
            let lateral = offset.dot(normal);
            // How far off this segment's own strip the point lies, along it.
            let off = (offset - normal * lateral).length();
            // Nearest strip first; where two hold it (inside a bend, or two
            // stretches of a hairpin), the nearer centreline.
            let score = off * 4.0 + lateral.abs() * 0.01;
            if best.as_ref().is_none_or(|(o, _)| score < *o) {
                best = Some((
                    score,
                    Located {
                        s: self.along[k] + len * t,
                        lateral,
                        height: a.height + (b.height - a.height) * at,
                        extent: a.extent + (b.extent - a.extent) * at,
                        normal,
                    },
                ));
            }
        }
        best.map(|(_, located)| located)
    }

    /// Whether `p` is on the ground this structure stamps - between its ends
    /// and within its sections' extent - where the ground drawn is not the
    /// ground stamped (see [`Structures::layer`]).
    /// A cave's footprint reaches across the floor of its chambers.
    pub(crate) fn footprint(&self, p: Vec2) -> Option<Located> {
        self.locate(p).filter(|at| {
            at.s >= 0.0
                && at.s <= self.length()
                && (at.lateral.abs() <= at.extent
                    || self
                        .cave
                        .as_ref()
                        .is_some_and(|c| c.holds(at.s, at.lateral)))
        })
    }
}
