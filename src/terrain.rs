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
use crate::world::{biomes, edge_fade, WorldField};

/// Central difference step used for analytic-ish normals, in metres.
const NORMAL_EPS: f32 = 0.6;

/// How far the sun-visibility march looks for an occluding ridge, in metres.
const SHADOW_REACH: f32 = 220.0;
/// Steps taken along that march. They are spaced geometrically, so nearby
/// ground - which does most of the occluding - is sampled far more finely than
/// the distant hills.
const SHADOW_STEPS: u32 = 18;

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
}

impl AnalyticParams {
    pub(crate) fn derive(seed: u64) -> Self {
        let mut rng = Rng::new(seed ^ 0x7E44_A1F0);
        Self {
            hill_amplitude: rng.range(22.0, 38.0),
            hill_scale: rng.range(80.0, 145.0),
            roughness: rng.range(0.42, 0.56),
            warp: rng.range(10.0, 34.0),
        }
    }
}

/// The pure analytic height, with no baked residual - the terrain shape this
/// game shipped with before [`WorldField`] existed. A free function, shared by
/// [`Terrain::analytic_height`] and the erosion pregen pass, rather than a
/// method only `Terrain` can call.
pub(crate) fn analytic_height(params: &AnalyticParams, seed: u64, x: f32, z: f32) -> f32 {
    // Layer 1: continental basins. Slow, large, and responsible for lakes.
    let basin = fbm(x * 0.0022, z * 0.0022, seed ^ 0xB4_51_11, 3, 0.5) * 34.0;

    // Layer 2: domain-warped hills. Offsetting the sample position by another
    // noise field bends the ridges into organic, non-blobby shapes.
    let wx = value_noise(x * 0.0065, z * 0.0065, seed ^ 0x11_A7) * params.warp;
    let wz = value_noise(x * 0.0065 + 4.7, z * 0.0065 - 2.3, seed ^ 0x11_A8) * params.warp;
    let f = 1.0 / params.hill_scale;
    let hills = fbm((x + wx) * f, (z + wz) * f, seed, 5, params.roughness) * params.hill_amplitude;

    // Layer 3: surface chatter, damped on steep ground so cliffs stay clean.
    let chatter = value_noise(x * 0.11, z * 0.11, seed ^ 0x5C_0F) * 0.22;

    basin + hills + chatter
}

/// Sharp ridged-multifractal crest lines, faded in by how strongly the
/// alpine archetype claims this point - see the "Ridged terrain" section
/// of [`crate::world::biomes`] for why this lives here rather than in
/// [`analytic_height`] or the height residual grid.
///
/// A free function for the same reason [`analytic_height`] is one: the
/// roads pregen pass (`crate::world::roads`) needs this exact term when
/// costing a route's grade against the ground it will actually be built on,
/// and it only has a `WorldField` and a seed to work with, not a `Terrain`.
pub(crate) fn alpine_ridge_term(
    field: &WorldField,
    params: &AnalyticParams,
    seed: u64,
    x: f32,
    z: f32,
) -> f32 {
    let alpine = &biomes::ARCHETYPES[biomes::ALPINE];
    if alpine.ridge_amplitude <= 0.0 {
        return 0.0;
    }
    let biome = field.biome();
    let weight = biome
        .sample_archetype_weight(biomes::ALPINE as u8, x, z)
        .unwrap_or(0.0);
    if weight <= 0.0 {
        return 0.0;
    }
    // Without this, the term hard-cuts to zero the instant
    // sample_archetype_weight runs off the biome grid's edge - invisible
    // as long as nothing ever rendered that far out, but the far
    // terrain ring (`chunks::ChunkSpec::LOD1`) now routinely does. See
    // `crate::world::edge_fade`'s doc comment.
    let fade = edge_fade(biome.half_extent(), x, z);
    if fade <= 0.0 {
        return 0.0;
    }
    let f = 1.0 / params.hill_scale;
    let ridge = ridged_multifractal(x * f, z * f, seed ^ 0xA1_9E_D6_E5, 4, 0.55);
    ridge * alpine.ridge_amplitude * weight * fade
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
        let mut field = WorldField::empty(seed);
        crate::loading::stage(crate::loading::TERRAIN);
        crate::world::erosion::generate(&mut field, seed);
        crate::loading::stage(crate::loading::BIOMES);
        biomes::generate(&mut field, seed);
        let mut terrain = Self {
            seed,
            params: AnalyticParams::derive(seed),
            field,
            road_centrelines: Vec::new(),
            road_links: Vec::new(),
            road_ribbons: Vec::new(),
            race_circuit: None,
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
        if let Some(circuit) = &circuit {
            // Stamped last so it wins any tie in the overlay, and listed
            // first so its ribbon wins any overlap in the mesher.
            let surface = crate::world::road_geometry::stamp_circuit(
                &terrain,
                circuit,
                &crate::world::circuit::RACE,
                &mut stamped.overlay,
            );
            terrain.race_circuit = Some(surface.stations.clone());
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
        if let Some(stations) = &terrain.race_circuit {
            // The circuit is no edge between sites; a link from nowhere to
            // nowhere keeps the network's lap finder off it.
            terrain.road_links.insert(0, (usize::MAX, usize::MAX));
            network.edges.push(crate::world::roads::RoadEdge {
                a: usize::MAX,
                b: usize::MAX,
                cost: 0.0,
                polyline: stations.clone(),
            });
        }

        // Settlements (#34) and their pad levelling (#36) run as a fourth
        // pass, after the road overlay above is already installed: a
        // settlement is sited relative to the road network the way a real
        // town grows from the highway that reaches it, so its own siting
        // and slope checks should see the ground the way roads have
        // already reshaped it, not the pristine pre-road terrain the roads
        // pass itself worked from. `settlements::generate` takes the same
        // `network` already computed above rather than re-deriving it, so
        // "every settlement connects to the network it grew from" is
        // exactly the network actually stamped, not a second, possibly
        // different one from calling `roads::generate` again.
        let settlements =
            crate::world::settlements::generate(&terrain, &network, &crate::world::roads::GRADED);
        let pad_overlay = crate::world::terrain_adapt::adapt(&terrain, &settlements);
        terrain.field.overlay_mut().merge(pad_overlay);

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

    /// Upward surface normal, from central differences of [`Terrain::height`].
    pub fn normal(&self, x: f32, z: f32) -> Vec3 {
        let dx = self.height(x + NORMAL_EPS, z) - self.height(x - NORMAL_EPS, z);
        let dz = self.height(x, z + NORMAL_EPS) - self.height(x, z - NORMAL_EPS);
        Vec3::new(-dx, 2.0 * NORMAL_EPS, -dz).normalize()
    }

    /// Steepness in `0..1`, where 0 is flat and 1 is a vertical wall.
    pub fn steepness(&self, x: f32, z: f32) -> f32 {
        1.0 - self.normal(x, z).y.clamp(0.0, 1.0)
    }

    /// How much of the sun reaches a point on the surface, from 0 (in the
    /// shadow of a ridge) to 1 (open).
    ///
    /// This is a horizon march: walk towards the sun and track the highest angle
    /// the terrain subtends. Anything above the sun's own elevation is blocking
    /// it. Because it is evaluated against the analytic heightfield rather than
    /// a shadow map, the result has no resolution and no aliasing - it is baked
    /// into the mesh once and costs nothing at runtime.
    pub fn sun_visibility(&self, x: f32, z: f32, sun: Vec3) -> f32 {
        self.sun_visibility_at(x, z, self.height(x, z), sun)
    }

    /// [`Self::sun_visibility`], but for a point at an explicit height rather
    /// than one sitting on the ground.
    ///
    /// The terrain mesh always queries at its own surface, but a static prop
    /// does not: a tree's canopy, or the roofline of a shed, can stand clear of
    /// a ridge shadow that the ground under it - and the base of the object
    /// itself - sits inside. Collapsing that to a single sample at the
    /// object's footprint would light the whole thing as dark as its lowest
    /// point, so callers baking lighting onto a prop's own vertices sample
    /// here at each vertex's actual world height instead.
    pub fn sun_visibility_at(&self, x: f32, z: f32, height: f32, sun: Vec3) -> f32 {
        let horizontal = Vec2::new(sun.x, sun.z);
        if horizontal.length_squared() < 1e-6 {
            return 1.0; // Sun directly overhead: nothing can occlude it.
        }
        let step_dir = horizontal.normalize();
        let sun_slope = sun.y / horizontal.length();

        let mut highest = f32::NEG_INFINITY;
        for step in 1..=SHADOW_STEPS {
            // Geometric spacing: dense near the point, sparse far away.
            let t = step as f32 / SHADOW_STEPS as f32;
            let distance = SHADOW_REACH * t * t;
            let sample = self.height(x + step_dir.x * distance, z + step_dir.y * distance);
            highest = highest.max((sample - height) / distance);
        }

        // Soften the transition over a band of slope, so the shadow edge is a
        // penumbra rather than a hard line.
        let excess = highest - sun_slope;
        1.0 - (excess / 0.14).clamp(0.0, 1.0)
    }

    /// Rough estimate of how much sky a point can see, from 0 (deep in a gully)
    /// to 1 (an open hilltop). Used to keep ambient light out of the creases.
    pub fn sky_openness(&self, x: f32, z: f32) -> f32 {
        self.sky_openness_at(x, z, self.height(x, z))
    }

    /// [`Self::sky_openness`], but for a point at an explicit height rather
    /// than one sitting on the ground - see [`Self::sun_visibility_at`] for
    /// why a static prop's own vertices want this instead.
    pub fn sky_openness_at(&self, x: f32, z: f32, height: f32) -> f32 {
        const DIRECTIONS: usize = 4;

        let mut blocked = 0.0;
        for i in 0..DIRECTIONS {
            let angle = i as f32 / DIRECTIONS as f32 * std::f32::consts::TAU + 0.4;
            let (sin, cos) = angle.sin_cos();
            let mut highest: f32 = 0.0;
            for step in 1..=2 {
                let distance = OCCLUSION_REACH * step as f32 / 2.0;
                let sample = self.height(x + sin * distance, z + cos * distance);
                highest = highest.max((sample - height) / distance);
            }
            blocked += (highest / 1.1).clamp(0.0, 1.0);
        }

        1.0 - blocked / DIRECTIONS as f32 * 0.85
    }

    /// The nearest point that is properly out of the water. Used to fish the
    /// buggy out of a lake it cannot drive out of.
    ///
    /// Walks uphill along the terrain gradient rather than searching outwards in
    /// rings: a ring search has to cover the whole radius of a lake before it
    /// finds anything, while following the slope reaches the nearest shore in a
    /// few steps whatever the size of the water. Returns the highest point it
    /// found if it never gets clear, so it always makes things better.
    pub fn nearest_dry_land(&self, x: f32, z: f32) -> Vec2 {
        /// Height above the water plane a spot needs to count as dry.
        const CLEARANCE: f32 = 3.0;
        const STEP: f32 = 7.0;
        const MAX_STEPS: usize = 90;

        let mut here = Vec2::new(x, z);
        let mut best = here;
        let mut best_height = self.height(here.x, here.y);

        for step in 0..MAX_STEPS {
            let height = self.height(here.x, here.y);
            if height > WATER_LEVEL + CLEARANCE {
                return here;
            }
            if height > best_height {
                best_height = height;
                best = here;
            }

            // A surface normal leans *away* from the slope it sits on, so its
            // horizontal component points downhill. Negate it to climb.
            let normal = self.normal(here.x, here.y);
            let mut uphill = -Vec2::new(normal.x, normal.z);
            if uphill.length_squared() < 1e-8 {
                // A perfectly level lake bed has no gradient to follow. Strike
                // out in a fixed direction that turns with each step, so the
                // walk still escapes rather than standing still.
                let angle = step as f32 * 1.1;
                uphill = Vec2::new(angle.sin(), angle.cos());
            }
            here += uphill.normalize() * STEP;
        }

        best
    }

    /// True when the point is under the water plane.
    pub fn is_underwater(&self, x: f32, z: f32) -> bool {
        self.height(x, z) < WATER_LEVEL
    }

    /// The surface class actually underfoot at a world position: the fine
    /// overlay's own class if a stamp with real weight covers this point
    /// (a road corridor - see `world::road_geometry`'s `ROAD_*`
    /// constants), else the coarse biome layer's class
    /// (`world::biomes::Archetype::surface_class`, `1..=6`, `0` for bare
    /// ground no archetype has claimed). The two layers use disjoint
    /// ranges deliberately (road classes start at `10`) so a caller never
    /// needs to know which layer answered.
    pub fn surface_class(&self, x: f32, z: f32) -> u8 {
        if let Some(cell) = self.field.overlay().get(x, z) {
            if cell.weight > 0.0 && cell.surface != 0 {
                return cell.surface;
            }
        }
        self.field.surface().sample_nearest(x, z).unwrap_or(0)
    }

    /// Low-frequency colour variation in `-1..1`, used to break the ground up
    /// into patches of richer and drier growth. Without it a large hillside is
    /// one flat wash of green no matter how well it is lit.
    pub fn patchiness(&self, x: f32, z: f32) -> f32 {
        fbm(x * 0.013, z * 0.013, self.seed ^ 0x9A_11_CE, 2, 0.5)
    }

    /// Surface colour before lighting, chosen from altitude, slope, a
    /// large-scale patchiness term, and which biome province `(x, z)` falls
    /// in.
    ///
    /// Steep faces show bare rock, low flat ground is grassy, high ground dries
    /// out to pale scrub, and the shoreline gets a sand band - all still true
    /// in every biome, which is why the archetype's influence (see
    /// [`Self::biome_signal`]) is applied two ways rather than as a flat
    /// colour swap: its *moisture* biases how far along the grass -> dry
    /// scrub ramp a point sits before altitude gets a say at all - so a dune
    /// or mesa point reads as arid even down at sea level, and a boreal or
    /// wetland point stays green well up a hillside - and its *colour* tints
    /// the grass and dry-scrub layers themselves. Both stop short of snow,
    /// rock and the shoreline sand band: a mesa cliff face still reads as
    /// bare rock and an alpine summit still reads as snow, the same the world
    /// over regardless of biome.
    pub fn surface_color(&self, x: f32, z: f32, height: f32, steepness: f32, patch: f32) -> Vec3 {
        const GRASS: Vec3 = Vec3::new(0.34, 0.46, 0.20);
        const DRY: Vec3 = Vec3::new(0.55, 0.52, 0.29);
        const ROCK: Vec3 = Vec3::new(0.42, 0.38, 0.35);
        const SAND: Vec3 = Vec3::new(0.66, 0.60, 0.42);
        const SNOW: Vec3 = Vec3::new(0.90, 0.92, 0.95);

        const LUSH: Vec3 = Vec3::new(0.24, 0.40, 0.15);

        // How strongly the archetype colour tints grass and dry scrub. Grass
        // takes more of it than dry scrub: parched ground already reads as
        // tan-ish regardless of biome, so it has less to gain from the tint
        // and more to lose in looking oversaturated.
        const GRASS_TINT: f32 = 0.65;
        const DRY_TINT: f32 = 0.45;
        // How much a fully dry (moisture -1) or fully wet (moisture +1)
        // archetype shifts the altitude-driven dryness ramp.
        const MOISTURE_BIAS: f32 = 0.4;

        let signal = self.biome_signal(x, z);
        let mut grass = GRASS.lerp(LUSH, (patch * 0.5 + 0.5).clamp(0.0, 1.0));
        let mut dry = DRY;
        let mut moisture_term = 0.0;
        if let Some((tint, moisture, fade)) = signal {
            grass = grass.lerp(tint, GRASS_TINT * fade);
            dry = dry.lerp(tint, DRY_TINT * fade);
            moisture_term = -moisture * MOISTURE_BIAS * fade;
        }

        // Altitude ramp: grass -> dry scrub -> snow on the highest peaks.
        let dryness = ((height - 6.0) / 26.0 + patch * 0.22 + moisture_term).clamp(0.0, 1.0);
        let mut base = grass.lerp(dry, dryness);
        let snow = ((height - 40.0) / 16.0).clamp(0.0, 1.0);
        base = base.lerp(SNOW, snow);

        // Slope ramp: anything steeper than ~35 degrees is exposed rock.
        let rockiness = ((steepness - 0.18) / 0.32).clamp(0.0, 1.0);
        base = base.lerp(ROCK, rockiness);

        // Beach band just above the waterline.
        let shore = 1.0 - ((height - WATER_LEVEL) / 2.5).clamp(0.0, 1.0);
        base = base.lerp(SAND, shore * (1.0 - rockiness));

        // Below the waterline, hand off to a water colour - this is the far
        // LOD for water: the animated grid `gfx::draw_water` only reaches its
        // own fixed extent around the camera, so without this every lake and
        // river bed beyond that would show its bare, sand- or rock-coloured
        // ground instead of reading as water at all. Baked once per vertex
        // like the rest of this function, so it costs nothing at render time
        // and is correct at any distance the terrain LOD rings themselves
        // reach - it needs no LOD tier of its own.
        //
        // Ramps in over the first 1.5 m of depth rather than cutting hard at
        // `WATER_LEVEL`, so the sand-to-water handoff reads as a wet edge
        // like the near mesh's own alpha fade does, and uses the same
        // shallow/deep palette and depth falloff the near mesh shades with
        // (see `shaders::water_fragment`'s `depth_below`), so the two never
        // show a seam where one gives way to the other.
        if height < WATER_LEVEL {
            let depth = WATER_LEVEL - height;
            let submerged = (depth / 1.5).clamp(0.0, 1.0);
            let deepness = (depth / WATER_DEEP_DEPTH).clamp(0.0, 1.0);
            let mut water = SHALLOW_WATER.lerp(DEEP_WATER, deepness);
            water += SHALLOW_WATER * (1.0 - deepness).powi(3) * 0.30;
            base = base.lerp(water, submerged);
        }

        base
    }

    /// The biome archetype colour and climate moisture at a world position,
    /// plus how much of that signal to actually use here - `None` past the
    /// biome grid's edge or before biome generation has run (a zeroed
    /// field in a test, say), so a caller can fall back to its own
    /// biome-agnostic look rather than blend towards archetype `0` by
    /// coincidence of an all-zero cell.
    ///
    /// A weighted blend of *every* archetype's own bilinearly-interpolated
    /// weight ([`crate::world::Grid::sample_archetype_weight`]), not a
    /// nearest-cell decode of the raw `[dominant, weight, secondary,
    /// weight]` byte tuple the way [`crate::debugview::biome_color`] reads
    /// it for its debug overlay: that decode is piecewise-constant across
    /// each 16 m biome cell (`Grid::index_at` rounds to the *nearest* cell,
    /// no interpolation), which reads as visible 16 m banding wherever
    /// something else in `surface_color` - the shoreline sand band and the
    /// altitude ramp both included - changes quickly enough over the same
    /// distance for the step to show. `sample_archetype_weight` is already
    /// smooth for exactly this reason (see its own doc comment); running it
    /// once per archetype and blending costs a handful of extra cheap grid
    /// lookups per vertex to buy that same smoothness here.
    ///
    /// The third element fades from `1.0` deep inside the grid to `0.0` at
    /// its edge (see [`edge_fade`]) rather than jumping straight from "full
    /// tint" to `None` the instant `index_at` runs out of grid - the same
    /// reasoning as [`Self::alpine_ridge_term`]'s fade, for the same reason:
    /// nothing rendered far enough to see that jump before the far terrain
    /// ring did.
    fn biome_signal(&self, x: f32, z: f32) -> Option<(Vec3, f32, f32)> {
        let biome = self.field.biome();
        biome.index_at(x, z)?;

        let mut color = Vec3::ZERO;
        let mut moisture = 0.0;
        let mut total_weight = 0.0;
        for (index, archetype) in biomes::ARCHETYPES.iter().enumerate() {
            let weight = biome
                .sample_archetype_weight(index as u8, x, z)
                .unwrap_or(0.0);
            color += archetype.color * weight;
            moisture += archetype.climate.1 * weight;
            total_weight += weight;
        }
        if total_weight <= 0.0 {
            return None;
        }
        color /= total_weight;
        moisture /= total_weight;

        let fade = edge_fade(biome.half_extent(), x, z);
        Some((color, moisture, fade))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::sun_direction;
    use crate::world::OverlayCell;

    /// A grid of points spanning several hill wavelengths, used wherever a
    /// test wants "somewhere on the map" rather than one specific spot.
    fn sample_points() -> Vec<(f32, f32)> {
        let mut points = Vec::new();
        for x in [-900.0, -140.0, -3.0, 0.0, 77.0, 260.0, 910.0] {
            for z in [-880.0, -90.0, 4.0, 210.0, 700.0] {
                points.push((x, z));
            }
        }
        points
    }

    /// Zeroes every cell of a terrain's residual, undoing whatever the erosion
    /// pregen pass in [`crate::world::erosion`] wrote during [`Terrain::new`].
    /// Several tests below want to reason about the sampler in isolation from
    /// that pass - this is how they get back to the "nothing written yet"
    /// state [`WorldField::empty`] itself still starts every field at.
    fn zero_residual(terrain: &mut Terrain) {
        let resolution = terrain.field().height_residual().resolution();
        for iz in 0..resolution {
            for ix in 0..resolution {
                terrain.field_mut().height_residual_mut().set_at(ix, iz, 0);
            }
        }
    }

    /// Zeroes every cell of a terrain's biome grid, undoing whatever the
    /// biome-province pregen pass in [`crate::world::biomes`] wrote during
    /// [`Terrain::new`] - in particular, this silences [`Terrain::alpine_ridge_term`],
    /// since a zeroed cell decodes to zero weight for every archetype.
    fn zero_biome(terrain: &mut Terrain) {
        let resolution = terrain.field().biome().resolution();
        for iz in 0..resolution {
            for ix in 0..resolution {
                terrain.field_mut().biome_mut().set_at(ix, iz, [0; 4]);
            }
        }
    }

    #[test]
    fn a_zeroed_residual_and_biome_leaves_height_exactly_analytic() {
        // The acceptance test for the sampler itself: with both pregen passes'
        // contributions back at zero, height() must be bit-for-bit the
        // analytic sum, so every existing physics test and every generated
        // course still has that guarantee to lean on. `Terrain::new` itself no
        // longer leaves either grid at zero - erosion and biome generation
        // (see `crate::world::erosion` and `crate::world::biomes`) populate
        // them as part of construction - so this test clears both back out
        // first rather than asserting on a fresh `Terrain::new` directly.
        let mut terrain = Terrain::new(2024);
        zero_residual(&mut terrain);
        zero_biome(&mut terrain);
        // Roads (the race circuit especially) override height through the
        // overlay, which is not what this test is about.
        *terrain.field_mut().overlay_mut() = crate::world::Overlay::new();
        for (x, z) in sample_points() {
            assert_eq!(
                terrain.height(x, z),
                terrain.analytic_height(x, z),
                "a zeroed residual and biome grid changed the height at ({x}, {z})"
            );
        }
    }

    #[test]
    fn height_only_departs_from_analytic_by_the_alpine_ridge_term_once_residual_is_zeroed() {
        // Isolates the ridge term specifically: with the residual (erosion's
        // contribution) zeroed but the biome grid left exactly as
        // `Terrain::new` generated it, whatever height still departs from the
        // pure analytic sum can only be the alpine ridge term - bounded by its
        // own amplitude, and exactly zero wherever the alpine archetype has no
        // weight.
        let mut terrain = Terrain::new(2024);
        zero_residual(&mut terrain);
        let ridge_amplitude =
            crate::world::biomes::ARCHETYPES[crate::world::biomes::ALPINE].ridge_amplitude;
        for (x, z) in sample_points() {
            let alpine_weight = terrain
                .field()
                .biome()
                .sample_archetype_weight(crate::world::biomes::ALPINE as u8, x, z)
                .unwrap_or(0.0);
            let diff = (terrain.height(x, z) - terrain.analytic_height(x, z)).abs();
            if alpine_weight <= 0.0 {
                assert!(
                    diff < 1e-5,
                    "height moved at ({x}, {z}) with no alpine weight present: {diff}"
                );
            } else {
                assert!(
                    diff <= ridge_amplitude + 1e-3,
                    "ridge contribution at ({x}, {z}) exceeded its own amplitude bound: {diff}"
                );
            }
        }
    }

    #[test]
    fn writing_the_residual_changes_height_by_exactly_that_much() {
        let mut terrain = Terrain::new(7);
        zero_residual(&mut terrain);
        let (x, z) = (12.0, -6.0);
        let before = terrain.height(x, z);

        // Stamp a uniform 2 m rise across the whole grid rather than one cell,
        // so a bicubic sample anywhere near (x, z) reads back the same 2 m
        // regardless of exactly which cells its stencil touches.
        let resolution = terrain.field().height_residual().resolution();
        for iz in 0..resolution {
            for ix in 0..resolution {
                terrain
                    .field_mut()
                    .height_residual_mut()
                    .set_at(ix, iz, 200);
            }
        }

        assert!(
            (terrain.height(x, z) - (before + 2.0)).abs() < 1e-2,
            "residual did not add through to height: before {before}, after {}",
            terrain.height(x, z)
        );
    }

    #[test]
    fn a_full_weight_overlay_stamp_overrides_the_ground_under_it() {
        let mut terrain = Terrain::new(7);
        let (x, z) = (40.0, 40.0);
        terrain.field_mut().overlay_mut().set(
            x,
            z,
            OverlayCell {
                height: 123.0,
                weight: 1.0,
                surface: 1,
            },
        );
        // Not an exact `==`: `base + (cell.height - base) * weight` is only
        // *mathematically* exactly `cell.height` at weight 1 - in floating
        // point, cancellation against whatever `base` the erosion pass left
        // under this point can be a bit off in the last few digits.
        assert!(
            (terrain.height(x, z) - 123.0).abs() < 1e-3,
            "a full-weight overlay stamp did not override the ground under it: got {}",
            terrain.height(x, z)
        );
    }

    #[test]
    fn surface_class_prefers_a_weighted_overlay_stamp_over_the_coarse_biome_layer() {
        let mut terrain = Terrain::new(7);
        let (x, z) = (900.0, 900.0);
        // Point the coarse layer's answer somewhere identifiable first, so
        // the test can tell whether the overlay actually won or the lookup
        // silently fell through to it.
        let coarse_class = terrain.surface_class(x, z);
        let height = terrain.height(x, z);

        terrain.field_mut().overlay_mut().set(
            x,
            z,
            OverlayCell {
                height,
                weight: 1.0,
                surface: crate::world::road_geometry::ROAD_FLAT,
            },
        );
        assert_eq!(
            terrain.surface_class(x, z),
            crate::world::road_geometry::ROAD_FLAT,
            "a full-weight overlay stamp should win over the coarse biome surface class"
        );

        // A zero-weight stamp (or one with surface == 0, "no override") must
        // fall back to the coarse layer rather than reporting a bogus class.
        terrain.field_mut().overlay_mut().set(
            x,
            z,
            OverlayCell {
                height,
                weight: 0.0,
                surface: crate::world::road_geometry::ROAD_CUT,
            },
        );
        assert_eq!(
            terrain.surface_class(x, z),
            coarse_class,
            "a zero-weight overlay stamp should not override the coarse surface class"
        );
    }

    #[test]
    fn normal_and_steepness_react_to_the_residual_too() {
        // Neither of these has its own code path into the field - they only
        // ever call height() - so this is really a test that nobody adds a
        // second one later that bypasses it.
        let mut terrain = Terrain::new(7);
        let flat_normal = terrain.normal(0.0, 0.0);

        let resolution = terrain.field().height_residual().resolution();
        // The largest per-cell step that cannot overflow i16 by the far edge
        // of the grid, however large `resolution` happens to be - `ix * 50`
        // overflowed for the real 1024-cell grid (1023 * 50 = 51150), which
        // cargo test (debug, overflow checks on) caught as a panic even
        // though cargo test --release silently wrapped it instead.
        let step = i16::MAX / resolution as i16;
        for iz in 0..resolution {
            for ix in 0..resolution {
                // A residual that climbs steeply along x only.
                terrain
                    .field_mut()
                    .height_residual_mut()
                    .set_at(ix, iz, ix as i16 * step);
            }
        }

        let tilted_normal = terrain.normal(0.0, 0.0);
        assert!(
            (tilted_normal.x - flat_normal.x).abs() > 1e-3,
            "a residual slope did not change the surface normal"
        );
    }

    #[test]
    fn sun_visibility_and_sun_visibility_at_agree_on_the_ground() {
        // sun_visibility is defined as sun_visibility_at evaluated at the
        // ground's own height - this is the acceptance test that the
        // refactor which split them did not change the terrain mesh's own
        // baked lighting, which still calls the two-argument form.
        let terrain = Terrain::new(7);
        let sun = sun_direction(34.0, 60.0);
        for (x, z) in sample_points() {
            let ground = terrain.height(x, z);
            assert_eq!(
                terrain.sun_visibility(x, z, sun),
                terrain.sun_visibility_at(x, z, ground, sun),
                "sun_visibility diverged from sun_visibility_at at ground height"
            );
        }
    }

    #[test]
    fn sky_openness_and_sky_openness_at_agree_on_the_ground() {
        let terrain = Terrain::new(7);
        for (x, z) in sample_points() {
            let ground = terrain.height(x, z);
            assert_eq!(
                terrain.sky_openness(x, z),
                terrain.sky_openness_at(x, z, ground),
                "sky_openness diverged from sky_openness_at at ground height"
            );
        }
    }

    #[test]
    fn a_point_in_a_ridges_shadow_differs_meaningfully_from_an_open_one() {
        // The plumbing this whole feature rests on: sun_visibility must
        // actually distinguish a shadowed spot from an open one, or baking it
        // onto scenery would just paint everything the same brightness.
        let terrain = Terrain::new(7);
        let low_sun = sun_direction(12.0, 50.0);

        let mut shadowed = None;
        let mut open = None;
        for x in (-800..800).step_by(25) {
            for z in (-800..800).step_by(25) {
                let (x, z) = (x as f32, z as f32);
                let visibility = terrain.sun_visibility(x, z, low_sun);
                if visibility < 0.15 {
                    shadowed = Some((x, z, visibility));
                } else if visibility > 0.95 {
                    open = Some((x, z, visibility));
                }
                if shadowed.is_some() && open.is_some() {
                    break;
                }
            }
        }

        let (_, _, shadowed_visibility) =
            shadowed.expect("no shadowed point found under this seed's hills");
        let (_, _, open_visibility) = open.expect("no open point found under this seed's hills");
        assert!(
            open_visibility - shadowed_visibility > 0.5,
            "shadowed ({shadowed_visibility}) and open ({open_visibility}) sun visibility did \
             not differ meaningfully"
        );
    }

    #[test]
    fn a_gully_loses_ambient_the_way_a_hilltop_does_not() {
        let terrain = Terrain::new(7);

        let mut gully = None;
        let mut hilltop = None;
        for x in (-800..800).step_by(25) {
            for z in (-800..800).step_by(25) {
                let (x, z) = (x as f32, z as f32);
                let openness = terrain.sky_openness(x, z);
                if gully.is_none_or(|(_, _, best)| openness < best) {
                    gully = Some((x, z, openness));
                }
                if hilltop.is_none_or(|(_, _, best)| openness > best) {
                    hilltop = Some((x, z, openness));
                }
            }
        }

        let (_, _, gully_openness) = gully.expect("no points sampled");
        let (_, _, hilltop_openness) = hilltop.expect("no points sampled");
        assert!(
            hilltop_openness - gully_openness > 0.1,
            "gully ({gully_openness}) and hilltop ({hilltop_openness}) sky openness did not \
             differ meaningfully"
        );
    }

    #[test]
    fn climbing_above_a_shadowed_footprint_can_clear_the_ridge_that_casts_it() {
        // This is the reason scenery lighting has to be sampled per vertex
        // against that vertex's own height rather than once at the object's
        // base: a point standing in a ridge's shadow at ground level can see
        // the sun again once it is high enough, the same way a tree's canopy
        // clears a shadow its trunk sits inside.
        let terrain = Terrain::new(7);
        let low_sun = sun_direction(12.0, 50.0);

        let mut found = false;
        for x in (-800..800).step_by(25) {
            for z in (-800..800).step_by(25) {
                let (x, z) = (x as f32, z as f32);
                let ground = terrain.height(x, z);
                let at_ground = terrain.sun_visibility_at(x, z, ground, low_sun);
                if at_ground < 0.15 {
                    let climbed = terrain.sun_visibility_at(x, z, ground + 60.0, low_sun);
                    if climbed - at_ground > 0.5 {
                        found = true;
                    }
                }
            }
        }
        assert!(
            found,
            "no shadowed footprint under this seed's hills cleared its shadow by climbing"
        );
    }

    /// The determinism regression test every later generation pass has to
    /// keep passing. Erosion, biome provinces and road generation (later
    /// issues) each write into the same `WorldField` this constructs, often
    /// by accumulating floating point sums whose last bit can depend on
    /// iteration order - the kind of nondeterminism that is invisible in a
    /// single run and only shows up as `records.txt` personal bests quietly
    /// going stale because the same seed stopped producing the same world.
    /// If this test ever fails, the bug is in whichever pass most recently
    /// touched `Terrain::new` or `WorldField`, not in this test.
    #[test]
    fn two_terrains_from_the_same_seed_hash_identically() {
        let a = Terrain::new(2024);
        let b = Terrain::new(2024);
        assert_eq!(
            a.field().content_hash(),
            b.field().content_hash(),
            "two Terrain::new(2024) calls produced different WorldField content - \
             a generation pass introduced nondeterminism"
        );
    }

    /// A different seed, purely so the hash equality test above cannot pass
    /// by the two fields simply always hashing to the same constant.
    #[test]
    fn different_seeds_do_not_collide_by_construction() {
        let a = Terrain::new(2024);
        let b = Terrain::new(99);
        // Erosion and biome generation both write substantial, seed-derived
        // content now, so this is no longer just the seed value folded into
        // an otherwise-empty hash (see `WorldField::content_hash`) - but the
        // claim is the same one, and even more clearly true.
        assert_ne!(a.field().content_hash(), b.field().content_hash());
    }

    /// Stamps a small, fully-dominant neighbourhood of biome cells (weight
    /// 255, no secondary) around `(x, z)` - the test-side equivalent of
    /// standing well inside a real province's interior, without needing a
    /// seed that happens to place one there.
    ///
    /// A single stamped cell is not enough: `Terrain::biome_signal` reads
    /// [`crate::world::Grid::sample_archetype_weight`], which bilinearly
    /// interpolates across a cell's neighbours (see that method's own doc
    /// comment for why - the same smoothing this test relies on being
    /// absent from every *other* cell is what makes a lone stamp read as
    /// diluted rather than fully committed). A few cells in every direction
    /// keeps the interpolation stencil at `(x, z)` inside solid,
    /// unambiguous data on every side.
    fn stamp_archetype(terrain: &mut Terrain, x: f32, z: f32, archetype: usize) {
        let biome = terrain.field().biome();
        let (ix, iz) = biome
            .index_at(x, z)
            .expect("test point must fall inside the biome grid");
        let cell = [archetype as u8, 255, 0, 0];
        for dz in -2i32..=2 {
            for dx in -2i32..=2 {
                let (nx, nz) = (ix as i32 + dx, iz as i32 + dz);
                if nx >= 0 && nz >= 0 {
                    terrain
                        .field_mut()
                        .biome_mut()
                        .set_at(nx as usize, nz as usize, cell);
                }
            }
        }
    }

    #[test]
    fn two_archetypes_colour_the_same_ground_differently() {
        // Same height, steepness and patchiness throughout - only the biome
        // underfoot changes - so any difference in the result can only come
        // from the archetype tint `surface_color` blends in.
        let mut terrain = Terrain::new(2024);
        stamp_archetype(&mut terrain, 0.0, 0.0, biomes::ALPINE);
        let alpine = terrain.surface_color(0.0, 0.0, 4.0, 0.0, 0.0);
        stamp_archetype(&mut terrain, 0.0, 0.0, 4); // dune
        let dune = terrain.surface_color(0.0, 0.0, 4.0, 0.0, 0.0);

        let distance = (alpine - dune).length();
        assert!(
            distance > 0.1,
            "alpine and dune coloured the same low, flat, unpatched ground almost identically: \
             {alpine:?} vs {dune:?}"
        );
    }

    #[test]
    fn a_dry_archetype_reads_drier_than_a_wet_one_at_the_same_height() {
        // The whole point of folding archetype moisture into the dryness
        // ramp (see `surface_color`'s doc comment): a desert should not need
        // altitude to look parched, and a marsh should not need altitude to
        // stay green. Low, flat, unpatched ground isolates that from the
        // altitude/slope/patchiness terms that also feed the ramp.
        let mut terrain = Terrain::new(2024);
        const DRY_ARCHETYPE: usize = 4; // dune: climate.1 = -0.85
        const WET_ARCHETYPE: usize = 5; // wetland: climate.1 = 0.85
        stamp_archetype(&mut terrain, 0.0, 0.0, DRY_ARCHETYPE);
        let dry = terrain.surface_color(0.0, 0.0, 4.0, 0.0, 0.0);
        stamp_archetype(&mut terrain, 0.0, 0.0, WET_ARCHETYPE);
        let wet = terrain.surface_color(0.0, 0.0, 4.0, 0.0, 0.0);

        const DRY_REFERENCE: Vec3 = Vec3::new(0.55, 0.52, 0.29);
        const GRASS_REFERENCE: Vec3 = Vec3::new(0.34, 0.46, 0.20);
        assert!(
            (dry - DRY_REFERENCE).length() < (dry - GRASS_REFERENCE).length(),
            "the dry archetype's colour {dry:?} sat closer to grass than to dry scrub"
        );
        assert!(
            (wet - GRASS_REFERENCE).length() < (wet - DRY_REFERENCE).length(),
            "the wet archetype's colour {wet:?} sat closer to dry scrub than to grass"
        );
        assert_ne!(
            dry, wet,
            "a dry and a wet archetype produced the same colour"
        );
    }

    #[test]
    fn surface_color_falls_back_gracefully_with_no_biome_data() {
        // `biome_signal` returning `None` (a zeroed grid, or a point past its
        // edge) must not panic or silently tint towards archetype 0 - it
        // should just skip the tint, leaving the pre-biome look in place.
        let mut terrain = Terrain::new(2024);
        zero_biome(&mut terrain);
        let far_past_the_grid = terrain.surface_color(1_000_000.0, 1_000_000.0, 4.0, 0.0, 0.0);
        let zeroed = terrain.surface_color(0.0, 0.0, 4.0, 0.0, 0.0);
        assert_eq!(
            far_past_the_grid, zeroed,
            "a point off the biome grid and a zeroed-out cell should both fall back identically"
        );
    }

    #[test]
    fn deep_lake_bed_reads_as_water_not_bare_ground() {
        // Far past the animated water mesh's fixed extent (see
        // `gfx::WATER_EXTENT`), a lake bed has nothing else drawn over it -
        // `surface_color` alone has to make it read as water.
        const SAND: Vec3 = Vec3::new(0.66, 0.60, 0.42);
        let terrain = Terrain::new(2024);
        let deep = terrain.surface_color(0.0, 0.0, WATER_LEVEL - 40.0, 0.0, 0.0);
        assert!(
            (deep - DEEP_WATER).length() < (deep - SAND).length(),
            "a deep lake bed at {deep:?} read closer to dry sand than to deep water"
        );
    }

    #[test]
    fn underwater_colour_darkens_with_depth() {
        let terrain = Terrain::new(2024);
        let shallow = terrain.surface_color(0.0, 0.0, WATER_LEVEL - 0.2, 0.0, 0.0);
        let deep = terrain.surface_color(0.0, 0.0, WATER_LEVEL - 40.0, 0.0, 0.0);
        assert!(
            deep.x + deep.y + deep.z < shallow.x + shallow.y + shallow.z,
            "deep water {deep:?} was not darker than shallow water {shallow:?}"
        );
    }

    #[test]
    fn the_waterline_itself_is_not_a_hard_colour_cut() {
        // A fragment just above `WATER_LEVEL` (still dry ground) and one just
        // below it (freshly submerged) should be close in colour - the wet
        // edge is meant to ramp in over ~1.5 m of depth, not snap.
        let terrain = Terrain::new(2024);
        let just_above = terrain.surface_color(0.0, 0.0, WATER_LEVEL + 0.05, 0.0, 0.0);
        let just_below = terrain.surface_color(0.0, 0.0, WATER_LEVEL - 0.05, 0.0, 0.0);
        assert!(
            (just_above - just_below).length() < 0.05,
            "colour jumped from {just_above:?} to {just_below:?} right at the waterline"
        );
    }

    /// [`crate::world::edge_fade`] in isolation, independent of any noise
    /// function riding on top of it - the property the bug fix actually
    /// depends on: `1.0` well inside an arena, `0.0` at and past its edge,
    /// and monotonically non-increasing in between, never a single jump
    /// from full strength straight to zero.
    #[test]
    fn edge_fade_ramps_down_smoothly_rather_than_snapping_to_zero() {
        use crate::world::edge_fade;

        let half = 2000.0;
        assert_eq!(
            edge_fade(half, 0.0, 0.0),
            1.0,
            "deep inside should be full strength"
        );
        assert_eq!(
            edge_fade(half, half, 0.0),
            0.0,
            "exactly at the edge should be exactly zero"
        );
        assert_eq!(
            edge_fade(half, half + 500.0, 0.0),
            0.0,
            "well past the edge should stay exactly zero, not go negative or wrap"
        );

        let mut previous = 1.0f32;
        let mut x = half - 400.0;
        while x <= half {
            let fade = edge_fade(half, x, 0.0);
            assert!(
                fade <= previous + 1e-6,
                "edge_fade increased from {previous} to {fade} moving outward to x={x} - \
                 it must be monotonically non-increasing"
            );
            previous = fade;
            x += 10.0;
        }
        assert!(
            previous < 0.1,
            "fade did not reach near-zero by the edge (ended at {previous})"
        );
    }

    /// The bug the long-distance terrain ring actually surfaced: both the
    /// alpine ridge term and the biome colour tint used to hard-cut to zero
    /// the instant a sample ran off the biome grid's edge, rather than
    /// fading the way `WorldField::height_residual_at` already did - and
    /// nothing rendered far enough to see the jump until `ChunkSpec::LOD1`
    /// did. This confirms both are actually wired to the fade (not just
    /// that the fade function itself works, which the test above already
    /// covers): each must reach exactly zero past the biome grid's edge,
    /// and `biome_signal`'s fade element must already read as near-zero
    /// just inside it rather than only at the literal boundary.
    #[test]
    fn alpine_ridge_and_biome_tint_are_wired_to_the_edge_fade() {
        let mut terrain = Terrain::new(2024);
        // Alpine everywhere, so both are at their full, unmixed archetype
        // weight right up to the grid's edge - whatever is left to fall is
        // the fade alone, not the archetype weight also tapering off.
        let resolution = terrain.field().biome().resolution();
        for iz in 0..resolution {
            for ix in 0..resolution {
                terrain
                    .field_mut()
                    .biome_mut()
                    .set_at(ix, iz, [biomes::ALPINE as u8, 255, 0, 0]);
            }
        }
        let half = terrain.field().biome().half_extent();

        assert_eq!(
            alpine_ridge_term(
                terrain.field(),
                &terrain.params,
                terrain.seed,
                half + 500.0,
                0.0
            ),
            0.0,
            "alpine ridge term did not reach exactly zero well past the biome grid"
        );
        let just_inside = terrain.biome_signal(half - 10.0, 0.0);
        let just_outside = terrain.biome_signal(half + 10.0, 0.0);
        assert!(
            just_inside.is_some_and(|(_, _, fade)| fade < 0.1),
            "expected a near-zero fade just inside the edge, got {just_inside:?}"
        );
        assert!(
            just_outside.is_none(),
            "expected no biome signal at all just outside the edge, got {just_outside:?}"
        );
    }
}
