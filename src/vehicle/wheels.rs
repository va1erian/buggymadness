//! Wheel forces: suspension, anti-roll bars and tyres.

use super::*;

impl Vehicle {
    // -----------------------------------------------------------------------
    // Suspension
    // -----------------------------------------------------------------------

    pub(super) fn apply_suspension(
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
            // A dirt road's bumps, felt but not drawn: see `bump_height`.
            // Sized by the surface the wheel last touched, so bumps and grip
            // always agree on what is underfoot.
            let bumps = ease_bumpiness(self.wheels[i].bumpiness, self.wheels[i].surface, dt);
            self.wheels[i].bumpiness = bumps;
            let hit = raycast_terrain(terrain, mount, strut_dir, max_reach, bumps);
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
            wheel.in_water =
                contact_point.y < terrain.water_surface(contact_point.x, contact_point.z);
            wheel.surface =
                terrain.ground_surface(contact_point.x, contact_point.z, contact_point.y);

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
                // On the bump stop the rubber is squashing, not springing:
                // it soaks the landing up rather than handing it back, which
                // is what stops a hard touchdown throwing the car up again
                // with whatever spin the impact gave it.
                if compression > bump_stop_start {
                    tuning.suspension_damp_bump * tuning.bump_stop_damping
                } else {
                    tuning.suspension_damp_bump
                }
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
    pub(super) fn apply_anti_roll(&mut self, tuning: &Tuning, force: &mut Vec3, torque: &mut Vec3) {
        for (left, right) in [(0usize, 1usize), (2, 3)] {
            let difference = self.wheels[left].compression - self.wheels[right].compression;
            if difference.abs() < 1e-4 {
                continue;
            }
            // The side that is more compressed is pushed back up, the other
            // pulled down: the bar resists the body leaning.
            let magnitude = difference * tuning.anti_roll;
            let up = self.up();

            for (index, sign) in [(left, 1.0f32), (right, -1.0f32)] {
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

    /// The lever arm a tyre force acts through, from the centre of mass: the
    /// contact patch's own arm, with `fraction` of its height below the centre
    /// of mass taken out.
    ///
    /// A tyre really pushes at the road, a long way under the centre of mass,
    /// and that lever is what rolls a car over in a corner - and, for the
    /// pitching version, what dives and squats it. A real car's body is
    /// tied to the road through suspension links that act far higher than the
    /// tyre does (the roll centre); this is the arcade version of the same
    /// trick, applying the force `fraction` of the way up from the road to the
    /// centre of mass. The force itself, and the friction limit on it, are
    /// untouched: only the moment it puts into the body changes.
    pub(super) fn raised_arm(&self, arm: Vec3, fraction: f32) -> Vec3 {
        let up = self.up();
        arm - up * (arm.dot(up) * fraction)
    }

    pub(super) fn apply_tyres(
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
            (self.throttle, 0.0)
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

            // The load that counts towards grip. A real tyre's grip rises less
            // than in proportion to load, and here it has to: a landing or a
            // lean that drives the outside wheels into their bump stops spikes
            // their load to several times the car's weight, and grip that
            // followed it would be several times the car's weight sideways -
            // exactly the force that rolls the car further over, which spikes
            // the load again. Past the knee, extra load counts for only a
            // fraction.
            let knee = tuning.tyre_load_knee * tuning.mass * tuning.gravity / 4.0;
            let grip_load =
                wheel.load.min(knee) + (wheel.load - knee).max(0.0) * tuning.tyre_load_rolloff;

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
            let by_cancellation = -v_lateral * share / dt * tuning.lateral_stiffness;
            let blend = (v_forward.abs() / SLIP_BLEND_SPEED).clamp(0.0, 1.0);

            // --- Friction circle -------------------------------------------
            let mut mu = tuning.tyre_grip;
            if wheel.in_water {
                mu *= tuning.water_grip_scale;
            }
            mu *= grip_scale_for_surface(wheel.surface);
            if !wheel.spec.steered {
                // The tail lets go a little before the nose, so a car pushed
                // past the limit steps out rather than ploughing straight on.
                mu *= tuning.rear_grip;
            }
            if handbrake_here {
                // Locked rears break traction sideways: that is the drift.
                mu *= 0.55;
            }
            let limit = mu * grip_load;

            // The front tyres grip up to their peak and hold it. The rears
            // let go progressively and lose some of their grip once sliding,
            // the more so on loose ground - see `slide_curve`. (Front tyres
            // that gave up past their peak would take the steering with
            // them, and the car would plough.)
            let peak_force = limit * tuning.lateral_priority;
            let demand =
                slip_angle.abs() * tuning.cornering_stiffness * grip_load / peak_force.max(1e-3);
            let share = if wheel.spec.steered {
                demand.min(1.0)
            } else {
                let (angle_scale, held_scale) = slide_for_surface(wheel.surface);
                slide_curve(
                    demand,
                    slip_angle.abs(),
                    tuning.slide_angle.to_radians() * angle_scale,
                    (tuning.tyre_slide * held_scale).min(1.0),
                )
            };
            let by_slip_angle = -slip_angle.signum() * peak_force * share;
            let f_lat = by_slip_angle * blend + by_cancellation * (1.0 - blend);

            // Lateral gets first call on the circle, up to its priority share;
            // drive and braking take what is left. Scaling both in proportion
            // instead - which is the obvious thing to do, and what this did -
            // means a bootful of throttle consumes exactly the grip the tyre
            // needs to hold its line, so the car spins the moment it is asked to
            // both accelerate and turn.
            // A ploughing rear tyre may pass its peak, but never the circle.
            let lateral_cap = limit;
            let f_lat_final = f_lat.clamp(-lateral_cap, lateral_cap);
            let longitudinal_cap = (limit * limit - f_lat_final * f_lat_final).max(0.0).sqrt();
            let f_long_final = f_long.clamp(-longitudinal_cap, longitudinal_cap);

            // How much of what the tyre was asked for it could not deliver.
            // Asked, sideways, is what a tyre that never let go would give,
            // so a skidding wheel throws dust though its curve is not clipped.
            let asked_lat = peak_force * demand * blend + by_cancellation.abs() * (1.0 - blend);
            let demand = (f_long * f_long + asked_lat * asked_lat).sqrt();
            let delivered = (f_long_final * f_long_final + f_lat_final * f_lat_final).sqrt();
            self.wheels[i].slip = if demand > 1e-3 {
                (1.0 - delivered / demand).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (f_long, f_lat) = (f_long_final, f_lat_final);

            // Side force acts through the roll centre, drive and braking through
            // the (lower) pitch centre - see `raised_arm`.
            let side = right * f_lat;
            let along = forward * f_long;
            *force += side + along;
            *torque += self.raised_arm(arm, tuning.roll_centre).cross(side)
                + self.raised_arm(arm, tuning.pitch_centre).cross(along);
        }
    }
}

/// Marches a ray against the heightfield and returns the hit distance and the
/// ground normal there.
///
/// The heightfield has no closed-form ray intersection, so this walks in fixed
/// steps until it crosses below the surface, then bisects to refine. The step is
/// small relative to the terrain feature size, so a crossing is never skipped.
///
/// `bumps` is the height of the surface's own bumps (see [`bump_height`]),
/// added on top of the heightfield along the ray and folded into the normal.
fn raycast_terrain(
    terrain: &Terrain,
    origin: Vec3,
    direction: Vec3,
    max_distance: f32,
    bumps: f32,
) -> Option<(f32, Vec3)> {
    const STEP: f32 = 0.09;
    const REFINEMENTS: u32 = 6;

    // Signed height of the ray above the ground; negative means underground.
    let clearance = |t: f32| {
        let p = origin + direction * t;
        let bump = if bumps > 0.0 {
            bumps * bump_height(p.x, p.z)
        } else {
            0.0
        };
        p.y - terrain.ground(p.x, p.z, p.y) - bump
    };

    if clearance(0.0) < 0.0 {
        // The strut mount itself is buried. Report a contact right at the origin
        // so the spring pushes hard while the body collision lifts things clear.
        return Some((0.0, terrain.ground_normal(origin.x, origin.z, origin.y)));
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
            let normal = bumped_normal(terrain.ground_normal(p.x, p.z, p.y), bumps, p.x, p.z);
            return Some((hit, normal));
        }
        previous_t = t;
        t += STEP;
    }

    None
}
