//! Finding the circuit's tunnels and bridges on its unstamped cross-sections.

use super::*;

/// Shortest tunnel worth boring, in metres: a shorter hump stays a cutting.
const MIN_TUNNEL: f32 = 30.0;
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
const START_CLEAR: f32 = 160.0;
/// Clear road kept between a structure and a town's main street, in metres.
const TOWN_CLEAR: f32 = 70.0;
/// Most of each kind one lap gets, the longest kept.
const MAX_TUNNELS: usize = 3;
const MAX_BRIDGES: usize = 4;

/// The tunnels and bridges for a closed loop of circuit cross-sections (the
/// last a copy of the first), kept clear of the start and of the arc-length
/// spans in `avoid` (the towns' main streets): each as its kind and its
/// first and last section index. Read against the natural ground - call it
/// before the circuit is stamped.
pub(crate) fn plan(
    terrain: &Terrain,
    sections: &[CrossSection],
    avoid: &[(f32, f32)],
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
    for section in sections {
        let ground = ground_across(terrain, section);
        let lowest = ground.iter().cloned().fold(f32::INFINITY, f32::min);
        let highest = ground.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        cover.push(lowest - section.height);
        drop.push(section.height - highest);
        water.push(wet(terrain, section.pos));
    }

    let clear = |first: usize, last: usize| {
        let (a, b) = (along[first], along[last]);
        a > START_CLEAR
            && b < length - START_CLEAR
            && avoid
                .iter()
                .all(|&(lo, hi)| b < lo - TOWN_CLEAR || a > hi + TOWN_CLEAR)
    };

    let tunnels = runs(
        &along,
        |i| cover[i] >= TUNNEL_COVER,
        |i| cover[i] >= GAP_TUNNEL_COVER,
        MIN_TUNNEL,
    );
    let bridges = runs(
        &along,
        |i| drop[i] >= BRIDGE_DROP || water[i],
        |i| drop[i] >= GAP_BRIDGE_DROP || water[i],
        MIN_BRIDGE,
    );
    let mut out: Vec<(Kind, usize, usize)> = Vec::new();
    let mut keep = |found: Vec<(usize, usize)>, kind: &dyn Fn(usize, usize) -> Kind, most| {
        let mut found: Vec<(usize, usize)> =
            found.into_iter().filter(|&(a, b)| clear(a, b)).collect();
        found.sort_by(|x, y| (along[y.1] - along[y.0]).total_cmp(&(along[x.1] - along[x.0])));
        found.truncate(most);
        out.extend(found.into_iter().map(|(a, b)| (kind(a, b), a, b)));
    };
    keep(tunnels, &|_, _| Kind::Tunnel, MAX_TUNNELS);
    keep(
        bridges,
        &|a, b| Kind::Bridge {
            over_water: water[a..=b].iter().any(|&w| w),
        },
        MAX_BRIDGES,
    );
    out.sort_by_key(|&(_, a, _)| a);
    // A bridge straight out of a tunnel mouth (or into one) would need the
    // portal to stand on the deck: keep whichever is longer.
    let mut kept: Vec<(Kind, usize, usize)> = Vec::new();
    for item in out {
        if let Some(last) = kept.last() {
            if along[item.1] - along[last.2] < 30.0 {
                if along[item.2] - along[item.1] > along[last.2] - along[last.1] {
                    kept.pop();
                } else {
                    continue;
                }
            }
        }
        kept.push(item);
    }
    kept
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
