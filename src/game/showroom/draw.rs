//! Drawing the car and time screens: the showroom's scene through the game's renderer, then their interface.

use macroquad::prelude::*;

use super::stage::{Shot, Stage, FOG};
use super::Step;
use crate::carmodel::Car;
use crate::conditions::PRESETS;
use crate::game::{help, Game};
use crate::gpu::GpuMesh;
use crate::hud::{self, SelectItem, SelectView};
use crate::input::Device;
use crate::{gfx, render};

/// What the header calls each step, the track's first.
pub(in crate::game) const STEPS: [&str; 3] = ["TRACK", "CAR", "TIME"];

impl Game {
    pub(in crate::game) fn draw_select(&mut self, step: Step) {
        let (width, height) = (screen_width(), screen_height());
        let touch = self.input.device() == Device::Touch;
        let layout = hud::select_layout(width, height, touch);
        if self.buggy_models.is_none() && self.renderer.retained_available() {
            self.buggy_models = render::BuggyModels::upload();
        }
        let tuning = self.tuning;
        let stage = self.stage.get_or_insert_with(|| Stage::new(&tuning));
        if self.renderer.retained_available() {
            stage.upload();
        }
        let shot = stage.shot(&self.showroom, step, &layout, (width, height), &tuning);

        let hour = self.showroom.hour.value();
        let day = gfx::daylight(hour, tuning.sun_heading);
        let (sun, sky) = (day.light, day.palette);
        self.renderer
            .adapt_exposure(gfx::exposure_target(&sky, 0.0), self.showroom.frame_dt);
        let beams: Vec<crate::lights::Beam> = shot
            .cars
            .iter()
            .map(|posed| {
                crate::lights::headlights(posed.vehicle.pos, posed.vehicle.rot, sky.lamps_on)
            })
            .take(gfx::tier().beam_slots())
            .collect();
        self.renderer.set_beams(crate::lights::Beams::pack(&beams));
        self.draw_showroom(&shot, sun, &sky);
        hud::draw_sun_flare(&shot.camera, sun, sky.sun_color * (1.0 - sky.night));

        let view = self.select_view(step, layout);
        hud::draw_select(&view);
        self.draw_touch();
        if let Some((label, remaining)) = &self.message {
            hud::draw_banner(label, *remaining, &self.fonts);
        }
        // The picker's picture, if it is of this track.
        if self.picker.selected_seed() == self.seed {
            self.show_track_still();
        }
    }

    /// The scene: shadows, the floor and turntable under the sky, the cars.
    fn draw_showroom(&mut self, shot: &Shot, sun: Vec3, sky: &gfx::SkyPalette) {
        let Some(stage) = self.stage.as_ref() else {
            return;
        };
        let eye = shot.camera.position;
        let retained = self.buggy_models.is_some();
        let cars: Vec<render::Buggy> = shot
            .cars
            .iter()
            .map(|posed| render::buggy(&posed.vehicle, posed.car, None, eye, retained))
            .collect();
        let flexing = if retained {
            GpuMesh::upload_joined(cars.iter().map(|car| &car.mesh))
        } else {
            Vec::new()
        };
        let placed: Vec<(&GpuMesh, Mat4)> = match &self.buggy_models {
            Some(models) => cars.iter().flat_map(|car| car.placed(models)).collect(),
            None => Vec::new(),
        };
        let flexing_refs: Vec<&GpuMesh> = flexing.iter().collect();

        let casters = cars.iter().filter(|_| !retained).map(|car| &car.mesh);
        let focus = super::stage::ORIGIN;
        self.renderer.shadow_pass(
            focus,
            casters,
            &flexing_refs,
            &placed,
            sun,
            stage.shadow_extent,
        );

        self.renderer.begin_scene(&shot.camera);
        self.renderer.clear_sky(sky);
        self.renderer.bind_world(eye, 0.3, 0.0, sun, sky, FOG);
        match stage.gpu().filter(|_| self.renderer.retained_available()) {
            Some([floor, turntable]) => {
                self.renderer.draw_retained_static(
                    eye,
                    0.3,
                    0.0,
                    sun,
                    sky,
                    FOG,
                    vec![floor],
                    false,
                );
                self.renderer.draw_retained_placed(
                    eye,
                    0.3,
                    0.0,
                    sun,
                    sky,
                    FOG,
                    &[(turntable, shot.turntable)],
                );
            }
            None => {
                for mesh in stage.meshes(shot.turntable) {
                    draw_mesh(&mesh);
                }
            }
        }
        self.renderer.draw_sky(eye, sun, sky);
        // The cars lacquered, as in the race.
        self.renderer.bind_world(eye, 0.85, 0.0, sun, sky, FOG);
        if retained {
            self.renderer
                .draw_retained_static(eye, 0.85, 0.0, sun, sky, FOG, flexing_refs, false);
            self.renderer
                .draw_retained_placed(eye, 0.85, 0.0, sun, sky, FOG, &placed);
        } else {
            for car in &cars {
                draw_mesh(&car.mesh);
            }
        }
        self.renderer.unbind();
        self.renderer.present(0.0);
    }

    /// What the interface shows on `step`'s screen this frame.
    fn select_view(&self, step: Step, layout: hud::SelectLayout) -> SelectView<'_> {
        let showroom = &self.showroom;
        let carousel = showroom.carousel(step);
        let (title, items, subtitle, facts, hour): (_, Vec<SelectItem>, _, _, _) = match step {
            Step::Car => {
                let showcase = self.showroom_car().showcase();
                let items = Car::ALL
                    .iter()
                    .map(|&car| SelectItem {
                        name: render::car_title(car),
                        hour: None,
                    })
                    .collect();
                ("CAR", items, showcase.tagline, showcase.facts, None)
            }
            Step::Time => {
                let preset = &PRESETS[carousel.index()];
                let items = PRESETS
                    .iter()
                    .map(|p| SelectItem {
                        name: p.name,
                        hour: Some(p.hour),
                    })
                    .collect();
                let hour = Some(showroom.hour.value());
                ("TIME", items, preset.blurb, &[][..], hour)
            }
        };
        SelectView {
            layout,
            title: ["SELECT ", title],
            steps: &STEPS,
            step: step.number(),
            track: format!("TRACK #{}", self.seed),
            items,
            selected: carousel.index(),
            previous: carousel.previous(),
            direction: carousel.direction() as f32,
            slide: carousel.progress(),
            subtitle,
            facts,
            hour,
            opened: showroom.opened,
            leaving: showroom.leaving.map(|t| t / super::CONFIRM),
            kicks: showroom.kicks,
            clock: showroom.clock,
            help: help::select(self.input.device(), step == Step::Time),
            fonts: &self.fonts,
        }
    }
}
