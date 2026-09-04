//! The procedural heightfield.
//!
//! The terrain is an analytic function of `(x, z)` - there is no stored
//! heightmap. The physics samples it directly, and the renderer tessellates the
//! same function into mesh chunks, so what you drive on is exactly what you see.
//!
//! Shape is built in three layers:
//!
//! 1. A very low frequency *basin* term that decides where the land masses and
//!    lakes are.
//! 2. Domain-warped fBm *hills*, which supply the rolling crests and landing
//!    ramps the buggy actually plays on.
//! 3. A fine *chatter* octave for surface texture, small enough to feel through
//!    the suspension without shaking the camera apart.

use macroquad::math::{Vec2, Vec3};

use crate::config::WATER_LEVEL;
use crate::noise::{fbm, value_noise, Rng};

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

pub struct Terrain {
    pub seed: u64,
    /// Peak-to-trough scale of the main hill layer.
    hill_amplitude: f32,
    /// Wavelength of the largest hill octave, in metres.
    hill_scale: f32,
    /// Per-octave amplitude falloff; higher means craggier.
    roughness: f32,
    /// Strength of the domain warp, in metres.
    warp: f32,
}

impl Terrain {
    /// Derives a terrain flavour from the seed, so different seeds give visibly
    /// different countryside rather than the same hills shuffled around.
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed ^ 0x7E44_A1F0);
        Self {
            seed,
            hill_amplitude: rng.range(22.0, 38.0),
            hill_scale: rng.range(80.0, 145.0),
            roughness: rng.range(0.42, 0.56),
            warp: rng.range(10.0, 34.0),
        }
    }

    /// Ground height at a world position.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        // Layer 1: continental basins. Slow, large, and responsible for lakes.
        let basin = fbm(x * 0.0022, z * 0.0022, self.seed ^ 0xB4_51_11, 3, 0.5) * 34.0;

        // Layer 2: domain-warped hills. Offsetting the sample position by
        // another noise field bends the ridges into organic, non-blobby shapes.
        let wx = value_noise(x * 0.0065, z * 0.0065, self.seed ^ 0x11_A7) * self.warp;
        let wz = value_noise(x * 0.0065 + 4.7, z * 0.0065 - 2.3, self.seed ^ 0x11_A8) * self.warp;
        let f = 1.0 / self.hill_scale;
        let hills = fbm(
            (x + wx) * f,
            (z + wz) * f,
            self.seed,
            5,
            self.roughness,
        ) * self.hill_amplitude;

        // Layer 3: surface chatter, damped on steep ground so cliffs stay clean.
        let chatter = value_noise(x * 0.11, z * 0.11, self.seed ^ 0x5C_0F) * 0.22;

        basin + hills + chatter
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
        let height = self.height(x, z);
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
        const DIRECTIONS: usize = 4;
        let height = self.height(x, z);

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

    /// Low-frequency colour variation in `-1..1`, used to break the ground up
    /// into patches of richer and drier growth. Without it a large hillside is
    /// one flat wash of green no matter how well it is lit.
    pub fn patchiness(&self, x: f32, z: f32) -> f32 {
        fbm(x * 0.013, z * 0.013, self.seed ^ 0x9A_11_CE, 2, 0.5)
    }

    /// Surface colour before lighting, chosen from altitude, slope and a
    /// large-scale patchiness term.
    ///
    /// Steep faces show bare rock, low flat ground is grassy, high ground dries
    /// out to pale scrub, and the shoreline gets a sand band.
    pub fn surface_color(&self, height: f32, steepness: f32, patch: f32) -> Vec3 {
        const GRASS: Vec3 = Vec3::new(0.34, 0.46, 0.20);
        const DRY: Vec3 = Vec3::new(0.55, 0.52, 0.29);
        const ROCK: Vec3 = Vec3::new(0.42, 0.38, 0.35);
        const SAND: Vec3 = Vec3::new(0.66, 0.60, 0.42);
        const SNOW: Vec3 = Vec3::new(0.90, 0.92, 0.95);

        const LUSH: Vec3 = Vec3::new(0.24, 0.40, 0.15);

        // Patchiness first: it shifts how dry the ground reads before altitude
        // and slope get their say.
        let grass = GRASS.lerp(LUSH, (patch * 0.5 + 0.5).clamp(0.0, 1.0));

        // Altitude ramp: grass -> dry scrub -> snow on the highest peaks.
        let dryness = ((height - 6.0) / 26.0 + patch * 0.22).clamp(0.0, 1.0);
        let mut base = grass.lerp(DRY, dryness);
        let snow = ((height - 40.0) / 16.0).clamp(0.0, 1.0);
        base = base.lerp(SNOW, snow);

        // Slope ramp: anything steeper than ~35 degrees is exposed rock.
        let rockiness = ((steepness - 0.18) / 0.32).clamp(0.0, 1.0);
        base = base.lerp(ROCK, rockiness);

        // Beach band just above the waterline.
        let shore = 1.0 - ((height - WATER_LEVEL) / 2.5).clamp(0.0, 1.0);
        base.lerp(SAND, shore * (1.0 - rockiness))
    }
}
