//! Fastest time per seed and mode, persisted between sessions.
//!
//! The file is a plain `seed<tab>seconds` table next to the executable's working
//! directory. Human-readable and trivially editable on purpose - it is a lap
//! time table, not a save game worth protecting. Road race times are the same
//! line with the seed written `road:<seed>`, so a file from before that mode
//! existed still reads as flag rally times. The seed carries an `@<world>`
//! suffix too - [`WorldScale::fingerprint`] - since the same seed at another
//! world scale is another course; a line without one dates from before the
//! world grew, was set on terrain that no longer exists, and is kept in the
//! file but never matched.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use crate::course::Mode;
use crate::world::WorldScale;

const FILE_NAME: &str = "records.txt";
/// Written before the seed of a road race time.
const ROAD_PREFIX: &str = "road:";
/// Separates a seed from its world fingerprint.
const WORLD_SEPARATOR: char = '@';

/// One table row's identity: mode, seed, and the world scale's fingerprint
/// (`None` for a legacy line from before world scales existed).
type Key = (Mode, u64, Option<u32>);

pub struct Records {
    best: BTreeMap<Key, f32>,
    path: PathBuf,
}

impl Records {
    /// Loads the table, treating any read or parse failure as "no records yet".
    pub fn load() -> Self {
        let path = crate::storage::data_path(FILE_NAME);
        let mut best = BTreeMap::new();

        if let Ok(text) = fs::read_to_string(&path) {
            for line in text.lines() {
                let mut fields = line.split_whitespace();
                let (Some(seed), Some(time)) = (fields.next(), fields.next()) else {
                    continue;
                };
                let (mode, seed) = match seed.strip_prefix(ROAD_PREFIX) {
                    Some(seed) => (Mode::Road, seed),
                    None => (Mode::Flags, seed),
                };
                let (seed, world) = match seed.split_once(WORLD_SEPARATOR) {
                    Some((seed, world)) => match u32::from_str_radix(world, 16) {
                        Ok(world) => (seed, Some(world)),
                        Err(_) => continue,
                    },
                    None => (seed, None),
                };
                if let (Ok(seed), Ok(time)) = (seed.parse::<u64>(), time.parse::<f32>()) {
                    best.insert((mode, seed, world), time);
                }
            }
        }

        Self { best, path }
    }

    pub fn best(&self, mode: Mode, seed: u64, scale: &WorldScale) -> Option<f32> {
        self.best
            .get(&(mode, seed, Some(scale.fingerprint())))
            .copied()
    }

    /// Records `time` for `seed` in `mode`, on a world of `scale`, if it beats
    /// the stored one. Returns true when a new record was set.
    pub fn submit(&mut self, mode: Mode, seed: u64, scale: &WorldScale, time: f32) -> bool {
        let key = (mode, seed, Some(scale.fingerprint()));
        let improved = self.best.get(&key).is_none_or(|&best| time < best);
        if improved {
            self.best.insert(key, time);
            self.save();
        }
        improved
    }

    fn save(&self) {
        let mut text = String::from(
            "# buggymadness fastest times: seed@world<tab>seconds (road:seed for road races)\n",
        );
        for (&(mode, seed, world), time) in &self.best {
            let prefix = if mode == Mode::Road { ROAD_PREFIX } else { "" };
            let world = world.map_or(String::new(), |w| format!("{WORLD_SEPARATOR}{w:08x}"));
            text.push_str(&format!("{prefix}{seed}{world}\t{time:.3}\n"));
        }
        // A failed write costs a record, not the run in progress - so it is
        // reported and otherwise ignored.
        if let Err(error) = fs::write(&self.path, text) {
            eprintln!("could not write {}: {error}", self.path.display());
        }
    }
}

/// Formats a duration as `M:SS.mmm`, the usual stopwatch layout.
pub fn format_time(seconds: f32) -> String {
    let minutes = (seconds / 60.0).floor();
    let rest = seconds - minutes * 60.0;
    format!("{minutes:.0}:{rest:06.3}")
}
