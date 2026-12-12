//! Running water: the rivers' surface, scrolled downstream at their own pace.

use super::*;

// ---------------------------------------------------------------------------
// Rivers
// ---------------------------------------------------------------------------
//
// A river's mesh is baked once per world (`gfx::rivers`): a strip down each
// river at its water's height, with every vertex carrying where it is in the
// river's own frame. The lake's planar reflection only holds at the lake's
// level, so a river reflects the sky instead; what makes it read as a river
// is that everything on it moves downstream.
//
// The ripple pattern is sampled in *travel time* - the seconds the water
// takes to reach a point from its source, baked per vertex - minus the
// clock. A feature of the pattern then sits at a fixed travel time ahead of
// the clock, so it moves exactly as fast as the water does wherever it is:
// stretched into streaks down a fast run, bunched up in a slow pool. Scrolled
// by `time * speed` instead, a river whose speed changed along it would
// shear its pattern further every second without end.
//
// Vertex conventions:
// - `texcoord.x`: travel time from the source, in seconds.
// - `texcoord.y`: across the river, in metres from its centreline.
// - `color0`: `r` the current's speed over 5 m/s, `g` how steeply the
//   surface falls (rapids), `b` the half-width over 20 m, `a` how much of
//   the water to draw (faded out where a river runs into a lake or another
//   river, whose own surface carries on).
// - `normal.xz`: the unit direction the water runs; `normal.w` the ground
//   under the water (the bed, or the natural ground under a bridge);
//   `normal.y` is `1` on a cave's underground pool (`gfx::pools`), which
//   sees no sky and no sun, `0` on a river.

pub fn river_vertex() -> String {
    r#"#version 100
precision highp float;

attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
attribute vec4 normal;

uniform mat4 Model;
uniform mat4 Projection;

varying highp vec3 v_world;
varying highp vec2 v_river;
varying highp vec2 v_flow;
varying highp float v_depth;
varying highp float v_bed;
varying lowp float v_under;
varying lowp vec4 v_state;

void main() {
    highp vec4 world = Model * vec4(position, 1.0);
    v_world = world.xyz;
    v_river = texcoord;
    v_flow = normal.xz;
    v_bed = normal.w;
    v_under = normal.y;
    v_state = color0;
    highp vec4 clip = Projection * world;
    v_depth = clip.w;
    gl_Position = clip;
}"#
    .to_string()
}

pub fn river_fragment() -> String {
    format!(
        r#"#version 100
precision highp float;

varying highp vec3 v_world;
varying highp vec2 v_river;
varying highp vec2 v_flow;
varying highp float v_depth;
varying highp float v_bed;
varying lowp float v_under;
varying lowp vec4 v_state;

uniform sampler2D Texture;
uniform float time;
uniform vec3 sun_direction;
uniform vec3 sun_color;
uniform vec3 zenith_color;
uniform vec4 fog_color;
uniform vec3 camera_position;
uniform vec2 fog_range;
uniform vec3 shallow_color;
uniform vec3 deep_color;
// How bright the light the water is seen by is, over midday's
// (`SkyPalette::unlit`): the body and the foam are colours, which the
// night darkens; the sky and the sun it mirrors darken by themselves.
uniform float light;

{NOISE}
{AERIAL}

// Metres of pattern per second of travel time: how long a ripple reads at
// a current of this speed.
const float PATTERN_SPEED = 1.6;

// The ripple's slope in the river's own frame (`x` downstream, `y` across),
// from two layers drifting at slightly different rates so the surface boils
// rather than sliding past as one sheet.
vec2 ripple_slope(vec2 river, float rapids, float clock) {{
    float downstream = (river.x - clock) * PATTERN_SPEED;
    vec2 a = vec2(downstream, river.y) * vec2(0.55, 0.8);
    vec2 b = vec2(downstream * 1.9 + clock * 0.35 + 17.0, river.y * 1.7) * 1.15;
    float e = 0.08;
    float ax = surface_noise(a + vec2(e, 0.0)) - surface_noise(a - vec2(e, 0.0));
    float ay = surface_noise(a + vec2(0.0, e)) - surface_noise(a - vec2(0.0, e));
    float bx = value_noise(b + vec2(e, 0.0)) - value_noise(b - vec2(e, 0.0));
    float by = value_noise(b + vec2(0.0, e)) - value_noise(b - vec2(0.0, e));
    return (vec2(ax, ay) * 0.7 + vec2(bx, by) * 0.45) * (1.0 + rapids * 1.6);
}}

void main() {{
    float depth = v_world.y - v_bed;
    // The mesh reaches a little past the banks; the water stops where the
    // ground comes up through it.
    if (depth < 0.0 || v_state.a < 0.01) {{
        discard;
    }}

    // A still pool's ripples drift on a slow clock, its travel time
    // counting metres rather than seconds.
    float clock = time * (1.0 - 0.92 * v_under);
    float speed = v_state.r * 5.0;
    float rapids = v_state.g;
    float half_width = max(v_state.b * 20.0, 0.5);
    float across = abs(v_river.y) / half_width;

    float detail = 1.0 - smoothstep(25.0, 140.0, v_depth);
    vec2 slope = ripple_slope(v_river, rapids, clock) * detail;
    // Into the world: downstream along the flow, across to its left.
    vec2 flow = normalize(v_flow);
    vec2 left = vec2(-flow.y, flow.x);
    vec2 world_slope = flow * slope.x + left * slope.y;
    vec3 ripple = vec3(-world_slope.x, 0.0, -world_slope.y);
    vec3 chop = normalize(vec3(0.0, 1.0, 0.0) + ripple * 2.2);
    vec3 sheen = normalize(vec3(0.0, 1.0, 0.0) + ripple * 0.7);

    vec3 view = normalize(camera_position - v_world);

    // The water body, darker as it deepens; a river is shallow and runs over
    // gravel, so it never gets as dark as a lake.
    // As deep as the river was cut, not as the coarse bed reads back.
    float cut = (0.45 + half_width * 0.09) * (1.0 - across * across);
    float deepness = clamp(max(depth, cut) / 3.5 + slope.x * 0.4 * (1.0 - 0.8 * v_under), 0.0, 1.0);
    vec3 body = mix(shallow_color * 1.05, deep_color * 1.3, deepness);
    body += shallow_color * pow(1.0 - deepness, 3.0) * 0.25;
    // Underground there is no hour: only open water takes the night.
    float daylight = mix(light, 1.0, v_under);
    body *= daylight;

    // The sky along the reflected ray, as the dome draws it.
    vec3 bounce = reflect(-view, sheen);
    vec3 sky = mix(fog_color.rgb, zenith_color, pow(clamp(bounce.y, 0.0, 1.0), 0.42));
    sky += sun_color * pow(max(dot(bounce, sun_direction), 0.0), 8.0) * 0.35;
    float fresnel = 0.03 + 0.97 * pow(1.0 - max(dot(sheen, view), 0.0), 5.0);

    vec3 half_vector = normalize(sun_direction + view);
    float ndoth = max(dot(chop, half_vector), 0.0);
    float glint = pow(ndoth, 300.0) * 2.0 + pow(ndoth, 40.0) * 0.08;

    // Underground there is no sky to reflect and no sun to glint: only the
    // dark water, faintly lit.
    float open_air = 1.0 - v_under;
    sky *= open_air;
    glint *= open_air;
    body *= 1.0 - 0.75 * v_under;
    vec3 colour = mix(body, sky, fresnel) + sun_color * glint;

    // White water: streaks carried downstream wherever the river runs fast
    // or falls, and a fringe where it laps at the banks and thins out.
    float downstream = (v_river.x - clock) * PATTERN_SPEED;
    float streak = value_noise(vec2(downstream * 0.45, v_river.y * 1.9));
    float churn = value_noise(vec2(downstream * 1.3 + 5.0, v_river.y * 3.1));
    float white = smoothstep(0.62, 0.98, streak * (0.3 + rapids * 0.8 + speed * 0.06))
                + smoothstep(0.82, 1.0, churn) * rapids * 0.7;
    // The bed is carved on a 4 m grid, so a brook's comes out shallower than
    // it was cut: only the last few centimetres at the very edge lap white.
    float shallow = (1.0 - clamp(depth / 0.1, 0.0, 1.0)) * smoothstep(0.6, 0.9, across);
    float bank = smoothstep(0.85, 1.0, across) * (0.3 + churn * 0.5);
    float foam = clamp(white * detail + max(shallow, bank) * (0.25 + churn * 0.35), 0.0, 1.0);
    foam *= 1.0 - 0.8 * v_under;
    colour = mix(colour, vec3(0.88, 0.93, 0.95) * daylight, foam * 0.7);

    vec4 aerial = aerial_perspective(v_depth, v_world, camera_position, view,
                                     fog_range, fog_color.rgb, sun_direction, sun_color);
    colour = mix(colour, aerial.rgb, aerial.a);

    // A wet edge rather than a cut line where the water meets its banks.
    float edge = clamp(max(depth, cut * 0.5) / 0.5, 0.0, 1.0);
    float alpha = mix(0.45, 0.9, edge) * (1.0 - aerial.a * 0.4) + aerial.a * 0.6;
    alpha = max(alpha, foam * 0.85) * v_state.a;
    // Underground the pool is near enough opaque, and its own dark body.
    colour = mix(colour, body, 0.85 * v_under);
    alpha = mix(alpha, 0.94, v_under);
    gl_FragColor = vec4(colour, alpha);
}}"#
    )
}
