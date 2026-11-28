//! Full-screen post-processing passes: bloom and composite.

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
