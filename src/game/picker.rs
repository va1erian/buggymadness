//! The title screen's track picker in the game: feeding it, drawing it, and racing what it picked.

use super::*;
use crate::hud;
use crate::hud::{PickerTile, PickerView, TileStatus};
use crate::input::Device;
use crate::picker::{layout::layout, Loaded, Tile, TrackStats, TILES};

/// "1 bridge", "2 bridges".
fn count(n: usize, noun: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{n} {noun}{s}")
}

/// A tile's lines about its track.
fn stat_lines(stats: &TrackStats) -> Vec<String> {
    vec![
        // A lap that passes over itself is a figure eight, and says so where
        // the tile has room.
        match stats.crossings {
            0 => format!("{:.1} km lap", stats.lap_m / 1000.0),
            _ => format!("{:.1} km figure eight", stats.lap_m / 1000.0),
        },
        format!(
            "{}  {}",
            count(stats.towns, "town"),
            count(stats.tunnels, "tunnel")
        ),
        format!(
            "{}  {}",
            count(stats.bridges, "bridge"),
            count(stats.jumps, "jump")
        ),
        if stats.caves > 0 {
            format!(
                "{}  {}",
                count(stats.set_pieces, "set piece"),
                count(stats.caves, "cave")
            )
        } else {
            count(stats.set_pieces, "set piece")
        },
    ]
}

impl Game {
    /// Keeps the picker growing the page showing - and summing up the world
    /// already loaded without growing it again.
    pub(super) fn feed_picker(&mut self, dt: f32) {
        let spec = self.tuning.world_spec();
        if self.terrain.spec() == spec {
            let loaded = Loaded::new(self.terrain.clone());
            self.picker.offer_loaded(self.seed, &spec, loaded);
        }
        self.picker.update(dt, &spec);
    }

    /// Opens the track screen on the selected tile: the world already loaded
    /// if it is that one, the picker's own if it holds it, or grown afresh.
    pub(super) fn race_picked(&mut self) {
        let seed = self.picker.selected_seed();
        let spec = self.tuning.world_spec();
        let keep = self.picker.take_keep(seed, &spec);
        self.picker.suspend();
        let loaded = seed == self.seed && self.terrain.spec() == spec;
        match keep {
            Some(keep) if !loaded => {
                self.track.wait(seed);
                self.preview_after_load = true;
                let (near, far) = ring_caches(&self.tuning, seed);
                self.loading = Some(worldgen::spawn_world_from(
                    seed,
                    keep,
                    near,
                    far,
                    self.sun(),
                ));
                self.screen = Screen::Loading;
            }
            keep => {
                if let Some(keep) = keep {
                    std::thread::spawn(move || drop(keep));
                }
                self.start_race(seed, true);
            }
        }
    }

    /// How long the picker's page took to fill, once it has - for
    /// `--picker-shot`.
    pub(crate) fn picker_fill_seconds(&self) -> Option<f32> {
        self.picker.fill_seconds()
    }

    /// Races the picker's selected tile, and says whether its world was
    /// already held - for `--picker-shot`.
    pub(crate) fn picker_race(&mut self) -> bool {
        let seed = self.picker.selected_seed();
        let held = self.picker.holds(seed, &self.tuning.world_spec());
        self.race_picked();
        held
    }

    /// Opens the custom generation screen, or goes back to the title from it
    /// without saving - for `--picker-shot`.
    pub(crate) fn show_generation(&mut self, open: bool) {
        if open {
            self.open_generation();
        } else {
            self.screen = Screen::Title;
        }
    }

    /// Whether the fly-over is showing - for `--picker-shot`.
    pub(crate) fn in_preview(&self) -> bool {
        self.screen == Screen::Preview
    }

    /// Lays the screens out for a touchscreen - for `--picker-shot`.
    pub(crate) fn assume_touch(&mut self) {
        self.input.assume_device(Device::Touch);
    }

    /// Turns the picker's page - for `--picker-shot`.
    pub(crate) fn picker_page(&mut self, pages: i64) {
        self.picker.page(pages);
        self.seed_input = self.picker.base().to_string();
    }

    /// The loading screen's stage and progress, never going backwards: a
    /// picker build still finishing reports to the same bar.
    pub(super) fn loading_progress(&mut self) -> (&'static str, f32) {
        let (stage, fraction) = crate::loading::current();
        self.loading_shown = self.loading_shown.max(fraction);
        (stage, self.loading_shown)
    }

    /// The title screen: the picker over a plain backdrop - no world behind
    /// it, so the GPU and the cores are left to the tracks being grown.
    pub(super) fn draw_title_screen(&mut self) {
        clear_background(Color::new(0.05, 0.06, 0.08, 1.0));
        let device = self.input.device();
        let (width, height) = (screen_width(), screen_height());
        let layout = layout(width, height, device == Device::Touch);
        let spec = self.tuning.world_spec();
        let tiles = (0..TILES)
            .map(|index| {
                let seed = self.picker.base() + index as u64;
                let (status, thumbnail, lines) = match self.picker.tile(index) {
                    Tile::Waiting => (TileStatus::Waiting, None, Vec::new()),
                    Tile::Building => (TileStatus::Building, None, Vec::new()),
                    Tile::Failed => (TileStatus::Failed, None, Vec::new()),
                    Tile::Ready(summary, texture) => {
                        (TileStatus::Ready, texture, stat_lines(&summary.stats))
                    }
                };
                PickerTile {
                    rect: layout.tiles[index],
                    seed,
                    thumbnail,
                    lines,
                    best: self.records.best(seed, &spec),
                    status,
                    selected: index == self.picker.selected(),
                }
            })
            .collect();
        let base = self.picker.base();
        let seeds = if self.seed_typed.is_some() {
            format!("SEED {}", self.seed_input)
        } else {
            format!("SEEDS {base} - {}", base + TILES as u64 - 1)
        };
        let mut help = help::title(device, &self.bindings);
        help.truncate(2);
        hud::draw_picker(
            &PickerView {
                header: layout.header,
                footer: layout.footer,
                tiles,
                seeds,
                typing: self.seed_typed.is_some(),
                badge: super::generation::badge(&spec.generation),
                help,
                time: get_time() as f32,
            },
            &self.fonts,
        );
        self.draw_touch();
        if let Some((label, remaining)) = &self.message {
            hud::draw_banner(label, *remaining, &self.fonts);
        }
        self.show_track_still();
    }

    /// The selected track's picture on a handheld's second screen, while
    /// the track, the car and the time are being chosen.
    pub(super) fn show_track_still(&mut self) {
        let spec = self.tuning.world_spec();
        if let Some(summary) = self.picker.selected_summary() {
            let t = &summary.thumbnail;
            let id = summary.seed ^ (u64::from(spec.fingerprint()) << 40);
            self.second_screen
                .show_still(id, t.width, t.height, &t.rgba);
        }
    }
}
