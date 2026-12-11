# Measuring performance

How performance was measured while building the road ribbon mesh
(anxietism/buggymadness#78), and how to repeat it. Every number is only
meaningful next to another taken **on the same machine, seed and build
profile** - this machine's run-to-run noise is several milliseconds, so a
single run proves nothing; repeat and compare.

Always `--release`, and always pass `--seed` (1000 is the project's
convention). A benchmark whose seed moves is not a benchmark.

## The tools

| What | Command | Measures |
| --- | --- | --- |
| Chunk geometry size | `--geom-stats` | Vertex/index counts of the streamed chunks. CPU only, no window. **Centred on the middle of the baked area** (inside the lap), so it says nothing about a stretch of road that is not near it. |
| Standing frame time | `--road-tour` | Average and worst frame time at six road spots (bend, steepest grade, nearest road; high and low views), 60 frames each after 30 settle frames, and saves a screenshot of each. |
| **Frame time while streaming** | `--road-flight` | Flies a camera along the longest road at 30 m/s for 900 frames, chunks streaming in as it goes, and prints frame-time percentiles (mean, median, p95, p99, worst, count over 25 ms) plus **`game.update` CPU time** (physics + chunk streaming) separately. This is the one that sees hitching. |
| Chunk build cost | `cargo test --release -- --ignored time_road_chunks --nocapture` | Wall time of `build_chunk` over 48 chunks a road runs through, ribbon on versus off: mean, median, p90, max. |
| Where a build spends its time | `cargo test --release -- --ignored time_build_phases --nocapture` | Per-chunk split of the lighting lattices, scenery + lighting bake, and the whole build. |
| Stamp cost | `--road-stats` | Time to stamp the road network into the overlay (startup cost, once per seed). |
| Frame time round the lap | `--race-tour` | Average and worst frame time over 60 frames (after 40 settle frames) at twelve driver's-eye spots evenly round the race lap and a few overhead ones, and saves a screenshot of each. Passes through the towns, so it is the one to run for anything they draw. |
| Handling regression | `--bench 6 --seconds 60` | Autopilot fleet. Insensitive to roads (the autopilot drives mostly off-road) - it only says the world still drives. |

`--no-ribbon` switches the road back to the previous grid tessellation, so any
of the above can be A/B'd within one binary. `--spawn-at x,y,z,yaw,pitch
--shot` saves one screenshot from exactly that pose (the five numbers a
screenshot's own filename carries) and exits.

`--tier ultra|high|handheld` picks the graphics quality tier (`gfx::Tier`):
shadow map size, multisampling, bloom, and whether the scene shaders tone map
straight to the screen. A desktop defaults to `ultra` and Android to
`handheld`, so `--tier handheld` runs the Duo's frame on a desktop. That is
useful for checking that it looks right and that its shaders compile, but the
timings are not the Duo's. Draw distances follow the tier only through the
tuning defaults: a saved tuning file wins until the `F2` panel is reset. On
the Duo, `adb shell setprop debug.bm.tier high` does the same thing.

## On a handheld (Retroid Pocket Duo)

Android has no command line or environment, so both switches are read at
compile time. Build and install with the seed fixed and the profiler on:

```bash
BM_SEED=1000 PERF_LOG=1 android/build.sh install
adb logcat -s SAPP | grep "perf:"       # one line a second, as on desktop
```

Always fix the seed: the water, towns and scenery in view change what the
frame costs far more than any tweak does. Tap PREVIEW then RACE and read the
lines after the car has settled.

`PERF_SYNC=1` (also compile time) waits for the GPU at the end of every timed
section. Without it a section's time is only what the CPU spent submitting, and
the driver blocks wherever its queue happens to fill - `present` and the cars
looked like the cost when the terrain, reflection and 4x MSAA were. Use it to
compare sections, not for the fps.

Seed 1000, 1920x1080, the race start, real fps and the worst frame:

| Change | fps | worst |
| --- | --- | --- |
| Starting point (sky view off) | 20 | 51 ms |
| Shadow map 2048, half-size reflection | 23 | 46 ms |
| Shorter draw, scenery and shadow distances (`Tuning::handheld`) | 27 | 40 ms |
| Trackside and towns drawn retained (no per-pass `draw_mesh`) | 30 | 34 ms |
| Terrain shader skips unused detail taps | 35 | 29 ms |
| No MSAA on the scene target | 44 | 24 ms |
| No far ring in the reflection pass | 45 | 23 ms |

The race-start numbers above are a standing car. Real driving is the better
test, and it is repeatable: `adb shell setprop debug.bm.demo 1` starts the
autopilot straight away, `debug.bm.seed N` picks the seed and `debug.bm.perf 1`
turns the profiler on, all at run time with no rebuild (`debug.bm.sync 1` adds
`PERF_SYNC`). Over a minute of autopilot driving, mean fps and the worst frame:

| Change | seed 1000 | seed 7 |
| --- | --- | --- |
| After the table above (45 fps standing) | 43 fps, 29 ms | 43 fps, 31 ms |
| Tile culling by the camera's real field of view, fogged-out tiles dropped, reflection limited to 190 m | 44 fps | 44 fps |
| No bloom on Android | ~48 fps | |
| Reflection every other frame, player car only | **58 fps, 22 ms** | **58 fps, 22 ms** |

**The Duo's frame is bound by render passes, not by triangles.** The profiler's
thread CPU time (`cpu` in its line) was 22.5 ms of a 22.8 ms frame: the game
thread is busy the whole time, mostly inside the driver, and a render pass
switch costs it milliseconds whatever is drawn in it. Dropping the whole far
terrain ring (90 draws, 180k triangles) gained 1.4 fps; dropping the reflection
pass gained 11 and dropping the bloom passes 7. So the Android build skips the
bloom (three passes, a faint glow nobody noticed) and redraws the water
reflection every other frame with only the player's car. The frame is now about
7 passes lighter.

In the Duo's silent power mode (lower clocks) that build ran about 49 fps; the
table in `docs/duo-optimization-handoff.md` has the tweaks that took it to 53.

**That finding was half right: what cost the time was macroquad's batch, not
the passes themselves.** A CPU profile of the game thread (`simpleperf`, see
[duo-profiling.md](duo-profiling.md#a-cpu-profile-simpleperf)) put 62 percent
of it in `QuadGl::draw`'s two `buffer_update` calls. macroquad gives every draw
call a vertex and an index buffer of the full batch size (1.5 MB as this game
had it set, to fit the water grid) and rewrites the start of each with
`glBufferSubData`; the buffer is still in use by the frame before, so the
Adreno driver allocates a new one and copies the whole of the old one across,
for every draw call, however small. Removing a pass removed its draw calls,
which is why passes looked expensive. Silent mode, autopilot, a minute each:

| Change | seed 1000 | seed 7 | game thread |
| --- | --- | --- | --- |
| Before (GPU 90 percent busy at its silent-mode 796 MHz cap) | 52.7 fps, worst 34 ms | | 17.9 ms |
| Water, gates, dust and the cars' moving parts drawn from buffers of their own size (`gpu::GpuMesh`), and a 3 072-vertex batch for what macroquad still draws (`HANDHELD_BATCH_VERTICES`) | 61.3 fps, worst 21 ms | | 7.4 ms |
| Opaque geometry through a pipeline with no blending and no `discard`, near ring before far, sky last (`shaders::world_fragment_solid`) | **82 fps, min 74, worst 17 ms** | **82 fps, min 70, worst 17 ms** | 6.9 ms |

The second row left the frame bound by the GPU alone (99 percent busy), and
the third is what that was spent on: with `discard` in the shader and blending
on, nothing the terrain drew could hide what lay behind it until after it was
shaded, and the far ring and the sky were drawn first and then covered. Over
five minutes of seed 1000 the slowest second was 70 fps, with the GPU still at
its 796 MHz cap (no thermal step down). Neither change is meant to alter the
picture; desktop screenshots before and after differ in about 0.1 percent of
pixels, hairlines along distant ridges - most likely far-ring surfaces that
tie in depth, which the far ring's strict depth test now settles the other way.

The panel runs at 120 Hz, so between 60 and 120 fps frames are shown for one
or two refreshes by turns. Nothing caps or paces the game to 60; the window
could ask for the 60 Hz mode, but the Duo's own "120 Hz" display setting
(`min_refresh_rate`) overrides an app's request.

What did not help (measured while the batch was still the bottleneck, so the
render scale is worth another look if more is ever needed): a 0.75 render scale (45 to 46 fps, and a softer image), and
the live sky view, which hitched every fourth frame (about 40 ms to read its
pixels back) and is replaced by a CPU-drawn course map with no GPU cost. With a trivial fragment shader the terrain still cost about
8 ms of its 17, so the other half is geometry - the reason the draw distances
matter as much as the shader.

See also [duo-profiling.md](duo-profiling.md) for the one-shot script and device setup.

## Comparing against an older commit

`--no-ribbon` only undoes the mesher; the road *stamp* changed too. For a true
before/after, build the old commit in a throwaway worktree and copy the
benchmark flag onto it:

```bash
git worktree add /tmp/base <old-commit>
# add the --road-flight option and road_flight() from src/main.rs to
# /tmp/base/src/main.rs (it only needs Game, Terrain::road_centrelines and
# free_cam, all of which the road commit already has)
CARGO_TARGET_DIR=<this repo>/target cargo build --release   # in /tmp/base
cp <this repo>/target/release/buggymadness.exe base.exe     # before it is overwritten
```

Sharing the target directory reuses the compiled dependencies, so the second
build only recompiles the crate. **Copy the executable out before building the
other side** - both write `target/release/buggymadness.exe`.

Then alternate the two binaries, at least three runs each:

```bash
for i in 1 2 3; do base.exe --road-flight --seed 1000; new.exe --road-flight --seed 1000; done
```

Alternating (rather than all of one, then all of the other) keeps thermal and
background-load drift from landing on one side.

## What was found (seed 1000, this machine)

- **Chunk build, road chunks**: about 13 ms per chunk either way. The ribbon is
  not slower than the grid tessellation it replaced (mean 13.2 ms vs 14-18 ms,
  max 23 vs 41 ms, across runs).
- **Where a chunk build goes**: of ~12.7 ms, ~1 ms is the lighting lattices and
  ~6.9 ms is scenery generation plus its per-vertex lighting bake. The terrain
  itself is the rest.
- **Streaming**: `game.update` is over 8 ms on ~14% of frames while flying,
  p95 ~17 ms, p99 ~26 ms, worst ~37 ms - a single chunk build landing in a
  frame. This is **identical to the commit before the ribbon work** (base p95
  16.7-17.5 ms, new 16.9-17.5 ms across three alternated runs), so the
  hitching is a property of building chunks on the main thread, not something
  the ribbon introduced.
- **Startup**: stamping the road network went from 195 ms to ~280 ms for seed
  1000 (once, at world generation).
- **A frame-time budget for chunk builds did not help**: capping chunk building
  per frame by time (always at least one build, a second only if the first left
  room) changed nothing measurable, because the base already builds about one
  chunk per frame - the cost is the single 13 ms build itself. It was reverted.

## What fixed the hitching

Chunks are now built on worker threads (`ChunkCache::update_streaming`): the
game shares its terrain as an `Arc<Terrain>`, hands out the nearest missing
chunks a few at a time, and installs finished ones as they arrive. A
generation counter discards chunks built for a seed or spec that has since
been thrown away. `ChunkCache::update` still builds inline for the tools and
tests, and `prime` builds in parallel across every core.

With that, and the terrain drawn from GPU-resident buffers rather than
re-uploaded through macroquad every frame (see [Rendering](rendering.md)), a
demo race on seed 1000 measured with `PERF_LOG=1`:

| | before | after |
|---|---|---|
| frame rate (vsync on a 240 Hz display) | 55-72 fps | 238-241 fps |
| chunk streaming, worst frame | 80 ms | 5 ms |
| CPU draw time per frame | ~10 ms | ~1.8 ms |

`PERF_LOG=1` prints, once a second, each named section's average and worst
time, and every frame over 20 ms with its breakdown (`src/perf.rs`).
`WINDOW=3840x2160` opens the window at another size and `VSYNC=0` turns off
vsync, for measuring what a big screen costs.

## Towns along the circuit

The towns are meshed once per world, cut into meshes of at most 24 000
vertices each, and drawn when within 1.3 km (shadows within the shadow
distance, reflections within 700 m). `--race-tour --seed 2` with `VSYNC=0`,
twice each build, alternated, against the commit before them (whose lap is the
same; it just had no towns): the mean frame time over the sixteen stops went
from 1.9 ms to 2.3 ms, and at the two stops inside the city (`race_01_low`,
`race_02_low`) from 1.9-2.0 ms to 2.6 ms. Worst frames stayed in the same
3-8 ms band on both. Building the towns adds about 40-130 ms of pad stamping to
world generation (see `--settlement-stats`).

The outskirts round them (suburbs, strip malls, industrial yards and
farmland; see [World generation](world-generation.md)), measured the same way
against the commit before them, twice each build, alternated: the mean frame
time over the sixteen stops went from 2.56 ms to 2.90 ms, worst frames in the
same 7-9 ms band (one 18 ms spike on a base run). A first cut that batched a
town's whole outskirts into meshes up to a kilometre across, with props of up
to 1 500 vertices, cost 0.8 ms everywhere; batching them by 250 m square and
slimming the prop models brought it down to this. Seed 2's townscape, its
outskirts included, now holds about 121 000 vertices.

Building every building from its text model, and texturing every building
and prop surface: the same tour, on a busier day for this machine (the base
measured 2.87 ms both runs), went to 3.36-3.37 ms, worst frames still in
the 8-9 ms band (one 16 ms spike on a base run) - about 0.15 ms more than the
outskirts alone, for the extra texture shading and a little more geometry
(128 000 vertices). Interpreting a model per building costs 22-29 ms of
world generation for every town's meshes together (seeds 2 and 5).

## The seam between the terrain rings

The near ring now morphs into the far ring over the last 30% of its reach
(height, colour, normal and baked light), scenery shrinks away instead of
popping, the rings are cut to fit each other, the far ring bakes its light
on a 64 m lattice rather than 128 m, and it carries a stand-in for every
tree within 2.2 km (see [Rendering](rendering.md)). Seed 1000, `VSYNC=0`,
runs of each build alternated:

| | before | after |
|---|---|---|
| `--render-bench`, overall mean frame | 1.56, 1.64, 1.64 ms | 1.67, 1.72, 1.70 ms |
| `--road-flight`, mean frame | 1.37, 1.40 ms | 1.62, 1.66 ms |
| `--road-flight`, `game.update` p99 | 0.35, 0.38 ms | 0.45, 0.61 ms |
| far tile build, no trees in reach | 2.5 ms | 3.7 ms |
| far tile build, with its trees | - | 7.2 ms (worst 10) |
| `--geom-stats`, triangles in both rings | 2 309 045 | 2 435 816 |
| `--geom-stats`, largest far tile | 1 089 vertices | 13 896 vertices |

Nearly all of the frame cost is the far trees: without them (the same
change before they went in) the bench read 1.52-1.67 ms against 1.56-1.65
and the triangle count fell a little, to 2 303 381. A stand-in is three
triangles; a far tile's are capped at half a mesh's vertices. Setting
`far_tree_radius` to 0 gets that back, and is the handheld default.

A near chunk's morph targets cost under 1 ms of its build, on a worker
thread; they are 32 bytes a vertex on the GPU, where the old height-only
morph was 4, and meshes that do not morph (the cars, the towns, a far tile
with no trees) now share one buffer of zeroes instead of carrying their own.
A 32 m far lattice was tried: 7.7 ms a far tile for shadows barely sharper
than the 64 m one's.

Found on the way: the chunk worker threads are started with the first chunk
to stream, and in this build that frame's present stalled for 70 ms
(`--road-flight` showed one frame of 75-95 ms; creating the pool earlier
removed it). `ChunkCache::prime` starts them now, behind the loading screen.
The build before showed no such frame in the same run.
