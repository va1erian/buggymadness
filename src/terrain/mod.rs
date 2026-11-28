//! The procedural heightfield.
//!
//! The terrain is an analytic function of `(x, z)` plus a baked residual from
//! [`crate::world::WorldField`] - there is no stored heightmap of the analytic
//! part, but the residual is exactly that: a small grid a pre-generation pass
//! writes into, sampled and added on. The physics samples the combined result
//! directly, and the renderer tessellates the same function into mesh chunks,
//! so what you drive on is exactly what you see.
//!
//! The analytic part is built in three layers:
//!
//! 1. A very low frequency *basin* term that decides where the land masses and
//!    lakes are.
//! 2. Domain-warped fBm *hills*, which supply the rolling crests and landing
//!    ramps the buggy actually plays on.
//! 3. A fine *chatter* octave for surface texture, small enough to feel through
//!    the suspension without shaking the camera apart.
//!
//! [`Terrain::new`] runs four pregen passes before anything ever samples the
//! field: erosion and hydrology (see [`crate::world::erosion`]), which carve
//! the height residual and flow layers; biome provinces (see
//! [`crate::world::biomes`]), which fill in the biome and surface layers from
//! Worley cells and climate noise; route finding plus road geometry (see
//! [`crate::world::roads`] and [`crate::world::road_geometry`]), which read
//! the fully-erosion-and-biome-baked `Terrain` the first two passes leave
//! behind and stamp a road network's corridors into the fine overlay; and
//! settlement siting plus terrain adaptation (see
//! [`crate::world::settlements`] and [`crate::world::terrain_adapt`]),
//! which grow building lots from that road network and level each one into
//! its own pad, stamped into the same overlay. Buildings themselves (a
//! later issue) will add more. Every other method here - `normal`,
//! `steepness`, `sun_visibility`, `sky_openness`, `nearest_dry_land`, all
//! going through `height` rather than touching the noise directly - picks up
//! whatever every pass writes for free.

use macroquad::math::{Vec2, Vec3};

use crate::config::{DEEP_WATER, SHALLOW_WATER, WATER_DEEP_DEPTH, WATER_LEVEL};
use crate::noise::{fbm, ridged_multifractal, value_noise, Rng};
use crate::ribbon::Ribbon;
use crate::world::circuit::DirtSectors;
use crate::world::{biomes, edge_fade, WorldField, WorldScale};

mod shading;
mod surface;

/// Central difference step used for analytic-ish normals, in metres.
const NORMAL_EPS: f32 = 0.6;

/// How far the sun-visibility march looks for an occluding ridge, in metres.
const SHADOW_REACH: f32 = 220.0;
/// Steps taken along that march. They are spaced geometrically, so nearby
/// ground - which does most of the occluding - is sampled far more finely than
/// the distant hills.
const SHADOW_STEPS: u32 = 18;

/// The most a long march (see [`Terrain::long_shadow_reach`]) ever looks
/// out, in metres - past this a ridge is lost in the haze anyway.
const LONG_SHADOW_MAX: f32 = 3_000.0;
/// Steps of the long march, spread geometrically from [`SHADOW_REACH`] out.
const LONG_SHADOW_STEPS: u32 = 10;

/// Radius sampled when estimating how open the sky is above a point.
const OCCLUSION_REACH: f32 = 26.0;

/// Seed-derived shape parameters for the analytic hill layer: amplitude,
/// wavelength, roughness and domain-warp strength.
///
/// Pulled out of [`Terrain`] into its own type so [`crate::world::erosion`]
/// can recompute exactly the same analytic shape the erosion pass has to
/// carve into. That pass runs on a bare [`WorldField`], before any `Terrain`
/// exists to ask - `WorldField::empty` is built *inside* [`Terrain::new`] - so
/// it needs its own way to derive "this seed's hills" without duplicating the
/// formula and risking the two copies drifting apart.
pub(crate) struct AnalyticParams {
    /// Peak-to-trough scale of the main hill layer.
    hill_amplitude: f32,
    /// Wavelength of the largest hill octave, in metres.
    hill_scale: f32,
    /// Per-octave amplitude falloff; higher means craggier.
    roughness: f32,
    /// Strength of the domain warp, in metres.
    warp: f32,
    /// Frequency of the domain warp's own noise, in cycles per metre.
    warp_frequency: f32,
    /// Frequency of the continental basins, in cycles per metre.
    basin_frequency: f32,
    /// Amplitude of the continental basins, in metres.
    basin_amplitude: f32,
    /// How much of the hills a basin floor smooths away, `0..1`. Zero at the
    /// classic basin size; a wide basin flattens its floor so it holds one
    /// big lake instead of a scatter of ponds between hill tops.
    lowland_flattening: f32,
}

impl AnalyticParams {
    /// This seed's hills, at `scale`'s sizes. The seed rolls the same four
    /// numbers at every scale, so a seed keeps its character as it grows;
    /// `hill_size` then stretches height, wavelength and warp together.
    pub(crate) fn derive(seed: u64, scale: &WorldScale) -> Self {
        let mut rng = Rng::new(seed ^ 0x7E44_A1F0);
        let hills = scale.hill_size;
        Self {
            hill_amplitude: rng.range(22.0, 38.0) * hills,
            hill_scale: rng.range(80.0, 145.0) * hills,
            roughness: rng.range(0.42, 0.56),
            warp: rng.range(10.0, 34.0) * hills,
            warp_frequency: 0.0065 / hills,
            basin_frequency: 0.0022 / scale.basin_size,
            // Half the peak-to-trough relief: fBm stays roughly in [-1, 1].
            basin_amplitude: scale.basin_relief,
            lowland_flattening: 0.75 * ((scale.basin_size - 1.0) / 2.0).clamp(0.0, 1.0),
        }
    }
}

/// The pure analytic height, with no baked residual - the terrain shape this
/// game shipped with before [`WorldField`] existed. A free function, shared by
/// [`Terrain::analytic_height`] and the erosion pregen pass, rather than a
/// method only `Terrain` can call.
pub(crate) fn analytic_height(params: &AnalyticParams, seed: u64, x: f32, z: f32) -> f32 {
    // Layer 1: continental basins. Slow, large, and responsible for lakes.
    let bf = params.basin_frequency;
    let basin = fbm(x * bf, z * bf, seed ^ 0xB4_51_11, 3, 0.5) * params.basin_amplitude;

    // Layer 2: domain-warped hills. Offsetting the sample position by another
    // noise field bends the ridges into organic, non-blobby shapes.
    let wf = params.warp_frequency;
    let wx = value_noise(x * wf, z * wf, seed ^ 0x11_A7) * params.warp;
    let wz = value_noise(x * wf + 4.7, z * wf - 2.3, seed ^ 0x11_A8) * params.warp;
    let f = 1.0 / params.hill_scale;
    let hills = fbm((x + wx) * f, (z + wz) * f, seed, 5, params.roughness) * params.hill_amplitude;
    // Low ground is flatter ground: deep in a basin the hills die down, so
    // the floor floods as one lake, and they come back up over the shore.
    let depth = basin / params.basin_amplitude.max(1.0);
    let t = ((depth + 0.45) / 0.45).clamp(0.0, 1.0);
    let upland = t * t * (3.0 - 2.0 * t);
    let hills = hills * (1.0 - params.lowland_flattening * (1.0 - upland));

    // Layer 3: surface chatter, damped on steep ground so cliffs stay clean.
    let chatter = value_noise(x * 0.11, z * 0.11, seed ^ 0x5C_0F) * 0.22;

    basin + hills + chatter
}

/// Mountain massifs: ridged-multifractal crest lines on a broad uplift,
/// [`WorldScale::mountain_height`] tall at full strength, raised wherever the
/// mountain mask ([`WorldField::massif_at`]) says alpine country lies - see
/// the "Mountain massifs" section of [`crate::world::biomes`] for why the
/// mask, not the raw alpine weight, and why this lives here rather than in
/// [`analytic_height`] or the height residual grid.
///
/// A free function for the same reason [`analytic_height`] is one: the
/// roads pregen pass (`crate::world::roads`) needs this exact term when
/// costing a route's grade against the ground it will actually be built on,
/// and it only has a `WorldField` and a seed to work with, not a `Terrain`.
/// `params` is unused today but kept so every height term takes the same
/// inputs.
pub(crate) fn alpine_ridge_term(
    field: &WorldField,
    _params: &AnalyticParams,
    seed: u64,
    x: f32,
    z: f32,
) -> f32 {
    /// Share of a massif's height that is the smooth uplift every point of
    /// it gets; the rest is the ridges, so peaks stand above a high plateau
    /// rather than rising straight out of the valley floor.
    const UPLIFT: f32 = 0.35;
    let height = field.scale().mountain_height;
    if height <= 0.0 {
        return 0.0;
    }
    let mask = field.massif_at(x, z);
    if mask <= 0.0 {
        return 0.0;
    }
    // Ridged value noise creases along its lattice axes; turning the
    // lattice off the world's axes and warping it bends those creases into
    // crest lines that wander like real ones.
    const COS: f32 = 0.8;
    const SIN: f32 = 0.6;
    let f = 1.0 / field.scale().mountain_width;
    let (u, v) = ((x * COS - z * SIN) * f, (x * SIN + z * COS) * f);
    // Three octaves and a single-octave warp: this runs inside every height
    // sample on a mountain, and the hills already supply the fine detail.
    let wu = value_noise(u * 1.7, v * 1.7, seed ^ 0x3A_11) * 0.4;
    let wv = value_noise(u * 1.7 + 5.2, v * 1.7 - 1.3, seed ^ 0x3A_12) * 0.4;
    let ridge = ridged_multifractal(u + wu, v + wv, seed ^ 0xA1_9E_D6_E5, 3, 0.5) * 0.5 + 0.5;
    height * mask * (UPLIFT + (1.0 - UPLIFT) * ridge)
}

/// Ground height at a world position from the analytic base, the baked
/// residual and the alpine ridge term alone - everything [`Terrain::height`]
/// computes except the fine overlay, which is empty at pregen time anyway
/// (the overlay's only writers - road corridors, and building pads, a later
/// issue - both run after erosion and biomes have already finished, see
/// `Terrain::new`). This is what a pregen pass reads
/// when it needs the ground's real shape and has only a `WorldField` and a
/// seed, not a live `Terrain` - the roads solver costing a candidate route's
/// grade, for one.
pub(crate) fn pregen_height(
    field: &WorldField,
    params: &AnalyticParams,
    seed: u64,
    x: f32,
    z: f32,
) -> f32 {
    analytic_height(params, seed, x, z)
        + field.height_residual_at(x, z)
        + alpine_ridge_term(field, params, seed, x, z)
}

pub struct Terrain {
    pub seed: u64,
    /// Seed-derived hill shape, shared with the erosion pregen pass. See
    /// [`AnalyticParams`].
    params: AnalyticParams,
    /// The baked residual - erosion, roads, building pads - sampled and added
    /// to the analytic height. See [`crate::world`].
    field: WorldField,
    /// Every road edge's own relaxed centreline (world-space station
    /// positions, one `Vec` per edge) - the exact curve
    /// [`crate::world::road_geometry::stamp_network_with_centrelines`]
    /// already stamped into the overlay above, kept around so the chunk
    /// mesher can ask "which way does the road run here" for a corridor
    /// cell (see `chunks::nearest_road_tangent`) without re-deriving the
    /// network or risking a second, differently-relaxed curve disagreeing
    /// with what was actually stamped.
    road_centrelines: Vec<Vec<Vec2>>,
    /// The two site indices each entry of `road_centrelines` joins, in the
    /// same order - the network's topology, which the centrelines alone
    /// cannot give back (two edges meeting at a junction only agree on an
    /// endpoint position, not on which site it was). Read by
    /// [`crate::route`] to find a lap.
    road_links: Vec<(usize, usize)>,
    /// One drivable-surface ribbon per road edge, built from the same
    /// centrelines - what the chunk mesher draws the road with, cutting the
    /// terrain grid around it (see [`crate::ribbon`]). Geometry only: the
    /// height at every ribbon vertex is still [`Terrain::height`], so
    /// physics and rendering read one surface.
    road_ribbons: Vec<Ribbon>,
    /// The race circuit's centreline, a closed loop whose last point repeats
    /// its first - also the first entry of `road_centrelines`. `None` if no
    /// circuit could be laid out on this seed.
    race_circuit: Option<Vec<Vec2>>,
    /// Where the race circuit runs on dirt rather than tarmac, by arc length
    /// along its ribbon. Empty without a circuit.
    race_dirt: DirtSectors,
    /// The villages, towns and cities along the race circuit, every
    /// building in them standing on its stamped pad. Empty without a
    /// circuit.
    towns: Vec<crate::world::settlements::Town>,
}

/// How close a network road may come to the race circuit, in metres, before
/// it is left out: far enough that the two embankments never meet.
const CIRCUIT_CLEARANCE: f32 = 70.0;

/// Whether any point along `polyline` comes within `distance` of any point
/// along `other`.
fn comes_near(polyline: &[Vec2], other: &[Vec2], distance: f32) -> bool {
    let densify = |line: &[Vec2]| -> Vec<Vec2> {
        let mut out = Vec::new();
        for pair in line.windows(2) {
            let steps = (pair[0].distance(pair[1]) / 8.0).ceil().max(1.0) as usize;
            for k in 0..steps {
                out.push(pair[0].lerp(pair[1], k as f32 / steps as f32));
            }
        }
        out.extend(line.last());
        out
    };
    let (a, b) = (densify(polyline), densify(other));
    let d2 = distance * distance;
    a.iter()
        .any(|p| b.iter().any(|q| p.distance_squared(*q) < d2))
}

/// Widest a ribbon column may be, in metres.
const RIBBON_COLUMN_STEP: f32 = 3.0;

impl Terrain {
    /// Derives a terrain flavour from the seed, so different seeds give visibly
    /// different countryside rather than the same hills shuffled around, then
    /// runs the pregen passes that bake into the field before anything ever
    /// samples it: erosion and hydrology (see [`crate::world::erosion`]) carve
    /// the height residual and flow layers, and biome provinces (see
    /// [`crate::world::biomes`]) fill in the biome and surface layers. The two
    /// write to disjoint grids, so the order between them does not matter.
    pub fn new(seed: u64) -> Self {
        Self::with_scale(seed, WorldScale::active())
    }

    /// [`Self::new`], at a given feature scale rather than the active one.
    pub fn with_scale(seed: u64, scale: WorldScale) -> Self {
        let mut field = WorldField::with_scale(seed, scale);
        crate::loading::stage(crate::loading::TERRAIN);
        crate::world::erosion::generate(&mut field, seed);
        crate::loading::stage(crate::loading::BIOMES);
        biomes::generate(&mut field, seed);
        let mut terrain = Self {
            seed,
            params: AnalyticParams::derive(seed, field.scale()),
            field,
            road_centrelines: Vec::new(),
            road_links: Vec::new(),
            road_ribbons: Vec::new(),
            race_circuit: None,
            race_dirt: DirtSectors::default(),
            towns: Vec::new(),
        };

        // Roads run as a third, later pass rather than alongside the two
        // above: unlike erosion and biomes (which only ever write into
        // their own disjoint grids), routing and stamping need a working
        // Terrain to query - `roads::generate` reads `Terrain::height` and
        // `Terrain::steepness`, both already folding in erosion and biome
        // data - so it has to run against a `Terrain` that already has
        // those two passes baked in, not the bare `WorldField` erosion and
        // biomes themselves work from. See `crate::world::roads`'s module
        // doc for why the network and the corridor stamp are computed
        // against the *pristine* terrain (no overlay yet) rather than
        // reading and writing the same field at once.
        crate::loading::stage(crate::loading::NETWORK);
        let mut network = crate::world::roads::generate(&terrain, &crate::world::roads::GRADED);
        // The race circuit is laid out on purpose (see `world::circuit`); the
        // network's own roads give way to it wherever they would come near,
        // so the circuit never shares ground with a junction or a crossing.
        crate::loading::stage(crate::loading::CIRCUIT);
        let circuit = crate::world::circuit::generate(&terrain);
        if let Some(circuit) = &circuit {
            network
                .edges
                .retain(|edge| !comes_near(&edge.polyline, circuit, CIRCUIT_CLEARANCE));
        }
        crate::loading::stage(crate::loading::GRADING);
        let mut stamped = crate::world::road_geometry::stamp_network_full(
            &terrain,
            &network,
            &crate::world::roads::GRADED,
        );
        // The towns along the circuit are sited on its cross-sections before
        // it is stamped, so their main streets can be kept paved, and built
        // once it is, against the embankment it actually got.
        let mut sites = Vec::new();
        let mut circuit_sections = None;
        if let Some(circuit) = &circuit {
            // Stamped last so it wins any tie in the overlay, and listed
            // first so its ribbon wins any overlap in the mesher.
            let (surface, dirt) = crate::world::road_geometry::stamp_circuit(
                &terrain,
                circuit,
                &crate::world::circuit::RACE,
                &mut stamped.overlay,
                &mut |sections| {
                    sites = crate::world::settlements::site(&terrain, sections);
                    sites.iter().map(|site| site.span).collect()
                },
            );
            circuit_sections = Some(surface.sections.clone());
            terrain.race_circuit = Some(surface.stations.clone());
            terrain.race_dirt = dirt;
            stamped.stations.insert(0, surface.stations);
            stamped.sections.insert(0, surface.sections);
        }
        *terrain.field.overlay_mut() = stamped.overlay;
        terrain.road_ribbons = stamped
            .sections
            .iter()
            .filter_map(|sections| {
                let rows: Vec<(Vec2, Vec2, f32)> = sections
                    .iter()
                    .map(|s| (s.pos, s.normal, s.extent))
                    .collect();
                Ribbon::from_rows(
                    &rows,
                    crate::world::roads::GRADED.half_width,
                    RIBBON_COLUMN_STEP,
                )
            })
            .collect();
        if terrain.race_circuit.is_some() {
            if let Some(first) = terrain.road_ribbons.first_mut() {
                *first = first.clone().into_race();
            }
        }
        terrain.road_centrelines = stamped.stations;
        terrain.road_links = network.edges.iter().map(|e| (e.a, e.b)).collect();
        if terrain.race_circuit.is_some() {
            // The circuit is no edge between sites; a link from nowhere to
            // nowhere keeps the network's lap finder off it.
            terrain.road_links.insert(0, (usize::MAX, usize::MAX));
        }

        // The towns' buildings (#34/#35) and their pads (#36) run as a
        // fourth pass, after the road overlay above is installed: each
        // building is placed against the ground the way the circuit's
        // embankment and every road have already reshaped it, and kept clear
        // of every road centreline just stored. Each building then reads its
        // floor level off its own finished pad.
        crate::loading::stage(crate::loading::TOWNS);
        if let Some(sections) = &circuit_sections {
            let mut towns = crate::world::settlements::build(&terrain, sections, &sites);
            let pads = crate::world::terrain_adapt::adapt(
                &terrain,
                &crate::world::settlements::footprints(&towns),
            );
            terrain.field.overlay_mut().merge(pads);
            crate::world::settlements::settle(&terrain, &mut towns);
            terrain.towns = towns;
        }

        terrain
    }

    /// The pure analytic height, with no baked residual - the terrain shape
    /// this game shipped with before [`WorldField`] existed. Test-only: the
    /// determinism/isolation tests below use it to tell what a departure
    /// from analytic actually came from; [`Self::height`] itself now calls
    /// the free [`pregen_height`] directly, which folds this in already.
    #[cfg(test)]
    fn analytic_height(&self, x: f32, z: f32) -> f32 {
        analytic_height(&self.params, self.seed, x, z)
    }

    /// Ground height at a world position: the analytic base, plus the baked
    /// residual, plus a road or building-pad stamp from the fine overlay if
    /// one covers this point.
    ///
    /// The overlay check is a full override rather than another additive term,
    /// blended by its own weight - a road wants to *replace* the ground under
    /// it with a graded surface, not add a corridor-shaped bump on top of
    /// whatever hill happened to be there. Reads through
    /// [`Overlay::sample`]'s bilinear interpolation rather than
    /// [`Overlay::get`]'s snap-to-nearest-cell lookup - see that method's
    /// own doc comment for why a road with real grade needs this to avoid
    /// reading back as a staircase.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let base = pregen_height(&self.field, &self.params, self.seed, x, z);
        let cell = self.field.overlay().sample(x, z);
        if cell.weight > 0.0 {
            base + (cell.height - base) * cell.weight
        } else {
            base
        }
    }

    /// How big this world's natural features are.
    pub fn scale(&self) -> &WorldScale {
        self.field.scale()
    }

    /// The baked residual field, for a generation pass to read.
    pub fn field(&self) -> &WorldField {
        &self.field
    }

    /// Every road edge's own relaxed centreline, world-space station
    /// positions - see this struct's own `road_centrelines` field doc
    /// comment. Empty wherever no road ever generated (never `None`,
    /// nothing has to unwrap it before checking whether a network exists).
    pub fn road_centrelines(&self) -> &[Vec<Vec2>] {
        &self.road_centrelines
    }

    /// The site pair each road edge joins, index-aligned with
    /// [`Self::road_centrelines`]; the first point of a centreline is the
    /// position of its `.0` site and the last that of its `.1`.
    pub fn race_circuit(&self) -> Option<&[Vec2]> {
        self.race_circuit.as_deref()
    }

    /// The villages, towns and cities along the race circuit, in lap order.
    pub(crate) fn towns(&self) -> &[crate::world::settlements::Town] {
        &self.towns
    }

    /// The town whose built-up area `p` is in, if any - by index into
    /// [`Self::towns`].
    pub(crate) fn town_at(&self, p: Vec2) -> Option<usize> {
        self.towns.iter().position(|town| town.contains(p, 0.0))
    }

    /// Whether `p` is within `margin` metres of a town's built-up area.
    pub(crate) fn in_town(&self, p: Vec2, margin: f32) -> bool {
        self.towns.iter().any(|town| town.contains(p, margin))
    }

    /// The race circuit's dirt sectors - see [`crate::world::circuit::DirtSectors`].
    pub(crate) fn race_dirt(&self) -> &DirtSectors {
        &self.race_dirt
    }

    pub fn road_links(&self) -> &[(usize, usize)] {
        &self.road_links
    }

    /// The road ribbons whose bounding box overlaps the world-space
    /// rectangle `min..=max`, in a fixed order (earlier ribbons win where
    /// two overlap - see [`crate::ribbon::corridor`]).
    pub fn road_ribbons_in(&self, min: Vec2, max: Vec2) -> Vec<&Ribbon> {
        self.road_ribbons
            .iter()
            .filter(|ribbon| {
                let (lo, hi) = ribbon.bounds();
                lo.x <= max.x && hi.x >= min.x && lo.y <= max.y && hi.y >= min.y
            })
            .collect()
    }

    /// The baked residual field, for a generation pass to write into. Meant
    /// for the one-off pregen step after [`Terrain::new`], not for mutating a
    /// terrain the game is already running on: every cached chunk mesh and the
    /// course layout were built against whatever the field held at the time.
    pub fn field_mut(&mut self) -> &mut WorldField {
        &mut self.field
    }
}

#[cfg(test)]
mod tests;
