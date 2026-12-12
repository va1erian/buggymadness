//! Where the race circuit crosses itself: finding the crossing, parting its two stretches by height, and stamping the deck over the lower one.
//!
//! A figure-eight lap (see `crate::world::circuit::figure_eight`) passes
//! through one point twice. The overlay holds one height per point, so the
//! two stretches cannot both be stamped there: the upper one is carried over
//! the lower on a deck ([`crate::world::structures::Kind::Overpass`]) whose
//! road the overlay holds, and the ground under it - the lower road, its
//! cutting and the ground either side, as stamped before the deck was - is
//! kept in a small overlay of its own, which the physics and the mesher read
//! under the deck.

use std::collections::{BTreeSet, HashMap};

use super::*;
use crate::world::structures::{
    ground_across, Kind as StructureKind, BRIDGE_DROP, NARROW_MARGIN, START_CLEAR,
};

/// Least height between the two road surfaces at the crossing, in metres:
/// the deck's slab plus a lorry's clearance under it.
pub(crate) const LEVEL_GAP: f32 = 7.5;
/// Grade each stretch climbs or falls at from its level at the crossing back
/// to its own profile: under the circuit's limit, as a river crossing's is.
const LEVEL_RAMP_GRADE: f32 = 0.08;
/// How far either side of the crossing, along each stretch, it holds its
/// level before the ramp starts, in metres: the half-length of the deck at
/// the shallowest crossing allowed, with a little to spare.
const LEVEL_PLATEAU: f32 = 24.0;
/// How far along each stretch from the crossing the ramps reach, in metres.
pub(crate) const LEVEL_REACH: f32 = LEVEL_PLATEAU + LEVEL_GAP * 0.5 / LEVEL_RAMP_GRADE;
/// Narrowest and widest angle the two stretches may cross at, in radians
/// (60 and 90 degrees): any shallower and the deck grows too long to hold
/// level.
pub(crate) const CROSSING_ANGLES: (f32, f32) =
    (std::f32::consts::FRAC_PI_3, std::f32::consts::FRAC_PI_2);
/// Half the deck's stamped width: the carriageway, its shoulder and the
/// narrow fade of a structure's stamp.
const DECK_HALF: f32 = crate::world::structures::HALF_WIDTH + SHOULDER + NARROW_MARGIN;
/// How far from the lower road's centreline the deck must still reach: its
/// carriageway and shoulder, and room for a pier beside them.
pub(crate) const LOWER_CLEAR: f32 = crate::world::structures::HALF_WIDTH + SHOULDER + 3.0;
/// Least the lower road's cutting may lie under the upper stretch, in
/// metres, for the deck to still span it: no more than an abutment's step.
const CUTTING_BITE: f32 = 1.0;
/// Furthest the deck runs on from the crossing, either way, in metres,
/// while the upper stretch stands high over the ground there.
const DECK_REACH: f32 = 800.0;

/// One point where a closed ring of points crosses itself.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SelfCrossing {
    /// Where along the ring each pass is, as a segment index plus the
    /// fraction along it (segment `k` joins points `k` and `k + 1`), the
    /// earlier first.
    pub(crate) a: f32,
    pub(crate) b: f32,
    pub(crate) point: Vec2,
    /// The acute angle between the two passes, in radians.
    pub(crate) angle: f32,
}

/// Every point where the closed ring `ring` (last point joining back to the
/// first, not repeated) crosses itself, in ring order.
pub(crate) fn self_crossings(ring: &[Vec2]) -> Vec<SelfCrossing> {
    const BUCKET: f32 = 24.0;
    const NEIGHBOURS: usize = 3;
    let n = ring.len();
    if n < 4 {
        return Vec::new();
    }
    let seg = |k: usize| (ring[k], ring[(k + 1) % n]);
    let cell = |v: f32| (v / BUCKET).floor() as i32;
    let mut buckets: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for k in 0..n {
        let (p, q) = seg(k);
        let (lo, hi) = (p.min(q), p.max(q));
        for bx in cell(lo.x)..=cell(hi.x) {
            for bz in cell(lo.y)..=cell(hi.y) {
                buckets.entry((bx, bz)).or_default().push(k);
            }
        }
    }
    // Pairs, deduplicated and ordered, so the result does not depend on the
    // map's iteration order.
    let mut pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
    for list in buckets.values() {
        for (x, &i) in list.iter().enumerate() {
            for &j in &list[x + 1..] {
                let (i, j) = (i.min(j), i.max(j));
                // Segments a few apart round the ring only touch, where a
                // spliced path leaves a zero-length segment between them.
                if (j - i).min(n - (j - i)) <= NEIGHBOURS {
                    continue;
                }
                pairs.insert((i, j));
            }
        }
    }
    pairs
        .into_iter()
        .filter_map(|(i, j)| {
            let ((p, p2), (q, q2)) = (seg(i), seg(j));
            let (r, s) = (p2 - p, q2 - q);
            let denom = r.perp_dot(s);
            if denom.abs() < 1e-9 {
                return None;
            }
            let t = (q - p).perp_dot(s) / denom;
            let u = (q - p).perp_dot(r) / denom;
            if !(0.0..1.0).contains(&t) || !(0.0..1.0).contains(&u) {
                return None;
            }
            let angle = r.perp_dot(s).abs().atan2(r.dot(s).abs());
            Some(SelfCrossing {
                a: i as f32 + t,
                b: j as f32 + u,
                point: p + r * t,
                angle,
            })
        })
        .collect()
}

/// The ring's one crossing, if it crosses itself exactly once and at an
/// angle within [`CROSSING_ANGLES`].
pub(crate) fn the_crossing(ring: &[Vec2]) -> Option<SelfCrossing> {
    let crossings = self_crossings(ring);
    let [one] = crossings.as_slice() else {
        return None;
    };
    (one.angle >= CROSSING_ANGLES.0 - 1e-3).then_some(*one)
}

/// Arc length at each point of a closed ring, with the whole loop's length
/// appended.
fn ring_arc(ring: &[Vec2]) -> Vec<f32> {
    let n = ring.len();
    let mut along = Vec::with_capacity(n + 1);
    let mut total = 0.0;
    for k in 0..n {
        along.push(total);
        total += ring[k].distance(ring[(k + 1) % n]);
    }
    along.push(total);
    along
}

/// Arc length at ring position `f` (segment index plus fraction).
fn arc_at(along: &[f32], f: f32) -> f32 {
    let k = (f.floor() as usize).min(along.len() - 2);
    along[k] + (along[k + 1] - along[k]) * (f - k as f32)
}

/// Value of a per-point sequence round a ring at position `f`.
fn value_at(values: &[f32], f: f32) -> f32 {
    let n = values.len();
    let k = f.floor() as usize % n;
    values[k] + (values[(k + 1) % n] - values[k]) * (f - f.floor())
}

/// Parts the circuit's two stretches at its crossing, if it has one: the one
/// already higher there is raised to [`LEVEL_GAP`] over the other, which is
/// lowered, both holding level for [`LEVEL_PLATEAU`] either side and easing
/// back to their own profiles at [`LEVEL_RAMP_GRADE`]. Each stretch takes
/// the most (upper) or the least (lower) of its profile and that cone, so
/// the grade stays within bounds. Put on after the blurs, which would
/// flatten it. The lower stays at or above `floor`; the upper rises instead.
/// Returns where the crossing is.
pub(crate) fn hold_levels(ring: &[Vec2], heights: &mut [f32], floor: f32) -> Option<Vec2> {
    let crossing = the_crossing(ring)?;
    let along = ring_arc(ring);
    let total = along[ring.len()];
    let (sa, sb) = (arc_at(&along, crossing.a), arc_at(&along, crossing.b));
    let (ha, hb) = (value_at(heights, crossing.a), value_at(heights, crossing.b));
    let (upper, lower) = if ha >= hb { (sa, sb) } else { (sb, sa) };
    let mid = ((ha + hb) * 0.5).max(floor + LEVEL_GAP * 0.5);
    for (k, height) in heights.iter_mut().enumerate() {
        let apart = |s: f32| {
            let d = (along[k] - s).abs();
            d.min(total - d)
        };
        let ramp = |d: f32| LEVEL_RAMP_GRADE * (d - LEVEL_PLATEAU).max(0.0);
        let (du, dl) = (apart(upper), apart(lower));
        if du <= dl {
            *height = height.max(mid + LEVEL_GAP * 0.5 - ramp(du));
        } else {
            *height = height.min(mid - LEVEL_GAP * 0.5 + ramp(dl));
        }
    }
    Some(crossing.point)
}

/// Where a circuit's crossing is built, by cross-section index: the deck's
/// sections on the upper stretch and the lower stretch's ramps under it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Levels {
    pub(crate) deck: (usize, usize),
    pub(crate) under: (usize, usize),
    /// The upper stretch's section nearest the crossing.
    pub(crate) crossing: usize,
}

impl Levels {
    /// The arc-length spans no other structure may take and that stay
    /// paved: each stretch's ramps, and the whole deck, a little past
    /// either end.
    pub(crate) fn spans(&self, along: &[f32]) -> [(f32, f32); 2] {
        let around = |at: usize| {
            (
                along[at] - LEVEL_REACH - 30.0,
                along[at] + LEVEL_REACH + 30.0,
            )
        };
        let (lo, hi) = around(self.crossing);
        [
            (
                lo.min(along[self.deck.0] - 30.0),
                hi.max(along[self.deck.1] + 30.0),
            ),
            around((self.under.0 + self.under.1) / 2),
        ]
    }

    /// The two structures, as [`crate::world::structures::plan`] lists them.
    /// `planned`, the circuit's other structures, made room for the
    /// crossing: a bridge or a jump the deck runs over is taken into it
    /// (the deck clears the river under it), unless that would bring the
    /// deck to the start, when it is cut back to clear of the deck instead;
    /// and none is left on the lower stretch's ramps. `along` is the arc
    /// length at each section, `length` the lap's.
    pub(crate) fn make_room(
        &mut self,
        planned: &mut Vec<(StructureKind, usize, usize)>,
        along: &[f32],
        length: f32,
    ) {
        let overlaps =
            |(a, b): (usize, usize), (lo, hi): (usize, usize)| a <= hi + 1 && b + 1 >= lo;
        let mut kept = Vec::with_capacity(planned.len());
        for &(kind, a, b) in planned.iter() {
            let (mut a, mut b) = (a, b);
            if overlaps((a, b), self.deck) {
                let (lo, hi) = (a.min(self.deck.0), b.max(self.deck.1));
                if along[lo] > START_CLEAR && along[hi] < length - START_CLEAR {
                    self.deck = (lo, hi);
                    continue;
                }
                // Keep whichever side of the deck is the longer.
                if self.deck.0.saturating_sub(a) >= b.saturating_sub(self.deck.1) {
                    b = b.min(self.deck.0.saturating_sub(2));
                } else {
                    a = a.max(self.deck.1 + 2);
                }
            }
            let under = self.under;
            if overlaps((a, b), under) {
                if a < under.0 {
                    b = b.min(under.0.saturating_sub(2));
                } else {
                    a = a.max(under.1 + 2);
                }
            }
            if a < b {
                kept.push((kind, a, b));
            }
        }
        // A trimmed structure may now touch the grown deck.
        kept.retain(|&(_, a, b)| !overlaps((a, b), self.deck));
        *planned = kept;
    }

    pub(crate) fn structures(&self) -> [(StructureKind, usize, usize); 2] {
        [
            (StructureKind::Overpass, self.deck.0, self.deck.1),
            (StructureKind::Underpass, self.under.0, self.under.1),
        ]
    }
}

/// Finds the circuit's crossing among its cross-sections (a closed loop, the
/// last a copy of the first) and which sections build it: the deck reaches
/// over every upper section whose stamp would come within [`LOWER_CLEAR`]
/// of the lower road's centreline, plus one either end, and on as a viaduct
/// for as long as the upper stretch stands [`BRIDGE_DROP`] or more over the
/// ground - natural, or the lower road's cutting - (up to [`DECK_REACH`]
/// from the crossing); the underpass is the
/// lower stretch's ramps. `None` without a crossing, or where either would
/// run over the loop's seam.
///
/// Without that, an upper stretch on a tall fill - no bridge may be planned
/// near the crossing - would stand on an embankment the lower road runs
/// through in a slot no wider than its own stamp: two sheer walls as tall
/// as the fill, either side of it. And a lower road in a deep cutting would
/// meet the upper stretch's own corridor in a wall as deep as the cutting
/// either side of a deck no wider than the road beneath.
pub(crate) fn plan_levels(terrain: &Terrain, sections: &[CrossSection]) -> Option<Levels> {
    let n = sections.len().checked_sub(1)?;
    let ring: Vec<Vec2> = sections[..n].iter().map(|s| s.pos).collect();
    let crossing = the_crossing(&ring)?;
    let heights: Vec<f32> = sections[..n].iter().map(|s| s.height).collect();
    let (fu, fl) = if value_at(&heights, crossing.a) >= value_at(&heights, crossing.b) {
        (crossing.a, crossing.b)
    } else {
        (crossing.b, crossing.a)
    };
    let along = ring_arc(&ring);
    let (su, sl) = (arc_at(&along, fu), arc_at(&along, fl));
    let near = |s: f32, reach: f32| {
        let first = along.partition_point(|&a| a < s - reach);
        let last = along.partition_point(|&a| a <= s + reach).saturating_sub(1);
        (first > 0 && last + 1 < n).then_some((first, last))
    };
    let (lo, hi) = near(sl, LEVEL_REACH)?;
    let lower = &sections[lo..=hi];
    // How far `p` is from the lower road's centreline, and the road's
    // height there.
    let lower_at = |p: Vec2| {
        lower
            .windows(2)
            .map(|w| {
                let d = w[1].pos - w[0].pos;
                let t = ((p - w[0].pos).dot(d) / d.length_squared().max(1e-6)).clamp(0.0, 1.0);
                let height = w[0].height + (w[1].height - w[0].height) * t;
                (p.distance(w[0].pos + d * t), height)
            })
            .fold((f32::INFINITY, 0.0), |a, b| if b.0 < a.0 { b } else { a })
    };
    let from_lower = |p: Vec2| lower_at(p).0;
    let over = |k: usize| {
        let s = &sections[k];
        (0..=20).any(|j| {
            let lateral = DECK_HALF * (j as f32 / 10.0 - 1.0);
            from_lower(s.pos + s.normal * lateral) < LOWER_CLEAR
        })
    };
    let (first, last) = near(su, LEVEL_PLATEAU + 20.0)?;
    let spanned: Vec<usize> = (first..=last).filter(|&k| over(k)).collect();
    let (&a, &b) = (spanned.first()?, spanned.last()?);
    let (mut first, mut last) = (a.checked_sub(1)?, (b + 1).min(n - 1));
    // The ground under an upper section is the natural ground, or the
    // lower road's cutting where that bites into it: its banks rise from the
    // road's edge at the stamp's steepest slope. The deck spans the cutting
    // until its bank comes up to the road; past that, it carries on while
    // the road stands high over the natural ground, as a bridge would.
    let side = crate::world::structures::HALF_WIDTH + 1.5;
    let high = |k: usize| {
        let s = &sections[k];
        let natural = ground_across(terrain, s);
        let cut = [-side, 0.0, side]
            .iter()
            .zip(natural)
            .map(|(&l, natural)| {
                let (d, road) = lower_at(s.pos + s.normal * l);
                let bank = road + (d - LOWER_CLEAR + 3.0).max(0.0) * EMBANKMENT_MAX_SLOPE;
                natural.min(bank)
            })
            .fold(f32::NEG_INFINITY, f32::max);
        let natural = natural.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let over_cutting = cut < natural - 0.5 && s.height - cut >= CUTTING_BITE;
        // Nor does it reach the start's grid, gantry and grandstand.
        let off_start = along[k] > START_CLEAR && along[k] < along[n] - START_CLEAR;
        (over_cutting || s.height - natural >= BRIDGE_DROP)
            && (along[k] - su).abs() <= DECK_REACH
            && off_start
    };
    while first > 1 && high(first - 1) {
        first -= 1;
    }
    while last + 2 < n && high(last + 1) {
        last += 1;
    }
    let crossing = along.partition_point(|&a| a < su).min(n - 1);
    Some(Levels {
        deck: (first, last),
        under: (lo, hi),
        crossing,
    })
}

/// Stamps the deck over the crossing into `overlay`, which the rest of the
/// circuit has already been stamped into with the deck's own sections left
/// out (`ROAD_GAP`). Returns the ground under the deck as that left it - the
/// lower road, its cutting and the ground either side - and gives the
/// deck's sections their own, narrow extents.
pub(crate) fn stamp_deck(
    terrain: &Terrain,
    sections: &mut [CrossSection],
    deck: (usize, usize),
    profile: &RoadProfile,
    overlay: &mut Overlay,
) -> Overlay {
    // Only the deck's own footprint is copied - each strip between two of
    // its sections, out to its extent and a little past (see
    // `Structure::footprint`) - not its whole bounding box, which for a
    // long viaduct on a diagonal is mostly ground nowhere near it. Each
    // strip is walked in its own frame, a little finer than the overlay's
    // grid so no cell of it is stepped over.
    const WALK: f32 = 0.35;
    let span = &sections[deck.0..=deck.1];
    let mut under = Overlay::new();
    for pair in span.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let reach = a.extent.max(b.extent) + 2.0;
        let length = a.pos.distance(b.pos);
        let along = (length / WALK).ceil().max(1.0) as usize;
        let across = (reach / WALK).ceil() as i32;
        for i in 0..=along {
            let t = i as f32 / along as f32;
            let centre = a.pos.lerp(b.pos, t);
            let normal = a.normal.lerp(b.normal, t).normalize_or_zero();
            for j in -across..=across {
                let p = centre + normal * (j as f32 * WALK);
                if let Some(cell) = overlay.get(p.x, p.y) {
                    under.set(p.x, p.y, cell);
                }
            }
        }
    }
    // Stamped as a loop so no apron runs on past either end over the
    // approach; every section is held, so its margin is the narrow one
    // whatever the loop's smoothing makes of it. Its full-weight plateau
    // ties the lower road's, and the newer write - the deck - wins.
    let held = vec![Some(ROAD_BRIDGE); span.len()];
    let stamped = stamp_sections(
        terrain,
        span.to_vec(),
        profile,
        overlay,
        true,
        &held,
        &|_| Pavement::Tarmac,
    );
    for (section, deck_section) in sections[deck.0..=deck.1].iter_mut().zip(stamped) {
        section.extent = deck_section.extent;
    }
    under
}
