//! The world shader's lamp lighting: the light grid's lamps and the cars' headlights.

/// One light on a surface at `p` facing `n`, from `to` (the light minus
/// `p`): inverse square at `falloff`, eased to nothing at `reach`. No
/// shadows: a lamp's reach is kept short instead.
const POINT: &str = r#"
float point_light(vec3 to, vec3 n, float reach, float falloff) {
    float d2 = max(dot(to, to), 0.01);
    float edge = clamp(1.0 - d2 / (reach * reach), 0.0, 1.0);
    float facing = max(dot(n, to * inversesqrt(d2)), 0.0);
    return facing * edge * edge / (1.0 + d2 * falloff);
}
"#;

/// The light of the cars' headlights (`lights::Beams`) on a surface:
/// `beam_pos` holds each one's position and reach, `beam_colour` its
/// colour times its power and how fast that falls off, `beam_aim` its
/// direction and the cosine of its cone, and `beam_count` how many are in
/// use. Only the first `slots` are read, however many the arrays hold,
/// which a tier sets at build time - see `gfx::Tier::beam_slots`.
pub(super) fn beams(slots: usize) -> String {
    let max = crate::lights::BEAM_SLOTS;
    format!(
        r#"{POINT}
uniform vec4 beam_pos[{max}];
uniform vec4 beam_colour[{max}];
uniform vec4 beam_aim[{max}];
uniform float beam_count;

vec3 beam_light(vec3 p, vec3 n) {{
    vec3 sum = vec3(0.0);
    for (int i = 0; i < {slots}; i++) {{
        if (float(i) >= beam_count) {{
            break;
        }}
        vec3 to = beam_pos[i].xyz - p;
        // The cone, soft at its rim.
        vec4 aim = beam_aim[i];
        float cone = smoothstep(aim.w, aim.w + 0.08, dot(aim.xyz, -normalize(to)));
        sum += beam_colour[i].rgb * cone * point_light(to, n, beam_pos[i].w, beam_colour[i].w);
    }}
    return sum;
}}
"#
    )
}

/// The light of every lamp on a surface, from the grid of cells round the
/// camera that lists the lamps reaching each one (`lightgrid`, which says
/// how a lamp is packed): `lamp_grid` the texture, `lamp_grid_origin` the
/// world `x, z` of its first cell's corner. A pixel reads only its own
/// cell's lamps, `slots` at most (`gfx::Tier::grid_slots`), stopping at
/// the first empty one. Switched lamps are as bright as `lamps_on` lets
/// them be; all of it fades out towards the grid's edge, so the grid
/// moving under the camera cannot be seen.
pub(super) fn lamp_grid(slots: usize) -> String {
    use crate::lightgrid::*;
    let f = |v: f32| format!("{v:.1}");
    let (cells, cell, offset) = (f(CELLS as f32), f(CELL), f(OFFSET_RANGE));
    let (base, range) = (f(HEIGHT_BASE), f(HEIGHT_RANGE));
    let (power, reach, falloff) = (f(POWER_RANGE), f(REACH_RANGE), FALLOFF);
    let (fade_from, fade_to) = (f(FADE_FROM), f(FADE_TO));
    let rows = f((CELLS * slots) as f32);
    format!(
        r#"
uniform sampler2D lamp_grid;
uniform vec2 lamp_grid_origin;

vec3 grid_light(vec3 p, vec3 n) {{
    float far = 1.0 - smoothstep({fade_from}, {fade_to}, distance(p.xz, camera_position.xz));
    vec2 c = floor((p.xz - lamp_grid_origin) / {cell});
    if (far <= 0.0 || min(c.x, c.y) < 0.0 || max(c.x, c.y) >= {cells}) {{
        return vec3(0.0);
    }}
    vec2 centre = lamp_grid_origin + (c + 0.5) * {cell};
    vec2 texel = vec2(1.0 / ({cells} * 2.0), 1.0 / {rows});
    vec3 sum = vec3(0.0);
    for (int k = 0; k < {slots}; k++) {{
        vec2 uv = (vec2(c.x * 2.0, c.y * {slots}.0 + float(k)) + 0.5) * texel;
        vec4 light = texture2D(lamp_grid, uv + vec2(texel.x, 0.0));
        float code = floor(light.a * 255.0 + 0.5);
        if (code < 0.5) {{
            break;
        }}
        vec4 at = texture2D(lamp_grid, uv);
        float switched = step(127.5, code);
        float reach = (code - 128.0 * switched) / 127.0 * {reach};
        float height = (floor(at.b * 255.0 + 0.5) * 256.0 + floor(at.a * 255.0 + 0.5)) / 65535.0;
        vec3 pos = vec3(centre.x + (at.r - 0.5) * (2.0 * {offset}),
                        {base} + height * {range},
                        centre.y + (at.g - 0.5) * (2.0 * {offset}));
        vec3 colour = light.rgb * light.rgb * ({power} * mix(1.0, lamps_on, switched));
        sum += colour * point_light(pos - p, n, reach, {falloff:?});
    }}
    return sum * far;
}}
"#
    )
}
