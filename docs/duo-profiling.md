# Profiling on the Retroid Pocket Duo

How to build, run and measure the game on the Duo from a Windows machine, and
what has been learnt so far. Written so another agent can pick it up.

## Setup

- Device: Retroid Pocket Duo, `adb devices` shows serial `b911ca3d`. Two
  displays: main 1920x1080 (the one the app launches on) and a 1280x960 one that
  `android/java/SkyScreen.java` drives through a `Presentation`.
- Android SDK at `E:\androidsdk2`. Everything below runs from **Git Bash** in the
  repo (or worktree) root, with `ANDROID_HOME=/e/androidsdk2`.
- **MSYS path conversion**: `android/build.sh` must run *without*
  `MSYS_NO_PATHCONV`; `adb shell`/`adb pull` calls need `MSYS_NO_PATHCONV=1`
  or Git Bash rewrites `/sdcard/...`-style arguments.

## Run-time switches (no rebuild)

`adb shell setprop debug.bm.<name> <value>` before launching the app:
`demo 1` (autopilot drives from the start, no taps needed), `seed N`, `perf 1`
(profiler to logcat), `sync 1` (wait for the GPU at each section). Clear one with
`adb shell "setprop debug.bm.x ''"` (`0` also turns the on/off ones off, but for
`seed` it means seed 0). The Duo goes to sleep and then pauses the app: keep it
awake with `adb shell svc power stayon true`. `docs/duo-optimization-handoff.md` says how to read the result.

## One-shot script

```bash
ANDROID_HOME=/e/androidsdk2 android/profile.sh 1000 android/build/profile
```

[`android/profile.sh`](../android/profile.sh) does, in order:

1. `BM_SEED=<seed> PERF_LOG=1 android/build.sh install`. Android has no
   command line or environment, so the seed and the profiler are read at
   *compile time* (`option_env!` in `src/main.rs` and `src/perf.rs`). The
   seed is built in so the title screen already shows it.
2. Force-stops and relaunches the app, clearing logcat first.
3. Taps PREVIEW at `(1305, 815)` on the title screen (1920x1080 layout) - this
   generates the world and starts the course fly-over, which counts as a race
   for the second screen. Waits 25 s.
4. Screenshots both displays with `adb exec-out screencap -p -d <id>`. The ids
   are the *physical* display ids from `dumpsys SurfaceFlinger --display-id`
   (here `4630947039571902866` main, `4630946671160541331` second); the
   first listed is the main screen. Redirect the bytes straight to a file -
   `screencap` prints a warning line to the pipe when several displays exist,
   so check the file starts with `PNG`.
5. Dumps `logcat -s SAPP | grep perf:` (the game's profiler tag) to `perf.log`.

**Always reinstall a clean APK afterwards** (`android/build.sh install`, no
env vars), so the device is not left with the profiling build.

## Reading the profiler

`perf.rs` logs one summary line a second (`perf: 21 fps, worst frame 109 ms |
section avg/max ...`) and a `slow frame` line for any frame over ~40 ms with
that frame's sections: stream, update, upload, buggies, shadow, reflect, world,
present, hud, `second screen`, draw. They are CPU *submit* times: a frame that
is GPU-bound shows as time the sections do not account for (~10 ms here).
logcat's buffer is small and rolls over within a minute - `logcat -c` before
the run and read right after, or you lose the start-of-race frames.

Fix the seed (1000 by convention) and let the car settle before reading;
water, towns and scenery in view change the cost more than most tweaks.

## A CPU profile (simpleperf)

The section timers say where the game thread was when time passed, not what
it was doing. For that, record a profile. The Duo is a `user` build, so the
app has to allow it: add `<profileable android:shell="true" />` inside
`<application>` in `android/AndroidManifest.xml` for the profiling build (do
not commit it), install, start an autopilot run, and after it has settled:

```bash
export MSYS_NO_PATHCONV=1
adb shell simpleperf record --app com.buggymadness.game -g --duration 15 -f 2000 -o /data/local/tmp/perf.data
adb shell simpleperf report -i /data/local/tmp/perf.data --comms com.buggymadness.game --sort dso
adb shell simpleperf report -i /data/local/tmp/perf.data --comms com.buggymadness.game --children --sort symbol --percent-limit 1.5
```

The library is not stripped (`android/Cargo.toml`), so the game's own symbols
resolve on the device; the Adreno driver's do not, but the frames above and
below them (`buffer_update`, `memcpy`, `ioctl`) say enough. To tell a GPU-bound
frame from a CPU-bound one, read the GPU's load and clock during the run:
`adb shell cat /sys/class/kgsl/kgsl-3d0/gpu_busy_percentage /sys/class/kgsl/kgsl-3d0/devfreq/cur_freq`
(`max_pwrlevel` is the index of the fastest clock the power mode allows).

## Numbers (seed 1000, preview/race start)

These were taken before the optimizations; the current table is in
[performance.md](performance.md#on-a-handheld-retroid-pocket-duo), and what to do next is in
[duo-optimization-handoff.md](duo-optimization-handoff.md).

| What | Result |
|---|---|
| Main view | ~20 fps, 50 ms frames, GPU-bound (shadow 7, reflect 7, world 15, present 10-12 ms submit) |
| Old live sky view | 9 ms average, 40 ms hitch every 4th frame (readback stall); gone |
| Course map, per frame | 0.0 ms (only runs a pixel compare; posts when markers move, <= 20 Hz) |
| Course map, build | ~57 ms once per race, on the first frame the second screen is wanted |
| World generation | one 3.2 s `update` frame on PREVIEW (not the map's doing) |

## Checking the second screen by eye

Second-screen screenshot of a race shows the map; on the title screen it is
black by design (nothing is posted outside Racing/Preview). On desktop,
`SKY_PREVIEW=1 DEMO_SHOTS=6 DEMO_SECONDS=9 target/release/buggymadness.exe
--demo --seed 1000` insets the same map bottom-right of the window; screenshots
land in `screenshots/`.

## Open leads

- The main view is the bottleneck, not the second screen. See
  `docs/performance.md` for the main-view investigation; the other session works
  on `src/gfx/`, `src/shaders/`, `src/gpu.rs`, `src/chunks/`.
- Not yet checked on device: a full race with the markers moving, the second
  screen after the app is backgrounded and resumed, and the 60 Hz vs 120 Hz mode.
