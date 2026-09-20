# Architecture

| Module | Role | See also |
| --- | --- | --- |
| `noise`, `terrain` | The seeded heightfield everything else sits on | [World generation](world-generation.md) |
| `world` | The baked residual field: erosion, hydrology and biome provinces written at load | [World generation](world-generation.md) |
| `vehicle` | Rigid body, suspension, tyre model | [Physics](physics.md) |
| `chunks` | Streaming terrain meshes and scenery | [Rendering](rendering.md) |
| `gfx`, `shaders` | Materials, shadow pass, sky, water, post chain | [Rendering](rendering.md) |
| `mesh`, `render` | Model assembly for the buggy and flags | [Rendering](rendering.md) |
| `tuning` | Live physics values and the F2 panel | [Physics](physics.md) |
| `effects` | Wheel dust | |
| `camera` | Damped chase camera | |
| `course`, `records` | Flag layout, timing, personal bests; `Mode` picks flag rally or road race | |
| `route` | Picks a lap (or there-and-back) out of the road network for the road race | [World generation](world-generation.md) |
| `hud` | HUD and menus | |
| `debugview` | `F4` field inspector - a raw top-down view of `world`'s layers | [World generation](world-generation.md) |
| `pregen` | `--pregen-bench` per-phase pregeneration timing | [World generation](world-generation.md) |
