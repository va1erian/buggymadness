//! The picker's worker threads: they summarise the tracks the screen wants, most wanted first.
//!
//! The screen publishes an ordered list of what it wants ([`Pool::want`]);
//! an idle worker takes the first entry no other worker is on. Paging just
//! publishes a new list, so work for tiles that scrolled away is dropped
//! before it starts - a build already under way cannot be stopped, but
//! finishes into the cache. A worker hands back the heavy [`Keep`] only for
//! the track selected when it finishes; any other it drops on its own
//! thread, so a whole world is never freed on the UI thread.

use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

use super::source::{summarise, summarise_loaded, Keep, Loaded, TrackSummary};
use super::Key;
use crate::world::WorldSpec;

/// Where a job's world comes from.
#[derive(Clone)]
pub(crate) enum Source {
    /// Grown from nothing, from this scale and these params.
    Grow(WorldSpec),
    /// Already loaded by the game: only summed up.
    Loaded(Loaded),
}

/// One track to summarise.
#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) key: Key,
    pub(crate) source: Source,
}

/// A finished job: the summary (`None` if generation panicked), and the
/// keep if the track was selected when it finished.
pub(crate) struct Done {
    pub(crate) key: Key,
    pub(crate) summary: Option<TrackSummary>,
    pub(crate) keep: Option<Keep>,
}

#[derive(Default)]
struct State {
    wanted: Vec<Job>,
    running: HashSet<Key>,
    /// Finished and sent, but not yet read by [`Pool::finished`]: not to be
    /// built again meanwhile.
    unread: HashSet<Key>,
    selected: Option<Key>,
    quit: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

pub(crate) struct Pool {
    shared: Arc<Shared>,
    done: Receiver<Done>,
}

/// How many workers to run. Each build already fans out across every core
/// for its heaviest passes, so more workers mostly overlap the serial parts;
/// and each holds a whole world while it works. A handheld gets one.
/// `PICKER_WORKERS=n` overrides it, for measuring.
pub(crate) fn worker_count() -> usize {
    if let Some(n) = std::env::var("PICKER_WORKERS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    {
        return n.clamp(1, 8);
    }
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    if cfg!(target_os = "android") {
        1
    } else {
        cores.saturating_sub(1).clamp(1, 3)
    }
}

impl Pool {
    pub(crate) fn new(workers: usize) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
        });
        let (send, done) = channel();
        for index in 0..workers {
            let (shared, send) = (shared.clone(), send.clone());
            std::thread::Builder::new()
                .name(format!("picker-{index}"))
                .spawn(move || work(&shared, &send))
                .expect("could not start a picker thread");
        }
        Self { shared, done }
    }

    /// Replaces the wish list: `jobs`, most wanted first, with `selected`
    /// the track whose keep is worth handing back.
    pub(crate) fn want(&self, jobs: Vec<Job>, selected: Option<Key>) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.wanted = jobs
                .into_iter()
                .filter(|j| !state.unread.contains(&j.key))
                .collect();
            state.selected = selected;
        }
        self.shared.wake.notify_all();
    }

    /// The tracks being built now.
    pub(crate) fn running(&self) -> HashSet<Key> {
        self.shared
            .state
            .lock()
            .map(|s| s.running.clone())
            .unwrap_or_default()
    }

    /// Every job finished since the last call.
    pub(crate) fn finished(&self) -> Vec<Done> {
        let done: Vec<Done> = self.done.try_iter().collect();
        if let Ok(mut state) = self.shared.state.lock() {
            for d in &done {
                state.unread.remove(&d.key);
            }
        }
        done
    }
}

impl Drop for Pool {
    /// Lets the workers go. One mid-build finishes first and then exits;
    /// nothing waits for it.
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.quit = true;
            state.wanted.clear();
        }
        self.shared.wake.notify_all();
    }
}

/// A worker's life: take the most wanted job nobody is on, build it, report.
fn work(shared: &Shared, send: &Sender<Done>) {
    loop {
        let job = {
            let Ok(mut state) = shared.state.lock() else {
                return;
            };
            loop {
                if state.quit {
                    return;
                }
                let free = state.wanted.iter().position(|j| {
                    !state.running.contains(&j.key) && !state.unread.contains(&j.key)
                });
                if let Some(index) = free {
                    let job = state.wanted.remove(index);
                    state.running.insert(job.key);
                    break job;
                }
                state = match shared.wake.wait(state) {
                    Ok(state) => state,
                    Err(_) => return,
                };
            }
        };
        let seed = job.key.0;
        let built = catch_unwind(AssertUnwindSafe(|| match &job.source {
            Source::Grow(spec) => {
                let (summary, keep) = summarise(seed, *spec);
                (summary, Some(keep))
            }
            Source::Loaded(loaded) => (summarise_loaded(seed, loaded), None),
        }));
        let (summary, keep) = match built {
            Ok((summary, keep)) => (Some(summary), keep),
            Err(_) => (None, None),
        };
        let Ok(mut state) = shared.state.lock() else {
            return;
        };
        state.running.remove(&job.key);
        // Anything not selected is dropped here, on this thread.
        let (keep, dropped) = if state.selected == Some(job.key) {
            (keep, None)
        } else {
            (None, keep)
        };
        state.unread.insert(job.key);
        let sent = send.send(Done {
            key: job.key,
            summary,
            keep,
        });
        drop(state);
        drop(dropped);
        if sent.is_err() {
            return;
        }
    }
}
