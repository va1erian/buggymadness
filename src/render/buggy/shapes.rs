//! Smooth-shaded primitives for the buggy: tubes, swept paths, lathes, lofts.
//!
//! `MeshBuilder`'s own boxes and limbs are flat-shaded, which is right for
//! scenery scattered by the thousand. The buggy is drawn up close every
//! frame, and round things - tubes, tyres, a helmet - only read as round with
//! normals shared between neighbouring faces, so these build their own.

use std::f32::consts::TAU;

use macroquad::math::{Quat, Vec2, Vec3};

use crate::mesh::MeshBuilder;

/// Two unit vectors perpendicular to `axis` and to each other.
pub fn basis(axis: Vec3) -> (Vec3, Vec3) {
    let up = if axis.dot(Vec3::Y).abs() > 0.95 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let side = axis.cross(up).normalize_or(Vec3::X);
    (side, side.cross(axis).normalize_or(Vec3::Z))
}

/// A straight tube from `from` to `to`, open-ended. Each end is pushed out by
/// its radius, so tubes meeting at a node overlap instead of leaving a notch.
pub fn tube(b: &mut MeshBuilder, from: Vec3, to: Vec3, radius: f32, sides: usize, colour: Vec3) {
    let axis = (to - from).normalize_or(Vec3::Y);
    sweep(
        b,
        &[from - axis * radius * 0.8, to + axis * radius * 0.8],
        radius,
        sides,
        colour,
    );
}

/// A tapered, capped cylinder from `from` to `to` - shock bodies, shafts.
pub fn rod(
    b: &mut MeshBuilder,
    from: Vec3,
    to: Vec3,
    r_from: f32,
    r_to: f32,
    sides: usize,
    c: Vec3,
) {
    let axis = to - from;
    let length = axis.length().max(1e-4);
    let rot = Quat::from_rotation_arc(Vec3::X, axis / length);
    lathe(
        b,
        from,
        rot,
        &[
            (0.0, 0.0),
            (0.0, r_from),
            (0.0, r_from),
            (length, r_to),
            (length, r_to),
            (length, 0.0),
        ],
        sides,
        c,
    );
}

/// A tube of `radius` swept along `path`, with frames carried along it by
/// parallel transport so it does not twist at the bends.
pub fn sweep(b: &mut MeshBuilder, path: &[Vec3], radius: f32, sides: usize, colour: Vec3) {
    sweep_closed(b, path, radius, sides, colour, false);
}

/// [`sweep`], optionally joining the last point back to the first - a hoop.
pub fn sweep_closed(
    b: &mut MeshBuilder,
    path: &[Vec3],
    radius: f32,
    sides: usize,
    colour: Vec3,
    closed: bool,
) {
    let n = path.len();
    if n < 2 {
        return;
    }
    let tangent = |i: usize| -> Vec3 {
        let (prev, next) = if closed {
            (path[(i + n - 1) % n], path[(i + 1) % n])
        } else {
            (path[i.saturating_sub(1)], path[(i + 1).min(n - 1)])
        };
        (next - prev).normalize_or(Vec3::Y)
    };
    let (mut side, _) = basis(tangent(0));
    let rings = if closed { n + 1 } else { n };
    let circle = unit_circle(sides);
    let first = b.vertices.len() as u16;
    for k in 0..rings {
        let i = k % n;
        let t = tangent(i);
        // Parallel transport, near enough: the paths here turn a little at
        // each point, so dropping the old side vector onto the new normal
        // plane carries the frame round without it twisting.
        side = (side - t * side.dot(t)).normalize_or(side);
        let up = t.cross(side);
        for &(cos, sin) in &circle {
            let normal = side * cos + up * sin;
            b.vertex(path[i] + normal * radius, normal, colour);
        }
    }
    let row = sides as u16 + 1;
    for k in 0..rings as u16 - 1 {
        for s in 0..sides as u16 {
            let a = first + k * row + s;
            let c = a + row;
            b.indices.extend_from_slice(&[a, c, a + 1, a + 1, c, c + 1]);
        }
    }
}

/// `(cos, sin)` round a circle in `sides` steps, the first point repeated at
/// the end so a ring of vertices can be closed with its own seam.
fn unit_circle(sides: usize) -> Vec<(f32, f32)> {
    (0..=sides)
        .map(|s| {
            let (sin, cos) = (s as f32 / sides as f32 * TAU).sin_cos();
            (cos, sin)
        })
        .collect()
}

/// Rounds every interior corner of `path` into an arc of `radius` (or less,
/// where the legs are short), `steps` segments to a bend - how a real cage
/// tube is bent rather than welded from mitred straights.
pub fn rounded(path: &[Vec3], radius: f32, steps: usize) -> Vec<Vec3> {
    let mut out = vec![path[0]];
    for w in path.windows(3) {
        let (a, p, c) = (w[0], w[1], w[2]);
        let (da, dc) = ((a - p).length(), (c - p).length());
        let r = radius.min(da * 0.45).min(dc * 0.45);
        let start = p + (a - p) / da.max(1e-5) * r;
        let end = p + (c - p) / dc.max(1e-5) * r;
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            // A quadratic Bezier through the corner is close enough to an arc.
            let q = start.lerp(p, t).lerp(p.lerp(end, t), t);
            out.push(q);
        }
    }
    out.push(path[path.len() - 1]);
    out
}

/// A surface of revolution about the local X axis of the frame (`centre`,
/// `rot`): each profile point is `(axial offset, radius)`. Normals come from
/// the profile's slope and face the side to the right of its direction of
/// travel - walking out along +x at constant radius faces outwards, walking
/// in towards the axis at constant x faces +x. Repeat a point to put a hard
/// crease there.
pub fn lathe(
    b: &mut MeshBuilder,
    centre: Vec3,
    rot: Quat,
    profile: &[(f32, f32)],
    sides: usize,
    colour: Vec3,
) {
    lathe_arc(b, centre, rot, profile, sides, colour, (0.0, TAU));
}

/// [`lathe`] over only the angles `arc.0..arc.1` - the visor on a helmet.
pub fn lathe_arc(
    b: &mut MeshBuilder,
    centre: Vec3,
    rot: Quat,
    profile: &[(f32, f32)],
    sides: usize,
    colour: Vec3,
    arc: (f32, f32),
) {
    let n = profile.len();
    let at = |i: usize| Vec2::from(profile[i]);
    let normal_at = |i: usize| -> Vec2 {
        let p = at(i);
        // A repeated point is a crease: the first copy takes the slope of the
        // span before it, the second the span after, never across the corner.
        let prev = if i > 0 { at(i - 1) } else { p };
        let next = if i + 1 < n { at(i + 1) } else { p };
        let d = if next == p {
            p - prev
        } else if prev == p {
            next - p
        } else {
            next - prev
        };
        Vec2::new(-d.y, d.x).normalize_or(Vec2::Y)
    };
    let angles: Vec<(f32, f32)> = (0..=sides)
        .map(|s| (arc.0 + (arc.1 - arc.0) * s as f32 / sides as f32).sin_cos())
        .collect();
    let first = b.vertices.len() as u16;
    for (i, &(x, r)) in profile.iter().enumerate() {
        let nrm = normal_at(i);
        for &(sin, cos) in &angles {
            let local = Vec3::new(x, r * sin, r * cos);
            let normal = Vec3::new(nrm.x, nrm.y * sin, nrm.y * cos);
            b.vertex(centre + rot * local, rot * normal, colour);
        }
    }
    let row = sides as u16 + 1;
    for i in 0..n as u16 - 1 {
        for s in 0..sides as u16 {
            let a = first + i * row + s;
            let c = a + row;
            b.indices.extend_from_slice(&[a, c, a + 1, a + 1, c, c + 1]);
        }
    }
}

/// How a [`loft`] is finished.
#[derive(Clone, Copy)]
pub struct Loft {
    /// Join each section's last point back to its first.
    pub closed: bool,
    /// Fan the first and last sections shut.
    pub caps: bool,
    /// Share normals round each section (curved panels) rather than shading
    /// every facet flat (crisp, folded sheet).
    pub smooth: bool,
}

/// A skin stretched through `sections`, each an equal-length ring of points -
/// how bodywork is drawn: a handful of cross-sections front to back. Faces
/// are turned to face away from the sections' centroids, so a section's
/// points can run either way round. Repeat a point to crease a smooth loft.
pub fn loft(b: &mut MeshBuilder, sections: &[Vec<Vec3>], style: Loft, colour: Vec3) {
    let rows = sections.len();
    let cols = sections[0].len();
    let centroid =
        |s: &[Vec3]| s.iter().copied().fold(Vec3::ZERO, |acc, p| acc + p) / s.len() as f32;
    let centres: Vec<Vec3> = sections.iter().map(|s| centroid(s)).collect();
    let segs = if style.closed { cols } else { cols - 1 };

    // Area-weighted face normals, turned outwards.
    let face = |r: usize, c: usize| -> Vec3 {
        let c1 = (c + 1) % cols;
        let (a, bb) = (sections[r][c], sections[r][c1]);
        let (d, e) = (sections[r + 1][c], sections[r + 1][c1]);
        let n = (e - a).cross(d - bb);
        let mid = (a + bb + d + e) * 0.25;
        let inside = (centres[r] + centres[r + 1]) * 0.5;
        if n.dot(mid - inside) < 0.0 {
            -n
        } else {
            n
        }
    };

    if style.smooth {
        let mut normals = vec![Vec3::ZERO; rows * cols];
        for r in 0..rows - 1 {
            for c in 0..segs {
                let n = face(r, c);
                let c1 = (c + 1) % cols;
                for (rr, cc) in [(r, c), (r, c1), (r + 1, c), (r + 1, c1)] {
                    normals[rr * cols + cc] += n;
                }
            }
        }
        let first = b.vertices.len() as u16;
        for r in 0..rows {
            for c in 0..cols {
                let n = normals[r * cols + c].normalize_or(Vec3::Y);
                b.vertex(sections[r][c], n, colour);
            }
        }
        for r in 0..rows as u16 - 1 {
            for c in 0..segs as u16 {
                let c1 = (c + 1) % cols as u16;
                let a = first + r * cols as u16;
                let d = a + cols as u16;
                b.indices
                    .extend_from_slice(&[a + c, d + c, a + c1, a + c1, d + c, d + c1]);
            }
        }
    } else {
        for r in 0..rows - 1 {
            for c in 0..segs {
                let n = face(r, c).normalize_or(Vec3::Y);
                let c1 = (c + 1) % cols;
                let quad = [
                    sections[r][c],
                    sections[r][c1],
                    sections[r + 1][c1],
                    sections[r + 1][c],
                ];
                if (quad[0] - quad[1]).length_squared() < 1e-10
                    && (quad[2] - quad[3]).length_squared() < 1e-10
                {
                    continue;
                }
                flat(b, &quad, n, colour);
            }
        }
    }

    if style.caps {
        for (r, toward) in [(0, 1), (rows - 1, rows - 2)] {
            let mut n = (centres[r] - centres[toward]).normalize_or(Vec3::Y);
            let ring = &sections[r];
            // Use the ring's own plane where it has one.
            let plane = (ring[cols / 3] - ring[0]).cross(ring[2 * cols / 3] - ring[0]);
            if plane.length_squared() > 1e-8 {
                let p = plane.normalize();
                n = if p.dot(n) < 0.0 { -p } else { p };
            }
            let hub = b.vertex(centres[r], n, colour);
            let start = b.vertices.len() as u16;
            for &p in ring {
                b.vertex(p, n, colour);
            }
            for c in 0..cols as u16 {
                let c1 = (c + 1) % cols as u16;
                if !style.closed && c1 == 0 {
                    break;
                }
                b.indices.extend_from_slice(&[hub, start + c, start + c1]);
            }
        }
    }
}

/// One flat polygon (a fan from its first corner) with a given normal.
pub fn flat(b: &mut MeshBuilder, corners: &[Vec3], normal: Vec3, colour: Vec3) {
    let first = b.vertices.len() as u16;
    for &p in corners {
        b.vertex(p, normal, colour);
    }
    for i in 1..corners.len() as u16 - 1 {
        b.indices
            .extend_from_slice(&[first, first + i, first + i + 1]);
    }
}

/// A box in the frame (`centre`, `rot`) with every edge bevelled by `bevel` -
/// machined and moulded parts, which a sharp box makes read as a crate.
pub fn rounded_box(b: &mut MeshBuilder, centre: Vec3, rot: Quat, half: Vec3, bevel: f32, c: Vec3) {
    let e = bevel.min(half.min_element() * 0.9);
    let (hx, hy, hz) = (half.x, half.y, half.z);
    // An octagonal section in xy, lofted through four stations along z.
    let ring = |z: f32, inset: f32| -> Vec<Vec3> {
        let (x, y) = (hx - inset, hy - inset);
        let k = (e - inset).max(0.0);
        [
            (x, y - k),
            (x - k, y),
            (-x + k, y),
            (-x, y - k),
            (-x, -y + k),
            (-x + k, -y),
            (x - k, -y),
            (x, -y + k),
        ]
        .iter()
        .map(|&(px, py)| centre + rot * Vec3::new(px, py, z))
        .collect()
    };
    let sections = vec![
        ring(-hz, e),
        ring(-hz + e, 0.0),
        ring(hz - e, 0.0),
        ring(hz, e),
    ];
    loft(
        b,
        &sections,
        Loft {
            closed: true,
            caps: true,
            smooth: false,
        },
        c,
    );
}

/// Mirrors a half-section (x >= 0, listed bottom to top) into a full ring
/// round the centreline, at depth `z`.
pub fn mirrored(half: &[(f32, f32)], z: f32) -> Vec<Vec3> {
    let mut ring: Vec<Vec3> = half.iter().map(|&(x, y)| Vec3::new(x, y, z)).collect();
    ring.extend(
        half.iter()
            .rev()
            .filter(|&&(x, _)| x > 1e-4)
            .map(|&(x, y)| Vec3::new(-x, y, z)),
    );
    ring
}
