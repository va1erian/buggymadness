//! Live-tunable physics values, and the panel that edits them.
//!
//! Everything the buggy *feels* like lives in [`Tuning`] rather than in a
//! constant, so it can be dialled in while driving. Finding a good spring rate
//! by editing a constant, rebuilding and re-driving to the same hill is a slow
//! way to answer a question you can answer in ten seconds with a slider.
//!
//! The [`tuning!`] macro is the single source of truth: one line per value
//! declares the struct field, its default, its slider range and its label, and
//! generates the struct, the [`Default`] impl and the [`Tuning::fields`]
//! accessor that drives the panel *and* the save file. Adding a knob is one
//! line, and there is no second list to forget to update.
//!
//! World geometry (chunk sizes, the water level, the chassis dimensions) stays
//! in [`crate::config`]: those are baked into cached meshes or into the course
//! layout, so changing them mid-run would only produce an inconsistent world.

use std::fs;
use std::path::PathBuf;

mod panel;
pub use panel::draw_panel;

const FILE_NAME: &str = "tuning.txt";
/// The first lines a saved file has had, oldest first, each with the fields
/// whose defaults changed with it for a reason an older file's saved value
/// must not override: a file keeps its value for a field only if no later
/// version retuned it.
const VERSIONS: &[(&str, &[&str])] = &[
    // The world grew to mountain scale: a 400 m fog hid every massif, and
    // the seam bias was too small for their slopes.
    (
        "# buggymadness tuning v2",
        &["fog_near", "fog_far", "far_height_bias_steep"],
    ),
    // The terrain rings stopped overlapping, so the far ring no longer has
    // to sit metres under the near one - and what is left of that bias is
    // how far the ground sinks as the near ring morphs into the far.
    (
        "# buggymadness tuning v3",
        &["far_height_bias", "far_height_bias_steep"],
    ),
];
/// First line of a file saved now.
const HEADER: &str = VERSIONS[VERSIONS.len() - 1].0;

/// One editable value: everything the panel and the save file need.
pub struct TuningField<'a> {
    /// Section heading in the panel.
    pub group: &'static str,
    /// Human-readable name on the slider.
    pub label: &'static str,
    /// Stable identifier used in the save file. Never shown.
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub value: &'a mut f32,
}

macro_rules! tuning {
    ($(
        $group:literal {
            $(
                $(#[$attr:meta])*
                $field:ident = $default:expr, $min:expr, $max:expr, $label:literal;
            )*
        }
    )*) => {
        /// Physics values that can be changed while the game is running.
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub struct Tuning {
            $($( $(#[$attr])* pub $field: f32, )*)*
        }

        impl Default for Tuning {
            fn default() -> Self {
                Self { $($( $field: $default, )*)* }
            }
        }

        impl Tuning {
            /// Every tunable, in panel order. Borrows each field mutably, which
            /// is what lets one list drive the sliders and the save file alike.
            pub fn fields(&mut self) -> Vec<TuningField<'_>> {
                vec![$($(
                    TuningField {
                        group: $group,
                        label: $label,
                        name: stringify!($field),
                        min: $min,
                        max: $max,
                        value: &mut self.$field,
                    },
                )*)*]
            }
        }
    };
}

tuning! {
    // Defaults here are not guesses. Anything that governs stability was swept
    // against `--bench`, a fleet of autopilot buggies driving real terrain, and
    // checked on seeds the sweep never saw. Between the geometry fix and these
    // values the fleet went from a crash every 8 seconds to one every 35 to 48,
    // and from 67% of the time upright to 95%, covering the same ground.
    "Chassis" {
        /// Deliberately stronger than Earth: the classic arcade trick for
        /// keeping jumps snappy without making the car float.
        gravity = 19.0, 9.0, 30.0, "gravity";
        mass = 800.0, 400.0, 1600.0, "mass kg";
        /// Resistance to being spun about any axis, over the bare box figure.
        /// The failure it prevents is tripping over the nose on a landing, and
        /// it turned out to be the single most effective value in the fleet
        /// benchmark - a car that resists starting a tumble mostly does not
        /// finish one.
        inertia_scale = 2.40, 0.8, 3.5, "inertia";
        /// Quadratic aerodynamic drag, `F = -drag * v * |v|`.
        drag = 0.75, 0.0, 3.0, "aero drag";
        angular_damping_ground = 2.2, 0.0, 8.0, "damp: ground";
        angular_damping_air = 3.0, 0.0, 6.0, "damp: air";
    }

    "Suspension" {
        /// Mount to wheel centre at full extension.
        suspension_rest = 0.60, 0.30, 0.90, "rest len m";
        /// Travel is bounded by ground clearance: the tyre has to reach further
        /// down than the floor pan does, or the buggy beaches itself.
        suspension_travel = 0.40, 0.15, 0.60, "travel m";
        suspension_stiffness = 46_000.0, 10_000.0, 120_000.0, "spring N/m";
        /// Under-damped on purpose - this is where the bounce comes from.
        suspension_damp_bump = 5_000.0, 200.0, 12_000.0, "bump";
        /// Higher than bump, so the wheels do not fly off crests.
        suspension_damp_rebound = 4_100.0, 200.0, 14_000.0, "rebound";
        bump_stop_stiffness = 260_000.0, 50_000.0, 600_000.0, "bump stop";
        /// Couples the wheels on an axle. Without it a soft spring rate lets
        /// the body flop over in corners - but too stiff is worse than too
        /// soft, because a bar that is too strong transfers load onto the
        /// outside pair and levers the inside wheels off the ground. The fleet
        /// benchmark is clear about this: doubling this value from here roughly
        /// triples the crash rate.
        anti_roll = 15_000.0, 0.0, 60_000.0, "anti-roll";
    }

    "Tyres" {
        /// Peak friction coefficient. Grip is this against the wheel's live
        /// suspension load, so weight transfer follows for free.
        tyre_grip = 1.45, 0.4, 2.5, "grip (mu)";
        /// Cornering stiffness: lateral force per radian of slip angle, as a
        /// multiple of the wheel's load. This is the slope of the grip curve -
        /// how hard the tyre bites as it starts to slide - and at the default it
        /// reaches full grip at about seven degrees of slip, like a real tyre.
        cornering_stiffness = 18.0, 2.0, 30.0, "cornering stiff";
        /// Share of the friction circle lateral grip may claim before any is
        /// left for drive or braking. Splitting the circle evenly instead lets a
        /// bootful of throttle eat the grip the tyre needs to hold its line.
        lateral_priority = 0.75, 0.3, 1.0, "lateral priority";
        /// Below walking pace slip angle is meaningless, and the tyre simply
        /// cancels sideways velocity instead. This is how hard it does that.
        lateral_stiffness = 0.75, 0.2, 1.5, "low-speed grip";
        water_grip_scale = 0.35, 0.05, 1.0, "grip: water";
    }

    "Drivetrain" {
        /// Total drive force at zero speed, shared across the driven wheels.
        /// Total rather than per wheel so the number keeps its meaning however
        /// the drive is split. Sized against the strong gravity: too little and
        /// hills become dead ends.
        engine_force = 15_000.0, 2_000.0, 40_000.0, "drive N (total)";
        top_speed = 46.0, 15.0, 90.0, "top speed";
        reverse_force = 1_200.0, 200.0, 6_000.0, "reverse N";
        brake_force = 6_500.0, 1_000.0, 20_000.0, "brake N";
        rolling_resistance = 220.0, 0.0, 1_500.0, "roll. resist";
    }

    "Boost" {
        boost_force_scale = 2.2, 1.0, 5.0, "force x";
        boost_speed_scale = 1.35, 1.0, 2.5, "speed x";
        boost_drain = 0.32, 0.05, 1.5, "drain /s";
        boost_recharge = 0.17, 0.02, 1.0, "recharge /s";
        boost_recharge_delay = 0.8, 0.0, 5.0, "delay s";
        /// Will not light below this, so it cannot stutter on empty.
        boost_minimum = 0.10, 0.0, 0.5, "min charge";
    }

    "Steering" {
        max_steer = 0.50, 0.15, 1.2, "max lock";
        /// Fraction of full lock still available at top speed. Full lock at
        /// 40 m/s would be an instant spin.
        steer_speed_falloff = 0.32, 0.05, 1.0, "lock at Vmax";
        /// Radians per second the rack can move. This is steering weight.
        steer_rate = 3.6, 0.5, 12.0, "rack rate";
    }

    "Airborne" {
        /// Generous on purpose: a jump you cannot correct is a jump you crash.
        air_pitch = 11.0, 0.0, 30.0, "pitch auth";
        air_roll = 12.0, 0.0, 30.0, "roll auth";
        air_yaw = 2.0, 0.0, 15.0, "yaw auth";
        /// Seconds off the ground before the driver gets attitude control.
        ///
        /// Not zero, and this matters more than it looks: with a deliberately
        /// bouncy suspension all four wheels leave the ground constantly on
        /// rough going, and without a delay every one of those moments turns the
        /// steering into a roll command. The car then lands sideways. Long
        /// enough to ignore bumps, short enough to catch a real jump.
        air_control_delay = 0.35, 0.0, 1.5, "control delay s";
        /// Passive righting towards level with no input at all.
        air_self_right = 3.4, 0.0, 12.0, "self-right";
        /// Self-righting is scaled to this while the driver is on the controls,
        /// so it assists rather than fights them.
        air_self_right_with_input = 0.30, 0.0, 1.0, "sr w/ input";
        /// Aims the chassis at the slope it is about to land on.
        landing_assist = 7.0, 0.0, 20.0, "land assist";
        landing_assist_height = 12.0, 0.0, 40.0, "assist range";
        /// Stops an input winding up a spin that outlives it.
        air_input_damping = 2.6, 0.0, 10.0, "input damp";
    }

    "Body contact" {
        body_collision_stiffness = 220_000.0, 50_000.0, 600_000.0, "penalty k";
        body_collision_damping = 9_000.0, 0.0, 30_000.0, "penalty c";
        /// Low on purpose: a high value plants the nose on touchdown and levers
        /// the whole car over it.
        body_collision_friction = 0.26, 0.0, 1.5, "scrape mu";
    }

    "Race" {
        /// Autopilot buggies that lap the course alongside the player, each in
        /// its own random colour. Rounded to the nearest whole car.
        cpu_driver_count = 5.0, 0.0, 12.0, "CPU drivers";
        /// Which car the race is run in, the player's and the fleet's alike:
        /// an index into `carmodel::Car::ALL`, chosen on the options screen.
        car = 0.0, 0.0, 1.0, "car";
    }

    "Sky" {
        /// Degrees above the horizon. Real sun elevations run from a sliver
        /// above the horizon at sunrise to overhead at noon; this stays out of
        /// the extremes where the shadow volume and the flare stop looking
        /// right, but still spans everything from a low, warm evening light to
        /// a high, blue midday one.
        sun_elevation = 34.0, 6.0, 80.0, "elevation deg";
        /// Compass heading the sun sits at, 0 pointing along +Z.
        sun_azimuth = 63.0, 0.0, 360.0, "azimuth deg";
    }

    "Water" {
        /// Above 1, so a submerged buggy rises and floats where it can still be
        /// driven. Below 1 it sinks and stays there.
        water_buoyancy = 1.45, 0.5, 3.0, "buoyancy x";
        water_drag_linear = 260.0, 0.0, 3_000.0, "drag linear";
        water_drag_quadratic = 45.0, 0.0, 400.0, "drag quad";
        /// Vertical only. Buoyancy is a stiff spring, and without this the
        /// buggy bobs like a cork for the best part of a minute.
        water_heave_damping = 4_500.0, 0.0, 20_000.0, "heave damp";
    }

    "World (next world)" {
        /// How big the world's natural features are - see
        /// `world::WorldScale`, whose `GRAND` preset these defaults match.
        /// Baked in when a world is generated, so a change shows on the next
        /// new seed, not the one being driven. `--world` and `--world-scale`
        /// on the command line override every one of them.
        world_biome_size = 2.5, 0.25, 8.0, "province size x";
        world_mountain_height = 380.0, 0.0, 2_000.0, "mountain m";
        world_mountain_width = 1_100.0, 100.0, 6_000.0, "ridge spacing m";
        world_basin_relief = 95.0, 0.0, 400.0, "basin relief m";
        world_basin_size = 3.0, 0.25, 10.0, "lake size x";
        /// Height and wavelength together, so grades stay drivable.
        world_hill_size = 1.4, 0.25, 4.0, "hill size x";
        world_snow_line = 260.0, 0.0, 2_000.0, "snow line m";
    }

    "LOD" {
        /// Near-ring (LOD0: full tessellation, shadows, scenery) tiles kept
        /// loaded in every direction, in `CHUNK_SIZE` (64 m) units - this is
        /// the actual near/far transition distance: everything past this
        /// radius is the coarse far ring instead. Changing it clears and
        /// rebuilds the near ring (and, since the far ring's own exclusion
        /// boundary is defined against this radius live - see
        /// `chunks::ChunkSpec::lod1_tuned` - the far ring too), the same
        /// one-time pause a seed change causes. Raising it a lot still costs
        /// real frame time despite the frustum cull both rings get at draw
        /// time (see `chunks::ChunkCache::meshes_visible`): a near-ring tile
        /// carries full tessellation and scenery, far more expensive per
        /// tile than the far ring's coarse, scenery-free ones - check
        /// `--render-bench` after a large change.
        near_view_radius = 7.0, 2.0, 10.0, "near dist (tiles)";
        /// How far from the streaming centre, in metres, scenery (trees,
        /// rocks, shrubs) is still scattered - see
        /// `chunks::ChunkSpec::scenery_radius`. Independent of
        /// `near_view_radius`: terrain can stay fully tessellated well past
        /// where decorations stop, so a lower-end machine (or just a
        /// preference for open sightlines) can thin out scenery without
        /// coarsening the ground itself. Defaults to comfortably past
        /// `near_view_radius`'s own default reach (7 tiles x `CHUNK_SIZE` =
        /// 448 m), so decorations fill the near ring exactly as before this
        /// slider existed; pull it in for a real perf or visual-clutter win.
        /// Changes are picked up gradually, a handful of tiles a frame, not
        /// a full rebuild.
        scenery_view_radius = 500.0, 0.0, 640.0, "scenery dist m";
        /// How far trees are still drawn, in metres - past the near ring as
        /// stand-ins of a few triangles each on the far ring's tiles, where
        /// the same scatter would stand the real ones (see
        /// `chunks::ChunkSpec::tree_radius`). Too short to reach past the
        /// near ring it counts as off - see `Tuning::tree_radius` - and
        /// trees then stop with the rest of the scenery.
        far_tree_radius = 2_200.0, 0.0, 4_000.0, "tree dist m";
        /// Far-ring tiles kept loaded in every direction, in `FAR_TILE_SIZE`
        /// (512 m) units - this is what "view distance" actually means past
        /// LOD0's own short radius. Doubled from the far ring's original
        /// launch default (6) now that the LOD0/LOD1 seam holds up at
        /// distance - see `chunks::ChunkSpec::height_bias_steepness_scale`.
        /// Changing this clears and rebuilds the far ring, same as a seed
        /// change - expect one visible pause right after dragging it.
        far_view_radius = 12.0, 3.0, 24.0, "view dist (tiles)";
        /// Flat metres the far ring's coarse mesh sits below its true
        /// height, before the steepness scaling below - see
        /// `chunks::ChunkSpec::height_bias`. The rings are cut to fit each
        /// other rather than overlapped, so this only matters where a near
        /// tile has not arrived yet; the near ring sinks by it as it morphs
        /// into the far one, so it is kept small.
        far_height_bias = 0.5, 0.0, 10.0, "seam bias m";
        /// Extra bias on top of the flat one above, scaled by local
        /// steepness (0 flat, full value at a vertical wall) - see
        /// `chunks::ChunkSpec::height_bias_steepness_scale`. Too low and the
        /// far ring's coarse geometry can show through a steep slope for
        /// the moment a near tile is still streaming in.
        far_height_bias_steep = 8.0, 0.0, 60.0, "seam bias (steep)";
    }

    "Shadows" {
        /// Half-width, in metres, of the ground the dynamic shadow map
        /// covers around the shadow focus (just ahead of the buggy) - see
        /// `gfx::Renderer::shadow_pass`. The texture resolution is fixed, so
        /// raising this spends the same texel budget over more ground:
        /// shadows reach further out but get visibly coarser-edged up close.
        /// Lowering it sharpens nearby shadows at the cost of a shorter
        /// shadow "horizon," most noticeable on decorations and terrain
        /// features near the edge of the volume, which pop into (or out of)
        /// shadow as it slides.
        shadow_distance = 85.0, 30.0, 250.0, "shadow dist m";
    }

    "Fog" {
        /// Distance the haze starts creeping in, in metres.
        /// Pushed out with the world's scale: at 250 m the haze swallowed a
        /// mountain range before the near ring had even ended.
        fog_near = 700.0, 40.0, 3_000.0, "fog near m";
        /// Distance the world is fully hidden by, in metres. Kept inside the
        /// far ring's actual loaded radius by `config::clamp_fog_range`
        /// (`far_view_radius`, not the old fixed constant) so a tile
        /// streaming in at the edge of the world is already invisible rather
        /// than popping into view mid-frame. The slider's range covers the
        /// far ring's doubled default reach (`far_view_radius` = 12 tiles,
        /// ~5.6 km); the default sits just inside it, so mountain ranges
        /// kilometres away (see `world::WorldScale`) still stand on the
        /// horizon instead of drowning in haze.
        fog_far = 5_200.0, 120.0, 6_000.0, "fog far m";
    }
}

impl Tuning {
    /// The world scale the next generated world should use: the panel's
    /// "World" group, unless the command line set one.
    pub fn world_scale(&self) -> crate::world::WorldScale {
        crate::world::WorldScale::active_or(
            crate::world::WorldScale {
                biome_size: self.world_biome_size,
                mountain_height: self.world_mountain_height,
                mountain_width: self.world_mountain_width,
                basin_relief: self.world_basin_relief,
                basin_size: self.world_basin_size,
                hill_size: self.world_hill_size,
                snow_line: self.world_snow_line,
            }
            .sanitised(),
        )
    }

    /// How far trees are carried on the far ring, or `0` for not at all -
    /// see `far_tree_radius`.
    ///
    /// Trees shrink away some way short of that distance (a far tile's
    /// half-diagonal and a margin: `chunks::tree_fade`). Unless that still
    /// leaves them standing a near tile past the near ring's reach, no
    /// stand-in would ever show, and the near ring's own trees would only
    /// stop sooner than its rocks: it counts as off.
    pub fn tree_radius(&self) -> f32 {
        use crate::config::{CHUNK_SIZE, FAR_TILE_SIZE};
        let near_reach = self.near_view_radius.round() * CHUNK_SIZE;
        let (start, width) = crate::chunks::tree_fade(self.far_tree_radius, FAR_TILE_SIZE);
        if start + width < near_reach + CHUNK_SIZE {
            0.0
        } else {
            self.far_tree_radius
        }
    }

    /// The defaults on this platform. A handheld's GPU pays for every pass, so
    /// there far fewer tiles are drawn, scenery stops sooner and the shadow
    /// volume is tighter. Saved settings and the panel's reset both use these.
    fn platform_default() -> Self {
        let mut tuning = Self::default();
        if cfg!(target_os = "android") {
            tuning.handheld();
        }
        tuning
    }

    /// The draw distances a handheld gets - see [`Self::platform_default`].
    fn handheld(&mut self) {
        self.near_view_radius = 4.0;
        self.scenery_view_radius = 230.0;
        self.far_view_radius = 8.0;
        self.far_tree_radius = 0.0;
        self.shadow_distance = 55.0;
    }

    /// Loads a saved set, falling back to the defaults for anything missing so
    /// a file written by an older build still works.
    pub fn load() -> Self {
        let mut tuning = Self::platform_default();
        let Ok(text) = fs::read_to_string(path()) else {
            return tuning;
        };

        let saved: Vec<(String, f32)> = text
            .lines()
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let (name, value) = (parts.next()?, parts.next()?);
                Some((name.to_string(), value.parse().ok()?))
            })
            .collect();

        // An older file holds the old defaults for whatever has been
        // retuned since, and would pin them there for good. Its values for
        // those are dropped, once; the next save writes the current header,
        // so later edits stick.
        let first_line = text.lines().next();
        let version = VERSIONS
            .iter()
            .position(|(header, _)| Some(*header) == first_line)
            .map_or(0, |index| index + 1);
        let retuned_since = |name: &str| {
            VERSIONS[version..]
                .iter()
                .any(|(_, fields)| fields.contains(&name))
        };
        for field in tuning.fields() {
            if retuned_since(field.name) {
                continue;
            }
            if let Some((_, value)) = saved.iter().find(|(name, _)| name == field.name) {
                if value.is_finite() {
                    *field.value = *value;
                }
            }
        }
        tuning
    }

    pub(crate) fn save(&mut self) {
        let mut text = format!("{HEADER}\n");
        for field in self.fields() {
            text.push_str(&format!("{} {}\n", field.name, field.value));
        }
        if let Err(error) = fs::write(path(), text) {
            eprintln!("could not write {}: {error}", path().display());
        }
    }
}

fn path() -> PathBuf {
    crate::storage::data_path(FILE_NAME)
}

#[cfg(test)]
mod tests;
