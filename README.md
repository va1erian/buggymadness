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

## Controls

Several keys are accepted per action, because the backend reports layout
keycodes rather than physical positions. `ZQSD` works on AZERTY, and the arrow
keys work on any layout.

| Key | Action |
| --- | --- |
| `W` / `Z` / `Up`, `S` / `Down` | Throttle and brake (reverse once stopped) |
| `A` / `Q` / `Left`, `D` / `Right` | Steer |
| `Shift` | Boost — burns a tank that refills when you lift off |
| `Space` | Handbrake — locks the rear wheels for a drift |
| Airborne: `W` / `S`, `A` / `D` | Pitch and roll the chassis to line up a landing |
| `R` | Respawn on the spot |
| `C` | Cycle chase / wide / cockpit camera |
| `F1` | Diagnostic overlay: live inputs, grounded wheels, position |
| `F2` | Tuning panel � every physics value, editable while driving |
| `Esc` | Pause |

On the title screen, type digits to set a seed, `Tab` for a random one, `Enter`
to drive. Fastest times are stored per seed in `records.txt` next to the
executable.

## How it works

### Physics

The buggy is a genuine rigid body — position, orientation, linear and angular
velocity — with four independent raycast wheels, stepped at a fixed 240 Hz
regardless of frame rate. Every force is applied at a world-space point, so the
torque about the centre of mass is what makes it lean, squat and pitch. Per
wheel, per step:

1. A ray down the strut axis finds the ground contact and the spring
   compression.
2. Compression and its rate become a suspension force along the ground normal.
   That force doubles as the wheel's vertical load.
3. A tyre frame on the contact plane gives longitudinal and lateral forces,
   which are then clipped to a friction circle sized by `mu * load`.

Because grip follows live suspension load, weight transfer falls out for free:
braking loads the front and sharpens turn-in, power unloads it and pushes wide,
and a wheel in the air contributes nothing. Exceeding the friction circle *is*
wheelspin and sliding — there is no separate drift mode. The springs are
deliberately under-damped, which is where the bounce comes from.

Airborne, the driver keeps real authority: the steering axis becomes roll, the
throttle axis becomes pitch, and a landing assist blends the chassis towards the
slope it is about to touch down on. An inverted buggy cannot drive out of it -
the suspension rays point at the sky - so a recovery timer puts it back on its
wheels.

Lakes are a hazard, not a trap. Buoyancy exceeds the vehicle's weight at full
submersion, so a submerged buggy rises and floats at the surface where it can
still be driven, with heave damping to stop it bobbing like a cork; water drag
makes the detour cost real time. If it stays under for five seconds it is
recovered � not to the nearest shore, which is the bank that fed it in, but to
the last place it was demonstrably in good shape: upright, on its wheels and
well inland. Every recovery uses that breadcrumb, so `R` and the roof and wedge
timers all put you somewhere you can actually drive from.

Body space is right handed with **-Z forward**, +X right, +Y up. The forward
axis is negative because that is what `look_at_rh` assumes: a camera looking
along +Z puts world +X on the *left* of the screen, which mirrors the whole
world and reverses every steering input.

Every value that governs how the buggy feels is live-editable from the `F2`
panel, with **Save** / **Reload** / **Defaults** buttons; saved sets go to
`tuning.txt` beside the executable and are loaded on start. One line in the
`tuning!` macro in [`src/tuning.rs`](src/tuning.rs) declares a field, its
default, its slider range and its label, and generates the struct, the `Default`
impl and the accessor that drives both the panel and the save file � so adding a
knob is one line with no second list to update.

[`src/config.rs`](src/config.rs) keeps only what *cannot* change mid-run: sizes
baked into cached chunk meshes, the water level the course was laid out against,
the chassis dimensions the model is built from, and the fixed timestep.

### Rendering

Built on [macroquad](https://macroquad.rs/), with custom GLSL for everything
that matters:

- **Shadows** — the world is rendered from the sun into a 4096² map (depth
  packed into two colour channels, since there is no depth texture to sample),
  sampled with nine-tap PCF and a slope-scaled bias.
- **Lighting** — per pixel, with hemisphere ambient, Blinn-Phong highlights, and
  sun-tinted aerial perspective.
- **Sky** — a procedural gradient dome with forward scattering and a sun disc.
- **Water** — a camera-following grid displaced by travelling waves, shaded with
  a Fresnel mix of water body and sky, plus a specular glint.
- **Post** — the scene renders 1.5× oversampled with 4× MSAA, then goes through
  a bright pass, a separable Gaussian bloom, ACES tone mapping, saturation
  recovery, a speed-driven radial blur and a vignette.

Terrain is an analytic heightfield — there is no stored heightmap. The physics
samples the same function the renderer tessellates, so what you drive on is
exactly what you see.

### Module map

| Module | Role |
| --- | --- |
| `noise`, `terrain` | The seeded heightfield everything else sits on |
| `vehicle` | Rigid body, suspension, tyre model |
| `chunks` | Streaming terrain meshes and scenery |
| `gfx`, `shaders` | Materials, shadow pass, sky, water, post chain |
| `mesh`, `render` | Model assembly for the buggy and flags |
| `tuning` | Live physics values and the F2 panel |
| `effects` | Wheel dust |
| `camera` | Damped chase camera |
| `course`, `records` | Flag layout, timing, personal bests |
| `hud` | HUD and menus |

## Measuring the handling

"It crashes too easily" is a real complaint but a hard one to act on: any single
run is dominated by whichever hill you happened to hit. `--bench` turns it into a
number � a fleet of autopilot buggies driving real terrain on different seeds, in
parallel, headless. Sixteen minutes of driving takes about half a second.

```bash
cargo run --release -- --bench 16 --seconds 60
```

It reports crashes, automatic recoveries, longest clean run, time upright and
distance covered per seed, then a fleet summary. The simulation is deterministic
and framerate-independent, so the same seeds always give the same figures and a
tuning change can be judged by whether they move.

Since the benchmark reads `tuning.txt`, values can be swept without rebuilding.
That is where the current defaults came from: swept against the fleet, then
checked on seeds the sweep never saw.

| | crash every | upright |
| --- | --- | --- |
| Before | 8.4 s | 67% |
| Geometry fixed | 13.3 s | 85% |
| Values swept | 31�48 s | 93�96% |

Distance covered is unchanged throughout, so the buggy is not simply going
slower.

## Tests

```bash
cargo test --release
```

The physics runs headlessly, so the awkward cases are covered by real tests
against generated terrain rather than by driving around and hoping: that a
submerged buggy floats rather than sinking, that a drowning one is recovered
onto dry land, that one on its roof rights itself, that the chassis settles on
its suspension with ground clearance to spare, that steering right yaws right,
that a bump does not turn the steering into a roll, and that the rollover
threshold stays above the tyre's grip limit � the geometric property that decides
whether hard cornering ends in a slide or on the roof.

## Known limits

- Scenery (rocks and shrubs) has no collision. It is kept small enough that
  driving through it is not noticeable.
- miniquad ties the depth test to depth writes, so there is no "test but do not
  write" pass. Transparent surfaces write depth and are simply drawn last.
- Shaders are GLSL ES 1.00 for the OpenGL backend. On Metal the materials fail
  to build and the game falls back to macroquad's default flat rendering.
