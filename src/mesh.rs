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
    /// While above `0`, surfaces are flagged emissive with this `normal.w`
    /// and skip lighting entirely - `1`, or a [`light_flag`]. Beacons and
    /// markers are meant to glow, and shading them makes their far side read
    /// as solid geometry rather than as light.
    emissive: f32,
    /// How glossy lit surfaces are, `0..=1` - see [`Self::with_gloss`].
    gloss: f32,
    /// The baked sky openness and sun visibility every vertex declares - see
    /// [`Self::with_light`].
    light: (f32, f32),
}

impl MeshBuilder {
    pub fn new() -> Self {
        Self {
            vertices: Vec::new(),
            indices: Vec::new(),
            emissive: 0.0,
            gloss: 1.0,
            light: (1.0, 1.0),
        }
    }

    /// Runs `body` with every vertex declaring `sky` openness and `sun`
    /// visibility (`0..=1` each) in place of the open sky models normally
    /// stand under - for a surface that is enclosed, like the inside of a
    /// tunnel, which the terrain's own lightmap knows nothing about.
    pub fn with_light(&mut self, sky: f32, sun: f32, body: impl FnOnce(&mut Self)) {
        let previous = self.light;
        self.light = (sky, sun);
        body(self);
        self.light = previous;
    }

    /// Runs `body` with lit surfaces scaled to `gloss` (`0` matte, `1` the
    /// full highlight the pass asks for), so rubber and paint stop sharing one
    /// sheen. It rides in `normal.w` - see [`gloss_flag`].
    pub fn with_gloss(&mut self, gloss: f32, body: impl FnOnce(&mut Self)) {
        let previous = self.gloss;
        self.gloss = gloss;
        body(self);
        self.gloss = previous;
    }

    /// Appends one vertex with its own normal - for smooth-shaded surfaces,
    /// where neighbouring faces share it - and returns its index.
    pub fn vertex(&mut self, pos: Vec3, normal: Vec3, base: Vec3) -> u16 {
        let colour = Color::new(base.x.min(1.0), base.y.min(1.0), base.z.min(1.0), 1.0);
        let (sky, sun) = self.light;
        let mut vertex = Vertex::new(pos.x, pos.y, pos.z, sky, sun, colour);
        vertex.normal = normal.extend(self.flag());
        self.vertices.push(vertex);
        (self.vertices.len() - 1) as u16
    }

    /// What `normal.w` carries for the current state: `1` emissive, else
    /// the gloss flag.
    fn flag(&self) -> f32 {
        if self.emissive > 0.0 {
            self.emissive
        } else {
            gloss_flag(self.gloss)
        }
    }

    /// Runs `body` with emissive surfaces enabled.
    pub fn glowing(&mut self, body: impl FnOnce(&mut Self)) {
        self.emissive = 1.0;
        body(self);
        self.emissive = 0.0;
    }

    /// Runs `body` with its surfaces made a light: see [`light_flag`].
    pub fn lamp(&mut self, gain: f32, switched: bool, body: impl FnOnce(&mut Self)) {
        self.emissive = light_flag(gain, switched);
        body(self);
        self.emissive = 0.0;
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
        let flag = self.flag();

        let first = self.vertices.len() as u16;
        for corner in corners {
            // The texture coordinate carries baked lighting; models are not part
            // of the terrain lightmap, so they declare themselves fully open to
            // the sky and unshadowed by any ridge, unless told otherwise.
            let (sky, sun) = self.light;
            let mut vertex = Vertex::new(corner.x, corner.y, corner.z, sky, sun, colour);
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
        // Wound so every face's normal points out of the lump: the shader
        // lights a face by its normal from whichever side it is seen, so one
        // turned inwards reads dark on its sunny side.
        for i in 0..SIDES {
            let j = (i + 1) % SIDES;
            self.triangle(bottom, lower[i], lower[j], base * 0.85, 1.0);
            self.quad(lower[i], upper[i], upper[j], lower[j], base, 1.0);
            self.triangle(upper[j], upper[i], top, base * 1.08, 1.0);
        }
    }

    /// A lump of leaves: [`Self::blob`]'s shape, lit as a canopy rather than a
    /// stone. Each vertex's normal leans from its face's own towards one
    /// pointing out of the whole lump and up a little, so the facets still
    /// read but none faces straight down at the ground - a canopy lets light
    /// through and catches the sky from below its rim, where a flat face
    /// turned downwards would get no sun and only the ground's dark ambient.
    pub fn foliage(
        &mut self,
        centre: Vec3,
        radius: f32,
        height: f32,
        jitter: f32,
        seed: u32,
        base: Vec3,
    ) {
        /// How much of each face's own normal is kept.
        const FACET: f32 = 0.35;
        let first = self.vertices.len();
        self.blob(centre, radius, height, jitter, seed, base);
        let span = Vec3::new(radius, height * 0.5, radius);
        for v in &mut self.vertices[first..] {
            let out = ((v.position - centre) / span).normalize_or(Vec3::Y);
            // Out from the lump, its downward half folded up to the side.
            let soft = Vec3::new(out.x, out.y * 0.5 + 0.5, out.z).normalize_or(Vec3::Y);
            let face = v.normal.truncate();
            let normal = (face * FACET + soft * (1.0 - FACET)).normalize_or(soft);
            v.normal = normal.extend(v.normal.w);
        }
    }

    /// Adds a tapered, uncapped, flat-shaded limb from `from` to `to`, for
    /// geometry scattered by the hundreds rather than drawn up close.
    ///
    /// It has no end caps, since a limb's near end always sits inside its
    /// parent and its far end either forks into more limbs or disappears into
    /// a foliage cluster, so neither cut face is ever visible; and it takes
    /// independent radii for each end, since a tapered profile is what makes
    /// a branch read as a branch rather than a pipe.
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

/// `normal.w` for a lit surface of the given gloss: `0` at full gloss, down
/// to `-0.4` fully matte. The world shader reads `(-0.5, 0)` as a specular
/// scale; `<= -0.5` is the race track's own flag and `> 0` emissive, so the
/// two never collide.
pub fn gloss_flag(gloss: f32) -> f32 {
    -0.4 * (1.0 - gloss.clamp(0.0, 1.0))
}

/// The brightest a light can be over its own colour - see [`light_flag`].
pub const LIGHT_GAIN_MAX: f32 = 16.0;

/// `normal.w` for a light: an emissive surface `1 + gain` times as bright
/// as its colour (`gain` up to [`LIGHT_GAIN_MAX`]), bright enough to bloom
/// and to read as a source at night. A `switched` one - a street lamp, a
/// car's - only comes on with the dusk (`SkyPalette::lamps_on`) and is an
/// ordinary lit surface by day. `1` plus up to `0.9` for the gain, plus one
/// if switched.
pub fn light_flag(gain: f32, switched: bool) -> f32 {
    1.0 + 0.9 * (gain / LIGHT_GAIN_MAX).clamp(0.0, 1.0) + if switched { 1.0 } else { 0.0 }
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

    /// Every flat face `builder` holds, as its centre and its normal: the
    /// mean of a triangle's corners, and the normal its vertices carry.
    fn faces(builder: &MeshBuilder) -> Vec<(Vec3, Vec3)> {
        builder
            .indices
            .chunks(3)
            .map(|t| {
                let v = |i: u16| builder.vertices[i as usize];
                let centre = (v(t[0]).position + v(t[1]).position + v(t[2]).position) / 3.0;
                (centre, v(t[0]).normal.truncate())
            })
            .collect()
    }

    /// A foliage lobe or a stone faces out all round: the shader lights a
    /// face by the normal it carries, from whichever side it is seen, so a
    /// face turned inwards reads dark on its sunny side.
    #[test]
    fn every_face_of_a_blob_faces_outwards() {
        let centre = Vec3::new(2.0, 5.0, -1.0);
        for seed in 0..32 {
            let mut builder = MeshBuilder::new();
            builder.blob(centre, 1.5, 2.0, 0.25, seed, Vec3::splat(0.5));
            for (at, normal) in faces(&builder) {
                assert!(
                    normal.dot(at - centre) > 0.0,
                    "seed {seed}: a face at {at} turns inwards ({normal})"
                );
            }
        }
    }

    /// A limb's sides face out from its axis, whichever way it points.
    #[test]
    fn every_face_of_a_limb_faces_outwards() {
        for to in [Vec3::Y, Vec3::X, Vec3::new(0.3, 0.8, -0.5), -Vec3::Y] {
            let mut builder = MeshBuilder::new();
            builder.limb(Vec3::ZERO, to * 3.0, 0.4, 0.2, Vec3::splat(0.5));
            let axis = to.normalize();
            for (at, normal) in faces(&builder) {
                let out = at - axis * at.dot(axis);
                assert!(normal.dot(out) > 0.0, "toward {to}: a face turns inwards");
            }
        }
    }

    /// A canopy is lit from outside and never as if it faced the ground:
    /// every normal points out of the lump sideways, and none turns more than
    /// a little downwards - the faces that read black when they did. (Its
    /// downward half is folded up on purpose, so below the middle a normal
    /// may lean back over the centre.)
    #[test]
    fn foliage_faces_out_and_never_down_at_the_ground() {
        let centre = Vec3::new(-3.0, 8.0, 4.0);
        for seed in 0..32 {
            let mut builder = MeshBuilder::new();
            builder.foliage(centre, 1.2, 1.6, 0.25, seed, Vec3::splat(0.5));
            for v in &builder.vertices {
                let n = v.normal.truncate();
                let side = (v.position - centre) * Vec3::new(1.0, 0.0, 1.0);
                if side.length() > 0.1 {
                    assert!(n.dot(side) > 0.0, "seed {seed}: a normal turns inwards");
                }
                assert!(n.y > -0.4, "seed {seed}: a normal faces the ground ({n})");
            }
        }
    }
}
