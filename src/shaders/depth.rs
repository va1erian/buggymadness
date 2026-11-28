//! Shadow-map depth pass.

use super::*;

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
