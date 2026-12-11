//! The world shader's lamp lighting: point lights, eased to nothing at their reach.

/// The light of the lamps nearest the camera (`lights::Lamps`) on a
/// surface: `lamp_pos` holds each one's position and reach, `lamp_colour`
/// its colour times its power, and `lamp_count` how many are in use. Only
/// the first `slots` are read, however many the arrays hold, which a
/// tier sets at build time - see `gfx::Tier::lamp_slots`. No shadows: a
/// lamp's reach is kept short instead.
pub(super) fn lamps(slots: usize) -> String {
    let max = crate::lights::LAMP_SLOTS;
    format!(
        r#"
uniform vec4 lamp_pos[{max}];
uniform vec4 lamp_colour[{max}];
uniform float lamp_count;

vec3 lamp_light(vec3 p, vec3 n) {{
    vec3 sum = vec3(0.0);
    for (int i = 0; i < {slots}; i++) {{
        if (float(i) >= lamp_count) {{
            break;
        }}
        vec3 to = lamp_pos[i].xyz - p;
        float d2 = max(dot(to, to), 0.01);
        float reach = lamp_pos[i].w;
        // Inverse square, eased to nothing at the lamp's reach.
        float edge = clamp(1.0 - d2 / (reach * reach), 0.0, 1.0);
        float facing = max(dot(n, to * inversesqrt(d2)), 0.0);
        sum += lamp_colour[i].rgb * (facing * edge * edge / (1.0 + d2 * 0.08));
    }}
    return sum;
}}
"#
    )
}
