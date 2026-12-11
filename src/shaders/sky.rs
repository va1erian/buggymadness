//! Sky dome shader.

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
    // On the far plane: the dome is drawn after the solid world, and only
    // where nothing else has been.
    gl_Position.z = gl_Position.w;
}"#;

pub const SKY_FRAGMENT: &str = r#"#version 100
precision highp float;

varying highp vec3 v_direction;

uniform sampler2D Texture;
uniform vec3 sun_direction;
uniform vec3 sun_color;
uniform vec3 zenith_color;
uniform vec4 fog_color;
// `0` by day to `1` in full night: the stars come out, and the disc - the
// moon's by night - throws less glare.
uniform float night;

/// A star field: one cell in seventy of a grid over the dome holds a point,
/// at a hashed spot in it and a hashed brightness.
float stars(vec3 direction) {
    vec3 p = direction * 220.0;
    vec3 cell = floor(p);
    float h = fract(sin(dot(cell, vec3(12.9898, 78.233, 37.719))) * 43758.5453);
    if (h < 0.986) {
        return 0.0;
    }
    vec3 jitter = vec3(fract(h * 13.1), fract(h * 71.7), fract(h * 37.3)) - 0.5;
    float d = length(p - (cell + 0.5 + jitter * 0.6));
    return smoothstep(0.4, 0.0, d) * (h - 0.986) / 0.014;
}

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
    // The moon has no glow to speak of, only a halo.
    float glare = 1.0 - 0.8 * night;
    sky += sun_color * pow(towards_sun, 6.0) * 0.45 * glare;
    sky += sun_color * pow(towards_sun, 120.0) * 1.4 * glare;
    sky += sun_color * pow(towards_sun, 900.0) * 4.5;
    sky += sun_color * pow(towards_sun, 4000.0) * 9.0;

    // Fading out into the haze at the horizon.
    if (night > 0.001 && height > 0.0) {
        sky += vec3(0.9, 0.95, 1.1) * stars(direction)
             * 0.5 * night * smoothstep(0.0, 0.25, height);
    }

    gl_FragColor = vec4(sky, 1.0);
}"#;
