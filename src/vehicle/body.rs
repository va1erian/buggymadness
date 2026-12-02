//! Body forces: chassis collision, aerodynamic drag and air control.

use super::*;

impl Vehicle {
    // -----------------------------------------------------------------------
    // Body against the ground
    // -----------------------------------------------------------------------

    /// Penalty forces at the chassis corners. This is what stops the body from
    /// sinking into a hillside when the suspension has run out of travel, and
    /// what makes a nose-first landing dig in and scrub off speed.
    pub(super) fn apply_body_collision(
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
            let penetration = terrain.ground(world.x, world.z, world.y) - world.y;
            if penetration <= 0.0 {
                continue;
            }

            let normal = terrain.ground_normal(world.x, world.z, world.y);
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

    pub(super) fn apply_drag(&mut self, terrain: &Terrain, tuning: &Tuning, force: &mut Vec3) {
        let speed = self.vel.length();
        if speed > 1e-3 {
            *force -= self.vel * (speed * tuning.drag);
        }

        // How deep the hull is: 0 as it touches the surface, 1 once it is a full
        // body height under.
        let hull = self.pos.y + CHASSIS_CENTRE.y;
        let water = terrain.water_surface(self.pos.x, self.pos.z);
        self.submersion = if terrain.is_underwater(self.pos.x, self.pos.z) {
            ((water - hull) / (CHASSIS_HALF.y * 2.0) + 0.5).clamp(0.0, 1.0)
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
        // Drag is against the water, which in a river is running: a buggy
        // stalled mid-stream is carried along with it.
        let current = terrain.current(self.pos.x, self.pos.z);
        let relative = self.vel - Vec3::new(current.x, 0.0, current.y);
        let flow = relative.length();
        *force -= relative
            * ((flow * tuning.water_drag_quadratic + tuning.water_drag_linear) * self.submersion);
    }

    /// Mid-air attitude control, the Motocross Madness trick: with no wheels on
    /// the ground the driver can still pitch and roll to line up a landing.
    ///
    /// Three things happen here, in increasing order of how much they help:
    /// direct torque from the sticks, passive self-righting towards level, and a
    /// landing assist that aims the chassis at the slope it is about to hit.
    pub(super) fn apply_air_control(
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
        let height = self.pos.y - terrain.ground(self.pos.x, self.pos.z, self.pos.y);
        let closing = height < tuning.landing_assist_height && self.vel.y < 0.0;
        let (target_up, strength) = if closing {
            let proximity = 1.0 - (height / tuning.landing_assist_height).clamp(0.0, 1.0);
            (
                terrain.ground_normal(self.pos.x, self.pos.z, self.pos.y),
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
}
