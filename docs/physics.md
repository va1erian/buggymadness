# Physics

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

`mu` and rolling resistance both scale with whatever surface class
[`Terrain::surface_class`](../src/terrain/) reports under a wheel's own
contact point - the same per-wheel hook `in_water` already used. A road
corridor grips better and drags less than open ground; wetland grips worse
and drags more. Grip alone only makes a road easier to *hold a line on*;
scaling rolling resistance too is what makes a lap along the network
*measurably faster* than the same route cross-country, not just steadier.

Roads come in two pavements ([`Pavement`](../src/world/road_geometry/surface.rs)):
**tarmac** (the race circuit) and **dirt** (every network road, and one or two
seeded sectors of the circuit - see
[`circuit/dirt.rs`](../src/world/circuit/dirt.rs)). Each earthwork class has a
tarmac and a dirt surface class. Tarmac grips hardest (x1.35) and rolls
easiest (x0.6); dirt sits between it and open ground (grip x1.12, rolling
x0.85), so a corner taken at tarmac pace slides. Dirt is also bumpy: the
wheel raycast adds a few centimetres of value-noise bumps and potholes on top
of the heightfield, and tilts the contact normal by their slope
([`src/vehicle/surface.rs`](../src/vehicle/surface.rs)). The bumps are felt,
not drawn - the road mesh is too coarse to carry them - so the shader gives
dirt its rough look instead.

## Where you drive matters

Above and beyond ordinary terrain, [`src/world/road_geometry/`](../src/world/road_geometry/)
stamps drivable road corridors into the ground itself (see
[`docs/world-generation.md`](world-generation.md)'s "Road network"
section) - flat, wide, graded, and read directly by the physics with no
separate collision surface to drift out of sync with what is drawn.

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
`tuning!` macro in [`src/tuning/mod.rs`](../src/tuning/mod.rs) declares a field, its
default, its slider range and its label, and generates the struct, the `Default`
impl and the accessor that drives both the panel and the save file - so adding a
knob is one line with no second list to update.

[`src/config.rs`](../src/config.rs) keeps only what *cannot* change mid-run: sizes
baked into cached chunk meshes, the water level the course was laid out against,
the chassis dimensions the model is built from, and the fixed timestep.

## Knockable props

The marker posts, tyre walls and billboards along the circuit, the towns'
street lamps and the cones across closed side roads are
[`props`](../src/props/): drive into one and it goes flying. While it stands, a
prop is baked into the mesh of the 128 m square it is in, so a stretch of them
costs one draw call. Once struck, it leaves that mesh and becomes a plain
rigid body: a few boxes with a mass and a box inertia, gravity, and impulses
with friction wherever points along its edges are inside the ground, a car's
box, a wall or another prop. A car's blow is tipped a little upwards so what
it hits takes off. A struck lamp's light goes out.

The car feels the hit in its speed only, by the mass ratio. A 12 kg post costs
almost nothing, while a 120 kg lamp or a 160 kg billboard costs a real chunk.
Its spin is left to the tyres. A prop that has lain still for half a second
(or moved for 20 s, or been left 250 m behind) is baked back into the square
it lies in, where it can be hit again. At most 32 move at once. A new race
stands everything back up.

The props are stepped by the game beside the cars' contacts with each other,
at half the physics rate (120 Hz), not inside `Vehicle::step`, so `--bench`
and `--race-sim` are unchanged. The worst case, 32 props piled up and moving
at once, costs about 9 ms of CPU per second of play on a desktop
(`cargo test --release -- --ignored time_moving_props --nocapture`).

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
