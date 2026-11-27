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

    // -----------------------------------------------------------------------
    // Steering
    // -----------------------------------------------------------------------

    fn update_steering(&mut self, tuning: &Tuning, controls: Controls, dt: f32) {
        // Lock is reduced with speed: full lock at 40 m/s would be an instant
        // spin, and it stops the car darting under small stick inputs.
        let speed_factor = (self.speed() / tuning.top_speed).clamp(0.0, 1.0);
        let max_steer =
            tuning.max_steer * (1.0 - (1.0 - tuning.steer_speed_falloff) * speed_factor);
        let target = controls.steer.clamp(-1.0, 1.0) * max_steer;

        // The rack moves at a finite rate, which is what gives steering weight.
        let delta =
            (target - self.steer_angle).clamp(-tuning.steer_rate * dt, tuning.steer_rate * dt);
        self.steer_angle += delta;
    }

    /// Burns or refills the boost tank.
    ///
    /// Boost only lights with wheels on the ground - it is traction, not a
    /// rocket - and the tank waits a moment before refilling so it cannot be
    /// tapped continuously.
    fn update_boost(&mut self, tuning: &Tuning, controls: Controls, dt: f32) {
        self.boosting = controls.boost
            && self.boost > tuning.boost_minimum
            && controls.throttle > 0.0
            && !self.airborne();

        if self.boosting {
            self.boost = (self.boost - tuning.boost_drain * dt).max(0.0);
            self.since_boost = 0.0;
            return;
        }

        self.since_boost += dt;
        if self.since_boost >= tuning.boost_recharge_delay {
            self.boost = (self.boost + tuning.boost_recharge * dt).min(1.0);
        }
    }

    // -----------------------------------------------------------------------
    // Suspension
    // -----------------------------------------------------------------------

    fn apply_suspension(
        &mut self,
        terrain: &Terrain,
        tuning: &Tuning,
        dt: f32,
        force: &mut Vec3,
        torque: &mut Vec3,
    ) {
        let up = self.up();
        let strut_dir = -up;
        let max_reach = tuning.suspension_rest + WHEEL_RADIUS;

        for i in 0..self.wheels.len() {
            let mount = self.pos + self.rot * self.wheels[i].spec.mount;
            let hit = raycast_terrain(terrain, mount, strut_dir, max_reach);
            let previous_length = self.wheels[i].suspension_length;

            let Some((distance, normal)) = hit else {
                // Wheel hanging in the air: let the spring extend at a finite
                // rate so the wheel visibly droops rather than snapping out.
                let wheel = &mut self.wheels[i];
                wheel.suspension_length = (wheel.suspension_length
                    + tuning.suspension_travel * 4.0 * dt)
                    .min(tuning.suspension_rest);
                wheel.compression = 0.0;
                wheel.grounded = false;
                wheel.load = 0.0;
                wheel.slip = 0.0;
                wheel.in_water = false;
                continue;
            };

            // The ray hits the ground; the wheel centre sits one radius short of
            // it, measured along the strut.
            let length = (distance - WHEEL_RADIUS).clamp(
                tuning.suspension_rest - tuning.suspension_travel,
                tuning.suspension_rest,
            );
            let compression = tuning.suspension_rest - length;
            let contact_point = mount + strut_dir * distance;

            let wheel = &mut self.wheels[i];
            wheel.suspension_length = length;
            wheel.compression = compression;
            wheel.grounded = true;
            wheel.contact_point = contact_point;
            wheel.contact_normal = normal;
            wheel.in_water = contact_point.y < WATER_LEVEL;
            wheel.surface = terrain.surface_class(contact_point.x, contact_point.z);

            // Spring, with a progressive bump stop over the last stretch of
            // travel so bottoming out is firm instead of a hard stop.
            let mut magnitude = tuning.suspension_stiffness * compression;
            let bump_stop_start = tuning.suspension_travel * 0.85;
            if compression > bump_stop_start {
                magnitude += tuning.bump_stop_stiffness * (compression - bump_stop_start);
            }

            // Damper. The rate of compression comes from the strut length
            // change, which already folds in both body motion and terrain shape.
            let velocity = (previous_length - length) / dt;
            let damping = if velocity > 0.0 {
                tuning.suspension_damp_bump
            } else {
                tuning.suspension_damp_rebound
            };
            let magnitude = (magnitude + damping * velocity).max(0.0);

            // Push along the ground normal rather than the strut axis, scaled by
            // how obliquely the strut meets the ground. On a slope this is what
            // makes the buggy hug the surface instead of skating across it.
            let obliquity = normal.dot(up).clamp(0.15, 1.0);
            let load = magnitude * obliquity;
            wheel.load = load;

            let applied = normal * load;
            let arm = contact_point - self.pos;
            *force += applied;
            *torque += arm.cross(applied);
        }
    }

    /// Couples the wheels on each axle so the body resists rolling. Without it
    /// a soft, bouncy spring rate makes the buggy flop over in corners.
    fn apply_anti_roll(&mut self, tuning: &Tuning, force: &mut Vec3, torque: &mut Vec3) {
        for (left, right) in [(0usize, 1usize), (2, 3)] {
            let difference = self.wheels[left].compression - self.wheels[right].compression;
            if difference.abs() < 1e-4 {
                continue;
            }
            let magnitude = difference * tuning.anti_roll;
            let up = self.up();

            for (index, sign) in [(left, -1.0f32), (right, 1.0f32)] {
                if !self.wheels[index].grounded {
                    continue;
                }
                let applied = up * (magnitude * sign);
                let arm = self.wheels[index].contact_point - self.pos;
                *force += applied;
                *torque += arm.cross(applied);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Tyres
    // -----------------------------------------------------------------------

    fn apply_tyres(
        &mut self,
        tuning: &Tuning,
        controls: Controls,
        dt: f32,
        force: &mut Vec3,
        torque: &mut Vec3,
    ) {
        /// Forward speed the slip angle is measured against near standstill, so
        /// the ratio cannot blow up as the car stops.
        const SLIP_REFERENCE_SPEED: f32 = 3.0;
        /// Speed by which the tyre is fully on the slip-angle model.
        const SLIP_BLEND_SPEED: f32 = 5.0;

        let forward_speed = self.forward_speed();
        let driven = self.wheels.iter().filter(|w| w.spec.driven).count().max(1) as f32;

        // Throttle above zero drives; below zero it brakes until stopped, then
        // becomes reverse - the familiar single-axis arcade control.
        let (throttle, brake) = if controls.throttle >= 0.0 {
            (controls.throttle, 0.0)
        } else if forward_speed > 1.0 {
            (0.0, -controls.throttle)
        } else {
            (controls.throttle, 0.0)
        };

        for i in 0..self.wheels.len() {
            if !self.wheels[i].grounded {
                continue;
            }

            let wheel = self.wheels[i];
            let normal = wheel.contact_normal;

            // Tyre frame: the wheel heading projected onto the contact plane.
            let steer = if wheel.spec.steered {
                self.steer_rotation()
            } else {
                Quat::IDENTITY
            };
            let heading = self.rot * (steer * Vec3::NEG_Z);
            let forward = (heading - normal * heading.dot(normal)).normalize_or_zero();
            if forward.length_squared() < 0.5 {
                continue; // Degenerate: wheel plane parallel to the ground normal.
            }
            let right = normal.cross(forward);

            let arm = wheel.contact_point - self.pos;
            let contact_velocity = self.vel + self.ang_vel.cross(arm);
            let v_forward = contact_velocity.dot(forward);
            let v_lateral = contact_velocity.dot(right);

            // Effective mass this tyre is holding up, straight from its load.
            let share = (wheel.load / tuning.gravity).max(1.0);

            // --- Longitudinal ---------------------------------------------
            let drive = if !wheel.spec.driven {
                0.0
            } else if throttle >= 0.0 {
                // Pull tails off to zero at top speed, mimicking a torque curve
                // running out of revs. Boost raises both the force and the speed
                // that force is available up to.
                let (force, ceiling) = if self.boosting {
                    (
                        tuning.engine_force * tuning.boost_force_scale,
                        tuning.top_speed * tuning.boost_speed_scale,
                    )
                } else {
                    (tuning.engine_force, tuning.top_speed)
                };
                let headroom = (1.0 - (v_forward / ceiling).clamp(0.0, 1.0)).powf(1.3);
                throttle * force / driven * headroom
            } else {
                throttle.abs() * -tuning.reverse_force / driven
            };

            // Braking and rolling resistance are modelled as a retarding force
            // capped at whatever it takes to actually stop the wheel this step,
            // so brakes never push the car backwards.
            let handbrake_here = controls.handbrake && !wheel.spec.steered;
            let brake_capacity = if handbrake_here {
                tuning.brake_force
            } else {
                brake * tuning.brake_force
                    + tuning.rolling_resistance
                        * rolling_resistance_scale_for_surface(wheel.surface)
            };
            let stopping = (-v_forward * share / dt).clamp(-brake_capacity, brake_capacity);
            let f_long = drive + stopping;

            // --- Lateral ---------------------------------------------------
            // Two regimes, blended by speed. At pace the tyre follows a slip
            // angle curve: force builds with how far sideways the wheel is
            // pointing relative to where it is going, which gives a progressive
            // approach to the limit. That linear region is what a car feels like
            // when it has grip - simply cancelling sideways velocity and
            // clipping the result, as this did before, is either fully stuck or
            // fully sliding with nothing in between.
            //
            // Near standstill slip angle is meaningless, being a ratio against
            // forward speed, so the tyre falls back to cancelling the sideways
            // velocity outright. That is what stops a parked car creeping.
            let reference_speed = v_forward.abs().max(SLIP_REFERENCE_SPEED);
            let slip_angle = (v_lateral / reference_speed).atan();
            let by_slip_angle = -slip_angle * tuning.cornering_stiffness * wheel.load;
            let by_cancellation = -v_lateral * share / dt * tuning.lateral_stiffness;
            let blend = (v_forward.abs() / SLIP_BLEND_SPEED).clamp(0.0, 1.0);
            let f_lat = by_slip_angle * blend + by_cancellation * (1.0 - blend);

            // --- Friction circle -------------------------------------------
            let mut mu = tuning.tyre_grip;
            if wheel.in_water {
                mu *= tuning.water_grip_scale;
            }
            mu *= grip_scale_for_surface(wheel.surface);
            if handbrake_here {
                // Locked rears break traction sideways: that is the drift.
                mu *= 0.55;
            }
            let limit = mu * wheel.load;

            // Lateral gets first call on the circle, up to its priority share;
            // drive and braking take what is left. Scaling both in proportion
            // instead - which is the obvious thing to do, and what this did -
            // means a bootful of throttle consumes exactly the grip the tyre
            // needs to hold its line, so the car spins the moment it is asked to
            // both accelerate and turn.
            let lateral_cap = limit * tuning.lateral_priority;
            let f_lat_final = f_lat.clamp(-lateral_cap, lateral_cap);
            let longitudinal_cap = (limit * limit - f_lat_final * f_lat_final).max(0.0).sqrt();
            let f_long_final = f_long.clamp(-longitudinal_cap, longitudinal_cap);

            // How much of what the tyre was asked for it could not deliver.
            let demand = (f_long * f_long + f_lat * f_lat).sqrt();
            let delivered = (f_long_final * f_long_final + f_lat_final * f_lat_final).sqrt();
            self.wheels[i].slip = if demand > 1e-3 {
                (1.0 - delivered / demand).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (f_long, f_lat) = (f_long_final, f_lat_final);

            let applied = forward * f_long + right * f_lat;
            *force += applied;
            *torque += arm.cross(applied);
        }
    }

    // -----------------------------------------------------------------------
    // Body against the ground
    // -----------------------------------------------------------------------

    /// Penalty forces at the chassis corners. This is what stops the body from
    /// sinking into a hillside when the suspension has run out of travel, and
    /// what makes a nose-first landing dig in and scrub off speed.
    fn apply_body_collision(
        &mut self,
        terrain: &Terrain,
        tuning: &Tuning,
        force: &mut Vec3,
        torque: &mut Vec3,
    ) {
        let h = CHASSIS_HALF;
        let corners = [
            Vec3::new(-h.x, -h.y, -h.z),
            Vec3::new(h.x, -h.y, -h.z),
            Vec3::new(-h.x, -h.y, h.z),
            Vec3::new(h.x, -h.y, h.z),
            Vec3::new(-h.x, h.y, -h.z),
            Vec3::new(h.x, h.y, -h.z),
            Vec3::new(-h.x, h.y, h.z),
            Vec3::new(h.x, h.y, h.z),
        ];

        for corner in corners {
            let world = self.pos + self.rot * (CHASSIS_CENTRE + corner);
            let penetration = terrain.height(world.x, world.z) - world.y;
            if penetration <= 0.0 {
                continue;
            }

            let normal = terrain.normal(world.x, world.z);
            let arm = world - self.pos;
            let contact_velocity = self.vel + self.ang_vel.cross(arm);
            let approach = contact_velocity.dot(normal);

            self.last_impact = self.last_impact.max(-approach);

            // Spring out of the ground, damping only while still moving in.
            let mut magnitude = tuning.body_collision_stiffness * penetration;
            if approach < 0.0 {
                magnitude += tuning.body_collision_damping * -approach;
            }

            // Scrape: friction against the sliding part of the contact velocity.
            let tangential = contact_velocity - normal * approach;
            let scrape =
                -tangential.normalize_or_zero() * (magnitude * tuning.body_collision_friction);

            let total = normal * magnitude + scrape;
            *force += total;
            *torque += arm.cross(total);

            // A deep penetration means the penalty spring alone will not resolve
            // it in one step - nudge the body out directly to stay stable.
            if penetration > 0.35 {
                self.pos += normal * (penetration - 0.35);
            }
        }
    }

    fn apply_drag(&mut self, terrain: &Terrain, tuning: &Tuning, force: &mut Vec3) {
        let speed = self.vel.length();
        if speed > 1e-3 {
            *force -= self.vel * (speed * tuning.drag);
        }

        // How deep the hull is: 0 as it touches the surface, 1 once it is a full
        // body height under.
        let hull = self.pos.y + CHASSIS_CENTRE.y;
        self.submersion = if terrain.is_underwater(self.pos.x, self.pos.z) {
            ((WATER_LEVEL - hull) / (CHASSIS_HALF.y * 2.0) + 0.5).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if self.submersion <= 0.0 {
            return;
        }

        // Buoyancy exceeds the weight at full submersion, so the buggy bobs back
        // up and floats rather than settling on the bottom, and the drag makes
        // water expensive in time without making it a trap.
        *force +=
            Vec3::Y * (tuning.mass * tuning.gravity * tuning.water_buoyancy * self.submersion);
        *force -= Vec3::Y * (self.vel.y * tuning.water_heave_damping * self.submersion);
        *force -= self.vel
            * ((speed * tuning.water_drag_quadratic + tuning.water_drag_linear) * self.submersion);
    }

    /// Mid-air attitude control, the Motocross Madness trick: with no wheels on
    /// the ground the driver can still pitch and roll to line up a landing.
    ///
    /// Three things happen here, in increasing order of how much they help:
    /// direct torque from the sticks, passive self-righting towards level, and a
    /// landing assist that aims the chassis at the slope it is about to hit.
    fn apply_air_control(
        &mut self,
        terrain: &Terrain,
        tuning: &Tuning,
        controls: Controls,
        torque: &mut Vec3,
    ) {
        // The assist runs with a single wheel down as well as with none: a car
        // that has caught one corner on landing is exactly the case that needs
        // straightening out, and refusing to help there is what turns a heavy
        // touchdown into an endo.
        if self.grounded_wheels() > 1 {
            return;
        }
        let scale = Self::inertia(tuning);

        // Direct stick torque only once the car is properly off the ground, so
        // it cannot be used to lever against a wheel that still has grip.
        let mut steering = 0.0;
        if self.airborne() {
            // Torque, not a direct rotation, so the body keeps the spin it had.
            // Signs follow from -Z forward: nose up is a positive rotation about
            // the right axis, banking right is positive about the forward axis,
            // and yawing right is negative about up.
            *torque += self.right() * (controls.air_pitch * tuning.air_pitch * scale.x);
            *torque += self.forward() * (controls.steer * tuning.air_roll * scale.z);
            *torque += self.up() * (-controls.steer * tuning.air_yaw * scale.y);
            steering = controls.air_pitch.abs().max(controls.steer.abs());
        }

        if steering > 0.05 {
            // Damp harder while the driver is on the controls, so an input
            // produces a rotation that stops when they let go rather than a
            // spin that keeps winding up.
            self.ang_vel *= 1.0 - (tuning.air_input_damping * steering * PHYSICS_DT).min(0.5);
        }

        // What the chassis should be lined up with: level, or - once the ground
        // is close - the slope about to be landed on.
        let height = self.pos.y - terrain.height(self.pos.x, self.pos.z);
        let closing = height < tuning.landing_assist_height && self.vel.y < 0.0;
        let (target_up, strength) = if closing {
            let proximity = 1.0 - (height / tuning.landing_assist_height).clamp(0.0, 1.0);
            (
                terrain.normal(self.pos.x, self.pos.z),
                tuning.landing_assist * proximity,
            )
        } else {
            (Vec3::Y, tuning.air_self_right)
        };

        // Assist, do not fight: back right off while the driver is steering.
        let authority = if steering > 0.05 {
            tuning.air_self_right_with_input
        } else {
            1.0
        };

        // The cross product of current and target up is an axis-angle rotation
        // straight to the target, which is exactly the torque wanted.
        let correction = self.up().cross(target_up);
        *torque += correction * (strength * authority * scale.length() / 3.0);

        // Bleed off the rotation as the attitude comes good, so the assist
        // settles the car rather than swinging it past level and back.
        let misalignment = correction.length();
        if misalignment < 0.5 {
            let settle = (1.0 - misalignment * 2.0) * strength * 0.5;
            self.ang_vel *= 1.0 - (settle * PHYSICS_DT).clamp(0.0, 0.4);
        }
    }

    // -----------------------------------------------------------------------
    // Integration
    // -----------------------------------------------------------------------

    fn integrate(&mut self, tuning: &Tuning, force: Vec3, torque: Vec3, dt: f32) {
        // Linear: semi-implicit Euler.
        self.vel += force / tuning.mass * dt;
        self.pos += self.vel * dt;

        // Angular: rotate the torque into body space where the inertia tensor is
        // diagonal, divide, and rotate the result back out. The gyroscopic term
        // is dropped - it is negligible for a car and costs stability.
        let body_torque = self.rot.inverse() * torque;
        let body_alpha = body_torque / Self::inertia(tuning);
        self.ang_vel += self.rot * body_alpha * dt;

        let damping = if self.airborne() {
            tuning.angular_damping_air
        } else {
            tuning.angular_damping_ground
        };
        self.ang_vel *= (-damping * dt).exp();

        // Quaternion derivative: dq/dt = 1/2 * omega * q.
        let spin = Quat::from_xyzw(self.ang_vel.x, self.ang_vel.y, self.ang_vel.z, 0.0);
        let delta = spin * self.rot;
        self.rot = Quat::from_xyzw(
            self.rot.x + delta.x * 0.5 * dt,
            self.rot.y + delta.y * 0.5 * dt,
            self.rot.z + delta.z * 0.5 * dt,
            self.rot.w + delta.w * 0.5 * dt,
        )
        .normalize();
    }

    fn update_wheel_spin(&mut self, dt: f32) {
        let forward = self.forward();
        let body_speed = self.forward_speed();
        for wheel in &mut self.wheels {
            // Wheels roll at the speed of the ground under them; airborne wheels
            // just keep turning at whatever the body is doing.
            let surface_speed = if wheel.grounded {
                let arm = wheel.contact_point - self.pos;
                (self.vel + self.ang_vel.cross(arm)).dot(forward)
            } else {
                body_speed
            };
            wheel.spin += surface_speed / WHEEL_RADIUS * dt;
        }
    }

    /// Records the current pose if the buggy is somewhere worth being put back
    /// to: upright, with wheels on the ground, and well clear of any water.
    fn remember_safe_spot(&mut self, terrain: &Terrain) {
        if self.grounded_wheels() < 3 || self.up().y < 0.75 || self.submersion > 0.0 {
            return;
        }
        if terrain.height(self.pos.x, self.pos.z) < WATER_LEVEL + SAFE_GROUND_CLEARANCE {
            return;
        }
        if terrain.steepness(self.pos.x, self.pos.z) > SAFE_GROUND_STEEPNESS {
            return;
        }

        let facing = self.forward();
        self.safe_spot = Some((self.pos, heading_towards(facing.x, facing.z)));
    }

    /// Puts the buggy back on its wheels when the run has clearly stalled.
    ///
    /// Two ways to get stuck: on the roof, or wedged nose-first into a bank with
    /// the throttle buried and nothing happening. Both are recovered from, but
    /// only the second needs the driver to be actually trying to move - sitting
    /// still at the start line should not teleport anyone.
    fn check_recovery(&mut self, terrain: &Terrain, controls: Controls, dt: f32) {
        const UPSIDE_DOWN_GRACE: f32 = 1.6;
        const WEDGED_GRACE: f32 = 3.5;

        // An inverted buggy cannot drive out of it: the suspension rays point at
        // the sky, so no wheel ever finds the ground and the only thing holding
        // the car up is the chassis penalty spring. Recovery is the only exit,
        // and the test for it has to be generous - resting on a stiff spring
        // jitters the velocity, and a threshold that resets the timer on every
        // twitch never reaches its grace period.
        let on_its_roof = self.up().y < 0.25 && self.vel.length() < 7.0;
        let wedged = self.vel.length() < 2.0 && controls.throttle.abs() > 0.2 && !self.airborne();

        // Drowning is tracked on its own clock: floating in a pool needs no
        // driver input to be a dead end, so it must not depend on the throttle
        // the way being wedged does.
        if self.submersion > 0.5 {
            self.submerged_for += dt;
            if self.submerged_for > DROWNING_GRACE {
                self.reset(terrain);
                self.recovered = true;
                return;
            }
        } else {
            self.submerged_for = 0.0;
        }

        if !on_its_roof && !wedged {
            // Decay rather than clear, so a moment of grip in the middle of
            // being stuck does not reset the whole countdown.
            self.stuck_for = (self.stuck_for - dt * 2.0).max(0.0);
            return;
        }

        self.stuck_for += dt;
        let grace = if on_its_roof {
            UPSIDE_DOWN_GRACE
        } else {
            WEDGED_GRACE
        };
        if self.stuck_for > grace {
            self.reset(terrain);
            self.recovered = true;
        }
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

/// Marches a ray against the heightfield and returns the hit distance and the
/// ground normal there.
///
/// The heightfield has no closed-form ray intersection, so this walks in fixed
/// steps until it crosses below the surface, then bisects to refine. The step is
/// small relative to the terrain feature size, so a crossing is never skipped.
fn raycast_terrain(
    terrain: &Terrain,
    origin: Vec3,
    direction: Vec3,
    max_distance: f32,
) -> Option<(f32, Vec3)> {
    const STEP: f32 = 0.09;
    const REFINEMENTS: u32 = 6;

    // Signed height of the ray above the ground; negative means underground.
    let clearance = |t: f32| {
        let p = origin + direction * t;
        p.y - terrain.height(p.x, p.z)
    };

    if clearance(0.0) < 0.0 {
        // The strut mount itself is buried. Report a contact right at the origin
        // so the spring pushes hard while the body collision lifts things clear.
        return Some((0.0, terrain.normal(origin.x, origin.z)));
    }

    let mut previous_t = 0.0;
    let mut t = STEP;
    while t <= max_distance {
        if clearance(t) <= 0.0 {
            // Bisect between the last point above ground and this one below it.
            let (mut lo, mut hi) = (previous_t, t);
            for _ in 0..REFINEMENTS {
                let mid = (lo + hi) * 0.5;
                if clearance(mid) > 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let hit = (lo + hi) * 0.5;
            let p = origin + direction * hit;
            return Some((hit, terrain.normal(p.x, p.z)));
        }
        previous_t = t;
        t += STEP;
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use macroquad::math::Vec2;

    /// Simulates `seconds` of real time at the fixed physics rate.
    fn run(vehicle: &mut Vehicle, terrain: &Terrain, controls: Controls, seconds: f32) {
        let tuning = Tuning::default();
        for _ in 0..(seconds / PHYSICS_DT) as u32 {
            vehicle.step(terrain, &tuning, controls, PHYSICS_DT);
        }
    }

    /// Finds flat, dry ground, so the handling tests are not secretly testing
    /// what happens on a cliff.
    fn flat_ground(terrain: &Terrain) -> (f32, f32) {
        for step in 0..600 {
            let angle = step as f32 * 2.4;
            let radius = step as f32 * 2.0;
            let (x, z) = (angle.sin() * radius, angle.cos() * radius);
            // Steepness is 1 - normal.y, so it is far more sensitive than it
            // looks: 0.04 is already a 16 degree slope, which a buggy in neutral
            // will happily roll down. This is about 5 degrees.
            if terrain.height(x, z) > WATER_LEVEL + 6.0 && terrain.steepness(x, z) < 0.004 {
                return (x, z);
            }
        }
        panic!("no flat ground on this seed");
    }

    /// Finds somewhere on `terrain` with at least `depth` metres of water over
    /// it, so the water tests operate on real generated geometry rather than a
    /// contrived heightfield.
    fn deep_water(terrain: &Terrain, depth: f32) -> (f32, f32) {
        for step in 0..400 {
            // Walk outwards on a coarse spiral; every seed has lakes somewhere.
            let angle = step as f32 * 2.4;
            let radius = step as f32 * 3.0;
            let (x, z) = (angle.sin() * radius, angle.cos() * radius);
            if terrain.height(x, z) < WATER_LEVEL - depth {
                return (x, z);
            }
        }
        panic!("no water deep enough on this seed");
    }

    #[test]
    fn a_submerged_buggy_floats_back_up() {
        let terrain = Terrain::new(1337);
        let (x, z) = deep_water(&terrain, 6.0);

        let bed = terrain.height(x, z);
        let mut vehicle = Vehicle::new(Vec3::new(x, WATER_LEVEL - 4.0, z), 0.0);
        // Stops short of the drowning grace, so this measures buoyancy alone.
        run(
            &mut vehicle,
            &terrain,
            Controls::default(),
            DROWNING_GRACE - 1.0,
        );

        assert!(
            vehicle.pos.y > bed + 2.0,
            "buggy sank to the bed: y = {} against a bed at {bed}",
            vehicle.pos.y
        );
        assert!(
            vehicle.pos.y > WATER_LEVEL - 2.0,
            "buggy is not floating at the surface: y = {} against a water level of {WATER_LEVEL}",
            vehicle.pos.y
        );
    }

    #[test]
    fn a_drowning_buggy_is_recovered_onto_dry_land() {
        let terrain = Terrain::new(1337);
        let (x, z) = deep_water(&terrain, 6.0);

        let mut vehicle = Vehicle::new(Vec3::new(x, WATER_LEVEL - 4.0, z), 0.0);
        run(
            &mut vehicle,
            &terrain,
            Controls::default(),
            DROWNING_GRACE + 2.0,
        );

        let ground = terrain.height(vehicle.pos.x, vehicle.pos.z);
        assert!(
            ground > WATER_LEVEL,
            "recovery left the buggy in water: ground {ground} against a water level of {WATER_LEVEL}"
        );
    }

    /// Runs with a modified tuning, so the plumbing itself is under test.
    fn run_with(
        vehicle: &mut Vehicle,
        terrain: &Terrain,
        tuning: &Tuning,
        controls: Controls,
        seconds: f32,
    ) {
        for _ in 0..(seconds / PHYSICS_DT) as u32 {
            vehicle.step(terrain, tuning, controls, PHYSICS_DT);
        }
    }

    #[test]
    fn tuning_changes_reach_the_simulation() {
        let terrain = Terrain::new(1337);
        let (x, z) = flat_ground(&terrain);
        let start = Vec3::new(x, terrain.height(x, z) + 1.0, z);
        let throttle = Controls {
            throttle: 1.0,
            ..Default::default()
        };

        let drive_for = |engine_force: f32| {
            let tuning = Tuning {
                engine_force,
                ..Default::default()
            };
            let mut vehicle = Vehicle::new(start, 0.0);
            run_with(&mut vehicle, &terrain, &tuning, Controls::default(), 1.5);
            run_with(&mut vehicle, &terrain, &tuning, throttle, 2.5);
            vehicle.forward_speed()
        };

        // A quarter of the drive force must not get anywhere near as far. This
        // exists because a tuning panel that silently edits a value nothing
        // reads looks exactly like a physics problem.
        let (weak, strong) = (drive_for(4_000.0), drive_for(16_000.0));
        assert!(
            strong > weak * 1.5,
            "engine force had little effect: {weak} m/s at 4 kN against {strong} m/s at 16 kN"
        );
    }

    #[test]
    fn the_buggy_holds_a_line_under_power() {
        let terrain = Terrain::new(1337);
        let (x, z) = flat_ground(&terrain);

        let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.0, z), 0.0);
        run(
            &mut vehicle,
            &terrain,
            Controls {
                throttle: 1.0,
                ..Default::default()
            },
            3.0,
        );

        // Turn while still on the throttle - the case that used to spin it.
        let cornering = Controls {
            throttle: 1.0,
            steer: 0.7,
            ..Default::default()
        };
        run(&mut vehicle, &terrain, cornering, 2.0);

        // Sideslip: the angle between where the nose points and where the car is
        // actually going. A car with grip corners with a few degrees of it; a
        // car whose drive has eaten the whole friction circle is travelling
        // sideways and this is near a right angle.
        let heading = Vec2::new(vehicle.forward().x, vehicle.forward().z).normalize_or_zero();
        let travel = Vec2::new(vehicle.vel.x, vehicle.vel.z);
        assert!(
            travel.length() > 4.0,
            "buggy barely moved: {} m/s",
            travel.length()
        );

        let sideslip = heading.perp_dot(travel.normalize()).abs().asin();
        assert!(
            sideslip < 0.5,
            "buggy is sliding sideways at {:.0} degrees of sideslip",
            sideslip.to_degrees()
        );
    }

    #[test]
    fn the_buggy_slides_before_it_tips() {
        let terrain = Terrain::new(1337);
        let (x, z) = flat_ground(&terrain);
        let tuning = Tuning::default();

        let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.5, z), 0.0);
        run(&mut vehicle, &terrain, Controls::default(), 4.0);
        assert_eq!(vehicle.grounded_wheels(), 4, "buggy did not settle");

        // The static rollover threshold, in g: half the track width over the
        // height of the centre of mass above the contact patch. Below the
        // tyre's mu the buggy reaches the tipping point before it reaches the
        // sliding point, so every hard corner ends on its roof instead of in a
        // slide. This is a geometric property of the car and worth pinning
        // down, because it is invisible until someone drives it - the fleet
        // benchmark went from a crash every 8 seconds to one every 40 on the
        // strength of getting it the right way round.
        let half_track = vehicle.wheels[0].spec.mount.x.abs();
        let contact = vehicle
            .wheels
            .iter()
            .map(|w| w.contact_point.y)
            .sum::<f32>()
            / 4.0;
        let centre_of_mass_height = vehicle.pos.y - contact;
        let threshold = half_track / centre_of_mass_height;

        assert!(
            threshold > tuning.tyre_grip * 1.1,
            "rollover threshold is {threshold:.2} g against a grip limit of {:.2}:              the buggy tips before it slides",
            tuning.tyre_grip
        );
    }

    #[test]
    fn a_bump_does_not_turn_steering_into_a_roll() {
        let terrain = Terrain::new(1337);
        let (x, z) = flat_ground(&terrain);

        let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.0, z), 0.0);
        run(&mut vehicle, &terrain, Controls::default(), 1.5);

        // Hop the buggy the way a crest does, and hold full steering lock
        // through it. Airborne, that axis is roll - but only once the car has
        // been off the ground long enough to mean it.
        vehicle.vel.y = 4.0;
        let steering = Controls {
            throttle: 1.0,
            steer: 1.0,
            ..Default::default()
        };
        run(&mut vehicle, &terrain, steering, 0.30);

        assert!(
            vehicle.up().y > 0.9,
            "a brief hop rolled the buggy to up.y = {:.2}",
            vehicle.up().y
        );
    }

    #[test]
    fn a_drowned_buggy_is_returned_well_clear_of_the_water() {
        let terrain = Terrain::new(1337);
        let (x, z) = flat_ground(&terrain);

        // Drive on dry land first, so there is a safe spot to go back to.
        let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.0, z), 0.0);
        run(
            &mut vehicle,
            &terrain,
            Controls {
                throttle: 1.0,
                ..Default::default()
            },
            3.0,
        );

        // Then drop it in a lake and let it drown.
        let (wx, wz) = deep_water(&terrain, 6.0);
        vehicle.pos = Vec3::new(wx, WATER_LEVEL - 4.0, wz);
        vehicle.vel = Vec3::ZERO;
        run(
            &mut vehicle,
            &terrain,
            Controls::default(),
            DROWNING_GRACE + 2.0,
        );

        // Not merely dry: far enough above the water line that it does not just
        // slide back in.
        let ground = terrain.height(vehicle.pos.x, vehicle.pos.z);
        assert!(
            ground > WATER_LEVEL + SAFE_GROUND_CLEARANCE - 1.0,
            "recovered onto the water's edge: ground {ground} against a water level of {WATER_LEVEL}"
        );
    }

    #[test]
    fn a_buggy_on_its_roof_rights_itself() {
        let terrain = Terrain::new(1337);
        let (x, z) = flat_ground(&terrain);
        let ground = terrain.height(x, z);

        let mut vehicle = Vehicle::new(Vec3::new(x, ground + 1.0, z), 0.0);
        // Flip it over and let it settle.
        vehicle.rot = Quat::from_rotation_z(std::f32::consts::PI);
        let _ = ground;
        run(&mut vehicle, &terrain, Controls::default(), 6.0);

        assert!(
            vehicle.up().y > 0.5,
            "buggy is still upside down: up = {:?}",
            vehicle.up()
        );
    }

    #[test]
    fn the_buggy_settles_on_its_suspension_rather_than_its_floor() {
        let terrain = Terrain::new(1337);
        let (x, z) = flat_ground(&terrain);

        let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 2.0, z), 0.0);
        run(&mut vehicle, &terrain, Controls::default(), 6.0);

        assert_eq!(
            vehicle.grounded_wheels(),
            4,
            "buggy is resting on only {} wheels",
            vehicle.grounded_wheels()
        );
        assert!(
            vehicle.speed() < 0.2,
            "buggy is creeping at {} m/s",
            vehicle.speed()
        );

        // The floor of the chassis must still clear the ground, or the buggy
        // beaches itself on crests with no wheel able to find traction.
        let floor = vehicle.pos.y + CHASSIS_CENTRE.y - CHASSIS_HALF.y;
        assert!(
            floor - terrain.height(vehicle.pos.x, vehicle.pos.z) > 0.15,
            "no ground clearance: floor sits {} above the ground",
            floor - terrain.height(vehicle.pos.x, vehicle.pos.z)
        );
    }

    #[test]
    fn throttle_accelerates_the_buggy_forwards() {
        let terrain = Terrain::new(1337);
        let (x, z) = flat_ground(&terrain);

        let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.0, z), 0.0);
        run(&mut vehicle, &terrain, Controls::default(), 2.0);

        let controls = Controls {
            throttle: 1.0,
            ..Default::default()
        };
        run(&mut vehicle, &terrain, controls, 3.0);

        assert!(
            vehicle.forward_speed() > 8.0,
            "throttle produced only {} m/s",
            vehicle.forward_speed()
        );
    }

    #[test]
    fn steering_right_yaws_the_buggy_to_the_right() {
        let terrain = Terrain::new(1337);
        let (x, z) = flat_ground(&terrain);

        let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.0, z), 0.0);
        run(
            &mut vehicle,
            &terrain,
            Controls {
                throttle: 1.0,
                ..Default::default()
            },
            2.5,
        );

        let controls = Controls {
            throttle: 0.6,
            steer: 1.0,
            ..Default::default()
        };
        run(&mut vehicle, &terrain, controls, 0.8);

        // Measured as a yaw rate rather than a heading change: given long enough
        // at full lock the car spins, and a heading comparison then reports
        // whichever way it happens to be pointing. Right is a negative rotation
        // about +Y, since the nose is -Z.
        assert!(
            vehicle.ang_vel.y < -0.05,
            "steering right produced a yaw rate of {} rad/s, expected negative",
            vehicle.ang_vel.y
        );
    }

    /// #33's own framing, checked directly against the lookup table rather
    /// than through a full simulated lap: a road surface should grip
    /// better than ordinary ground, and wetland - the one archetype this
    /// hook singles out as distinctly worse - should grip noticeably less,
    /// so the drop felt driving off a road's shoulder into marsh is a real
    /// step down, not lost in the same-as-everywhere-else baseline.
    #[test]
    fn road_surfaces_grip_better_than_baseline_and_wetland_grips_worse() {
        let baseline = grip_scale_for_surface(0);
        assert_eq!(baseline, 1.0);

        for road_class in [
            road_geometry::ROAD_FLAT,
            road_geometry::ROAD_CUT,
            road_geometry::ROAD_FILL,
            road_geometry::ROAD_BRIDGE,
        ] {
            assert!(
                grip_scale_for_surface(road_class) > baseline,
                "surface class {road_class} (a road) should grip better than baseline"
            );
        }

        assert!(
            grip_scale_for_surface(WETLAND_SURFACE_CLASS) < baseline,
            "wetland should grip worse than baseline"
        );
    }

    /// The other half of "a lap along the network is measurably faster":
    /// a road corridor should also drag less than open ground, not just
    /// grip better - wetland the reverse, for the same reason it grips
    /// worse.
    #[test]
    fn road_surfaces_drag_less_than_baseline_and_wetland_drags_more() {
        let baseline = rolling_resistance_scale_for_surface(0);
        assert_eq!(baseline, 1.0);

        for road_class in [
            road_geometry::ROAD_FLAT,
            road_geometry::ROAD_CUT,
            road_geometry::ROAD_FILL,
            road_geometry::ROAD_BRIDGE,
        ] {
            assert!(
                rolling_resistance_scale_for_surface(road_class) < baseline,
                "surface class {road_class} (a road) should drag less than baseline"
            );
        }

        assert!(
            rolling_resistance_scale_for_surface(WETLAND_SURFACE_CLASS) > baseline,
            "wetland should drag more than baseline"
        );
    }

    /// A wheel's `surface` field should follow it from a real
    /// `apply_suspension` call, not just from `grip_scale_for_surface`'s
    /// own table - this is what actually wires the physics up to
    /// `Terrain::surface_class` in the first place.
    #[test]
    fn a_wheel_on_the_ground_picks_up_the_terrain_surface_class_under_it() {
        let terrain = Terrain::new(7);
        let (x, z) = flat_ground(&terrain);
        let mut vehicle = Vehicle::new(
            Vec3::new(x, terrain.height(x, z) + 3.0, z),
            std::f32::consts::PI,
        );
        run(&mut vehicle, &terrain, Controls::default(), 1.0);

        assert!(
            vehicle.wheels.iter().any(|w| w.grounded),
            "the buggy should have settled onto the ground within 1 s"
        );
        for wheel in vehicle.wheels.iter().filter(|w| w.grounded) {
            assert_eq!(
                wheel.surface,
                terrain.surface_class(wheel.contact_point.x, wheel.contact_point.z),
                "a grounded wheel's cached surface class should match a fresh lookup at its own contact point"
            );
        }
    }
}
