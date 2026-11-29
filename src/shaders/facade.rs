//! Building facades for the world shader: plaster, brick, stone, roof tiles,
//! timber and window glass, painted procedurally from world position.

/// `facade_shade` and its helpers, spliced into `world_fragment` after the
/// uniforms and the noise snippet it uses.
///
/// A building vertex's alpha is a material code (`townscape::palette`'s
/// `Code`), read as tenths: `0.2` flat roofing, `0.3` timber, `0.4` glass,
/// `0.5` roof tiles, `0.6` dressed stone, `0.7` brick, `0.8` plaster, and
/// `1.0` anything left as its own flat paint. Nothing is UV-mapped: each
/// pattern is laid out in the face's own plane - along the wall
/// horizontally, up it vertically, and up the slope on a roof - so a pattern
/// follows a building however it is turned. Glass alone carries a UV, the
/// window's own `0..1` in `texcoord`, with a per-window seed riding in whole
/// steps of two on top of `x`; it frames and splits the pane.
///
/// Fine patterns - mortar, tile lips, glazing bars - fade to their average
/// with distance, before they could shimmer: GLSL ES 1.00 has no `fwidth`
/// to filter them with.
pub(super) const FACADE: &str = r#"
/// The world as a window sees it along `dir`, faked rather than rendered:
/// haze at the horizon deepening to blue overhead with drifting cloud, a
/// dark skyline of hills and roofs standing up from the horizon, and a dim,
/// warm street below. The skyline is what sells the glass as a mirror -
/// it cuts across each pane at a different height as the view moves.
vec3 facade_environment(vec3 dir) {
    vec3 zenith = sky_ambient * 1.7;
    float up = clamp(dir.y, 0.0, 1.0);
    vec3 sky = mix(fog_color.rgb, zenith, pow(up, 0.5));
    vec2 cloud_at = dir.xz / max(dir.y, 0.08) * 1.6;
    float cloud = smoothstep(0.45, 0.85, surface_noise(cloud_at));
    sky = mix(sky, fog_color.rgb * 1.15 + sun_color * 0.1, cloud * 0.6 * smoothstep(0.02, 0.2, up));
    float heading = atan(dir.z, dir.x);
    float skyline = 0.03 + 0.1 * value_noise(vec2(heading * 5.0, 1.7))
                  + 0.06 * step(0.62, value_noise(vec2(heading * 23.0, 4.1)));
    vec3 hills = mix(ground_ambient * 1.6, fog_color.rgb * 0.7, 0.45);
    sky = mix(hills, sky, smoothstep(skyline - 0.01, skyline + 0.01, dir.y));
    vec3 street = mix(fog_color.rgb * 0.5, ground_ambient * 1.3, clamp(-dir.y * 3.0, 0.0, 1.0));
    return dir.y > 0.0 ? sky : street;
}

/// Shades one facade fragment of material `code`. Paints `albedo`, bumps
/// `normal`, and returns in `glow` light reflected off glass, which is added
/// on top of the lit colour. The return value is how much of the fragment is
/// clear glass rather than frame. On glass the caller also ignores the baked
/// lighting, since its `texcoord` is a UV.
float facade_shade(float code, vec2 tex, vec3 view, inout vec3 albedo,
                   inout vec3 normal, out vec3 glow) {
    glow = vec3(0.0);
    float fade = 1.0 - smoothstep(30.0, 120.0, v_depth);
    vec2 across = normal.xz;
    float sideways = length(across);
    // Face-plane coordinates: `u` along the face, `v` up it (up the slope on
    // a roof). Flat tops take plain world x and z.
    vec2 face = v_world.xz;
    if (sideways > 0.2) {
        vec2 t = vec2(-across.y, across.x) / sideways;
        face = vec2(dot(v_world.xz, t), v_world.y / sideways);
    }
    vec4 grain = texture2D(ground_tex, face * (1.0 / 2.3));
    vec4 stain = texture2D(rock_tex, vec2(face.x / 7.0, face.y / 26.0) + vec2(0.37, 0.12));
    float weather = mix(0.88, 1.05, stain.a);

    if (code < 2.5) {
        // Flat roofing: tar and gravel.
        vec4 g = texture2D(ground_tex, face * (1.0 / 1.4));
        albedo *= mix(0.82, 1.12, g.b) * weather;
        return 0.0;
    }
    if (code < 3.5) {
        // Timber: vertical boards with dark joints and a stretched grain.
        float board = face.x / 0.16;
        float joint = 1.0 - smoothstep(0.03, 0.09, min(fract(board), 1.0 - fract(board)));
        vec4 g = texture2D(rock_tex, vec2(face.x / 1.1, face.y / 9.0));
        float shade = mix(0.86, 1.12, hash21(vec2(floor(board), 3.0)));
        albedo *= mix(1.0, shade * mix(0.82, 1.1, g.r), 0.4 + 0.6 * fade);
        albedo *= 1.0 - joint * 0.45 * fade;
        return 0.0;
    }
    if (code < 4.5) {
        // Glass. `tex.x` is the window's own u plus twice its seed.
        float seed = floor(tex.x * 0.5);
        vec2 uv = vec2(tex.x - seed * 2.0, tex.y);
        float h = hash21(vec2(seed, 7.3));
        float edge = min(min(uv.x, 1.0 - uv.x) * 1.25, min(uv.y, 1.0 - uv.y) * 1.6);
        float frame = 1.0 - smoothstep(0.05, 0.075, edge);
        float bars = 1.0 - smoothstep(0.018, 0.03, abs(uv.x - 0.5));
        bars = max(bars, 1.0 - smoothstep(0.018, 0.03, abs(uv.y - 0.7)));
        float wood = mix(frame, max(frame, bars), fade);
        // Distant windows keep a hint of their frames rather than none.
        wood = mix(0.18, wood, fade);
        vec3 frame_colour = h > 0.55 ? vec3(0.86, 0.85, 0.81) : vec3(0.36, 0.25, 0.17);

        // Behind the glass: a dark room, or drawn curtains in a few.
        vec3 room = albedo * mix(0.55, 1.0, uv.y);
        if (h < 0.3) {
            room = mix(vec3(0.62, 0.55, 0.42), vec3(0.55, 0.30, 0.25), fract(h * 9.7))
                 * (0.82 + 0.18 * sin(uv.x * 40.0 + h * 17.0));
        }
        albedo = mix(room, frame_colour, wood);

        // Each pane is set a hair off true, so neighbouring windows
        // reflect a slightly different patch of sky - as real glazing does.
        vec3 tangent = normalize(vec3(-normal.z, 0.0, normal.x));
        vec3 pane = normalize(normal + tangent * (h - 0.5) * 0.08
                                     + vec3(0.0, fract(h * 13.1) - 0.5, 0.0) * 0.06);
        vec3 bounce = reflect(-view, pane);
        float fresnel = 0.04 + 0.96 * pow(1.0 - max(dot(pane, view), 0.0), 5.0);
        float reflectance = mix(0.28, 1.0, fresnel) * (1.0 - wood);
        vec3 sun_glint = sun_color * pow(max(dot(bounce, sun_direction), 0.0), 900.0) * 6.0;
        glow = (facade_environment(bounce) + sun_glint) * reflectance;
        albedo *= 1.0 - reflectance * 0.7;
        return 1.0 - wood;
    }
    if (code < 5.5) {
        // Roof tiles: staggered courses up the slope, each tile's lower lip
        // lit and the strip below it in its shadow.
        float course = face.y / 0.32;
        float row = floor(course);
        float r = fract(course);
        float column = face.x / 0.27 + 0.5 * mod(row, 2.0);
        float side = min(fract(column), 1.0 - fract(column));
        float shade = mix(0.84, 1.14, hash21(vec2(floor(column), row)));
        float lip = mix(1.1, 0.68, smoothstep(0.6, 1.0, r));
        float gap = 1.0 - smoothstep(0.02, 0.06, side);
        float pattern = shade * lip * (1.0 - gap * 0.35);
        albedo *= mix(1.0, pattern, 0.3 + 0.7 * fade) * weather;
        // Each course tilts a little further out at its foot.
        normal = normalize(normal + vec3(0.0, -0.25, 0.0) * (r - 0.5) * fade);
        return 0.0;
    }
    if (code < 7.5) {
        // Stone in dressed blocks, or brick in smaller ones, laid in
        // staggered courses with pale mortar between.
        bool brick = code > 6.5;
        vec2 unit = brick ? vec2(0.42, 0.16) : vec2(0.95, 0.46);
        float row = floor(face.y / unit.y);
        float column = face.x / unit.x + 0.5 * mod(row, 2.0);
        vec2 f = vec2(fract(column) * unit.x, fract(face.y / unit.y) * unit.y);
        float d = min(min(f.x, unit.x - f.x), min(f.y, unit.y - f.y));
        float mortar = 1.0 - smoothstep(0.012, 0.026, d);
        float shade = mix(0.8, 1.16, hash21(vec2(floor(column), row)));
        vec3 block = albedo * shade * mix(0.9, 1.06, grain.r);
        vec3 joint = brick ? vec3(0.62, 0.60, 0.56) : albedo * 0.72;
        vec3 laid = mix(block, joint, mortar);
        albedo = mix(albedo * mix(0.95, 1.03, grain.r), laid, fade) * weather;
        return 0.0;
    }
    if (code < 8.5) {
        // Plaster: a rough render, with rain streaks down from the eaves.
        float streak = texture2D(rock_tex, vec2(face.x / 2.6, face.y / 30.0)).a;
        albedo *= mix(0.92, 1.05, grain.r) * mix(0.9, 1.04, streak) * weather;
        if (sideways > 0.2) {
            vec2 bump = vec2(grain.g - 0.5, grain.b - 0.5) * 0.12 * fade;
            vec3 tangent = vec3(-normal.z, 0.0, normal.x) / sideways;
            normal = normalize(normal + tangent * bump.x + vec3(0.0, bump.y, 0.0));
        }
        return 0.0;
    }
    return 0.0;
}
"#;
