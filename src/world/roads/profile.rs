//! Road cost profiles and the per-step routing cost.

use super::*;

// ---------------------------------------------------------------------------
// Cost profiles
// ---------------------------------------------------------------------------

/// Coefficient of friction [`max_curvature_for_design_speed`] assumes -
/// matches the grip limit `crate::vehicle`'s own rollover-threshold test
/// documents (`vehicle.rs`: "a grip limit of 1.45"), so a road's tightest
/// allowed turn is exactly the tightest turn the tyre model can actually
/// hold, not an independently-guessed number that could drift from it.
const ASSUMED_TYRE_GRIP: f32 = 1.45;
const GRAVITY: f32 = 9.81;

/// How many half-widths a turn's radius must clear before the road's own
/// embankment can start folding over itself on the inside of the curve -
/// see [`max_curvature_for_design_speed`]'s own doc comment for why this
/// exists as a second, independent ceiling on top of the tyre-grip one.
/// `4.0` keeps real margin even for [`TRACK`] (the narrower, more tightly
/// curved of the two profiles) rather than binding exactly at the fold
/// threshold, where ordinary relaxation noise could still tip a station
/// over it.
const GEOMETRIC_TURN_MARGIN: f32 = 4.0;

/// The tightest turn (1/turn-radius, per metre) the tyre model can hold at
/// `design_speed` m/s - `mu * g / v^2` - intersected with a *geometric*
/// ceiling of `1 / (half_width * GEOMETRIC_TURN_MARGIN)`: a road curving
/// tighter than roughly its own half-width can fold its embankment stamp
/// over itself, the inside edge crossing the centreline and stamping the
/// same ground twice at two different heights a few centimetres apart -
/// exactly the "weird geometry" a too-tight turn produces underfoot,
/// distinct from (and not prevented by) the tyre-grip bound alone, which
/// only cares whether the *car* can hold the turn, not whether the *road's
/// own drawn width* still makes geometric sense at that radius. A `const
/// fn` rather than hand-computed decimal literals in [`GRADED`]/[`TRACK`]
/// so neither profile's `max_curvature` can quietly drift from the
/// derivation its own doc comment claims.
pub(crate) const fn max_curvature_for_design_speed(design_speed: f32, half_width: f32) -> f32 {
    let grip_bound = ASSUMED_TYRE_GRIP * GRAVITY / (design_speed * design_speed);
    let geometry_bound = 1.0 / (half_width * GEOMETRIC_TURN_MARGIN);
    if grip_bound < geometry_bound {
        grip_bound
    } else {
        geometry_bound
    }
}

/// Assumed cruising speed, in m/s, [`GRADED`]'s `max_curvature` is derived
/// from - 65 km/h, not a full highway pace: this world's terrain features
/// (roughly the biome grid's own 240 m Worley cells) sit close enough
/// together that a genuinely highway-speed curvature bound left real,
/// well-behaved routes with no feasible way to turn tightly enough between
/// two close, fixed sites - see `crate::world::road_geometry`'s acceptance
/// test notes for how that was diagnosed.
const GRADED_DESIGN_SPEED: f32 = 18.0;
/// As [`GRADED_DESIGN_SPEED`], for [`TRACK`] - roughly 32 km/h, a track
/// nobody engineered for speed.
const TRACK_DESIGN_SPEED: f32 = 9.0;

/// [`GRADED`]'s half-width, in metres - a broad carriageway (18 m drivable,
/// doubled from 9 m: a real two-lane-plus road's width is comfortable, but
/// this game's buggy is fast and the road is the thing you steer by), wide
/// enough that the buggy has genuine room to correct a line at speed
/// without putting a wheel over the embankment edge.
const GRADED_HALF_WIDTH: f32 = 9.0;
/// [`TRACK`]'s half-width - narrower than [`GRADED_HALF_WIDTH`] (a track is
/// still meant to read as worn-in rather than engineered) but wide enough
/// (4.5 m drivable) for confident off-road driving rather than a
/// single-tyre rut.
const TRACK_HALF_WIDTH: f32 = 2.25;

/// Weights turning terrain into a cost the A* solver minimises. Two
/// profiles ([`GRADED`], [`TRACK`]) share this shape and the same
/// [`astar`]/[`edge_cost`] code - Galin et al. (2011)'s point that a graded
/// road and a worn track are the same routing problem with different
/// weights, not two different algorithms.
pub(crate) struct RoadProfile {
    pub(crate) name: &'static str,
    /// Grade (rise over run) above which this profile's solver will never
    /// propose a step at all, full stop - not merely expensive, structurally
    /// absent from the search. This is what makes "no route climbs a face
    /// the buggy cannot" true by construction rather than by hoping the
    /// weights below discourage it enough. Also the bound
    /// `crate::world::road_geometry`'s longitudinal relaxation (#32) holds
    /// the final, smoothed profile to - the same number, so a route the
    /// solver accepted can't come out of relaxation steeper than it went in.
    pub(crate) max_grade: f32,
    /// Weight on `grade^2` in [`edge_cost`] - a graded road is built to stay
    /// gentle, so its cost turns up fast as grade climbs; a track already
    /// tolerates rougher going, so this matters less to it.
    pub(crate) slope_weight: f32,
    /// Weight on absolute height change, standing in for the cut-and-fill
    /// earthwork a graded profile pays for in full and a track mostly
    /// avoids by just following the ground instead of reshaping it.
    pub(crate) cutfill_weight: f32,
    /// Flat cost added to a step that touches water - standing in for a
    /// bridge or ford until #32/#33 give either a real structure. Higher
    /// for [`TRACK`]: nothing case for a track to ford deep, cold water the
    /// way a graded road's future bridge could span it.
    pub(crate) water_penalty: f32,
    /// Weight (times step length) on the wetland archetype's blended
    /// weight at the step's midpoint - marsh is expensive going for either
    /// profile, worse for a graded road's earthwork than for a track that
    /// can pick a drier line through it.
    pub(crate) biome_weight: f32,
    /// Half the drivable width of this profile's road, in metres - a graded
    /// road built to carry the buggy at speed vs. a track barely wider than
    /// the tyres that wore it in. Read by `crate::world::road_geometry`'s
    /// corridor stamp; #31 itself has no notion of width.
    pub(crate) half_width: f32,
    /// Curvature bound (1/turn-radius, per metre) `crate::world::road_geometry`'s
    /// lateral relaxation holds the centreline to - see
    /// [`max_curvature_for_design_speed`]. Tying it to the tyre model's
    /// actual grip limit rather than an arbitrary "looks curvy enough"
    /// number is what makes a finished road drivable at speed by
    /// construction, per the issue's own framing.
    pub(crate) max_curvature: f32,
}

pub(crate) const GRADED: RoadProfile = RoadProfile {
    name: "graded",
    max_grade: 0.30,
    slope_weight: 40.0,
    cutfill_weight: 3.0,
    water_penalty: 140.0,
    biome_weight: 6.0,
    half_width: GRADED_HALF_WIDTH,
    max_curvature: max_curvature_for_design_speed(GRADED_DESIGN_SPEED, GRADED_HALF_WIDTH),
};

pub(crate) const TRACK: RoadProfile = RoadProfile {
    name: "track",
    max_grade: 0.50,
    slope_weight: 14.0,
    cutfill_weight: 0.6,
    water_penalty: 260.0,
    biome_weight: 2.0,
    half_width: TRACK_HALF_WIDTH,
    max_curvature: max_curvature_for_design_speed(TRACK_DESIGN_SPEED, TRACK_HALF_WIDTH),
};

/// Extra cost per metre of road at the heart of a mountain massif.
const MOUNTAIN_WEIGHT: f32 = 3.0;

/// Cost of one routing-grid step from cell `a` to its neighbour `b`,
/// `length` metres apart, under `profile` - or `None` if
/// `profile.max_grade` rules the step out entirely.
pub(super) fn edge_cost(
    cells: &RouteCells,
    profile: &RoadProfile,
    a: usize,
    b: usize,
    length: f32,
) -> Option<f32> {
    let rise = (cells.height(b) - cells.height(a)).abs();
    let grade = rise / length;
    if grade > profile.max_grade {
        return None;
    }

    let mut cost = length;
    cost += length * profile.slope_weight * grade * grade;
    cost += rise * profile.cutfill_weight;

    if cells.wet(a) || cells.wet(b) {
        cost += profile.water_penalty;
    }

    let wetland = (cells.wetland(a) + cells.wetland(b)) * 0.5;
    cost += wetland * profile.biome_weight * length;
    // Mountain country: the grade limit alone lets a road switchback up a
    // massif, and the bends it needs there are tighter than any profile's
    // curvature bound - so roads go round, through the valleys, as real
    // ones do wherever they can.
    let massif = (cells.massif(a) + cells.massif(b)) * 0.5;
    cost += massif * MOUNTAIN_WEIGHT * length;

    Some(cost)
}
