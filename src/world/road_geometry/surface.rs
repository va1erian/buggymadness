//! Surface classes, ground and road material codes, and the embankment margin.

use super::*;

/// Overlay cell spacing, duplicated from `crate::world::overlay` (private to
/// that module) rather than exported - this is the one number a corridor
/// stamp actually needs to know to avoid leaving gaps between stations, and
/// re-deriving it as its own named constant here is clearer than reaching
/// into another module's internals for it.
pub(super) const OVERLAY_SPACING: f32 = 0.5;

/// Minimum extra distance beyond a profile's `half_width` the corridor's
/// stamp weight ramps down over before handing back to natural terrain -
/// the embankment or verge. Same floor for both profiles: it's a
/// construction detail of the edge, not the road itself, so there is no
/// reason a track's verge should be a different width than a graded
/// road's. This is only a floor, not the actual margin every station
/// gets - see [`embankment_margin_for`].
pub(super) const EMBANKMENT_MARGIN: f32 = 2.5;

/// Steepest slope an embankment's own cut or fill face is allowed to
/// present, before [`embankment_margin_for`] widens the blend to hold it
/// there - about 31 degrees, steep for a real earthwork batter but not a
/// cliff.
pub(super) const EMBANKMENT_MAX_SLOPE: f32 = 0.6;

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
pub(super) fn embankment_margin_for(cutfill: f32) -> f32 {
    EMBANKMENT_MARGIN.max(cutfill.abs() / EMBANKMENT_MAX_SLOPE)
}

/// Height difference (relaxed profile vs. original terrain) below which a
/// station counts as running level with the ground rather than cutting into
/// it or filling over it.
pub(super) const CUT_FILL_THRESHOLD: f32 = 0.4;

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

/// What a road's carriageway is made of. The earthwork classes above say how
/// the road meets the ground; this says what the tyres roll on. A sealed
/// tarmac surface grips hard and rolls smooth; a dirt one is looser, drags
/// more and is bumpy (see `crate::vehicle`'s surface tables).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Pavement {
    Tarmac,
    Dirt,
    /// A town's street: tarmac to the tyres, and drawn as asphalt like the
    /// circuit's own, only lighter (see `world_fragment`).
    Street,
}

/// How far a dirt road's surface classes sit above their tarmac
/// counterparts: [`ROAD_FLAT`]..=[`ROAD_BRIDGE`] are tarmac, and
/// `DIRT_FLAT`..=`DIRT_BRIDGE` (`14..=17`) the same four earthworks on dirt.
const DIRT_OFFSET: u8 = 4;
/// [`ROAD_FLAT`], on dirt.
pub(crate) const DIRT_FLAT: u8 = ROAD_FLAT + DIRT_OFFSET;
/// [`ROAD_BRIDGE`], on dirt.
pub(crate) const DIRT_BRIDGE: u8 = ROAD_BRIDGE + DIRT_OFFSET;
/// How far a town street's surface classes sit above their tarmac
/// counterparts: `STREET_FLAT`..=`STREET_BRIDGE` (`18..=21`).
const STREET_OFFSET: u8 = 8;
/// [`ROAD_FLAT`], as a town street.
pub(crate) const STREET_FLAT: u8 = ROAD_FLAT + STREET_OFFSET;
/// [`ROAD_BRIDGE`], as a town street - the last road class.
pub(crate) const STREET_BRIDGE: u8 = ROAD_BRIDGE + STREET_OFFSET;

/// The surface class for a road station of earthwork class `earthwork`
/// (one of the `ROAD_*` constants) paved with `pavement`.
pub(crate) fn road_class(earthwork: u8, pavement: Pavement) -> u8 {
    match pavement {
        Pavement::Tarmac => earthwork,
        Pavement::Dirt => earthwork + DIRT_OFFSET,
        Pavement::Street => earthwork + STREET_OFFSET,
    }
}

/// What a road surface class is paved with, or `None` off the road.
pub(crate) fn pavement(surface_class: u8) -> Option<Pavement> {
    match surface_class {
        ROAD_FLAT..=ROAD_BRIDGE => Some(Pavement::Tarmac),
        DIRT_FLAT..=DIRT_BRIDGE => Some(Pavement::Dirt),
        STREET_FLAT..=STREET_BRIDGE => Some(Pavement::Street),
        _ => None,
    }
}

/// The earthwork class (`ROAD_FLAT`..=`ROAD_BRIDGE`) of a road surface class,
/// whatever it is paved with; anything that is not a road comes back as is.
pub(crate) fn earthwork(surface_class: u8) -> u8 {
    match surface_class {
        DIRT_FLAT..=DIRT_BRIDGE => surface_class - DIRT_OFFSET,
        STREET_FLAT..=STREET_BRIDGE => surface_class - STREET_OFFSET,
        other => other,
    }
}

/// A town street's plain colour: the circuit's asphalt, a shade lighter.
pub(crate) const STREET_ASPHALT: Vec3 = Vec3::new(0.25, 0.25, 0.26);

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
    if pavement(surface_class) == Some(Pavement::Street) {
        // The circuit's asphalt (`world_fragment`'s `track_base`), lighter:
        // the shader's street grain is laid over this.
        return Some(STREET_ASPHALT);
    }
    match earthwork(surface_class) {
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
/// - whether it is a town street ([`Pavement::Street`]), which the shader
///   draws as the circuit's asphalt, lighter, rather than as gravel. A
///   flat street's band sits right after flat tarmac's, so where a street
///   runs into the circuit the code interpolated between their vertices
///   never passes through the cut, fill or deck bands (and their strata)
///   on the way: the bands run flat, flat street, cut, fill, deck, then
///   the street's own cut, fill and deck.
///
/// Each of those eight gets its own `0.1`-wide band (`band * 0.1 ..= band *
/// 0.1 + 0.09`), `weight` scaled to `0.9` of that band's width rather than
/// the full `0.1` so no rounding on the boundary between two adjacent bands
/// (the channel is a byte: a band is about 25 steps of it) can be misread as
/// the wrong one. The whole packed range (`0.0..=0.79`) sits a clear `0.1`
/// below [`NOT_ROAD_MATERIAL`], so
/// `world_fragment`'s `material < 0.9` road/no-road test has margin on both
/// sides - see `road_material_bands_never_cross_into_not_road_or_each_other`
/// for the property this relies on, checked exhaustively rather than by eye.
pub(crate) const NOT_ROAD_MATERIAL: f32 = 1.0;

/// The material code for open ground: [`NOT_ROAD_MATERIAL`], lowered by up
/// to `0.09` with how sandy the ground is (`0..1`). Stays clear of the road
/// codes' `0.0..0.9` range, so the shader's road test is unchanged; the
/// shader reads the sand weight back as `(1.0 - code) / 0.09`.
pub(crate) fn ground_material(sand: f32) -> f32 {
    NOT_ROAD_MATERIAL - 0.09 * sand.clamp(0.0, 1.0)
}

/// Width, in packed value, of one road class's own band - see
/// [`material_code`].
pub(super) const MATERIAL_BAND: f32 = 0.1;

pub(crate) fn material_code(surface_class: u8, weight: f32) -> f32 {
    let street = pavement(surface_class) == Some(Pavement::Street);
    let band = match (earthwork(surface_class), street) {
        (ROAD_FLAT, false) => 0.0,
        (ROAD_FLAT, true) => 1.0,
        (ROAD_CUT, false) => 2.0,
        (ROAD_FILL, false) => 3.0,
        (ROAD_BRIDGE, false) => 4.0,
        (ROAD_CUT, true) => 5.0,
        (ROAD_FILL, true) => 6.0,
        (ROAD_BRIDGE, true) => 7.0,
        _ => return NOT_ROAD_MATERIAL,
    };
    (band + weight.clamp(0.0, 1.0) * 0.9) * MATERIAL_BAND
}
