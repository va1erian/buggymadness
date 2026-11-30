//! The shape statements: each reads its arguments and builds one primitive
//! from [`super::shapes`] into a mesh.

use std::f32::consts::TAU;

use macroquad::math::{EulerRot, Quat, Vec2, Vec3};

use super::place::fits;
use super::shapes::{flat, lathe_arc, loft, rod, rounded, rounded_box, sweep_closed, Loft};
use super::syntax::{Args, Env};
use crate::mesh::MeshBuilder;

/// The shape keywords, for telling a shape from any other statement.
pub(super) const SHAPES: [&str; 10] = [
    "tube", "rod", "sweep", "hoop", "lathe", "box", "bar", "poly", "loft", "pane",
];

/// Reads an optional count, with a default and a sane range.
fn count(
    args: &mut Args,
    env: &Env,
    key: &str,
    default: usize,
    min: usize,
) -> Result<usize, String> {
    let value = match args.take(key) {
        Some(text) => env.number(text)?,
        None => return Ok(default),
    };
    if value.fract() != 0.0 || value < min as f32 || value > 256.0 {
        return Err(format!("`{key}` must be a whole number from {min} to 256"));
    }
    Ok(value as usize)
}

/// Reads a length that must be above zero.
fn positive(args: &mut Args, env: &Env, key: &str, default: Option<f32>) -> Result<f32, String> {
    let value = match (args.take(key), default) {
        (Some(text), _) => env.number(text)?,
        (None, Some(d)) => d,
        (None, None) => return Err(format!("`{key}` is required")),
    };
    if value <= 0.0 {
        return Err(format!("`{key}` must be above zero"));
    }
    Ok(value)
}

fn points(env: &Env, words: &[&str], min: usize) -> Result<Vec<Vec3>, String> {
    if words.len() < min {
        return Err(format!(
            "needs at least {min} points, found {}",
            words.len()
        ));
    }
    words.iter().map(|w| env.vec3(w)).collect()
}

/// A frame for a shape or group: `at` (origin), turned so its local +X lies
/// along `axis`, then by `rot` - degrees about X, then Y, then Z.
pub(super) fn frame(args: &mut Args, env: &Env) -> Result<(Vec3, Quat), String> {
    let at = args.take("at").map(|t| env.vec3(t)).transpose()?;
    let mut rot = Quat::IDENTITY;
    if let Some(axis) = args.take("axis") {
        let axis = env.vec3(axis)?;
        if axis.length_squared() < 1e-12 {
            return Err("`axis` must not be zero".to_owned());
        }
        rot = Quat::from_rotation_arc(Vec3::X, axis.normalize());
    }
    if let Some(turn) = args.take("rot") {
        let d = env.vec3(turn)?;
        let euler = Quat::from_euler(
            EulerRot::ZYX,
            d.z.to_radians(),
            d.y.to_radians(),
            d.x.to_radians(),
        );
        rot = euler * rot;
    }
    Ok((at.unwrap_or(Vec3::ZERO), rot))
}

/// Builds the shape `keyword` into `b` in `colour`.
pub(super) fn shape(
    keyword: &str,
    b: &mut MeshBuilder,
    colour: Vec3,
    env: &Env,
    args: &mut Args,
) -> Result<(), String> {
    match keyword {
        "tube" | "rod" => {
            let closed = keyword == "rod";
            let r = positive(args, env, "r", None)?;
            let r_to = if closed {
                positive(args, env, "r_to", Some(r))?
            } else {
                r
            };
            let sides = count(args, env, "sides", if closed { 10 } else { 8 }, 3)?;
            let ends = points(env, &args.positional(), 2)?;
            if ends.len() != 2 {
                return Err(format!("`{keyword}` takes two points"));
            }
            fits(b, 6 * (sides + 1))?;
            if closed {
                rod(b, ends[0], ends[1], r, r_to, sides, colour);
            } else {
                super::shapes::tube(b, ends[0], ends[1], r, sides, colour);
            }
        }
        "sweep" => {
            let r = positive(args, env, "r", None)?;
            let sides = count(args, env, "sides", 8, 3)?;
            let bend = match args.take("bend") {
                Some(text) => env.number(text)?,
                None => 0.0,
            };
            let steps = count(args, env, "steps", 4, 1)?;
            let closed = args.flag("closed");
            let mut path = points(env, &args.positional(), 2)?;
            if bend > 0.0 {
                if closed {
                    return Err("a closed sweep cannot be given `bend`".to_owned());
                }
                path = rounded(&path, bend, steps);
            }
            fits(b, (path.len() + 1) * (sides + 1))?;
            sweep_closed(b, &path, r, sides, colour, closed);
        }
        "hoop" => {
            let (at, rot) = frame(args, env)?;
            let axis = rot * env.vec3(args.need("normal")?)?.normalize_or(Vec3::Z);
            let radius = positive(args, env, "radius", None)?;
            let r = positive(args, env, "r", None)?;
            let sides = count(args, env, "sides", 6, 3)?;
            let segments = count(args, env, "segments", 20, 3)?;
            fits(b, (segments + 2) * (sides + 1))?;
            let (side, up) = super::shapes::basis(axis);
            let ring: Vec<Vec3> = (0..segments)
                .map(|k| {
                    let a = k as f32 / segments as f32 * TAU;
                    at + (side * a.cos() + up * a.sin()) * radius
                })
                .collect();
            sweep_closed(b, &ring, r, sides, colour, true);
        }
        "lathe" => {
            let (at, rot) = frame(args, env)?;
            let sides = count(args, env, "sides", 12, 1)?;
            let arc = match args.take("arc") {
                Some(text) => {
                    let a = env.vec2(text)?;
                    (a.x.to_radians(), a.y.to_radians())
                }
                None => (0.0, TAU),
            };
            let profile: Vec<(f32, f32)> = args
                .positional()
                .iter()
                .map(|w| env.vec2(w).map(|p| (p.x, p.y)))
                .collect::<Result<_, _>>()?;
            if profile.len() < 2 {
                return Err("a lathe profile needs at least two `x,r` points".to_owned());
            }
            fits(b, profile.len() * (sides + 1))?;
            lathe_arc(b, at, rot, &profile, sides, colour, arc);
        }
        "box" => {
            let (at, rot) = frame(args, env)?;
            let half = env.vec3(args.need("half")?)?;
            if half.min_element() <= 0.0 {
                return Err("`half` must be above zero on every axis".to_owned());
            }
            let bevel = match args.take("bevel") {
                Some(text) => env.number(text)?.max(0.0),
                None => 0.0,
            };
            fits(b, 64)?;
            rounded_box(b, at, rot, half, bevel, colour);
        }
        "pane" => {
            // A flat rectangle facing local +Z, its own 0..1 UV across it -
            // a window, when it is glass.
            let (at, rot) = frame(args, env)?;
            let size = env.vec2(args.need("size")?)?;
            if size.min_element() <= 0.0 {
                return Err("`size` must be above zero both ways".to_owned());
            }
            fits(b, 4)?;
            let (w, h) = (size.x * 0.5, size.y * 0.5);
            let corner = |x: f32, y: f32| at + rot * Vec3::new(x, y, 0.0);
            let first = b.vertices.len();
            b.quad(
                corner(-w, -h),
                corner(w, -h),
                corner(w, h),
                corner(-w, h),
                colour,
                1.0,
            );
            for (v, uv) in
                b.vertices[first..]
                    .iter_mut()
                    .zip([(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)])
            {
                v.uv = macroquad::math::Vec2::new(uv.0, uv.1);
            }
        }
        "bar" => {
            fits(b, 24)?;
            bar(b, colour, env, args)?
        }
        "poly" => {
            let corners = points(env, &args.positional(), 3)?;
            let normal = match args.take("normal") {
                Some(text) => env.vec3(text)?.normalize_or(Vec3::Y),
                None => newell(&corners),
            };
            fits(b, corners.len())?;
            flat(b, &corners, normal, colour);
        }
        other => return Err(format!("`{other}` is not a shape")),
    }
    Ok(())
}

/// The normal of a polygon wound counter-clockwise seen from its front.
fn newell(corners: &[Vec3]) -> Vec3 {
    let mut n = Vec3::ZERO;
    for (i, &p) in corners.iter().enumerate() {
        let q = corners[(i + 1) % corners.len()];
        n += Vec3::new(
            (p.y - q.y) * (p.z + q.z),
            (p.z - q.z) * (p.x + q.x),
            (p.x - q.x) * (p.y + q.y),
        );
    }
    n.normalize_or(Vec3::Y)
}

/// A flat-faced bar from one point to another: `w` wide and `t` thick at the
/// first end, `w_to` and `t_to` at the second, its thickness measured along
/// `up`. `face` colours the side facing `up`, `end` the far end's cap;
/// `open` leaves off the first end's cap, for a bar rooted in something.
fn bar(b: &mut MeshBuilder, colour: Vec3, env: &Env, args: &mut Args) -> Result<(), String> {
    let w = positive(args, env, "w", None)?;
    let t = positive(args, env, "t", None)?;
    let w_to = positive(args, env, "w_to", Some(w))?;
    let t_to = positive(args, env, "t_to", Some(t))?;
    let up = args.take("up").map(|u| env.vec3(u)).transpose()?;
    let face = args.take("face").map(|c| env.colour(c)).transpose()?;
    let end = args.take("end").map(|c| env.colour(c)).transpose()?;
    let open = args.flag("open");
    let ends = points(env, &args.positional(), 2)?;
    let (a, z) = match ends.as_slice() {
        [a, z] => (*a, *z),
        _ => return Err("`bar` takes two points".to_owned()),
    };
    let dir = (z - a).normalize_or(Vec3::ZERO);
    if dir == Vec3::ZERO {
        return Err("a bar's two points must differ".to_owned());
    }
    let up = up.unwrap_or(Vec3::Y);
    let up = (up - dir * up.dot(dir)).normalize_or(Vec3::ZERO);
    if up == Vec3::ZERO {
        return Err("a bar's `up` must not lie along it".to_owned());
    }
    let side = dir.cross(up);
    let ring = |p: Vec3, w: f32, t: f32| {
        let (s, u) = (side * w * 0.5, up * t * 0.5);
        [p - s - u, p + s - u, p + s + u, p - s + u]
    };
    let (ra, rz) = (ring(a, w, t), ring(z, w_to, t_to));
    let middle = (a + z) * 0.5;
    let outward = |quad: &[Vec3; 4]| {
        let n = (quad[1] - quad[0])
            .cross(quad[3] - quad[0])
            .normalize_or(Vec3::Y);
        let mid = (quad[0] + quad[1] + quad[2] + quad[3]) * 0.25;
        if n.dot(mid - middle) < 0.0 {
            -n
        } else {
            n
        }
    };
    for k in 0..4 {
        let j = (k + 1) % 4;
        let quad = [ra[k], ra[j], rz[j], rz[k]];
        // Side 2 runs between the two `+up` corners.
        let c = if k == 2 {
            face.unwrap_or(colour)
        } else {
            colour
        };
        flat(b, &quad, outward(&quad), c);
    }
    if !open {
        flat(b, &ra, -dir, colour);
    }
    flat(b, &rz, dir, end.unwrap_or(colour));
    Ok(())
}

/// Mirrors a half-ring (x >= 0, listed bottom to top) into a full ring
/// round the centreline.
fn mirrored(half: &[Vec3]) -> Vec<Vec3> {
    let mut ring = half.to_vec();
    ring.extend(
        half.iter()
            .rev()
            .filter(|p| p.x > 1e-4)
            .map(|p| Vec3::new(-p.x, p.y, p.z)),
    );
    ring
}

/// `loft`: a skin through sections, each begun by `|`, optionally given a
/// depth `z=` that its `x,y` points take.
pub(super) fn loft_statement(
    b: &mut MeshBuilder,
    colour: Vec3,
    env: &Env,
    words: &[String],
) -> Result<(), String> {
    let split = words.iter().position(|w| w == "|").unwrap_or(words.len());
    let mut head = Args::parse(&words[..split])?;
    let style = Loft {
        closed: head.flag("closed"),
        caps: head.flag("caps"),
        smooth: head.flag("smooth"),
    };
    let half = head.flag("half");
    head.finish()?;
    let mut sections: Vec<Vec<Vec3>> = Vec::new();
    for section in words[split..].split(|w| w == "|").skip(1) {
        let mut z = None;
        let mut ring = Vec::new();
        for word in section {
            if let Some(depth) = word.strip_prefix("z=") {
                z = Some(env.number(depth)?);
            } else if word.matches(',').count() == 1 {
                let p: Vec2 = env.vec2(word)?;
                let z =
                    z.ok_or_else(|| format!("`{word}` has no depth: give the section a `z=`"))?;
                ring.push(p.extend(z));
            } else {
                ring.push(env.vec3(word)?);
            }
        }
        sections.push(if half { mirrored(&ring) } else { ring });
    }
    let cols = sections.first().map_or(0, Vec::len);
    if sections.len() < 2 {
        return Err("a loft needs at least two sections, each begun by `|`".to_owned());
    }
    if cols < 3 || sections.iter().any(|s| s.len() != cols) {
        return Err("every loft section needs the same number of points, three or more".to_owned());
    }
    // Shading every facet flat gives each its own four corners.
    fits(b, sections.len() * (cols + 1) * 4 + 2 * (cols + 1))?;
    loft(b, &sections, style, colour);
    Ok(())
}
