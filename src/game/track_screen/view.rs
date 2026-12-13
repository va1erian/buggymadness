//! What the track screen draws over its fly-over, gathered from the game for one frame.

use macroquad::prelude::*;

use crate::game::showroom::{CONFIRM, STEPS};
use crate::game::{help, Game};
use crate::hud::{self, TrackMap, TrackName, TrackView};
use crate::input::Device;

impl Game {
    /// The track screen's interface - over the fly-over if `world`, else
    /// (while its first world grows) on its own.
    pub(in crate::game) fn draw_track_hud(&self, world: bool) {
        let (width, height) = (screen_width(), screen_height());
        let device = self.input.device();
        let layout = hud::select_layout(width, height, device == Device::Touch);
        let t = &self.track;
        // The words and the map are of the world loaded: only once it is the
        // track's.
        let facts = t.facts.filter(|f| world && f.seed == self.seed);
        let towns = match facts {
            Some(_) => self
                .terrain
                .towns()
                .iter()
                .map(|town| town.name.as_str())
                .collect(),
            None => Vec::new(),
        };
        let best = facts.and_then(|_| self.records.best(self.seed, &self.terrain.spec()));
        let map = self
            .preview
            .as_ref()
            .filter(|_| facts.is_some())
            .map(|fly| TrackMap {
                line: fly.line(),
                camera: fly.position(),
                reveal: t.reveal(),
            });
        let (stage, _) = crate::loading::current();
        hud::draw_track(&TrackView {
            layout,
            steps: &STEPS,
            name: TrackName {
                from: t.name.from,
                to: t.name.to,
                roll: t.roll(),
                previous: t.name.previous,
                direction: t.direction as f32,
            },
            facts,
            towns,
            best,
            info_in: t.info_in(),
            info_out: t.info_out(),
            count: t.count(),
            direction: t.direction as f32,
            generating: t.generating(),
            stage,
            fraction: self.loading_shown,
            map,
            veil: if world { t.veil() } else { 0.0 },
            opened: t.opened,
            leaving: t.leaving.map(|l| l / CONFIRM),
            kicks: t.kicks,
            clock: t.clock,
            arrows: world,
            help: help::track(device, !world),
            fonts: &self.fonts,
        });
    }
}
