# Retroid Duo: performance handoff

Where the Duo's frame rate stands, what moved it, what did not, and what to try
next. Setup, scripts and device ids are in [duo-profiling.md](duo-profiling.md);
the method and the numbers table are in [performance.md](performance.md#on-a-handheld-retroid-pocket-duo).

## Where it stands now (read this first)

**82 fps in silent mode, slowest second 70, on seeds 1000 and 7** - from 53.
Two things did it, and they change how the rest of this document should be
read:

1. **The game thread was CPU-bound in macroquad's batch upload**, not waiting
   on the GPU: 62 percent of it was `buffer_update` reallocating and copying a
   1.5 MB buffer per draw call. Everything below that blames "render passes"
   or "the driver" was measuring this. The world's changing meshes now go up
   in buffers of their own size and the handheld's batch is a tenth the size
   (`main.rs`). Game thread 17.9 ms to 7.4 ms; 52.7 to 61.3 fps.
2. **The GPU was shading pixels that were then covered.** Opaque geometry now
   goes through a pipeline with no blending and no `discard`, near ring first,
   sky last, so hidden pixels are rejected before the terrain shader runs.
   61.3 to 82 fps.

The numbers and the method are in
[performance.md](performance.md#on-a-handheld-retroid-pocket-duo); profile with
`simpleperf` ([duo-profiling.md](duo-profiling.md#a-cpu-profile-simpleperf))
before trusting a section timer. The dead ends and toggle prices below were
all measured with the batch as the bottleneck: merging draw calls, the render
scale and the shadow size are open questions again, not settled ones. The
frame is GPU-bound now (99 percent busy at the silent mode's 796 MHz cap;
read `/sys/class/kgsl/kgsl-3d0/gpu_busy_percentage`), with `w.ground` still
the largest section under `debug.bm.sync`. Open: the game is not paced to the
120 Hz panel, so above 60 fps frames alternate between one and two refreshes.

## At the silent power level, before that

Everything below up to the 58 fps figure was measured with the Duo in its max
performance mode. In the silent mode (lower clocks, quieter) the same build
ran 49 fps, so there is less headroom and **the frame is GPU-bound there**: the
game thread's "CPU time" is mostly the driver waiting for the GPU, which is why
removing passes helped and why merging draw calls did not (below).

Autopilot, seed 1000 (seed 7 within 0.3 fps), silent mode:

| Change | fps |
| --- | --- |
| The 58 fps build, in silent mode | 49.4 |
| Scene shaders do the tone mapping, saturation and vignette themselves and draw straight to the screen: no scene target, no composite pass (`src/shaders/display.rs`) | 51.3 |
| Shadow casters chosen by overlap with the volume plus a sunward reach, not a ring of tiles (`ChunkCache::gpu_shadow`): 142k to 82k triangles | 51.7 |
| Shadow map 1536 on a handheld | 53.0 |

Measured on the way, one toggle at a time from the 49.4 base (`debug.bm.*`
toggles in a temporary build): composite removed +4.6 (the crude version, with
no tone mapping), shadow map 1024 +1.8, no far terrain ring +2.4, 0.75 render
scale +1.5, 0.6 scale +3.1, the whole shadow pass +7. Stacking *all* of the
cheap cuts - no far ring, 1024 shadow, 0.8 scale - reached only 56.8. **A solid
60 at the silent level is not reachable by tweaks that keep the picture intact**;
it takes a fundamentally cheaper frame (see the ideas) or a quality tier that
steps down when the device throttles.

Dead ends this round:

- **Merging the retained draw calls into one per pass** (`Batch`): the world
  section fell 2.4 ms but the total rose; 47 fps against 49 in an A/B of the two
  builds, repeatably. Do not try it again without a new theory.
- **Terrain out of the shadow map**: ~+3.8 fps, but the cars, flags and gates
  get no baked shadow ("lit by the shadow map every frame"), so the buggy would
  stay bright in the shade of an embankment. If you want that gain, keep terrain
  within the volume and draw only the scenery index range for the rest.
- **Pinning the game thread to the prime core**: worse, and it drags the
  chunk workers along (they inherit the mask).
- Checking the toggles: setting a numeric toggle back to `0` (`shadow`, `scale`)
  means a zero-sized target and a black frame at 120 fps. Clear with
  `setprop debug.bm.x ''`. If a run shows no `perf:` lines, the Duo has gone to
  sleep: `adb shell input keyevent KEYCODE_WAKEUP` and `adb shell svc power
  stayon true`.

## State at the max performance level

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
| Shadow map 4096 to 2048, reflection buffer half size | 23 | `SHADOW_RESOLUTION`, `REFLECTION_DIVISOR` in `src/gfx/mod.rs` (now `gfx::Tier`) |
| `Tuning::handheld` draw distances (near 4 tiles, scenery 230 m, far 8, shadow 55 m) | 27 | `src/tuning/mod.rs`; saved settings still override |
| Trackside and towns uploaded once, drawn retained | 30 | `src/game/static_geometry.rs` |
| Terrain shader skips unused texture reads | 35 | `src/shaders/world.rs` |
| **No MSAA** on the scene target | 44 | `src/gfx/targets.rs` (one pass boundary and the resolve) |
| No far terrain ring in the reflection pass | 45 | |
| Driving, not standing: | 43 | autopilot, seed 1000 and 7 |
| Tile culling by the camera's real field of view (`chunks::View`), fogged-out tiles dropped | 44 | exact: 55-60 percent of the old triangle count; not what limits the frame |
| **No bloom on Android** (`BLOOM` in `src/gfx/mod.rs`, now `gfx::Tier::bloom`) | 48 | three of the four post passes; composite and tone mapping stay |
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

1. **Fewer passes, then less per pass.** The composite is gone on Android. What
   is left is the shadow pass (2 ms by itself at the silent level), the reflection
   (every other frame) and the scene. The shadow pass could skip a frame in two
   at the cost of the cars' shadows trailing by a frame, or be dropped to 1024.
   Splitting scenery from terrain in each chunk's index range would let the
   shadow pass draw only trees outside the car's immediate area (see the dead
   ends for why terrain must stay near the car).
2. **A quality tier that follows the clocks.** The Duo is 49 fps in silent mode
   and 58 at max; a frame-time governor that steps shadow size, draw distance
   and the reflection down when the average goes over 17 ms and back up when it
   does not would give both modes a steady frame rate. The render scale is the
   weakest lever here (a fixed surface size via `SurfaceHolder.setFixedSize` is
   free to upscale, but it gained only 1.5 fps at 0.75).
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
- The same goes for `fwidth` (`FOOTPRINT` in `shaders/filter.rs`), which the
  track paint and `facade_shade` call inside branches. It filters cleanly on
  desktop; it has not been run on the Duo. If kerbs or brickwork show seams
  or noise there, turn the `#if` in `filter.rs` to `#if 0` for the estimate.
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
