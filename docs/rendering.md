# Rendering

Built on [macroquad](https://macroquad.rs/), with custom GLSL for everything
that matters:

- **Dynamic shadows** - the world is rendered from the sun into a 4096x4096 map
  (depth packed into two colour channels, since there is no depth texture to
  sample), filtered with 25-tap PCF. The lookup is normal-offset rather than
  depth-biased, which is what lets the bias stay small enough to keep contact
  shadows attached to the things casting them.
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
- **Terrain LOD** - two independently-cached rings, not one mesh that
  changes resolution: a fine near ring (`ChunkSpec::LOD0`, full tessellation
  and scenery) for what you are actually driving on, and a coarse far ring
  (`ChunkSpec::LOD1`, terrain only, no scenery) that reaches far past it for
  "ultra long distance visibility." The two never draw overlapping ground on
  purpose - the far ring skips any tile the near ring's own radius already
  fully covers - but a tile straddling that boundary is still built and
  drawn in full, so the two levels' independently-interpolated surfaces can
  still meet in a thin band. A per-vertex height bias pushes the far ring's
  surface down to settle that tie in the near ring's favour: flat on level
  ground (a couple of metres, comfortably past ordinary depth-buffer
  jitter), scaled up sharply by local steepness on mountains, where the far
  ring's much coarser 16 m lattice can otherwise sit metres above the true
  heightfield and poke through the near ring's finer one. The far ring's
  view distance and that height bias are all tunable from the `F2` panel
  (`far_view_radius`, `far_height_bias`, `far_height_bias_steep`) - dragging
  the radius clears and rebuilds the far ring, the same one-time pause a
  seed change causes. Because that radius can reach thousands of tiles, the
  far ring is frustum-culled at draw time (a coarse horizontal cone test
  around the camera's facing, not a true multi-plane frustum) rather than
  drawn unconditionally the way the near ring's much smaller radius still
  is. On top of the height bias, `chunks::geomorph_seam` blends near-ring
  vertices within a thin band of the near ring's own outer edge towards the
  far ring's actual rendered height at that point, so a straight run
  towards the boundary sees a smooth ramp rather than the near ring's own
  edge snapping straight to the (biased-down) far ring the instant a tile
  streams out. Spread across several frames rather than done all at once -
  recomputing every candidate vertex's height every frame measured as a
  real hitch - so the blend itself lags the streaming centre by a handful
  of frames, imperceptible against how slowly the boundary actually moves
  while driving.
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
  glint follow the tunable sun like everything else.
- **Post** - the scene renders 1.5x oversampled with 4x MSAA, then goes through
  a bright pass, a separable Gaussian bloom, ACES tone mapping, saturation
  recovery, a speed-driven radial blur and a vignette.

Terrain is that same layered function everywhere - analytic base, baked
residual, ridge term (see [World generation](world-generation.md)) - never a
stored heightmap. The physics samples exactly what the renderer tessellates, so
what you drive on is exactly what you see.
