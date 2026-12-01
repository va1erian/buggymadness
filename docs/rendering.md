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
  [`rock.recipe`](../assets/textures/rock.recipe)) that stacks tiling
  operators (gradient fBm, ridged and stretched noise, Worley F1, cell edges
  and per-cell shade, warps, remaps and merges), interpreted by
  [`src/texgen/recipe.rs`](../src/texgen/recipe.rs), whose module doc lists
  the language. They bake into two 256x256 RGBA textures at start-up - *ground* (soil grain, grass tufts,
  pebbles, dried-mud cracks) and *rock* (strata, asphalt aggregate, sand
  ripples, stains) - uploaded mipmapped with repeat wrapping. The world shader
  mixes channels per material: grass, bare earth, sand (the dune archetype's
  weight rides in the vertex's material code), rock strata projected from the
  side on steep faces, gravel on network roads, and broad stains everywhere so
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
  patterns fade to their average with distance before they could shimmer.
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
  glossy paint. The car is picked on the options screen (CAR) or with
  `--car`; the fleet races in the same car as the player.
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
  can stand metres above the real surface - drawn over the road, while the
  buggy, which drives on the real surface, went straight through it. So the
  far ring is cut away per pixel wherever the near ring has ground: the
  world shader discards a far-ring fragment inside the square round the
  streaming centre that the near ring has resident, gap-free tiles for
  (`ChunkCache::covered_half_extent`, out to the geomorph band's end -
  `Renderer::draw_retained_ground`). Only one level is ever drawn at a
  point, and it is the fine one wherever there is one. The cover is counted
  in whole rings of tiles out from the centre and stops at the first
  missing one, so a tile still streaming in never leaves a hole to the sky:
  the far ring shows through there until it arrives.

  Outside that square the two levels still meet in a thin band. A
  per-vertex height bias (also tunable: `far_height_bias`,
  `far_height_bias_steep`) pushes the far ring's surface down to settle
  that tie in the near ring's favour: flat on level ground, scaled up
  sharply by local steepness on mountains, where the far ring's much
  coarser 16 m lattice can otherwise sit metres above the true heightfield
  and poke through the near ring's finer one. On top of that,
  near-ring vertices within a thin band of the near ring's own outer edge
  blend towards the far ring's rendered height there, so a straight run
  towards the boundary sees a smooth ramp rather than a pop the instant a
  tile streams out. Each near-ring vertex is built with its delta to the
  far surface (`chunks::morph_deltas`, a second vertex stream), and the
  vertex shader applies it by how deep into the band the vertex lies
  relative to the camera. Only the weight depends on the camera, so the
  meshes themselves never change after they are built.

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
  `WATER_LEVEL` towards the same shallow/deep palette, ramping in over the
  first 1.5 m of depth, so the shore reads as a wet edge from any distance.
- **Post** - the scene renders with 4x MSAA (it used to be 1.5x oversampled
  as well; with mipmapped detail textures only edges needed antialiasing, and
  MSAA covers those), then goes through
  a bright pass, a separable Gaussian bloom, ACES tone mapping, saturation
  recovery, a speed-driven radial blur and a vignette.

Terrain is that same layered function everywhere - analytic base, baked
residual, ridge term (see [World generation](world-generation.md)) - never a
stored heightmap. The physics samples exactly what the renderer tessellates, so
what you drive on is exactly what you see.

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
