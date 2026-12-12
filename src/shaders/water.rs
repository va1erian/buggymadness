//! Water surface shader with planar reflection.

use super::*;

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
// The near water grid: its centre in `xy`, half its side in `z`.
uniform vec3 grid_box;
// `1` while the far sheet is drawn - see `gfx::meshes::far_water_sheet`.
uniform float far_sheet;

// How far the swell has died away at `p`: none near the camera, all of it
// by the near grid's edge, so the grid meets the flat far sheet without a
// step. The waves are under a metre; from 300 m off nobody sees them go.
float calm_at(vec2 p) {
    vec2 off = abs(p - grid_box.xy);
    float edge = max(off.x, off.y) / max(grid_box.z, 1.0);
    return max(smoothstep(0.55, 0.95, edge), far_sheet);
}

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
    world.y += wave_height(world.xz) * (1.0 - calm_at(world.xz));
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
// How bright the light the water is seen by is, over midday's
// (`SkyPalette::unlit`): the body and the foam are colours, which the
// night darkens; the sky and the sun it mirrors darken by themselves.
uniform float light;
// 1 when the reflection pass ran this frame, 0 when it could not, in which case
// the shader falls back to the sky gradient it used before.
uniform float reflection_amount;
// How far a bent reflection ray is followed before being projected back, in
// metres. Stands in for the distance to whatever is being reflected.
uniform float reflection_reach;

{WAVES}
{NOISE}
{AERIAL}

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
    // The far sheet only carries water on past the near grid, and only over
    // ground that is under water: its seabed is sampled every 96 m, and the
    // far terrain it lies on is lowered a little at its LOD seam, so without
    // this it would flood the beaches.
    if (far_sheet > 0.5) {{
        vec2 off = abs(v_plane.xz - grid_box.xy);
        if (max(off.x, off.y) < grid_box.z || v_seabed > v_plane.y) {{
            discard;
        }}
    }}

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
    vec3 swell = normalize(mix(wave_normal(v_world.xz), vec3(0.0, 1.0, 0.0), calm_at(v_plane.xz)));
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
    body *= light;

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
    colour = mix(colour, vec3(0.90, 0.95, 0.97) * light, foam * 0.75);

    vec4 aerial = aerial_perspective(v_depth, v_world, camera_position, view,
                                     fog_range, fog_color.rgb, sun_direction, sun_color);
    float fog = aerial.a;
    colour = mix(colour, aerial.rgb, fog);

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
