//! Morph targets: what each near-ring vertex turns into at the ring's outer edge.

use super::*;
use crate::gpu::MorphVertex;

/// The far ring's own vertices over a patch of ground, for reading what it
/// draws at any point of it.
///
/// They are made the way the far ring's mesher makes them (through
/// [`Ground`], on the far ring's grid) rather than read from its meshes, so
/// a near chunk can be built without them - and interpolated across the same
/// two triangles a far cell is drawn as, so a near vertex morphed all the
/// way lies in the far ring's surface exactly, with its colour and light.
pub(super) struct FarPatch {
    vertices: Vec<Vertex>,
    /// The far grid point the patch starts at, and points per row.
    first: (i32, i32),
    width: usize,
    cell: f32,
}

/// What the far ring draws at one point.
pub(super) struct FarSample {
    pub height: f32,
    pub normal: Vec3,
    pub color: [f32; 3],
    /// Baked sky openness and sun visibility.
    pub baked: Vec2,
}

impl FarPatch {
    /// The far ring `far`'s ground over the rectangle `min..max`.
    pub(super) fn build(
        terrain: &Terrain,
        far: ChunkSpec,
        sun: Vec3,
        min: Vec2,
        max: Vec2,
    ) -> Self {
        let cell = far.tile_size / far.cells as f32;
        let cells = far.cells as i32;
        let first = ((min.x / cell).floor() as i32, (min.y / cell).floor() as i32);
        let last = (
            (max.x / cell).floor() as i32 + 1,
            (max.y / cell).floor() as i32 + 1,
        );
        let width = (last.0 - first.0 + 1) as usize;
        // A grid point on the edge between two far tiles is the same vertex
        // in both, so each one is taken from a tile the patch reaches into.
        let tiles = |from: i32, to: i32| from.div_euclid(cells)..=(to - 1).div_euclid(cells);
        let (tiles_x, tiles_z) = (tiles(first.0, last.0), tiles(first.1, last.1));
        let mut grounds: Vec<(ChunkId, Ground)> = Vec::new();
        for tz in tiles_z.clone() {
            for tx in tiles_x.clone() {
                let low = (
                    (first.0 - tx * cells).clamp(0, cells),
                    (first.1 - tz * cells).clamp(0, cells),
                );
                let high = (
                    (last.0 - tx * cells).clamp(0, cells),
                    (last.1 - tz * cells).clamp(0, cells),
                );
                let span = (high.0 - low.0).max(high.1 - low.1).max(1) as usize;
                let window = (low.0 as usize, low.1 as usize);
                let ground = Ground::window(terrain, far, (tx, tz), sun, window, span);
                grounds.push(((tx, tz), ground));
            }
        }
        let mut vertices = Vec::with_capacity(width * (last.1 - first.1 + 1) as usize);
        for gz in first.1..=last.1 {
            for gx in first.0..=last.0 {
                let tile = (
                    gx.div_euclid(cells).clamp(*tiles_x.start(), *tiles_x.end()),
                    gz.div_euclid(cells).clamp(*tiles_z.start(), *tiles_z.end()),
                );
                let (_, ground) = grounds
                    .iter()
                    .find(|(id, _)| *id == tile)
                    .expect("every tile the patch reaches into was made above");
                vertices.push(ground.grid_vertex(
                    (gx - tile.0 * cells) as usize,
                    (gz - tile.1 * cells) as usize,
                ));
            }
        }
        Self {
            vertices,
            first,
            width,
            cell,
        }
    }

    /// [`Self::build`] over the vertices `ground`, if there are any.
    fn under<'a>(
        terrain: &Terrain,
        far: ChunkSpec,
        sun: Vec3,
        ground: impl Iterator<Item = &'a Vertex>,
    ) -> Option<Self> {
        let (min, max) = ground.fold(
            (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
            |(lo, hi), v| {
                let p = Vec2::new(v.position.x, v.position.z);
                (lo.min(p), hi.max(p))
            },
        );
        (min.x <= max.x).then(|| Self::build(terrain, far, sun, min, max))
    }

    /// What the far ring draws at `(x, z)`, clamped to the patch.
    pub(super) fn at(&self, x: f32, z: f32) -> FarSample {
        let rows = self.vertices.len() / self.width;
        let (fx, fz) = (
            (x / self.cell - self.first.0 as f32).clamp(0.0, (self.width - 1) as f32),
            (z / self.cell - self.first.1 as f32).clamp(0.0, (rows - 1) as f32),
        );
        let (column, row) = (
            (fx.floor() as usize).min(self.width - 2),
            (fz.floor() as usize).min(rows - 2),
        );
        let (tx, tz) = (fx - column as f32, fz - row as f32);
        let at = |column: usize, row: usize| &self.vertices[row * self.width + column];
        // A far cell is two triangles, split from its low-x high-z corner to
        // its high-x low-z one - see the index loop in `build_chunk`.
        let corners = if tx + tz <= 1.0 {
            [
                (at(column, row), 1.0 - tx - tz),
                (at(column + 1, row), tx),
                (at(column, row + 1), tz),
            ]
        } else {
            [
                (at(column + 1, row + 1), tx + tz - 1.0),
                (at(column, row + 1), 1.0 - tx),
                (at(column + 1, row), 1.0 - tz),
            ]
        };
        let mut sample = FarSample {
            height: 0.0,
            normal: Vec3::ZERO,
            color: [0.0; 3],
            baked: Vec2::ZERO,
        };
        for (vertex, weight) in corners {
            sample.height += vertex.position.y * weight;
            sample.normal += vertex.normal.truncate() * weight;
            sample.baked += vertex.uv * weight;
            for (channel, byte) in sample.color.iter_mut().zip(vertex.color) {
                *channel += byte as f32 * weight;
            }
        }
        sample
    }
}

/// What every vertex of a near-ring chunk turns into towards the ring's
/// outer edge, where the far ring `far` takes over - the second vertex
/// stream `shaders::world_vertex_retained` reads.
///
/// The first `ground` vertices take the far ring's surface: its height, and
/// its colour, normal and baked light. The race track's vertices carry data
/// rather than paint in those, so they follow the height alone - and not
/// even that on a bridge or in a tunnel. Each prop's
/// vertices record where they sit from its foot, to shrink into it at the end
/// of scenery's range, and how far the ground moves under it.
///
/// A target is a property of the vertex alone - only the blend weight
/// depends on where the camera is, and the shader works that out - so they
/// are computed once, when the chunk is built, and two tiles that share an
/// edge agree along it by construction. (An earlier version rewrote vertex
/// heights on the CPU every frame, which cost 3 ms and ruled out keeping the
/// meshes on the GPU.)
pub(super) fn morph_targets(
    terrain: &Terrain,
    far: ChunkSpec,
    sun: Vec3,
    chunk: &ChunkMesh,
    far_trees: bool,
) -> Vec<MorphVertex> {
    let vertices = &chunk.mesh.vertices;
    let mut targets = vec![MorphVertex::default(); vertices.len()];
    let Some(patch) = FarPatch::under(terrain, far, sun, vertices[..chunk.ground].iter()) else {
        return targets;
    };
    prop_targets(&mut targets, chunk, Some(&patch), far_trees);
    for (target, vertex) in targets.iter_mut().zip(&vertices[..chunk.ground]) {
        // `normal.w` flags the track (and anything else that is not plain
        // lit ground): see `shaders::WORLD_VERTEX`.
        if vertex.normal.w == 0.0 {
            *target = ground_target(&patch, vertex, MorphVertex::GROUND);
            continue;
        }
        // On a bridge or in a tunnel the far ring draws the natural ground,
        // not the road (see `Ground::grid_vertex`): a deck following it
        // would sag into its valley, away from its piers and rails. It
        // stays put, and goes with its tile like they do.
        let at = Vec2::new(vertex.position.x, vertex.position.z);
        if terrain.structures().footprint(at).is_none() {
            *target = ground_target(&patch, vertex, MorphVertex::HEIGHT_ONLY);
        }
    }
    targets
}

/// The targets of a chunk's props: where each vertex sits from its prop's
/// foot, and how far the ground under it rises into `patch`, if it morphs.
/// With `far_trees`, a tree is marked as one: the far ring carries on with
/// its stand-in, so it lasts as far as those do rather than as far as the
/// rocks and shrubs round it.
pub(super) fn prop_targets(
    targets: &mut [MorphVertex],
    chunk: &ChunkMesh,
    patch: Option<&FarPatch>,
    far_trees: bool,
) {
    for prop in &chunk.props {
        let foot = prop.foot;
        let rise = patch.map_or(0.0, |patch| patch.at(foot.x, foot.z).height - foot.y);
        let kind = if prop.tree && far_trees {
            MorphVertex::TREE
        } else {
            MorphVertex::PROP
        };
        for index in prop.vertices.clone() {
            let from_foot = chunk.mesh.vertices[index].position - foot;
            targets[index] = MorphVertex {
                offset: [from_foot.x, from_foot.y, from_foot.z, kind],
                normal: [rise, 0.0, 0.0],
                color: [0; 4],
            };
        }
    }
}

fn ground_target(patch: &FarPatch, vertex: &Vertex, kind: f32) -> MorphVertex {
    let far = patch.at(vertex.position.x, vertex.position.z);
    MorphVertex {
        offset: [
            far.height - vertex.position.y,
            far.baked.x,
            far.baked.y,
            kind,
        ],
        normal: far.normal.to_array(),
        color: [
            far.color[0].round() as u8,
            far.color[1].round() as u8,
            far.color[2].round() as u8,
            0,
        ],
    }
}

/// Redoes the ground targets of an already-built chunk for a new sun: the
/// far ring's baked sun term is part of what the ground morphs into.
pub(super) fn relight_targets(
    targets: &mut [MorphVertex],
    mesh: &Mesh,
    terrain: &Terrain,
    far: ChunkSpec,
    sun: Vec3,
) {
    let is_ground = |target: &MorphVertex| {
        let kind = target.offset[3];
        kind == MorphVertex::GROUND || kind == MorphVertex::HEIGHT_ONLY
    };
    let ground = targets
        .iter()
        .zip(&mesh.vertices)
        .filter(|(target, _)| is_ground(target))
        .map(|(_, vertex)| vertex);
    let Some(patch) = FarPatch::under(terrain, far, sun, ground) else {
        return;
    };
    for (target, vertex) in targets.iter_mut().zip(&mesh.vertices) {
        if is_ground(target) {
            *target = ground_target(&patch, vertex, target.offset[3]);
        }
    }
}

/// Where the world shader puts a vertex of height `y` whose far-ring height
/// is `rise` above it at `(x, z)`, for a near ring of half-width
/// `half_extent` round `centre` - the CPU twin of
/// `shaders::world_vertex_retained`, for tests.
#[cfg(test)]
pub(super) fn morphed(y: f32, rise: f32, x: f32, z: f32, centre: Vec3, half_extent: f32) -> f32 {
    let band = geomorph_band(half_extent);
    let dist = (x - centre.x).abs().max((z - centre.z).abs());
    let w = ((dist - (half_extent - band)) / band).clamp(0.0, 1.0);
    y + rise * w * w * (3.0 - 2.0 * w)
}
