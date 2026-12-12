//! Finding the circuit's tunnels and bridges on its unstamped cross-sections.

use super::*;

/// Shortest bridge worth building, in metres: a shorter dip stays a fill.
const MIN_BRIDGE: f32 = 16.0;
/// A gap this short between two runs that qualify, in metres, is bridged
/// over (or bored through) as well rather than leaving a stub of earthwork
/// between two structures...
const MAX_GAP: f32 = 18.0;
/// ...provided the gap is at least this much of the way there: a tunnel's
/// hill at least this high over the road, a bridge's road this high over the
/// ground.
const GAP_TUNNEL_COVER: f32 = TUNNEL_CLEAR + 0.8;
const GAP_BRIDGE_DROP: f32 = 2.0;
/// Clear lap kept either side of the start line, in metres: the grid, the
/// gantry and the grandstand stand there.
pub(crate) const START_CLEAR: f32 = 160.0;
/// Clear road kept between a structure and a town's main street, in metres.
const TOWN_CLEAR: f32 = 70.0;
/// Longest gap over a river, bank to bank along the road, that the circuit
/// jumps rather than bridges, in metres. At the field's pace (well over
/// 20 m/s on the circuit) the kicker throws a car twice as far.
pub(crate) const JUMP_MAX_GAP: f32 = 15.0;
/// How far past a river's water its banks reach, for a jump's gap to clear
/// them, in metres.
const BANK_REACH: f32 = 1.5;
/// How near a crossing's water must come to a jump site to be that jump,
/// in metres.
const JUMP_SITE_REACH: f32 = 10.0;
/// Sections of road either side of a jump its ramps take up - about the
/// longer ramp's length.
const JUMP_ROOM: usize = 9;

/// The tunnels and bridges for a closed loop of circuit cross-sections (the
/// last a copy of the first), kept clear of the start and of the arc-length
/// spans in `avoid` (the towns' main streets): each as its kind and its
/// first and last section index. Read against the natural ground - call it
/// before the circuit is stamped. `jump_sites` are where the road was laid
/// to jump a river rather than bridge it (see
/// `road_geometry::river_crossings`): a crossing there is a jump if it is
/// narrow enough, a bridge anywhere else.
pub(crate) fn plan(
    terrain: &Terrain,
    sections: &[CrossSection],
    avoid: &[(f32, f32)],
    jump_sites: &[Vec2],
) -> Vec<(Kind, usize, usize)> {
    let n = sections.len();
    if n < 8 {
        return Vec::new();
    }
    let along = crate::world::settlements::arc_lengths(sections);
    let length = along[n - 1];
    let mut cover = Vec::with_capacity(n);
    let mut drop = Vec::with_capacity(n);
    let mut water = Vec::with_capacity(n);
    let mut lake = Vec::with_capacity(n);
    for section in sections {
        let ground = ground_across(terrain, section);
        let lowest = ground.iter().cloned().fold(f32::INFINITY, f32::min);
        let highest = ground.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        cover.push(lowest - section.height);
        drop.push(section.height - highest);
        water.push(wet(terrain, section.pos));
        lake.push(in_lake(terrain, section.pos));
    }

    let off_start = |a: f32, b: f32| a > START_CLEAR && b < length - START_CLEAR;
    let clear = |first: usize, last: usize| {
        let (a, b) = (along[first], along[last]);
        off_start(a, b)
            && avoid
                .iter()
                .all(|&(lo, hi)| b < lo - TOWN_CLEAR || a > hi + TOWN_CLEAR)
    };

    // The params set the shortest tunnel worth boring (a shorter hump stays
    // a cutting), the least hill over one, and how many of each kind one lap
    // gets, the longest kept; a crossing of water is built whatever the
    // count.
    let params = terrain.generation();
    type Runs = Vec<(usize, usize)>;
    let tunnels = runs(
        &along,
        |i| cover[i] >= params.tunnel_cover,
        |i| cover[i] >= GAP_TUNNEL_COVER,
        params.min_tunnel,
    );
    let (wet_runs, dry_runs): (Runs, Runs) = runs(
        &along,
        |i| drop[i] >= BRIDGE_DROP || water[i],
        |i| drop[i] >= GAP_BRIDGE_DROP || water[i],
        0.0,
    )
    .into_iter()
    .partition(|&(a, b)| (a..=b).any(|i| water[i] && !lake[i]));
    // Over dry ground or a lake (whose level a causeway does not change),
    // only a long enough span clear of the start and the towns.
    let dry_runs: Vec<(usize, usize)> = dry_runs
        .into_iter()
        .filter(|&(a, b)| along[b] - along[a] >= MIN_BRIDGE)
        .collect();
    // Each entry: its kind, first and last section, and whether it must be
    // built - a crossing of water, which a fill would dam.
    let mut out: Vec<(Kind, usize, usize, bool)> = Vec::new();
    let mut keep = |found: Vec<(usize, usize)>, kind: &dyn Fn(usize, usize) -> Kind, most| {
        let mut found: Vec<(usize, usize)> =
            found.into_iter().filter(|&(a, b)| clear(a, b)).collect();
        found.sort_by(|x, y| (along[y.1] - along[y.0]).total_cmp(&(along[x.1] - along[x.0])));
        found.truncate(most);
        out.extend(found.into_iter().map(|(a, b)| (kind(a, b), a, b, false)));
    };
    // A cave set piece's massif is bored whatever the limits: it was raised
    // to be (see `circuit::features::cave`).
    let caves = cave_spans(terrain, sections, &along);
    let (caved, tunnels): (Runs, Runs) = tunnels.into_iter().partition(|&(a, b)| {
        caves
            .iter()
            .any(|&(lo, hi)| along[a] <= hi && along[b] >= lo)
    });
    keep(tunnels, &|_, _| Kind::Tunnel, params.max_tunnels);
    keep(
        dry_runs,
        &|a, b| Kind::Bridge {
            over_water: water[a..=b].iter().any(|&w| w),
        },
        params.max_bridges,
    );
    out.extend(caved.into_iter().map(|(a, b)| (Kind::Tunnel, a, b, true)));
    // Over a river, always - a fill would dam it.
    for (a, b) in wet_runs {
        let river = |i: usize| water[i] && !lake[i];
        let wa = (a..=b).find(|&i| river(i)).unwrap_or(a);
        let wb = (a..=b).rev().find(|&i| river(i)).unwrap_or(b);
        // A jump spans bank to bank: out to where the river's banks end,
        // and a section on.
        let banked = |i: usize| {
            let p = sections[i].pos;
            terrain.watercourses().at(p, BANK_REACH).is_some()
        };
        let mut ja = wa.saturating_sub(1);
        while ja > 0 && banked(ja) {
            ja -= 1;
        }
        let mut jb = (wb + 1).min(n - 1);
        while jb + 1 < n && banked(jb) {
            jb += 1;
        }
        let jump = !lake[a..=b].iter().any(|&l| l)
            && along[jb] - along[ja] <= JUMP_MAX_GAP
            && along[b] - along[a] <= JUMP_MAX_GAP + 6.0
            && (wa..=wb).any(|i| {
                jump_sites
                    .iter()
                    .any(|j| j.distance(sections[i].pos) < JUMP_SITE_REACH)
            })
            && clear(ja.saturating_sub(JUMP_ROOM), (jb + JUMP_ROOM).min(n - 1));
        if jump {
            out.push((Kind::Jump, ja, jb, true));
            continue;
        }
        // A long viaduct the river is only part of is held to the river
        // where it would reach the start or a town.
        let (mut a, mut b) = if clear(a, b) { (a, b) } else { (ja, jb) };
        while along[b] - along[a] < MIN_BRIDGE && (a > 0 || b + 1 < n) {
            a = a.saturating_sub(1);
            b = (b + 1).min(n - 1);
        }
        out.push((Kind::Bridge { over_water: true }, a, b, true));
    }
    out.sort_by_key(|&(_, a, _, _)| a);
    // A bridge straight out of a tunnel mouth (or into one) would need the
    // portal to stand on the deck: keep whichever must be built, or else the
    // longer. Two crossings of water that meet become one bridge.
    let mut kept: Vec<(Kind, usize, usize, bool)> = Vec::new();
    for item in out {
        if let Some(last) = kept.last_mut() {
            if along[item.1] - along[last.2] < 30.0 {
                match (last.3, item.3) {
                    // A cave's tunnel and a crossing of water beside it are
                    // both built.
                    (true, true) if last.0 == Kind::Tunnel || item.0 == Kind::Tunnel => {}
                    (true, true) => {
                        if item.1 <= last.2 + JUMP_ROOM {
                            *last = (
                                Kind::Bridge { over_water: true },
                                last.1,
                                last.2.max(item.2),
                                true,
                            );
                            continue;
                        }
                    }
                    (true, false) => continue,
                    (false, true) => {
                        kept.pop();
                    }
                    (false, false) => {
                        if along[item.2] - along[item.1] > along[last.2] - along[last.1] {
                            kept.pop();
                        } else {
                            continue;
                        }
                    }
                }
            }
        }
        kept.push(item);
    }
    kept.into_iter()
        .map(|(kind, a, b, _)| (kind, a, b))
        .collect()
}

/// Maximal runs of sections where `qualifies` holds, with gaps shorter than
/// [`MAX_GAP`] where `bridges_gap` holds throughout joined over, and runs
/// shorter than `min_length` dropped. Open: the start line is kept clear
/// anyway, so a run never needs to wrap round the loop's seam.
pub(super) fn runs(
    along: &[f32],
    qualifies: impl Fn(usize) -> bool,
    bridges_gap: impl Fn(usize) -> bool,
    min_length: f32,
) -> Vec<(usize, usize)> {
    let n = along.len();
    let mut raw: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < n {
        if !qualifies(i) {
            i += 1;
            continue;
        }
        let start = i;
        while i + 1 < n && qualifies(i + 1) {
            i += 1;
        }
        raw.push((start, i));
        i += 1;
    }
    let mut joined: Vec<(usize, usize)> = Vec::new();
    for run in raw {
        if let Some(last) = joined.last_mut() {
            let gap = along[run.0] - along[last.1];
            if gap <= MAX_GAP && (last.1..run.0).all(&bridges_gap) {
                last.1 = run.1;
                continue;
            }
        }
        joined.push(run);
    }
    joined
        .into_iter()
        .filter(|&(a, b)| along[b] - along[a] >= min_length)
        .collect()
}

/// The arc-length spans of `sections` under a cave set piece's massif.
fn cave_spans(terrain: &Terrain, sections: &[CrossSection], along: &[f32]) -> Vec<(f32, f32)> {
    let mut spans = Vec::new();
    for feature in terrain.circuit_features() {
        if feature.cave.is_none() {
            continue;
        }
        let inside: Vec<f32> = sections
            .iter()
            .zip(along)
            .filter(|(section, _)| feature.zone.contains(section.pos, 0.0))
            .map(|(_, &s)| s)
            .collect();
        if let (Some(&lo), Some(&hi)) = (inside.first(), inside.last()) {
            spans.push((lo, hi));
        }
    }
    spans
}
