# Retroid Duo: performance handoff

Where the Duo's frame rate stands, what moved it, what did not, and what to try
next. Setup, scripts and device ids are in [duo-profiling.md](duo-profiling.md);
the method and the numbers table are in [performance.md](performance.md#on-a-handheld-retroid-pocket-duo).

## State

Seed 1000, 1920x1080, the race start: **45-46 fps, worst frame 23 ms** (from
20 fps and 51 ms). The target is a steady 60 (16.6 ms; the panel can do 120 Hz).
All of the Android-only work is behind `cfg!(target_os = "android")`, so desktop
rendering and desktop numbers are unchanged.

## How to measure (read this first)

1. **Fix the seed.** `BM_SEED=1000` at build time. A random seed changes what is
   in view (a lake costs a reflection pass, a town costs facades) by more than
   most optimizations gain. Several early A/B numbers in this work were wrong
   for exactly this reason.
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

| Change | fps | Notes |
| --- | --- | --- |
| Start (live sky view off) | 20 | |
| Shadow map 4096 to 2048, reflection buffer half size | 23 | `SHADOW_RESOLUTION`, `REFLECTION_DIVISOR` in `src/gfx/mod.rs` |
| `Tuning::handheld` draw distances (near 4 tiles, scenery 230 m, far 8, shadow 55 m) | 27 | `src/tuning/mod.rs`; saved settings still override |
| Trackside and towns uploaded once, drawn retained | 30 | `src/game/static_geometry.rs`; was `draw_mesh` re-uploading every vertex in each of three passes |
| Terrain shader skips unused texture reads | 35 | `src/shaders/world.rs`: whole detail block past 350 m, bump gradient taps past 82 m, sand/rock/far-field reads only where weighted |
| **No MSAA** on the scene target | 44 | `src/gfx/targets.rs`. The single biggest item: ~10 ms |
| No far terrain ring in the reflection pass | 45 | `src/game/draw.rs` |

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

## Where the time is now (seed 1000, `PERF_SYNC`, ms per frame)

Roughly: ground (terrain) 9.6, reflection 3.5, shadow 2.7, cars 1.7, water 1.2,
`present` (bloom + tone map) 2.2, trackside/towns/gates ~1.5 total, and the CPU
`update` (physics + streaming) ~3.3. With a trivial fragment shader the terrain
still cost about half of its time, so **the terrain is as much geometry as
shading**.

## Ideas, roughly in order of expected value

1. **Cut terrain geometry.** Each near-ring tile is 64 m with ~3,200 triangles
   and carries its scenery; the far ring is coarser but wide. Options: a lower
   LOD0 tessellation on Android (`CHUNK_CELLS`), a coarser ring between near and
   far, tighter cone culling (`ChunkCache::visible_ids` is a cone test on tile
   centres), and per-tile frustum culling instead.
2. **Restrict where the player can go, and pregenerate.** The world streams from
   a seed around the car; a bounded play area (or the circuit corridor plus a
   margin) would let tiles be built once and kept, removing streaming and
   making LOD choices static. `src/pregen.rs` and `--pregen-bench` are the
   starting point. This also removes the `stream`/`upload` cost spikes.
3. **Shadow pass.** Terrain chunks are casters, but terrain shadows are baked;
   only scenery and cars need the map. Splitting scenery from terrain geometry
   per chunk (or a caster-only index range) would shrink the pass a lot.
4. **Reflection.** Only drawn when water is in view. Could drop to one frame in
   two, reuse last frame's buffer when the camera barely moved, or draw the near
   ring only up to a shorter range.
5. **Post chain.** Three full-screen passes on a tiled GPU. A single-pass
   composite (skip the bloom blur, keep the bright pass at low res) or no speed
   blur on Android.
6. **Vertex cost.** The retained vertex shader transforms a light-space position
   per vertex even in passes that do not sample the shadow map; a depth-only and
   a no-shadow variant would help the reflection pass.
7. **Static-mesh draw calls.** Each `draw_retained_static` call is its own pass
   setup (two in the main pass, one in reflection). Batching them, or sharing the
   uniform block, is a small win; check `w.trackside`/`w.towns` first.
8. **Memory.** Every uploaded mesh also keeps its CPU copy and a zero morph
   buffer (`src/gpu.rs`); one shared zero buffer and dropping CPU copies would
   save memory on the handheld.

## Gotchas

- GLSL ES 1.00 reserved words (`packed`, `input`, `output`, `half`, `fixed`,
  `flat`, `long`, `short`, `static`, ...) are fine on desktop and fatal on the
  Duo. The shader source is a `format!` string: literal braces must be `{{ }}`.
- `texture2D` inside a branch has undefined derivatives in ES 1.00. The new
  guards all sit where the branched weight is already ~0, so mip selection does
  not show, but look at sand and rock edges if you add more.
- `adb shell`/`pull` paths need `MSYS_NO_PATHCONV=1` in Git Bash; `android/build.sh`
  must run without it.
- `android/build.sh` reads `option_env!` flags at compile time: a stray
  `BM_SEED`/`PERF_LOG` in your shell silently pins the seed.
- AGENTS.md rules apply: files under 500 lines (`src/game/draw.rs` is at 494),
  and fmt, clippy `-D warnings`, tests and a release build clean before commit.
  After shader changes run `--render-bench --seed 1000` and check for
  `failed to compile`.
