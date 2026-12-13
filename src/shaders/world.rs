//! The lit world shader: terrain, roads and scenery.

use super::*;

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
varying highp vec4 v_color;
varying highp vec2 v_baked;
varying highp float v_emissive;
varying highp float v_depth;
varying highp vec4 v_light_space;
varying highp vec2 v_track;
varying highp float v_is_track;
varying highp float v_gloss;

void main() {
    highp vec4 world = Model * vec4(position, 1.0);
    // A race-track vertex flags itself with `normal.w <= -1` and carries
    // its lateral offset and arc length in the texture coordinate instead
    // of baked lighting; its sun visibility rides in `-1 - normal.w`, less
    // two per step (of eight) of shade under a tunnel - see
    // `chunks::corridor::tunnel_vertex` - which takes the sky away too.
    float track = step(normal.w, -0.5);
    v_is_track = track;
    v_track = texcoord;
    float track_code = max(-normal.w - 1.0, 0.0);
    float shade_steps = floor(track_code * 0.5 + 0.001);
    // Deep in a bore the road sees next to no sky: what light it has there
    // comes from the lamps, and the eye opening up must not turn a sky
    // left on into a glow.
    float tunnel = shade_steps / 8.0;
    vec2 track_baked = vec2(1.0 - 0.92 * tunnel, track_code - 2.0 * shade_steps);
    v_baked = mix(texcoord, track_baked, track);
    v_world = world.xyz;
    v_normal = normalize((Model * vec4(normal.xyz, 0.0)).xyz);
    v_emissive = max(normal.w, 0.0);
    // `normal.w` in `(-0.5, 0)` scales the highlight down - `mesh::gloss_flag`
    // - so a tyre can be matte beside glossy paint. Track and emissive
    // vertices keep the full highlight.
    v_gloss = 1.0 - clamp(-normal.w / 0.4, 0.0, 1.0) * (1.0 - track);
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

/// The tests that throw a fragment away: under the waterline in the
/// reflection pass, and where the two terrain rings are cut to fit each
/// other - the far one under the near one, the near one past it.
const DISCARDS: &str = r#"
    // Clip plane, used by the reflection pass: when the world is drawn from the
    // mirrored camera, anything below the water surface would fold up into the
    // reflection and show through it, so it is thrown away here. GLSL ES 1.00
    // has no `gl_ClipDistance`, so the cut is a discard rather than a real
    // hardware clip. `clip_height` is far below the world for every other pass.
    if (v_world.y < clip_height) {
        discard;
    }
    vec2 from_cut = abs(v_world.xz - far_cut.xy);
    float cut_distance = max(from_cut.x, from_cut.y);
    if (cut_distance < far_cut.z || (far_cut.w > 0.0 && cut_distance > far_cut.w)) {
        discard;
    }
"#;

/// [`world_fragment`] without its `discard`s, for geometry that is neither
/// clipped at the waterline nor cut to fit the other terrain ring: all of
/// the main pass but the far ring and the near ring's outermost tiles. A shader that can discard cannot fill the
/// GPU's coarse depth buffer, so nothing it draws hides what is behind it
/// before that is shaded; this one can, and the terrain shader is most of
/// what a handheld's frame costs.
pub fn world_fragment_solid() -> String {
    fragment("")
}

pub fn world_fragment() -> String {
    fragment(DISCARDS)
}

fn fragment(discards: &str) -> String {
    let tier = crate::gfx::tier();
    let lamps = beams(tier.beam_slots()) + &lamp_grid(tier.grid_slots());
    format!(
        r#"#version 100
{DERIVATIVES}
precision highp float;

varying highp vec3 v_world;
varying highp vec3 v_normal;
varying highp vec4 v_color;
varying highp vec2 v_baked;
varying highp float v_emissive;
varying highp float v_depth;
varying highp vec4 v_light_space;
varying highp vec2 v_track;
varying highp float v_is_track;
varying highp float v_gloss;

uniform sampler2D Texture;
uniform sampler2D shadow_map;
uniform sampler2D ground_tex;
uniform sampler2D rock_tex;
uniform sampler2D cave_tex;
uniform float track_start;
uniform vec3 track_grid;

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
// The terrain rings are cut to fit each other, round the centre in `xy`: the
// far ring away inside the square of half-width `z` the near ring covers,
// the near ring away outside the square of half-width `w` where the far ring
// takes over. `0` for no cut.
uniform vec4 far_cut;
// `1` for the towns' buildings, whose vertex alpha is a facade material code
// rather than a road one - see `facade_shade`.
uniform float facade;
// `0` by day to `1` from dusk: street lamps, car lamps and lit windows.
uniform float lamps_on;

{PACK}
{NOISE}
{FILTER}
{AERIAL}
{FACADE}
{CAVE}

/// Asphalt's aggregate at `p`, as a factor on its tone, and the bump it
/// gives where `bumps` - the circuit's surface, and the towns' streets'.
float asphalt_grain(highp vec2 p, bool bumps, out vec2 bump) {{
    float te = 1.0 / 256.0;
    vec2 au = p * (1.0 / 2.4);
    vec4 agg = texture2D(rock_tex, au);
    bump = vec2(0.0);
    if (bumps) {{
        vec4 aggx = texture2D(rock_tex, au + vec2(te, 0.0));
        vec4 aggz = texture2D(rock_tex, au + vec2(0.0, te));
        bump = vec2(aggx.g - agg.g, aggz.g - agg.g) * (256.0 / 2.4) * 0.05;
    }}
    return 0.78 + 0.5 * agg.g;
}}

{SHADOW}
{lamps}

void main() {{{discards}
    // A race-track vertex's colour carries data, not paint (curvature in
    // green, its dirt share in alpha): its plain colour is asphalt blending
    // to earth, which is all a pass without surface detail (the reflection)
    // shows of it.
    vec3 track_base = mix(vec3(0.15, 0.15, 0.16), vec3(0.42, 0.34, 0.24),
                          clamp(v_color.a / 0.85, 0.0, 1.0));
    vec3 base = v_is_track > 0.5 ? track_base : v_color.rgb;
    vec3 albedo = base;
    vec3 normal = normalize(v_normal);

    // Baked terrain lighting, defaulting to fully open on non-terrain meshes.
    float sky_visibility = v_baked.x;
    float sun_visibility = v_baked.y;
    // Cave rock sees no sun, and flags itself with a negative one - see
    // `civil::cave`. Its texture shades the baked lamp light too.
    bool cave = sun_visibility < -0.5;
    sun_visibility = max(sun_visibility, 0.0);
    vec3 glow_tint = vec3(1.0);

    // The mesher's own road-corridor material code, packed into the
    // vertex's alpha - see `road_geometry::material_code`'s doc comment for
    // why that channel was free to repurpose and exactly how it is packed.
    // `material < 0.9` is `on_road`'s own test: every non-road vertex (every
    // non-terrain mesh, and ordinary off-road terrain) carries the
    // pre-existing flat `1.0` default here, comfortably clear of the packed
    // range's own `0.0..=0.78`.
    float material = v_color.a;
    bool on_road = material < 0.9;
    // Eight bands: flat, flat street, cut, fill, deck, then the street's own
    // cut, fill and deck - see `material_code`. Nudged up so a band's bottom,
    // rounded a hair under it, is not read as the band below at full weight.
    float band = floor(material / 0.1 + 0.02);
    float street = (abs(band - 1.0) < 0.5 || band > 4.5) ? 1.0 : 0.0;
    float road_class = band < 1.5 ? 0.0 : (band < 4.5 ? band - 1.0 : band - 4.0);
    // `0.9` undoes `material_code`'s own `weight * 0.9` scale - see that
    // function's doc comment on why the band is not used in full, and
    // `0.0`/`1.0` off-road this never reads regardless.
    float road_weight = clamp((material / 0.1 - band) / 0.9, 0.0, 1.0);

    // Surface detail from the baked textures (see `texgen`): mipmapped, so
    // it holds up at a distance without shimmering, and only the bump - which
    // aliases into glitter on a receding slope - fades out early.
    float detail_fade = detail_strength * (1.0 - clamp((v_depth - 90.0) / 260.0, 0.0, 1.0));
    float bump_fade = detail_strength * (1.0 - clamp((v_depth - 12.0) / 70.0, 0.0, 1.0));
    vec3 view = normalize(camera_position - v_world);
    vec3 facade_glow = vec3(0.0);
    // A building surface with a facade code; anything else drawn with the
    // towns (pavements, lamps) keeps the ordinary detail below.
    float code = floor(v_color.a * 20.0 + 0.5);
    if (cave && detail_strength > 0.002) {{
        glow_tint = cave_rock(v_world, normal);
        albedo *= glow_tint;
    }} else if (facade > 0.5 && code < 19.5 && v_emissive < 0.5) {{
        facade_shade(code, v_track, view, albedo, normal, facade_glow);
        if (abs(code - 8.0) < 0.5) {{
            // Glass carries its UV in `texcoord`, not baked lighting - the
            // whole window, frame and all, is open to the sky.
            sky_visibility = 1.0;
            sun_visibility = 1.0;
        }}
    }} else if (detail_strength > 0.002 && v_depth < 350.0) {{
        // Past 350 m `detail_fade` is zero and this whole block would be
        // thrown away, so it is not run: the texture reads are the cost of
        // every distant pixel otherwise.
        highp vec2 p = v_world.xz;
        float te = 1.0 / 256.0;
        // Broad stains everywhere, so no tile ever reads as a repeat.
        vec4 stain = texture2D(rock_tex, p * (1.0 / 61.0) + vec2(0.13, 0.71));
        float macro = mix(0.9, 1.1, stain.a);
        vec2 bump = vec2(0.0);

        if (v_is_track > 0.5) {{
            // The race circuit: asphalt, edge lines, kerbs on the bends, the
            // start line and the grid - painted from the vertex's own
            // lateral offset and arc length.
            float lat = v_track.x;
            float s = v_track.y;
            float alat = abs(lat);
            vec2 tw = FOOTPRINT(v_track);
            vec2 asphalt_bump;
            float grain = asphalt_grain(p, bump_fade > 0.0, asphalt_bump);
            vec3 c = vec3(0.17, 0.17, 0.18) * grain * macro;
            // Rubber laid down along the racing line, dust towards the edges.
            c *= 1.0 - 0.14 * (1.0 - smoothstep(1.5, 6.0, alat));
            c = mix(c, c * vec3(1.25, 1.2, 1.1), smoothstep(6.0, 8.8, alat) * 0.5);

            // A dirt sector (see `circuit::DirtSectors`), its share carried in
            // the vertex alpha: packed earth with loose stones, two worn ruts
            // along the racing line, and a berm of thrown-out gravel at
            // either edge. No paint: lines and kerbs are for the tarmac.
            float dirt = clamp(v_color.a / 0.85, 0.0, 1.0);
            vec2 gu = p * (1.0 / 3.2);
            vec4 g = texture2D(ground_tex, gu);
            vec4 gx = g;
            vec4 gz = g;
            if (bump_fade > 0.0) {{
                gx = texture2D(ground_tex, gu + vec2(te, 0.0));
                gz = texture2D(ground_tex, gu + vec2(0.0, te));
            }}
            float stones = smoothstep(0.15, 0.7, g.b);
            vec3 earth = vec3(0.44, 0.35, 0.25) * mix(0.82, 1.14, g.r * 0.5 + stones * 0.5) * macro;
            float rut = 1.0 - smoothstep(0.3, 1.1, abs(alat - 2.4));
            earth *= 1.0 - 0.16 * rut;
            earth = mix(earth, earth * vec3(1.16, 1.12, 1.04), smoothstep(6.5, 8.8, alat) * 0.6);
            c = mix(c, earth, dirt);
            float paint = 1.0 - dirt;

            float edge = band_aa(alat, 7.45, 7.81, max(tw.x, 0.06));
            c = mix(c, vec3(0.82, 0.82, 0.80), edge * paint);

            float curvature = (v_color.g - 0.5) / 12.0;
            float bend = smoothstep(1.0 / 105.0, 1.0 / 80.0, abs(curvature));
            float kerb = band_aa(alat, 7.975, 8.965, max(tw.x, 0.05));
            float stripe = stripe_aa(s / 2.4, tw.y / 2.4);
            vec3 kerb_colour = mix(vec3(0.72, 0.07, 0.05), vec3(0.86, 0.86, 0.84), stripe);
            c = mix(c, kerb_colour, kerb * bend * paint);

            // Start and finish line.
            float ds = s - track_start;
            float chequer = 0.5 - 0.5 * (1.0 - 2.0 * stripe_aa(ds / 1.5, tw.y / 1.5))
                                    * (1.0 - 2.0 * stripe_aa((lat + 9.0) / 1.5, tw.x / 1.5));
            float on_line = step(abs(ds), 1.5) * step(alat, 7.45);
            c = mix(c, mix(vec3(0.06), vec3(0.9), chequer), on_line);

            // Grid boxes behind it: a front bar and two side marks per slot.
            float back = (track_start - s) / track_grid.y;
            if (back > 0.5 && back < track_grid.x + 0.5) {{
                float slot = floor(back + 0.5);
                float local = (slot - back) * track_grid.y;
                float lane = abs(alat - track_grid.z);
                float bar = band_aa(local, 1.79, 2.01, tw.y) * step(lane, 1.25);
                float sides = band_aa(lane, 1.18, 1.32, tw.x) * step(0.4, local) * step(local, 2.0);
                c = mix(c, vec3(0.85), max(bar, sides));
            }}
            albedo = c;
            vec4 w = vec4(0.35, 0.0, 0.65, 0.0);
            vec2 dirt_bump = vec2(dot(gx - g, w), dot(gz - g, w)) * (256.0 / 3.2) * 0.08;
            bump = mix(asphalt_bump, dirt_bump, dirt);
        }} else if (on_road) {{
            // A gravel road: pebbles and grain, the verge blending out into
            // the ground's own look.
            vec2 gu = p * (1.0 / 3.2);
            vec4 g = texture2D(ground_tex, gu);
            vec4 gx = g;
            vec4 gz = g;
            if (bump_fade > 0.0) {{
                gx = texture2D(ground_tex, gu + vec2(te, 0.0));
                gz = texture2D(ground_tex, gu + vec2(0.0, te));
            }}
            float verge = 1.0 - smoothstep(0.0, 0.6, road_weight);
            float stones = smoothstep(0.15, 0.7, g.b);
            albedo *= mix(0.84, 1.12, g.r * 0.5 + stones * 0.5) * macro;
            albedo = mix(albedo, albedo * vec3(0.93, 0.90, 0.82), verge * 0.55);
            // Cut faces show strata, fills show stony earth.
            if (road_class > 0.5 && road_class < 1.5) {{
                vec2 ru = abs(normal.x) > abs(normal.z) ? v_world.zy : v_world.xy;
                vec4 r = texture2D(rock_tex, ru * vec2(1.0 / 14.0, 1.0 / 6.0));
                albedo *= mix(1.0, 0.62 + 0.75 * r.r, verge);
            }}
            vec4 w = vec4(0.35, 0.0, 0.65, 0.0);
            bump = vec2(dot(gx - g, w), dot(gz - g, w)) * (256.0 / 3.2) * 0.05;
            if (street > 0.5) {{
                // A town street: the circuit's asphalt, a shade lighter (its
                // vertex colour, `road_geometry::STREET_ASPHALT`), out to the
                // kerbs, the gravelled verge beyond.
                vec2 street_bump;
                float grain = asphalt_grain(p, bump_fade > 0.0, street_bump);
                float carriageway = smoothstep(0.82, 0.98, road_weight);
                albedo = mix(albedo, base * grain * macro, carriageway);
                bump = mix(bump, street_bump, carriageway);
            }}
        }} else {{
            vec2 gu = p * (1.0 / 6.0);
            vec4 g = texture2D(ground_tex, gu);
            vec4 gx = g;
            vec4 gz = g;
            if (bump_fade > 0.0) {{
                gx = texture2D(ground_tex, gu + vec2(te, 0.0));
                gz = texture2D(ground_tex, gu + vec2(0.0, te));
            }}
            vec4 g2 = texture2D(ground_tex, p * (1.0 / 27.0) + vec2(0.31, 0.77));

            float greenness = clamp((albedo.g - max(albedo.r * 0.92, albedo.b)) * 6.0, 0.0, 1.0);
            float sand = clamp((1.0 - material) / 0.09, 0.0, 1.0);
            float rock = smoothstep(0.24, 0.44, 1.0 - normal.y);
            float soil = (1.0 - greenness) * (1.0 - sand);

            // Grass: tufts, with sunlit tips.
            vec3 grass = albedo * mix(0.70, 1.20, g.g) * mix(0.9, 1.08, g2.r);
            grass = mix(grass, grass * vec3(1.18, 1.12, 0.78), g.g * g.g * 0.35);
            // Bare ground: grain, scattered stones, dried-mud cracks.
            vec3 dirt = albedo * mix(0.80, 1.14, g.r);
            dirt = mix(dirt, dirt * (0.72 + 0.62 * g.b), smoothstep(0.25, 0.75, g.b) * 0.55);
            // Cracks only where the ground is dry and bare: brown rather
            // than olive.
            float dry = clamp((albedo.r - albedo.g) * 8.0, 0.0, 1.0);
            dirt *= 1.0 - g2.a * 0.22 * dry;
            // Sand: wind ripples.
            // Only sand reads the ripples: most ground is not.
            vec3 sandy = albedo;
            if (sand > 0.0) {{
                vec4 ripples = texture2D(rock_tex, vec2(p.x + p.y * 0.35, p.y - p.x * 0.35) * (1.0 / 7.0));
                sandy = albedo * mix(0.86, 1.08, ripples.b) * mix(0.95, 1.04, g.r);
            }}

            vec3 c = grass * greenness * (1.0 - sand) + dirt * soil + sandy * sand;
            // Steep ground: rock strata, projected from the side.
            // Only steep ground shows strata.
            if (rock > 0.0) {{
                vec2 ru = abs(normal.x) > abs(normal.z) ? v_world.zy : v_world.xy;
                vec4 r = texture2D(rock_tex, ru * vec2(1.0 / 16.0, 1.0 / 7.0));
                vec3 stone = albedo * (0.58 + 0.8 * r.r) * mix(0.9, 1.05, g.r);
                c = mix(c, stone, rock);
            }}
            albedo = c * macro;

            vec4 w = vec4(0.35, 0.6, 0.25, -0.35) * (1.0 - sand) * (1.0 - rock)
                   + vec4(0.25, 0.0, 0.0, 0.0) * sand;
            bump = vec2(dot(gx - g, w), dot(gz - g, w)) * (256.0 / 6.0) * 0.06;
        }}

        albedo = mix(base, albedo, clamp(detail_fade / max(detail_strength, 0.001), 0.0, 1.0));
        if (v_is_track < 0.5 && !on_road && detail_strength < 0.5) {{
            // Weakly detailed meshes (the buggy) keep their own paint.
            albedo = mix(v_color.rgb, albedo, detail_strength);
        }}
        normal = normalize(normal + vec3(-bump.x, 0.0, -bump.y) * bump_fade);
    }}

    // Far-field variation. Past the detail textures' reach a slope is one
    // flat vertex colour per 16 m far-ring cell, which on a mountainside
    // kilometres long reads as plastic. A very broad sample of the stain
    // texture breaks it into patches of lighter and darker ground, fading in
    // exactly where the close-up detail has faded out.
    //
    // The far ring's cells are also too coarse to hold the ground's small
    // humps, which up close are what catch the light: where the near ring
    // thins out into the far one the hillsides would go smooth. So the same
    // distance brings in a broad, soft bump of about those humps' size, from
    // two channels of one tap, on ground flat enough to have had them. It
    // goes again further out, where the humps would be too small to see and
    // the texture's coarsest mips would only smudge the hills.
    if (v_is_track < 0.5 && !on_road && detail_strength > 0.5) {{
        float far_t = clamp((v_depth - 150.0) / 500.0, 0.0, 1.0);
        if (far_t > 0.0) {{
            vec4 big = texture2D(rock_tex, v_world.xz * (1.0 / 730.0) + vec2(0.37, 0.11));
            vec4 humps = texture2D(ground_tex, v_world.xz * (1.0 / 230.0) + vec2(0.61, 0.83));
            float patches = mix(0.84, 1.16, big.a) * mix(0.9, 1.1, humps.r);
            albedo *= mix(1.0, patches, far_t);
            float hump_t = clamp((v_depth - 220.0) / 240.0, 0.0, 1.0)
                         * (1.0 - clamp((v_depth - 700.0) / 700.0, 0.0, 1.0))
                         * smoothstep(0.80, 0.96, normal.y);
            normal = normalize(normal + vec3(humps.r - 0.5, 0.0, humps.g - 0.5) * (0.4 * hump_t));
        }}
    }}

    // Hemisphere ambient: sky above, warm bounce off the ground below, scaled
    // by how much sky this point can actually see.
    vec3 ambient = mix(ground_ambient, sky_ambient, normal.y * 0.5 + 0.5) * sky_visibility;
    // A car - the one pass drawn with a strong highlight - is lacquered. Its
    // panels are all one colour, so the fill light is made to fall off harder
    // from the top of the body to its flanks and underside, and from the
    // sunward side to the far one, or its shape would not read in the shade.
    float lacquer = step(0.5, specular_strength);
    float skyward = normal.y * 0.5 + 0.5;
    float sunward = dot(normal, sun_direction) * 0.5 + 0.5;
    ambient *= mix(1.0, mix(0.42, 1.0, skyward * skyward) * mix(0.7, 1.15, sunward), lacquer);

    float lambert = max(dot(normal, sun_direction), 0.0);
    // Sunlit, a panel turned a little from the sun is told from one square to it.
    lambert = mix(lambert, lambert * lambert, lacquer * 0.7);
    // Two shadow sources: the map, for the buggy and the scenery, and the baked
    // horizon march, for the hills. Whichever occludes more wins.
    float shadow = min(shadow_factor(normal), sun_visibility);

    // Blinn-Phong highlight, killed on surfaces facing away from the sun so it
    // cannot glow through geometry.
    vec3 half_vector = normalize(sun_direction + view);
    float specular = pow(max(dot(normal, half_vector), 0.0), 48.0)
                   * specular_strength * v_gloss * step(0.001, lambert);

    vec3 lit = albedo * (ambient + sun_color * lambert * shadow + beam_light(v_world, normal) + grid_light(v_world, normal))
             + sun_color * specular * shadow;

    // The lacquer itself: a tight glint of the sun over the broad one, and
    // the sky mirrored in the paint and glass, faintly face on and strongly
    // at a glancing angle.
    float coat = lacquer * v_gloss;
    if (coat > 0.0) {{
        float glint = pow(max(dot(normal, half_vector), 0.0), 320.0) * 2.5 * step(0.001, lambert);
        vec3 bounce = reflect(-view, normal);
        vec3 mirrored = mix(fog_color.rgb, sky_ambient, clamp(bounce.y * 1.5, 0.0, 1.0));
        mirrored = mix(mirrored, ground_ambient * 0.5, clamp(-bounce.y * 4.0, 0.0, 1.0));
        float fresnel = 0.06 + 0.94 * pow(1.0 - max(dot(normal, view), 0.0), 5.0);
        lit += (sun_color * glint * shadow + mirrored * fresnel * sky_visibility) * coat;
    }}

    // Window glass reflecting the sky, brighter where the sun reaches it.
    lit += facade_glow * mix(0.6, 1.0, shadow);

    // Emissive surfaces ignore all of that and show their own colour - cave
    // rock's still shaded by its texture. Past `1` the flag makes the surface
    // a light, `gain` times brighter than its colour - see `mesh::light_flag`
    // - and past `2` one that only comes on with `lamps_on`, an ordinary lit
    // surface until then.
    float switched = step(1.95, v_emissive);
    float gain = max(v_emissive - 1.0 - switched, 0.0) * (16.0 / 0.9);
    float on = mix(1.0, lamps_on, switched);
    lit = mix(lit, v_color.rgb * glow_tint * (1.0 + gain * on), min(v_emissive, 1.0) * on);

    vec4 aerial = aerial_perspective(v_depth, v_world, camera_position, view,
                                     fog_range, fog_color.rgb, sun_direction, sun_color);
    vec3 haze = aerial.rgb;
    float fog = aerial.a;

    // A lit surface's own `v_color.a` is data now - the packed road material
    // code decoded above - not a real alpha, so the output here is forced to
    // fully opaque regardless of what it holds. Only an emissive surface
    // (dust, flames) still reads its true alpha for the soft, real
    // transparency those are drawn with - see `effects::billboard_vertex`.
    float out_alpha = mix(1.0, v_color.a, min(v_emissive, 1.0));
    gl_FragColor = vec4(mix(lit, haze, fog), out_alpha);
}}"#
    )
}
