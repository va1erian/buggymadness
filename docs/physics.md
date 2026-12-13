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
wheelspin and sliding - there is no separate drift mode.

A car cornered hard skids, and the rear tyres are what make it. The fronts
grip up to their peak and hold it, so the steering never gives up. The rears
have a little less grip (`rear_grip`) and their own curve (`slide_curve` in
`vehicle/surface.rs`): as stiff as the fronts at small angles, so the car is
steady in a straight line, then soft, reaching their peak only at
`slide_angle` - cornering on the limit carries the tail that far out. Past
the peak they keep only `tyre_slide` of it, so a slide once started carries
on; a wheel going mostly sideways ploughs and grips harder again, which
catches the slide before it is a spin. The surface sets how much of all this
there is (`slide_for_surface`): tarmac peaks at under half the angle and
keeps nearly all its grip, a dirt road swings the tail out to about twenty
degrees. Letting the wheel go straightens the car within a second or two.

None of that works if the body resists turning: spin about the car's
vertical axis is damped only lightly on the ground (`yaw_damping_ground`),
separately from roll and pitch. Damped as hard as they are, the front tyres
spent half their grip fighting the damping, the rears were never asked for
theirs, and the car cornered as if on rails.

The car is meant to feel like a tonne of rally car: planted, not a toy. That
comes from five things rather than from the mass figure alone. The suspension
is properly damped - about 0.7 of critical in bump and 0.95 in rebound, with
the damper stiffened further on the bump stop, which soaks a hard landing up
instead of springing back - so the car takes a landing in one motion and does
not pogo. It has a lot of rotational inertia (`inertia_scale`), so it turns
deliberately. The rack is slow (`steer_rate`) and gives up most of its lock at
speed. The throttle builds over about a third of a second
(`throttle_rise`) instead of snapping on, and the brakes are a little weaker
than the engine is strong, so momentum has to be managed. And in the air it
is a heavy object on an arc (below). Spring, damper, bump stop, anti-roll,
body penalty, engine, brake and water terms all scale with the mass, so
changing it alone does not change how the car behaves, only how much it weighs.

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
above the point the side force acts at, in g. It has to stay above the grip of
the *grippiest surface*, not the bare tyre's `mu`: tarmac scales grip by 1.35,
so the tyres hold 1.45 x 1.35 = 1.96 g there, and the car's own threshold
(0.95 m over about 0.56 m) is only 1.7 g. The wheel geometry is baked into the
car models and cannot change, so three things bring the real tipping point
well clear of the sliding point:

- **A roll centre.** Tyre forces are applied to the body not at the contact
  patch but `roll_centre` of the way up from it to the centre of mass (and,
  for drive and braking, `pitch_centre`, much lower, so squat and dive stay
  visible). The force and its friction limit are untouched; only the moment it
  puts into the body shrinks. At the default 0.75 the effective height is a quarter of
  the real one and the threshold is about 6.8 g.
- **Load sensitivity.** Grip follows suspension load, which is what gives
  weight transfer - but a landing or a lean that drives the outside wheels
  into their bump stops spikes their load to several times the car's weight,
  and grip that followed it was several times the car's weight sideways: the
  force that rolls the car further over, spiking the load again. Past
  `tyre_load_knee` (1.5 times the static load per wheel) extra load counts for
  only `tyre_load_rolloff` of its value.
- **A correct anti-roll bar.** The bar's force used to push the more
  compressed side *down*, which is a negative roll stiffness; it now resists
  the lean.

Tests pin all of it: the threshold against the maximum surface grip scale, and
full-lock steering held at speed - on the throttle, lifting, braking, with the
handbrake, and flicked left and right - which used to roll the car at 20 m/s.

There is no air control. In the air the driver's inputs do nothing: a jump is a
heavy object on a ballistic arc, and the spin it left the ground with it keeps,
bar a gentle damping (`angular_damping_air`). Two passive aids remain, because a
river jump has to usually end on its wheels without anyone steering it: a
faint pull towards level, and a landing assist that turns the chassis towards
the slope it is about to touch down on over the last `landing_assist_height`
metres of the fall. Neither reads the controls.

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
that a bump does not turn the steering into a roll, that the rollover
threshold stays above the grip of the grippiest surface - the geometric
property that decides whether hard cornering ends in a slide or on the roof -
and the human cases in `src/vehicle/tests/human.rs`: full lock held at speed
and flicked left and right without ever tipping the car, crooked landings that
end on the wheels, a drop that settles in one rebound, and no driver input
having any effect on the spin in the air.
