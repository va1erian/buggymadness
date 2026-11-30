# Retroid Duo: performance handoff

Where the Duo's frame rate stands, what moved it, what did not, and what to try
next. Setup, scripts and device ids are in [duo-profiling.md](duo-profiling.md);
the method and the numbers table are in [performance.md](performance.md#on-a-handheld-retroid-pocket-duo).

## State

Autopilot driving, seeds 1000 and 7, 1920x1080: **58 fps mean, worst frame
22 ms** (from 43 fps). Standing at the race start it is higher. The target is a
steady 60 (16.6 ms); the last ~1 fps is the open item. All of the Android-only
work is behind `cfg!(target_os = "android")`, so desktop rendering is unchanged.

**The key finding: the Duo is bound by render-pass count, not geometry.** The
game thread's CPU time (`cpu` in the profiler line) equals the frame time and
sits mostly in the driver. Removing 90 far-ring draws and 180k triangles gained
1.4 fps; removing the reflection pass gained 11 and the bloom passes 7. Every
pass switch costs milliseconds of CPU. Before cutting geometry again, count
passes.

## How to measure (read this first)

0. **Drive, don't stand.** `adb shell setprop debug.bm.demo 1`, `debug.bm.seed N`,
   `debug.bm.perf 1` (and `debug.bm.sync 1`), then launch the app: the autopilot
   drives from the start, with no taps and no rebuild. A standing car at the
   race start flatters the numbers. Read `fps`, `worst` and the `cpu` field.
1. **Fix the seed** (`debug.bm.seed 1000`, or `BM_SEED` at build time) and try a
   second one. A random seed changes what is in view (a lake costs a reflection
   pass, a town costs facades) by more than most optimizations gain.
2. **Use `PERF_SYNC=1` to attribute cost.** Section times are CPU submit times.
   On a GPU-bound frame the driver blocks wherever its queue fills, so the
   unsynced numbers blame whichever call happens to come next (`present` and the
   cars looked guilty; the terrain, reflection and MSAA were). With `PERF_SYNC`
   each section ends in a flush and `glFinish`, so its time includes its own GPU
   work. The synced total is *higher* than the real frame - compare sections to
   each other, then confirm with a run without it.
3. **Real fps from an unsynced run**, two runs, after the car has settled.
   Run-to-run noise is about 1 fps (thermals, DVFS).
4. `slow frame` lines in logcat name the sections of a bad frame.

`BM_SEED=1000 PERF_LOG=1 [PERF_SYNC=1] android/build.sh install`, then
`adb logcat -s SAPP | grep perf:`. Reinstall a clean APK afterwards.

## What was done, in order of effect

Standing at the race start (seed 1000), then autopilot driving:

| Change | fps | Notes |
| --- | --- | --- |
| Start (live sky view off) | 20 | |
| Shadow map 4096 to 2048, reflection buffer half size | 23 | `SHADOW_RESOLUTION`, `REFLECTION_DIVISOR` in `src/gfx/mod.rs` |
| `Tuning::handheld` draw distances (near 4 tiles, scenery 230 m, far 8, shadow 55 m) | 27 | `src/tuning/mod.rs`; saved settings still override |
| Trackside and towns uploaded once, drawn retained | 30 | `src/game/static_geometry.rs` |
| Terrain shader skips unused texture reads | 35 | `src/shaders/world.rs` |
| **No MSAA** on the scene target | 44 | `src/gfx/targets.rs` (one pass boundary and the resolve) |
| No far terrain ring in the reflection pass | 45 | |
| Driving, not standing: | 43 | autopilot, seed 1000 and 7 |
| Tile culling by the camera's real field of view (`chunks::View`), fogged-out tiles dropped | 44 | exact: 55-60 percent of the old triangle count; not what limits the frame |
| **No bloom on Android** (`BLOOM` in `src/gfx/mod.rs`) | 48 | three of the four post passes; composite and tone mapping stay |
| **Reflection every other frame, player car only, no gates** (`src/game/reflection.rs`) | 58 | the water shader reads a buffer one frame old; the ripples hide it |

Also: the world vertex shader used the GLSL ES reserved word `packed`, so on the
Duo the world shader never compiled and the game fell back to the flat default
material. Compile errors now reach logcat (`adb logcat -s SAPP | grep -i compile`);
`eprintln!` does not. Check this first if the image ever looks unlit or smeared.

## What did not help

- **0.75 render scale.** GPU-synced total fell ~4 ms but real fps went 45 to 46,
  and the image got soft. Reverted. At this point the frame is not simply
  fill-bound: DVFS and vsync pacing dominate. Do not retry without a reason.
- **The live top-down sky view** (a second 3D pass plus `glReadPixels`) cost a
  ~40 ms hitch every fourth frame. Replaced by a CPU-drawn course map
  (`src/second_screen/`) with no GPU cost.
- Making varyings `lowp`/`highp`: kept `highp` in the world shader (the road
  material code in the colour alpha needs the precision) but it was not a
  performance lever.

## Where the time is now (autopilot, seed 1000, unsynced CPU ms per frame)

`cpu` 16.6 (the whole thread): update 2.2 (physics 1.5), draw 10.5 - of which
world 4.4, present 2.8 (one composite pass, and it still includes flushing the
scene pass), shadow 1.2, reflect 1.2 - and ~4 ms in the swap. Terrain is about
180k far and 135k near triangles per frame, and that is *not* what limits it.

## Ideas, roughly in order of expected value

1. **Fewer render passes still.** Each is worth milliseconds here. The scene is
   drawn into an offscreen target and then composited (one pass plus the target's
   store and load): folding tone mapping into the world, sky and water shaders
   and drawing straight to the screen would remove the composite pass entirely
   (the speed blur and vignette would go or be redone per shader). The shadow
   pass could be skipped when the sun and car are static, or updated every other
   frame at a cost in juddering shadows. `retained` draws open and close a pass
   per call (`draw_groups` in `src/gpu.rs`): the main pass is split into ~6
   begin/end pairs on the same target; merging them is worth measuring.
2. **Per-pass CPU cost in macroquad.** `draw_mesh` flushes its batch and uploads
   vertices on every call: the gates, the fleet cars' suspension and panels,
   the dust and the gate curtain each cost one. Retained or batched versions
   would trim the main pass.
3. **Cut terrain geometry anyway.** It is not the limit now but it feeds
   everything: a lower LOD0 tessellation on Android, a middle ring, per-tile
   frustum culling (`View` is a horizontal cone; a real frustum test with the
   tile's height range would drop more).
4. **Restrict where the player can go, and pregenerate.** Removes `stream` and
   `upload` spikes and makes LOD choices static (`src/pregen.rs`).
5. **Memory.** Every uploaded mesh also keeps its CPU copy and a zero morph
   buffer (`src/gpu.rs`).

## Gotchas

- GLSL ES 1.00 reserved words (`packed`, `input`, `output`, `half`, `fixed`,
  `flat`, `long`, `short`, `static`, ...) are fine on desktop and fatal on the
  Duo. The shader source is a `format!` string: literal braces must be `{{ }}`.
- `texture2D` inside a branch has undefined derivatives in ES 1.00. The new
  guards all sit where the branched weight is already ~0, so mip selection does
  not show, but look at sand and rock edges if you add more.
- `adb shell`/`pull` paths need `MSYS_NO_PATHCONV=1` in Git Bash; `android/build.sh`
  must run without it.
- `android/build.sh` still honours `BM_SEED`/`PERF_LOG`/`PERF_SYNC` at compile
  time, so a stray one in your shell silently pins the seed. The run-time
  `debug.bm.*` properties override nothing: they only apply when the build did
  not fix the value.
- The game thread pinned to a single core made things worse (the chunk workers
  inherit the mask): do not try affinity without handling the worker threads.
- The app occasionally panics at startup in miniquad's texture creation
  (`gl.rs:181`, an `assert_eq!` on a zero-sized texture against a huge byte
  slice), roughly one launch in ten. Not understood; relaunch if a profile run
  produces no `perf:` lines, and see `adb logcat -s SAPP`.
- AGENTS.md rules apply: files under 500 lines (`src/game/draw.rs` is at 494),
  and fmt, clippy `-D warnings`, tests and a release build clean before commit.
  After shader changes run `--render-bench --seed 1000` and check for
  `failed to compile`.
