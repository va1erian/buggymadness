//! A small mesh assembly helper.
//!
//! Both the scenery in the terrain chunks and the models drawn every frame are
//! built from the same two primitives, so the builder lives here rather than in
//! either of its callers.

use macroquad::color::Color;
use macroquad::math::{Quat, Vec3};
use macroquad::models::{Mesh, Vertex};

/// Accumulates triangles into a single mesh.
pub struct MeshBuilder {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u16>,
    /// While set, surfaces are flagged emissive and skip lighting entirely.
    /// Beacons and markers are meant to glow, and shading them makes their far
    /// side read as solid geometry rather than as light.
    emissive: bool,
}

impl MeshBuilder {
    pub fn new() -> Self {
        Self {
            vertices: Vec::new(),
            indices: Vec::new(),
            emissive: false,
        }
    }

    /// Runs `body` with emissive surfaces enabled.
    pub fn glowing(&mut self, body: impl FnOnce(&mut Self)) {
        self.emissive = true;
        body(self);
        self.emissive = false;
    }

    pub fn finish(self) -> Mesh {
        Mesh {
            vertices: self.vertices,
            indices: self.indices,
            texture: None,
        }
    }

    /// Adds one triangle, wound counter-clockwise from `a`.
    pub fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, base: Vec3, alpha: f32) {
        let normal = (b - a).cross(c - a).normalize_or(Vec3::Y);
        let first = self.push_face(normal, base, alpha, &[a, b, c]);
        self.indices
            .extend_from_slice(&[first, first + 1, first + 2]);
    }

    /// Adds one quad, wound counter-clockwise from `a`.
    pub fn quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, base: Vec3, alpha: f32) {
        let normal = (b - a).cross(d - a).normalize_or(Vec3::Y);
        let first = self.push_face(normal, base, alpha, &[a, b, c, d]);
        self.indices
            .extend_from_slice(&[first, first + 1, first + 2, first, first + 2, first + 3]);
    }

    /// Appends the vertices of one flat face and returns the index of the first.
    ///
    /// The colour written here is albedo, not a shaded result: lighting is done
    /// per pixel, and `normal.w` tells the shader which model to use.
    fn push_face(&mut self, normal: Vec3, base: Vec3, alpha: f32, corners: &[Vec3]) -> u16 {
        let colour = Color::new(base.x.min(1.0), base.y.min(1.0), base.z.min(1.0), alpha);
        let flag = if self.emissive { 1.0 } else { 0.0 };

        let first = self.vertices.len() as u16;
        for corner in corners {
            // The texture coordinate carries baked lighting; models are not part
            // of the terrain lightmap, so they declare themselves fully open to
            // the sky and unshadowed by any ridge.
            let mut vertex = Vertex::new(corner.x, corner.y, corner.z, 1.0, 1.0, colour);
            vertex.normal = normal.extend(flag);
            self.vertices.push(vertex);
        }
        first
    }

    /// Adds an axis-aligned box in local space, transformed into the world by
    /// `pos` and `rot`.
    pub fn box_at(
        &mut self,
        pos: Vec3,
        rot: Quat,
        centre: Vec3,
        half: Vec3,
        base: Vec3,
        alpha: f32,
    ) {
        let corner = |x: f32, y: f32, z: f32| {
            pos + rot * (centre + Vec3::new(half.x * x, half.y * y, half.z * z))
        };

        let (l, r) = (-1.0, 1.0);
        let bottom_back_left = corner(l, l, l);
        let bottom_back_right = corner(r, l, l);
        let bottom_front_right = corner(r, l, r);
        let bottom_front_left = corner(l, l, r);
        let top_back_left = corner(l, r, l);
        let top_back_right = corner(r, r, l);
        let top_front_right = corner(r, r, r);
        let top_front_left = corner(l, r, r);

        self.quad(
            top_back_left,
            top_front_left,
            top_front_right,
            top_back_right,
            base,
            alpha,
        );
        self.quad(
            bottom_back_left,
            bottom_back_right,
            bottom_front_right,
            bottom_front_left,
            base * 0.55,
            alpha,
        );
        self.quad(
            bottom_front_left,
            bottom_front_right,
            top_front_right,
            top_front_left,
            base,
            alpha,
        );
        self.quad(
            bottom_back_right,
            bottom_back_left,
            top_back_left,
            top_back_right,
            base,
            alpha,
        );
        self.quad(
            bottom_back_left,
            bottom_front_left,
            top_front_left,
            top_back_left,
            base,
            alpha,
        );
        self.quad(
            bottom_front_right,
            bottom_back_right,
            top_back_right,
            top_front_right,
            base,
            alpha,
        );
    }

    /// Adds a cylinder centred on the world point `hub`, its axis along the X
    /// axis of the frame `rot`. Used for the wheels.
    ///
    /// Alternating side facets are shaded differently so the wheel visibly
    /// rotates - the cheapest possible tyre tread.
    pub fn cylinder(&mut self, hub: Vec3, rot: Quat, radius: f32, half_width: f32, base: Vec3) {
        const SIDES: usize = 12;

        let point = |angle: f32, x: f32| {
            hub + rot * Vec3::new(x, angle.sin() * radius, angle.cos() * radius)
        };
        let hub_left = hub - rot * Vec3::X * half_width;
        let hub_right = hub + rot * Vec3::X * half_width;

        for i in 0..SIDES {
            let a0 = i as f32 / SIDES as f32 * std::f32::consts::TAU;
            let a1 = (i + 1) as f32 / SIDES as f32 * std::f32::consts::TAU;
            let tread = if i % 2 == 0 { base } else { base * 1.9 };

            let outer_left_0 = point(a0, -half_width);
            let outer_left_1 = point(a1, -half_width);
            let outer_right_0 = point(a0, half_width);
            let outer_right_1 = point(a1, half_width);

            self.quad(
                outer_left_0,
                outer_right_0,
                outer_right_1,
                outer_left_1,
                tread,
                1.0,
            );
            // End caps, as proper triangle fans. Building them as degenerate
            // quads collapses the cross product that derives the normal, and the
            // caps end up lit as though they faced straight up.
            self.triangle(hub_left, outer_left_1, outer_left_0, base * 1.15, 1.0);
            self.triangle(hub_right, outer_right_0, outer_right_1, base * 1.15, 1.0);
        }
    }

    /// Adds a tapered, uncapped limb from `from` to `to` - a cheaper cousin of
    /// [`Self::cylinder`] for geometry that is scattered by the hundreds
    /// rather than drawn once per wheel.
    ///
    /// Two savings over `cylinder`, both wrong to pay for something a limb
    /// never shows: it has no end caps, since a limb's near end always sits
    /// inside its parent and its far end either forks into more limbs or
    /// disappears into a foliage cluster, so neither cut face is ever
    /// visible; and it takes independent radii for each end rather than
    /// `cylinder`'s constant one, since a tapered profile is what makes a
    /// branch read as a branch rather than a scaled-down wheel.
    /// A faceted lump: two rings of `SIDES` points between a bottom and a top
    /// apex, each point pushed in or out by `jitter` (`0..1`, from a hash of
    /// `seed`), so no two read the same. Foliage lobes and stones both: a
    /// rounded silhouette for 4 * SIDES triangles, where a box reads as a
    /// crate.
    pub fn blob(
        &mut self,
        centre: Vec3,
        radius: f32,
        height: f32,
        jitter: f32,
        seed: u32,
        base: Vec3,
    ) {
        const SIDES: usize = 6;
        let wobble = |i: usize, k: u32| {
            let mut h = (i as u32).wrapping_mul(0x9E37_79B1)
                ^ seed.wrapping_mul(0x85EB_CA77)
                ^ k.wrapping_mul(0xC2B2_AE3D);
            h ^= h >> 15;
            h = h.wrapping_mul(0x2767_79B1);
            h ^= h >> 13;
            1.0 + ((h >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 2.0 * jitter
        };
        let ring = |level: f32, scale: f32, k: u32| -> Vec<Vec3> {
            (0..SIDES)
                .map(|i| {
                    let angle = (i as f32 + 0.5 * k as f32) / SIDES as f32 * std::f32::consts::TAU;
                    let r = radius * scale * wobble(i, k);
                    centre
                        + Vec3::new(
                            angle.cos() * r,
                            level * height * wobble(i, k + 7),
                            angle.sin() * r,
                        )
                })
                .collect()
        };
        let lower = ring(-0.18, 0.95, 1);
        let upper = ring(0.22, 0.85, 2);
        let bottom = centre - Vec3::Y * height * 0.5;
        let top = centre + Vec3::Y * height * 0.5 * wobble(0, 11);
        for i in 0..SIDES {
            let j = (i + 1) % SIDES;
            self.triangle(bottom, lower[j], lower[i], base * 0.85, 1.0);
            self.quad(lower[i], lower[j], upper[j], upper[i], base, 1.0);
            self.triangle(upper[i], upper[j], top, base * 1.08, 1.0);
        }
    }

    pub fn limb(&mut self, from: Vec3, to: Vec3, radius_from: f32, radius_to: f32, base: Vec3) {
        const SIDES: usize = 6;

        let axis = (to - from).normalize_or(Vec3::Y);
        // Any vector not parallel to `axis` gives a stable perpendicular
        // basis via two cross products - the classic "arbitrary up" trick,
        // with a fallback axis for the one direction (straight up) where
        // `Vec3::Y` itself is that parallel vector.
        let up = if axis.dot(Vec3::Y).abs() > 0.99 {
            Vec3::X
        } else {
            Vec3::Y
        };
        let side = axis.cross(up).normalize_or(Vec3::X);
        let forward = side.cross(axis);

        let ring = |centre: Vec3, radius: f32, i: usize| {
            let angle = i as f32 / SIDES as f32 * std::f32::consts::TAU;
            centre + (side * angle.cos() + forward * angle.sin()) * radius
        };

        for i in 0..SIDES {
            let next = (i + 1) % SIDES;
            self.quad(
                ring(from, radius_from, i),
                ring(to, radius_to, i),
                ring(to, radius_to, next),
                ring(from, radius_from, next),
                base,
                1.0,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pins down `push_face`'s fully-open default: the buggy, the CPU-driven
    /// fleet, the flags and the beacon all build through `MeshBuilder` and
    /// must keep this - the dynamic shadow map is what lights moving objects,
    /// and nothing here should quietly start baking terrain lighting into
    /// them the way `chunks::bake_static_lighting` does for static scenery
    /// after the fact.
    #[test]
    fn a_plain_builder_leaves_every_vertex_fully_open() {
        let mut builder = MeshBuilder::new();
        builder.box_at(
            Vec3::new(3.0, 1.0, -2.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::splat(1.0),
            Vec3::splat(0.5),
            1.0,
        );
        assert!(!builder.vertices.is_empty(), "box_at produced no vertices");
        for vertex in &builder.vertices {
            assert_eq!(
                (vertex.uv.x, vertex.uv.y),
                (1.0, 1.0),
                "a mover-style vertex was not left fully open to the sky"
            );
        }
    }
}
