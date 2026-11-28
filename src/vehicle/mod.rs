//! Rigid-body buggy simulation.
//!
//! The buggy is a single rigid body (position, orientation, linear and angular
//! velocity) with four independent raycast wheels. Every force - suspension,
//! tyre grip, drive, drag, body impacts - is applied at a world-space point, and
//! the resulting torque about the centre of mass is what makes the thing lean,
//! squat under power and pitch over crests. Nothing about the pose is faked.
//!
//! Per fixed step, for each wheel:
//!
//! 1. Cast a ray down the strut axis against the heightfield to find the
//!    contact point and how far the spring is compressed.
//! 2. Turn that compression (plus its rate of change) into a suspension force
//!    along the ground normal. That force doubles as the wheel's vertical load.
//! 3. Build a tyre frame on the contact plane and work out the longitudinal and
//!    lateral forces needed this step, then clip the pair to a friction circle
//!    sized by `mu * load`. Exceeding the circle *is* wheelspin and sliding -
//!    there is no separate "drift mode".
//!
//! Because grip is proportional to live suspension load, weight transfer falls
//! out for free: braking loads the front and sharpens turn-in, power unloads it
//! and pushes wide, and a wheel in the air simply contributes nothing.
//!
//! ## Axes
//!
//! Body space is right handed with **-Z forward**, +X right and +Y up. The
//! forward axis is negative because that is what `look_at_rh` assumes: a camera
//! looking along +Z gets world +X on the *left* of the screen, which renders the
//! whole world mirrored and reverses every steering input.

use macroquad::math::{Quat, Vec2, Vec3};

use crate::config::*;
use crate::terrain::Terrain;
use crate::tuning::Tuning;
use crate::world::{biomes, road_geometry};

mod body;
mod integrate;
mod steering;
mod wheels;

/// Surface class of the biome archetype whose ground is the least willing
/// to hold a tyre - wetland, marsh underfoot rather than the mesa/savannah/
/// dune/alpine/boreal ground the buggy otherwise drives on everywhere.
const WETLAND_SURFACE_CLASS: u8 = biomes::ARCHETYPES[biomes::WETLAND].surface_class;

/// Multiplier on [`Tuning::tyre_grip`] for whatever [`Terrain::surface_class`]
/// reports under a wheel's contact point - the water scale just above this
/// function's own call site is the existing hook this follows (#33's own
/// framing): one more field lookup, keyed off the same per-wheel contact
/// point rather than a second raycast or anything expensive.
///
/// A road corridor (any of `road_geometry`'s `ROAD_*` classes - flat, cut,
/// fill or a bridge deck all drive the same once you're on them) grips
/// noticeably better than open ground: it's the whole reason a road gets
/// built rather than just driving cross-country, and this is what makes a
/// lap along the network measurably faster and easier to hold a line on
/// than the same route off it, per the issue's own acceptance test.
/// Wetland is the one archetype that should feel noticeably worse - soft,
/// waterlogged ground - so the drop at a road's own verge (gravel to
/// marsh) reads as sudden rather than merely gradual. Every other biome
/// archetype (and bare, unclaimed ground) stays at the tuning panel's own
/// baseline grip, `1.0` - this hook is for surfaces that are distinctly
/// better or worse than "ordinary," not a full per-biome grip table
/// nothing has asked for yet.
fn grip_scale_for_surface(surface: u8) -> f32 {
    match surface {
        road_geometry::ROAD_FLAT
        | road_geometry::ROAD_CUT
        | road_geometry::ROAD_FILL
        | road_geometry::ROAD_BRIDGE => 1.35,
        WETLAND_SURFACE_CLASS => 0.75,
        _ => 1.0,
    }
}

/// Multiplier on [`Tuning::rolling_resistance`] for the surface under a
/// wheel - a packed road corridor drags less than open ground the same way
/// a real sealed or graded surface does, which is the other half (grip
/// alone only makes a road easier to *hold*, not faster to *cross*) of "a
/// lap driven along the network is measurably faster than the same route
/// cross-country." Wetland drags more, for the same reason it grips less:
/// soft, waterlogged ground actually resists rolling through it. Applied
/// alongside [`grip_scale_for_surface`] at the same call site, the same
/// per-wheel surface lookup feeding both rather than a second one.
fn rolling_resistance_scale_for_surface(surface: u8) -> f32 {
    match surface {
        road_geometry::ROAD_FLAT
        | road_geometry::ROAD_CUT
        | road_geometry::ROAD_FILL
        | road_geometry::ROAD_BRIDGE => 0.6,
        WETLAND_SURFACE_CLASS => 1.6,
        _ => 1.0,
    }
}

/// Where a wheel lives on the chassis and what it is allowed to do.
#[derive(Clone, Copy)]
pub struct WheelSpec {
    /// Strut mount point in body space.
    pub mount: Vec3,
    pub steered: bool,
    pub driven: bool,
}

/// Per-wheel state, kept between steps for damping and for the renderer.
#[derive(Clone, Copy)]
pub struct Wheel {
    pub spec: WheelSpec,
    /// Distance from mount to wheel centre, at most `tuning.suspension_rest`.
    pub suspension_length: f32,
    /// How far the spring is compressed, in metres.
    pub compression: f32,
    pub grounded: bool,
    pub contact_point: Vec3,
    pub contact_normal: Vec3,
    /// Suspension force magnitude this step, i.e. the vertical tyre load.
    pub load: f32,
    /// How far past the friction circle the tyre was asked to go, 0 to 1.
    pub slip: f32,
    /// Rolling angle, for drawing the wheel spinning.
    pub spin: f32,
    pub in_water: bool,
    /// Surface class under the contact point - see [`Terrain::surface_class`]
    /// and [`grip_scale_for_surface`].
    pub surface: u8,
}

impl Wheel {
    fn new(spec: WheelSpec) -> Self {
        Self {
            spec,
            suspension_length: Tuning::default().suspension_rest,
            compression: 0.0,
            grounded: false,
            contact_point: Vec3::ZERO,
            contact_normal: Vec3::Y,
            load: 0.0,
            slip: 0.0,
            spin: 0.0,
            in_water: false,
            surface: 0,
        }
    }

    /// Wheel centre in world space, given the current chassis pose.
    pub fn centre(&self, pos: Vec3, rot: Quat) -> Vec3 {
        pos + rot * (self.spec.mount - Vec3::Y * self.suspension_length)
    }
}

/// Driver inputs for one step, all normalised.
#[derive(Clone, Copy, Default)]
pub struct Controls {
    /// -1 (full reverse / brake) to 1 (full throttle).
    pub throttle: f32,
    /// -1 (left) to 1 (right).
    pub steer: f32,
    pub handbrake: bool,
    /// Nose up/down request while airborne, -1 to 1.
    pub air_pitch: f32,
    pub boost: bool,
}

pub struct Vehicle {
    pub pos: Vec3,
    pub vel: Vec3,
    pub rot: Quat,
    /// Angular velocity in world space, rad/s.
    pub ang_vel: Vec3,
    pub wheels: [Wheel; 4],
    /// Smoothed steering rack angle, radians.
    pub steer_angle: f32,
    /// Seconds spent upside down or wedged, used to trigger a recovery.
    stuck_for: f32,
    /// Seconds since the last wheel left the ground, used to hold off air
    /// control until the buggy is genuinely airborne rather than merely bouncing.
    airborne_for: f32,
    /// Largest impact this step, in m/s. Read by the HUD and effects.
    pub last_impact: f32,
    /// Set for one step when the vehicle auto-recovered.
    pub recovered: bool,
    /// Last place the buggy was demonstrably in good shape - upright, on its
    /// wheels, well inland - as a position and heading. Recoveries go back here
    /// rather than to wherever the trouble happened.
    safe_spot: Option<(Vec3, f32)>,
    /// How much of the hull is under water, 0 to 1.
    pub submersion: f32,
    /// Seconds spent mostly submerged, for the drowning recovery.
    submerged_for: f32,
    /// Where a recovery should put the buggy instead of its last safe spot:
    /// on a road race, back on the track (see `Course::track_spot`), kept up
    /// to date by whoever drives it.
    pub respawn_at: Option<(Vec2, f32)>,
    /// Boost charge remaining, 0 to 1.
    pub boost: f32,
    /// True while the boost is actually delivering power.
    pub boosting: bool,
    /// Seconds since the boost was last used, for the recharge delay.
    since_boost: f32,
}

impl Vehicle {
    pub fn new(pos: Vec3, heading: f32) -> Self {
        let wheelbase = 1.42;
        // Half-track and mount height together set the rollover threshold:
        // `track / (height of the centre of mass above the contact patch)`, in
        // g. That has to stay above the tyre's mu or the buggy tips before it
        // slides, and every hard corner ends on its roof. At these values the
        // threshold is about 1.7 g against a grip limit of 1.45.
        let track = 0.95;
        let mount_y = 0.38;
        let specs = [
            // Front left, front right, rear left, rear right. Forward is -Z, so
            // the front axle sits at negative z.
            WheelSpec {
                mount: Vec3::new(-track, mount_y, -wheelbase),
                steered: true,
                driven: true,
            },
            WheelSpec {
                mount: Vec3::new(track, mount_y, -wheelbase),
                steered: true,
                driven: true,
            },
            WheelSpec {
                mount: Vec3::new(-track, mount_y, wheelbase),
                steered: false,
                driven: true,
            },
            WheelSpec {
                mount: Vec3::new(track, mount_y, wheelbase),
                steered: false,
                driven: true,
            },
        ];

        Self {
            pos,
            vel: Vec3::ZERO,
            rot: Quat::from_rotation_y(heading),
            ang_vel: Vec3::ZERO,
            wheels: specs.map(Wheel::new),
            steer_angle: 0.0,
            stuck_for: 0.0,
            airborne_for: 0.0,
            last_impact: 0.0,
            recovered: false,
            safe_spot: None,
            submersion: 0.0,
            submerged_for: 0.0,
            respawn_at: None,
            boost: 1.0,
            boosting: false,
            since_boost: Tuning::default().boost_recharge_delay,
        }
    }

    /// Body-space diagonal inertia tensor.
    ///
    /// Derived rather than stored, so mass and inertia scale can be changed from
    /// the tuning panel and take effect on the next step. Solid-box inertia
    /// about each principal axis, padded out because a real chassis carries its
    /// mass towards the corners.
    fn inertia(tuning: &Tuning) -> Vec3 {
        let size = CHASSIS_HALF * 2.0;
        let k = tuning.mass / 12.0 * tuning.inertia_scale;
        Vec3::new(
            k * (size.y * size.y + size.z * size.z),
            k * (size.x * size.x + size.z * size.z),
            k * (size.x * size.x + size.y * size.y),
        )
    }

    pub fn forward(&self) -> Vec3 {
        self.rot * Vec3::NEG_Z
    }

    /// Rotation applied to the steered wheels.
    ///
    /// [`Vehicle::steer_angle`] is positive for a right-hand turn. Turning the
    /// nose (-Z) towards the right (+X) is a *negative* rotation about +Y by the
    /// right-hand rule, hence the sign. Shared with the renderer so the wheels
    /// are drawn pointing where they actually push.
    pub fn steer_rotation(&self) -> Quat {
        Quat::from_rotation_y(-self.steer_angle)
    }

    pub fn up(&self) -> Vec3 {
        self.rot * Vec3::Y
    }

    pub fn right(&self) -> Vec3 {
        self.rot * Vec3::X
    }

    pub fn speed(&self) -> f32 {
        self.vel.length()
    }

    /// Signed speed along the chassis forward axis.
    pub fn forward_speed(&self) -> f32 {
        self.vel.dot(self.forward())
    }

    pub fn grounded_wheels(&self) -> usize {
        self.wheels.iter().filter(|w| w.grounded).count()
    }

    pub fn airborne(&self) -> bool {
        self.grounded_wheels() == 0
    }

    /// Puts the buggy back on its wheels somewhere it can actually drive from.
    ///
    /// Prefers the last remembered safe spot. Recovering in place is what makes
    /// water unrecoverable: the nearest shore to a pool you crashed into is the
    /// bank that fed you in, and you slide straight back down it.
    pub fn reset(&mut self, terrain: &Terrain) {
        if let Some(spot) = self.respawn_at {
            self.place(terrain, spot.0, spot.1);
            return;
        }
        let (position, heading) = match self.safe_spot {
            Some((position, heading)) => (position, heading),
            None => {
                // Nothing remembered yet - very early in a run. Fall back to
                // walking out to dry land from wherever we are, keeping the
                // current facing.
                let facing = self.forward();
                let flat = Vec3::new(facing.x, 0.0, facing.z);
                let heading = if flat.length_squared() > 1e-4 {
                    heading_towards(flat.x, flat.z)
                } else {
                    0.0
                };
                let dry = terrain.nearest_dry_land(self.pos.x, self.pos.z);
                (Vec3::new(dry.x, 0.0, dry.y), heading)
            }
        };

        self.place(terrain, Vec2::new(position.x, position.z), heading);
    }

    /// Puts the buggy down at rest at `position`, facing `heading`.
    pub fn place(&mut self, terrain: &Terrain, position: Vec2, heading: f32) {
        self.pos.x = position.x;
        self.pos.z = position.y;
        self.pos.y = terrain.height(position.x, position.y) + 1.6;

        self.rot = Quat::from_rotation_y(heading);
        self.vel = Vec3::ZERO;
        self.ang_vel = Vec3::ZERO;
        self.stuck_for = 0.0;
        self.airborne_for = 0.0;
        self.submerged_for = 0.0;
        for wheel in &mut self.wheels {
            wheel.suspension_length = Tuning::default().suspension_rest;
            wheel.compression = 0.0;
            wheel.grounded = false;
        }
    }

    /// Advances the simulation by one fixed step.
    pub fn step(&mut self, terrain: &Terrain, tuning: &Tuning, controls: Controls, dt: f32) {
        self.recovered = false;
        self.last_impact = 0.0;

        self.airborne_for = if self.airborne() {
            self.airborne_for + dt
        } else {
            0.0
        };

        self.update_steering(tuning, controls, dt);
        self.update_boost(tuning, controls, dt);

        let mut force = Vec3::new(0.0, -tuning.gravity * tuning.mass, 0.0);
        let mut torque = Vec3::ZERO;

        self.apply_suspension(terrain, tuning, dt, &mut force, &mut torque);
        self.apply_anti_roll(tuning, &mut force, &mut torque);
        self.apply_tyres(tuning, controls, dt, &mut force, &mut torque);
        self.apply_body_collision(terrain, tuning, &mut force, &mut torque);
        self.apply_drag(terrain, tuning, &mut force);
        self.apply_air_control(terrain, tuning, controls, &mut torque);

        self.integrate(tuning, force, torque, dt);
        self.update_wheel_spin(dt);
        self.remember_safe_spot(terrain);
        self.check_recovery(terrain, controls, dt);
    }
}

/// Yaw that makes [`Vehicle::forward`] point along the horizontal direction
/// `(x, z)`.
///
/// Rotating -Z about +Y by `yaw` gives `(-sin yaw, 0, -cos yaw)`, so the yaw
/// that aims it at `(x, z)` is `atan2(-x, -z)`.
pub fn heading_towards(x: f32, z: f32) -> f32 {
    (-x).atan2(-z)
}

#[cfg(test)]
mod tests;
