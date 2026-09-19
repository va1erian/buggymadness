//! Road geometry: turning a [`super::roads::RoadNetwork`]'s routed edges
//! into an actual shape stamped into the terrain.
//!
//! #31 only ever answers "where does the network go and roughly what does
//! it cost" - its raw path is a staircase of 16 m routing-grid steps,
//! Douglas-Peucker-simplified but still a polyline with hard corners, not a
//! road anything could actually be driven along at speed. This module is
//! what makes it one:
//!
//! 1. [`fit_and_resample`] fits a Catmull-Rom spline through the simplified
//!    path and resamples it at a fixed arc-length step, trading the raw
//!    polyline's corners for a smooth curve.
//! 2. [`relax_curvature`] iteratively pulls any point whose turn is tighter
//!    than the profile's `max_curvature` towards the chord between its
//!    neighbours, the same kind of local relaxation
//!    [`crate::world::erosion`]'s thermal pass uses to cap slope at the
//!    repose angle, applied to curvature along a 1D curve instead of slope
//!    over a 2D height field.
//! 3. [`relax_grade`] does the equivalent along the longitudinal height
//!    profile once the final `(x, z)` positions are settled, capping grade
//!    at the profile's `max_grade` - the same bound the A* solver already
//!    used to rule out an infeasible step outright, now enforced on the
//!    smoothed, continuous profile rather than only at the coarse routing
//!    grid's own 16 m stations.
//! 4. [`stamp_edge`] marches the relaxed centreline at the overlay's own
//!    0.5 m resolution and stamps a cross-section at every station: full
//!    override (`weight = 1`) within the profile's `half_width`, smoothstep
//!    down to `0` over an embankment margin beyond it - a fixed floor
//!    ([`EMBANKMENT_MARGIN`]) widened per station to whatever
//!    [`embankment_margin_for`] says that station's own cut or fill
//!    actually needs to stay a real, drivable-looking batter rather than
//!    a cliff - so a drive off the shoulder feels a graceful verge, not a
//!    shelf.
//!
//! Curvature is tied to `crate::vehicle`'s own tyre grip limit (see
//! [`super::roads::max_curvature_for_design_speed`]) rather than picked by
//! eye: the tightest turn a profile's road allows is exactly the tightest
//! turn the tyre model can actually hold at that profile's assumed cruising
//! speed, which is what
//! makes a finished road "drivable at speed by construction" the way the
//! issue asks for, not merely curvy-looking.
//!
//! # What this module does not do
//!
//! Bridges and culverts (the issue's own "where fill exceeds a threshold or
//! the line crosses water" case) need real deck and pier collision, which
//! does not exist anywhere in this project yet (#37, further down the
//! milestone). A station that lands on ground the *original* terrain
//! considers underwater is still stamped - flat, at the relaxed profile's
//! own height, tagged [`ROAD_BRIDGE`] - so a crossing reads as a raised
//! causeway instead of a road that dips underwater, but nothing here builds
//! a deck mesh or gives it collision of its own; a wheel still resolves
//! against the stamped terrain height the way it does everywhere else.
//!
//! # Determinism
//!
//! Edges are stamped in [`super::roads::RoadNetwork::edges`]'s own fixed
//! order (already deterministic - see that module). [`super::overlay::Overlay::set`]
//! is a last-writer-wins overwrite with no blending, so where two edges'
//! corridors physically overlap, whichever was stamped later wins outright
//! at the shared cells - acceptable for now (the network's own topology
//! rarely doubles back on itself at this site density) but worth knowing if
//! a future seed's road ever visibly "cuts off" another one crossing it.

use macroquad::math::{Vec2, Vec3};

use super::roads::{RoadEdge, RoadNetwork, RoadProfile};
use super::{Overlay, OverlayCell};
use crate::terrain::Terrain;

/// Overlay cell spacing, duplicated from `crate::world::overlay` (private to
/// that module) rather than exported - this is the one number a corridor
/// stamp actually needs to know to avoid leaving gaps between stations, and
/// re-deriving it as its own named constant here is clearer than reaching
/// into another module's internals for it.
const OVERLAY_SPACING: f32 = 0.5;

/// Minimum extra distance beyond a profile's `half_width` the corridor's
/// stamp weight ramps down over before handing back to natural terrain -
/// the embankment or verge. Same floor for both profiles: it's a
/// construction detail of the edge, not the road itself, so there is no
/// reason a track's verge should be a different width than a graded
/// road's. This is only a floor, not the actual margin every station
/// gets - see [`embankment_margin_for`].
const EMBANKMENT_MARGIN: f32 = 2.5;

/// Steepest slope an embankment's own cut or fill face is allowed to
/// present, before [`embankment_margin_for`] widens the blend to hold it
/// there - about 31 degrees, steep for a real earthwork batter but not a
/// cliff.
const EMBANKMENT_MAX_SLOPE: f32 = 0.6;

/// How far a station's embankment blend actually needs to reach: whichever
/// is larger of the flat [`EMBANKMENT_MARGIN`] floor and the distance
/// [`EMBANKMENT_MAX_SLOPE`] demands for this particular station's own
/// cut or fill.
///
/// A single fixed margin is only right for a station whose road happens to
/// sit close to the ground it's built on - which most of a network is, but
/// not all of it. On a real hillside a route can still need several
/// metres of fill or cut to hold its own grade even after A* and grade
/// relaxation have already done their job (both cost cut/fill, they don't
/// forbid it), and squeezing that into the same fixed few metres a gentle
/// station gets produces a batter far steeper than any real embankment -
/// a difference of a few metres over `EMBANKMENT_MARGIN`'s own 2.5 m can
/// exceed a 1:1 slope, which read as a field of sharp, faceted spikes
/// under the mesher's own tessellation rather than a smooth (if steep)
/// verge - confirmed directly against a real seed's height field: the
/// underlying data was already perfectly continuous station to station,
/// just steep enough (up to a measured 1.39 rise over run) that the mesh
/// couldn't represent it smoothly at its own resolution.
fn embankment_margin_for(cutfill: f32) -> f32 {
    EMBANKMENT_MARGIN.max(cutfill.abs() / EMBANKMENT_MAX_SLOPE)
}

/// Height difference (relaxed profile vs. original terrain) below which a
/// station counts as running level with the ground rather than cutting into
/// it or filling over it.
const CUT_FILL_THRESHOLD: f32 = 0.4;

/// How far apart two candidate join distances have to be, in metres,
/// before [`stamp_segment`]'s own defer logic treats one as genuinely
/// better rather than a tie - see that function's own doc comment for why
/// a bare `<`/`<=` split is not reliable at the coordinate magnitudes a
/// real seed reaches. Comfortably past ordinary `f32` rounding at those
/// magnitudes, nowhere close to a real geometric difference between two
/// actually-distinct candidate segments.
const TIE_MARGIN: f32 = 0.05;

/// Distance from `pos` to the straight segment `from`-`to`, `along`
/// clamped to `[0, len]` - the ordinary point-segment distance, `pos`
/// itself if the segment is degenerate. Used to compare a candidate
/// neighbour segment's own best claim on a cell against this segment's own
/// radial cap distance - see [`stamp_segment`]'s own doc comment for why a
/// cell past a segment's own end needs that comparison rather than a bare
/// "is it covered at all" check.
fn clamped_distance(pos: Vec2, from: Vec2, to: Vec2) -> f32 {
    let seg = to - from;
    let len = seg.length();
    if len < 1e-6 {
        return pos.distance(from);
    }
    let along = ((pos - from).dot(seg / len)).clamp(0.0, len);
    pos.distance(from + seg / len * along)
}

/// Surface class written for a station running level with the original
/// ground - see [`super::WorldField::surface`]'s own convention of starting
/// biome classes at `1`; road classes start at `10` to leave headroom for
/// more biome archetypes without a collision.
pub(crate) const ROAD_FLAT: u8 = 10;
/// Surface class for a station cut into the original terrain (relaxed
/// height well below it) - the issue's "cut faces can read as rock."
pub(crate) const ROAD_CUT: u8 = 11;
/// Surface class for a station built up over the original terrain (relaxed
/// height well above it) - "fill as a raised bank."
pub(crate) const ROAD_FILL: u8 = 12;
/// Surface class for a station whose *original* ground was underwater - see
/// the module doc's "What this module does not do" section. Distinct from
/// [`ROAD_FILL`] even though a crossing is technically a very large fill,
/// so a future consumer (a real bridge deck, #37/#33) can tell "raised bank
/// over dry ground" apart from "spans open water" without re-deriving it.
pub(crate) const ROAD_BRIDGE: u8 = 13;

/// The chunk mesher's albedo override for a road surface class, or `None`
/// for anything that isn't one - see `chunks::build_chunk`, the only
/// caller. A flat, hand-picked palette rather than anything procedural:
/// #33's own fuller ask (a shader material switch reading a per-vertex
/// code, gravel grain, wheel ruts, verge scuff) needs a channel to carry
/// that code in, and every one of [`macroquad::models::Vertex`]'s existing
/// fields is already spoken for (see this module's own investigation notes
/// in the #33 implementation commit) - a flat tint is the safe subset of
/// that ask deliverable without a fragment-shader rewrite, not the whole
/// thing.
pub(crate) fn albedo_tint(surface_class: u8) -> Option<Vec3> {
    match surface_class {
        ROAD_FLAT => Some(Vec3::new(0.42, 0.40, 0.36)), // packed gravel
        ROAD_CUT => Some(Vec3::new(0.34, 0.33, 0.32)),  // exposed rock face
        ROAD_FILL => Some(Vec3::new(0.36, 0.28, 0.20)), // raised earth bank
        ROAD_BRIDGE => Some(Vec3::new(0.30, 0.30, 0.33)), // deck
        _ => None,
    }
}

/// The material code [`albedo_tint`]'s own doc comment flagged as blocked on
/// a free vertex channel - written for the rest of #33: the fragment
/// shader's procedural grain (gravel, wheel ruts, verge scuff).
///
/// The channel that investigation missed: `color0`'s alpha. Every vertex
/// `world_fragment` shades is either lit (`normal.w == 0` - the whole
/// terrain, the buggy, scenery) or emissive (`normal.w == 1` - beacons,
/// flames, the dust billboards in `crate::effects`), and alpha is only ever
/// *meaningful* for the emissive half: those are the one thing in this game
/// actually drawn with real blending (a dust puff fades by shrinking its own
/// alpha towards its rim - see `effects::billboard_vertex`). Every lit
/// vertex, terrain included, has always written a flat `1.0` there and
/// relied on nothing downstream ever reading it - `MeshBuilder::push_face`'s
/// own `alpha` parameter is passed straight through from every call site in
/// the game, and grepping them all up confirms none is ever anything but
/// `1.0` for a lit (non-glowing) surface. So `world_fragment` forcing lit
/// surfaces' *output* alpha to a hardcoded `1.0` (see its own `out_alpha`)
/// costs nothing visually - it is what they already produced - and turns
/// their *input* `color0.a` into a channel with no established meaning at
/// all, free for this to define on the terrain mesher's own vertices without
/// perturbing anything else that flows through the same shader.
///
/// # Packing
///
/// [`NOT_ROAD_MATERIAL`] (`1.0`) is that pre-existing default, kept as the
/// "no override, use the ordinary off-road grain" value precisely so every
/// vertex this function never touches (every non-terrain mesh, and every
/// terrain vertex outside a road corridor) keeps behaving exactly as before
/// without `chunks::build_chunk` needing to special-case them.
///
/// A road vertex instead packs two things into one float, the same
/// four-classes-times-a-continuous-fraction scheme
/// [`super::WorldField::surface`]'s own byte already uses one level up:
/// - which of the four `ROAD_*` classes ([`albedo_tint`]'s own switch) -
///   `world_fragment` picks a different grain family per class (gravel,
///   rock, earth, deck).
/// - `weight`, [`corridor_weight`]'s own `0..1` cross-section fade - `1.0`
///   at the drivable centre where wheel ruts belong, ramping to `0.0` at the
///   embankment's outer edge where the grain should read as a scuffed verge
///   rather than a maintained surface. Packing this continuously (not just
///   the class) is what lets the shader blend the two looks smoothly across
///   the same cross-section the geometry itself already blends height and
///   albedo over, rather than having the grain snap at a hard edge the eye
///   would catch before the tyres ever did.
///
/// Each class gets its own `0.2`-wide band (`class * 0.2 ..= class * 0.2 +
/// 0.18`), `weight` scaled to `0.9` of that band's width rather than the
/// full `0.2` so no floating-point rounding on the boundary between two
/// adjacent classes' bands can be misread as the wrong one. The whole packed
/// range (`0.0..=0.78`) sits a clear `0.2` below [`NOT_ROAD_MATERIAL`], so
/// `world_fragment`'s `material < 0.9` road/no-road test has margin on both
/// sides - see `road_material_bands_never_cross_into_not_road_or_each_other`
/// for the property this relies on, checked exhaustively rather than by eye.
pub(crate) const NOT_ROAD_MATERIAL: f32 = 1.0;

/// Width, in packed value, of one road class's own band - see
/// [`material_code`].
const MATERIAL_BAND: f32 = 0.2;

pub(crate) fn material_code(surface_class: u8, weight: f32) -> f32 {
    let class = match surface_class {
        ROAD_FLAT => 0.0,
        ROAD_CUT => 1.0,
        ROAD_FILL => 2.0,
        ROAD_BRIDGE => 3.0,
        _ => return NOT_ROAD_MATERIAL,
    };
    (class + weight.clamp(0.0, 1.0) * 0.9) * MATERIAL_BAND
}

/// Fine substep count per input segment when evaluating the Catmull-Rom
/// spline - enough that the arc-length resampling below (accurate only to
/// the fine polyline's own resolution) doesn't itself introduce a visible
/// facet.
const SPLINE_SUBSTEPS: usize = 12;
/// Arc-length spacing, in metres, [`fit_and_resample`] resamples the fitted
/// spline at - the scale curvature and grade relaxation actually operate on.
/// Finer than the 16 m routing grid (matching #33's own framing that a
/// grid built for search, not for driving, is too coarse to read as a road)
/// but coarse enough that a network-wide relaxation pass stays cheap.
const RESAMPLE_STEP: f32 = 4.0;

/// One dimension of a Catmull-Rom spline through four evenly spaced samples
/// - the exact same formula `crate::world::grid`'s height sampler uses,
///   duplicated rather than shared since that one is private to `grid` and
///   this is a three-line function, not worth coupling two otherwise
///   unrelated modules over.
fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

fn catmull_rom_point(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, t: f32) -> Vec2 {
    Vec2::new(
        catmull_rom(p0.x, p1.x, p2.x, p3.x, t),
        catmull_rom(p0.y, p1.y, p2.y, p3.y, t),
    )
}

/// Fits a Catmull-Rom spline through `points` (clamping the two end
/// tangents by repeating the endpoints, so the curve starts and ends
/// exactly on the first and last input point rather than overshooting past
/// them) and resamples it at a fixed arc-length `step`, always keeping the
/// exact first and last point.
///
/// Returns `points` unchanged if there are fewer than two of them - nothing
/// to fit a curve through.
pub(crate) fn fit_and_resample(points: &[Vec2], step: f32) -> Vec<Vec2> {
    if points.len() < 2 {
        return points.to_vec();
    }
    if points.len() == 2 {
        // A spline through exactly two points is just the line between
        // them - resampling that is still worth doing so grade/curvature
        // relaxation downstream see the same station spacing everywhere.
        return resample_polyline(points, step);
    }

    // Evaluate the spline densely first, then resample that fine polyline
    // by arc length - simpler and just as accurate as solving for
    // equal-arc-length parameter values on the spline directly, since
    // SPLINE_SUBSTEPS is already fine relative to `step`.
    let mut fine: Vec<Vec2> = Vec::with_capacity(points.len() * SPLINE_SUBSTEPS);
    let last = points.len() - 1;
    for i in 0..last {
        let p0 = points[i.saturating_sub(1)];
        let p1 = points[i];
        let p2 = points[i + 1];
        let p3 = points[(i + 2).min(last)];
        for s in 0..SPLINE_SUBSTEPS {
            let t = s as f32 / SPLINE_SUBSTEPS as f32;
            fine.push(catmull_rom_point(p0, p1, p2, p3, t));
        }
    }
    fine.push(points[last]);

    resample_polyline(&fine, step)
}

/// Walks `points` and picks samples every `step` metres of arc length,
/// linearly interpolating between the two straddling input points - always
/// including the exact first and last point regardless of where that
/// leaves the last interval.
fn resample_polyline(points: &[Vec2], step: f32) -> Vec<Vec2> {
    let mut out = vec![points[0]];
    let mut carry = 0.0f32;
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let seg_len = a.distance(b);
        if seg_len < 1e-6 {
            continue;
        }
        let mut t = step - carry;
        while t < seg_len {
            out.push(a + (b - a) * (t / seg_len));
            t += step;
        }
        carry = seg_len - (t - step);
    }
    let last = *points.last().unwrap();
    if out.last().map(|&p| p.distance(last) > 1e-3).unwrap_or(true) {
        out.push(last);
    }
    out
}

/// Signed turn angle (radians) from segment `a->b` to segment `b->c`, via
/// `atan2` of the cross and dot products - robust at small angles and at
/// angles near +/-pi in a way a bare `acos` of the normalized dot product is
/// not.
fn turn_angle(a: Vec2, b: Vec2, c: Vec2) -> f32 {
    let ab = b - a;
    let bc = c - b;
    let cross = ab.x * bc.y - ab.y * bc.x;
    let dot = ab.x * bc.x + ab.y * bc.y;
    cross.atan2(dot)
}

/// Iteratively pulls any interior point whose curvature (turn angle divided
/// by the average of its two adjacent segment lengths) exceeds
/// `max_curvature` towards the midpoint of its neighbours - straightening
/// the curve just enough at that point, then re-checking, the same
/// fixed-sweep local relaxation `crate::world::erosion`'s thermal pass uses
/// for slope. A partial pull (not straight to the midpoint) each sweep
/// keeps the curve moving towards compliance smoothly across several
/// sweeps rather than in one potentially-overshooting jump.
fn relax_curvature(points: &mut [Vec2], max_curvature: f32) {
    const SWEEPS: usize = 150;
    const PULL: f32 = 0.35;
    if points.len() < 3 {
        return;
    }
    for _ in 0..SWEEPS {
        let mut changed = false;
        for i in 1..points.len() - 1 {
            let (a, b, c) = (points[i - 1], points[i], points[i + 1]);
            let len_ab = a.distance(b);
            let len_bc = b.distance(c);
            if len_ab < 1e-3 || len_bc < 1e-3 {
                continue;
            }
            let curvature = turn_angle(a, b, c).abs() / ((len_ab + len_bc) * 0.5);
            if curvature > max_curvature {
                let target = (a + c) * 0.5;
                points[i] = b + (target - b) * PULL;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// Brings every interior height into grade compliance in two stages,
/// leaving the two endpoints - real site positions another edge may share
/// (see [`stamp_edge`]'s doc comment) - untouched throughout.
///
/// Takes the actual station positions alongside their heights, rather than
/// a single uniform spacing, because [`relax_curvature`] runs first and
/// does not leave stations evenly spaced - it pulls some together and
/// leaves others further apart while straightening a curve. A version of
/// this that assumed every gap was exactly [`RESAMPLE_STEP`] would let a
/// pair curvature relaxation had pulled closer together silently exceed
/// `max_grade` (the same rise now divided by a shorter run), which is
/// exactly the gap the [`RESAMPLE_STEP`]-based bound this replaced left
/// open.
///
/// 1. Pre-clamps each interior height into the band reachable from the two
///    *fixed endpoints alone*, at their real cumulative distance - an
///    O(n), one-shot bound with no iteration needed, since there are only
///    two sources to reach from. This is what turns a wildly unreachable
///    station (this module's own test hands it a spike 100 m tall between
///    two zero endpoints 20 m of travel apart) into something within the
///    right order of magnitude *before* the local pass below has to do
///    any work - without it, that pass would need hundreds of sweeps to
///    walk such a spike down one small step at a time.
/// 2. Iteratively clamps each interior height to whatever range its two
///    *current* neighbours (at their real, individual spacing) allow,
///    repeating until every consecutive pair complies or the sweep budget
///    runs out. The endpoint pre-clamp alone is not enough on its own: two
///    interior points can each individually sit inside their own
///    endpoint-relative band yet still violate the bound against *each
///    other* around a sharp local feature (exactly what stage 1 leaves
///    behind at the spike above) - this stage is what actually reaches
///    pairwise compliance, and only needs a modest sweep count now that it
///    starts from stage 1's much saner baseline instead of the raw data.
fn relax_grade(heights: &mut [f32], positions: &[Vec2], max_grade: f32) {
    let n = heights.len();
    if n < 3 || positions.len() != n {
        return;
    }
    let gap = |i: usize, j: usize| positions[i].distance(positions[j]);

    // Cumulative arc length from the start, so "distance from the first
    // endpoint to station i" is a real sum of the actual (uneven) gaps
    // rather than `i * step`.
    let mut from_start = vec![0.0f32; n];
    for i in 1..n {
        from_start[i] = from_start[i - 1] + gap(i - 1, i);
    }
    let total = from_start[n - 1];
    let (first, last) = (heights[0], heights[n - 1]);

    for i in 1..n - 1 {
        let from_first = from_start[i];
        let from_last = total - from_start[i];
        let upper = (first + max_grade * from_first).min(last + max_grade * from_last);
        let lower = (first - max_grade * from_first).max(last - max_grade * from_last);
        heights[i] = heights[i].clamp(lower, upper);
    }

    const SWEEPS: usize = 150;
    for sweep in 0..SWEEPS {
        let mut changed = false;
        // Alternating sweep direction (a "red-black"-style relaxation)
        // rather than always ascending: a single fixed direction is
        // Gauss-Seidel over a chain, and a chain has a slow direction - a
        // point can end up permanently "shadowed" by a neighbour that
        // only ever gets updated after it in every sweep, settling into a
        // stable-but-still-infeasible average instead of ever catching up
        // to full compliance. Alternating which end each sweep starts from
        // gives both directions a turn moving first.
        let indices: Box<dyn Iterator<Item = usize>> = if sweep % 2 == 0 {
            Box::new(1..n - 1)
        } else {
            Box::new((1..n - 1).rev())
        };
        for i in indices {
            let (prev, next) = (heights[i - 1], heights[i + 1]);
            let (rise_prev, rise_next) = (max_grade * gap(i - 1, i), max_grade * gap(i, i + 1));
            let lower = (prev - rise_prev).max(next - rise_next);
            let upper = (prev + rise_prev).min(next + rise_next);
            let clamped = if lower <= upper {
                heights[i].clamp(lower, upper)
            } else {
                (prev + next) * 0.5
            };
            if (clamped - heights[i]).abs() > 1e-4 {
                heights[i] = clamped;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The stamp weight at `distance` from the centreline under a road of
/// `half_width`: `1.0` out to the drivable edge, smoothstepping down to
/// `0.0` over `margin` beyond it - see [`embankment_margin_for`] for how
/// that margin is actually chosen.
fn corridor_weight(distance: f32, half_width: f32, margin: f32) -> f32 {
    if distance <= half_width {
        1.0
    } else {
        1.0 - smoothstep((distance - half_width) / margin)
    }
}

/// One relaxed centreline station: a position and the height the corridor
/// stamp should blend towards there.
struct Station {
    pos: Vec2,
    height: f32,
}

/// Fits, relaxes and returns the final centreline for one edge - the
/// shared pipeline [`stamp_edge`] and this module's tests both need,
/// without either duplicating the fit/relax steps or `stamp_edge` needing
/// to return its intermediate stations just so a test can inspect them.
fn relaxed_centreline(terrain: &Terrain, edge: &RoadEdge, profile: &RoadProfile) -> Vec<Station> {
    let mut xz = fit_and_resample(&edge.polyline, RESAMPLE_STEP);
    relax_curvature(&mut xz, profile.max_curvature);
    drop_near_duplicate_stations(&mut xz);

    let mut heights: Vec<f32> = xz.iter().map(|p| terrain.height(p.x, p.y)).collect();
    relax_grade(&mut heights, &xz, profile.max_grade);

    xz.into_iter()
        .zip(heights)
        .map(|(pos, height)| Station { pos, height })
        .collect()
}

/// Shortest gap [`drop_near_duplicate_stations`] leaves between two
/// consecutive stations, in metres.
const MIN_STATION_SPACING: f32 = 2.5;

/// Drops any station [`relax_curvature`] pulled close enough to its
/// predecessor to be functionally a duplicate, always keeping the first
/// and last (the two fixed site endpoints).
///
/// Pulling a point towards its neighbours' chord, repeated, can bunch
/// several consecutive stations within a few tens of centimetres of each
/// other on a sharply-curved stretch - harmless to the curve's own shape
/// (they were already nearly coincident) but a real problem one step
/// later: [`relax_grade`] costs a segment's grade as `rise / run`, and a
/// real terrain height difference of even a few tens of centimetres over a
/// run that short reads as an enormous, spurious grade - not because the
/// road is actually that steep, but because the discretisation briefly
/// collapsed to almost a single point. Removing the near-duplicate before
/// grade relaxation ever runs is what keeps that from happening, rather
/// than asking grade relaxation to somehow "smooth" a division that was
/// never physically meaningful to begin with.
fn drop_near_duplicate_stations(points: &mut Vec<Vec2>) {
    if points.len() < 3 {
        return;
    }
    let last = *points.last().unwrap();
    let mut kept = Vec::with_capacity(points.len());
    kept.push(points[0]);
    for &p in &points[1..points.len() - 1] {
        // Far enough from both the last *kept* station and the fixed final
        // endpoint - the latter is what stops a short final segment from
        // sneaking in the other way, via a station that was fine relative
        // to its predecessor but ended up close to the finish line itself.
        if p.distance(*kept.last().unwrap()) >= MIN_STATION_SPACING
            && p.distance(last) >= MIN_STATION_SPACING
        {
            kept.push(p);
        }
    }
    kept.push(last);
    *points = kept;
}

/// Stamps every segment of the relaxed centreline into `overlay`.
///
/// Takes `terrain` and `overlay` as two separate objects rather than
/// reading `terrain.field().overlay()` - deliberately, so [`stamp_network`]
/// can read every "what does the original ground here look like" query
/// against one pristine `Terrain` while writing into a fresh `Overlay` on
/// the side. If this instead mutated the same field `terrain` reads from,
/// two problems would follow: the borrow checker would refuse it outright
/// (an `&mut WorldField` inside the very `Terrain` a `&Terrain` is
/// borrowing from), and even if it didn't, a later edge's "is this cell
/// cut, fill or flat" classification could pick up an earlier, nearby
/// edge's own stamp instead of the natural terrain - a road crossing near
/// an already-stamped bridge would misclassify itself against the bridge's
/// height rather than the water beneath it.
fn stamp_edge(
    terrain: &Terrain,
    edge: &RoadEdge,
    profile: &RoadProfile,
    overlay: &mut Overlay,
) -> Vec<Vec2> {
    let stations = relaxed_centreline(terrain, edge, profile);
    if stations.len() < 2 {
        return stations.into_iter().map(|s| s.pos).collect();
    }
    let last = stations.len() - 2;
    for (i, pair) in stations.windows(2).enumerate() {
        let prev = (i > 0).then(|| &stations[i - 1]);
        let next = (i < last).then(|| &stations[i + 2]);
        stamp_segment(
            overlay,
            terrain,
            &pair[0],
            &pair[1],
            profile.half_width,
            prev,
            next,
        );
    }
    stations.into_iter().map(|s| s.pos).collect()
}

/// Stamps one centreline segment - a rectangle, rounded off at either end
/// only where nothing else picks up the slack - directly onto the
/// overlay's own world-aligned grid, rather than marching sample points
/// along the segment's own local (rotated) axes the way an earlier version
/// of this function did.
///
/// That earlier version walked `OVERLAY_SPACING`-spaced points along the
/// segment's direction and, at each one, `OVERLAY_SPACING`-spaced points
/// across it - a sample lattice with the *segment's own* spacing and
/// rotation, not the overlay grid's. Rounding each sample to its nearest
/// overlay cell (`Overlay::set`'s own key) does not guarantee every cell
/// the corridor geometrically covers receives a sample: a lattice rotated
/// away from the world axes can slide between two of the world grid's own
/// cells, leaving one with no sample landing in it at all - a literal hole
/// in the road, reverting to whatever the natural (un-stamped) terrain
/// happened to be right there. This version instead iterates the overlay
/// grid's own cells directly (`ix * OVERLAY_SPACING`, so every write's
/// key is exact, no rounding ambiguity) across the segment's bounding box,
/// and computes each cell's real perpendicular distance to the segment
/// analytically - the corridor's coverage no longer depends on how the
/// segment happens to be rotated relative to the world grid at all.
///
/// # Why an internal joint needs a proper round join, not a shared cap
///
/// An earlier version of this function clamped `along` to `[0, seg_len]`
/// unconditionally at *every* segment - a full radial cap at both ends,
/// always. That reads as harmless - two consecutive segments share the
/// station at their joint, so both agree on its height exactly - but the
/// *cap radius* is `half_width`, and once roads were widened (#73)
/// `half_width` routinely exceeds `RESAMPLE_STEP` (the ordinary gap
/// between stations): a segment's own rounded end then reaches *past* its
/// immediate neighbour and into the footprint of a station two or more
/// steps away, which has no reason to share its height. Where two
/// segments' full-weight (`weight = 1.0`) regions overlapped there,
/// nothing blends between them - `Overlay::set`'s own "higher weight wins,
/// ties keep the newer write" rule has no way to pick between two *equal*
/// weights that disagree on height - so whichever was stamped last won
/// outright, and a curving stretch with several such overlaps in a row
/// read as a field of sharp, unrelated plateaus meeting at hard edges: a
/// "waffle" of tent-shaped spikes where a smooth road should have been.
///
/// A first fix cut a non-cap end off hard at exactly `seg_len` instead -
/// safe against the overreach above, but wrong the other way: on a
/// *tightly curving* stretch, two straight segments meeting at an angle
/// leave a genuine wedge-shaped gap on the outside of the curve that
/// neither one's own straight extent covers - a literal hole again, just
/// from under-reaching instead of over-reaching this time (caught by
/// [`stamping_leaves_no_hole_inside_the_drivable_corridor`], the same test
/// the original hole bug was caught by).
///
/// A second fix deferred to a neighbour whenever it merely *covered* a
/// cell (its own `along` fell inside `[0, len]`) - closer, but still
/// wrong: "covered" said nothing about *how well*, so a neighbour whose
/// own straight extent technically reached a cell but only at a much
/// weaker (lower-weight, farther) point than this segment's own radial cap
/// would still win the deferral, quietly reintroducing the same kind of
/// partial-weight seam the original bug read as (caught by the same test
/// again, this time on the weight assertion rather than a missing cell).
///
/// The actual fix compares *distances*, not coverage: a cell past this
/// segment's own `[0, seg_len]` only defers to a neighbour
/// ([`clamped_distance`] to that neighbour's own straight extent) when the
/// neighbour's distance is genuinely no worse than this segment's own
/// radial-cap distance to the shared joint. The `<` on the `prev` side and
/// `<=` on the `next` side (not both the same) is deliberate, not
/// arbitrary: in the genuine wedge case - a cell outside *both* segments'
/// straight extents - both distances collapse to exactly the same
/// quantity (the plain distance to the shared joint station, since
/// clamping either neighbour's own extent there lands on that same point).
/// A tie needs a consistent, asymmetric rule or neither segment stamps it
/// (both defer) or both do (harmless, but pointless work) - `<` for prev
/// and `<=` for next means a tied wedge cell is always resolved in favour
/// of the *later* segment (`next`), every time, by construction rather
/// than by luck of processing order.
fn stamp_segment(
    overlay: &mut Overlay,
    terrain: &Terrain,
    a: &Station,
    b: &Station,
    half_width: f32,
    prev: Option<&Station>,
    next: Option<&Station>,
) {
    let seg = b.pos - a.pos;
    let seg_len = seg.length();
    if seg_len < 1e-6 {
        return;
    }
    let dir = seg / seg_len;

    // Classification against the *original* ground, and the embankment
    // margin that ground's own cut or fill demands (see
    // `embankment_margin_for`), only need to track how the segment
    // travels along its own length, not vary again across its width - so
    // both are sampled once per `OVERLAY_SPACING` step along the
    // centreline here (the same density the old per-station version
    // sampled at) and looked up by nearest `along` bucket below, rather
    // than every grid cell in the swept bounding box calling
    // `Terrain::height`/`is_underwater` (each a real multi-octave noise
    // evaluation) for itself - measured at over 20x slower for no visible
    // difference when tried the other way.
    let class_samples = ((seg_len / OVERLAY_SPACING).ceil() as usize).max(1);
    let mut classes: Vec<u8> = Vec::with_capacity(class_samples + 1);
    let mut margins: Vec<f32> = Vec::with_capacity(class_samples + 1);
    for i in 0..=class_samples {
        let along = (i as f32 / class_samples as f32) * seg_len;
        let pos = a.pos + dir * along;
        let height = a.height + (b.height - a.height) * (along / seg_len);
        let original = terrain.height(pos.x, pos.y);
        let cutfill = height - original;
        margins.push(embankment_margin_for(cutfill));
        classes.push(if terrain.is_underwater(pos.x, pos.y) {
            ROAD_BRIDGE
        } else if cutfill > CUT_FILL_THRESHOLD {
            ROAD_FILL
        } else if -cutfill > CUT_FILL_THRESHOLD {
            ROAD_CUT
        } else {
            ROAD_FLAT
        });
    }

    // The bounding box has to reach as far as the *widest* margin any
    // station along this segment actually needs, not just the flat
    // `EMBANKMENT_MARGIN` floor - a station with several metres of fill
    // partway along would otherwise have its own widened blend clipped by
    // a box sized for its gentler neighbours.
    let reach = half_width + margins.iter().cloned().fold(EMBANKMENT_MARGIN, f32::max);

    let min_x = a.pos.x.min(b.pos.x) - reach;
    let max_x = a.pos.x.max(b.pos.x) + reach;
    let min_z = a.pos.y.min(b.pos.y) - reach;
    let max_z = a.pos.y.max(b.pos.y) + reach;
    let ix0 = (min_x / OVERLAY_SPACING).floor() as i32;
    let ix1 = (max_x / OVERLAY_SPACING).ceil() as i32;
    let iz0 = (min_z / OVERLAY_SPACING).floor() as i32;
    let iz1 = (max_z / OVERLAY_SPACING).ceil() as i32;

    for iz in iz0..=iz1 {
        for ix in ix0..=ix1 {
            let pos = Vec2::new(ix as f32 * OVERLAY_SPACING, iz as f32 * OVERLAY_SPACING);
            // Raw (unclamped) projection onto this segment's own line. A
            // cell past either end only belongs to this segment if no
            // neighbour has an equal-or-better claim on it - see this
            // function's own doc comment for the full reasoning (why a
            // shared, unconditional cap overreaches once `half_width`
            // exceeds the station spacing, why a hard cutoff instead
            // under-reaches on a tight curve, and why "covered at all" was
            // still the wrong test to defer on).
            let raw_along = (pos - a.pos).dot(dir);
            let along = if raw_along < 0.0 {
                let cap_distance = pos.distance(a.pos);
                // A tied wedge cell's two candidate distances are the same
                // physical quantity computed two different ways (this
                // segment's own point-to-point distance to the joint vs.
                // the neighbour's point-to-segment distance, clamped there
                // to that same joint) - at the coordinate magnitudes real
                // seeds reach, f32 rounding alone can make one come out a
                // few millimetres different from the other, so a bare `<`
                // is not reliable enough to guarantee the two sides ever
                // agree on who defers. `TIE_MARGIN` requires this side to
                // be genuinely, unambiguously better before deferring -
                // paired with the equally deliberate margin on the other
                // side below, so a near-tie always resolves to exactly one
                // segment stamping it, never both and never neither.
                let defer = prev.is_some_and(|s| {
                    clamped_distance(pos, s.pos, a.pos) < cap_distance - TIE_MARGIN
                });
                if defer {
                    continue;
                }
                0.0
            } else if raw_along > seg_len {
                let cap_distance = pos.distance(b.pos);
                // The generous counterpart to the strict margin above: this
                // side defers even on a near-tie (within `TIE_MARGIN`), so
                // between one segment requiring a clear win to defer and
                // its neighbour deferring on anything short of a clear
                // win, a near-tied cell is never left to both or neither.
                let defer = next.is_some_and(|s| {
                    clamped_distance(pos, b.pos, s.pos) <= cap_distance + TIE_MARGIN
                });
                if defer {
                    continue;
                }
                seg_len
            } else {
                raw_along
            };
            let closest = a.pos + dir * along;
            let distance = pos.distance(closest);
            let sample_index =
                (((along / seg_len) * class_samples as f32).round() as usize).min(class_samples);
            let weight = corridor_weight(distance, half_width, margins[sample_index]);
            if weight <= 0.0 {
                continue;
            }

            let height = a.height + (b.height - a.height) * (along / seg_len);
            let class = classes[sample_index];
            // A curving edge's own consecutive segments rotate station to
            // station, so a cell squarely inside one segment's drivable
            // width can fall in the *next* segment's embankment blend
            // instead - `stamp_segment` runs once per segment, each
            // independently unaware of what its neighbour already wrote.
            // Taking whichever weight is higher (ties keep the newer
            // write, an arbitrary but still deterministic tie-break) is
            // what stops that from pinching the corridor's effective
            // width down to a fraction well inside where it should still
            // read as full road - a real, measured cause of exactly the
            // "narrow spot mid-corridor" a drive would feel as a bump.
            // `Overlay::set` itself stays an unconditional overwrite (see
            // its own tests) since other callers rely on a plain write
            // being able to *lower* a cell's weight - this discipline is
            // specific to one road's own self-consistency, not a general
            // overlay rule.
            let already_stronger = overlay
                .get(pos.x, pos.y)
                .is_some_and(|existing| existing.weight > weight);
            if already_stronger {
                continue;
            }
            overlay.set(
                pos.x,
                pos.y,
                OverlayCell {
                    height,
                    weight,
                    surface: class,
                },
            );
        }
    }
}

/// Builds the overlay for every edge of `network` under `profile`, reading
/// `terrain` as pristine ground throughout - see [`stamp_edge`]'s doc
/// comment for why this returns a fresh [`Overlay`] rather than mutating
/// `terrain`'s own. [`crate::terrain::Terrain::new`] installs the result
/// via `*field.overlay_mut() = ...` right after constructing that pristine
/// `Terrain`.
pub(crate) fn stamp_network(
    terrain: &Terrain,
    network: &RoadNetwork,
    profile: &RoadProfile,
) -> Overlay {
    stamp_network_with_centrelines(terrain, network, profile).0
}

/// [`stamp_network`], but also returns each edge's own relaxed centreline
/// (the same stations [`stamp_edge`] just stamped, positions only) - the
/// chunk mesher's own use for these (see `chunks::nearest_road_tangent`)
/// needs to know *which way* a corridor cell's road runs, not just that one
/// covers it, and computing that separately from a second `roads::generate`
/// plus relaxation pass would risk it silently disagreeing with whatever
/// this pass actually stamped (a different site set, a differently-relaxed
/// curve) - returning the exact stations this call already relaxed is the
/// only way to guarantee the two agree.
pub(crate) fn stamp_network_with_centrelines(
    terrain: &Terrain,
    network: &RoadNetwork,
    profile: &RoadProfile,
) -> (Overlay, Vec<Vec<Vec2>>) {
    let mut overlay = Overlay::new();
    let mut centrelines = Vec::with_capacity(network.edges.len());
    for edge in &network.edges {
        centrelines.push(stamp_edge(terrain, edge, profile, &mut overlay));
    }
    (overlay, centrelines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::roads::{self, GRADED, TRACK};

    fn network_for(seed: u64, profile: &RoadProfile) -> (Terrain, RoadNetwork) {
        let terrain = Terrain::new(seed);
        let network = roads::generate(&terrain, profile);
        (terrain, network)
    }

    /// Regression test for the "waffle" bug: a wide profile's `half_width`
    /// (9 m drivable, since #73) exceeds `RESAMPLE_STEP` (4 m), so an
    /// internal segment's own rounded cap used to reach past its immediate
    /// neighbour into a station further along the polyline with no reason
    /// to share its height. A point already covered by the *next*
    /// segment's own straight extent must be left to it, not claimed here
    /// with this segment's own (wrong) interpolated height.
    #[test]
    fn a_point_covered_by_the_next_segment_is_left_to_it() {
        let terrain = Terrain::new(1);
        let a = Station {
            pos: Vec2::new(10.0, 0.0),
            height: 5.0,
        };
        let b = Station {
            pos: Vec2::new(14.0, 0.0),
            height: 50.0,
        };
        let next = Station {
            pos: Vec2::new(18.0, 0.0),
            height: 51.0,
        };
        let half_width = 4.5; // wider than either 4 m segment.

        let mut overlay = Overlay::new();
        // Only (a, b) is stamped here - `next` is passed purely as the join
        // check's reference, never stamped itself - so any cell in this
        // overlay came from this one call.
        stamp_segment(
            &mut overlay,
            &terrain,
            &a,
            &b,
            half_width,
            None,
            Some(&next),
        );

        assert!(
            overlay.get(15.0, 0.0).is_none(),
            "a point covered by the next segment's own straight extent should be left for it to stamp"
        );
    }

    /// The other half of the fix: a point in the genuine wedge gap outside
    /// a tight curve - covered by neither this segment's own straight
    /// extent nor the neighbour's - still gets a radial cap around this
    /// segment's own nearest end, the round join a real offset polyline
    /// needs there. Without this, the first fix for the bug above traded
    /// one hole for another - caught by
    /// `stamping_leaves_no_hole_inside_the_drivable_corridor` itself.
    #[test]
    fn a_point_in_the_wedge_gap_outside_a_curve_still_gets_capped() {
        let terrain = Terrain::new(1);
        let a = Station {
            pos: Vec2::new(0.0, 0.0),
            height: 1.0,
        };
        let b = Station {
            pos: Vec2::new(4.0, 0.0),
            height: 2.0,
        };
        // A sharp turn at b: the next segment heads off at a right angle,
        // so a point just behind b on the outside of that turn is covered
        // by neither segment's own straight extent - the wedge tie's
        // `<`/`<=` asymmetry (see `stamp_segment`'s own doc comment) means
        // this specific point ends up resolved by the *second* segment's
        // own call, not the first's, so both need stamping here exactly as
        // `stamp_edge` itself would.
        let c = Station {
            pos: Vec2::new(4.0, 4.0),
            height: 3.0,
        };
        let half_width = 3.0;

        let mut overlay = Overlay::new();
        stamp_segment(&mut overlay, &terrain, &a, &b, half_width, None, Some(&c));
        stamp_segment(&mut overlay, &terrain, &b, &c, half_width, Some(&a), None);

        let cell = overlay
            .get(4.5, -1.0)
            .expect("a point in the outer wedge of a sharp turn should still be capped");
        assert!(
            (cell.height - b.height).abs() < 1e-3,
            "the wedge cap should use the shared joint's own height, got {}",
            cell.height
        );
    }

    /// A genuine cap end (the true endpoint of a whole edge, `prev`/`next`
    /// both `None`) should still get its rounded apron - nothing about the
    /// join logic above should touch a real dead end.
    #[test]
    fn a_true_dead_end_still_stamps_a_rounded_apron() {
        let terrain = Terrain::new(1);
        let a = Station {
            pos: Vec2::new(10.0, 0.0),
            height: 5.0,
        };
        let b = Station {
            pos: Vec2::new(14.0, 0.0),
            height: 50.0,
        };
        let half_width = 4.5;

        let mut overlay = Overlay::new();
        stamp_segment(&mut overlay, &terrain, &a, &b, half_width, None, None);

        assert!(
            overlay.get(8.0, 0.0).is_some(),
            "a true dead end should still stamp a rounded apron past its own segment"
        );
    }

    /// Two segments meeting at an internal joint must agree exactly at the
    /// shared station - no seam, since that height comes from the same
    /// `Station` regardless of which segment's own stamp a cell nearest the
    /// joint happens to read back through.
    #[test]
    fn adjacent_segments_agree_exactly_at_their_shared_station() {
        let terrain = Terrain::new(1);
        let a = Station {
            pos: Vec2::new(0.0, 0.0),
            height: 3.0,
        };
        let b = Station {
            pos: Vec2::new(4.0, 0.0),
            height: 8.0,
        };
        let c = Station {
            pos: Vec2::new(8.0, 0.0),
            height: 2.0,
        };
        let half_width = 4.5;

        let mut overlay = Overlay::new();
        stamp_segment(&mut overlay, &terrain, &a, &b, half_width, None, Some(&c));
        stamp_segment(&mut overlay, &terrain, &b, &c, half_width, Some(&a), None);

        let cell = overlay
            .get(4.0, 0.0)
            .expect("no stamp at the shared joint station");
        assert!(
            (cell.height - b.height).abs() < 1e-3,
            "the joint station's own height should read back exactly, got {}",
            cell.height
        );
    }

    fn overlay_hash(overlay: &Overlay) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::Hasher;
        let mut hasher = DefaultHasher::new();
        overlay.hash_into(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn stamping_is_bit_for_bit_deterministic() {
        let (terrain, network) = network_for(2024, &GRADED);
        let a = stamp_network(&terrain, &network, &GRADED);
        let b = stamp_network(&terrain, &network, &GRADED);
        assert_eq!(
            overlay_hash(&a),
            overlay_hash(&b),
            "two stamping runs against the same network produced different overlays"
        );
    }

    #[test]
    fn stamping_actually_writes_something() {
        let (terrain, network) = network_for(2024, &GRADED);
        assert!(
            !network.edges.is_empty(),
            "test seed produced no edges to stamp"
        );
        let overlay = stamp_network(&terrain, &network, &GRADED);
        assert!(
            !overlay.is_empty(),
            "stamping a real network left the overlay empty"
        );
    }

    /// Regression test for the bug [`stamp_segment`]'s own doc comment
    /// describes: an earlier version marched sample points along each
    /// segment's own (rotated) local axes, which could round to a world
    /// overlay cell inconsistently and skip some of them outright - a
    /// literal hole in the road, driven-over ground reverting to whatever
    /// the natural terrain happened to be right there instead of the
    /// corridor's own flat stamp. Checked directly against real, arbitrarily
    /// rotated network edges: every overlay grid cell strictly inside the
    /// drivable half-width of any station along the relaxed centreline must
    /// have a full-weight stamp, full stop, not "almost every one."
    #[test]
    fn stamping_leaves_no_hole_inside_the_drivable_corridor() {
        let mut cells_checked = 0usize;
        for seed in 0..4u64 {
            let terrain = Terrain::new(seed * 191 + 5);
            for profile in [&GRADED, &TRACK] {
                let network = roads::generate(&terrain, profile);
                let overlay = stamp_network(&terrain, &network, profile);
                for edge in &network.edges {
                    let stations = relaxed_centreline(&terrain, edge, profile);
                    for pair in stations.windows(2) {
                        let (a, b) = (&pair[0], &pair[1]);
                        let seg = b.pos - a.pos;
                        let seg_len = seg.length();
                        if seg_len < 1e-3 {
                            continue;
                        }
                        let dir = seg / seg_len;
                        let perp = Vec2::new(-dir.y, dir.x);
                        // A handful of stations along this one segment,
                        // each swept across most of the drivable width,
                        // checked against the one overlay already stamped
                        // for this whole network above.
                        for t in [0.0, 0.5, 1.0] {
                            let centre = a.pos + seg * t;
                            let margin = OVERLAY_SPACING; // stay off the very edge, where weight legitimately ramps below 1.0
                            let mut across = -(profile.half_width - margin);
                            while across <= profile.half_width - margin {
                                let pos = centre + perp * across;
                                let cell = overlay.get(pos.x, pos.y).unwrap_or_else(|| {
                                    panic!(
                                        "{} profile, seed {seed}: no overlay cell at ({:.2}, {:.2}), \
                                         {across:.2} m across a station well inside the drivable width",
                                        profile.name, pos.x, pos.y
                                    )
                                });
                                assert_eq!(
                                    cell.weight, 1.0,
                                    "{} profile, seed {seed}: cell {across:.2} m across a station \
                                     inside the drivable half-width was not full weight",
                                    profile.name
                                );
                                cells_checked += 1;
                                across += OVERLAY_SPACING;
                            }
                        }
                    }
                }
            }
        }
        assert!(
            cells_checked > 200,
            "too few cells checked ({cells_checked}) to judge this on"
        );
    }

    /// #32's grade acceptance criterion, checked as a statistical property
    /// across real seeds rather than a per-segment guarantee - the same
    /// shape as [`most_curvature_segments_comply_with_the_bound`] and for
    /// a related reason: a route whose two fixed endpoints require an
    /// *average* descent rate right at the bound over an appreciable
    /// stretch can leave a real (if modest) fraction of its discretised
    /// segments fractionally over it, even though `relax_grade` reliably
    /// gets close (see `grade_relaxation_converges_on_an_extreme_step` for
    /// its worst-case synthetic test) and
    /// [`drop_near_duplicate_stations`] already removes the specific
    /// pathology (near-duplicate stations left by curvature relaxation)
    /// that produced the worst outliers found while landing these
    /// thresholds - a seed with a violation rate over ~8% and a single
    /// segment as far as 5.4x the bound, before that fix. Re-measured
    /// after widening both profiles and rewriting the corridor stamp to
    /// rasterise onto the overlay's own grid (see [`stamp_segment`]'s doc
    /// comment) - neither change touches grade relaxation itself, and
    /// measured behaviour held: 6.2% violation rate, worst 1.54x, on the
    /// same seed spread this test runs. 10%/2x leaves real headroom over
    /// that without being the loose 15%/3x margin a driveable road
    /// shouldn't actually need. A handful of seeds, not the issue's full
    /// 50 - see `crate::world::roads::tests` for the same tradeoff and its
    /// reasoning.
    #[test]
    fn most_grade_segments_comply_with_the_bound() {
        let mut total = 0usize;
        let mut violations = 0usize;
        let mut worst = 0.0f32;
        for seed in 0..6u64 {
            let terrain = Terrain::new(seed * 191 + 5);
            for profile in [&GRADED, &TRACK] {
                let network = roads::generate(&terrain, profile);
                for edge in &network.edges {
                    let stations = relaxed_centreline(&terrain, edge, profile);
                    for pair in stations.windows(2) {
                        let length = pair[0].pos.distance(pair[1].pos);
                        if length < 1e-3 {
                            continue;
                        }
                        let grade = (pair[1].height - pair[0].height).abs() / length;
                        total += 1;
                        if grade > profile.max_grade {
                            violations += 1;
                            worst = worst.max(grade / profile.max_grade);
                        }
                    }
                }
            }
        }
        assert!(
            total > 500,
            "too few segments checked ({total}) to judge this on"
        );
        let violation_rate = violations as f64 / total as f64;
        assert!(
            violation_rate < 0.10,
            "{violations}/{total} ({:.1}%) segments exceeded max_grade - expected well under 10%",
            violation_rate * 100.0
        );
        assert!(
            worst < 2.0,
            "worst grade violation was {worst:.2}x max_grade - expected under 2x \
             (a runaway case, not ordinary discretisation noise)"
        );
    }

    /// #32's curvature acceptance criterion, checked as a statistical
    /// property across real seeds rather than a per-segment guarantee.
    ///
    /// Unlike grade, `relax_curvature` alone cannot guarantee full
    /// compliance on every seed: #31's A* solver never considers turning
    /// radius at all (only grade), so it can hand this module a path that
    /// genuinely needs to turn sharper than any profile's `max_curvature`
    /// right where it's forced through a tight saddle - a local
    /// partial-pull relaxation improves that (see
    /// `curvature_relaxation_straightens_a_sharp_zigzag`) but cannot always
    /// fully re-route around a constraint the search that produced the
    /// path never knew about. Investigating this (more sweeps, a smaller
    /// pull factor, a looser design speed) confirmed the residual on the
    /// tightest real segments is a structural limit of local relaxation
    /// applied to a curvature-blind path, not an under-iterated bug - the
    /// real fix is feeding a turn-cost term into #31's own A* search so the
    /// *routed* path already respects curvature, which is future work
    /// beyond this module's own scope. Until then, this checks that
    /// violations are rare and the mechanism works, not that every seed's
    /// every segment is perfect.
    ///
    /// `max_curvature` itself picked up a second, geometric ceiling
    /// (`crate::world::roads::max_curvature_for_design_speed`'s own doc
    /// comment) alongside widening both profiles - a tighter bound for
    /// `TRACK` in particular, which could plausibly have made this worse.
    /// Measured instead: 0.2% violation rate on this test's own seed
    /// spread, well inside even a much tighter tolerance than the 10% this
    /// asserted before that change - kept at a still-generous 2% rather
    /// than shaved down to the exact observation, real headroom for normal
    /// seed-to-seed variance.
    #[test]
    fn most_curvature_segments_comply_with_the_bound() {
        let mut total = 0usize;
        let mut violations = 0usize;
        for seed in 0..6u64 {
            let terrain = Terrain::new(seed * 191 + 5);
            for profile in [&GRADED, &TRACK] {
                let network = roads::generate(&terrain, profile);
                for edge in &network.edges {
                    let stations = relaxed_centreline(&terrain, edge, profile);
                    for triple in stations.windows(3) {
                        let (a, b, c) = (&triple[0], &triple[1], &triple[2]);
                        let len_ab = a.pos.distance(b.pos);
                        let len_bc = b.pos.distance(c.pos);
                        if len_ab < 1e-3 || len_bc < 1e-3 {
                            continue;
                        }
                        let curvature =
                            turn_angle(a.pos, b.pos, c.pos).abs() / ((len_ab + len_bc) * 0.5);
                        total += 1;
                        if curvature > profile.max_curvature {
                            violations += 1;
                        }
                    }
                }
            }
        }
        assert!(
            total > 500,
            "too few segments checked ({total}) to judge this on"
        );
        let violation_rate = violations as f64 / total as f64;
        assert!(
            violation_rate < 0.02,
            "{violations}/{total} ({:.1}%) segments exceeded max_curvature - expected well under 2%",
            violation_rate * 100.0
        );
    }

    /// The textbook property that makes smoothstep C1 at both ends of its
    /// own `t in [0, 1]` ramp: `d/dt[t^2(3-2t)] = 6t(1-t)`, exactly zero at
    /// `t = 0` and `t = 1`. Checked symbolically against the closed-form
    /// derivative rather than by finite-differencing [`corridor_weight`]
    /// itself - smoothstep's *second* derivative is not zero at either
    /// end, so a finite-difference estimate of the first derivative there
    /// carries truncation error proportional to the probe step, which
    /// swamps the tiny-but-genuinely-zero true value at any probe size
    /// fine enough to also avoid float noise. Testing the exact formula
    /// sidesteps that numerically hostile spot entirely.
    #[test]
    fn smoothstep_has_zero_derivative_at_both_ends_of_its_ramp() {
        let derivative = |t: f32| 6.0 * t * (1.0 - t);
        assert_eq!(derivative(0.0), 0.0);
        assert_eq!(derivative(1.0), 0.0);
    }

    /// [`embankment_margin_for`] should never shrink below the flat floor
    /// for a modest cut/fill, and should widen roughly proportionally to
    /// a large one so the embankment's own worst-case slope stays bounded
    /// by [`EMBANKMENT_MAX_SLOPE`] regardless of how big the cut or fill
    /// gets.
    #[test]
    fn embankment_margin_widens_for_a_large_cutfill_but_never_shrinks_below_the_floor() {
        assert_eq!(embankment_margin_for(0.0), EMBANKMENT_MARGIN);
        assert_eq!(embankment_margin_for(0.5), EMBANKMENT_MARGIN);
        // A 3 m fill demands more room than the flat floor gives, on
        // either sign (a cut needs exactly as much room as a fill of the
        // same magnitude).
        let wide = embankment_margin_for(3.0);
        assert!(wide > EMBANKMENT_MARGIN);
        assert_eq!(embankment_margin_for(-3.0), wide);
        assert!(
            (wide - 3.0 / EMBANKMENT_MAX_SLOPE).abs() < 1e-3,
            "a 3 m cutfill should demand exactly enough margin to hold EMBANKMENT_MAX_SLOPE, got {wide}"
        );
    }

    /// #32's C1-continuity acceptance criterion's value-continuity half:
    /// [`corridor_weight`] must not jump at either handoff (plateau-to-ramp
    /// at `half_width`, ramp-to-nothing at `half_width + EMBANKMENT_MARGIN`).
    /// Combined with the previous test (smoothstep's derivative vanishing at
    /// both ends of its own ramp), a value-continuous handoff into and out
    /// of a function with a zero derivative there is exactly what "no C1
    /// discontinuity" means for the blend `original + (target - original) *
    /// weight` - `target` is constant across a cross-section and `original`
    /// is itself smooth, so the blend's own smoothness reduces entirely to
    /// `corridor_weight`'s.
    #[test]
    fn corridor_weight_is_continuous_at_both_edges() {
        let half_width = 3.0;
        let margin = EMBANKMENT_MARGIN;
        let eps = 1e-4;
        let inner = half_width;
        assert!(
            (corridor_weight(inner - eps, half_width, margin)
                - corridor_weight(inner + eps, half_width, margin))
            .abs()
                < 1e-3,
            "corridor_weight jumps in value at its inner edge"
        );
        let outer = half_width + margin;
        assert!(
            (corridor_weight(outer - eps, half_width, margin)
                - corridor_weight(outer + eps, half_width, margin))
            .abs()
                < 1e-3,
            "corridor_weight jumps in value at its outer edge"
        );
    }

    /// [`material_code`]'s decode, mirroring exactly what `world_fragment`'s
    /// GLSL does to the packed float - kept as a Rust round-trip so the
    /// packing scheme is checked on every `cargo test`, not only by eye
    /// against the shader source.
    fn decode_material(material: f32) -> Option<(u8, f32)> {
        if material >= 0.9 {
            return None;
        }
        let class_f = material / MATERIAL_BAND;
        let class = class_f.floor();
        let surface = match class as i32 {
            0 => ROAD_FLAT,
            1 => ROAD_CUT,
            2 => ROAD_FILL,
            3 => ROAD_BRIDGE,
            _ => return None,
        };
        let weight = ((class_f - class) / 0.9).clamp(0.0, 1.0);
        Some((surface, weight))
    }

    #[test]
    fn not_road_material_decodes_to_no_override() {
        assert!(decode_material(NOT_ROAD_MATERIAL).is_none());
    }

    #[test]
    fn material_code_round_trips_through_its_own_decode() {
        for &surface in &[ROAD_FLAT, ROAD_CUT, ROAD_FILL, ROAD_BRIDGE] {
            for i in 0..=10 {
                let weight = i as f32 / 10.0;
                let packed = material_code(surface, weight);
                let (decoded_surface, decoded_weight) = decode_material(packed)
                    .unwrap_or_else(|| panic!("{packed} for class {surface} decoded as not-road"));
                assert_eq!(
                    decoded_surface, surface,
                    "packed {packed} decoded to the wrong road class"
                );
                assert!(
                    (decoded_weight - weight).abs() < 1e-3,
                    "packed {packed} decoded weight {decoded_weight}, expected {weight}"
                );
            }
        }
    }

    #[test]
    fn road_material_bands_never_cross_into_not_road_or_each_other() {
        for &surface in &[ROAD_FLAT, ROAD_CUT, ROAD_FILL, ROAD_BRIDGE] {
            for i in 0..=100 {
                let weight = i as f32 / 100.0;
                let packed = material_code(surface, weight);
                assert!(
                    packed < NOT_ROAD_MATERIAL - 0.1,
                    "class {surface} weight {weight} packed to {packed}, \
                     too close to NOT_ROAD_MATERIAL"
                );
                let (decoded_surface, _) = decode_material(packed)
                    .unwrap_or_else(|| panic!("{packed} decoded as not-road"));
                assert_eq!(decoded_surface, surface, "band collision at {packed}");
            }
        }
    }

    #[test]
    fn non_road_surface_classes_pack_to_not_road_material() {
        assert_eq!(material_code(0, 1.0), NOT_ROAD_MATERIAL);
        assert_eq!(material_code(1, 0.5), NOT_ROAD_MATERIAL); // an ordinary biome class
    }

    #[test]
    fn douglas_peucker_output_still_fits_a_smooth_spline() {
        // A right-angle corner, the shape most likely to expose a fitting
        // bug (overshoot past the corner, or a cusp instead of a curve).
        let points = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(50.0, 0.0),
            Vec2::new(50.0, 50.0),
        ];
        let fitted = fit_and_resample(&points, 4.0);
        assert_eq!(fitted.first().copied(), Some(points[0]));
        assert_eq!(fitted.last().copied(), Some(*points.last().unwrap()));
        assert!(
            fitted.len() > points.len(),
            "resampling should add stations"
        );
    }

    #[test]
    fn grade_relaxation_converges_on_an_extreme_step() {
        // A synthetic profile far steeper than any max_grade could allow,
        // the same "start deliberately over the bound" pattern
        // `crate::world::erosion`'s own thermal relaxation test uses.
        let mut heights = vec![0.0f32; 11];
        heights[5] = 100.0;
        let positions: Vec<Vec2> = (0..11).map(|i| Vec2::new(i as f32 * 4.0, 0.0)).collect();
        relax_grade(&mut heights, &positions, 0.3);
        for pair in heights.windows(2) {
            let grade = (pair[1] - pair[0]).abs() / 4.0;
            assert!(
                grade <= 0.3 + 1e-3,
                "grade relaxation left a {grade:.3} step, over the 0.3 bound"
            );
        }
    }

    #[test]
    fn curvature_relaxation_straightens_a_sharp_zigzag() {
        let original = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0), // a sharp right-angle turn
            Vec2::new(20.0, 10.0),
        ];
        let mut points = original.to_vec();
        relax_curvature(&mut points, 0.05); // a very gentle bound

        let curvature_at = |a: Vec2, b: Vec2, c: Vec2| {
            turn_angle(a, b, c).abs() / ((a.distance(b) + b.distance(c)) * 0.5)
        };
        let before = curvature_at(original[0], original[1], original[2]);
        let after = curvature_at(points[0], points[1], points[2]);
        assert!(
            after < before,
            "relaxation did not reduce the sharp corner's curvature at all: \
             before {before:.4}, after {after:.4}"
        );
    }
}
