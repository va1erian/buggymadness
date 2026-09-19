# Buggy Madness

A 3D off-road flag rally in Rust. Spawn on a procedurally generated landscape,
collect every flag in order, and try to beat your own time on that seed.

The world comes entirely from a 64-bit seed, so a course can be shared,
replayed, and raced against a stored personal best.

## Running

```bash
cargo run --release
```

| Flag | Effect |
| --- | --- |
| `--seed <n>` | Start on a specific world seed |
| `--inspect` | Print the seed's course layout and exit, without opening a window |
| `--demo` | Skip the menu and let the autopilot drive |
| `--bench [n]` | Headless handling benchmark: `n` autopilot buggies (default 16) |
| `--seconds <s>` | How long each benchmark buggy drives (default 60) |
| `--pregen-bench` | Print per-phase pregeneration timings and exit, without opening a window |
| `--road-stats` | Print the seed's road network (sites, edges, length) and exit, without opening a window |
| `--settlement-stats` | Print the seed's settlements (streets, blocks, parcels) and exit, without opening a window |
| `--spawn-at x,y,z,yaw,pitch` | Skip the title screen and start already in noclip at that eye position and orientation |

## Controls

Several keys are accepted per action, because the backend reports layout
keycodes rather than physical positions. `ZQSD` works on AZERTY, and the arrow
keys work on any layout.

| Key | Action |
| --- | --- |
| `W` / `Z` / `Up`, `S` / `Down` | Throttle and brake (reverse once stopped) |
| `A` / `Q` / `Left`, `D` / `Right` | Steer |
| `Shift` | Boost - burns a tank that refills when you lift off |
| `Space` | Handbrake - locks the rear wheels for a drift |
| Airborne: `W` / `S`, `A` / `D` | Pitch and roll the chassis to line up a landing |
| `R` | Respawn on the spot |
| `C` | Cycle chase / wide / cockpit camera |
| `F1` | Diagnostic overlay: live inputs, grounded wheels, position |
| `F2` | Tuning panel - every physics value, editable while driving |
| `F4` | Field inspector: orthographic map view coloured by a `WorldField` layer |
| `Tab` (in the field inspector) | Cycle the layer being shown |
| `Esc` | Pause |

A connected gamepad works alongside the keyboard: left stick to steer, the
analog triggers for throttle and brake, left bumper for handbrake, right
bumper for boost, and `Start` to pause.

On the title screen, type digits to set a seed, `Tab` for a random one, `Enter`
to drive. Fastest times are stored per seed in `records.txt` next to the
executable.

## How it works

There are no stored heightmaps and no image assets anywhere in the project -
terrain, biomes, rivers, lighting and the vehicle's own handling all come from
the 64-bit seed, computed live and shared between the physics and the
renderer. The details live in [`docs/`](docs):

- [World generation](docs/world-generation.md) - the analytic heightfield, the
  baked residual field, erosion and hydrology, biome provinces, the road
  network and settlements grown from it
- [Physics](docs/physics.md) - the suspension and tyre model, and how handling
  is measured and tested
- [Rendering](docs/rendering.md) - shadows, sky, water, fog, post-processing
- [Architecture](docs/architecture.md) - the module map

## Tests

```bash
cargo test --release
```

See [`docs/physics.md`](docs/physics.md#tests) for what's actually covered and
why.

## Known limits

- Scenery (rocks and shrubs) has no collision. It is kept small enough that
  driving through it is not noticeable.
- River channels carved by erosion are dry. The water system is a single
  global plane, with nowhere for water at varying altitude to live, so they
  read as gravel washes rather than flowing streams.
- Roads are a height-field stamp read by the same general-purpose terrain
  mesher that tessellates open ground, not a standalone mesh of their own
  (#74) - correct, driveable and flat, and the corridor's own interior
  tessellation now runs with the road's local direction rather than the
  grid's arbitrary diagonal (see [World generation](docs/world-generation.md)'s
  "Road network" section), but there is still no independent UV layout or
  edge treatment. A full standalone ribbon mesh is blocked on two things
  found while investigating: this game has no texture/UV pipeline at all to
  attach directional UVs to (surface detail is procedural noise sampled by
  world position, not a texture), and decoupling the corridor from the
  shared terrain grid without reopening the seam/crack bugs below needs
  boundary-exact polygon clipping against that grid. That primitive now
  exists (`src/clip.rs`, tested but not yet used by the mesher); the
  texture pipeline and mesher integration remain (#78).
- miniquad ties the depth test to depth writes, so there is no "test but do not
  write" pass. Transparent surfaces write depth and are simply drawn last.
- Shaders are GLSL ES 1.00 for the OpenGL backend. On Metal the materials fail
  to build and the game falls back to macroquad's default flat rendering.
