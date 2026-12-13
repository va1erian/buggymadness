//! Steering and boost input handling.

use super::*;

impl Vehicle {
    // -----------------------------------------------------------------------
    // Steering
    // -----------------------------------------------------------------------

    pub(super) fn update_steering(&mut self, tuning: &Tuning, controls: Controls, dt: f32) {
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

    /// Eases the throttle in at `throttle_rise` per second and lets it fall away
    /// at `throttle_fall`, so power builds and drops over a fraction of a second
    /// instead of snapping. Lifting off or braking cuts it at once.
    pub(super) fn update_throttle(&mut self, tuning: &Tuning, controls: Controls, dt: f32) {
        let target = controls.throttle.clamp(0.0, 1.0);
        let rate = if target > self.throttle {
            tuning.throttle_rise
        } else {
            tuning.throttle_fall
        };
        self.throttle += (target - self.throttle).clamp(-rate * dt, rate * dt);
    }

    /// Burns or refills the boost tank.
    ///
    /// Boost only lights with wheels on the ground - it is traction, not a
    /// rocket - and the tank waits a moment before refilling so it cannot be
    /// tapped continuously.
    pub(super) fn update_boost(&mut self, tuning: &Tuning, controls: Controls, dt: f32) {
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
}
