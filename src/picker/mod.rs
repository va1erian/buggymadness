//! The title screen's track picker: nine seeds at a time, each summarised in the background.
//!
//! A page shows seeds `base` to `base + 8`. Each tile's track is grown on a
//! small pool of worker threads ([`pool`]), most wanted first, and summed up
//! through [`source`] - the one module here that knows how a world is made.
//! Summaries are cached by seed and world (its scale and generation
//! params, see [`WorldSpec::fingerprint`]); the heavy [`Keep`] that lets
//! a picked track start without being grown again is held only for the
//! selected tile and the one before it (just the selected one on a handheld).

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use macroquad::prelude::*;

pub(crate) mod layout;
mod lru;
mod pool;
pub(crate) mod source;

use lru::Lru;
use pool::{Job, Pool, Source};
pub(crate) use source::{Keep, Loaded, TrackStats, TrackSummary};

use crate::world::WorldSpec;

/// Tiles on a page, and how many to a row.
pub(crate) const TILES: usize = 9;
pub(crate) const COLUMNS: usize = 3;
/// The largest seed the title screen takes.
pub(crate) const MAX_SEED: u64 = 999_999_999_999;
/// How long the selection has to rest on a tile whose world was let go
/// before that world is grown again, in seconds.
const DWELL: f32 = 0.6;

/// A track's identity: its seed, and its [`WorldSpec::fingerprint`].
pub(crate) type Key = (u64, u32);

/// How many keeps to hold: two on a desktop, one on a handheld, since each
/// is a whole world.
fn keep_capacity() -> usize {
    if cfg!(target_os = "android") {
        1
    } else {
        2
    }
}

/// How many summaries to cache - a few pages' worth of thumbnails.
fn summary_capacity() -> usize {
    TILES * if cfg!(target_os = "android") { 3 } else { 6 }
}

/// Where a tile's track is.
pub(crate) enum Tile<'a> {
    /// Queued.
    Waiting,
    /// A worker is growing it.
    Building,
    Ready(&'a TrackSummary, Option<&'a Texture2D>),
    /// Generation panicked.
    Failed,
}

pub(crate) struct Picker {
    base: u64,
    selected: usize,
    /// Started on the first update on the title screen, so tools that never
    /// show it never start threads.
    pool: Option<Pool>,
    /// `None` for a seed whose generation failed.
    summaries: HashMap<Key, Option<TrackSummary>>,
    /// Uploaded thumbnails, for the tiles showing.
    textures: HashMap<Key, Texture2D>,
    keeps: Lru<Key, Keep>,
    running: HashSet<Key>,
    /// The world already loaded, waiting to be summed up without growing it
    /// again.
    loaded: Option<(Key, Loaded)>,
    /// Seconds the selection has rested where it is.
    dwell: f32,
    /// What was last asked of the pool, so it is only told of changes.
    asked: Option<(Vec<Key>, Option<Key>)>,
    /// The fingerprint of the world tiles are being grown as.
    fingerprint: u32,
    /// When the page now showing started filling, and how long all nine
    /// took once they had.
    fill_started: Option<Instant>,
    fill_seconds: Option<f32>,
}

impl Default for Picker {
    fn default() -> Self {
        Self {
            base: 0,
            selected: 0,
            pool: None,
            summaries: HashMap::new(),
            textures: HashMap::new(),
            keeps: Lru::new(keep_capacity()),
            running: HashSet::new(),
            loaded: None,
            dwell: 0.0,
            asked: None,
            fingerprint: 0,
            fill_started: None,
            fill_seconds: None,
        }
    }
}

/// `base` moved by `pages` pages, kept to the seeds there are.
pub(crate) fn paged(base: u64, pages: i64) -> u64 {
    let step = TILES as u64 * pages.unsigned_abs();
    let moved = if pages < 0 {
        base.saturating_sub(step)
    } else {
        base.saturating_add(step)
    };
    moved.min(MAX_SEED - (TILES as u64 - 1))
}

/// The selection after moving `dx` across and `dy` down from `selected`,
/// and the pages that crosses: past either side of the grid is the next or
/// previous page, coming in on its far side.
pub(crate) fn stepped(selected: usize, dx: i32, dy: i32) -> (usize, i64) {
    let rows = (TILES / COLUMNS) as i32;
    let row = (selected / COLUMNS) as i32 + dy;
    let column = (selected % COLUMNS) as i32 + dx;
    let pages = column.div_euclid(COLUMNS as i32);
    let column = column.rem_euclid(COLUMNS as i32);
    let row = row.clamp(0, rows - 1);
    ((row * COLUMNS as i32 + column) as usize, pages as i64)
}

impl Picker {
    /// The first seed on the page.
    pub(crate) fn base(&self) -> u64 {
        self.base
    }

    pub(crate) fn selected(&self) -> usize {
        self.selected
    }

    pub(crate) fn selected_seed(&self) -> u64 {
        self.base + self.selected as u64
    }

    /// Shows the page starting at `seed`, its first tile selected.
    pub(crate) fn set_base(&mut self, seed: u64) {
        self.base = seed.min(MAX_SEED - (TILES as u64 - 1));
        self.select(0);
    }

    /// Shows `seed`: selected where it is if it is on this page, else on a
    /// page of its own.
    pub(crate) fn show_seed(&mut self, seed: u64) {
        match seed.checked_sub(self.base) {
            Some(offset) if offset < TILES as u64 => self.select(offset as usize),
            _ => self.set_base(seed),
        }
    }

    /// Turns `pages` pages on, keeping the selection where it is on screen.
    pub(crate) fn page(&mut self, pages: i64) {
        self.base = paged(self.base, pages);
        self.dwell = 0.0;
    }

    /// Moves the selection, turning the page past either side.
    pub(crate) fn step(&mut self, dx: i32, dy: i32) {
        let (selected, pages) = stepped(self.selected, dx, dy);
        if pages != 0 {
            self.page(pages);
        }
        self.select(selected);
    }

    pub(crate) fn select(&mut self, index: usize) {
        if index != self.selected {
            self.dwell = 0.0;
        }
        self.selected = index.min(TILES - 1);
    }

    fn key(&self, seed: u64) -> Key {
        (seed, self.fingerprint)
    }

    /// Tile `index` of the page showing.
    pub(crate) fn tile(&self, index: usize) -> Tile<'_> {
        let key = self.key(self.base + index as u64);
        match self.summaries.get(&key) {
            Some(Some(summary)) => Tile::Ready(summary, self.textures.get(&key)),
            Some(None) => Tile::Failed,
            None if self.running.contains(&key) => Tile::Building,
            None => Tile::Waiting,
        }
    }

    /// The selected tile's summary, once there is one.
    pub(crate) fn selected_summary(&self) -> Option<&TrackSummary> {
        let key = self.key(self.selected_seed());
        self.summaries.get(&key).and_then(Option::as_ref)
    }

    /// How long the page showing took to fill, once it has.
    pub(crate) fn fill_seconds(&self) -> Option<f32> {
        self.fill_seconds
    }

    /// Offers the world the game has loaded, so its tile is summed up from
    /// it rather than grown again.
    pub(crate) fn offer_loaded(&mut self, seed: u64, spec: &WorldSpec, loaded: Loaded) {
        let key = (seed, spec.fingerprint());
        if !self.summaries.contains_key(&key) && self.loaded.as_ref().is_none_or(|l| l.0 != key) {
            self.loaded = Some((key, loaded));
            self.asked = None;
        }
    }

    /// Whether the keep for `seed` as `spec` is held.
    pub(crate) fn holds(&self, seed: u64, spec: &WorldSpec) -> bool {
        self.keeps.contains(&(seed, spec.fingerprint()))
    }

    /// Takes the keep for `seed` as `spec`, if one is held.
    pub(crate) fn take_keep(&mut self, seed: u64, spec: &WorldSpec) -> Option<Keep> {
        self.keeps.take(&(seed, spec.fingerprint()))
    }

    /// Stops asking for tracks and lets every keep go - a race is starting,
    /// and needs the memory and the cores. A build already under way
    /// finishes into the cache.
    pub(crate) fn suspend(&mut self) {
        if let Some(pool) = &self.pool {
            pool.want(Vec::new(), None);
        }
        self.asked = None;
        let keeps = self.keeps.drain();
        if !keeps.is_empty() {
            // A whole world takes a moment to free; not on this thread.
            std::thread::spawn(move || drop(keeps));
        }
    }

    /// Once a frame on the title screen: collects finished tracks, uploads
    /// the page's thumbnails and tells the pool what is wanted now. A new
    /// scale or new params re-key every tile, so the page grows afresh.
    pub(crate) fn update(&mut self, dt: f32, spec: &WorldSpec) {
        self.dwell += dt;
        if spec.fingerprint() != self.fingerprint {
            self.fingerprint = spec.fingerprint();
            self.asked = None;
            self.textures.clear();
            self.suspend();
        }
        let pool = self
            .pool
            .get_or_insert_with(|| Pool::new(pool::worker_count()));
        for done in pool.finished() {
            if let Some(keep) = done.keep {
                if let Some(evicted) = self.keeps.put(done.key, keep) {
                    std::thread::spawn(move || drop(evicted));
                }
            }
            if self.loaded.as_ref().is_some_and(|l| l.0 == done.key) {
                self.loaded = None;
            }
            self.summaries.insert(done.key, done.summary);
        }
        self.running = pool.running();
        let visible: Vec<Key> = (0..TILES as u64).map(|i| self.key(self.base + i)).collect();
        self.upload(&visible);
        self.evict();
        self.ask(spec, visible);
        self.time_fill();
    }

    /// Uploads the thumbnails of the tiles showing, and lets the rest go.
    fn upload(&mut self, visible: &[Key]) {
        self.textures.retain(|key, _| visible.contains(key));
        for key in visible {
            if self.textures.contains_key(key) {
                continue;
            }
            if let Some(Some(summary)) = self.summaries.get(key) {
                let t = &summary.thumbnail;
                let texture = Texture2D::from_rgba8(t.width as u16, t.height as u16, &t.rgba);
                texture.set_filter(FilterMode::Linear);
                self.textures.insert(*key, texture);
            }
        }
    }

    /// Forgets the summaries furthest from the page showing, past the cache's size.
    fn evict(&mut self) {
        let capacity = summary_capacity();
        if self.summaries.len() <= capacity {
            return;
        }
        let (base, fingerprint) = (self.base, self.fingerprint);
        let mut keys: Vec<Key> = self.summaries.keys().copied().collect();
        keys.sort_by_key(|&(seed, f)| (f != fingerprint, seed.abs_diff(base)));
        for key in &keys[capacity..] {
            self.summaries.remove(key);
        }
    }

    /// Tells the pool what is wanted: the loaded world's summary, then the
    /// selected tile, then the rest of the page in order, and last - once
    /// the selection has rested on it - the selected tile's world again, if
    /// it was let go.
    fn ask(&mut self, spec: &WorldSpec, visible: Vec<Key>) {
        let selected = visible[self.selected];
        let missing = |key: &Key| !self.summaries.contains_key(key);
        let mut order: Vec<Key> = std::iter::once(selected)
            .chain(visible.iter().copied())
            .filter(missing)
            .collect();
        order.dedup();
        if !order.contains(&selected)
            && self.dwell > DWELL
            && !self.keeps.contains(&selected)
            && matches!(self.summaries.get(&selected), Some(Some(_)))
        {
            order.push(selected);
        }
        let loaded = self.loaded.as_ref().filter(|l| missing(&l.0));
        let mut keys = order.clone();
        if let Some((key, _)) = loaded {
            keys.insert(0, *key);
        }
        let wish = (keys, Some(selected));
        if self.asked.as_ref() == Some(&wish) {
            return;
        }
        let mut jobs: Vec<Job> = order
            .into_iter()
            .map(|key| Job {
                key,
                source: Source::Grow(*spec),
            })
            .collect();
        if let Some((key, loaded)) = loaded {
            // Growing it again would be wasted: the same seed's job is
            // dropped in its favour.
            jobs.retain(|j| j.key != *key);
            jobs.insert(
                0,
                Job {
                    key: *key,
                    source: Source::Loaded(loaded.clone()),
                },
            );
        }
        if let Some(pool) = &self.pool {
            pool.want(jobs, Some(selected));
        }
        self.asked = Some(wish);
    }

    /// Starts the clock when a page starts filling, and stops it when it is full.
    fn time_fill(&mut self) {
        let full = (0..TILES).all(|i| matches!(self.tile(i), Tile::Ready(..) | Tile::Failed));
        match (full, self.fill_started) {
            (false, None) => {
                self.fill_started = Some(Instant::now());
                self.fill_seconds = None;
            }
            (true, Some(started)) => {
                self.fill_seconds = Some(started.elapsed().as_secs_f32());
                self.fill_started = None;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
