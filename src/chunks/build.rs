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
pub(super) fn scenery_here(spec: ChunkSpec, id: ChunkId, centre: Vec3) -> bool {
    spec.scenery && tile_distance(spec, id, centre) <= spec.scenery_radius
}

/// How far the middle of tile `id` is from `centre`, in metres.
fn tile_distance(spec: ChunkSpec, (cx, cz): ChunkId, centre: Vec3) -> f32 {
    let tile_centre_x = (cx as f32 + 0.5) * spec.tile_size;
    let tile_centre_z = (cz as f32 + 0.5) * spec.tile_size;
    let dx = tile_centre_x - centre.x;
    let dz = tile_centre_z - centre.z;
    (dx * dx + dz * dz).sqrt()
}

/// What a tile carries of the scatter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Scatter {
    #[default]
    Nothing,
    /// Its trees only: in full on the near ring, as stand-ins on the far
    /// one - see [`ChunkSpec::tree_radius`].
    Trees,
    /// Every prop.
    All,
}

/// What tile `id` should carry of the scatter with the streaming centre at
/// `centre`: everything within [`ChunkSpec::scenery_radius`] (see
/// [`scenery_here`]), and its trees out to [`ChunkSpec::tree_radius`].
pub(super) fn scatter_here(spec: ChunkSpec, id: ChunkId, centre: Vec3) -> Scatter {
    if scenery_here(spec, id, centre) {
        Scatter::All
    } else if tile_distance(spec, id, centre) <= spec.tree_radius {
        Scatter::Trees
    } else {
        Scatter::Nothing
    }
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
    build_chunk_parts(terrain, spec, id, sun, centre).mesh
}

/// A chunk's mesh, and which of its vertices are what.
pub(super) struct ChunkMesh {
    pub mesh: Mesh,
    /// How many of the mesh's vertices, from the first, are ground - grid
    /// and road - rather than skirt or scenery appended after.
    pub ground: usize,
    /// Each scattered prop's vertices.
    pub props: Vec<PropSpan>,
}

/// [`build_chunk`], with which of the mesh's vertices are ground and which
/// belong to each prop.
pub(super) fn build_chunk_parts(
    terrain: &Terrain,
    spec: ChunkSpec,
    (cx, cz): ChunkId,
    sun: Vec3,
    centre: Vec3,
) -> ChunkMesh {
    let origin_x = cx as f32 * spec.tile_size;
    let origin_z = cz as f32 * spec.tile_size;
    let cell = spec.tile_size / spec.cells as f32;
    let stride = spec.cells + 1;

    let sampler = Ground::new(terrain, spec, (cx, cz), sun);
    let mut vertex_at = |column: f32, row: f32, forced_road: Option<(u8, f32)>| -> Vertex {
        sampler.vertex_at(column, row, forced_road)
    };
    let mut natural_at = |column: f32, row: f32| -> Vertex { sampler.natural_at(column, row) };

    let mut vertices = Vec::with_capacity(stride * stride);
    for row in 0..stride {
        for column in 0..stride {
            vertices.push(sampler.grid_vertex(column, row));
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
                .filter(|_| {
                    !terrain
                        .structures()
                        .cave_floor(Vec2::new(centre_x, centre_z))
                })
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
    let mut props = Vec::new();
    let scatter = scatter_here(spec, (cx, cz), centre);
    if scatter != Scatter::Nothing {
        let (scenery, spans) = if spec.scenery {
            let detail = if scatter == Scatter::All {
                Detail::Full
            } else {
                Detail::Trees
            };
            let (mut scenery, spans) = scenery_props(terrain, spec, (cx, cz), detail);
            bake_static_lighting(&mut scenery, terrain, sun);
            (scenery, spans)
        } else {
            impostors(terrain, spec, (cx, cz), &sampler)
        };
        let offset = vertices.len();
        props = spans;
        for prop in &mut props {
            prop.vertices = prop.vertices.start + offset..prop.vertices.end + offset;
        }
        append(&mut vertices, &mut indices, scenery);
    }
    ChunkMesh {
        mesh: Mesh {
            vertices,
            indices,
            texture: None,
        },
        ground,
        props,
    }
}

/// Vertices a mesh may hold before its `u16` indices run out, less headroom
/// for scenery appended afterwards.
pub(super) const MAX_VERTICES: usize = 60_000;
