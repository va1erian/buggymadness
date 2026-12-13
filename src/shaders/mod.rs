//! GLSL sources.
//!
//! All shaders target GLSL ES 1.00 (`#version 100`), which is what macroquad's
//! OpenGL backend compiles against on every desktop and web target.
//!
//! Three uniforms are supplied by macroquad itself and must not be declared in
//! [`MaterialParams::uniforms`](macroquad::material::MaterialParams): `Model`
//! (the model matrix, identity for our meshes, which are built in world space),
//! `Projection` (the camera's view-projection matrix) and `Texture` (a white
//! 1x1 texture unless a mesh carries its own).
//!
//! ## Vertex conventions
//!
//! macroquad's vertex layout gives us `position`, `texcoord`, `color0` and a
//! free `normal` slot. This game uses them as:
//!
//! - `color0.rgb` - surface albedo. Unlike a baked-lighting renderer, this is
//!   the raw material colour; all lighting happens per pixel.
//! - `color0.a` - alpha for an emissive vertex (dust, flames - real
//!   transparency, see `effects::billboard_vertex`); a packed road-corridor
//!   material code for a lit one, since a lit vertex's own alpha was always a
//!   flat, unread `1.0` before this and so was free to redefine - see
//!   `world::road_geometry::material_code`'s doc comment. `world_fragment`
//!   forces the fragment's *output* alpha back to `1.0` for every lit
//!   surface regardless of what its `color0.a` now holds, so this never
//!   changes how anything actually blends.
//! - `normal.xyz` - world-space surface normal.
//! - `normal.w` - material flag: 0 for lit surfaces, 1 for emissive ones, which
//!   skip lighting entirely so beacons and lights read as sources rather than
//!   as objects.
//! - `texcoord` - baked lighting rather than a UV, since nothing here is
//!   textured: `u` is how much sky the point can see, `v` is whether a ridge
//!   stands between it and the sun. Both default to 1 (open and lit) on meshes
//!   that are not part of the terrain.

mod cave;
mod depth;
mod display;
mod facade;
mod filter;
mod lighting;
mod post;
mod river;
mod shadow;
mod sky;
mod water;
mod world;
mod world_retained;

use cave::CAVE;
pub use depth::{depth_fragment, DEPTH_VERTEX};
pub use display::{direct, to_display};
use facade::FACADE;
use filter::{DERIVATIVES, FILTER};
use lighting::{beams, lamp_grid};
pub use post::{BLUR_FRAGMENT, BRIGHT_FRAGMENT, COMPOSITE_FRAGMENT, POST_VERTEX};
pub use river::{river_fragment, river_vertex};
use shadow::SHADOW;
pub use sky::{SKY_FRAGMENT, SKY_VERTEX};
pub use water::{water_fragment, water_vertex};
pub use world::{world_fragment, world_fragment_solid, WORLD_VERTEX};
pub use world_retained::world_vertex_retained;

// ---------------------------------------------------------------------------
// Shared snippets
// ---------------------------------------------------------------------------

/// Packs a `0..1` value into two 8-bit channels, giving 16 bits of precision.
///
/// The shadow map is an ordinary colour target - there is no depth texture to
/// sample from - so depth is written as colour and unpacked on read. Eight bits
/// would quantise the shadow map to about a metre and a half of depth, which
/// shows up as banding on every slope.
const PACK: &str = r#"
lowp vec2 pack_depth(highp float depth) {
    highp float clamped = clamp(depth, 0.0, 1.0);
    highp float high = floor(clamped * 255.0) / 255.0;
    highp float low = fract(clamped * 255.0);
    return vec2(high, low);
}

highp float unpack_depth(lowp vec2 encoded) {
    return encoded.x + encoded.y / 255.0;
}
"#;

/// Aerial perspective, shared by the world and water shaders so a lake and
/// its shore haze over identically. Air scatters light exponentially with
/// the depth of it a ray crosses, and is densest low down: a valley a
/// kilometre off is already veiled while a peak twice as far stands out
/// against the sky. The veil is bluer than the horizon, which is what stacks
/// one range behind another, and warms towards the sun so distant hills look
/// lit by the same sky as the near ones. Returns the haze colour in `rgb` and
/// how much of it to mix in, `0..1`, in `a`.
const AERIAL: &str = r#"
vec4 aerial_perspective(float depth, vec3 world, vec3 eye, vec3 view,
                        vec2 range, vec3 horizon, vec3 sun_dir, vec3 sun_col) {
    float span = max(range.y - range.x, 1.0);
    float into_fog = max(depth - range.x, 0.0) / span;
    float mean_height = 0.5 * (world.y + eye.y);
    float density = mix(0.4, 1.0, exp(-max(mean_height, 0.0) / 240.0));
    float fog = 1.0 - exp(-into_fog * 3.2 * density);
    // Whatever the density, nothing past `range.y` may show: that is where
    // the far ring's streamed ground ends.
    fog = max(fog, smoothstep(0.8, 1.0, into_fog));
    float towards_sun = pow(max(dot(-view, sun_dir), 0.0), 6.0);
    vec3 veil = mix(horizon * vec3(0.80, 0.90, 1.06), horizon, fog * fog);
    return vec4(mix(veil, sun_col, towards_sun * 0.45), fog);
}
"#;

/// Procedural surface detail, shared by the shaders that need it.
///
/// Everything in this game is untextured: the world is a few hundred thousand
/// flat-shaded triangles with no image assets at all. Detail comes from noise
/// evaluated in the fragment shader instead, which keeps the binary to a single
/// executable with nothing beside it and still gives the ground grain that holds
/// up when you are sitting on it.
const NOISE: &str = r#"
highp float hash21(highp vec2 p) {
    p = fract(p * vec2(127.1, 311.7));
    p += dot(p, p + 34.56);
    return fract(p.x * p.y);
}

highp float value_noise(highp vec2 p) {
    highp vec2 cell = floor(p);
    highp vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    highp float a = hash21(cell);
    highp float b = hash21(cell + vec2(1.0, 0.0));
    highp float c = hash21(cell + vec2(0.0, 1.0));
    highp float d = hash21(cell + vec2(1.0, 1.0));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

/// Three octaves, normalised to roughly 0..1.
highp float surface_noise(highp vec2 p) {
    return value_noise(p) * 0.53
         + value_noise(p * 2.17 + 19.3) * 0.31
         + value_noise(p * 4.61 - 7.1) * 0.16;
}
"#;
