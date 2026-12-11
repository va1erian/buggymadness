//! Fastest time per seed and world, persisted between sessions.
//!
//! The file is a plain `road:<seed>@<world><tab>seconds` table next to the
//! executable's working directory. Human-readable and trivially editable on
//! purpose - it is a lap time table, not a save game worth protecting. The
//! `@<world>` suffix is [`WorldSpec::fingerprint`], since the same seed at
//! another world scale, or built with other generation params, is another
//! course (with the default params it is the scale's own fingerprint, so
//! records from before the params existed still count); a `road:` line without one dates
//! from before the world grew, was set on terrain that no longer exists, and is
//! kept in the file but never matched. Lines without the `road:` prefix are
//! times from the flag rally the game used to have; they are no longer read,
//! but are written back untouched so an old file loses nothing.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use crate::world::WorldSpec;

const FILE_NAME: &str = "records.txt";
/// Written before the seed of a race time.
const ROAD_PREFIX: &str = "road:";
/// Separates a seed from its world fingerprint.
const WORLD_SEPARATOR: char = '@';

/// One table row's identity: seed, and the world scale's fingerprint (`None`
/// for a legacy line from before world scales existed).
type Key = (u64, Option<u32>);

pub struct Records {
    best: BTreeMap<Key, f32>,
    /// Flag rally lines from an older file, kept verbatim.
    legacy: Vec<String>,
    path: PathBuf,
}

impl Records {
    /// Loads the table, treating any read or parse failure as "no records yet".
    pub fn load() -> Self {
        let path = crate::storage::data_path(FILE_NAME);
        let mut best = BTreeMap::new();
        let mut legacy = Vec::new();

        if let Ok(text) = fs::read_to_string(&path) {
            for line in text.lines() {
                let mut fields = line.split_whitespace();
                let (Some(seed), Some(time)) = (fields.next(), fields.next()) else {
                    continue;
                };
                let Some(seed) = seed.strip_prefix(ROAD_PREFIX) else {
                    if !line.starts_with('#') {
                        legacy.push(line.to_owned());
                    }
                    continue;
                };
                let (seed, world) = match seed.split_once(WORLD_SEPARATOR) {
                    Some((seed, world)) => match u32::from_str_radix(world, 16) {
                        Ok(world) => (seed, Some(world)),
                        Err(_) => continue,
                    },
                    None => (seed, None),
                };
                if let (Ok(seed), Ok(time)) = (seed.parse::<u64>(), time.parse::<f32>()) {
                    best.insert((seed, world), time);
                }
            }
        }

        Self { best, legacy, path }
    }

    pub fn best(&self, seed: u64, spec: &WorldSpec) -> Option<f32> {
        self.best.get(&(seed, Some(spec.fingerprint()))).copied()
    }

    /// Records `time` for `seed`, on a world made as `spec`, if it beats the
    /// stored one. Returns true when a new record was set.
    pub fn submit(&mut self, seed: u64, spec: &WorldSpec, time: f32) -> bool {
        let key = (seed, Some(spec.fingerprint()));
        let improved = self.best.get(&key).is_none_or(|&best| time < best);
        if improved {
            self.best.insert(key, time);
            self.save();
        }
        improved
    }

    fn save(&self) {
        let mut text = String::from("# buggymadness fastest times: road:seed@world<tab>seconds\n");
        for (&(seed, world), time) in &self.best {
            let world = world.map_or(String::new(), |w| format!("{WORLD_SEPARATOR}{w:08x}"));
            text.push_str(&format!("{ROAD_PREFIX}{seed}{world}\t{time:.3}\n"));
        }
        for line in &self.legacy {
            text.push_str(line);
            text.push('\n');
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
