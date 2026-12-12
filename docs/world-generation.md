# World generation

The world comes from three layers, composed wherever anything samples height:
an analytic heightfield (three octaves of domain-warped noise - basins, hills,
chatter - unchanged since the first version), a baked residual field written
once at load by a pre-generation pass, and a ridge term read from that same
pass's other output. `Terrain::height` adds them together, so the physics and
the renderer always see one number regardless of how it was arrived at.

The residual field ([`src/world/`](../src/world)) is a coarse 4 m grid covering
only the square round the race circuit - about 2 km across, the lap's own
extent plus some 400 m on every side (see "Staged generation" below) -
fading back to pure analytic terrain over the last 300 m before its edge. The
world stays infinite outside it, just uninhabited, and the far terrain ring
still draws a horizon of analytic hills and massifs out there. Two passes
write into it at load:

- **Erosion and hydrology**
  ([`src/world/erosion/`](../src/world/erosion/)) - droplet hydraulic
  erosion (350,000 droplets for a 1024-cell square, as many per cell on a
  smaller one, each stepping downhill and eroding or depositing
  by how much sediment it can carry) carves the height residual; a few sweeps
  of thermal relaxation cap slope at a repose angle so the eroded terrain stays
  climbable; priority-flood fills spurious pits before D8 flow accumulation
  routes drainage to the grid's edge, and any cell whose upstream area clears a
  threshold gets a smooth channel carved into it. Most of those channels stay
  dry, reading as gravel washes; the biggest carry running water - see
  Watercourses below.
- **Biome provinces** ([`src/world/biomes/`](../src/world/biomes/)) -
  jittered Worley cells each draw one of six archetypes (alpine, mesa,
  savannah, boreal, dune, wetland), weighted by two low-frequency climate
  fields so provinces cluster the way a real Whittaker diagram groups biomes
  rather than switching at a hard boundary; borders blend over roughly 80 m
  using the gap between the nearest and second-nearest cell. The alpine
  archetype's weight also gates a ridged-multifractal crest term added
  directly in `Terrain::height`, so sharp mountain silhouettes only appear
  where the province calls for them.

Both passes are seeded from the world seed alone with a fixed iteration order
throughout - droplet sequence, sweep order, flood and flow tie-breaks - so the
same seed produces a bit-identical field every time; `WorldField::content_hash`
is what the test suite checks that against. Together they run in about a
quarter of a second on a modern machine.

## Staged generation

A world is generated in two steps
([`src/terrain/sketch.rs`](../src/terrain/sketch.rs),
[`src/terrain/generate.rs`](../src/terrain/generate.rs)):

1. **`Terrain::sketch(seed, scale)`** does just what it takes to know the
   race track exactly. It scouts the circuit's country (below), bakes the
   field over the square round it (erosion, biomes, rivers), routes the
   circuit, splices in its set pieces and towns and sculpts their landforms,
   and plans its height profile and its tunnels, bridges and jumps
   (`road_geometry::plan_circuit`). Nothing is stamped: no road network, no
   ribbons, towns or side roads. The `Sketch` says what the track will be:
   the lap's polyline, length and climb, its towns, set pieces and
   structures with their spans along the lap, the seed and scale, and a
   cheap `height(x, z)` for drawing a thumbnail. It is `Send`, so several
   can be built at once on worker threads.
2. **`Sketch::finish()`** resumes from there, redoing nothing: it routes the
   road network over the sculpted ground, stamps it and the circuit exactly
   as planned (`road_geometry::stamp_planned`), builds the ribbons, the
   towns and the side roads. `Terrain::new` is the two in a row.

A cave (see "Race circuit") is settled in the sketch: kept or turned down
by its road's profile while the set pieces are planned, and its tunnel
planned like any other, so the sketch's set pieces and tunnel spans are
the finished world's. Only its inside - the bore, chambers, fittings and
the floor stamped across them - is laid out in `finish`, once the road
through it is stamped.

Both take an optional progress sink (`sketch_with`, `finish_with`, see
[`src/loading.rs`](../src/loading.rs)): the loading screen passes one that
moves its bar; a sketch built in the background passes `Silent`.
`--pregen-bench` passes one that times every stage.

**Scouting the country.** Baking the field is most of the cost, and the race
only reaches the ground round its own lap. So the circuit's candidate loops
(see "Race circuit") are first pre-scored before anything is baked
([`src/world/circuit/scout.rs`](../src/world/circuit/scout.rs)): on the
analytic terrain, with the ridges raised on a coarse (64 m) mountain mask,
and with the biome provinces read straight from their Worley cells. The best
candidate fixes the country: a square reaching 416 m past the furthest point
of its outline, snapped to 32 m, which is all that gets baked. Inside it the
circuit is routed as before, from that candidate, eleven seeded variations
on it (same centre, a fresh wobble, never reaching further) and any other
candidate that fits, all pre-scored again on the baked ground. A leg pays
heavily to come within 320 m of the square's edge, a lap that still does is
thrown out, and set pieces keep the same margin, so the lap stays out of the
field's fade (checked over seeds 1-100). Far trees past the square take their
kind from the same province cells the field was baked from. Should nothing
route, the next-best country is baked and tried, up to three.

The margin leaves a catchment round the lap for its rivers, room for the road
network the side roads join, and the lap itself clear of the fade. Rivers
come from that smaller catchment, so the widest river in a world is narrower
than it was on the old 4 km square (about 10 m against 15 m, on average over
24 seeds), but the lap crosses about as many.

Seeds 1, 7 and 1000 on a 24-thread desktop (release, `--pregen-bench`):

| | before (4 km square) | after |
| --- | --- | --- |
| whole world | 2676 / 1989 / 2015 ms | 1066 / 668 / 801 ms |
| sketch | 1136 ms (seed 1) | 286 / 227 / 276 ms |
| sketch on 1 thread | 1630 ms (seed 1) | 423 / 298 / 397 ms |
| field grids | 5.8 MB | 1.2-1.5 MB | Press `F4` in-game to see the raw fields directly,
coloured by whichever layer `Tab` selects.

A sparse 0.5 m overlay sits alongside the coarse grid, holding road corridor
stamps - the fine layer erosion and biomes never touch, but the road network
described below writes into on every `Terrain::new`. Reading it back
(`Overlay::sample`) bilinearly interpolates between its own stamped cells,
the same smoothness the coarse grid's Catmull-Rom sampling already gives
everywhere else - without it, a road with real grade to climb read back as
a visible staircase, each 0.5 m stamped step surviving into the rendered
surface once the terrain mesher's own coarser tessellation sampled it.

## Watercourses

[`src/world/watercourses/`](../src/world/watercourses/) puts water in the
channels with the biggest catchments, at whatever height the land carries
them - the lakes are one global plane, the rivers are not.

The erosion pass routes drainage a second time for them, over a pit-filled
surface that keeps a hair of slope across every flat
(`priority_flood_fill_graded`, the epsilon variant of Barnes, Lehman and
Mulla's fill), so water runs on across a filled pit or a level basin floor
instead of stopping at its edge - on the plain fill no catchment grew past a
few hundredths of a square kilometre. Every channel draining more than about
a twelfth of a square kilometre is traced downstream from its source,
highest first, to a lake, the field's edge or the river it joins. Once the
massifs are raised (the drainage was routed without them, so a river is cut
where it would cross one), each trace becomes a river: the D8 path smoothed
and resampled every 4 m, a half-width from 2.5 m to 16 m growing with the
square root of the catchment, and a water surface just under the lowest
ground across its bed, blurred and held never to rise; a tributary meets its
river's surface at the confluence. A river ends where its surface reaches the
lake plane, or where holding it level would need a cutting more than 6 m deep
(its water soaks into the pit the fill had covered). Each point gets a speed
from the fall of the surface and the time the water takes to reach it, which
the shader scrolls by (see [Rendering](rendering.md)).

Each river then carves its bed into the height residual - a rounded bed to
its depth mid-stream, and past its edge a bank held just over the water
before fading back into the ground - so everything after it sees the channel
as ground: the circuit routes round rivers and crosses them square on (a
river cell costs it as much as a lake's), towns and scenery keep off them,
and `Terrain::natural_height` includes them. `Terrain::water_surface` is the
river's surface on a river and the lake plane anywhere else: the buggy floats
in either, and a river's current carries it downstream. A seed gets roughly
2-9 km of running water; `--structure-stats` prints how much, and a
`--spawn-at` over the longest river.

## World scale

How big all of this is comes from `WorldScale` ([`src/world/scale.rs`](../src/world/scale.rs)),
baked in when a world is generated: province size, mountain height and ridge
spacing, basin relief and width, hill size and the snow line. `grand` is the
default; `classic` is the original, minigolf-sized world; `epic` turns
everything up. Change it in the tuning panel's "World" group (`F2`, applies to
the next new world) or from the command line:

```sh
buggymadness --world epic
buggymadness --world grand --world-scale mountain=900,mountain-width=2400,lake-size=5
```

Alpine provinces raise **massifs** from a mountain mask: the alpine weight
box-blurred over a third of a province, so a peak several hundred metres tall
rises out of foothills instead of standing at the province border as a wall.
The mask covers the baked square and 4 km more on every side, as far as the
far terrain ring reaches from the lap. Wide
basins flatten their own floors, so a deep one floods as one big lake rather
than a scatter of ponds between hilltops. Roads and the race circuit pay a
cost per metre of massif and go round through the valleys. A candidate road
whose relaxed profile cannot hold its grade, or needs more than 16 m of cut or
fill, is never built.

## Generation parameters

What the track is built *with* comes from `GenParams`
([`src/world/gen_params.rs`](../src/world/gen_params.rs)), as the land's size
comes from `WorldScale`. Each knob replaced a constant in the generator that
reads it, and `GenParams::DEFAULT` holds exactly those constants: with the
defaults, every seed builds the world it always did (same field content hash,
same structures).

| Key | Default | Range | What it does |
| --- | --- | --- | --- |
| `lap-length` (`lap`) | 3000 | 2000-4500 m | Lap length the circuit's scoring aims for. Candidate loops' radii, figure eights' lengths and the "too long" penalty scale with it, so a longer lap also bakes a bigger country |
| `crossing-chance` (`crossing`, `eight`) | 0.4 | 0-1 | Chance a seed tries for a figure eight first |
| `cave-chance` (`cave`) | 0.25 | 0-1 | Chance a lap tries for a cave |
| `max-towns` (`towns`) | 3 | 0-4 | Most towns along the lap (a city, a town, villages) |
| `switchbacks`, `hairpin`, `corkscrew` | on | on/off | Whether the lap may take each set piece |
| `max-tunnels` (`tunnels`) | 3 | 0-8 | Most tunnels through natural hills; a cave is always bored |
| `max-bridges` (`bridges`) | 4 | 0-8 | Most bridges over dry ground or a lake; a river is always crossed |
| `min-tunnel` | 30 | 15-120 m | Shortest tunnel worth boring |
| `tunnel-cover` (`cover`) | 7.5 | 7.5-30 m | Least hill over the road for a tunnel rather than a cutting |
| `jumps` | on | on/off | Whether a narrow river on a straight is jumped rather than bridged |
| `max-forks` (`forks`) | 3 | 0-6 | Most side roads off the lap |
| `dead-ends` | 2 | 0-6 | Dead-end side roads are tried for while the lap has fewer forks than this (`max-forks` still caps them all) |
| `dirt` | 1 | 0-2 | Dirt sectors' length, times the usual; 0 is an all-tarmac lap, and below about 0.5 a sector cut by a town is dropped |

The presets are `default`, `set-pieces-galore` (a cave every lap, figure
eights more often, two towns), `tunnels-and-caves` (a cave every lap, up to
six tunnels from 20 m), `figure-eights` (every seed tries one) and
`quiet-country` (a 3.5 km lap, no set pieces, eights or caves, few structures,
more dirt). A chance of 1 is an attempt every time, not a guarantee: an eight
that will not route, or a cave whose road the lap holds up, still falls back.

The params travel with the world: `Terrain::sketch(seed, spec)` takes a
`WorldSpec` (scale and params together), the terrain keeps it, and every
generator reads its knob from `terrain.generation()` - or, before any ground
is baked, from the spec the scouting is handed. Nothing reads a global, so
the track picker's workers can each grow a world from other params. A world's
identity is `WorldSpec::fingerprint`: the scale's own fingerprint with the
default params (so lap records keep their key), and a different one with any
other. The picker's cache and the records file are keyed by it.

In the game, `G` on the title screen (`X` / west on a pad, or `CUSTOM` on the
touchscreen) opens the **custom generation** screen: a preset row, every
knob stepped with left and right (`TAB` / north / `DEFAULT` puts one back),
and a reset. The params are the tuning's "Generation" group, saved with the
rest of the tuning in `tuning.txt` (on Android, in the app's files). Back on
the title the picker sees the new fingerprint and regrows its nine tiles; its
header says `GEN: ...` while the params are not the default. On the command
line, `--gen <preset>` and `--gen-params key=value,...` override them for the
run, as `--world` and `--world-scale` do the scale:

```sh
buggymadness --gen quiet-country
buggymadness --gen-params cave=1,crossing=1 --structure-stats 24
```

The stats tools' `--spawn-at` commands carry the run's generation params
along (`--gen <preset>`, or `--gen-params` with the knobs off their
defaults), so pasted back they land in the same world.

## Road network

`Terrain::new` runs two more passes after erosion and biomes finish, both
reading the fully-baked `Terrain` those two leave behind (not the bare
`WorldField` they themselves work from):

- **Route finding** ([`src/world/roads/`](../src/world/roads/)) picks
  candidate sites by scanning a dedicated 16 m routing grid for three terrain
  features - saddles between the surrounding high ground (passes), crossings
  over a channel the hydrology pass considers a real river (fords, shallow
  and gentle enough to cross without a bridge), and flat ground sitting below
  its own neighbourhood (valley floors) - then keeps a well-spaced, capped
  subset of them, filled round-robin across the three kinds so a seed with
  abundant valley floors and rare fords doesn't fill the cap before ever
  reaching one.

  An A* solver joins sites together, minimising length plus a grade-squared
  penalty, an approximate cut/fill cost from the height change itself, a flat
  penalty for touching water, and a bias against routing through wetland. Two
  profiles - a graded road that reshapes the ground to stay gentle, and a
  track that just follows what's there - share this exact cost function with
  different weights; either one's own maximum grade rules out a step from
  the search outright, which is what makes "no route climbs a face the buggy
  cannot" true by construction rather than merely discouraged.

  Topology comes before geometry: candidate edges are the union of the
  sites' Gabriel graph (Gabriel 1969 - an edge survives only if no third site
  sits inside the circle it spans) and each site's nearest few neighbours,
  scored by running A* on each candidate and built into a minimum spanning
  tree with Kruskal's algorithm. A handful of the Gabriel edges the tree
  didn't use are added back wherever both endpoints are already connected,
  closing loops so the network circulates rather than radiating from one hub.

- **Road geometry** ([`src/world/road_geometry/`](../src/world/road_geometry/))
  turns each edge's Douglas-Peucker-simplified path into an actual drivable
  shape: a Catmull-Rom spline fit and arc-length resample, iterative
  curvature relaxation holding turns to a bound derived from the tyre
  model's real grip limit at an assumed cruising speed (not picked by eye,
  and since capped a second way - a *geometric* ceiling of roughly
  `1 / (half_width * 4)`, so a too-tight turn can't fold a wide corridor's
  own embankment stamp over itself), and a longitudinal profile that is the
  ground's height blurred along the road (eased back to the ground's own
  height at each end, where another edge meets it) and then held to a 20%
  grade - gentler than the 30% the A* search allows, with cut and fill
  taking up the difference. The grade limit is exact: the average of the
  lower envelope `min_j(h_j + g d)` and the upper `max_j(h_j - g d)`, both
  `g`-Lipschitz, clamped into the band the pinned ends allow (an earlier
  neighbour-clamping relaxation never quite converged and left about 6% of
  segments over the bound). A station that doubles the
  path back on itself (the edge's fixed end point can land behind the last
  station the spacing filter kept) is dropped first.

  The relaxed stations are then fit with a second Catmull-Rom curve - height
  included, so the longitudinal profile is as smooth as the plan - and
  resampled every 2 m into **cross-sections** (`road_geometry::cross_sections`):
  a centre, a height and a unit normal each. The stamp writes the overlay
  from the *strips between consecutive cross-sections*: every overlay cell
  is solved for its position in the strip it falls in (`t` along, `lateral`
  across - the point lies on the transverse line interpolated between the
  two sections) and takes `lerp(h0, h1, t)`. Two consecutive strips share
  their boundary section exactly, so the height is continuous across every
  joint and **constant across every cross-section**: the carriageway is flat
  across its width, as a graded road is built. Full height override within
  the profile's half-width (9 m, an 18 m carriageway), smoothstepping to
  zero over an embankment margin - a fixed floor widened per station to
  whatever that station's own cut or fill actually needs to stay a real,
  drivable-looking batter rather than a cliff, since squeezing several
  metres of fill into the same fixed few metres a gentle station gets
  produces a slope far steeper than any real embankment - tagged with a
  surface class recording whether that station cuts into the original
  ground, fills over it, runs level, or crosses water (a bridge-flagged
  causeway with no deck geometry or collision of its own - that needs #37,
  which doesn't exist yet). Past either end of an edge a rounded apron falls
  off from the end point. The embankment margin comes from the depth of cut
  or fill against noisy natural ground, so it is box-blurred along the road
  (about 12 m) and interpolated across each strip; taken per cross-section it
  made adjacent strips fade over different widths, a comb of tall thin shards
  down the face (`the_embankment_fades_evenly_along_the_road`). A 0.75 m
  full-weight shoulder past the drivable edge keeps the ribbon's outline on a
  clean plateau rather than the overlay's half-metre staircase.

  An earlier version stamped each straight segment as its own ramp along its
  own direction and had neighbours defer to each other at joints. At a bend
  the iso-height lines of two adjacent ramps diverge, so the surface tilted
  sideways near every joint - measured at up to half a metre across the width
  on a steep grade. Physics reads that field directly (so it was felt) and no
  meshing could hide it; it was also the root of the "waffle" of tent-shaped
  plateaus that the deferral logic was patched to suppress. Stamping from
  shared cross-sections removes the cause rather than the symptom
  (`the_carriageway_is_flat_across_its_width` pins it down).

  The chunk mesher (`chunks::build_chunk`) reads a stamped cell's surface
  class into the vertex albedo it would otherwise compute from
  `Terrain::surface_color`, and `vehicle.rs` scales both tyre grip and
  rolling resistance by `Terrain::surface_class` at each wheel's contact
  point (roads grip better and drag less than open ground, wetland grips
  worse and drags more) - the same per-wheel hook `in_water` already used,
  so a lap along the network is both easier to hold a line on and
  genuinely faster than the same route cross-country.

  Two more things happen at the same mesher/shader boundary, both `#33`'s
  own harder half (deferred out of the first pass that landed the albedo
  tint and grip above, because both needed live-in-game screenshot
  iteration rather than headless stats to get right):

  - **A material code, packed into the spare channel.** Every vertex
    `world_fragment` shades is either lit (terrain, scenery, the buggy) or
    emissive (beacons, dust); a lit vertex's own `color0.a` has always been
    a flat, unread `1.0`, since alpha only means something for the emissive
    half's real transparency. That makes it free: `chunks::build_chunk`
    packs the stamped cell's `(surface class, cross-section weight)` into a
    road vertex's alpha via `road_geometry::material_code`, and
    `world_fragment` forces every lit vertex's *output* alpha back to `1.0`
    regardless (`out_alpha = mix(1.0, v_color.a, v_emissive)`), so nothing
    about how anything actually blends changes. The shader decodes the code
    to switch its procedural grain per road class (gravel/rock/earth/deck)
    and blend between a "wheel-worn interior" and "scuffed verge" look
    across the packed weight - see `shaders.rs`'s own doc comment on the
    vertex conventions for the exact packing, and
    `road_geometry::material_code`'s for why the channel was free.
  - **Finer tessellation inside the corridor.** A 9 m road approximated by
    the mesher's ordinary ~1.6 m cell reads as a blobby staircase, not a
    curve. `chunks::build_chunk` subdivides any grid cell the overlay
    stamps (`subdivide_corridor_cell`) into a fan of triangles around one
    or more interior split points, each a fresh sample of the true height
    field - rounder curves, for free, with no bookkeeping about
    neighbouring cells, because every new vertex is strictly interior to
    its own cell (the shared boundary edges neighbouring cells rely on are
    never touched, so an unsubdivided neighbour can never crack against
    one that is). Each interior split point is placed by
    `chunks::tangent_biased_split`, not a plain corner-average centroid -
    biased towards the corridor's own local direction (`Terrain::road_centrelines`,
    the exact relaxed stations `road_geometry` already stamped, so the two
    can never disagree; `chunks::nearest_road_tangent` finds whichever
    segment is nearest a given corridor cell) so a curving road's own
    interior edges tend to run along or across it rather than at whatever
    angle the grid's own diagonal happens to fall - #74's "diagonal roads
    waste triangles" complaint, addressed at the one place this mesher can
    safely vary a cell's own tessellation shape without moving its shared
    boundary. The bias is a barycentric weight, not a clamp-after-the-fact:
    every weight stays bounded above zero for any tangent angle whatsoever,
    which is what keeps the split point strictly interior (and so
    crack-safe) at every recursion depth exactly like the centroid it
    replaced. A road vertex's *shading* normal is deliberately not the same
    fine finite-difference sample its position is: subdivision packs
    several independent normal probes into the same small area, and at the
    terrain's own small, chatter-sensitive epsilon that reads as a field of
    glinting facets rather than gravel, confirmed by screenshot before
    `chunks::road_smoothed_normal` (a wider, road-appropriate epsilon - a
    real graded road is levelled, so it should shade smoother than the
    rough ground either side of it) replaced it for every corridor vertex.
    That smoothed normal is blended against the natural, un-smoothed one by
    the overlay's own continuous weight (`chunks::blend_road_normal`), the
    same quantity height already blends by, rather than switched on
    outright the moment any stamp at all covers a point: a hard switch
    right at the embankment's outer edge - continuous height, discontinuous
    shading normal - is what a dark, jagged facet on steep ground next to a
    road cut turned out to be (anxietism/buggymadness#75), not a height bug.
  - **A dedicated ribbon mesh** (anxietism/buggymadness#74, #78;
    [`src/ribbon/`](../src/ribbon/)). The drivable surface is no longer
    tessellated by the shared terrain grid at all. `Terrain` keeps one
    `Ribbon` per edge, built from the very cross-sections the stamp used
    (rows every 2 m, six 3 m columns across the carriageway), so the outline
    is a true curve and the mesh agrees with the stamped height by
    construction. The ribbon does not stop at the road's edge: each row also
    reaches out across the flat shoulder and the whole embankment, to where
    the stamp's weight falls to zero, in bands (a vertex at the shoulder's
    edge, then four more out to the outer edge, closest together near the
    road). Left to the terrain grid, one triangle spanned the corner where
    the shoulder turns into a cut or fill face; it interpolated the flat
    road's shading normal up a near-vertical wall, which read as pale
    wedges fanning up the face at every row. Banded like this, the verge is
    tessellated as evenly as the road however steep it is. Its outer edge is
    capped at 0.6 of the local turn radius so cross-sections cannot fold over
    each other on the inside of a bend.
    Per chunk, `ribbon::corridor` cuts every terrain-grid cell the ribbon
    touches along the ribbon's outline (`clip.rs`: Sutherland-Hodgman
    against each row's quad, transverse planes first so a plane's seam
    can't run on past its own row and leave slivers beside a gently kinked
    outline), drops the part under the road, and emits the ribbon's own
    cells clipped to the chunk rectangle. Crossing roads are resolved by
    subtracting earlier ribbons from later ones. `Soup::build` then welds
    points within 5 mm, inserts any position lying on a polygon's edge into
    that polygon (the T-junction repair - a ribbon row vertex on the terrain
    side of the outline, say), and triangulates without adding boundary
    vertices. Every cell that shares an edge with a cut cell's non-corner
    vertex is rebuilt too (a worklist; rebuilt, not cut), so a cut cell never
    leaves a neighbour's straight edge as a T-junction; on a steep cut face
    that height error would be decimetres. A region is only applied to a
    triangle it actually meets (`Convex::split_if_met`): cutting by a region
    that merely overlaps a bounding box leaves seams along the extended
    lines of its planes. Each chunk also cuts the ring of cells just outside
    itself, the way its neighbour will (cells are decided from their own
    geometry alone), purely to learn which vertices the neighbour puts on the
    shared seam - without that, a boundary cell could carry a vertex its
    neighbour lacks, and the ground opens a hairline hole to the water plane
    beneath (`neighbouring_chunks_put_the_same_vertices_on_their_shared_seam`). Vertex heights are `Terrain::height` at each
    position - never interpolated - so physics and rendering read one
    surface (`the_drawn_road_surface_matches_the_height_physics_reads`).
    The ribbon is always packed gravel (or a deck over water), or on a
    town's side street the circuit's asphalt, a shade lighter: the
    cut/fill classes describe the *embankment*, and drawn along the road
    itself read as bands of rock and earth striping the carriageway, so they
    now colour only the terrain beside it. There is still no texture/UV
    pipeline (surface detail is procedural noise sampled by world position),
    so the ribbon carries no directional UVs; `--no-ribbon` switches back to
    the old grid tessellation for A/B comparison, and `--road-tour` saves
    screenshots of representative road spots.

## Race circuit

The road race used to pick its lap out of the road network, and on most seeds
the network offered nothing worth racing: its loops are whatever the minimum
spanning tree plus a few extra edges happened to close, often a thin spur with
a hairpin at the end or a few hundred metres round a junction. So each seed
also lays out a circuit on purpose
([`src/world/circuit/`](../src/world/circuit/)), loop first and terrain
second:

1. **Shape.** Candidate loops are star-shaped blobs - a circle of 340-520 m
   radius whose radius wobbles with its 2nd, 3rd and 5th harmonics, so no two
   are alike and none can cross itself - dropped at seeded spots across a
   4 km arena round the origin.

   About two seeds in five (`GenParams::crossing_chance`, 0.4 by default; `CROSSING=1`
   or `0` forces it either way) try a **figure eight** first
   ([`figure_eight.rs`](../src/world/circuit/figure_eight.rs)): a lemniscate
   of 2.7-3.5 km whose two lobes cross at 68-90 degrees. Its candidates are
   scouted on the analytic ground like the blobs, and the best one's square
   is the first country baked. The crossing is laid as two straight arms,
   each running `LEVEL_REACH` + 40 m either side of the centre so both ramps
   stay straight; the lobes are routed with the same A* as below, with the
   ground round the centre exempt from the crowding cost, and the
   closest-approach test skips pairs of points both that near the crossing.
   A candidate is kept only if the lap as built crosses itself exactly once,
   at 60 degrees or more, and stays `LAP_MARGIN` clear of the baked
   square's edge. The best eight's square holds it and fifteen variations
   on it (the crossing moved up to 150 m, a fresh heading and angle) and
   nothing else; when none routes, the seed moves on to the countries
   scouted for blobs, exactly as if it had never drawn an eight.
2. **Pre-score.** Each outline is sampled for open water and steep ground
   (bad) and for how many distinct biome provinces it passes through, each
   for at least 120 m (good: a lap should be a tour, not four kilometres of
   one kind of country). This is done first on the analytic ground, to pick
   the country to bake (see "Staged generation"), then again on the baked
   ground for the candidates that fit in it.
3. **Route.** The best few are routed for real. Control points every ~230 m
   round the outline are nudged onto the gentlest dry ground within 64 m and
   joined in order by the network's own A* (a `RACE` profile that dislikes
   grade more than the graded road does), with the ground earlier legs took
   made expensive so a later leg cannot run back alongside one; out-and-back
   spikes where two legs meet are cut out.
4. **Final score.** The routed loop is fitted exactly as it will be built and
   scored on that: length against a 3 km target, biome count, water, the
   sharpest turn and how close two separate stretches come.

The winner is a tour of the country, kept to gentle bends and grades. Before
it is built, [`src/world/circuit/features/`](../src/world/circuit/features/)
claims stretches of it and splices a designed path into each - towns first,
since they need the most room, then the set pieces, then villages wherever
there is still room:

- **Towns** are street grids the lap turns through - see Settlements below.
- **Switchbacks** climb a cliff in four or five tiers, 56 m apart and joined
  by hairpins, then run on along a ridge that falls gently away along the lap
  behind the top (44-67 m of climb).
- **A corkscrew** climbs to a blind crest, then turns sharply one way and
  straight into a sharper turn the other while dropping 15-19 m at up to
  19%.
- **A hairpin** turns off up a spur 150-190 m long, swings round a 30 m
  hairpin at its end and comes back down beside itself.
- **A cave** runs straight for 260-330 m under a massif raised over it, and
  the lap tunnels through it into caverns (see Tunnels below). Natural
  cover deep enough for a cavern is rare, so the cave raises its own: a ridge
  46 m over the ground, full height out to 40 m either side of the road and
  gone by 108 m, falling away to nothing at the stretch's ends. It is tried
  on about a quarter of seeds (`GenParams::cave_chance`, 0.25 by default) right
  after the towns, before the other set pieces, since it needs the longest
  run; a cave is laid as a chord from where it leaves the lap to where it
  rejoins it, turning no more than about 35 degrees at either end. Once
  every set piece is planned, the lap's height profile is worked out as it
  will come out (`road_geometry::stations_over`, over the ground with the
  other landforms raised), and the cave is kept only if the road runs at
  least 18 m under the massif wherever the massif stands near its full
  height; otherwise the set pieces are planned again without it. A cave
  across a valley between two long climbs fails this: the grade limit holds
  its road up the valley's sides, and the hill over it is too thin to bore.
  On seeds 1-24 a cave lands on 6 of them.

The landforms need not exist already: each set piece raises its own into the
height residual before the lap is built over it (`features::Sculpt`). The
switchbacks' cliff stands each tier on a level bench at the height the road
reaches there, with a near-sheer band between benches, and runs on either
side as a bare rock wall; the corkscrew's crest and the hairpin's spur are
ridges following the path. Each set piece also carries a zone that lets its
stretch of the lap turn tighter, climb steeper and blur its height profile
less than the rest. A claim is kept only if nothing else of the lap runs
through its ground, comes within 48 m of its path or is lifted by its
landform, and nothing of another claim is either; network roads routed over
the raised ground or through a town's grid are left out like those near the
circuit. `--structure-stats N` lists each seed's set pieces with `--spawn-at`
commands to see them.

A cave's road must run under its massif, not over it: the lap's height
profile reads the ground with every cave's massif taken back off it
(`features::bore_lift`), so it holds the height of the ground the massif was
raised on, and the structure planner finds tens of metres of hill over it.

The result gets the road-geometry treatment, closed: a closed Catmull-Rom fit
resampled evenly all the way round, curvature relaxation round the loop, and
a height profile that is the terrain's own height **blurred along the loop
first** (about 30 m either way) and only then held to a 10% grade - so the
road rides over the country's long swells but not its bumps, with cut and
fill taking up the difference - kept 1.2 m above the water plane where it
crosses a lake on a bridge (see below), and where a figure eight crosses
itself the two passes are parted (see "Crossings" below); in a set piece's zone the blur is shorter and
the grade limit its own. It starts on its straightest stretch at least 150 m
from any set piece or town, and its
cross-sections are spaced evenly all the way round with the last a copy of the
first, so it is stamped and meshed as one ribbon with no seam. Network roads
that would come within 70 m of it are left out, so the circuit never shares
ground with a junction or a crossing - though some of those roads come back
as the forks below.

`--map` draws a seed's world and circuit from above, the race line coloured by
grade and the towns' buildings drawn in; `--race-sim N` drives it headless with the autopilot on N
seeds (`FIELD=5` for a whole field with traffic) and reports lap time, time
off the carriageway, rescues and the steepest grade actually stamped.

## Tunnels, bridges and forks

[`src/world/structures/`](../src/world/structures/) decides where the circuit
is built as more than an earthwork, and [`src/civil/`](../src/civil/) draws
it. `--structure-stats N` lists them for N seeds with `--spawn-at` commands for
each (from above, driving in, from the far end, inside a tunnel, close up on a
fork's barrier); on seeds 1-24 about a quarter of laps have a tunnel, most
have a bridge, and nearly all have forks.

**Finding them.** The circuit's height profile is a blurred, grade-limited
copy of the ground, so it runs well under a hill it holds its line through and
well over a valley it crosses. Before the circuit is stamped, each
cross-section is measured against the natural ground at its centre and just
past either edge of the carriageway: a run where the hill stands at least
7.5 m over the road right across it, at least 30 m long, becomes a tunnel; a
run where the road stands at least 5 m over the ground right across it, or
over open water, at least 16 m long, becomes a bridge (short gaps that nearly
qualify are joined over). None is built within 160 m of the start or 70 m of
a town's main street, a lap gets at most three tunnels and four bridges (by default - see
"Generation parameters"), and
structures are kept paved (the dirt sectors give way). Over open water the
circuit's floor is raised to 3.2 m above it, so a bridge clears the water.

**Rivers.** A river is always crossed by a structure, whatever the count, the
length or the towns: a fill would dam it. Where the stations cross one, the
road is held at a floor over its surface, falling away at 8% either side (a
cone put on after the blurs, which would otherwise flatten a crossing only a
few stations wide). A crossing at most about 10 m of water wide, on a
stretch that runs on within about 37 degrees of straight for 24 m either
side and clear of a lake's mouth, is held just over the banks and jumped:
the road rises over the last 14 m to a lip 1.4 m over it at the near bank,
leaves a gap over the water (nothing is stamped there and the ribbon draws
no road over it, so the river runs on underneath) and lands on a ramp 0.8 m
over the road at the far bank, easing back down over 16 m. Any other
crossing is held 3.2 m over the water and bridged. A car needs about
18 m/s at the lip to clear the widest gap, and the autopilot stops braking
45 m out and takes every jump flat out. A car that drops short is put back
on the road at least 60 m before the lip (`JUMP_RUN_UP`; a standing start
from 45 m clears it), never on the ramp, and no checkpoint stands over a
jump, where a flying car would pass over it. `civil` faces each ramp's end
in timber down to the river bank, with hazard boards along the lip. On seeds 1-24 about one lap in eight has
a jump and about half cross a river on a bridge.

**Stamping and drawing them.** A structure's cross-sections are stamped
across the carriageway alone, with a 1 m fade instead of an embankment: the
overlay - what physics drives on - holds the bore's floor or the deck, and
leaves the hill or the valley either side as it was. The ribbon then marks
those strips as *covered*, and draws their whole width a second time as
`ribbon::Kind::Cover`, which the mesher samples from the natural ground
(`Terrain::natural_height`) rather than the stamped one: the hill closes over
the road, and the valley floor runs on under the deck. Where a covered strip
meets an open one the stamped and natural grounds part, and the gap is
exactly what a portal or an abutment closes. The track under a tunnel carries
how deep in it is (packed into its sun-visibility channel), and the shader
takes daylight and sky away from it, ramping in over the first metres.

`civil` builds the rest: a tunnel's lining, its lamps, and a stone headwall at
each portal with wing walls stepping down into the cutting; a bridge's slab,
parapets, railings, piers down to the natural ground (or the bed, over water)
and abutments. Trackside furniture and scenery keep off both.

**Forks.** Once the towns are built, side roads are laid off straight
stretches of the circuit, clear of the start, the structures and the towns, at
a shallow Y or square. One that can rejoin the network is preferred: either
running out along the line of one of the network roads left out for coming
too near the circuit, back to where it led, or straight to the nearest
network road. A dead end, bending away out of sight, is added only while the
lap has fewer than two forks; it gets at most three. A side road leaves level
with the circuit, eases into the ground's swells and is stamped as a graded
dirt road under the circuit's stronger cells, with its ribbon listed after
every other so the circuit wins where they meet. It is closed where its near
edge has just cleared the circuit's: barrier boards across the carriageway
with amber lamps, a "road closed" sign, no-entry signs either side, a taped
fence across the verges and cones along the circuit's edge across the mouth.

**Crossings.** Where a figure eight passes over itself
([`road_geometry/levels.rs`](../src/world/road_geometry/levels.rs),
[`structures/crossing.rs`](../src/world/structures/crossing.rs)), the height
profile is pulled apart after the blurs, like the river crossings: the pass
already higher is held 3.75 m above the mean of the two and the other 3.75 m
below, a 7.5 m gap on a 48 m plateau with ramps at 8% either side
(`LEVEL_REACH`, about 71 m from the crossing). The upper stretch's sections
over the lower road become an **overpass**: the lap is stamped first with
them left out, the overlay cells under the deck are copied into the
overpass's own `LowerGround`, and only then is the deck stamped, narrow and
on top. So the overlay holds the deck there, and `Terrain::cover_height`
reads the road under it; `ground`, `ground_normal` and `ground_surface` pick
one or the other by the body's height, as they do over a tunnel, and
`Terrain::road_height(p, dir)` picks by heading for placing a car or a gate.
The deck runs on from the crossing as a viaduct for as long as the upper
stretch stands 5 m or more over the ground (`BRIDGE_DROP`, as for a
bridge) or over the lower road's cutting, whose banks are taken to rise
at the stamp's steepest slope from just past its edge - up to `DECK_REACH`
(800 m) either way. No other structure may be planned there, so without
it a stretch on a tall fill would be an earth bank the lower road cuts
through in a slot no wider than its own stamp, a sheer wall either side
as tall as the fill; and a lower road in a deep cutting would meet the
upper stretch's corridor beside a short deck in a wall as deep as the
cutting. The viaduct stands on evenly spaced piers clear of the lower
road. Under the deck the ground drawn is kept below the slab, and just
past its footprint (where the ground drawn under it can land a hair
outside) it is the stamped ground beside it, not the natural ground.
The lower stretch is an **underpass**, listed so it is kept clear of
furniture and scenery but with no works of its own. The deck is drawn like
any bridge, with three pier columns on each side standing 2.25 m clear of
the lower road's edge; its parapets stand at the deck's height, so a car underneath
meets none. The ribbon draws the lower carriageway at its own height
(`ribbon::Kind::Lower`) and shaded under the deck, with the deck's banks
left out over it. No checkpoint gate stands within reach of either pass
where they cross, the minimap and the second screen draw the upper stretch
over the lower (only there, however far the viaduct runs), and the
chase camera keeps under the soffit. `--structure-stats` lists each crossing
with `--spawn-at` commands from above, from below, under the deck and
driving in on each level.
A crossing never lands in a cave: a figure eight whose crossing would fall in
a set piece's zone, or under one's landform, is turned down.

**Rock bores and caves.** A tunnel is no longer always lined
([`src/world/caves/`](../src/world/caves/)). One bored through a cave's
massif is always built, whatever the structure limits (the planner holds it
past the start and town clearances, the count and the merges), and gets the
cave's look: one big chamber, a chain of three or four with rock pillars
either side of the road, or a chamber with an underground pool beside it -
lit by lamps (posts along the road, floodlights on the chamber walls) or by
glowing crystal clusters, by the seed. A natural tunnel at least 60 m long
with at least 9 m of hill over 70% of it is left as rough unlined rock half
the time; otherwise it keeps the lining. Few natural tunnels are that long
and deep: on seeds 1-24, three came out rock.

Inside, a rock bore is a density field in the tunnel's own frame (`s` along,
`l` across, `y` up from the road), positive in rock: a rounded bore 11-12 m
either side and 8-9 m high, smoothly unioned with ellipsoid chambers (20-60 m
wide, 12-30 m high, placed where the hill stands highest over them),
roughened by two octaves of seeded 3D noise, with pillars stood back in, a
channel kept open for the road (the carriageway and 0.7 m more, 6 m high),
the floor below and a ceiling above: the hill's surface less `HILL_REACH` +
0.6 m, so nothing in the cave is ever within reach of the hill's own layer.
Each end keeps an 8 m lined stub behind an ordinary portal, and the bore
flares out of it over 14 m, so the portals are a lined tunnel's and the
chambers stay out of the thin cover by the mouths.

Everything reads the field. Its slice at 1.2 m over the road, by marching
squares, is the walls the cars hit - pillars, a low wall round the pool and
the lamp posts included - and the lining's walls stand only in the stubs. The
floor beside the road, out to the walls, is stamped into the overlay as dirt
(`road_class(ROAD_CUT, Dirt)`), and the tunnel's footprint widened to it, so
`Terrain::ground` still picks the hill above and the floor below across the
whole chamber; the near terrain (`Structures::cave_floor`) draws the hill
there, not the stamped floor. The chase camera stays under the bore's own
headroom. Scenery keeps off the stamped floor, as off any stamp, and
trackside furniture off the structure as before.

`--structure-stats` prints each tunnel's look and light, a `--spawn-at` from
inside each chamber and one at a pool, the triangles its mesh takes, and a
tally by look; on seeds 1-24, 12 tunnels: 3 lined, 3 natural rock bores and
6 caves (3 single chambers, 2 chains, 1 with a pool), the rock lit by lamps
in 2 and crystals in 7. The lamps and crystals are baked into the rock, and handed to
the light grid as well (see [rendering](rendering.md)), which lights the
road and the cars through the cave.

**Walls.** Tunnel linings, portal faces, bridge parapets (run on a little
along each approach) and the barriers across forks and closed town streets are wall segments the buggy collides
with as it does with buildings (`vehicle::buildings`), and the chase camera is
kept inside a tunnel's bore.

## Settlements

[`src/world/settlements/`](../src/world/settlements/) grows the villages,
towns and cities the race runs through. Each is a grid of streets, and the
race runs through it the way a street circuit does - along its avenues and
round its corners - so driving through one is just more of the race: no gate,
no loading, nothing streamed in late (every building is placed during world
generation and meshed alongside the trackside furniture).

**Planning** runs on the routed lap, before anything is built (see Race
circuit above). A grid is laid across the lap in a frame along the way it
runs - 370 by 270 m for a city, 260 by 200 m for a town, 170 by 140 m for a
village - wherever the lap enters at one end and leaves at the other, nothing
else of the lap comes near, and the ground under it is dry, gentle enough
(30-40 m of relief at most) and habitable (bare rock and dune are not).
Avenues run the way the lap does, about 60-70 m apart and placed so the lap's
way in and way out both sit near one; cross streets run square to them every
80-88 m. The lap is rerouted along the grid: in along one avenue, a jog down a
cross street or two - out to the next avenue and back again where it comes in
and leaves on the same one - and out along another, every corner a kerbed 28 m
quarter turn. A village usually runs straight down its main street.

Once the circuit is stamped, every stretch of the grid the lap does not take
becomes a **side street**, paved and stamped like the forks below, each
running from where it meets the lap outwards. All of a town's streets take
their height from one function - the lap's own height near it, easing into
the town's smoothed ground 14-54 m away - so two side streets crossing agree
on the ground where they meet. They are stamped as their own surface class
(`Pavement::Street`: tarmac to the tyres) so the shader draws them as the
circuit's asphalt, a shade lighter, rather than gravel. Each end of a side
street that opens onto the lap is closed a little way in with a fork's barrier,
signs and cones (`structures::street_closures`), solid like a fork's, so the
field keeps to the lap through town. The stretch of the circuit inside the
grid is the town's main street and is kept paved.

**Layout** runs once the circuit and the side streets are stamped, so it knows
how far each road's embankment reaches. Each side of every street - the main
street first - is walked in arc length, laying a frontage of buildings facing
the road just past the pavement (or the embankment, where that reaches
further): terraced shops with homes or offices above in a city, with up
to two further rows of taller blocks and the odd tower behind a back lane;
shops and houses under gabled or flat roofs in a town; detached houses with
gardens between them, and a church with a tower and spire, in a village.
Buildings are taller towards a settlement's centre. Every footprint is checked
against open water, every road centreline (the circuit's other stretches
included), the relief of the ground under it (up to 7 m - the hills are the
norm here - taken up by the pad and a stone plinth) and every building already
placed (a separating-axis test), and dropped if it fails any; on the inside of
a bend, where neighbours fan in towards each other, a narrower building is
tried before giving up, and at a corner, where the next street cuts in. Most
dropped footprints are on steep ground behind the frontage or at the corners
of a block.

[`src/world/terrain_adapt/`](../src/world/terrain_adapt/) then turns each
footprint (grown by a 1.2 m apron) into a levelled pad, the same "where does
the ground end up" job road geometry does for a corridor: sample the
footprint's own four corners and average them into one pad height, stamp it
into the overlay, then blend the surrounding ground into it - gently (a few
metres) on the side the pad merely grazes, steeply (well under a metre) on any
side the natural ground drops away underneath it, reading as a retaining wall
rather than a slope. A footprint whose corners disagree by more than a metre
or so terraces instead of forcing one pad across the whole thing - split in
half along whichever axis carries the bigger height gradient, recursing
(closed-form, always terminating) until the pieces agree or a minimum size
stops it. Within the pads, and when they are merged into the road overlay,
the stamp that overrides the ground harder wins a cell, so a pad's soft edge
never shaves a road's shoulder or a neighbouring pad's level floor. Each
building then reads its floor level off its finished pad, and its plinth
reaches down to the lowest ground round it.

[`src/townscape/`](../src/townscape/) builds the meshes. Every building is
built from a text model in `assets/models/` - `house` (houses, shops and
blocks), `church`, `mall`, `hangar` and `barn`, in the car model language
with a `building-model 1` header (see
[`src/carmodel/buildings.rs`](../src/carmodel/buildings.rs)) - given that
building's size, floors, roof and colours: its plinth, walls, windows on
every face, a door or a shopfront with an awning, and a gabled roof (with the
odd chimney) or a flat one behind a parapet with plant on top; a village
church's square tower and spire; a strip mall's row of shop units under a
canopy; a hangar's roller shutter, rooflights and barrel roof; a barn's
braced doors and hayloft. Along every
street pavements and kerbs (open across the mouth of each street that meets
it), staggered street lamps and, in a town or a city, a
zebra crossing at its centre. A town's colours follow the country it stands
in: plaster, brick and tile in temperate country, adobe in the desert, stone
and dark timber in the mountains. Trees, rocks and the trackside furniture
are kept out of the built-up area, and the vehicle collides with every
footprint (`vehicle::buildings`) - a wall stops a car rather than letting it
through.

### Outskirts

[`src/world/settlements/outskirts/`](../src/world/settlements/outskirts/)
grows the country round each town once every town is built, so a town thins
out into its surroundings rather than stopping dead at the end of its grid.
Walking out along the lap from both ends of the main street, each side of the
road is laid parcel by parcel, and what a parcel becomes depends on how far
out it is:

- **Suburbs** nearest the town: detached houses well back on big lawns, a
  concrete drive down one side, often a garage at its end and a car out front.
- **Trade** next, past a town or a city (only sometimes a village): **strip
  malls** - a long single-storey row of shop units behind a levelled car park
  with painted bays, parked cars and a sign out by the road - and **industrial
  units**, a hangar or two on concrete aprons beside a levelled yard of
  containers (sometimes stacked), crates, oil drums, pipes, scrap and tanks.
  The stretch keeps one kind for a few parcels before switching.
- **Farmland** beyond, out to halfway to the next town: fields of wheat,
  barley, a young green crop, plough, pasture or rapeseed, often a second
  field behind the first, bales lying on a harvested one, and now and then a
  farmstead - farmhouse, barn, silo and bales round a gravel yard.

Where each band ends is jittered per side, open ground breaks the bands up
more often further out, and a parcel that does not fit - on a road, in the
water, on a bridge or a tunnel, inside a town's grid, over anything already
claimed, or on ground too rough for what it holds - is skipped, so the two
sides of a road never mirror each other. Only what is levelled has to be
gentle (no more than 7 m of relief, as a town's buildings): a house's
footprint, a car park, a yard. Lawns and fields follow the hills. Trade and
fields that do not fit try again smaller. Last, fields are scattered in a
ring round the town's grid, off any road and roughly square to it, so a town
stands in farmland on every side and not only along the lap.

The outskirts' buildings join the town's own (after them - `Town::core`
counts the town's own), so they get pads, plinths and collisions the same way;
car parks and yards are levelled as pads too. Props collide like walls. Lots
paint the ground under them through the chunk mesher (`Terrain::painter`):
crops in rows (faded out where the mesh is too coarse to show them), mown
lawns, concrete, gravel and tarmac. Trees keep off the fields, yards and car
parks (lawns keep theirs), and side roads keep off everything built but may
cross a field. Being in a town (`Terrain::in_town`, which names the town on
the HUD) still means its own streets and buildings.

The props are drawn from text models in `assets/models/` too - see
[`src/carmodel/props.rs`](../src/carmodel/props.rs) - and the outskirts are
batched into meshes by 250 m square, so the country round a town is culled
piece by piece.

## Determinism

Everything above runs from the seed alone, with a fixed iteration order
throughout, because two things depend on it staying bit-identical forever:
`records.txt` stores personal bests keyed by seed, and the physics samples
whatever the pregen pass produced directly, with no separate collision mesh to
fall back on. A generator that drifts between runs silently invalidates every
stored record and can change what a course even looks like underfoot.

`WorldField::content_hash` folds the seed and every layer's raw contents into
one hash; the test suite builds the same seed twice and asserts the hash
matches. If it ever doesn't, the regression is in whichever pass most recently
touched `Terrain::new` or `WorldField` - not in the test.

## Tooling

- `F4` opens an orthographic top-down field inspector over the whole baked
  area, centred on it, coloured by whichever layer is selected; `Tab` cycles layers. It
  bypasses the normal lighting and post-processing chain entirely, since there
  is nothing to light - just raw field data.
- `--inspect` prints pregeneration timing, the field's content hash, and each
  layer's resolution and extent, alongside the usual course layout, without
  opening a window.
- `--pregen-bench` times every stage of generation through a progress sink,
  the sketch and the finish separately, and prints what the sketch says the
  track will be and the baked area's size and memory, for profiling
  generation without opening a window. `GEN_THREADS=n` caps the threads
  generation fans out over, to time it as a phone's spare core or two would.
- `--road-stats` builds the road network for both cost profiles and prints
  each one's site counts (by kind), edge count, total simplified length,
  average edge cost, and how many overlay cells the corridor stamp wrote
  and how long that took - without opening a window or needing a mesh to
  exist. It also prints a ready-to-paste `--spawn-at` command for the site
  nearest the origin: the road network's sites are scattered across the
  whole baked area with no relationship yet to where a course actually
  starts (that's issue #45, "lay the course out on the road network," not
  done yet), so a road can be many hundreds of metres from a normal spawn
  point and easy to never stumble across while just driving.
- `--settlement-stats` builds the seed's world and prints each town along
  its circuit: kind, where it lies along the lap, its buildings by use, how
  tall they get and how far from the road they reach - with two
  ready-to-paste `--spawn-at` commands for each, one from above and one from
  a driver's eye on the way in, what its outskirts hold, with a
  `--spawn-at` for its first strip mall, industrial unit and farmstead - plus how many pad overlay cells its
  buildings take and how long the whole world took.
- `--spawn-at x,y,z,yaw,pitch` skips the title screen and starts already in
  noclip at that eye position and look orientation - the same five fields a
  screenshot filename or `--road-stats`' own suggestion carries, so a spot
  worth revisiting is pasted straight back rather than re-found by eye.

See [`src/debugview.rs`](../src/debugview.rs) and [`src/pregen.rs`](../src/pregen.rs).
