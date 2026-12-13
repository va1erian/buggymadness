# Buggy Madness

A 3D road race in Rust. Every seed grows a procedural landscape and a race
circuit of its own that runs through the villages, towns and cities along it;
race a field of CPU drivers round it, through every checkpoint, and try to
beat your own time on that seed.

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
| `--pregen-bench` | Print each generation stage's time, the sketch's and the finish's, what the sketch says the track will be, and the baked area's size and memory, then exit without opening a window; `GEN_THREADS=n` caps the threads generation uses |
| `--road-stats` | Print the seed's road network (sites, edges, length) and exit, without opening a window |
| `--settlement-stats` | Print the towns along the seed's circuit (kind, buildings, height) with `--spawn-at` commands to see each, and exit |
| `--structure-stats [n]` | Print the tunnels, bridges, crossings and closed side roads along the circuit of `n` seeds from `--seed` (default 1), with `--spawn-at` commands to see each, and a tally, then exit |
| `--spawn-at x,y,z,yaw,pitch` | Skip the title screen and start already in noclip at that eye position and orientation |
| `--shot` | With `--spawn-at`: save one screenshot from there and exit |
| `--road-tour` | Screenshot and time representative road spots, then exit (see [Measuring performance](docs/performance.md)) |
| `--road-flight` | Fly along the longest road and report frame-time percentiles while chunks stream |
| `--no-ribbon` | Draw roads with the old grid tessellation instead of the ribbon mesh, for A/B comparison |
| `--map` | Save top-down PNGs of the seed's baked area, the region round it and the course, the circuit coloured by grade and the towns' buildings drawn in, then exit |
| `--race-sim [n]` | Drive the road race headless with the autopilot on `n` seeds from `--seed`; with `FIELD=5` set, a whole field with traffic |
| `--race-tour` | Screenshot the road race from a driver's eye all round the lap, then exit |
| `--buggy-tour` | Screenshot the player's car close up from seven angles, then exit |
| `--car <name>` | Race in this car (`buggy` or `stratos`) instead of the one chosen on the car screen; models are in `assets/models` |
| `--textures` | Save the baked detail textures' channels as PNGs, then exit |
| `--world <preset>` | Generate every world at a feature-scale preset (`classic`, `grand`, `epic`) instead of the tuning panel's "World" group |
| `--world-scale key=value,...` | Override single world-scale knobs, e.g. `mountain=600,lake-size=4`, on top of `--world` |
| `--gen <preset>` | Build every track from a generation preset (`default`, `set-pieces-galore`, `tunnels-and-caves`, `figure-eights`, `quiet-country`) instead of the custom generation screen's |
| `--gen-params key=value,...` | Override single generation knobs, e.g. `cave=1,crossing=1,dirt=0`, on top of `--gen` - see [World generation](docs/world-generation.md)'s "Generation parameters" |
| `--menu-tour` | Screenshot the track, car and time screens - opening, mid-slide, a next seed generating and arriving, confirming, every time of day - into `screenshots/`, and print their frame times, without saving a choice, then exit; `WINDOW=2400x1080` sizes the window, `MENU_TOUCH=1` shows the touch layout |
| `--picker-shot` | Screenshot the title screen's track picker filling in and after paging, print how long each page took, then open the selected track's fly-over; `PICKER_TOUCH=1` shows the touch layout, `PICKER_WORKERS=n` sets the worker count |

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

The title screen is a track picker: nine seeds at a time, from the seed
typed, in a 3x3 grid. Each tile shows its lap over the shaded relief and
water, the seed, the lap's length, its towns, tunnels, bridges, jumps, set
pieces (hairpins, corkscrews, switchbacks) and caves, and your best time on it; a
spinner turns while it is being generated, a few at a time in the background.

| Key | Gamepad | Action |
| --- | --- | --- |
| Arrows | D-pad / left stick | Pick a tile; past the left or right edge turns the page |
| `Page Up` / `Page Down` | `LB` / `RB` | Previous / next nine seeds - hold to wind through them faster |
| `0`-`9`, `Backspace` | | Type a seed: the grid starts from it |
| `Tab` | `Y` | Nine random seeds |
| `Enter` | `A` | Choose the selected track: its fly-over, then the car and the time of day |
| `O` / `Esc` | `B` | Options |
| `G` | `X` | Custom generation: how long the lap is and how often figure eights, caves, set pieces, towns, tunnels, bridges, jumps, side roads and dirt appear - see [World generation](docs/world-generation.md)'s "Generation parameters". The picker regrows its tiles with them, and its header says so while they are not the default |

Choosing a tile opens **Select track**: a fly-over of the course, its map
drawing itself along the lap with the camera's dot on it, and its facts
counting up - length, checkpoints, the towns it runs through, how much is
dirt, how far it climbs, how twisty it is, its tunnels, bridges and jumps.
Left and right (or a swipe, or the arrows on a touchscreen) step to the
previous or next seed and `Tab` / `Y` to a random one: the facts slide out,
the screen says what is being generated while the new world grows in the
background, then the new track slides in. `Enter` / `A` goes on, `Esc` /
`B` back to the grid.

After the track come two showroom screens in the same look, each a carousel
worked with left and right (or a swipe), `Enter` / `A` to go on and `Esc` /
`B` to go back a step with what was chosen kept - from the car, to the
track's fly-over:

- **Select car** - the car on a turntable, its name, a line about it and
  what its body, engine and suspension are. Every car shares one physics
  model, so there are no made-up stat bars.
- **Select time** - Dawn, Morning, Noon, Afternoon (the default), Sunset
  and Night. The car stands in that light, the clock sweeping to the hour,
  with its headlights on at night; confirming races the track at that
  hour.

Both choices are saved and picked again next time. Restarting a race and
the command-line starts (`--seed`, `--demo`, `--spawn-at` and the tools) skip
the screens. To add a car: its entry in `Car::ALL` and model in
`assets/models`, then a line about it in `src/carmodel/showcase.rs`. To add a
time of day: a `Conditions` entry in `src/conditions.rs`, where weather can
go later.

The track picked starts straight from the world already grown for its tile
when that is still held, so only the race and its scenery are built.
Fastest times are stored per seed (and world scale and generation params) in
`records.txt` next to the executable.

### The race

Every seed has a race circuit of its own: a closed loop of 3-4 km laid out to
pass through several biome provinces - forest, savannah, desert, alpine rock,
wetland - with a smooth, gently graded profile (no more than a 10% climb) and a
wide asphalt carriageway with edge lines and kerbs on the tight bends. You
start from pole with the field on the grid behind you under the start gantry;
its lights count down and turn green. About sixteen checkpoint gates span the
road round the lap - the one to make for glows yellow - and the last is the
finish line back under the gantry.

The lap runs straight through the seed's settlements - usually a city, a town
and a village - with no break in the race: the circuit is each one's main
street, lined with pavements and street lamps, houses and shops either side,
and in a city cross streets and further rows of taller blocks behind. A
village has a church. The buildings are solid: hit one and you stop. The
towns' names come up as you drive in, and the track screen lists them.

Where the lap holds its line through a hill it goes through it in a tunnel -
lined, lit, with a stone portal at each end - and where it crosses a deep
valley or open water it is carried on a bridge, a concrete deck on piers with
parapets either side. About two seeds in five lay the lap out as a figure
eight that passes over itself on a bridge. Here and there a side road forks off it, as if the
circuit had been laid over the country's own roads: the side road runs off to
join a road beyond, and is closed a little way in with barrier boards, a
"road closed" sign, no-entry signs and a line of cones across its mouth. The
tunnel walls, the parapets and the barriers are solid.

The CPU drivers each have their own pace and preferred line, see each other
and pass where there is room, and the cars knock into each other rather than
through. The HUD shows your place and a minimap of the circuit with every car
on it; a crash (or `R`) puts you back on the track facing the right way. See
[World generation](docs/world-generation.md)'s "Race circuit" for how the
circuit is laid out, its "Tunnels, bridges and forks" for its civil works,
and its "Settlements" for the towns.

## Android

The same game builds as an Android app (arm64 phones, and the x86_64
emulator) - see [`android/README.md`](android/README.md). On a touchscreen
the title screen's tiles are big enough to tap - a tap selects - and along
the bottom are page buttons (or swipe sideways), random, custom, options, race and a
keypad for the seed; the car and time screens have big arrows to tap
either side of the car, or swipe, with back and next buttons below. On a handheld with a second screen, the selected
track's map shows there, large, until the race starts. The picker grows one track at a time on a
phone, three on a desktop; in the race a stick under the left thumb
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

- Scenery (rocks and shrubs) and the trackside and street furniture have no
  collision; buildings do, as two circles per car against each footprint.
- Pavements are drawn, not modelled: the physics reads the ground under
  them, so a wheel on one sits a kerb's height into it.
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
