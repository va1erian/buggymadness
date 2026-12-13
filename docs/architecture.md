# Architecture

| Module | Role | See also |
| --- | --- | --- |
| `main` | Module declarations, shared constants, `main` | |
| `game` | The `Game` state: world loading, per-frame update, physics stepping, draw passes; the menu flow's track screen (`game::track_screen`, the fly-over where the seed is chosen and the next one generated in the background) and car and time screens (`game::showroom`), each a pure, tested state machine on its own clocks | |
| `ai`, `input` | The autopilot and CPU drivers' pace; keyboard, gamepad (gilrs, or the Android JNI bridge) and touchscreen controls | |
| `cli`, `tools` | Command-line options; the benchmarks, tours and stats tools they start | [Performance](performance.md) |
| `noise`, `terrain` | The seeded heightfield everything else sits on | [World generation](world-generation.md) |
| `world` | The baked residual field: erosion, hydrology, the rivers with water in them (`world::watercourses`) and biome provinces written at load; the road network, the race circuit (`world::circuit`), its tunnels, bridges, river jumps and forks (`world::structures`) and the towns along it (`world::settlements`, `world::terrain_adapt`) | [World generation](world-generation.md) |
| `vehicle` | Rigid body, suspension, tyre model | [Physics](physics.md) |
| `chunks` | Streaming terrain meshes and scenery, built on worker threads | [Rendering](rendering.md) |
| `gpu` | Terrain meshes kept in GPU buffers and drawn in one pass | [Rendering](rendering.md) |
| `loading` | Progress of world generation, for the loading screen | - |
| `perf` | `PERF_LOG=1` frame profiler | [Performance](performance.md) |
| `gfx`, `shaders` | Materials, shadow pass, sky, water, post chain | [Rendering](rendering.md) |
| `texgen` | Procedural detail textures baked at start-up from plain-text recipes | [Rendering](rendering.md) |
| `carmodel` | The cars' shapes, read from plain-text models in `assets/models` | [Rendering](rendering.md) |
| `ribbon`, `clip` | The road ribbon mesh and the terrain grid cut around it | [World generation](world-generation.md) |
| `mesh`, `render` | Drawing the cars in their poses, checkpoint gates and start lights | [Rendering](rendering.md) |
| `trackside` | Race furniture along the circuit: gantry, grandstand, posts, tyre walls, billboards | [Rendering](rendering.md) |
| `townscape` | The towns along the circuit as meshes: buildings, pavements, kerbs, lamps, crossings | [World generation](world-generation.md) |
| `civil` | The circuit's tunnels, bridges and closed side roads as meshes, batched with the towns' | [World generation](world-generation.md) |
| `props` | The posts, tyre walls, billboards, street lamps and cones a car knocks flying: simple rigid bodies until they come to rest | [Physics](physics.md) |
| `tuning` | Live physics values and the F2 panel | [Physics](physics.md) |
| `conditions` | The time-of-day presets the time screen offers (`Conditions`: a name, a line, an hour), with room for weather | |
| `effects` | Wheel dust | |
| `camera` | Damped chase camera | |
| `course`, `records` | Checkpoints along the race route, timing, personal bests | |
| `route` | The race's line: the race circuit, or failing that a lap (or there-and-back) out of the road network | [World generation](world-generation.md) |
| `racesim`, `map` | `--race-sim` headless laps (one car or a whole field) and `--map` top-down pictures, for judging generated tracks | |
| `hud` | HUD and menus, among them the track, car and time screens' interface (`hud::showroom`, sharing one frame: header, steps, arrows, help) | |
| `debugview` | `F4` field inspector - a raw top-down view of `world`'s layers | [World generation](world-generation.md) |
| `pregen` | `--pregen-bench` per-phase pregeneration timing | [World generation](world-generation.md) |

Every source file stays at 500 lines or fewer; a module that outgrows that becomes a directory of submodules. See [AGENTS.md](../AGENTS.md).
