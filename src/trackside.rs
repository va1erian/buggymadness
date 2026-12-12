//! Race furniture along the road race's circuit: marker posts, tyre walls on
//! the outside of tight bends, billboards on the straights, and the start -
//! a light gantry over the line and a grandstand beside it.
//!
//! Built once per race from the course's route, in sections a couple of
//! hundred metres long so the ones far from the camera can be skipped. It is
//! there to frame the track and give the eye something to judge speed and
//! corners by. The posts, tyre walls and billboards are [`crate::props`]: a
//! car knocks them flying. None of it stands in a town, whose streets are
//! furnished by [`crate::townscape`].

use macroquad::models::Mesh;
use macroquad::prelude::*;

use crate::course::{Course, GRID_LANE, GRID_ROW};
use crate::gpu::GpuMesh;
use crate::mesh::MeshBuilder;
use crate::noise::Rng;
use crate::props::{PropDef, PropSink, Shape};
use crate::route::Route;
use crate::terrain::Terrain;

/// Length of route each section covers, in metres.
const SECTION: f32 = 200.0;
/// Distance beyond which a section is not drawn, in metres.
const DRAW_DISTANCE: f32 = 650.0;
/// Spacing of the marker posts, in metres.
const POST_SPACING: f32 = 25.0;
/// Lateral offset of marker posts and billboards, in metres from the
/// centreline: beyond the carriageway (9 m) and its shoulder.
const POST_OFFSET: f32 = 12.0;
/// Tightest radius, in metres, that still counts as a straight for a
/// billboard, and the radius under which a bend gets a tyre wall.
const STRAIGHT_RADIUS: f32 = 400.0;
const TYRE_WALL_RADIUS: f32 = 95.0;

/// A marker post: a plastic delineator, its collision box stopping at the
/// ground it is sunk into.
const POST_MASS: f32 = 12.0;
const POST_SHAPE: [Shape; 1] = [Shape::new(
    Vec3::new(0.0, 0.65, 0.0),
    Vec3::new(0.1, 0.6, 0.1),
)];
/// A stack of two tyres in a tyre wall.
const TYRES_MASS: f32 = 50.0;
const TYRE_HALF: Vec3 = Vec3::new(0.62, 0.21, 0.55);
const TYRES_SHAPE: [Shape; 2] = [
    Shape::new(Vec3::new(0.0, 0.2, 0.0), TYRE_HALF),
    Shape::new(Vec3::new(0.0, 0.62, 0.0), TYRE_HALF),
];
/// A billboard: two posts and the board across their tops.
const BILLBOARD_MASS: f32 = 160.0;
const BILLBOARD_SHAPE: [Shape; 3] = [
    Shape::new(Vec3::new(-3.2, 1.5, 0.0), Vec3::new(0.12, 1.4, 0.12)),
    Shape::new(Vec3::new(3.2, 1.5, 0.0), Vec3::new(0.12, 1.4, 0.12)),
    Shape::new(Vec3::new(0.0, 3.3, 0.0), Vec3::new(3.6, 0.9, 0.1)),
];

/// One stretch of trackside furniture.
pub struct Section {
    centre: Vec3,
    mesh: Mesh,
    /// The mesh on the GPU, once [`Trackside::upload`] has put it there.
    gpu: Option<GpuMesh>,
}

pub struct Trackside {
    sections: Vec<Section>,
    uploaded: bool,
    /// The knockable furniture, until [`Self::take_props`] hands it on.
    props: Vec<PropDef>,
}

/// Signed turn per metre at `s`: positive when the road bends towards
/// `(-dir.y, dir.x)` (the side [`Course::grid_slot`] calls right).
fn curvature(route: &Route, s: f32) -> f32 {
    let (_, a) = route.at(s - 10.0);
    let (_, b) = route.at(s + 10.0);
    (a.x * b.y - a.y * b.x).asin() / 20.0
}

/// Height of the start gantry's beam above the road at the line, in metres.
pub const GANTRY_HEIGHT: f32 = 8.5;

fn ground(terrain: &Terrain, p: Vec2) -> Vec3 {
    Vec3::new(p.x, terrain.height(p.x, p.y), p.y)
}

fn yaw_of(dir: Vec2) -> f32 {
    (-dir.y).atan2(dir.x)
}

impl Trackside {
    pub fn build(course: &Course, terrain: &Terrain) -> Self {
        let route = &course.route;
        let length = route.length();
        let mut rng = Rng::new(terrain.seed ^ 0x7A3C_51DE);
        let count = (length / SECTION).ceil().max(1.0) as usize;
        let mut builders: Vec<MeshBuilder> = (0..count).map(|_| MeshBuilder::new()).collect();
        let section_of = |s: f32| ((s.rem_euclid(length) / SECTION) as usize).min(count - 1);
        let mut props = PropSink::default();

        // Through a town the street has kerbs, lamps and buildings of its
        // own (see `townscape`), and none of this; nor do a bridge's deck, a
        // tunnel's bore (or the hill over it), or a junction where a closed
        // side road leaves - see `civil`.
        let in_town = |p: Vec2| terrain.in_town(p, 8.0) || terrain.structures().spans(p, 12.0);

        // Marker posts, both sides, white with a red (right) or white (left)
        // reflector band, like a road's delineators.
        let mut s = 0.0;
        while s < length {
            let (centre, dir) = route.at(s);
            if in_town(centre) {
                s += POST_SPACING;
                continue;
            }
            let right = Vec2::new(-dir.y, dir.x);
            for side in [-1.0f32, 1.0] {
                let foot = ground(terrain, centre + right * POST_OFFSET * side);
                let spin = Quat::from_rotation_y(yaw_of(dir));
                let band = if side > 0.0 {
                    Vec3::new(0.85, 0.08, 0.06)
                } else {
                    Vec3::splat(0.95)
                };
                props.add(foot, spin, POST_MASS, &POST_SHAPE, |b| {
                    b.box_at(
                        foot + Vec3::Y * 0.5,
                        spin,
                        Vec3::ZERO,
                        Vec3::new(0.09, 0.75, 0.09),
                        Vec3::splat(0.88),
                        1.0,
                    );
                    b.box_at(
                        foot + Vec3::Y * 1.05,
                        spin,
                        Vec3::ZERO,
                        Vec3::new(0.1, 0.1, 0.1),
                        band,
                        1.0,
                    );
                });
            }
            s += POST_SPACING;
        }

        // Tyre walls on the outside of tight bends.
        let mut s = 0.0;
        while s < length {
            let k = curvature(route, s);
            if k.abs() > 1.0 / TYRE_WALL_RADIUS && !in_town(route.at(s).0) {
                let (centre, dir) = route.at(s);
                let right = Vec2::new(-dir.y, dir.x);
                // Bending towards `right` puts the outside on the left.
                let outside = -k.signum();
                let p = centre + right * outside * 14.5;
                let foot = ground(terrain, p);
                let painted = ((s / 1.3) as i64) % 4 == 0;
                let colour = if painted {
                    Vec3::new(0.85, 0.85, 0.85)
                } else {
                    Vec3::splat(0.07)
                };
                let spin = Quat::from_rotation_y(yaw_of(dir));
                props.add(foot, spin, TYRES_MASS, &TYRES_SHAPE, |b| {
                    for layer in 0..2 {
                        b.box_at(
                            foot + Vec3::Y * (0.2 + 0.42 * layer as f32),
                            spin,
                            Vec3::ZERO,
                            TYRE_HALF,
                            colour * (1.0 - 0.1 * layer as f32),
                            1.0,
                        );
                    }
                });
            }
            s += 1.3;
        }

        // Billboards on the straights, alternating sides.
        let palette = [
            Vec3::new(0.85, 0.12, 0.10),
            Vec3::new(0.10, 0.35, 0.80),
            Vec3::new(0.95, 0.75, 0.10),
            Vec3::new(0.12, 0.60, 0.25),
            Vec3::new(0.92, 0.92, 0.92),
        ];
        let mut s = course.start_s + 120.0;
        let mut side = 1.0f32;
        while s < course.start_s + length - 80.0 {
            let straight = (-3..=3)
                .all(|k| curvature(route, s + k as f32 * 15.0).abs() < 1.0 / STRAIGHT_RADIUS);
            if straight && !in_town(route.at(s).0) {
                let (centre, dir) = route.at(s);
                let right = Vec2::new(-dir.y, dir.x);
                let p = centre + right * side * (POST_OFFSET + 3.0);
                let foot = ground(terrain, p);
                let spin = Quat::from_rotation_y(yaw_of(dir));
                let colour = palette[(rng.next_u64() % palette.len() as u64) as usize];
                let accent = palette[(rng.next_u64() % palette.len() as u64) as usize];
                props.add(foot, spin, BILLBOARD_MASS, &BILLBOARD_SHAPE, |b| {
                    for end in [-1.0f32, 1.0] {
                        b.box_at(
                            foot + Vec3::Y * 1.4,
                            spin,
                            Vec3::new(end * 3.2, 0.0, 0.0),
                            Vec3::new(0.12, 1.6, 0.12),
                            Vec3::splat(0.3),
                            1.0,
                        );
                    }
                    b.box_at(
                        foot + Vec3::Y * 3.3,
                        spin,
                        Vec3::ZERO,
                        Vec3::new(3.6, 0.9, 0.08),
                        colour,
                        1.0,
                    );
                    b.box_at(
                        foot + Vec3::Y * 3.0,
                        spin,
                        Vec3::new(0.0, 0.0, -0.1 * side),
                        Vec3::new(2.6, 0.22, 0.04),
                        accent,
                        1.0,
                    );
                });
                side = -side;
                s += 260.0;
            } else {
                s += 20.0;
            }
        }

        // The start: a gantry over the line with five lights, and a
        // grandstand along the grid.
        let start_section = section_of(course.start_s);
        {
            let b = &mut builders[start_section];
            let (centre, dir) = route.at(course.start_s);
            let right = Vec2::new(-dir.y, dir.x);
            let spin = Quat::from_rotation_y(yaw_of(dir));
            let road = terrain.height(centre.x, centre.y);
            let top = road + GANTRY_HEIGHT;
            let truss = Vec3::new(0.25, 0.25, 0.28);
            for side in [-1.0f32, 1.0] {
                let foot = ground(terrain, centre + right * side * 11.5);
                b.box_at(
                    Vec3::new(foot.x, (foot.y - 1.0 + top) * 0.5, foot.z),
                    spin,
                    Vec3::ZERO,
                    Vec3::new(0.6, (top - foot.y + 1.0) * 0.5, 0.6),
                    truss,
                    1.0,
                );
            }
            let mid = Vec3::new(centre.x, top - 0.6, centre.y);
            b.box_at(mid, spin, Vec3::ZERO, Vec3::new(0.6, 0.6, 11.8), truss, 1.0);
            b.box_at(
                mid - Vec3::Y * 1.3,
                spin,
                Vec3::ZERO,
                Vec3::new(0.3, 0.7, 4.2),
                Vec3::splat(0.08),
                1.0,
            );
            // A chequered banner along the gantry's face: this is the finish
            // line too.
            const BLOCKS: usize = 16;
            for row in 0..2 {
                for k in 0..BLOCKS {
                    let across = (k as f32 + 0.5) / BLOCKS as f32 * 22.0 - 11.0;
                    let white = (k + row) % 2 == 0;
                    b.box_at(
                        mid + Vec3::Y * (0.75 + row as f32 * 0.5),
                        spin,
                        Vec3::new(0.0, 0.0, across),
                        Vec3::new(0.2, 0.25, 11.0 / BLOCKS as f32),
                        if white {
                            Vec3::splat(0.92)
                        } else {
                            Vec3::splat(0.05)
                        },
                        1.0,
                    );
                }
            }
        }

        // Grandstand: stepped tiers on the outside of the grid, with a crowd
        // of coloured specks.
        let stand_side = 1.0f32;
        let stand_from = course.start_s - GRID_ROW * 6.0;
        let stand_to = course.start_s + 25.0;
        let mut s = stand_from;
        let shirts = [
            Vec3::new(0.85, 0.15, 0.12),
            Vec3::new(0.15, 0.30, 0.80),
            Vec3::new(0.95, 0.85, 0.20),
            Vec3::new(0.92, 0.92, 0.92),
            Vec3::new(0.15, 0.55, 0.25),
            Vec3::new(0.95, 0.50, 0.10),
        ];
        while s < stand_to {
            let (centre, dir) = route.at(s);
            let right = Vec2::new(-dir.y, dir.x);
            let spin = Quat::from_rotation_y(yaw_of(dir));
            let b = &mut builders[section_of(s)];
            let base_p = centre + right * stand_side * 20.0;
            let floor = terrain
                .height(base_p.x, base_p.y)
                .min(terrain.height(centre.x, centre.y) + 0.5);
            for tier in 0..5 {
                let out = 18.0 + tier as f32 * 1.4;
                let p = centre + right * stand_side * out;
                let h = floor + 0.6 + tier as f32 * 0.8;
                b.box_at(
                    Vec3::new(p.x, (floor - 2.0 + h) * 0.5, p.y),
                    spin,
                    Vec3::ZERO,
                    Vec3::new(2.05, (h - floor + 2.0) * 0.5, 0.7),
                    Vec3::new(0.55, 0.55, 0.58),
                    1.0,
                );
                for seat in 0..3 {
                    if rng.next_f32() < 0.75 {
                        let along = (seat as f32 - 1.0) * 1.3 + rng.range(-0.2, 0.2);
                        let shirt = shirts[(rng.next_u64() % shirts.len() as u64) as usize];
                        b.box_at(
                            Vec3::new(p.x, h + 0.45, p.y),
                            spin,
                            Vec3::new(along, 0.0, 0.0),
                            Vec3::new(0.22, 0.45, 0.18),
                            shirt,
                            1.0,
                        );
                    }
                }
            }
            // Roof posts and roof every other bay.
            let back = centre + right * stand_side * 25.6;
            let roof = floor + 7.0;
            let fb = ground(terrain, back);
            b.box_at(
                Vec3::new(back.x, (fb.y + roof) * 0.5, back.y),
                spin,
                Vec3::ZERO,
                Vec3::new(0.15, (roof - fb.y) * 0.5, 0.15),
                Vec3::splat(0.35),
                1.0,
            );
            let roof_mid = centre + right * stand_side * 22.6;
            b.box_at(
                Vec3::new(roof_mid.x, roof, roof_mid.y),
                spin,
                Vec3::ZERO,
                Vec3::new(2.1, 0.08, 3.4),
                Vec3::new(0.30, 0.36, 0.48),
                1.0,
            );
            s += 4.2;
        }
        let _ = GRID_LANE;

        let sections = builders
            .into_iter()
            .enumerate()
            .filter(|(_, b)| !b.vertices.is_empty())
            .map(|(i, b)| {
                let (c, _) = route.at((i as f32 + 0.5) * SECTION);
                Section {
                    centre: ground(terrain, c),
                    mesh: b.finish(),
                    gpu: None,
                }
            })
            .collect();
        Self {
            sections,
            uploaded: false,
            props: props.take(),
        }
    }

    /// The knockable furniture, for [`crate::props::Props`]; empty after.
    pub fn take_props(&mut self) -> Vec<PropDef> {
        std::mem::take(&mut self.props)
    }

    /// Puts every section on the GPU, once: they never change, so drawing
    /// them from there beats re-sending their vertices every pass.
    pub fn upload(&mut self) {
        if self.uploaded {
            return;
        }
        self.uploaded = true;
        for section in &mut self.sections {
            section.gpu = GpuMesh::upload(&section.mesh, None);
        }
    }

    /// The GPU copies of the sections near enough to `eye` to be worth drawing.
    pub fn gpu_near(&self, eye: Vec3) -> Vec<&GpuMesh> {
        self.gpu_within(eye, DRAW_DISTANCE)
    }

    /// The GPU copies of the sections within `distance` of `eye`.
    pub fn gpu_within(&self, eye: Vec3, distance: f32) -> Vec<&GpuMesh> {
        self.sections
            .iter()
            .filter(move |s| s.centre.distance(eye) < distance + SECTION)
            .filter_map(|s| s.gpu.as_ref())
            .collect()
    }

    /// The sections near enough to `eye` to be worth drawing, as plain meshes
    /// for a machine without the retained pipeline.
    pub fn meshes_near(&self, eye: Vec3) -> impl Iterator<Item = &Mesh> {
        self.sections
            .iter()
            .filter(move |s| s.centre.distance(eye) < DRAW_DISTANCE + SECTION)
            .map(|s| &s.mesh)
    }
}
