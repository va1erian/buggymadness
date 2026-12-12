//! Per-frame game logic: the title screen, the race, physics and results.

use crate::camera::FreeCamera;

use super::*;
use crate::ai::{autopilot, autopilot_towards, collide_cars, cool_down};
use crate::config::{MAX_PHYSICS_STEPS, PHYSICS_DT};
use crate::course::Progress;
use crate::input::{race_layout, with_touch, Action, MenuAction};
use crate::noise::Rng;
use crate::perf;
use crate::vehicle::{Controls, Vehicle};

impl Game {
    // -----------------------------------------------------------------------
    // Update
    // -----------------------------------------------------------------------

    pub(crate) fn update(&mut self, dt: f32) {
        self.tuning.time_of_day =
            gfx::advance_clock(self.tuning.time_of_day, dt, self.tuning.day_minutes);
        // Smoothed so the readout is legible rather than flickering.
        if dt > 0.0 {
            self.fps += (1.0 / dt - self.fps) * (1.0 - (-3.0 * dt).exp());
        }
        self.input.begin_frame();
        let buttons = self.touch_buttons();
        self.input.touch_buttons(&buttons);
        if self.screen != Screen::Racing {
            // A thumb left on the stick at the finish must not steer the next race.
            self.input.release_stick();
        }
        self.handle_pad_events();
        if self.screen != Screen::Title {
            // macroquad queues typed characters until they are read, so
            // digits typed mid-race would otherwise land in the seed later.
            while get_char_pressed().is_some() {}
            self.seed_repeat = Default::default();
        }
        match self.screen {
            Screen::Title => self.update_title(dt),
            Screen::Loading => self.update_loading(),
            Screen::Preview => self.update_preview(dt),
            Screen::Racing => self.update_race(dt),
            Screen::Results => self.update_results(),
            Screen::Options => self.update_options(),
            Screen::Generation => self.update_generation(),
        }

        // The camera and the dust keep living even when the race does not. Both
        // carry state that decays over time - an impact shake, a puff fading
        // out - and leaving them unadvanced on the menus freezes that decay
        // mid-way, which is why a shake that started during the run was still
        // rattling the results screen.
        self.dust.age(dt);
        self.camera.update(&self.vehicle, &self.terrain, dt);

        // Banners tick down on every screen, so a gamepad notice on a menu
        // clears just as one mid-race does.
        if let Some((_, remaining)) = &mut self.message {
            *remaining -= dt;
            if *remaining <= 0.0 {
                self.message = None;
            }
        }
    }

    /// The fly-over before a race: commit to the seed, pick another, or go
    /// back to the title.
    fn update_preview(&mut self, dt: f32) {
        if self.input.menu(MenuAction::Confirm) {
            self.prime_start();
            self.begin_race(false);
            return;
        }
        if self.input.menu(MenuAction::Back) {
            // The title draws the world from the start line too.
            self.prime_start();
            self.seed_input = self.seed.to_string();
            self.preview = None;
            self.screen = Screen::Title;
            return;
        }
        if self.input.menu(MenuAction::Alternate) {
            let seed = Rng::from_clock().next_u64() % 1_000_000_000;
            self.seed_input = seed.to_string();
            self.start_race(seed, true);
            return;
        }
        let Some(preview) = &mut self.preview else {
            self.screen = Screen::Title;
            return;
        };
        preview.update(&self.terrain, dt);
        let eye = preview.camera3d(1.0).position;
        self.stream_around(eye);
    }

    /// Streams both chunk rings in round `centre`, wherever the view is.
    fn stream_around(&mut self, centre: Vec3) {
        perf::time("stream", || {
            let sun = self.sun();
            self.chunks.set_spec(self.near_spec());
            self.chunks.set_morph_target(Some(self.far_spec()));
            self.chunks.update_streaming(&self.terrain, centre, sun);
            self.chunks_far.set_spec(self.far_spec());
            self.chunks_far.update_streaming(&self.terrain, centre, sun);
        });
        self.renderer.set_morph(
            centre,
            self.chunks.half_extent(),
            self.chunks.covered_half_extent(),
            self.chunks.scenery_fade(),
            self.chunks.tree_fade(config::FAR_TILE_SIZE),
        );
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

        if self.paused {
            self.update_pause();
            return;
        }
        // Escape always pauses, whatever the bindings say, so no rebind can
        // leave the player unable to reach the menu.
        if is_key_pressed(KeyCode::Escape)
            || is_key_pressed(KeyCode::Back)
            || self.input.pressed(&self.bindings, Action::Pause)
        {
            self.set_paused(true);
            return;
        }

        if self.input.pressed(&self.bindings, Action::Camera) {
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
        if self.input.pressed(&self.bindings, Action::Respawn) {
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
        // Read through the countdown too, so a thumb put on the stick
        // before the lights go green has it from the start.
        let touch = if self.demo || self.noclip {
            None
        } else {
            self.input
                .touch_controls(&race_layout(screen_width(), screen_height()))
        };
        let controls = match (racing, self.demo, self.noclip) {
            (_, _, true) => Controls::default(),
            (false, _, false) => Controls::default(),
            (true, true, false) => autopilot(&self.vehicle, &self.course, &self.terrain),
            (true, false, false) => with_touch(self.input.controls(&self.bindings), touch),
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
                    let noun = crate::course::TARGET_NOUN.to_uppercase();
                    self.banner(format!("{noun} {taken}"), 1.2);
                }
                Progress::Finished => self.finish(),
                Progress::None => {}
            }
        }

        self.announce_town();
        self.dust.spawn(&self.vehicle, dt);
        // Stream terrain around wherever the view actually is: the chase
        // camera while driving, or the free camera while it is off
        // sightseeing far from the parked buggy.
        let stream_centre = if self.noclip {
            self.free_cam.position
        } else {
            self.camera.position()
        };
        self.stream_around(stream_centre);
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
                // Past the finish of a lap, carry on round at a cruise
                // rather than coasting off the road. Held at the line during
                // the countdown, same as the player.
                let (hunting, pace) = cool_down(&self.course, driver.next, driver.pace);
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
                if self.course.reached(hunting, driver.vehicle.pos) {
                    driver.next += 1;
                    if driver.next == self.course.flags.len() && driver.finished.is_none() {
                        driver.finished = Some(self.clock);
                    }
                }
            }

            impact = impact.max(self.collide_cars());
            impact = impact.max(self.collide_props());

            self.accumulator -= PHYSICS_DT;
            steps += 1;
        }

        // Only real hits shake the camera; scraping along the ground at walking
        // pace should not.
        if impact > pause::BIG_IMPACT {
            self.camera.add_shake(impact);
            self.rumble_for(impact);
        }
        // If the frame was so long that the cap kicked in, drop the backlog:
        // catching up over the following frames would only make things worse.
        if steps == MAX_PHYSICS_STEPS {
            self.accumulator = 0.0;
        }
    }

    /// Puts the name of a town up as the player drives into it.
    fn announce_town(&mut self) {
        let here = self
            .terrain
            .town_at(Vec2::new(self.vehicle.pos.x, self.vehicle.pos.z));
        if here != self.in_town {
            // A checkpoint's banner, if one is up, keeps the slot.
            let free = self.message.is_none();
            if let Some(town) = here
                .filter(|_| free)
                .and_then(|i| self.terrain.towns().get(i))
            {
                let label = format!("{} - {}", town.name.to_uppercase(), town.kind.label());
                self.banner(label, 2.2);
            }
            self.in_town = here;
        }
    }

    /// See [`collide_cars`].
    fn collide_cars(&mut self) -> f32 {
        let mut cars: Vec<&mut Vehicle> = std::iter::once(&mut self.vehicle)
            .chain(self.cpu_drivers.iter_mut().map(|d| &mut d.vehicle))
            .collect();
        collide_cars(&mut cars)
    }

    /// See [`crate::props::Props::step`].
    fn collide_props(&mut self) -> f32 {
        let mut cars: Vec<&mut Vehicle> = std::iter::once(&mut self.vehicle)
            .chain(self.cpu_drivers.iter_mut().map(|d| &mut d.vehicle))
            .collect();
        let (mass, gravity) = (self.tuning.mass, self.tuning.gravity);
        self.props
            .step(&self.terrain, &mut cars, mass, gravity, PHYSICS_DT)
    }

    fn finish(&mut self) {
        self.finish_time = self.clock;
        self.final_position = None;
        self.final_position = self.race_position().filter(|&(_, field)| field > 1);
        self.new_record = self
            .records
            .submit(self.seed, &self.terrain.spec(), self.clock);
        self.screen = Screen::Results;
    }

    fn update_results(&mut self) {
        if self.input.menu(MenuAction::Confirm) {
            self.start_race(self.seed, false);
        }
        if self.input.menu(MenuAction::Alternate) {
            // A new seed loads in the background, so `self.seed` only
            // changes once it has; the title screen wants the new one now.
            let seed = Rng::from_clock().next_u64() % 1_000_000_000;
            self.seed_input = seed.to_string();
            self.start_race(seed, true);
        }
        if is_key_pressed(KeyCode::M) || self.input.menu(MenuAction::Back) {
            self.seed_input = self.seed.to_string();
            self.screen = Screen::Title;
        }
    }
}
