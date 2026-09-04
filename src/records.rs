//! Fastest time per seed, persisted between sessions.
//!
//! The file is a plain `seed<tab>seconds` table next to the executable's working
//! directory. Human-readable and trivially editable on purpose - it is a lap
//! time table, not a save game worth protecting.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

const FILE_NAME: &str = "records.txt";

pub struct Records {
    best: BTreeMap<u64, f32>,
    path: PathBuf,
}

impl Records {
    /// Loads the table, treating any read or parse failure as "no records yet".
    pub fn load() -> Self {
        let path = PathBuf::from(FILE_NAME);
        let mut best = BTreeMap::new();

        if let Ok(text) = fs::read_to_string(&path) {
            for line in text.lines() {
                let mut fields = line.split_whitespace();
                let (Some(seed), Some(time)) = (fields.next(), fields.next()) else {
                    continue;
                };
                if let (Ok(seed), Ok(time)) = (seed.parse::<u64>(), time.parse::<f32>()) {
                    best.insert(seed, time);
                }
            }
        }

        Self { best, path }
    }

    pub fn best(&self, seed: u64) -> Option<f32> {
        self.best.get(&seed).copied()
    }

    /// Records `time` for `seed` if it beats the stored one. Returns true when
    /// a new record was set.
    pub fn submit(&mut self, seed: u64, time: f32) -> bool {
        let improved = self.best.get(&seed).is_none_or(|&best| time < best);
        if improved {
            self.best.insert(seed, time);
            self.save();
        }
        improved
    }

    fn save(&self) {
        let mut text = String::from("# buggymadness fastest times: seed<tab>seconds\n");
        for (seed, time) in &self.best {
            text.push_str(&format!("{seed}\t{time:.3}\n"));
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
