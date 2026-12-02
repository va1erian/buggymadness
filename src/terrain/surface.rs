//! Surface queries: water, surface class and ground colour.

use super::*;

impl Terrain {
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
            // Clear of a river too, whatever the height: climbing out of
            // one's bed leads up its bank.
            if height > WATER_LEVEL + CLEARANCE && !self.near_river(here, 3.0) {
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

    /// True when the ground at the point is under water: a lake's or a
    /// river's.
    pub fn is_underwater(&self, x: f32, z: f32) -> bool {
        self.height(x, z) < self.water_surface(x, z)
    }

    /// True when the water over the point is too deep to drive through: a
    /// lake, or a river more than knee-deep to the buggy.
    pub fn is_deep_water(&self, x: f32, z: f32) -> bool {
        let height = self.height(x, z);
        height < WATER_LEVEL || height < self.water_surface(x, z) - 0.9
    }

    /// True when the ground at the point is under the lake plane - the one
    /// body of water the planar reflection and the lake grid draw.
    pub fn is_under_lake(&self, x: f32, z: f32) -> bool {
        self.height(x, z) < WATER_LEVEL
    }

    /// Height of the water at `(x, z)`: a river's surface on a river, the
    /// lake plane anywhere else. Ground over it is dry.
    pub fn water_surface(&self, x: f32, z: f32) -> f32 {
        self.watercourses
            .at(Vec2::new(x, z), 0.0)
            .map_or(WATER_LEVEL, |hit| hit.surface.max(WATER_LEVEL))
    }

    /// Velocity of the water at `(x, z)`: a river's current, nothing in a
    /// lake or on land.
    pub(crate) fn current(&self, x: f32, z: f32) -> Vec2 {
        self.watercourses
            .at(Vec2::new(x, z), 0.0)
            .map_or(Vec2::ZERO, |hit| hit.current())
    }

    /// Whether `p` is on a river or within `margin` metres of its water.
    pub(crate) fn near_river(&self, p: Vec2, margin: f32) -> bool {
        self.watercourses.at(p, margin).is_some()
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
        // Stretched with the basins, so deeper ones keep green uplands, and
        // the snow line comes from the world's scale, its fade widening
        // with it so a tall massif gets a ragged snowfield, not a tide mark.
        let scale = self.scale();
        let stretch = scale.lowland_stretch();
        let dryness = ((height - 6.0 * stretch) / (26.0 * stretch) + patch * 0.22 + moisture_term)
            .clamp(0.0, 1.0);
        let mut base = grass.lerp(dry, dryness);
        // Above the tree line and below the snow, bare alpine rock: without
        // it a tall massif's flanks read as one endless tan of dry scrub.
        // Darker and cooler than the slope rock below, and blotchy, so a
        // mountainside kilometres long still has light and dark ground.
        const ALPINE_ROCK: Vec3 = Vec3::new(0.33, 0.32, 0.31);
        let rock_from = scale.snow_line * 0.3;
        let rock_band = ((height - rock_from) / (scale.snow_line * 0.3).max(8.0) + patch * 0.25)
            .clamp(0.0, 1.0);
        let alpine = ALPINE_ROCK * (0.85 + 0.3 * (patch * 0.5 + 0.5));
        // Only a world with real mountains gets the band: at the classic
        // scale its snow line sits just over the hilltops, and the band
        // would grey out every rise.
        let massifs = ((scale.mountain_height - 60.0) / 200.0).clamp(0.0, 1.0);
        base = base.lerp(alpine, rock_band * 0.85 * massifs);
        let snow_fade = (scale.snow_line * 0.25).max(16.0);
        let snow = ((height - scale.snow_line + patch * snow_fade) / snow_fade).clamp(0.0, 1.0);
        // Snow will not lie on a steep face: crags stay dark through it.
        let snow = snow * (1.0 - ((steepness - 0.12) / 0.2).clamp(0.0, 1.0));
        base = base.lerp(SNOW, snow);

        // Slope ramp: anything steeper than ~35 degrees is exposed rock.
        let rockiness = ((steepness - 0.18) / 0.32).clamp(0.0, 1.0);
        base = base.lerp(ROCK, rockiness);

        // Beach band just above the waterline - a lake's, or a river's
        // gravel banks.
        let water_level = self.water_surface(x, z);
        let shore = 1.0 - ((height - water_level) / 2.5).clamp(0.0, 1.0);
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
        if height < water_level {
            let depth = water_level - height;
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
    pub(super) fn biome_signal(&self, x: f32, z: f32) -> Option<(Vec3, f32, f32)> {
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
