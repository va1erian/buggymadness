# Rendering

Built on [macroquad](https://macroquad.rs/), with custom GLSL for everything
that matters:

- **Dynamic shadows** - the world is rendered from the sun into a 4096x4096 map
  (depth packed into two colour channels, since there is no depth texture to
  sample), filtered with a widely spaced 9-tap PCF. The lookup is normal-offset rather than
  depth-biased, which is what lets the bias stay small enough to keep contact
  shadows attached to the things casting them. The volume's half-width around
  the shadow focus (just ahead of the buggy) is tunable from the `F2` panel
  (`shadow_distance`) - the texture resolution is fixed, so a wider distance
  spreads the same texel budget over more ground rather than growing the
  texture, coarsening shadow edges the further out this is pushed.
- **Terrain shadows** - baked, not mapped. Each chunk marches the full
  heightfield (analytic base, residual, ridge term alike) towards the sun on a
  coarse world-aligned lattice and interpolates the result across its
  vertices, so long slope shadows have no resolution and therefore no
  aliasing, at no per-frame cost. The same pass bakes sky occlusion to keep
  ambient light out of the creases. Static scenery - the rocks and shrubs
  scattered over each chunk - gets the same two terms sampled directly at its
  own vertices, per vertex against that vertex's height rather than once at
  the object's base, so a boulder standing in a ridge's shadow reads as shaded
  from any distance instead of glowing against the dark slope behind it. The
  shadow map is left to the moving objects it is actually good at - the buggy,
  the CPU-driven fleet, the flags and the beacon all stay fully open to the
  sky in this bake, since they are lit by the shadow map every frame instead.
- **Lighting** - per pixel, with hemisphere ambient, Blinn-Phong highlights, and
  sun-tinted aerial perspective.
- **Surface detail** - baked procedural textures, after the approach of the
  [miniscent](https://github.com/va1erian/miniscent) texture generator:
  each texture is a plain-text recipe
  ([`assets/textures/ground.recipe`](../assets/textures/ground.recipe),
  [`rock.recipe`](../assets/textures/rock.recipe),
  [`cave.recipe`](../assets/textures/cave.recipe)) that stacks tiling
  operators (gradient fBm, ridged and stretched noise, Worley F1, cell edges
  and per-cell shade, warps, remaps and merges), interpreted by
  [`src/texgen/recipe.rs`](../src/texgen/recipe.rs), whose module doc lists
  the language. They bake into two 256x256 RGBA textures at start-up - *ground* (soil grain, grass tufts,
  pebbles, dried-mud cracks) and *rock* (strata, asphalt aggregate, sand
  ripples, stains) - and a 128x128 *cave* one (see "Caves and rock bores"),
  uploaded mipmapped with repeat wrapping. The world shader
  mixes channels per material: grass, bare earth, sand (the dune archetype's
  weight rides in the vertex's material code), rock strata projected from the
  side on steep faces, gravel on network roads, the circuit's asphalt grain
  (lighter) on town streets, and broad stains everywhere so
  no tile reads as a repeat. The bump comes from the same texels (two extra
  taps for the gradient) and fades out close in; the albedo detail, being
  mipmapped, holds to a few hundred metres. `--textures` writes every channel
  out as a PNG; the recipes are built into the executable, but a copy in
  `assets/textures/` under the working directory overrides them, so one can
  be edited and re-exported without a rebuild. There are still no image assets anywhere in the project.
- **The race track** - the circuit's carriageway is its own corridor kind;
  each of its vertices carries its lateral offset and arc length in the texture
  coordinate (its sun visibility moves to the normal's `w`, which also flags
  it) and the road's curvature in the colour. From those the shader paints
  asphalt with a rubbered line, white edge lines, red and white kerbs on
  tight bends, the chequered start line and the grid boxes behind it. On the
  circuit's dirt sectors the vertex alpha carries how much dirt shows there
  (`0..1`, blended over 24 m at each end), and the paint gives way to packed
  earth with two worn ruts and gravel berms at the edges. The
  checkpoint gates, start gantry and lights, grandstand, marker posts, tyre
  walls and billboards are ordinary lit geometry
  ([`src/trackside.rs`](../src/trackside.rs), [`src/render/`](../src/render/)).
- **Towns** - every building and prop is built from a text model
  (`assets/models/`), and each of its surfaces carries a material code in
  its vertex alpha, in twentieths (the model's `material`; see
  `carmodel::interp::MATERIALS`): plaster, brick, dressed stone, concrete,
  roof tiles, flat roofing, timber, corrugated sheet metal, enamel paint,
  canvas, straw, rust, rubber or glass. The world shader, bound for the
  towns with `facade` set (`Renderer::bind_facades`), paints each
  procedurally in the face's own plane (`shaders::facade`): staggered brick
  and stone courses with mortar, cast concrete's shutter seams and tie
  holes, tile courses with shadowed lips, boards, corrugations that catch
  the light crest by crest, chipped paint, striped awnings, straw stalks,
  blooms of rust and rain-streaked render. Nothing on a building or a prop
  is left in flat paint (a test checks). Windows carry their own UV, so the glass gets a
  frame and glazing bars, curtains in some, and a Fresnel reflection of a
  faked environment - sky, cloud, and a dark skyline of hills and roofs
  that cuts across each pane at its own height as the view moves. The fine
  patterns - and the circuit's kerbs, lines and chequers - are averaged
  over each pixel's footprint on the surface (`shaders/filter.rs`, from
  `fwidth` where `GL_OES_standard_derivatives` is there and a depth and
  angle estimate where not), so each settles to its mean tone as it gets
  too small to draw instead of beating into moire: what a mipmap does for
  the baked textures, done by hand for what is computed per fragment.
  Pavements follow the ground in strips across their width and never climb
  a bank: where the ground rises above the road they run into it, so the
  only solid-looking thing beside the street is the ground the buggy
  actually drives on.
- **Scenery** - scattered per biome ([`chunks::scenery`](../src/chunks/)):
  conifers, cacti, dry scrub, grass clumps, reeds, broadleaf trees and
  boulders, each archetype with its own density and mix. Foliage lobes and
  stones are faceted blobs (`MeshBuilder::blob`) rather than boxes.
- **The cars** - each described in plain text, after the texture recipes:
  [`assets/models/buggy.model`](../assets/models/buggy.model), a
  single-seat, rear-engined sand rail, and
  [`assets/models/stratos.model`](../assets/models/stratos.model), a
  mid-engined rally coupe after the Lancia Stratos HF. The language
  ([`src/carmodel/`](../src/carmodel/), whose module doc lists every
  statement) names colours, numbers and points, sets a part, colour and
  gloss, and builds smooth-shaded shapes - tubes, swept and bent paths,
  lathes, bevelled boxes, tapering bars, flat polygons and lofted sections
  with creases - placed by `group`s (move, turn, scale, `mirror`, copies
  spun `around` an axis) and reusable `define`/`use` pieces. Mistakes are
  reported with their line. A model builds its painted panels (tinted per
  car), the rest of the body, a near and a far wheel and the suspension's
  rigid pieces, and names anchors the game reads: the damper tops, the
  transaxle and the exhaust tips the boost flame comes out of. The models
  are built into the executable (deflated by `build.rs`, like the
  texture recipes), and a copy of `assets/models` in the
  working directory overrides them, so `--buggy-tour --car stratos`
  re-shoots an edited model without a rebuild. The rigid parts - about
  twenty thousand vertices for the rail - are built once and uploaded
  once (`BuggyModels`, [`src/render/buggy/`](../src/render/buggy/)), then
  drawn through the retained pipeline at a model matrix per car and per
  wheel; only the suspension and the painted panels are rebuilt each
  frame. The suspension follows each wheel's travel and steer in code, in
  the style the model asks for: a `rail`'s wishbones, tie rods, trailing
  arms and driveshafts, or a `strut`'s damper and lower arm tucked into
  the arch, with a coilover whose spring squeezes with the travel at every
  corner. Wheels past 45 m drop their tread blocks and springs. Each lit
  vertex can also carry a gloss in `normal.w` (`mesh::gloss_flag`, `0` to
  `-0.4`), which scales the specular highlight so tyres are matte next to
  glossy paint. Cars are lacquered: drawn with none of the ground's detail
  texture, a tight sun glint over the broad highlight, the sky mirrored at
  glancing angles, and fill light that falls off from the roof to the
  flanks so one-colour panels read apart (`lacquer` in the world shader,
  switched on by the cars' strong highlight). A model's `livery` line sets
  the player's paint. The car is picked on the car screen, after the track, or
  with `--car`; the fleet races in the same car as the player.
- **Showroom** - the car and time screens (`game::showroom`) draw the car
  through the race's own pipeline: a turntable and a floor fading into the
  haze, built once, set kilometres outside any world (so no street lamp
  reaches it), the cars lacquered as in the race, a shadow pass of their
  own, the sky and exposure at the hour on screen and the headlights at
  night. Nothing of the track's world is drawn; it is generated after the
  last screen, with the hour chosen.
- **HUD font** - the game ships no font file. At startup it looks for Impact,
  then a couple of plain bold sans-serifs, wherever the host OS keeps its
  fonts, and uses whichever loads first; on a machine with none of them it
  falls back to macroquad's built-in bitmap font rather than failing to start.
- **Sky and time of day** - a procedural gradient dome with forward
  scattering, a layered sun disc and corona, and a screen-space lens flare
  drawn over it in the HUD. The light follows a clock (`gfx::daylight`): the
  `F2` panel's `time h` sets the hour, `day minutes` lets it run (0, the
  default, stops it) and `sun heading deg` turns the sun's path round the
  world; `--time 21:30` starts a run at that hour. The sun moves on a real
  path for a mid-latitude late spring, 60 degrees up at noon and setting
  around 19:00. The palette - sky, haze, ambient, sun colour and exposure -
  is blended from five keys by the sun's elevation: midday, a low reddened
  sun, sunset, the blue hour and night. Once the sun is three degrees under
  the horizon a full moon, opposite it, takes over as the light that casts
  shadows and highlights, faint and blue, and the night's higher exposure
  brings it up to a moonlit landscape under a hashed star field. The sun has
  stopped lighting anything by the time it hands over and the moon has not
  started, so the swap cannot be seen. Moving the light invalidates the
  baked terrain shadow lattice, since that is marched towards the light at
  chunk-build time: the world rebakes over the next couple of seconds each
  time it has turned 1.5 degrees (`RELIGHT_COS`), while the shadow map and
  the shading follow it continuously.
- **Lamps** - a lamp is geometry whose `normal.w` (`mesh::light_flag`)
  carries an HDR gain, so its face burns up to 16 times brighter than its
  colour and blooms; one flagged *switched* only lights as the palette's
  `lamps_on` rises at dusk (sun under 5 degrees, full under -2). Street
  lamps and the cars' head and tail lights (the model statement `light`)
  are switched; tunnel lamps, the closures' warning lights and the start
  lights burn whatever the hour, so a tunnel at midday is a dark lining
  between bright lamps. After dark two windows in five glow with warm room
  light (`shaders/facade.rs`). Street and tunnel lamps are listed as they
  are built (`lights::Light`, `Townscape::lights`), and each frame those in
  reach get a soft camera-facing halo (`lights::halos`) - the glow the
  bloom gives on a desktop and the only one a handheld, which has none,
  gets, so there it is drawn half as large again. Every blend keeps the
  target's alpha (`gfx::keep_alpha`): a handheld draws straight to the
  screen, and a translucent halo or dust puff must not make it see-through.
  Unlit dust dims with the light it is seen in (`SkyPalette::unlit`).
- **Lamp light** - every lamp lights the world shader, through a light
  grid (`lightgrid`): forward shading clustered in world space, on the
  ground plane. Around the camera, 160 x 160 cells of 6 m (960 m across)
  each list the lamps whose reach touches them - up to 8, or 4 on a
  handheld (`Tier::grid_slots`), keeping those that light the cell most
  when more crowd in - packed into an RGBA8 texture (`lamp_grid`): two
  texels a lamp, its position against the cell's centre and its height in
  sixteen bits, then its light, reach and whether it is switched. A pixel
  reads only its own cell's list and stops at the first empty slot, so it
  pays for the lamps near it, however many the world holds, and with no
  ranking by distance no lamp pops in or out. Lamp light is inverse
  square, eased to nothing at each lamp's reach, with no shadows. The grid
  is built again round the camera on another thread once it has strayed
  80 m from the centre (`Renderer::place_lamps`), and lamp light fades out
  from 330 to 380 m, inside what the old grid still covers, so the swap
  cannot be seen. No deferred pass: GLES2 has no multiple render targets,
  and a handheld cannot afford the extra passes. Array uniforms are written
  `name[n]` in a retained layout (`gpu::block::split_array`).
- **Headlights** - the cars' headlights move, so they are uniforms
  rather than grid entries (`lights::Beams`, `beam_*`): spot lights with a
  direction and a cone, and a gentler falloff, a lens throwing light far.
  The player's always, and the two rivals nearest it too except on a
  handheld (`Tier::beam_slots`). They come on with the street lamps at
  dusk and in tunnels whatever the hour.
- **Eye adaptation** - the exposure moves towards a target each frame
  (`gfx::exposure_target`, `Renderer::adapt_exposure`), evenly in stops:
  slowly when it opens up into the dark (1.4 s), quickly when it closes
  into the light (0.45 s). Deep in a tunnel (`Structures::tunnel_cover`)
  the target doubles by day, so the bore is seen by its lamps and the
  portal ahead burns white, and halves at night, when the lamps outshine
  the moonlit world. Worked out on the CPU from where the eye is - nothing
  is read back from the GPU, which a handheld could not afford.
- **Terrain LOD** - two independently-cached rings, not one mesh that
  changes resolution: a fine near ring (`ChunkSpec::LOD0`, full tessellation
  and scenery) for what you are actually driving on, and a coarse far ring
  (`ChunkSpec::LOD1`, terrain only, no scenery) that reaches far past it for
  "ultra long distance visibility." Both rings' radii are tunable from the
  `F2` panel (`near_view_radius`, `far_view_radius`) - this is the actual
  near/far transition distance, where fine tessellation gives way to coarse.
  Dragging either clears and rebuilds the affected ring (and, since the far
  ring's own exclusion boundary is defined live against the near ring's
  current reach - see `ChunkSpec::lod1_tuned` - a `near_view_radius` change
  rebuilds both), the same one-time pause a seed change causes. Widening
  `near_view_radius` costs real frame time in a way `far_view_radius`
  mostly does not: a near-ring tile carries full tessellation and scenery,
  far more expensive per tile than the far ring's coarse, scenery-free
  ones - check `--render-bench` after a large change.

  The far ring skips any tile the near ring's own radius already fully
  covers, but its tiles are 512 m across, so one straddling that boundary
  reaches hundreds of metres in under the near ground. Its 16 m lattice
  knows nothing of a road cutting or a town's levelled pads, so there it
  can stand metres off the real surface. So the two rings are cut to fit
  each other per pixel, and only one is ever drawn at a point: the world
  shader discards a far-ring fragment inside the square round the streaming
  centre that the near ring has resident tiles for
  (`ChunkCache::covered_half_extent`), and a near-ring fragment outside it
  (`Renderer::draw_retained_ground`). The cover is measured to the nearest
  tile that has not arrived yet, so a tile still streaming in never leaves a
  hole to the sky - the far ring shows there until it lands - and the line
  between the rings slides with the camera instead of jumping a tile at a
  time.

  That line cannot be seen, because by the time the near ring reaches it,
  it has turned into the far ring. Over a band at its outer edge - the
  last 30% of its reach, 134 m at the default 448 m (`chunks::geomorph_band`)
  - every near-ring ground vertex blends into what the far ring draws at
  that spot: its height, and its colour, normal and baked light too. Each
  near chunk is built with those targets in a second vertex stream
  (`chunks::morph_targets`, `gpu::MorphVertex`): the far ring's own vertices
  under the tile are made the way its mesher makes them and interpolated
  across the same two triangles each of its cells is drawn as, so a vertex
  morphed all the way lies exactly in the far ring's surface, with its
  shading (a test checks the two agree where they share a point). Only the
  weight depends on the camera, and the vertex shader works that out, so
  the meshes never change after they are built. The fine ground's small
  humps and sharp shadows thin out over that band rather than ending at a
  line. The race track's vertices carry data rather than paint in their
  colour, so they follow the far ring's height only.

  The far ring is made to look as much like the near one as its 16 m cells
  allow. Its baked light lattice is 64 m (it was 128 m, which lost a
  ridge's shadow altogether). It carries the near ring's trees on (below),
  and its ground under them takes their colour by how thickly they stand
  (`chunks::impostors::canopy`), so a forest's floor is not bright grass
  from above - and the near ground morphs into that. Past the reach of the
  close-up detail textures the ground shader adds a broad, soft bump about
  the size of the humps the coarse cells cannot hold, out to where they
  would be too small to see. And the height bias that used to sink the far
  ring metres under the near one (`far_height_bias`,
  `far_height_bias_steep`, still on the `F2` panel) is now small: it only
  matters for the moment a near tile is still on its way, and the near
  ring has to sink by it as it morphs. A bridge's deck and a tunnel's road
  do not follow the far ring's height at all - it draws the natural ground
  there - and go with their tile, as their piers and rails do.

  Chunks are built on a pool of worker threads (`ChunkCache::update_streaming`)
  and uploaded once into immutable GPU buffers (`gpu::GpuMesh`), then drawn
  straight through miniquad in one render pass per frame pass. macroquad's
  `draw_mesh` re-copies and re-uploads every vertex on every call and ends
  its render pass after each batch, which on the multisampled scene target
  also meant a full-screen resolve per batch: together they held the game
  under 60 fps. The water grids are uploaded the same way whenever the
  camera crosses a cell, and the meshes rebuilt every frame (gates, dust,
  the moving parts of the buggies) are uploaded at their own size for the
  frame and drawn through the same pipeline (`Renderer::draw_lit_mesh`);
  only the sky dome, the sun flare and the interface still go through
  macroquad. On a handheld that matters more than anything else here: see
  [Measuring performance](performance.md#on-a-handheld-retroid-pocket-duo).

  In the main pass the opaque geometry goes through a variant of the world
  pipeline with no blending and no `discard` (`shaders::world_fragment_solid`),
  near ring first, so the GPU's own hidden-surface removal can throw away
  covered pixels before the terrain shader runs on them. A mesh qualifies
  if none of its triangles can come out see-through (`gpu::solid`); the
  rest follow through the blending pipeline. The far ring, which needs its
  `discard`, is drawn after the near one with a strict depth test, so a
  tie still goes to the near ring as it did when that was drawn over it.
  The sky dome is drawn on the far plane after all of that, and only
  shaded where nothing covers it.

  Both rings can reach into the hundreds of resident tiles, so both are
  frustum-culled at draw time (a coarse horizontal cone test around the
  camera's facing, not a true multi-plane frustum) rather than drawn
  unconditionally.

  Decoration density (trees, rocks, shrubs) has its own, separate cutoff -
  `scenery_view_radius`, in metres rather than tiles, and independent of
  `near_view_radius` - so terrain can stay fully tessellated well past
  where decorations stop scattering. Unlike the radii above, changing it
  does not force a rebuild: a continuous background scan (a handful of
  resident tiles re-checked per frame) upgrades or downgrades each tile's
  baked scenery as the streaming centre moves relative to the cutoff, so
  driving towards a tile that was built without scenery still grows trees
  on it once close enough, without needing a full near-ring rebuild.

  Scenery never pops in or out, though it is baked a whole tile at a time:
  each prop shrinks into its own foot over the last fifth of its range
  (`chunks::scenery_fade`), and is gone before its tile can be rebuilt bare
  or leave the ring. Every scenery vertex carries where it sits from its
  prop's foot in the same second vertex stream the ground morphs by, and
  the vertex shader scales the prop down by its foot's distance from the
  streaming centre. The foot rides the ground's own morph, so a tree in
  the band does not float. Rocks, shrubs and grass reach no further than
  the near ring does, whatever the slider says.

  Trees go on much further - `far_tree_radius`, 2.2 km - because the far
  ring carries them: each far tile within that distance has a stand-in for
  every tree the scatter would stand on the 64 near tiles it covers
  (`chunks::impostors`). The same rolls are run again, so a stand-in is
  where its tree is, as tall and the same green: a three-sided cone for a
  conifer, a cone on a thin trunk for a broadleaf, lit by the far ground's
  baked light at its foot. The near ring keeps its trees in every tile
  while this is on, out to its corners, so where the rings are cut to fit
  each other a tree ends and its stand-in begins, and a forest runs through
  the line. Both shrink away at the end of the tree range instead, a few
  hundred metres short of it (`chunks::tree_fade`). A setting too short
  for them still to stand past the near ring counts as off
  (`Tuning::tree_radius`; under about 900 m at the default near distance),
  and trees stop with the rest of the scenery; a handheld has it off.
- **Fog** - distance fog range is tunable from the panel too, clamped to stay
  inside the far ring's own live streaming radius (`far_view_radius`) so a
  tile arriving at the edge of the world is already hidden in haze rather
  than popping into view.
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
  glint follow the tunable sun like everything else. The reflection pass -
  the world drawn a second time - is culled to the view cone, and skipped
  outright when no water lies within 1.2 km of the camera (sampled coarsely,
  cached per 64 m camera cell).

  This mesh is itself only the *near* LOD: it is a fixed-size grid that
  follows the camera (`gfx::WATER_EXTENT`, 620 m across), so a distant lake's
  far shore runs off the edge of it long before fog would hide it. Past it, a
  *far sheet* carries the water on to the fog line
  (`gfx::meshes::far_water_sheet`): a flat grid of 96 m cells round the
  camera, drawn with the same water shader - Fresnel, the planar reflection
  and the sun glint - so a lake a few kilometres off still mirrors the
  hills behind it rather than reading as a blue floor. The near grid is cut
  out of it in the shader, and the swell dies away over the outer part of
  the near grid so the two meet without a step. Its seabed is sampled once
  per cell vertex on a world-aligned lattice and cached, so moving a cell
  only samples the new edge; the sheet is discarded wherever that seabed is
  above the water, so it does not flood the far ring's beaches (lowered a
  little by its seam bias). The reflection pass draws the far terrain ring
  as well, for those distant shores to have something to reflect; when the
  pass is skipped for want of water nearby, the far sheet reflects the sky.

  Under all of it, `Terrain::surface_color` still tints any vertex below
  the water - a lake's or a river's - towards the same shallow/deep palette,
  ramping in over the first 1.5 m of depth, so the shore reads as a wet edge
  from any distance.

  **Rivers** (`gfx::rivers`, `shaders::river_fragment`) cannot use the lake's
  planar reflection, which only holds at the lake's level: they reflect the
  sky by Fresnel and move instead. Each river is a static strip baked once
  per world at its water's height, eight vertices across, reaching 1.5 m past
  its banks (the shader discards wherever the bed, baked into each vertex,
  comes up through the water), batched by 512 m tile and culled to the fog
  and the camera's half-space. Every vertex carries the *travel time* of the
  water to it from the source, its offset across the river, its speed and how
  steeply it falls. The ripples are sampled at travel time minus the clock,
  so they move exactly as fast as the water wherever it is - streaks down a
  fast run, bunched up in a pool - where scrolling by `time * speed` would
  shear the pattern further every second wherever the speed changed. White
  water streaks downstream where the river runs fast or falls, and laps at
  its banks; the strip fades out where a river meets a lake or the river it
  joins, whose own surface carries on.

  A cave's **underground pool** (`gfx::pools`) is drawn by the same shader,
  batched in with the river tiles: a grid over its basin at the water's
  level, with the basin's floor baked into each vertex as a river's bed is.
  Its vertices set `normal.y` (zero on a river) as an underground flag: the
  shader then reflects no sky, takes no sun glint and almost no foam, runs
  its ripples on a clock about a tenth as fast, darkens the water's body and
  draws it near opaque - a still black pool, not a mirror of a sky nobody
  can see.
- **Depth** - the scene target's depth buffer is 24-bit on desktop
  (`gfx::targets::deepen_scene_depth`). macroquad makes a 16-bit one, which
  between a 1 m near plane and a far plane kilometres out resolves only
  about 4 m at 500 m and 60 m at 2 km: the lit and unlit sides of a distant
  tree or ridge landed on the same depth and swapped as the camera moved,
  which read as shadows crawling over everything far away. macroquad offers
  no choice of format, so the multisampled depth renderbuffer's storage is
  redone right after the target is made. A handheld (no multisampling, so a
  different kind of attachment) still has 16 bits, at its shorter distances;
  so does the reflection buffer.
- **Post** - the scene renders with 4x MSAA (it used to be 1.5x oversampled
  as well; with mipmapped detail textures only edges needed antialiasing, and
  MSAA covers those), then goes through
  a bright pass, a separable Gaussian bloom, ACES tone mapping, saturation
  recovery, a speed-driven radial blur and a vignette.

Terrain is that same layered function everywhere - analytic base, baked
residual, ridge term (see [World generation](world-generation.md)) - never a
stored heightmap. The physics samples exactly what the renderer tessellates, so
what you drive on is exactly what you see.

## Caves and rock bores

A rock bore or a cave ([`src/civil/cave/`](../src/civil/cave/)) is meshed
from its density field (see [World generation](world-generation.md)) by
**surface nets** on a grid that follows the tunnel - 3 m along, 2.5 m across
and up, mapped through the tunnel's own sections, so a curving bore needs no
world-aligned box round it. Each cell the surface crosses gets one vertex
(the mean of its edge crossings) with the field's gradient as a smooth
normal, and each crossed grid edge one quad, turned to face the open. It is
emitted in slabs of ten cells along, so a long cave never outgrows a mesh's
`u16` indices, and batched with the other civil works (`townscape::Batcher`),
so it is culled and drawn with them: a cave on seeds 1-24 is 7-10k
triangles with its fittings, in one mesh (one draw call); `--structure-stats`
prints each one's count. `VSYNC=0 PERF_LOG=1` standing in a middle chamber
(seed 16's, before staged generation changed every seed's world): draw
1.32 ms against 1.09 ms for
the build before caves at the same spot (inside the hill then), about 400
against 475 fps; `--render-bench` on seeds 1000 and 16, whose stops see no
cave, is unchanged (2.1-2.3 ms either build, alternated twice).

There are no dynamic lights, so the light is baked. Lamp posts, floodlights
and crystal clusters (glowing boxes) each count as a light; every vertex of
the rock sums their colour over `1 + (d / reach)^2`, compresses the total
(`1 - e^-x`, so a wall a dozen crystals reach is lit, not blown out) and
carries it as a part-emissive colour: `normal.w` between 0 and 1 is how much
of a vertex's own colour the world shader mixes over its lit one, the same
flag a fully emissive lamp sets to 1. Its baked sky is 0.08 inside and 0.4 in
the lined stubs (the lining's own), and its sun 0, so no daylight reaches in;
the road through it keeps the tunnel's shade by arc length as before.

The rock - walls, floor, pillars - is textured with miniscent's own rock
material, the one its voxel caves are carved in (`assets/textures/rock.mst`
there), ported to a recipe here as
[`cave.recipe`](../assets/textures/cave.recipe): two scales of noise and
ridges through them make a height, which its colour follows (miniscent's
`0.3..0.65` grey ramp, warmed). miniscent lights it through a normal map;
the light baked in a cave has no direction, so the recipe bakes relief
instead: the broad lumps (three octaves, not the ridges' creases or the
finest octaves, which lit only hatched it like fur) lit from above, by
`warp`ing two texels up. Surface nets have no UVs, so `shaders::cave`
projects the texture along the three world axes (4.5 m a tile) and blends
them by the normal, sharpened - in world space, so slabs meet with no seam.
Up a wall, the texture's `v` is world up, so the relief there reads as lit
from above; floors and roofs take the height's shading alone. Its factor,
about 1 on average, multiplies both the rock's colour and the lamp light
baked into it (otherwise the emissive mix would show the flat vertex colour
wherever a lamp reaches). The rock asks for it with a baked sun visibility
of -1, which the shader reads back as 0. Three taps per rock pixel: standing
in seed 19's middle chamber, `VSYNC=0 PERF_LOG=1`, five pairs alternated,
the median frame was 2.21 ms before and 2.27 ms after, inside the 1.9-2.4 ms
the runs spread over (one run with it hit 2.9 ms).

## The second screen's course map

On a handheld with a second display the bottom screen shows a flat, north-up
map of the whole circuit, Mario Kart DS style. There is no GPU work for it: a
live 3D top-down pass cost a ~40 ms hitch every few frames on the Duo (the
readback waits for the GPU), so it was dropped. Instead, once per race
(`Game::draw_second_screen` builds it on the first frame the race is on),
`second_screen/basemap.rs` paints a 320x240 image on the CPU: terrain height
sampled per pixel and tinted (water blue by depth, green to tan to snow by
height, lit from the north-west), the road network, a dot per building, and
the lap as a yellow ribbon. Every frame after that `CourseMap::compose` copies
that image and lays the target, rival and player markers over it - and reports
whether any marker moved to another pixel. Only then, and at most 20 times a
second, the pixels are copied to the other display's `ANativeWindow`. Nothing is
drawn when there is no second display. `SKY_PREVIEW=1` insets the map on a
desktop window to look at it.

## Shader compatibility

GLSL ES treats `packed` as a reserved word, and some drivers enforce it. A
helper once named a parameter that, the world and shadow-depth materials
failed to compile on those drivers, and the game silently fell back to
macroquad's flat, unlit default - which looks like a smeared, untextured world
rather than an error. If the world ever looks unlit, check the console for
`shader '...' failed to compile` first - on Android that is `adb logcat -s SAPP`
(compile errors go through miniquad's logger, since `eprintln!` never reaches
logcat). The track vertex code had it again in the world vertex shader, which
failed only on the Retroid Duo's driver.
