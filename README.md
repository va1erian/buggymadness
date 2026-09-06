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

On the title screen, type digits to set a seed, `Tab` for a random one, `Enter`
to drive. Fastest times are stored per seed in `records.txt` next to the
executable.

## How it works

### Physics

The buggy is a genuine rigid body - position, orientation, linear and angular
velocity - with four independent raycast wheels, stepped at a fixed 240 Hz
regardless of frame rate. Every force is applied at a world-space point, so the
torque about the centre of mass is what makes it lean, squat and pitch. Per
wheel, per step:

1. A ray down the strut axis finds the ground contact and the spring
   compression.
2. Compression and its rate become a suspension force along the ground normal.
   That force doubles as the wheel's vertical load.
3. A tyre frame on the contact plane gives longitudinal and lateral forces,
   which are then clipped to a friction circle sized by `mu * load`.

Lateral force follows a slip-angle curve, so grip builds progressively as the
wheel starts to slide rather than switching between stuck and gone. Near
standstill, where slip angle is meaningless, the tyre instead cancels sideways
velocity outright. Lateral gets first call on the friction circle and drive
takes what is left: splitting it evenly instead lets a bootful of throttle
consume exactly the grip needed to hold a line.

Because grip follows live suspension load, weight transfer falls out for free:
braking loads the front and sharpens turn-in, power unloads it and pushes wide,
and a wheel in the air contributes nothing. Exceeding the friction circle *is*
wheelspin and sliding - there is no separate drift mode. The springs are
deliberately under-damped, which is where the bounce comes from.

One number decides whether hard cornering ends in a slide or on the roof: the
rollover threshold, half the track width over the height of the centre of mass
above the contact patch, in g. It has to stay above the tyre's `mu`, or the
buggy reaches the tipping point before the sliding point. A test pins that
ordering down, because it is invisible until someone drives it.

Airborne, the driver keeps real authority: the steering axis becomes roll, the
throttle axis becomes pitch, and a landing assist blends the chassis towards the
slope it is about to touch down on. That control ramps in over a third of a
second rather than switching on, because with a bouncy suspension all four
wheels leave the ground constantly on rough going, and without the delay every
one of those moments turns the steering into a roll command.

An inverted buggy cannot drive out of it, since the suspension rays point at the
sky, so a recovery timer puts it back on its wheels.

Lakes are a hazard, not a trap. Buoyancy exceeds the vehicle's weight at full
submersion, so a submerged buggy rises and floats at the surface where it can
still be driven, with heave damping to stop it bobbing like a cork; water drag
makes the detour cost real time. If it stays under for five seconds it is
recovered - not to the nearest shore, which is the bank that fed it in, but to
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
impl and the accessor that drives both the panel and the save file - so adding a
knob is one line with no second list to update.

[`src/config.rs`](src/config.rs) keeps only what *cannot* change mid-run: sizes
baked into cached chunk meshes, the water level the course was laid out against,
the chassis dimensions the model is built from, and the fixed timestep.

### Rendering

Built on [macroquad](https://macroquad.rs/), with custom GLSL for everything
that matters:

- **Dynamic shadows** - the world is rendered from the sun into a 4096x4096 map
  (depth packed into two colour channels, since there is no depth texture to
  sample), filtered with 25-tap PCF. The lookup is normal-offset rather than
  depth-biased, which is what lets the bias stay small enough to keep contact
  shadows attached to the things casting them.
- **Terrain shadows** - baked, not mapped. Each chunk marches the analytic
  heightfield towards the sun on a coarse world-aligned lattice and interpolates
  the result across its vertices, so long slope shadows have no resolution and
  therefore no aliasing, at no per-frame cost. The same pass bakes sky occlusion
  to keep ambient light out of the creases. Static scenery - the rocks and
  shrubs scattered over each chunk - gets the same two terms sampled directly
  at its own vertices, per vertex against that vertex's height rather than once
  at the object's base, so a boulder standing in a ridge's shadow reads as
  shaded from any distance instead of glowing against the dark slope behind it.
  The shadow map is left to the moving objects it is actually good at - the
  buggy, the CPU-driven fleet, the flags and the beacon all stay fully open to
  the sky in this bake, since they are lit by the shadow map every frame
  instead.
- **Lighting** - per pixel, with hemisphere ambient, Blinn-Phong highlights, and
  sun-tinted aerial perspective.
- **Surface detail** - value-noise fBm evaluated in the fragment shader at two
  scales, perturbing both albedo and normal, faded out with distance before it
  can alias. There are no image assets anywhere in the project.
- **HUD font** - the game ships no font file. At startup it looks for Impact,
  then a couple of plain bold sans-serifs, wherever the host OS keeps its
  fonts, and uses whichever loads first; on a machine with none of them it
  falls back to macroquad's built-in bitmap font rather than failing to start.
- **Sky** - a procedural gradient dome with forward scattering, a layered sun
  disc and corona, and a screen-space lens flare drawn over it in the HUD. The
  sun's elevation and azimuth are tunable from the `F2` panel, and the whole
  palette - sky, haze, ambient and sun colour - is interpolated between a
  midday and a low, reddened sunset preset from the elevation alone, so moving
  the sun changes the colour of the world along with the light. Moving it also
  invalidates the baked terrain shadow lattice, since that is marched towards
  the sun at chunk-build time; the world quietly rebakes over the next couple
  of seconds the same way it does on a seed change.
- **Fog** - distance fog range is tunable from the panel too, defaulting inside
  the chunk streaming radius so a chunk arriving at the edge of the world is
  already hidden in haze rather than popping into view.
- **Water** - after Far Cry 1. A camera-following grid displaced by travelling
  waves, carrying two procedural bump layers that scroll across each other, and
  shaded with a Fresnel mix of the water body and a *real* planar reflection:
  the world is redrawn each frame through the camera matrix with the water plane
  reflected into it, clipped at the waterline, and sampled back at each
  fragment's footprint on that plane - the undisplaced one, not the wave-lifted
  surface, or the whole reflected world swims about with the swell. The mirror
  goes in the matrix rather than in the camera pose because `look_at` cannot
  express it: it always builds a right-handed basis, and a reflection is not
  one, so a mirrored eye and target return the reflection flipped left to right.
  The ripples bend the reflected ray instead, and the bent ray is followed a few
  metres and projected back through the same camera, so the wobble shrinks with
  distance and turns with the camera on its own. On top of that, a depth-tinted body colour, drifting shore foam
  and a hard sun glint. The one piece missing from the
  original setup is a refraction target - there is no second copy of the scene
  to sample - so the view into the water stays analytic. The reflection and its
  glint follow the tunable sun like everything else.
- **Post** - the scene renders 1.5x oversampled with 4x MSAA, then goes through
  a bright pass, a separable Gaussian bloom, ACES tone mapping, saturation
  recovery, a speed-driven radial blur and a vignette.

Terrain is an analytic heightfield - there is no stored heightmap. The physics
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
number - a fleet of autopilot buggies driving real terrain on different seeds, in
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
| Values swept | 31-48 s | 93-96% |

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
threshold stays above the tyre's grip limit - the geometric property that decides
whether hard cornering ends in a slide or on the roof.

## Known limits

- Scenery (rocks and shrubs) has no collision. It is kept small enough that
  driving through it is not noticeable.
- miniquad ties the depth test to depth writes, so there is no "test but do not
  write" pass. Transparent surfaces write depth and are simply drawn last.
- Shaders are GLSL ES 1.00 for the OpenGL backend. On Metal the materials fail
  to build and the game falls back to macroquad's default flat rendering.
