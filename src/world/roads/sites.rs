//! Picking the network's sites from the terrain.

use super::*;

// ---------------------------------------------------------------------------
// Sites
// ---------------------------------------------------------------------------

/// What kind of terrain feature a [`Site`] was picked for - purely
/// descriptive today (diagnostics, `--road-stats`), but the anchor a future
/// settlement-siting pass (#34) will want to tell apart from a mid-route
/// waypoint.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SiteKind {
    /// A saddle between two locally lower and two locally higher
    /// neighbours - the low-cost way through a ridge instead of over it.
    Pass,
    /// A crossing over ground the hydrology pass considers a real river
    /// (see [`RIVER_THRESHOLD`]), shallow and gentle enough to ford rather
    /// than needing a bridge.
    Ford,
    /// Flat, low-lying ground - a valley bottom a route can run along for
    /// free rather than fighting its way across a slope.
    ValleyFloor,
}

/// One candidate network node: a terrain feature worth connecting to,
/// picked once by [`select_sites`] and never moved afterward.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Site {
    pub pos: Vec2,
    pub kind: SiteKind,
    /// The routing grid cell this site was picked at, kept alongside `pos`
    /// so the A* solver can start/end exactly on a grid node rather than
    /// re-deriving one from `pos` through another round of float rounding.
    pub(super) cell: (usize, usize),
}

/// Steepness ([`Terrain::steepness`]) below which ground counts as flat
/// enough for a valley floor or a ford crossing - see [`classify_site`].
const FLAT_STEEPNESS: f32 = 0.05;
/// Steepness range a mountain pass must sit inside: steep enough that it is
/// actually saddle-shaped rather than open plain, shallow enough that the
/// buggy could stand there at all rather than clinging to a cliff face.
const PASS_STEEPNESS: std::ops::Range<f32> = 0.02..0.35;
/// Steepness ceiling for a ford - a real crossing, not a rapids.
const FORD_STEEPNESS: f32 = 0.12;
/// How far below the mean of its own neighbourhood a flat cell's height
/// must sit to count as a valley floor rather than a plateau - the
/// difference between "the ground here happens to be flat" and "this is
/// actually the bottom of something."
const VALLEY_DEPTH_MARGIN: f32 = 1.0;

/// Classifies one routing grid cell as a candidate site, or rules it out.
///
/// Reads only [`Terrain`]'s own public queries (`height`, `steepness`,
/// `is_underwater`, the flow and biome grids under [`Terrain::field`]) -
/// this runs after `Terrain::new` has fully finished, so unlike
/// `crate::world::erosion` or `crate::world::biomes` it never needs the
/// free-function forms those two passes use to work from a bare
/// `WorldField` alone.
fn classify_site(terrain: &Terrain, pos: Vec2) -> Option<SiteKind> {
    if terrain.is_underwater(pos.x, pos.y) {
        return None;
    }

    let h = terrain.height(pos.x, pos.y);
    let steepness = terrain.steepness(pos.x, pos.y);

    // The four cardinal and four diagonal neighbours one grid step away -
    // enough to tell a saddle from a slope from a bowl without needing a
    // wider (and slower) stencil.
    let hn = terrain.height(pos.x, pos.y - ROUTE_SPACING);
    let hs = terrain.height(pos.x, pos.y + ROUTE_SPACING);
    let he = terrain.height(pos.x + ROUTE_SPACING, pos.y);
    let hw = terrain.height(pos.x - ROUTE_SPACING, pos.y);
    let hne = terrain.height(pos.x + ROUTE_SPACING, pos.y - ROUTE_SPACING);
    let hnw = terrain.height(pos.x - ROUTE_SPACING, pos.y - ROUTE_SPACING);
    let hse = terrain.height(pos.x + ROUTE_SPACING, pos.y + ROUTE_SPACING);
    let hsw = terrain.height(pos.x - ROUTE_SPACING, pos.y + ROUTE_SPACING);

    // Ford: sits on a channel the hydrology pass considers a real river -
    // see `write_flow` in `crate::world::erosion` for the encoding this
    // inverts - and is shallow enough on the banks to actually cross.
    if let Some(flow_raw) = terrain.field().flow().sample_nearest(pos.x, pos.y) {
        let drainage_area = (flow_raw as f32 / FLOW_LOG_SCALE).exp() - 1.0;
        if drainage_area > RIVER_THRESHOLD && steepness < FORD_STEEPNESS {
            return Some(SiteKind::Ford);
        }
    }

    // Pass: a saddle - lower on one axis, higher on the perpendicular one -
    // checked on both the cardinal and diagonal axes so a saddle rotated
    // 45 degrees from the grid still gets caught.
    let cardinal_saddle =
        (hn < h && hs < h && he > h && hw > h) || (he < h && hw < h && hn > h && hs > h);
    let diagonal_saddle =
        (hne < h && hsw < h && hnw > h && hse > h) || (hnw < h && hse < h && hne > h && hsw > h);
    if (cardinal_saddle || diagonal_saddle) && PASS_STEEPNESS.contains(&steepness) {
        return Some(SiteKind::Pass);
    }

    // Valley floor: flat, and sitting below its own neighbourhood rather
    // than merely flat at whatever the local elevation happens to be - the
    // latter would also catch plateaus and ridge-top benches.
    let neighbour_mean = (hn + hs + he + hw + hne + hnw + hse + hsw) / 8.0;
    if steepness < FLAT_STEEPNESS && h < neighbour_mean - VALLEY_DEPTH_MARGIN {
        return Some(SiteKind::ValleyFloor);
    }

    None
}

/// Minimum distance kept between any two selected sites, in metres - without
/// this, a cluster of adjacent grid cells all satisfying [`classify_site`]
/// (a whole saddle's worth of qualifying cells, say) would all get kept as
/// separate sites a few metres apart, standing in for what is really one
/// terrain feature.
const MIN_SITE_SPACING: f32 = 220.0;
/// Hard cap on how many sites one seed's network ever carries - bounds the
/// candidate-edge and A* work below regardless of how generous
/// [`classify_site`] turns out to be on an unusually rugged seed.
const MAX_SITES: usize = 28;

/// The three [`SiteKind`]s in a fixed priority order for
/// [`select_sites`]'s round-robin fill - see that function's doc comment.
const SITE_KIND_ORDER: [SiteKind; 3] = [SiteKind::Pass, SiteKind::Ford, SiteKind::ValleyFloor];

/// Scans the routing grid for candidate sites of every kind, then fills the
/// final list round-robin across kinds (in [`SITE_KIND_ORDER`]) rather than
/// in raw scan order.
///
/// Valley floors are common - most of a typical seed's low, gentle ground
/// qualifies - while passes and fords are comparatively rare and often
/// classified later in a plain row-major scan. Filling [`MAX_SITES`]
/// straight from the scan would let whichever kind happens to be abundant
/// (and appears early, near the grid's own top-left) crowd out the other
/// two before the scan ever reaches them - not "no fords this seed" but "no
/// fords found before the cap filled up with valley floors." Round-robin
/// gives every kind a turn each pass, so the final mix actually reflects
/// what the terrain offers rather than an accident of scan order.
pub(super) fn select_sites(terrain: &Terrain) -> Vec<Site> {
    let grid = RouteGrid::of(terrain.field());
    let n = grid.n();
    let mut candidates: [Vec<(usize, usize)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for iz in EDGE_MARGIN_CELLS..n.saturating_sub(EDGE_MARGIN_CELLS) {
        for ix in EDGE_MARGIN_CELLS..n.saturating_sub(EDGE_MARGIN_CELLS) {
            if let Some(kind) = classify_site(terrain, grid.world(ix, iz)) {
                let slot = SITE_KIND_ORDER.iter().position(|k| *k == kind).unwrap();
                candidates[slot].push((ix, iz));
            }
        }
    }

    let mut sites: Vec<Site> = Vec::new();
    let mut cursors = [0usize; 3];
    loop {
        if sites.len() >= MAX_SITES {
            break;
        }
        let mut progressed = false;
        for (slot, kind) in SITE_KIND_ORDER.iter().enumerate() {
            if sites.len() >= MAX_SITES {
                break;
            }
            while let Some(&(ix, iz)) = candidates[slot].get(cursors[slot]) {
                cursors[slot] += 1;
                let pos = grid.world(ix, iz);
                if sites
                    .iter()
                    .any(|s: &Site| s.pos.distance(pos) < MIN_SITE_SPACING)
                {
                    continue;
                }
                sites.push(Site {
                    pos,
                    kind: *kind,
                    cell: (ix, iz),
                });
                progressed = true;
                break;
            }
        }
        if !progressed {
            break;
        }
    }
    sites
}
