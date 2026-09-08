# World generation

The world comes from three layers, composed wherever anything samples height:
an analytic heightfield (three octaves of domain-warped noise - basins, hills,
chatter - unchanged since the first version), a baked residual field written
once at load by a pre-generation pass, and a ridge term read from that same
pass's other output. `Terrain::height` adds them together, so the physics and
the renderer always see one number regardless of how it was arrived at.

The residual field ([`src/world/`](../src/world)) is a coarse 4 m grid covering
a roughly 4 km square centred on the seed's origin, fading back to pure
analytic terrain over the last few hundred metres before its edge - the world
stays infinite outside it, just uninhabited. Two passes write into it at load:

- **Erosion and hydrology**
  ([`src/world/erosion.rs`](../src/world/erosion.rs)) - droplet hydraulic
  erosion (350,000 droplets, each stepping downhill and eroding or depositing
  by how much sediment it can carry) carves the height residual; a few sweeps
  of thermal relaxation cap slope at a repose angle so the eroded terrain stays
  climbable; priority-flood fills spurious pits before D8 flow accumulation
  routes drainage to the grid's edge, and any cell whose upstream area clears a
  threshold gets a smooth channel carved into it. Rivers stay dry on purpose -
  the water system is a single global plane with a planar reflection, with
  nowhere for a river at varying altitude to live - reading instead as gravel
  washes, which are their own kind of route.
- **Biome provinces** ([`src/world/biomes.rs`](../src/world/biomes.rs)) -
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
is what the test suite checks that against. Together they run in well under a
second on a modern machine, comfortably inside the sub-2-second budget
`--pregen-bench` reports against. Press `F4` in-game to see the raw fields
directly, coloured by whichever layer `Tab` selects.

A sparse 0.5 m overlay sits alongside the coarse grid, ready for a future road
or building-pad stamp to override the ground under it outright; nothing writes
to it yet.

## Road network

**Route finding** ([`src/world/roads.rs`](../src/world/roads.rs)) runs as its
own step *after* `Terrain::new` finishes, not as a third pass wired into it -
nothing consumes its output yet, so nothing should pay to build one on every
boot. It picks candidate sites by scanning a dedicated 16 m routing grid for
three terrain features - saddles between the surrounding high ground
(passes), crossings over a channel the hydrology pass considers a real river
(fords, shallow and gentle enough to cross without a bridge), and flat ground
sitting below its own neighbourhood (valley floors) - then keeps a
well-spaced, capped subset of them, filled round-robin across the three kinds
so a seed with abundant valley floors and rare fords doesn't fill the cap
before ever reaching one.

An A* solver joins sites together, minimising length plus a grade-squared
penalty, an approximate cut/fill cost from the height change itself, a flat
penalty for touching water, and a bias against routing through wetland. Two
profiles - a graded road that reshapes the ground to stay gentle, and a track
that just follows what's there - share this exact cost function with
different weights; either one's own maximum grade rules out a step from the
search outright, which is what makes "no route climbs a face the buggy
cannot" true by construction rather than merely discouraged. The raw
grid-staircase path A* returns is simplified with Douglas-Peucker before
being kept.

Topology comes before geometry: candidate edges are the union of the
sites' Gabriel graph (Gabriel 1969 - an edge survives only if no third site
sits inside the circle it spans) and each site's nearest few neighbours,
scored by running A* on each candidate and built into a minimum spanning
tree with Kruskal's algorithm. A handful of the Gabriel edges the tree didn't
use are added back wherever both endpoints are already connected, closing
loops so the network circulates rather than radiating from one hub.

This pass produces routes and their approximate costs only - it never writes
to `WorldField::overlay` or bakes anything into a mesh. Turning a route into
an overlay stamp and drivable geometry is a later issue's job.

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

- `F4` opens an orthographic top-down field inspector over the whole generated
  arena, coloured by whichever layer is selected; `Tab` cycles layers. It
  bypasses the normal lighting and post-processing chain entirely, since there
  is nothing to light - just raw field data.
- `--inspect` prints pregeneration timing, the field's content hash, and each
  layer's resolution and extent, alongside the usual course layout, without
  opening a window.
- `--pregen-bench` times each pregeneration phase and prints a per-phase and
  total report, for profiling a generation pass without opening a window,
  including the road network as its own timed phase.
- `--road-stats` builds the road network for both cost profiles and prints
  each one's site counts (by kind), edge count, total simplified length and
  average edge cost, without opening a window or needing a mesh to exist.

See [`src/debugview.rs`](../src/debugview.rs) and [`src/pregen.rs`](../src/pregen.rs).
