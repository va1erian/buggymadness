# Buggy Madness

A 3D off-road flag rally in Rust. Spawn on a procedurally generated landscape,
collect every flag in order, and try to beat your own time on that seed. A
second mode, the road race, puts you on the seed's own race circuit against a
field of CPU drivers.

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
| `--road-race` | Use the road race mode: with `--inspect`, print that course; otherwise start the game in it |
| `--demo` | Skip the menu and let the autopilot drive |
| `--bench [n]` | Headless handling benchmark: `n` autopilot buggies (default 16) |
| `--seconds <s>` | How long each benchmark buggy drives (default 60) |
| `--pregen-bench` | Print per-phase pregeneration timings and exit, without opening a window |
| `--road-stats` | Print the seed's road network (sites, edges, length) and exit, without opening a window |
| `--settlement-stats` | Print the seed's settlements (streets, blocks, parcels) and exit, without opening a window |
| `--spawn-at x,y,z,yaw,pitch` | Skip the title screen and start already in noclip at that eye position and orientation |
| `--shot` | With `--spawn-at`: save one screenshot from there and exit |
| `--road-tour` | Screenshot and time representative road spots, then exit (see [Measuring performance](docs/performance.md)) |
| `--road-flight` | Fly along the longest road and report frame-time percentiles while chunks stream |
| `--no-ribbon` | Draw roads with the old grid tessellation instead of the ribbon mesh, for A/B comparison |
| `--map` | Save top-down PNGs of the seed's world and course (with `--road-race`, the circuit coloured by grade), then exit |
| `--race-sim [n]` | Drive the road race headless with the autopilot on `n` seeds from `--seed`; with `FIELD=5` set, a whole field with traffic |
| `--race-tour` | Screenshot the road race from a driver's eye all round the lap, then exit |
| `--buggy-tour` | Screenshot the player's buggy close up from seven angles, then exit |
| `--textures` | Save the baked detail textures' channels as PNGs, then exit |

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

On the title screen, type digits to set a seed, `Tab` for a random one, `M` to
switch between the road race (the default) and the flag rally, `Enter` to drive. Fastest times
are stored per seed and mode in `records.txt` next to the executable.

### Road race

Every seed has a race circuit of its own: a closed loop of 3-4 km laid out to
pass through several biome provinces - forest, savannah, desert, alpine rock,
wetland - with a smooth, gently graded profile (no more than a 10% climb) and a
wide asphalt carriageway with edge lines and kerbs on the tight bends. You
start from pole with the field on the grid behind you under the start gantry;
its lights count down and turn green. About sixteen checkpoint gates span the
road round the lap - the one to make for glows yellow - and the last is the
finish line back under the gantry.

The CPU drivers each have their own pace and preferred line, see each other
and pass where there is room, and the cars knock into each other rather than
through. The HUD shows your place and a minimap of the circuit with every car
on it; a crash (or `R`) puts you back on the track facing the right way. See
[World generation](docs/world-generation.md)'s "Race circuit" for how the
circuit is laid out.

## Android

The same game builds as an Android app (arm64 phones, and the x86_64
emulator) - see [`android/README.md`](android/README.md). On a touchscreen
the title screen has a keypad for the seed and buttons for mode, random seed,
options and the track preview; in the race a stick under the left thumb
steers, gas, brake, boost and drift sit under the right, and camera, pause
and reset run along the top. Every menu has buttons standing in for its keys.
A Bluetooth or USB gamepad works there too, with the same bindings as on
desktop, and hides the touch controls while it is in use.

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
- Cars knock into each other as simple circles - a push apart and a soft
  trade of closing speed - not as rigid bodies.
- Roads are stamped into the height field (so physics reads them directly)
  and drawn as a dedicated ribbon mesh cut out of the terrain grid (see
  [World generation](docs/world-generation.md)'s "Road network"): flat across
  the carriageway, with a true curved outline. Junctions where several
  network roads meet are handled by simply overlapping the ribbons (no
  bespoke junction geometry); the race circuit never meets one. `--no-ribbon`
  restores the old grid tessellation for comparison.
- miniquad ties the depth test to depth writes, so there is no "test but do not
  write" pass. Transparent surfaces write depth and are simply drawn last.
- Shaders are GLSL ES 1.00 for the OpenGL backend. On Metal the materials fail
  to build and the game falls back to macroquad's default flat rendering.
