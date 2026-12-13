//! Integration, wheel spin and recovery after a crash or a dunking.

use super::*;

impl Vehicle {
    // -----------------------------------------------------------------------
    // Integration
    // -----------------------------------------------------------------------

    pub(super) fn integrate(&mut self, tuning: &Tuning, force: Vec3, torque: Vec3, dt: f32) {
        // Linear: semi-implicit Euler.
        self.vel += force / tuning.mass * dt;
        self.pos += self.vel * dt;

        // Angular: rotate the torque into body space where the inertia tensor is
        // diagonal, divide, and rotate the result back out. The gyroscopic term
        // is dropped - it is negligible for a car and costs stability.
        let body_torque = self.rot.inverse() * torque;
        let body_alpha = body_torque / Self::inertia(tuning);
        self.ang_vel += self.rot * body_alpha * dt;

        // On the ground, roll and pitch are damped hard but yaw only
        // lightly: yaw damping is a torque the front tyres have to fight in
        // every corner, which leaves the rears half idle - they can then
        // never be made to slide, and the car corners as if on rails.
        if self.airborne() {
            self.ang_vel *= (-tuning.angular_damping_air * dt).exp();
        } else {
            let up = self.up();
            let yaw = up * self.ang_vel.dot(up);
            self.ang_vel = (self.ang_vel - yaw) * (-tuning.angular_damping_ground * dt).exp()
                + yaw * (-tuning.yaw_damping_ground * dt).exp();
        }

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

    pub(super) fn update_wheel_spin(&mut self, dt: f32) {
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
    pub(super) fn remember_safe_spot(&mut self, terrain: &Terrain) {
        if self.grounded_wheels() < 3 || self.up().y < 0.75 || self.submersion > 0.0 {
            return;
        }
        if terrain.ground(self.pos.x, self.pos.z, self.pos.y) < WATER_LEVEL + SAFE_GROUND_CLEARANCE
            || terrain.near_river(Vec2::new(self.pos.x, self.pos.z), 4.0)
            || terrain
                .structures()
                .before_jump(Vec2::new(self.pos.x, self.pos.z), JUMP_RUN_UP)
        {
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
    pub(super) fn check_recovery(&mut self, terrain: &Terrain, controls: Controls, dt: f32) {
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
