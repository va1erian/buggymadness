//! Uniform blocks of the retained pipelines: their layouts, and a builder.

use macroquad::prelude::*;
use macroquad::window::miniquad::UniformType;

/// Textures of the retained world pipeline, in binding order.
pub(super) const WORLD_SAMPLERS: &[&str] = &[
    "Texture",
    "shadow_map",
    "ground_tex",
    "rock_tex",
    "cave_tex",
    "lamp_grid",
];

/// Uniforms of the retained world pipeline, in block order. The vertex
/// stage's come first; see `shaders::world_vertex_retained`.
pub const WORLD_UNIFORMS: &[(&str, UniformType)] = &[
    ("Projection", UniformType::Mat4),
    ("Model", UniformType::Mat4),
    ("light_matrix", UniformType::Mat4),
    ("shadow_normal_offset", UniformType::Float1),
    ("morph_centre", UniformType::Float2),
    ("morph_band", UniformType::Float4),
    ("tree_fade", UniformType::Float2),
    ("track_start", UniformType::Float1),
    ("track_grid", UniformType::Float3),
    ("sun_direction", UniformType::Float3),
    ("sun_color", UniformType::Float3),
    ("sky_ambient", UniformType::Float3),
    ("ground_ambient", UniformType::Float3),
    ("camera_position", UniformType::Float3),
    ("fog_color", UniformType::Float4),
    ("fog_range", UniformType::Float2),
    ("shadow_texel", UniformType::Float2),
    ("specular_strength", UniformType::Float1),
    ("detail_strength", UniformType::Float1),
    ("clip_height", UniformType::Float1),
    ("exposure", UniformType::Float1),
    ("lamps_on", UniformType::Float1),
    // Arrays of `lights::BEAM_SLOTS`, by the count after the name.
    ("beam_pos[4]", UniformType::Float4),
    ("beam_colour[4]", UniformType::Float4),
    ("beam_aim[4]", UniformType::Float4),
    ("beam_count", UniformType::Float1),
    ("lamp_grid_origin", UniformType::Float2),
    ("far_cut", UniformType::Float4),
    ("facade", UniformType::Float1),
];

/// A layout entry's uniform name and how many elements it has: `name[n]`
/// is an array of `n`.
pub(super) fn split_array(name: &str) -> (&str, usize) {
    match name.strip_suffix(']').and_then(|n| n.split_once('[')) {
        Some((base, count)) => (base, count.parse().expect("an array length")),
        None => (name, 1),
    }
}

/// Where `Model` sits in both blocks, in floats: straight after `Projection`.
pub(super) const MODEL: usize = 16;

pub(super) const DEPTH_UNIFORMS: &[(&str, UniformType)] = &[
    ("Projection", UniformType::Mat4),
    ("Model", UniformType::Mat4),
];

/// Builds a uniform block float by float, in the order of the layout it is
/// for.
#[derive(Default)]
pub struct Block(pub(super) Vec<f32>);

impl Block {
    pub fn mat4(mut self, m: Mat4) -> Self {
        self.0.extend_from_slice(&m.to_cols_array());
        self
    }
    pub fn f1(mut self, v: f32) -> Self {
        self.0.push(v);
        self
    }
    pub fn f2(mut self, v: Vec2) -> Self {
        self.0.extend_from_slice(&[v.x, v.y]);
        self
    }
    pub fn f3(mut self, v: Vec3) -> Self {
        self.0.extend_from_slice(&[v.x, v.y, v.z]);
        self
    }
    pub fn f4(mut self, v: Vec4) -> Self {
        self.0.extend_from_slice(&[v.x, v.y, v.z, v.w]);
        self
    }
    pub fn floats(mut self, v: &[f32]) -> Self {
        self.0.extend_from_slice(v);
        self
    }
}
