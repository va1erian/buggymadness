---
name: graphics-perf-benchmark
description: Measure and tune rendering performance in buggymadness (Rust/macroquad) with a fixed seed - CPU-side geometry stats, a scripted in-game render benchmark with screenshots, and a manual F9 capture. Use this whenever a graphics/scenery change (new procedural geometry, shader work, scenery density, LOD) needs a before/after perf number or a visual to inspect, not just "it builds and looks fine to me."
---

# Graphics performance benchmarking

buggymadness is a native macroquad app (Windows), not a browser page - the
Browser-pane tools do not reach it. This skill is what stands in: two CLI
flags built into the game itself, both driven by a fixed world seed so two
runs are actually comparable, plus a way to look at what got drawn.

Reach for this any time you touch procedural scenery, chunk meshing, shaders,
or anything else that changes what gets drawn per frame - not just when
something is already visibly slow. A regression is far cheaper to catch with
`--geom-stats` before you ever open a window than after a user reports
"sub-60fps."

## The two tools

### `--geom-stats [--seed N]` - CPU-only, no window, seconds to run

Primes the full chunk-streaming radius around the origin and prints total,
average, and largest-single-chunk vertex/index counts, plus what percentage
of the macroquad batch buffer (`MAX_BATCH_VERTICES` in `main.rs`) and the
per-mesh `u16` index ceiling (65536, see `mesh.rs`'s doc comment) the largest
chunk uses.

```bash
cargo build --release
./target/release/buggymadness.exe --geom-stats --seed 1000
```

Run this **first**, before opening a window at all. It is what actually
caught the tree-geometry regression this skill was written for: total
triangle count only rose 29%, but the *largest single chunk* jumped 5x (from
8% to 42% of the batch buffer) - a concentration spike that a global
triangle-count check alone would have missed, and exactly the kind of thing
that turns into a frame-time spike the instant the camera drives into that
one dense chunk.

What to look for:
- **Largest chunk creeping past ~50% of the batch buffer** - a warning sign
  even if it hasn't broken anything yet; past 100% macroquad has to split the
  mesh across multiple draw calls, silently changing the game's per-chunk
  cost you'd otherwise assume is O(1) draw call.
- **A big jump in the *largest* mesh with only a modest jump in the
  *total*** - this is the "some chunks are way heavier than others" pattern,
  usually from scattered scenery (trees, buildings) landing unevenly across
  chunks. The total alone hides it; always check largest, not just total.
- Run it across a few different seeds (`--seed 7`, `--seed 42`, ...) before
  concluding a number is representative - scenery density varies by biome,
  and one seed's chunks might all happen to land in a sparse region.

### `--render-bench [--seed N]` - opens a real window, ~5 seconds, needs a display

Flies a scripted noclip camera over the seed's own course (the start line,
then each of the first five flags in order - real driving lines, not
arbitrary empty grass), and at each stop:

1. Warps the camera there and force-primes the chunk cache (`ChunkCache::prime`,
   not the normal trickle-in `update`) so streaming pop-in doesn't pollute the
   measurement.
2. Flies 20 "settle" frames (shadow map, chunk streaming, anything with a
   frame or two of lag) that are drawn but not timed.
3. Times 60 more frames via `get_frame_time()` - the same real,
   vsync-paced value the game's own FPS counter uses - and reports avg and
   worst for that stop.
4. Saves one screenshot (`get_screen_data().export_png(...)`) to
   `screenshots/bench_<label>_p<x>,<y>,<z>_y<yaw>_p<pitch>_<epoch-ms>.png`
   on the last timed frame - the eye position and look orientation are
   baked into the filename so a shot worth revisiting can be flown back to
   exactly, not just eyeballed back to roughly.

```bash
cargo build --release
./target/release/buggymadness.exe --render-bench --seed 1000
```

```
render-bench: seed 1000, 7 waypoints
screenshot saved: screenshots/bench_start_p8.6,10.0,-131.2_y71_p6_1788723232063.png
  start    avg   8.79 ms (113.7 fps)  worst  29.29 ms ( 34.1 fps)
  ...
  far territory  avg   9.35 ms (107.0 fps)  worst  19.09 ms ( 52.4 fps) (unprimed - measures live streaming, not steady state)
overall  avg 7.59 ms (131.7 fps)  worst 29.29 ms (34.1 fps)
```

The seventh waypoint, `far territory`, is deliberately different from the
other six: it flies well past the far ring's start-of-race prime radius and
is *not* force-primed first, so its frames measure the far ring's
per-frame streaming budget actually working through fresh ground rather
than steady-state cost at an already-built viewpoint - see #64. It's
reported on its own line and left out of `overall`, which stays a
steady-state number.

This is the tool that actually confirms a fix worked, not just that the
geometry got smaller - the CPU-side triangle count and the GPU/driver-side
frame cost don't always move together (shader complexity, overdraw, draw call
count, and CPU-side mesh-building cost during chunk streaming all factor in
too). Always follow up a `--geom-stats` win with a `--render-bench` run
before calling a perf fix done.

`--render-bench` starts a fresh `Game`, so it always measures against the
tuning panel's *default* `far_view_radius` (the far ring's view distance,
12 tiles / ~5.6 km as of this writing) - not whatever a saved `tuning.txt`
happens to have. If you are specifically benchmarking a change to the far
ring (its radius, its height bias, `ChunkCache::meshes_visible`'s frustum
cull), that default is what moves the number; a change that only touches
the near ring should not move it much either way, and if it does, that is
itself worth investigating. The far ring's tiles are drawn only when
`meshes_visible`'s coarse cone test keeps them, not unconditionally like
the near ring's much smaller radius - a regression there specifically would
show up as a `--render-bench` number that scales with `far_view_radius`
far more steeply than the far ring's own tile count does (each doubling of
the radius roughly quadruples the *resident* tile count, but should barely
move the *drawn* one, since only what is actually ahead of the camera gets
through the cull).

After it exits, **look at the screenshots** - see below. They are the fastest
way to confirm a geometry change didn't just get cheaper, but still looks
like what it's supposed to (a tree that got cheaper by losing its canopy
entirely "fixed" the frame-time regression too).

### `--biome-tour [--seed N]` - same pattern, for visual (not perf) review

Not a perf tool - this is the same "fly somewhere on a fixed seed and
screenshot it" pattern applied to a different question: does each biome
archetype actually look distinct? It finds each archetype's peak-dominance,
dry-land point (`find_archetype_point` in `main.rs` - skips underwater
candidates outright rather than accepting one and nudging it ashore, so the
whole neighbourhood in frame is representative, not just the exact point),
hovers above it looking down at an angle, and saves
`screenshots/biome_<archetype>_p<x>,<y>,<z>_y<yaw>_p<pitch>_<epoch-ms>.png`
for each one present in that seed's world.

```bash
./target/release/buggymadness.exe --biome-tour --seed 1000
```

Reach for this after any change to `Terrain::surface_color`,
`Terrain::biome_signal`, or `biomes::Archetype`'s per-archetype data (colour,
climate) - the kind of change that's easy to get subtly wrong in a way that
still compiles and still looks "fine" in isolation, but reads as a uniform
wash once you actually stand two archetypes next to each other. This is
exactly what caught the original gap: trees varied by biome from the start,
but the ground underneath was a pure function of height/slope/patchiness with
no biome input at all, so every province looked the same with different
trees on top. The fix (`Terrain::surface_color` blending the archetype's
`color` into grass/dry-scrub, and its climate `moisture` into the
grass-to-dry-scrub ramp itself) is what `--biome-tour` was built to verify by
eye across every archetype at once, in one command.

### `--buggy-tour [--seed N]` - close-ups of the car itself

Lets the player's buggy settle on the start grid, then saves seven framings
of it (`screenshots/buggy_<angle>_...png`): chase, rear and front quarters,
side, the steered front wheel, low rear with the boost lit, and from above.
Reach for it after any change to the model in `src/render/buggy/` or to how
it is lit. For its cost, `cargo test --release print_build -- --ignored
--nocapture` times one car's per-frame build, and `--render-bench`'s
`start` stop has the whole field in view.

### F9 - manual screenshot during normal play

Press F9 any time during a normal (non-benchmark) run to save
`screenshots/manual_p<x>,<y>,<z>_y<yaw>_p<pitch>_<epoch-ms>.png`. Useful for
grabbing a specific moment -
a bug report, a spot the scripted flythrough doesn't visit - that the
benchmark's fixed waypoints won't reach. F3 toggles the noclip free camera
first if you want to fly somewhere specific before capturing.

### `--spawn-at x,y,z,yaw,pitch` - jump straight into noclip at a known spot

`./target/release/buggymadness.exe --seed 1000 --spawn-at 232,44,-81,-135,-29`
skips the title screen and starts the run already in noclip, eye at
`(x, y, z)` looking along `(yaw, pitch)` degrees - the exact five fields a
screenshot's own filename carries, so a shot worth revisiting is pasted
straight back rather than re-found by eye. Combine with F9 to capture it
again, or with `--render-bench`'s own screenshot naming to compare the same
spot across changes.

## Looking at the screenshots

Screenshots land in `screenshots/` (gitignored - they're scratch output, not
committed). Open one with the `Read` tool the same way you'd read any image
file:

```
Read: screenshots/bench_flag_3_1788723234200.png
```

This is how you actually *see* the game from an agent session - there is no
browser preview for a native window. Do this after every `--render-bench`
run where the change under test is visual (new scenery, a shader tweak, an
LOD transition) - a frame-time number alone won't catch "technically faster,
but the trees are now floating boxes."

## The fixed-seed convention

Always pass an explicit `--seed`, and reuse the same one across a before/after
comparison - a benchmark whose seed moves between runs isn't a benchmark
(different seed, different terrain, different scenery density, incomparable
numbers). `1000` is the project's existing convention for this (see
`bench::run`'s default in `main.rs`); `7` is the canonical seed the unit test
suite uses. Either is fine as long as you keep it constant across a
comparison. Note the seed in whatever you write up (a commit message, a PR
description) so the numbers can be reproduced later.

## A before/after workflow

1. `cargo build --release`, then `--geom-stats --seed 1000` on the current
   branch tip (before your change) - note total/largest chunk numbers.
2. `--render-bench --seed 1000` on the same tip - note avg/worst frame time,
   skim the screenshots.
3. Make your change.
4. Repeat both on the changed code. Compare directly against the same seed's
   numbers from steps 1-2.
5. If it regressed, the two most common levers for procedural scenery
   specifically:
   - **Geometry complexity per instance** - fewer sides/segments on curved
     primitives (see `MeshBuilder::limb` in `mesh.rs`, a 6-sided uncapped,
     flat-shaded tube, because the smooth, many-sided roundness the buggy's
     own primitives in `render/buggy/shapes.rs` spend is wasted on geometry
     scattered by the hundreds), fewer recursive tiers, fewer sub-features
     per instance.
   - **Instance density** - the scatter/spawn chance (see `TREE_CHANCE` in
     `chunks.rs`). Cheaper to tune than geometry complexity, but changes the
     look (sparser) rather than just the cost, so prefer trimming per-instance
     complexity first if the density is part of the intended look.
6. To isolate exactly how much a change cost (not just "is it fine now"), a
   quick trick that doesn't need a second worktree: `git show
   <commit>:src/whatever.rs > src/whatever.rs`, rebuild, benchmark, then
   restore your working copy (`git stash`/a saved copy/`git checkout --
   src/whatever.rs`, whichever is safe given what else is unstaged) and
   rebuild again before continuing. This is how the tree-geometry regression
   in this project was isolated to a specific commit and quantified (438k -&gt;
   565k triangles total, 2.7k -&gt; 13.7k largest chunk) before the fix, and
   confirmed after (452k triangles, 4.1k largest chunk - back near baseline).

## When it's a *quality* regression, not a speed one: `scripts/visual-compare.sh`

Everything above catches "got slower" or "got heavier." It does not catch
"looks worse" - a shading, colour, or detail regression can have identical
triangle counts and frame times and still be badly wrong, the way a dropped
`bind_world` call once silently zeroed out an entire shader code path
(normal perturbation, i.e. the fine bump-mapped detail on terrain) while
every number `--geom-stats`/`--render-bench` reports stayed exactly the
same. Diffing the shader source or the terrain-generation code found
nothing, because nothing in either had changed - the bug was in which
material was bound when the mesh was drawn, an argument value invisible to
a `git diff` unless you already know which line to look at.

`scripts/visual-compare.sh <before-ref> [after-ref] [seed]` catches that
class of bug directly: it checks out two git refs into throwaway worktrees,
splices a small capture harness (`tools/visual_compare_*.rs`) into each
one's `main.rs`, and captures the exact same fixed set of world-space
viewpoints (same seed, same coordinates, same camera heading) from both -
see `tools/visual_compare_snippet.rs` for the list. Output lands in
`screenshots/compare/before/<name>.png` and `.../after/<name>.png`, same
filenames on both sides, so a direct image comparison (open both, or just
`Read` them one after the other) is the whole workflow.

The harness is deliberately built on a tiny, long-stable slice of the
`Game` API (`Game::new`, `start_race`, `ChaseCamera::snap`, the
`vehicle`/`terrain`/`chunks`/`camera` fields) rather than reusing
`--render-bench` - that tool depends on things (`ChunkSpec`, the free
camera, biome archetypes) that will not exist on an old enough "before"
ref. That is the actual point of this tool: it has to keep working across
a gap `--render-bench` itself can't cross, back to whatever state you
actually want "before" to mean, not just the last commit or two.

Reach for this whenever a change to shading, colour, biome tinting, fog, or
anything else purely *visual* needs a real before/after - especially if a
report of "this looks different now" is hard to pin down from code review
alone, which is exactly the situation it was built to settle.
