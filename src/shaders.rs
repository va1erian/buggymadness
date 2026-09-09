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

highp float unpack_depth(lowp vec2 packed) {
    return packed.x + packed.y / 255.0;
}
"#;

// ---------------------------------------------------------------------------
// World
// ---------------------------------------------------------------------------

pub const WORLD_VERTEX: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
attribute vec4 normal;

uniform mat4 Model;
uniform mat4 Projection;
uniform mat4 light_matrix;
uniform float shadow_normal_offset;

varying highp vec3 v_world;
varying highp vec3 v_normal;
varying lowp vec4 v_color;
varying lowp vec2 v_baked;
varying lowp float v_emissive;
varying highp float v_depth;
varying highp vec4 v_light_space;

void main() {
    highp vec4 world = Model * vec4(position, 1.0);
    v_baked = texcoord;
    v_world = world.xyz;
    v_normal = normalize((Model * vec4(normal.xyz, 0.0)).xyz);
    v_emissive = normal.w;
    v_color = color0 / 255.0;

    // Normal-offset bias: look the shadow up from a point pushed out along the
    // surface normal. Depth bias alone has to grow with the slope to stop
    // self-shadowing, and by the time it is large enough it detaches contact
    // shadows from the things casting them.
    v_light_space = light_matrix * (world + vec4(v_normal * shadow_normal_offset, 0.0));

    highp vec4 clip = Projection * world;
    // For a perspective projection clip.w is the view-space depth, which is the
    // distance the fog fades over.
    v_depth = clip.w;
    gl_Position = clip;
}"#;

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

pub fn world_fragment() -> String {
    format!(
        r#"#version 100
precision highp float;

varying highp vec3 v_world;
varying highp vec3 v_normal;
varying lowp vec4 v_color;
varying lowp vec2 v_baked;
varying lowp float v_emissive;
varying highp float v_depth;
varying highp vec4 v_light_space;

uniform sampler2D Texture;
uniform sampler2D shadow_map;

uniform vec3 sun_direction;
uniform vec3 sun_color;
uniform vec3 sky_ambient;
uniform vec3 ground_ambient;
uniform vec3 camera_position;
uniform vec4 fog_color;
uniform vec2 fog_range;
uniform vec2 shadow_texel;
uniform float specular_strength;
uniform float detail_strength;
uniform float clip_height;

{PACK}
{NOISE}

/// Percentage-closer filtering over a 5x5 grid of taps.
///
/// A 3x3 kernel on a shadow map this size still shows the texel grid on the
/// long shadows a low sun throws; widening the kernel and spreading the taps
/// over a couple of texels each turns that staircase into a soft edge.
float shadow_factor(vec3 surface_normal) {{
    vec3 projected = v_light_space.xyz / v_light_space.w;
    vec2 uv = projected.xy * 0.5 + 0.5;
    float depth = projected.z * 0.5 + 0.5;

    // Outside the shadow map, or past the far plane: fully lit. The baked
    // terrain shadowing covers everything beyond this volume.
    if (uv.x < 0.005 || uv.x > 0.995 || uv.y < 0.005 || uv.y > 0.995 || depth > 1.0) {{
        return 1.0;
    }}

    // A small constant bias is enough now that the lookup is normal-offset.
    float bias = 0.0009;

    float lit = 0.0;
    for (int y = -2; y <= 2; y++) {{
        for (int x = -2; x <= 2; x++) {{
            vec2 tap = uv + vec2(float(x), float(y)) * shadow_texel * 1.6;
            float occluder = unpack_depth(texture2D(shadow_map, tap).rg);
            lit += (depth - bias > occluder) ? 0.0 : 1.0;
        }}
    }}
    lit /= 25.0;

    // Fade the map out at its edges so the boundary of the shadow volume is not
    // a visible line across the ground.
    vec2 edge = abs(uv - 0.5) * 2.0;
    float falloff = 1.0 - smoothstep(0.80, 0.98, max(edge.x, edge.y));
    return mix(1.0, lit, falloff);
}}

void main() {{
    // Clip plane, used by the reflection pass: when the world is drawn from the
    // mirrored camera, anything below the water surface would fold up into the
    // reflection and show through it, so it is thrown away here. GLSL ES 1.00
    // has no `gl_ClipDistance`, so the cut is a discard rather than a real
    // hardware clip. `clip_height` is far below the world for every other pass.
    if (v_world.y < clip_height) {{
        discard;
    }}

    vec3 albedo = v_color.rgb;
    vec3 normal = normalize(v_normal);

    // Baked terrain lighting, defaulting to fully open on non-terrain meshes.
    float sky_visibility = v_baked.x;
    float sun_visibility = v_baked.y;

    // The mesher's own road-corridor material code, packed into the
    // vertex's alpha - see `road_geometry::material_code`'s doc comment for
    // why that channel was free to repurpose and exactly how it is packed.
    // `material < 0.9` is `on_road`'s own test: every non-road vertex (every
    // non-terrain mesh, and ordinary off-road terrain) carries the
    // pre-existing flat `1.0` default here, comfortably clear of the packed
    // range's own `0.0..=0.78`.
    float material = v_color.a;
    bool on_road = material < 0.9;
    float road_class = floor(material / 0.2);
    // `0.9` undoes `material_code`'s own `weight * 0.9` scale - see that
    // function's doc comment on why the band is not used in full, and
    // `0.0`/`1.0` off-road this never reads regardless.
    float road_weight = clamp(fract(material / 0.2) / 0.9, 0.0, 1.0);

    // Procedural detail, faded out with distance so it never shimmers.
    // Faded out well before the detail frequency approaches a pixel, since
    // high-frequency noise on a receding slope aliases into moire stripes.
    float detail_fade = detail_strength * (1.0 - clamp((v_depth - 14.0) / 58.0, 0.0, 1.0));
    if (detail_fade > 0.002) {{
        float albedo_mod;
        vec3 hue;
        float bump_e = 0.22;
        float bump_scale = 0.40;

        if (on_road) {{
            // A road corridor's own grain, switched on `road_class` (the
            // mesher's `ROAD_*` classes - see `road_geometry::albedo_tint`
            // for the same four-way split applied to colour) rather than
            // drawn the same way as open ground: #33's own ask is that
            // gravel, a rock cut, an earth fill and a bridge deck all feel
            // like different surfaces, not just different tints of the same
            // noise.
            float fine = surface_noise(v_world.xz * 2.4) - 0.5;
            float coarse = surface_noise(v_world.xz * 0.30) - 0.5;
            // Deliberately anisotropic (stretched far more along one axis
            // than the other): the mesh carries no lateral offset from the
            // centreline to draw true wheel tracks against (see
            // `road_geometry::material_code`'s own doc comment on why only
            // the cross-section fade made it into the packed channel), so a
            // streaky rather than isotropic field is what stands in for
            // "grooves running with the road" without literally being one.
            float rut = surface_noise(v_world.xz * vec2(0.85, 0.16)) - 0.5;

            // Per-class speckle (fine grain) and patch (coarse blotch)
            // weights - gravel is a fine, even speckle; a cut rock face is
            // coarse and high-contrast; an earth fill is soft; a bridge
            // deck is close to bare.
            float speckle = 0.11;
            float blotch = 0.05;
            if (road_class > 0.5 && road_class < 1.5) {{
                speckle = 0.05;
                blotch = 0.18;
            }} else if (road_class > 1.5 && road_class < 2.5) {{
                speckle = 0.06;
                blotch = 0.08;
            }} else if (road_class > 2.5) {{
                speckle = 0.02;
                blotch = 0.02;
            }}

            // Wheel ruts: the drivable interior (`road_weight` near 1)
            // darkens towards the compacted-looking streaks above. Verge
            // scuff: as `road_weight` fades towards the embankment's outer
            // edge, the grain blends towards the same coarse, low-contrast
            // pattern open ground uses off-road and picks up a slight dusty
            // hue shift - a transition that reads as "mistake" (the issue's
            // own word for it), not a hard material swap.
            float interior = smoothstep(0.5, 1.0, road_weight);
            float verge = 1.0 - smoothstep(0.0, 0.6, road_weight);

            albedo_mod = fine * speckle + coarse * blotch * (0.5 + verge * 0.5)
                       - rut * 0.10 * interior;
            hue = mix(vec3(1.0), vec3(0.93, 0.90, 0.82), verge * 0.55);
            // Noticeably gentler than open ground's own 0.40: a road's
            // subdivided corridor cells (see `subdivide_corridor_cell`) are
            // already smaller than the ordinary grid's, so the same bump
            // strength that reads as fine grain on a big, flat hillside cell
            // instead glints as a field of flat-shaded facets under a high
            // sun here - confirmed by screenshot (`--road-shot`) before this
            // was turned down. A bridge deck (class 3) stays closer to flat
            // still.
            bump_scale = mix(0.16, 0.05, step(2.5, road_class));
        }} else {{
            // Two scales, both subtle. Detail here is meant to give the
            // ground a grain that survives being looked at closely, not to
            // draw a pattern: push either of these much harder and the
            // hillsides read as camouflage.
            float patches = surface_noise(v_world.xz * 0.055) - 0.5;
            float grain = surface_noise(v_world.xz * 1.55) - 0.5;
            albedo_mod = patches * 0.16 + grain * 0.09;
            // A slight hue shift with the patches, so it is not only
            // brightness.
            hue = mix(vec3(1.0), vec3(1.05, 1.01, 0.93), clamp(patches + 0.5, 0.0, 1.0));
        }}

        albedo *= 1.0 + albedo_mod * detail_fade;
        albedo *= mix(vec3(1.0), hue, detail_fade);

        // Perturb the normal from the fine field, which is what makes the
        // surface catch the light unevenly instead of reading as a smooth
        // sheet - the same field whichever branch above just used for
        // albedo, so the bumps a road's grain implies are the same ones
        // that actually catch the light.
        float dx = surface_noise((v_world.xz + vec2(bump_e, 0.0)) * 1.55)
                 - surface_noise((v_world.xz - vec2(bump_e, 0.0)) * 1.55);
        float dz = surface_noise((v_world.xz + vec2(0.0, bump_e)) * 1.55)
                 - surface_noise((v_world.xz - vec2(0.0, bump_e)) * 1.55);
        normal = normalize(normal + vec3(-dx, 0.0, -dz) * bump_scale * detail_fade);
    }}

    vec3 view = normalize(camera_position - v_world);

    // Hemisphere ambient: sky above, warm bounce off the ground below, scaled
    // by how much sky this point can actually see.
    vec3 ambient = mix(ground_ambient, sky_ambient, normal.y * 0.5 + 0.5) * sky_visibility;

    float lambert = max(dot(normal, sun_direction), 0.0);
    // Two shadow sources: the map, for the buggy and the scenery, and the baked
    // horizon march, for the hills. Whichever occludes more wins.
    float shadow = min(shadow_factor(normal), sun_visibility);

    // Blinn-Phong highlight, killed on surfaces facing away from the sun so it
    // cannot glow through geometry.
    vec3 half_vector = normalize(sun_direction + view);
    float specular = pow(max(dot(normal, half_vector), 0.0), 48.0)
                   * specular_strength * step(0.001, lambert);

    vec3 lit = albedo * (ambient + sun_color * lambert * shadow)
             + sun_color * specular * shadow;

    // Emissive surfaces ignore all of that and show their own colour.
    lit = mix(lit, v_color.rgb, v_emissive);

    // Aerial perspective. The haze warms towards the sun, which is what makes
    // distant hills look like they are lit by the same sky as the near ones.
    float fog = clamp((v_depth - fog_range.x) / (fog_range.y - fog_range.x), 0.0, 1.0);
    fog = fog * fog * (3.0 - 2.0 * fog);
    float towards_sun = pow(max(dot(-view, sun_direction), 0.0), 6.0);
    vec3 haze = mix(fog_color.rgb, sun_color, towards_sun * 0.45);

    // A lit surface's own `v_color.a` is data now - the packed road material
    // code decoded above - not a real alpha, so the output here is forced to
    // fully opaque regardless of what it holds. Only an emissive surface
    // (dust, flames) still reads its true alpha for the soft, real
    // transparency those are drawn with - see `effects::billboard_vertex`.
    float out_alpha = mix(1.0, v_color.a, v_emissive);
    gl_FragColor = vec4(mix(lit, haze, fog), out_alpha);
}}"#
    )
}

// ---------------------------------------------------------------------------
// Shadow map
// ---------------------------------------------------------------------------

pub const DEPTH_VERTEX: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
attribute vec4 normal;

uniform mat4 Model;
uniform mat4 Projection;

varying highp float v_depth;

void main() {
    highp vec4 clip = Projection * Model * vec4(position, 1.0);
    // Orthographic projection, so clip.w is 1 and z maps linearly to [-1, 1].
    v_depth = clip.z * 0.5 + 0.5;
    gl_Position = clip;
}"#;

pub fn depth_fragment() -> String {
    format!(
        r#"#version 100
precision highp float;
varying highp float v_depth;
{PACK}
void main() {{
    gl_FragColor = vec4(pack_depth(v_depth), 0.0, 1.0);
}}"#
    )
}

// ---------------------------------------------------------------------------
// Sky
// ---------------------------------------------------------------------------

pub const SKY_VERTEX: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
attribute vec4 normal;

uniform mat4 Model;
uniform mat4 Projection;
uniform vec3 camera_position;

varying highp vec3 v_direction;

void main() {
    // The dome is centred on the camera every frame, so the offset from the
    // camera to the vertex is the view direction.
    v_direction = position - camera_position;
    gl_Position = Projection * Model * vec4(position, 1.0);
}"#;

pub const SKY_FRAGMENT: &str = r#"#version 100
precision highp float;

varying highp vec3 v_direction;

uniform sampler2D Texture;
uniform vec3 sun_direction;
uniform vec3 sun_color;
uniform vec3 zenith_color;
uniform vec4 fog_color;

void main() {
    vec3 direction = normalize(v_direction);
    float height = direction.y;

    // Sky gradient. The exponent compresses the blue into the upper sky and
    // leaves a wide pale band at the horizon, the way haze actually stacks up.
    float t = pow(clamp(height, 0.0, 1.0), 0.42);
    vec3 sky = mix(fog_color.rgb, zenith_color, t);

    // Below the horizon the dome is only ever seen through gaps in the terrain,
    // so it just darkens into the haze.
    sky = mix(sky, fog_color.rgb * 0.75, clamp(-height * 6.0, 0.0, 1.0));

    float towards_sun = max(dot(direction, sun_direction), 0.0);
    // Three nested lobes: a wide atmospheric glow around the sun, a corona
    // that gives it a real apparent size, and a small hard disc at its centre
    // so it reads as a light source and not just a bright smudge.
    sky += sun_color * pow(towards_sun, 6.0) * 0.45;
    sky += sun_color * pow(towards_sun, 120.0) * 1.4;
    sky += sun_color * pow(towards_sun, 900.0) * 4.5;
    sky += sun_color * pow(towards_sun, 4000.0) * 9.0;

    gl_FragColor = vec4(sky, 1.0);
}"#;

// ---------------------------------------------------------------------------
// Water
// ---------------------------------------------------------------------------
//
// The target is the water of Far Cry 1: a real planar reflection of the world
// rather than a sky stand-in, two scrolling bump layers riding on top of the
// swell, a Fresnel blend from reflection at grazing angles to the water body
// looking straight down, and a hard sun glint. The one piece of that setup this
// does not have is a refraction render target - there is no second copy of the
// scene to sample - so the view *into* the water is still the analytic
// depth-tinted body colour, wobbled by the same ripple normal a refraction
// lookup would have been distorted by.

/// Sums three travelling sine waves and returns both the height offset and the
/// surface normal. Shared by the vertex and fragment stages so the displaced
/// geometry and the lighting agree.
const WAVES: &str = r#"
uniform float time;

const vec2 WAVE_A = vec2(1.00, 0.30);
const vec2 WAVE_B = vec2(-0.55, 0.85);
const vec2 WAVE_C = vec2(0.35, -0.95);

float wave_height(vec2 p) {
    float h = 0.0;
    h += sin(dot(p, WAVE_A) * 0.085 + time * 1.30) * 0.55;
    h += sin(dot(p, WAVE_B) * 0.190 + time * 1.85) * 0.26;
    h += sin(dot(p, WAVE_C) * 0.410 + time * 2.60) * 0.11;
    return h;
}

vec3 wave_normal(vec2 p) {
    // Analytic derivatives of the sum above, assembled into a surface normal.
    float dx = 0.0;
    float dz = 0.0;
    float ca = cos(dot(p, WAVE_A) * 0.085 + time * 1.30) * 0.55 * 0.085;
    float cb = cos(dot(p, WAVE_B) * 0.190 + time * 1.85) * 0.26 * 0.190;
    float cc = cos(dot(p, WAVE_C) * 0.410 + time * 2.60) * 0.11 * 0.410;
    dx = ca * WAVE_A.x + cb * WAVE_B.x + cc * WAVE_C.x;
    dz = ca * WAVE_A.y + cb * WAVE_B.y + cc * WAVE_C.y;
    return normalize(vec3(-dx, 1.0, -dz));
}
"#;

pub fn water_vertex() -> String {
    format!(
        r#"#version 100
precision highp float;

attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
attribute vec4 normal;

uniform mat4 Model;
uniform mat4 Projection;

varying highp vec3 v_world;
varying highp vec3 v_plane;
varying highp float v_depth;
varying highp float v_seabed;

{WAVES}

void main() {{
    highp vec4 world = Model * vec4(position, 1.0);
    // The ground height under this vertex is baked into the mesh, and drives the
    // shallow-water fade at the shoreline.
    v_seabed = normal.w;
    // The grid sits flat on the water plane before the waves lift it, so this is
    // the fragment's footprint on the plane the reflection was mirrored in.
    v_plane = world.xyz;
    world.y += wave_height(world.xz);
    v_world = world.xyz;

    highp vec4 clip = Projection * world;
    v_depth = clip.w;
    gl_Position = clip;
}}"#
    )
}

pub fn water_fragment() -> String {
    format!(
        r#"#version 100
precision highp float;

varying highp vec3 v_world;
varying highp vec3 v_plane;
varying highp float v_depth;
varying highp float v_seabed;

uniform sampler2D Texture;
// The world rendered from the camera mirrored in the water plane.
uniform sampler2D reflection;
// The camera matrix that buffer was rendered with, for projecting a bent
// reflection ray back onto it.
uniform mat4 view_projection;
uniform vec3 sun_direction;
uniform vec3 sun_color;
uniform vec3 zenith_color;
uniform vec4 fog_color;
uniform vec3 camera_position;
uniform vec2 fog_range;
uniform vec3 shallow_color;
uniform vec3 deep_color;
// 1 when the reflection pass ran this frame, 0 when it could not, in which case
// the shader falls back to the sky gradient it used before.
uniform float reflection_amount;
// How far a bent reflection ray is followed before being projected back, in
// metres. Stands in for the distance to whatever is being reflected.
uniform float reflection_reach;

{WAVES}
{NOISE}

// The fine ripple, as a slope in world space.
//
// Two noise fields scrolling across each other at different scales, rates and
// directions - the procedural stand-in for the pair of animated bump maps the
// look is borrowed from. One layer alone reads as a repeating pattern being
// dragged across the lake; two crossing layers do not.
vec2 ripple_slope(vec2 p) {{
    vec2 a = p * 0.85 + vec2(time * 0.055, time * 0.032);
    vec2 b = p * 2.30 - vec2(time * 0.042, time * 0.071);
    float e = 0.09;

    float ax = surface_noise(a + vec2(e, 0.0)) - surface_noise(a - vec2(e, 0.0));
    float az = surface_noise(a + vec2(0.0, e)) - surface_noise(a - vec2(0.0, e));
    float bx = surface_noise(b + vec2(e, 0.0)) - surface_noise(b - vec2(e, 0.0));
    float bz = surface_noise(b + vec2(0.0, e)) - surface_noise(b - vec2(0.0, e));

    return vec2(ax, az) * 0.62 + vec2(bx, bz) * 0.38;
}}

void main() {{
    // The ripple has to fade out with distance or it aliases into a shimmering
    // mess long before the fog would have hidden it. Tuned against a chase
    // camera sitting a couple of metres off the water, where "close" tops out
    // around 20-30m of lake ahead of the buggy: a camera looking down on the
    // same lake from height sees most of it at exactly the depths this used
    // to call still-close, so the whole visible sheet of water shimmered as
    // the view panned. Fading sooner keeps the foam and the underwater tint
    // it feeds looking the same from the ground, at the cost of a little
    // detail past the first couple of car-lengths.
    float detail = 1.0 - smoothstep(20.0, 110.0, v_depth);

    vec2 slope = ripple_slope(v_world.xz) * detail;
    vec3 swell = wave_normal(v_world.xz);
    vec3 ripple = vec3(-slope.x, 0.0, -slope.y);

    // Two normals off the same surface. The highlight wants every last capillary
    // ripple - that is where the glitter comes from. The reflection wants far
    // less of them: a mirror bent by all of it stops being a mirror and becomes
    // noise, and the reflected world no longer holds together as you drive past.
    vec3 chop = normalize(swell + ripple * 2.60);
    vec3 sheen = normalize(swell + ripple * 0.55);

    vec3 view = normalize(camera_position - v_world);

    // --- What is under the surface -----------------------------------------

    // Deeper water is darker and less transparent. Nudging the depth read with
    // the ripple slope is what a refraction lookup would have done for free:
    // the seabed seen through the surface wobbles instead of sitting still.
    float depth_below = clamp((v_world.y - v_seabed) / 9.0 + slope.x * 0.55, 0.0, 1.0);
    vec3 body = mix(shallow_color, deep_color, depth_below);
    // Light scattering back up out of the shallows, which is what keeps the
    // edges of a lake green rather than simply pale.
    body += shallow_color * pow(1.0 - depth_below, 3.0) * 0.30;

    // --- What is on top of it ----------------------------------------------

    // Planar reflection.
    //
    // The buffer was rendered with the camera matrix `view_projection * R`,
    // where R mirrors the world in the water plane. So the point the reflected
    // ray lands on, `v_plane + bounce * reach`, sits in that buffer wherever
    // `view_projection * R` puts it - and since R leaves `v_plane` alone and
    // only flips the ray's vertical component, that is this: walk the *mirrored*
    // ray out from the fragment's footprint on the plane, and project the result
    // with the ordinary camera.
    //
    // Anchoring to `v_plane`, the undisplaced footprint, rather than to the
    // wave-lifted surface is what keeps the reflected world still: the mirror
    // identity only holds for points on the plane, and looking up at the
    // displaced position instead ties the reflection to the swell.
    //
    // On flat water the mirrored ray is exactly the view ray continued, so the
    // lookup lands back on the fragment's own screen position whatever `reach`
    // is - the reflection is then the exact mirror, and `reach` only ever
    // scales how far the ripples bend it away from that.
    vec3 bounce = reflect(-view, sheen);
    vec3 probe = v_plane + vec3(bounce.x, -bounce.y, bounce.z) * reflection_reach;
    vec4 lookup = view_projection * vec4(probe, 1.0);
    vec2 uv = lookup.xy / lookup.w * 0.5 + 0.5;

    // Past the edge of the buffer there is nothing to reflect, so fade back to
    // the sky instead of smearing the border pixel out across the water. The
    // test is how far the sample fell *outside*, not how close it sits to the
    // border: fading on proximity to the edge instead strips the reflection off
    // a wide band down every side of the frame, where the water is perfectly
    // reflective and the buffer has the content to prove it.
    vec2 over = max(-uv, uv - vec2(1.0));
    float outside = max(max(over.x, over.y), 0.0);
    float usable = (1.0 - smoothstep(0.0, 0.03, outside))
                 * step(0.0, lookup.w) * reflection_amount;

    vec3 mirrored = texture2D(reflection, clamp(uv, vec2(0.001), vec2(0.999))).rgb;

    // Fallback: the same sky gradient the dome draws, along the reflected ray.
    vec3 sky = mix(fog_color.rgb, zenith_color, pow(clamp(bounce.y, 0.0, 1.0), 0.42));
    sky += sun_color * pow(max(dot(bounce, sun_direction), 0.0), 8.0) * 0.35;

    vec3 mirror = mix(sky, mirrored, usable);

    // Schlick's approximation: glancing angles reflect the world, steep angles
    // look into the water.
    float fresnel = 0.02 + 0.98 * pow(1.0 - max(dot(sheen, view), 0.0), 5.0);

    // Two specular lobes. The tight one is the sun's disc sitting on the water;
    // the broad one is the sheen around it that stops the glint reading as a
    // single hot pixel crawling over the waves.
    vec3 half_vector = normalize(sun_direction + view);
    float ndoth = max(dot(chop, half_vector), 0.0);
    float glint = pow(ndoth, 420.0) * 2.6 + pow(ndoth, 48.0) * 0.09;

    vec3 colour = mix(body, mirror, fresnel) + sun_color * glint;

    // Foam where the water thins out over the seabed, broken up by drifting
    // noise so the waterline is a ragged edge rather than a contour line.
    //
    // This reads `v_plane`, the undisplaced footprint, rather than `v_world`:
    // depth over the seabed is a structural property of the lake bed and
    // should not include the wave lift. It is a small offset almost
    // everywhere `depth_below` uses it too, but shallow water divides by a
    // much narrower range here, so the same wave bobbing that is negligible
    // in deep water was swinging shallowness across the foam threshold every
    // cycle and pulsing the shoreline foam in time with the swell.
    float shallowness = 1.0 - clamp((v_plane.y - v_seabed) / 1.6, 0.0, 1.0);
    // Single octave, not `surface_noise`'s three: that function scales its
    // second and third octaves' input by 2.17x and 4.61x before sampling, and
    // the scrolling time offset is added *before* that scaling, so it gets
    // multiplied along with the spatial frequency. The fine octaves were
    // therefore cycling 2-5x faster in time than the base one, layering a
    // fast flicker on top of the intended slow drift - confirmed by capture,
    // where the foam's extent visibly pulsed with the camera not moving at
    // all. One octave drifts at the one rate it is actually scrolled at.
    float froth = value_noise(v_world.xz * 0.75 + vec2(time * 0.09, -time * 0.06));
    // Fades the animation out with distance for the same reason `detail`
    // does above: unfiltered, it aliases into a shimmer long before the fog
    // would hide it. `shallowness` alone still places the foam edge.
    froth = mix(0.5, froth, detail);
    float foam = smoothstep(0.62, 1.0, shallowness * (0.45 + froth * 0.90));
    colour = mix(colour, vec3(0.90, 0.95, 0.97), foam * 0.75);

    float fog = clamp((v_depth - fog_range.x) / (fog_range.y - fog_range.x), 0.0, 1.0);
    fog = fog * fog * (3.0 - 2.0 * fog);
    colour = mix(colour, fog_color.rgb, fog);

    // Fade out over shallows so the shoreline is a wet edge, not a cut line.
    // Foam is opaque: spray sits on the water rather than in it. Same reason
    // as `shallowness` above for reading `v_plane` instead of `v_world`: the
    // wet edge should track the lake bed, not bob with the waves.
    float shore = clamp((v_plane.y - v_seabed) / 1.2, 0.0, 1.0);
    float alpha = mix(0.35, 0.93, shore) * (1.0 - fog * 0.4) + fog * 0.6;
    gl_FragColor = vec4(colour, max(alpha, foam));
}}"#
    )
}

// ---------------------------------------------------------------------------
// Post processing
// ---------------------------------------------------------------------------

/// Vertex stage shared by every full-screen pass.
///
/// These passes are issued through macroquad's 2D path (`draw_texture_ex`), so
/// the incoming geometry is a screen-space quad and `Projection` is the 2D
/// camera matrix. Only the UV is carried through.
pub const POST_VERTEX: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;

uniform mat4 Model;
uniform mat4 Projection;

varying lowp vec2 v_uv;

void main() {
    v_uv = texcoord;
    gl_Position = Projection * Model * vec4(position, 1.0);
}"#;

/// Isolates the parts of the frame bright enough to bloom.
pub const BRIGHT_FRAGMENT: &str = r#"#version 100
precision highp float;
varying lowp vec2 v_uv;

uniform sampler2D Texture;
uniform float threshold;

void main() {
    vec3 colour = texture2D(Texture, v_uv).rgb;
    float luma = dot(colour, vec3(0.2126, 0.7152, 0.0722));
    // Soft knee: fade in over the octave above the threshold instead of
    // clipping, so a highlight drifting past it does not pop.
    float weight = clamp((luma - threshold) / max(threshold, 0.001), 0.0, 1.0);
    gl_FragColor = vec4(colour * weight * weight, 1.0);
}"#;

/// One half of a separable Gaussian blur. `direction` selects the axis.
pub const BLUR_FRAGMENT: &str = r#"#version 100
precision highp float;
varying lowp vec2 v_uv;

uniform sampler2D Texture;
uniform vec2 direction;

void main() {
    // Nine-tap Gaussian, weights from the binomial row for sigma ~ 2.
    const float w0 = 0.2270270270;
    const float w1 = 0.1945945946;
    const float w2 = 0.1216216216;
    const float w3 = 0.0540540541;
    const float w4 = 0.0162162162;

    vec3 sum = texture2D(Texture, v_uv).rgb * w0;
    sum += texture2D(Texture, v_uv + direction * 1.0).rgb * w1;
    sum += texture2D(Texture, v_uv - direction * 1.0).rgb * w1;
    sum += texture2D(Texture, v_uv + direction * 2.0).rgb * w2;
    sum += texture2D(Texture, v_uv - direction * 2.0).rgb * w2;
    sum += texture2D(Texture, v_uv + direction * 3.0).rgb * w3;
    sum += texture2D(Texture, v_uv - direction * 3.0).rgb * w3;
    sum += texture2D(Texture, v_uv + direction * 4.0).rgb * w4;
    sum += texture2D(Texture, v_uv - direction * 4.0).rgb * w4;

    gl_FragColor = vec4(sum, 1.0);
}"#;

/// Final composite: radial speed blur, bloom, tone mapping, vignette.
pub const COMPOSITE_FRAGMENT: &str = r#"#version 100
precision highp float;
varying lowp vec2 v_uv;

uniform sampler2D Texture;
uniform sampler2D bloom;

uniform float bloom_strength;
uniform float speed_blur;
uniform float vignette_strength;
uniform float exposure;
uniform float saturation;

/// Narkowicz's fit of the ACES filmic curve. Rolls highlights off smoothly
/// instead of clipping them, which is what stops a bright sky from turning into
/// a flat white sheet.
vec3 tonemap(vec3 x) {
    const float a = 2.51;
    const float b = 0.03;
    const float c = 2.43;
    const float d = 0.59;
    const float e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), 0.0, 1.0);
}

void main() {
    vec2 centre = vec2(0.5, 0.5);
    vec2 offset = v_uv - centre;

    vec3 colour = texture2D(Texture, v_uv).rgb;

    // Radial blur that grows with speed: six taps pulled towards the centre of
    // the screen, which reads as the world rushing past.
    if (speed_blur > 0.001) {
        vec3 streak = colour;
        for (int i = 1; i <= 6; i++) {
            float scale = 1.0 - float(i) * 0.004 * speed_blur;
            streak += texture2D(Texture, centre + offset * scale).rgb;
        }
        // Leave the middle of the screen sharp; the buggy lives there.
        float edge = smoothstep(0.05, 0.45, length(offset));
        colour = mix(colour, streak / 7.0, edge * clamp(speed_blur, 0.0, 1.0));
    }

    colour += texture2D(bloom, v_uv).rgb * bloom_strength;
    colour = tonemap(colour * exposure);

    // Tone mapping desaturates as it rolls off; pull some of that back so the
    // grass and sky keep their colour instead of drifting towards grey.
    float luma = dot(colour, vec3(0.2126, 0.7152, 0.0722));
    colour = clamp(mix(vec3(luma), colour, saturation), 0.0, 1.0);

    // Vignette, applied after tone mapping so it darkens the final image rather
    // than shifting where the highlights roll off.
    float vignette = 1.0 - vignette_strength * dot(offset, offset) * 2.4;
    colour *= clamp(vignette, 0.0, 1.0);

    gl_FragColor = vec4(colour, 1.0);
}"#;
