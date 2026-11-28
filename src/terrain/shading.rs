//! Lighting queries: normals, slope, sun visibility and sky openness.

use super::*;

impl Terrain {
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
}
