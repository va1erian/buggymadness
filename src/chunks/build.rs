//! Tessellating one chunk into a lit, indexed mesh, plus road-smoothed normals.

use super::*;

/// Whether tile `id` is close enough to `centre` for scenery to be worth
/// scattering on it at all - `false` outright when `spec.scenery` itself is
/// `false` (LOD1), so callers checking this do not also need to check that
/// separately. Euclidean, not the square/Chebyshev metric `ChunkSpec`'s own
/// exclusion tests use: streaming radii are about which *tiles* exist at
/// all, a structural, grid-shaped question, while this is "how far can you
/// actually see a tree," which reads as a circle, not a square, the same way
/// fog and the shadow volume are both plain distances rather than squares.
pub(super) fn scenery_here(spec: ChunkSpec, (cx, cz): ChunkId, centre: Vec3) -> bool {
    if !spec.scenery {
        return false;
    }
    let tile_centre_x = (cx as f32 + 0.5) * spec.tile_size;
    let tile_centre_z = (cz as f32 + 0.5) * spec.tile_size;
    let dx = tile_centre_x - centre.x;
    let dz = tile_centre_z - centre.z;
    (dx * dx + dz * dz).sqrt() <= spec.scenery_radius
}

/// Tessellates one chunk of the heightfield into a lit, indexed mesh, at the
/// tile size and tessellation `spec` describes. `centre` only matters when
/// `spec.scenery` is set - see [`scenery_here`] - and is otherwise ignored.
/// Finite-difference epsilon [`road_smoothed_normal`] probes the analytic
/// heightfield at - wide enough to average out the terrain's own fine
/// "chatter" grain rather than resolve it, unlike
/// [`crate::terrain::Terrain::normal`]'s own small, fixed epsilon (tuned to
/// resolve exactly that grain for open ground). Roughly one grid cell
/// (`CHUNK_SIZE / CHUNK_CELLS`, ~1.6 m): a real graded road is levelled at
/// about that scale, not smoother, so this does not iron out genuine
/// medium-scale terrain shape (a hillside the road climbs, a saddle it
/// threads) - only the same short-wavelength roughness a road grader would
/// have already flattened.
pub(super) const ROAD_NORMAL_EPS: f32 = 1.6;

/// The shading normal a road-corridor vertex gets instead of
/// [`crate::terrain::Terrain::normal`]'s own chatter-sensitive one - a
/// finite difference at [`ROAD_NORMAL_EPS`] instead of that function's own
/// small, fixed one.
///
/// # Why this exists
///
/// `subdivide_corridor_cell` packs several independent normal samples into
/// the same ~1.6 m cell a plain grid vertex alone used to cover; each one is
/// still a finite-difference probe of the exact same analytic heightfield
/// dune ripples, rock strata and every other short-wavelength shape term
/// live in, at the exact same small epsilon `Terrain::normal` always uses.
/// Spread across one large, two-triangle cell, that chatter reads as the
/// same fine grain the terrain shader already relies on for open ground
/// (see `shaders.rs`'s `NOISE` and `surface_noise`); packed into many small
/// subdivided triangles instead, the same absolute variation is
/// interpolated over a much shorter distance, so adjacent triangles can
/// disagree sharply enough to catch a specular highlight independently -
/// confirmed by screenshot (`--road-shot`) as a field of glinting facets
/// across the road surface, not present on the same terrain immediately
/// beside it. Averaging *every* corridor vertex's normal at a wider,
/// road-appropriate scale - the grid's own un-subdivided corners included,
/// not just the interior points subdivision adds - is what actually fixes
/// it: a first attempt that only smoothed the *new interior* vertices
/// (either by resampling them at this wider epsilon, or by averaging their
/// immediate parents) left the glinting exactly as visible, because most
/// subdivided triangles still carry at least one of the cell's four
/// *un-smoothed* corners, shared with every neighbouring cell whether or not
/// it is itself subdivided. This function is called for every corridor
/// vertex regardless of subdivision depth, so the corners themselves are
/// covered too - see `build_chunk`'s own `vertex_at` closure, the sole
/// caller, which every subdivided interior point also runs through via the
/// same closure.
///
/// This changes *shading* only. A corridor vertex's *position* still comes
/// from the true height field at its own exact point - full-resolution
/// curvature, which is the entire point of `subdivide_corridor_cell` - only
/// the normal that drives specular and diffuse lighting is pulled back to a
/// coarser, road-appropriate scale. A real graded road being levelled and
/// compacted relative to the rough natural ground either side of it is what
/// makes that the physically apt choice, not merely the convenient one.
pub(super) fn road_smoothed_normal(terrain: &Terrain, x: f32, z: f32) -> Vec3 {
    let dx = terrain.height(x + ROAD_NORMAL_EPS, z) - terrain.height(x - ROAD_NORMAL_EPS, z);
    let dz = terrain.height(x, z + ROAD_NORMAL_EPS) - terrain.height(x, z - ROAD_NORMAL_EPS);
    Vec3::new(-dx, 2.0 * ROAD_NORMAL_EPS, -dz).normalize()
}

/// A road-corridor vertex's actual shading normal - the #75 fix:
/// [`road_smoothed_normal`] and [`Terrain::normal`] blended by the
/// overlay's own continuous `weight`, the same quantity
/// [`crate::terrain::Terrain::height`] already blends the *height* by
/// (`Overlay::sample`'s bilinear read, not `Overlay::get`'s
/// snap-to-nearest-cell one), so this stays exactly continuous with
/// `natural` in the limit `weight -> 0` and exactly `smoothed` at
/// `weight = 1`, with no point along the embankment's own fade ever having
/// to jump between the two.
pub(super) fn blend_road_normal(smoothed: Vec3, natural: Vec3, weight: f32) -> Vec3 {
    (smoothed * weight + natural * (1.0 - weight)).normalize()
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn build_chunk(
    terrain: &Terrain,
    spec: ChunkSpec,
    id: ChunkId,
    sun: Vec3,
    centre: Vec3,
) -> Mesh {
    build_chunk_counted(terrain, spec, id, sun, centre).0
}

/// [`build_chunk`], also returning how many of the mesh's vertices are
/// ground - grid and road - rather than skirt or scenery appended after.
pub(super) fn build_chunk_counted(
    terrain: &Terrain,
    spec: ChunkSpec,
    (cx, cz): ChunkId,
    sun: Vec3,
    centre: Vec3,
) -> (Mesh, usize) {
    let origin_x = cx as f32 * spec.tile_size;
    let origin_z = cz as f32 * spec.tile_size;
    let cell = spec.tile_size / spec.cells as f32;
    let stride = spec.cells + 1;

    let sky = Lattice::build(spec, origin_x, origin_z, |x, z| terrain.sky_openness(x, z));
    let sun_lattice = Lattice::build(spec, origin_x, origin_z, |x, z| {
        terrain.sun_visibility(x, z, sun)
    });

    // Builds one vertex at a fractional `(column, row)` grid position - `f32`
    // rather than `usize` so [`subdivide_corridor_cell`] can also call this
    // at a cell's interior centroid points, which fall between grid lines.
    // `Lattice::sample` already interpolates continuously, so a fractional
    // lattice coordinate is exactly as valid an input as an integer one.
    let lattice = 1.0 / spec.lightmap_step as f32;
    // The outskirts' fields, lawns and car parks reaching into this tile.
    let painter = terrain.painter(
        Vec2::new(origin_x, origin_z),
        Vec2::new(origin_x + spec.tile_size, origin_z + spec.tile_size),
        cell,
    );
    // `forced_road` lets a caller that already knows a point sits inside a
    // stamped corridor (a subdivided cell's own interior points - see
    // `subdivide_corridor_cell`) skip this closure's own `overlay.get`
    // lookup and supply the `(surface, weight)` it already resolved for the
    // whole cell, rather than re-querying the overlay at this exact
    // sub-metre position. That distinction matters here specifically
    // because it does *not* for the ordinary grid loop below (`None`
    // throughout): the fine overlay is itself a sparse ~0.5 m grid (see
    // `world::overlay::Overlay::key`'s rounding), stamped along the road's
    // own local direction rather than aligned to world axes, so its
    // footprint in world space is a slightly irregular tiling rather than a
    // perfectly filled band. A query 1.6 m from its neighbour (the ordinary
    // grid's own spacing) is in little danger of straddling one of that
    // tiling's rare gaps, but several independent queries packed into the
    // same sub-2 m cell (subdivision's own point) can - and did: an earlier
    // version queried every subdivided vertex independently and produced
    // exactly this, a handful of vertices per corridor cell silently missing
    // the stamp and falling back to natural ground colour *and* the natural
    // ground's own un-smoothed normal, scattered among their neighbours that
    // did not miss - confirmed by screenshot (`--road-shot`) as the same
    // field of glinting facets `road_smoothed_normal` alone did not fix,
    // because the normal was never actually the only thing disagreeing
    // between adjacent vertices. Every point strictly inside a cell already
    // classified as a corridor cell is unambiguously part of that road
    // regardless of exactly where the 0.5 m overlay grid happens to have a
    // stamp, so it should never re-litigate that classification vertex by
    // vertex.
    let mut vertex_at = |column: f32, row: f32, forced_road: Option<(u8, f32)>| -> Vertex {
        let x = origin_x + column * cell;
        let z = origin_z + row * cell;
        let height = terrain.height(x, z);
        let normal = terrain.normal(x, z);
        let sky_term = sky.sample(column * lattice, row * lattice);
        let sun_term = sun_lattice.sample(column * lattice, row * lattice);

        // Albedo only - the shader lights it. A faint chequer on an 8 m
        // grid gives the eye something to track at speed without reading as
        // a pattern when you are standing still.
        let grid = ((x / 8.0).floor() + (z / 8.0).floor()) as i32 & 1;
        let tint = if grid == 0 { 1.0 } else { 0.96 };
        let patch = terrain.patchiness(x, z);
        let mut albedo = terrain.surface_color(x, z, height, 1.0 - normal.y, patch) * tint;
        // Nothing is painted under water: a lot's claim only samples the
        // ground every few metres, and may straddle a pond.
        if !painter.is_empty() && height >= WATER_LEVEL {
            albedo = painter.paint(Vec2::new(x, z), albedo);
        }
        // Off the road the material code carries how sandy the ground is
        // (the dune archetype's weight), for the shader's wind ripples: see
        // `road_geometry::ground_material`.
        let sand = terrain
            .field()
            .biome()
            .sample_archetype_weight(biomes::DUNE as u8, x, z)
            .unwrap_or(0.0);
        let mut material = road_geometry::ground_material(sand);
        // A road corridor's stamp overrides the ground's own colour the
        // same way it already overrides height - see
        // `world::road_geometry::albedo_tint`. Checked directly against
        // the overlay rather than through `Terrain::surface_class`
        // (which doesn't exist): a second `overlay.get` here duplicates
        // the one `terrain.height` above already did internally, but
        // it's an O(log n) BTreeMap lookup against, at most, a few
        // hundred thousand stamped cells - not the per-vertex cost this
        // loop actually has to watch (see `Lattice`'s own budget notes
        // for what *does* matter here).
        // Bilinearly sampled (`Overlay::sample`), not `Overlay::get`'s
        // snap-to-nearest-cell lookup - see `road_smoothed_normal`'s own
        // doc comment (the "dark jagged shard" investigation, #75) for why
        // reading a continuous weight here matters, not just for height.
        let road = forced_road.or_else(|| {
            let sample = terrain.field().overlay().sample(x, z);
            (sample.weight > 0.0).then_some((sample.surface, sample.weight))
        });
        let mut shading_normal = normal;
        if let Some((surface, weight)) = road {
            if let Some(road_tint) = road_geometry::albedo_tint(surface) {
                // The worked earth of the embankment gives way to the
                // ground's own cover towards its outer edge, so the verge
                // does not end in a hard band of bare earth.
                let worked = smoothstep(0.25, 0.9, weight);
                albedo = albedo.lerp(road_tint, worked);
            }
            // Packed into the vertex's own alpha channel for
            // `world_fragment` to unpack - see
            // `road_geometry::material_code`'s doc comment for why that
            // channel is free on a lit vertex like this one.
            material = road_geometry::material_code(surface, weight);
            // A real graded road is levelled and compacted, so it should
            // not carry the natural ground's own fine-scale roughness
            // into its shading normal - see `road_smoothed_normal`'s own
            // doc comment for what happens (a field of glinting facets,
            // confirmed by screenshot) when every corridor vertex,
            // subdivided or not, keeps sampling the analytic heightfield
            // at `Terrain::normal`'s small, chatter-sensitive epsilon.
            //
            // Blended by the same `weight` the height itself blends by
            // (see `Terrain::height`), not switched on outright the moment
            // any stamp at all covers this point - see this closure's own
            // `road` binding's doc comment for why a hard switch here was
            // the actual #75 bug: at the embankment's outer edge, where
            // weight is fading smoothly towards zero, a hard switch to
            // `Terrain::normal`'s own chatter-sensitive normal the instant
            // weight touched zero disagreed sharply with this smoothed
            // normal on the still-fully-stamped side, right where the
            // *height* itself stayed perfectly continuous - a
            // shading-only seam that reads as a dark, jagged facet on
            // steep ground, not a real geometry hole.
            let smoothed = road_smoothed_normal(terrain, x, z);
            shading_normal = blend_road_normal(smoothed, normal, weight);
        }

        // The texture coordinate carries the baked lighting: sky openness
        // in u, sun visibility in v. Colour, normal and lighting all
        // still come from the true height - only the position actually
        // dips by `height_bias` (more, on steep ground - see
        // `height_bias_steepness_scale`), so the tile keeps its correct
        // shading and only ever wins or loses a depth tie against
        // whatever it might be overlapping, never reads as shaded wrong.
        let steepness = 1.0 - normal.y.clamp(0.0, 1.0);
        let bias = spec.height_bias + spec.height_bias_steepness_scale * steepness;
        let mut vertex = Vertex::new(
            x,
            height - bias,
            z,
            sky_term,
            sun_term,
            Color::new(albedo.x, albedo.y, albedo.z, material),
        );
        vertex.normal = shading_normal.extend(0.0);
        vertex
    };

    // The natural ground under a stamp - a tunnel's hill, the valley floor
    // under a bridge (`ribbon::Kind::Cover`): `vertex_at` for open ground,
    // reading the ground's own height and normal rather than the overlay's.
    let mut natural_at = |column: f32, row: f32| -> Vertex {
        let x = origin_x + column * cell;
        let z = origin_z + row * cell;
        let height = terrain.natural_height(x, z);
        let normal = terrain.natural_normal(x, z);
        let grid = ((x / 8.0).floor() + (z / 8.0).floor()) as i32 & 1;
        let tint = if grid == 0 { 1.0 } else { 0.96 };
        let patch = terrain.patchiness(x, z);
        let albedo = terrain.surface_color(x, z, height, 1.0 - normal.y, patch) * tint;
        let sand = terrain
            .field()
            .biome()
            .sample_archetype_weight(biomes::DUNE as u8, x, z)
            .unwrap_or(0.0);
        let steepness = 1.0 - normal.y.clamp(0.0, 1.0);
        let bias = spec.height_bias + spec.height_bias_steepness_scale * steepness;
        let mut vertex = Vertex::new(
            x,
            height - bias,
            z,
            sky.sample(column * lattice, row * lattice),
            sun_lattice.sample(column * lattice, row * lattice),
            Color::new(
                albedo.x,
                albedo.y,
                albedo.z,
                road_geometry::ground_material(sand),
            ),
        );
        vertex.normal = normal.extend(0.0);
        vertex
    };

    // The far ring draws no ribbon, so no cover either: its own grid takes
    // the natural ground over a tunnel and under a bridge, rather than the
    // stamped road (an open cutting, a solid dam) from afar.
    let far = !spec.corridor_tessellation;
    let mut vertices = Vec::with_capacity(stride * stride);
    for row in 0..stride {
        for column in 0..stride {
            let (x, z) = (
                origin_x + column as f32 * cell,
                origin_z + row as f32 * cell,
            );
            let natural = far && terrain.structures().footprint(Vec2::new(x, z)).is_some();
            vertices.push(if natural {
                natural_at(column as f32, row as f32)
            } else {
                vertex_at(column as f32, row as f32, None)
            });
        }
    }

    // The road ribbon and the terrain cells it cuts - see `ribbon::corridor`.
    // Skipped for a tile whose corridor geometry would not fit `u16`
    // indices alongside the grid (none in practice; see `MAX_VERTICES`).
    let corridor = spec
        .corridor_tessellation
        .then(|| {
            if !ribbon::enabled() {
                return None;
            }
            let margin = Vec2::splat(cell);
            let ribbons = terrain.road_ribbons_in(
                Vec2::new(origin_x, origin_z) - margin,
                Vec2::new(origin_x + spec.tile_size, origin_z + spec.tile_size) + margin,
            );
            ribbon::corridor(
                &ribbons,
                &ribbon::Grid {
                    origin: Vec2::new(origin_x, origin_z),
                    cell,
                    cells: spec.cells,
                },
            )
        })
        .flatten()
        .filter(|corridor| vertices.len() + corridor.built.vertices.len() < MAX_VERTICES);

    let mut indices = Vec::with_capacity(spec.cells * spec.cells * 6);
    for row in 0..spec.cells {
        for column in 0..spec.cells {
            // The ribbon draws this cell (cut around the road) instead.
            if corridor
                .as_ref()
                .is_some_and(|corridor| corridor.replaced[row * spec.cells + column])
            {
                continue;
            }
            let top_left = (row * stride + column) as u16;
            let top_right = top_left + 1;
            let bottom_left = top_left + stride as u16;
            let bottom_right = bottom_left + 1;

            // A road corridor's stamp asks for finer geometry than this
            // grid's ordinary ~1.6 m cell (`CHUNK_SIZE / CHUNK_CELLS`) gives
            // it - see `subdivide_corridor_cell`'s own doc comment for why
            // this check and the subdivision it triggers can never crack
            // against a neighbouring, un-subdivided cell. The overlay is
            // read at the cell's own centre: cheap (one more BTreeMap probe,
            // once per cell rather than once per vertex), and close enough
            // to the corridor's own smoothstepped-margin fade that the odd
            // cell right at the fringe being classified either way costs
            // nothing visible.
            // Gated on `spec.corridor_tessellation` - see that field's own
            // doc comment for why the far ring opts out.
            let centre_x = origin_x + (column as f32 + 0.5) * cell;
            let centre_z = origin_z + (row as f32 + 0.5) * cell;
            let cell_road = spec
                .corridor_tessellation
                .then(|| terrain.field().overlay().get(centre_x, centre_z))
                .flatten()
                .filter(|overlay_cell| overlay_cell.weight > 0.0)
                .map(|overlay_cell| (overlay_cell.surface, overlay_cell.weight));

            if let Some(forced_road) = cell_road {
                let tangent =
                    nearest_road_tangent(terrain.road_centrelines(), Vec2::new(centre_x, centre_z));
                subdivide_corridor_cell(
                    &mut vertices,
                    &mut indices,
                    &mut vertex_at,
                    forced_road,
                    [
                        (top_left, column as f32, row as f32),
                        (top_right, column as f32 + 1.0, row as f32),
                        (bottom_left, column as f32, row as f32 + 1.0),
                        (bottom_right, column as f32 + 1.0, row as f32 + 1.0),
                    ],
                    tangent,
                    CORRIDOR_SUBDIVISION_DEPTH,
                );
            } else {
                indices.extend_from_slice(&[top_left, bottom_left, top_right]);
                indices.extend_from_slice(&[top_right, bottom_left, bottom_right]);
            }
        }
    }

    if let Some(corridor) = &corridor {
        emit_corridor(
            &mut vertices,
            &mut indices,
            &mut vertex_at,
            &mut natural_at,
            terrain,
            corridor,
            terrain
                .road_ribbons_in(
                    Vec2::new(origin_x, origin_z),
                    Vec2::new(origin_x + spec.tile_size, origin_z + spec.tile_size),
                )
                .into_iter()
                .find(|r| r.is_race()),
            (origin_x, origin_z),
            (cell, spec.cells),
        );
    }

    // The skirt's hanging vertices get no geomorph, any more than scenery
    // does: they only have to reach below the morphed edge, and morphing
    // them by the edge's delta would fold the skirt flat at the seam.
    let ground = vertices.len();
    if spec.skirt {
        add_skirt(&mut vertices, &mut indices, stride);
    }
    if scenery_here(spec, (cx, cz), centre) {
        let mut scenery = scenery(terrain, spec, (cx, cz));
        bake_static_lighting(&mut scenery, terrain, sun);
        append(&mut vertices, &mut indices, scenery);
    }
    (
        Mesh {
            vertices,
            indices,
            texture: None,
        },
        ground,
    )
}

/// Vertices a mesh may hold before its `u16` indices run out, less headroom
/// for scenery appended afterwards.
pub(super) const MAX_VERTICES: usize = 60_000;
