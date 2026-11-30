//! A tiny frame profiler for chasing hitches: named sections timed on the
//! main thread, reported once a second (average and worst) and on any frame
//! that runs long. Enabled with `PERF_LOG=1`; otherwise every call is a
//! cheap no-op. On Android, where there is no environment to set at run
//! time, build the APK with `PERF_LOG=1` in the environment: it is read at
//! compile time and reports to logcat (`adb logcat -s SAPP`).

use std::cell::RefCell;
use std::time::Instant;

/// A frame longer than this, in milliseconds, is reported on its own.
const SLOW_FRAME_MS: f64 = 20.0;

#[derive(Default)]
struct State {
    enabled: bool,
    frame_start: Option<Instant>,
    /// This frame's sections, in the order first seen.
    frame: Vec<(&'static str, f64)>,
    /// Over the current second: per section, total and worst.
    window: Vec<(&'static str, f64, f64)>,
    window_frames: u32,
    window_worst_frame: f64,
    window_start: Option<Instant>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        enabled: enabled(),
        ..Default::default()
    });
}

fn enabled() -> bool {
    std::env::var("PERF_LOG").is_ok()
        || (cfg!(target_os = "android") && option_env!("PERF_LOG").is_some())
}

/// Reports a line: to stderr, or to logcat on Android where stderr goes nowhere.
fn report(line: &str) {
    if cfg!(target_os = "android") {
        macroquad::miniquad::error!("{}", line);
    } else {
        eprintln!("{line}");
    }
}

#[cfg(target_os = "android")]
#[link(name = "GLESv2")]
extern "C" {
    fn glFinish();
}

/// With `PERF_SYNC` set at compile time (Android only), waits for the GPU at the
/// end of every timed section, so each section's time includes the GPU work it
/// queued instead of whichever later call the driver happened to block in.
/// It slows the frame down: use it to compare sections, not for the fps.
fn gpu_sync() {
    #[cfg(target_os = "android")]
    if option_env!("PERF_SYNC").is_some() {
        unsafe {
            macroquad::prelude::get_internal_gl().flush();
            glFinish();
        }
    }
}

/// Times `f` as the section `name` of the current frame.
pub fn time<T>(name: &'static str, f: impl FnOnce() -> T) -> T {
    let enabled = STATE.with(|s| s.borrow().enabled);
    if !enabled {
        return f();
    }
    let start = Instant::now();
    let out = f();
    gpu_sync();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        match s.frame.iter_mut().find(|(n, _)| *n == name) {
            Some(entry) => entry.1 += ms,
            None => s.frame.push((name, ms)),
        }
    });
    out
}

/// Marks a frame boundary: closes the frame just finished and opens the next.
pub fn frame() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.enabled {
            return;
        }
        let now = Instant::now();
        if let Some(start) = s.frame_start {
            let total = (now - start).as_secs_f64() * 1000.0;
            if total > SLOW_FRAME_MS {
                let parts: Vec<String> = s
                    .frame
                    .iter()
                    .map(|(n, ms)| format!("{n} {ms:.1}"))
                    .collect();
                report(&format!(
                    "perf: slow frame {total:.1} ms: {}",
                    parts.join(", ")
                ));
            }
            let frame = std::mem::take(&mut s.frame);
            for (name, ms) in frame {
                match s.window.iter_mut().find(|(n, _, _)| *n == name) {
                    Some(entry) => {
                        entry.1 += ms;
                        entry.2 = entry.2.max(ms);
                    }
                    None => s.window.push((name, ms, ms)),
                }
            }
            s.window_frames += 1;
            s.window_worst_frame = s.window_worst_frame.max(total);
        }
        s.frame_start = Some(now);
        let window_start = *s.window_start.get_or_insert(now);
        if (now - window_start).as_secs_f64() >= 1.0 && s.window_frames > 0 {
            let frames = s.window_frames as f64;
            let parts: Vec<String> = s
                .window
                .iter()
                .map(|(n, total, worst)| format!("{n} {:.2}/{worst:.1}", total / frames))
                .collect();
            report(&format!(
                "perf: {:.0} fps, worst frame {:.1} ms | {}",
                frames / (now - window_start).as_secs_f64(),
                s.window_worst_frame,
                parts.join(", ")
            ));
            s.window.clear();
            s.window_frames = 0;
            s.window_worst_frame = 0.0;
            s.window_start = Some(now);
        }
    });
}
