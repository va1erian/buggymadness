//! The rivers' running water: a strip down each river baked once per world,
//! cut into tiles so the ones out of sight are skipped.

use super::*;
use crate::world::watercourses::{River, Watercourses};

/// Side of the squares the river strips are batched by, in metres.
const TILE: f32 = 512.0;
/// Vertices across a river's strip.
const ACROSS: usize = 8;
/// How far past a river's edge its strip reaches, in metres: the bed is
/// carved on a 4 m grid and the bank sampled smoothly, so the water's edge
/// can fall a little outside the river's nominal width. The shader stops it
/// wherever the ground comes up through it.
const OVERHANG: f32 = 1.5;
/// Height of the water over a lake it runs into before the strip has faded
/// out, in metres: the lake's own surface carries on from there.
const MOUTH_FADE: f32 = 0.6;
/// How far into the river it joins a tributary's strip fades out over, in
/// metres.
const CONFLUENCE_FADE: f32 = 6.0;

/// The river strips of one world.
pub(super) struct RiverMeshes {
    /// The world they were built for: its seed, scale and params - a new
    /// world on the same seed at another scale, or baked over another
    /// country, has its rivers elsewhere.
    seed: u64,
    spec: crate::world::WorldSpec,
    tiles: Vec<RiverTile>,
}

struct RiverTile {
    mesh: Mesh,
    gpu: Option<crate::gpu::GpuMesh>,
    /// Centre and radius of a sphere round it, for culling.
    centre: Vec3,
    radius: f32,
}

pub(super) fn build_river_material() -> Option<Material> {
    materials::compile(
        "river",
        &crate::shaders::river_vertex(),
        &crate::shaders::river_fragment(),
        MaterialParams {
            pipeline_params: materials::pipeline(true),
            textures: Vec::new(),
            uniforms: crate::gpu::RIVER_UNIFORMS[2..]
                .iter()
                .map(|(name, kind)| UniformDesc::new(name, *kind))
                .collect(),
        },
    )
}

/// One strip's vertices down `river`, `index` its own in `rivers`: rows of
/// [`ACROSS`] vertices at each of its points.
fn strip(
    terrain: &Terrain,
    rivers: &Watercourses,
    index: usize,
    river: &River,
) -> Vec<[Vertex; ACROSS]> {
    let n = river.points.len();
    let mut rows = Vec::with_capacity(n);
    for (i, point) in river.points.iter().enumerate() {
        let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
        let flow = (river.points[b].pos - river.points[a].pos).normalize_or(Vec2::X);
        let left = Vec2::new(-flow.y, flow.x);
        let run = river.points[a].pos.distance(river.points[b].pos).max(0.1);
        let fall = (river.points[a].surface - river.points[b].surface).max(0.0) / run;
        let mouth = ((point.surface - WATER_LEVEL) / MOUTH_FADE).clamp(0.0, 1.0);
        // Where this river's water lies inside another's, that one draws it.
        let inside = rivers
            .at_besides(point.pos, 0.0, index)
            .map_or(0.0, |hit| (-(hit.lateral.abs() - hit.half_width)).max(0.0));
        let confluence = 1.0 - (inside / CONFLUENCE_FADE).clamp(0.0, 1.0);
        let state = Color::new(
            (point.speed / 5.0).clamp(0.0, 1.0),
            (fall * 6.0).clamp(0.0, 1.0),
            (point.half_width / 20.0).clamp(0.0, 1.0),
            mouth * confluence,
        );
        let reach = point.half_width + OVERHANG;
        rows.push(std::array::from_fn(|k| {
            let lateral = reach * (2.0 * k as f32 / (ACROSS - 1) as f32 - 1.0);
            let p = point.pos + left * lateral;
            let mut vertex = Vertex::new(p.x, point.surface, p.y, point.travel, lateral, state);
            vertex.normal = Vec4::new(flow.x, 0.0, flow.y, terrain.seabed(p.x, p.y));
            vertex
        }));
    }
    rows
}

/// Every river's strip, batched by [`TILE`]: each segment goes to the tile
/// its first point is in, so a strip crossing a tile's edge carries on
/// without a gap.
fn build_tiles(terrain: &Terrain) -> Vec<RiverTile> {
    let rivers = terrain.watercourses();
    let mut tiles: std::collections::BTreeMap<(i32, i32), Mesh> = std::collections::BTreeMap::new();
    for (index, river) in rivers.rivers.iter().enumerate() {
        let rows = strip(terrain, rivers, index, river);
        for (k, pair) in rows.windows(2).enumerate() {
            let p = river.points[k].pos;
            let key = ((p.x / TILE).floor() as i32, (p.y / TILE).floor() as i32);
            let mesh = tiles.entry(key).or_insert_with(|| Mesh {
                vertices: Vec::new(),
                indices: Vec::new(),
                texture: None,
            });
            if mesh.vertices.len() + 2 * ACROSS > u16::MAX as usize {
                continue;
            }
            let base = mesh.vertices.len() as u16;
            mesh.vertices.extend_from_slice(&pair[0]);
            mesh.vertices.extend_from_slice(&pair[1]);
            for c in 0..ACROSS as u16 - 1 {
                let (a, b) = (base + c, base + c + 1);
                let (d, e) = (a + ACROSS as u16, b + ACROSS as u16);
                mesh.indices.extend_from_slice(&[a, d, b, b, d, e]);
            }
        }
    }
    // The caves' pools are still water drawn the same way.
    tiles
        .into_values()
        .chain(super::pools::meshes(terrain))
        .filter(|mesh| !mesh.indices.is_empty())
        .map(|mesh| {
            let (lo, hi) = mesh.vertices.iter().fold(
                (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                |(lo, hi), v| (lo.min(v.position), hi.max(v.position)),
            );
            RiverTile {
                gpu: None,
                centre: (lo + hi) * 0.5,
                radius: (hi - lo).length() * 0.5,
                mesh,
            }
        })
        .collect()
}

impl Renderer {
    /// Draws the rivers' running water: every tile of strips within the fog
    /// and not behind the camera, shaded by [`crate::shaders::river_fragment`].
    pub(super) fn draw_rivers(
        &mut self,
        terrain: &Terrain,
        camera: &Camera3D,
        time: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
    ) {
        if self
            .rivers
            .as_ref()
            .is_none_or(|r| r.seed != terrain.seed || r.spec != terrain.spec())
        {
            let mut tiles = build_tiles(terrain);
            if self.retained.river_available() {
                for tile in &mut tiles {
                    tile.gpu = crate::gpu::GpuMesh::upload(&tile.mesh, None);
                }
            }
            self.rivers = Some(RiverMeshes {
                seed: terrain.seed,
                spec: terrain.spec(),
                tiles,
            });
        }
        let Some(rivers) = &self.rivers else { return };
        let eye = camera.position;
        let forward = (camera.target - camera.position).normalize_or_zero();
        let visible: Vec<&RiverTile> = rivers
            .tiles
            .iter()
            .filter(|tile| {
                let to = tile.centre - eye;
                to.length() < fog_range.y + tile.radius && to.dot(forward) > -tile.radius
            })
            .collect();
        if visible.is_empty() {
            return;
        }

        if visible.iter().all(|tile| tile.gpu.is_some()) {
            let block = crate::gpu::Block::default()
                .mat4(self.projection)
                .mat4(Mat4::IDENTITY)
                .f1(time)
                .f3(sun)
                .f3(palette.sun_color)
                .f3(palette.zenith)
                .f4(palette.haze.extend(1.0))
                .f2(fog_range)
                .f3(eye)
                .f3(SHALLOW_WATER)
                .f3(DEEP_WATER)
                .f1(self.exposure)
                .f1(palette.unlit());
            let meshes = visible.iter().filter_map(|tile| tile.gpu.as_ref());
            self.retained.draw_rivers(self.pass, block, meshes);
            return;
        }

        let Some(material) = &self.river else { return };
        material.set_uniform("time", time);
        material.set_uniform("sun_direction", sun);
        material.set_uniform("sun_color", palette.sun_color);
        material.set_uniform("zenith_color", palette.zenith);
        material.set_uniform("fog_color", palette.haze.extend(1.0));
        material.set_uniform("fog_range", fog_range);
        material.set_uniform("camera_position", eye);
        material.set_uniform("shallow_color", SHALLOW_WATER);
        material.set_uniform("deep_color", DEEP_WATER);
        material.set_uniform("exposure", self.exposure);
        material.set_uniform("light", palette.unlit());
        gl_use_material(material);
        for tile in visible {
            draw_mesh(&tile.mesh);
        }
        gl_use_default_material();
    }
}
