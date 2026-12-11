//! Drawing the interface over the world: the race HUD, the preview, the results and the field view.

use super::*;
use crate::hud::HudInfo;
use crate::{debugview, hud};

impl Game {
    pub(super) fn draw_interface(&self, camera3d: &Camera3D) {
        let fonts = &self.fonts;
        let device = self.input.device();
        match self.screen {
            Screen::Title | Screen::Loading | Screen::Generation => {}
            Screen::Preview => self.draw_preview_hud(),
            Screen::Options => hud::draw_options(&self.options_view()),
            Screen::Racing => self.draw_race_hud(camera3d),
            Screen::Results => {
                let splits: Vec<f32> = self.course.flags.iter().filter_map(|f| f.split).collect();
                hud::draw_results(
                    self.final_position,
                    self.finish_time,
                    self.records.best(self.seed, &self.terrain.spec()),
                    self.new_record,
                    &splits,
                    &help::results(device),
                    fonts,
                );
            }
        }
        self.draw_touch();
        // The race HUD draws its own banners; elsewhere only gamepad notices
        // and the like reach here.
        if let (true, Some((label, remaining))) = (self.screen != Screen::Racing, &self.message) {
            hud::draw_banner(label, *remaining, fonts);
        }
    }

    fn draw_race_hud(&self, camera3d: &Camera3D) {
        let minimap = (!self.minimap_line.is_empty()).then(|| hud::Minimap {
            line: &self.minimap_line,
            over: &self.minimap_over,
            player: Vec2::new(self.vehicle.pos.x, self.vehicle.pos.z),
            rivals: self
                .cpu_drivers
                .iter()
                .map(|d| {
                    (
                        Vec2::new(d.vehicle.pos.x, d.vehicle.pos.z),
                        Color::new(d.colour.x, d.colour.y, d.colour.z, 1.0),
                    )
                })
                .collect(),
            target: self.course.target().map(|f| Vec2::new(f.pos.x, f.pos.z)),
        });
        let info = HudInfo {
            minimap,
            position: self.race_position().filter(|&(_, field)| field > 1),
            clock: self.clock,
            speed_kmh: self.vehicle.speed() * 3.6,
            flags_taken: self.course.next,
            flags_total: self.course.flags.len(),
            target_noun: crate::course::TARGET_NOUN,
            seed: self.seed,
            best: self.records.best(self.seed, &self.terrain.spec()),
            target: self.course.target().map(|flag| flag.pos),
            buggy: self.vehicle.pos,
            camera: camera3d,
            camera_label: if self.noclip {
                "NOCLIP"
            } else {
                self.camera.mode.label()
            },
            fps: self.fps,
            debug: self.show_debug.then(|| hud::DebugInfo {
                throttle: self.last_controls.throttle,
                steer: self.last_controls.steer,
                boost: self.last_controls.boost,
                handbrake: self.last_controls.handbrake,
                grounded: self.vehicle.grounded_wheels(),
                boost_charge: self.vehicle.boost,
                position: self.vehicle.pos,
            }),
            message: self.countdown_message().or_else(|| self.message.clone()),
            airtime: self.airtime,
            boost: self.vehicle.boost,
            boosting: self.vehicle.boosting,
            pause: self.pause_view(),
            fonts: &self.fonts,
        };
        hud::draw_race_hud(&info);
    }

    /// Draws the F4 field inspector instead of the usual scene: a straight-down
    /// orthographic view of the whole generated arena, coloured by whichever
    /// `WorldField` layer is selected.
    ///
    /// Bypasses `gfx::Renderer` entirely - the shadow pass, reflection pass and
    /// bloom chain all exist to light a scene, and there is nothing to light
    /// here, just raw field data drawn with macroquad's default vertex-coloured
    /// material. That keeps this a self-contained detour from the normal draw
    /// path rather than another mode threaded through the whole pipeline.
    pub(super) fn draw_field_view(&mut self) {
        clear_background(BLACK);

        let field = self.terrain.field();
        let (centre, half_extent) = debugview::layer_extent(field, self.field_view.layer);
        let mesh = debugview::build_mesh(field, self.field_view.layer);

        set_camera(&debugview::top_down_camera(centre, half_extent));
        draw_mesh(&mesh);
        set_default_camera();

        hud::draw_field_view_hud(self.field_view.layer.label(), &self.fonts);
    }

    fn draw_preview_hud(&self) {
        let Some(preview) = &self.preview else {
            return;
        };
        hud::draw_preview(&hud::PreviewInfo {
            seed: self.seed,
            towns: self
                .terrain
                .towns()
                .iter()
                .map(|town| town.name.as_str())
                .collect(),
            length_m: preview.length(),
            stops: self.course.flags.len(),
            target_noun: crate::course::TARGET_NOUN,
            best: self.records.best(self.seed, &self.terrain.spec()),
            minimap: hud::Minimap {
                line: preview.line(),
                over: &[],
                player: preview.position(),
                rivals: Vec::new(),
                target: None,
            },
            help: help::preview(self.input.device()),
            fonts: &self.fonts,
        });
    }

    /// The "3 / 2 / 1" banner, which takes priority over any other message.
    fn countdown_message(&self) -> Option<(String, f32)> {
        (self.countdown > 0.0).then(|| (format!("{}", self.countdown.ceil() as i32), 1.0))
    }
}
