//! Per-frame game logic: the title screen, the race, physics and results.

use gilrs::Button;

use crate::camera::FreeCamera;

use super::*;
use crate::ai::{autopilot, autopilot_towards, collide_cars, cool_down};
use crate::config::{MAX_PHYSICS_STEPS, PHYSICS_DT};
use crate::course::Progress;
use crate::input::read_controls;
use crate::noise::Rng;
use crate::perf;
use crate::vehicle::{Controls, Vehicle};

impl Game {
    // -----------------------------------------------------------------------
    // Update
    // -----------------------------------------------------------------------

    pub(crate) fn update(&mut self, dt: f32) {
        // Smoothed so the readout is legible rather than flickering.
        if dt > 0.0 {
            self.fps += (1.0 / dt - self.fps) * (1.0 - (-3.0 * dt).exp());
        }
        match self.screen {
            Screen::Title => self.update_title(),
            Screen::Loading => self.update_loading(),
            Screen::Racing => self.update_race(dt),
            Screen::Results => self.update_results(),
        }

        // The camera and the dust keep living even when the race does not. Both
        // carry state that decays over time - an impact shake, a puff fading
        // out - and leaving them unadvanced on the menus freezes that decay
        // mid-way, which is why a shake that started during the run was still
        // rattling the results screen.
        self.dust.age(dt);
        self.camera.update(&self.vehicle, &self.terrain, dt);
    }

    fn update_title(&mut self) {
        while let Some(character) = get_char_pressed() {
            // A seed is a plain decimal number; 12 digits is far more variety
            // than anyone will ever need and keeps it readable on screen.
            if character.is_ascii_digit() && self.seed_input.len() < 12 {
                self.seed_input.push(character);
            }
        }
        if is_key_pressed(KeyCode::Backspace) {
            self.seed_input.pop();
        }
        if is_key_pressed(KeyCode::Tab) {
            self.seed_input = (Rng::from_clock().next_u64() % 1_000_000_000).to_string();
        }
        if is_key_pressed(KeyCode::M) {
            self.mode = self.mode.next();
        }
        if is_key_pressed(KeyCode::Enter) {
            let seed = self.seed_input.parse().unwrap_or(0);
            self.seed_input = seed.to_string();
            self.start_race(seed);
        }
    }

    fn update_race(&mut self, dt: f32) {
        // A manual escape hatch for screenshotting: works regardless of pause
        // or noclip state, and overrides both of those until pressed again,
        // since neither one alone covers every case a screenshot tool needs
        // the cursor free in.
        if is_key_pressed(KeyCode::F12) {
            self.mouse_freed = !self.mouse_freed;
            if self.mouse_freed {
                set_cursor_grab(false);
                show_mouse(true);
            } else {
                let grabbed = self.noclip && !self.paused;
                set_cursor_grab(grabbed);
                show_mouse(!grabbed);
            }
        }

        // Drain gilrs's event queue so its per-gamepad state stays current;
        // `ButtonPressed` doubles as the edge-triggered pause toggle below,
        // matching `is_key_pressed`'s just-this-frame semantics.
        let mut start_pressed = false;
        if let Some(gilrs) = &mut self.gilrs {
            while let Some(event) = gilrs.next_event() {
                if let gilrs::EventType::ButtonPressed(Button::Start, _) = event.event {
                    start_pressed = true;
                }
            }
        }

        if is_key_pressed(KeyCode::Escape) || start_pressed {
            self.paused = !self.paused;
            // Pausing while noclip has the cursor grabbed for mouse-look would
            // otherwise trap it in the window - release it so a screenshot
            // tool (or anything else outside the window) is reachable, and
            // re-grab on resume.
            if self.noclip && !self.mouse_freed {
                set_cursor_grab(!self.paused);
                show_mouse(self.paused);
            }
        }
        if self.paused {
            if is_key_pressed(KeyCode::M) {
                self.screen = Screen::Title;
            }
            if is_key_pressed(KeyCode::R) {
                self.start_race(self.seed);
            }
            return;
        }

        if is_key_pressed(KeyCode::C) {
            self.camera.mode = self.camera.mode.next();
        }
        if is_key_pressed(KeyCode::F1) {
            self.show_debug = !self.show_debug;
        }
        if is_key_pressed(KeyCode::F2) {
            self.show_tuning = !self.show_tuning;
        }
        if is_key_pressed(KeyCode::F4) {
            self.field_view.toggle();
        }
        if is_key_pressed(KeyCode::F3) {
            self.noclip = !self.noclip;
            if self.noclip {
                self.free_cam = FreeCamera::from_camera3d(&self.camera.camera3d(self.far_clip()));
            }
            if !self.mouse_freed {
                set_cursor_grab(self.noclip);
                show_mouse(!self.noclip);
            }
            self.banner(
                if self.noclip {
                    "NOCLIP ON"
                } else {
                    "NOCLIP OFF"
                },
                1.0,
            );
        }
        if self.noclip {
            self.free_cam.update(dt);
        }
        if is_key_pressed(KeyCode::F9) {
            self.want_screenshot = true;
        }
        if self.field_view.active && is_key_pressed(KeyCode::Tab) {
            self.field_view.cycle_layer();
        }
        if is_key_pressed(KeyCode::R) {
            self.vehicle.reset(&self.terrain);
            self.camera.snap(&self.vehicle);
            self.banner("RESPAWN", 1.0);
        }

        self.sync_cpu_drivers();

        // On a road race a crash puts a car back on the track, not at the
        // last place it happened to be upright (which can be off the road).
        let player_spot = self.course.track_spot(
            Vec2::new(self.vehicle.pos.x, self.vehicle.pos.z),
            self.course.next,
        );
        self.vehicle.respawn_at = player_spot;
        for driver in &mut self.cpu_drivers {
            let spot = self.course.track_spot(
                Vec2::new(driver.vehicle.pos.x, driver.vehicle.pos.z),
                driver.next,
            );
            driver.vehicle.respawn_at = spot;
        }

        // The countdown holds the controls until the clock starts, so every run
        // on a seed begins from the same standing start.
        let racing = self.countdown <= 0.0;
        let controls = match (racing, self.demo, self.noclip) {
            (_, _, true) => Controls::default(),
            (false, _, false) => Controls::default(),
            (true, true, false) => autopilot(&self.vehicle, &self.course, &self.terrain),
            (true, false, false) => read_controls(self.gilrs.as_ref()),
        };
        if !racing {
            self.countdown -= dt;
            if self.countdown <= 0.0 {
                self.banner("GO!", 1.2);
            }
        } else {
            self.clock += dt;
        }

        self.last_controls = controls;
        perf::time("physics", || self.step_physics(controls, racing, dt));

        self.airtime = if self.vehicle.airborne() {
            self.airtime + dt
        } else {
            0.0
        };
        if self.vehicle.recovered {
            self.camera.snap(&self.vehicle);
        }

        if racing {
            match self.course.update(self.vehicle.pos, self.clock) {
                Progress::FlagTaken => {
                    let taken = self.course.next;
                    let noun = self.course.mode.target().to_uppercase();
                    self.banner(format!("{noun} {taken}"), 1.2);
                }
                Progress::Finished => self.finish(),
                Progress::None => {}
            }
        }

        self.dust.spawn(&self.vehicle, dt);
        // Stream terrain around wherever the view actually is: the chase
        // camera while driving, or the free camera while it is off
        // sightseeing far from the parked buggy.
        let stream_centre = if self.noclip {
            self.free_cam.position
        } else {
            self.camera.position()
        };
        perf::time("stream", || {
            let sun = self.sun();
            self.chunks.set_spec(self.near_spec());
            self.chunks.set_morph_target(Some(self.far_spec()));
            self.chunks
                .update_streaming(&self.terrain, stream_centre, sun);
            self.chunks_far.set_spec(self.far_spec());
            self.chunks_far
                .update_streaming(&self.terrain, stream_centre, sun);
        });
        self.renderer
            .set_morph(stream_centre, self.chunks.half_extent());

        if let Some((_, remaining)) = &mut self.message {
            *remaining -= dt;
            if *remaining <= 0.0 {
                self.message = None;
            }
        }
    }

    /// Runs the simulation on its own fixed timestep, independent of the frame
    /// rate. Leftover time is carried into the next frame rather than dropped.
    ///
    /// The CPU fleet rides the same accumulator: each shares the player's
    /// substeps rather than getting one lump step per frame, so they handle
    /// bumps and landings exactly as well as the player's own buggy does.
    fn step_physics(&mut self, controls: Controls, racing: bool, dt: f32) {
        self.accumulator += dt;
        let mut steps = 0;
        let mut impact: f32 = 0.0;
        while self.accumulator >= PHYSICS_DT && steps < MAX_PHYSICS_STEPS {
            self.vehicle
                .step(&self.terrain, &self.tuning, controls, PHYSICS_DT);
            impact = impact.max(self.vehicle.last_impact);

            // On a road race every CPU runs the route on its own; on a flag
            // rally they all chase whichever flag the player is after.
            let own_progress = self.course.route.is_some();
            // Everyone's position and velocity at the start of the step, for
            // the drivers to see each other by.
            let field: Vec<(Vec3, Vec3)> = std::iter::once(&self.vehicle)
                .chain(self.cpu_drivers.iter().map(|d| &d.vehicle))
                .map(|v| (v.pos, v.vel))
                .collect();
            for (index, driver) in self.cpu_drivers.iter_mut().enumerate() {
                let traffic: Vec<(Vec3, Vec3)> = field
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| i != index + 1)
                    .map(|(_, &f)| f)
                    .collect();
                // Held at the line during the countdown, same as the player.
                let hunting = if own_progress {
                    driver.next
                } else {
                    self.course.next
                };
                // Past the finish of a lap, carry on round at a cruise
                // rather than coasting off the road.
                let (hunting, pace) = cool_down(&self.course, hunting, driver.pace);
                let cpu_controls = if racing {
                    autopilot_towards(
                        &driver.vehicle,
                        &self.course,
                        &self.terrain,
                        hunting,
                        pace,
                        &traffic,
                    )
                } else {
                    Controls::default()
                };
                driver
                    .vehicle
                    .step(&self.terrain, &self.tuning, cpu_controls, PHYSICS_DT);
                if own_progress && self.course.reached(hunting, driver.vehicle.pos) {
                    driver.next += 1;
                    if driver.next == self.course.flags.len() && driver.finished.is_none() {
                        driver.finished = Some(self.clock);
                    }
                }
            }

            impact = impact.max(self.collide_cars());

            self.accumulator -= PHYSICS_DT;
            steps += 1;
        }

        // Only real hits shake the camera; scraping along the ground at walking
        // pace should not.
        if impact > 5.0 {
            self.camera.add_shake(impact);
        }
        // If the frame was so long that the cap kicked in, drop the backlog:
        // catching up over the following frames would only make things worse.
        if steps == MAX_PHYSICS_STEPS {
            self.accumulator = 0.0;
        }
    }

    /// See [`collide_cars`].
    fn collide_cars(&mut self) -> f32 {
        let mut cars: Vec<&mut Vehicle> = std::iter::once(&mut self.vehicle)
            .chain(self.cpu_drivers.iter_mut().map(|d| &mut d.vehicle))
            .collect();
        collide_cars(&mut cars)
    }

    fn finish(&mut self) {
        self.finish_time = self.clock;
        self.final_position = None;
        self.final_position = self.race_position().filter(|&(_, field)| field > 1);
        self.new_record = self.records.submit(self.course.mode, self.seed, self.clock);
        self.screen = Screen::Results;
    }

    fn update_results(&mut self) {
        if is_key_pressed(KeyCode::Enter) {
            self.start_race(self.seed);
        }
        if is_key_pressed(KeyCode::Tab) {
            // A new seed loads in the background, so `self.seed` only
            // changes once it has; the title screen wants the new one now.
            let seed = Rng::from_clock().next_u64() % 1_000_000_000;
            self.seed_input = seed.to_string();
            self.start_race(seed);
        }
        if is_key_pressed(KeyCode::M) || is_key_pressed(KeyCode::Escape) {
            self.seed_input = self.seed.to_string();
            self.screen = Screen::Title;
        }
    }
}
