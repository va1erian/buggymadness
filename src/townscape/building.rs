//! One building's model: plinth, walls, windows, doors and shopfronts, and
//! its roof.

use macroquad::prelude::*;

use super::palette::{self, Code, Palette, GLASS, ROOFING, STONE, WOOD};
use crate::mesh::MeshBuilder;
use crate::world::settlements::{perp, Building, Roof, Use, STOREY};

/// How far a roof overhangs the walls, in metres.
const EAVES: f32 = 0.45;
/// How far windows, doors and shopfronts stand proud of their wall, in
/// metres: enough that the depth buffer still tells them apart from it at
/// the far end of the towns' draw distance.
const FACE_OFFSET: f32 = 0.12;
/// Spacing of windows along a facade, in metres.
const WINDOW_PITCH: f32 = 3.0;
/// A church tower's height above the ground floor, and its spire's on top.
const TOWER: f32 = 15.0;
const SPIRE: f32 = 9.0;

/// A building's own frame: `x` along the street, `z` across it (towards
/// [`perp`] of `along`), `y` up, with world heights kept absolute.
struct Frame {
    origin: Vec3,
    rot: Quat,
}

impl Frame {
    fn new(building: &Building) -> Self {
        let a = building.along;
        Self {
            origin: Vec3::new(building.centre.x, 0.0, building.centre.y),
            rot: Quat::from_rotation_y((-a.y).atan2(a.x)),
        }
    }

    fn at(&self, x: f32, y: f32, z: f32) -> Vec3 {
        self.origin + self.rot * Vec3::new(x, y, z)
    }

    fn dir(&self, x: f32, z: f32) -> Vec3 {
        self.rot * Vec3::new(x, 0.0, z)
    }

    /// A box in this frame round `(x, z)` = `at`, from `y.0` up to `y.1`.
    fn block(
        &self,
        b: &mut MeshBuilder,
        at: Vec2,
        half: Vec2,
        y: (f32, f32),
        colour: Vec3,
        code: Code,
    ) {
        let (y0, y1) = y;
        let mid = (y0 + y1) * 0.5;
        b.box_at(
            self.origin,
            self.rot,
            Vec3::new(at.x, mid, at.y),
            Vec3::new(half.x, ((y1 - y0) * 0.5).max(0.02), half.y),
            colour,
            code.alpha(),
        );
    }
}

/// A flat rectangle facing `normal` (horizontal), centred on `centre`.
fn panel(
    b: &mut MeshBuilder,
    centre: Vec3,
    normal: Vec3,
    (width, height): (f32, f32),
    colour: Vec3,
    code: Code,
) {
    let right = Vec3::Y.cross(normal) * (width * 0.5);
    let up = Vec3::Y * (height * 0.5);
    let first = b.vertices.len();
    b.quad(
        centre - right - up,
        centre + right - up,
        centre + right + up,
        centre - right + up,
        colour,
        code.alpha(),
    );
    if code == Code::Glass {
        // Glass carries its own UV for the shader to frame and glaze it by,
        // plus a seed from its position in whole steps of two on `u`, so
        // each window gets its own curtains and tilt.
        let seed = (centre.x * 7.13 + centre.y * 3.71 + centre.z * 5.29).abs() as u32 % 61;
        let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        for (vertex, (u, v)) in b.vertices[first..].iter_mut().zip(corners) {
            vertex.uv = Vec2::new(u + seed as f32 * 2.0, v);
        }
    }
}

/// A row of windows on one face of the walls, every floor from `first`.
fn windows(
    b: &mut MeshBuilder,
    frame: &Frame,
    building: &Building,
    face: Vec2,
    length: f32,
    first: u8,
    height: f32,
) {
    let count = ((length - 1.2) / WINDOW_PITCH).floor() as i32;
    if count < 1 {
        return;
    }
    let normal = frame.dir(face.x, face.y);
    let along = Vec2::new(face.y, -face.x).abs();
    let reach = Vec2::new(building.half.x, building.half.y) * face.abs();
    let offset = reach + face.abs() * FACE_OFFSET;
    for floor in first..building.floors {
        let y = building.base + floor as f32 * STOREY + 0.9 + height * 0.5;
        for k in 0..count {
            let t = (k as f32 + 0.5) / count as f32 - 0.5;
            let p = face * offset + along * t * length;
            panel(
                b,
                frame.at(p.x, y, p.y),
                normal,
                (1.25, height),
                GLASS,
                Code::Glass,
            );
        }
    }
}

/// Adds `building` to `b`.
pub(super) fn build(b: &mut MeshBuilder, building: &Building, palette: &Palette) {
    let frame = Frame::new(building);
    let half = building.half;
    let (base, foot) = (building.base, building.foot);
    let wall = palette.wall(building.kind, building.tone);
    let wall_code = if building.kind == Use::Church {
        Code::Stone
    } else {
        Code::for_wall(wall)
    };
    let eaves = base + building.wall_height();
    // Which way along the frame's z the street lies.
    let street = building.front.dot(perp(building.along)).signum();

    // Plinth down to the lowest ground round the footprint, then the walls.
    frame.block(
        b,
        Vec2::new(0.0, 0.0),
        half + Vec2::splat(0.12),
        (foot, base + 0.35),
        STONE,
        Code::Stone,
    );
    frame.block(
        b,
        Vec2::new(0.0, 0.0),
        half,
        (base + 0.35, eaves),
        wall,
        wall_code,
    );

    // Windows on every face long enough for them; a shop's ground floor is a
    // shopfront instead on the street side.
    let tall = if building.kind == Use::Block {
        1.7
    } else {
        1.4
    };
    let shop = building.kind == Use::Shop;
    for (face, length) in [
        (Vec2::new(0.0, street), half.x * 2.0),
        (Vec2::new(0.0, -street), half.x * 2.0),
        (Vec2::new(1.0, 0.0), half.y * 2.0),
        (Vec2::new(-1.0, 0.0), half.y * 2.0),
    ] {
        let first = u8::from(shop && face.y == street);
        windows(b, &frame, building, face, length, first, tall);
    }

    // The street door, or the shopfront and its awning.
    let front_z = street * (half.y + FACE_OFFSET);
    let normal = frame.dir(0.0, street);
    if shop {
        let width = half.x * 2.0 - 1.6;
        panel(
            b,
            frame.at(0.0, base + 1.75, front_z),
            normal,
            (width, 2.4),
            GLASS,
            Code::Glass,
        );
        panel(
            b,
            frame.at(0.0, base + 3.2, front_z + street * 0.04),
            normal,
            (width + 0.4, 0.5),
            WOOD,
            Code::Timber,
        );
        let awning = palette::pick(palette.awnings, building.tone >> 4);
        frame.block(
            b,
            Vec2::new(0.0, street * (half.y + 0.7)),
            Vec2::new(half.x - 0.6, 0.7),
            (base + 2.95, base + 3.1),
            awning,
            Code::Paint,
        );
    } else {
        let door = if building.kind == Use::Church {
            2.0
        } else {
            1.1
        };
        let x = if building.kind == Use::Church {
            half.x * 0.3
        } else {
            0.0
        };
        panel(
            b,
            frame.at(x, base + 0.35 + 1.1, front_z),
            normal,
            (door, 2.2),
            WOOD,
            Code::Timber,
        );
    }

    match building.roof {
        Roof::Gable => gable(
            b,
            &frame,
            building,
            eaves,
            palette.roof(building.tone),
            (wall, wall_code),
        ),
        Roof::Flat => flat(b, &frame, building, eaves),
    }

    if building.kind == Use::Church {
        tower(b, &frame, building);
    } else if building.roof == Roof::Gable && building.tone.is_multiple_of(3) {
        // A chimney.
        let ridge = eaves + half.y.min(half.x) * 0.9;
        frame.block(
            b,
            Vec2::new(half.x * 0.55, -half.y * 0.25),
            Vec2::new(0.35, 0.35),
            (eaves, ridge + 0.6),
            STONE * 0.9,
            Code::Brick,
        );
    }
}

/// A pitched roof with its ridge along the building's length.
fn gable(
    b: &mut MeshBuilder,
    frame: &Frame,
    building: &Building,
    eaves: f32,
    roof: Vec3,
    (wall, wall_code): (Vec3, Code),
) {
    let (hx, hz) = (building.half.x, building.half.y);
    let rise = hz.min(hx) * 0.9;
    let ridge = eaves + rise;
    let (x, z) = (hx + EAVES, hz + EAVES);
    let low = eaves - EAVES * rise / hz;
    for side in [1.0f32, -1.0] {
        let (a, bb, c, d) = (
            frame.at(-x * side, low, z * side),
            frame.at(x * side, low, z * side),
            frame.at(x * side, ridge, 0.0),
            frame.at(-x * side, ridge, 0.0),
        );
        b.quad(a, bb, c, d, roof, Code::Tiles.alpha());
        // The underside, so the overhang is not see-through from below.
        b.quad(d, c, bb, a, roof * 0.5, Code::Timber.alpha());
        // The gable end's triangle of wall.
        b.triangle(
            frame.at(hx * side, eaves, hz * side),
            frame.at(hx * side, eaves, -hz * side),
            frame.at(hx * side, ridge, 0.0),
            wall,
            wall_code.alpha(),
        );
    }
}

/// A flat roof behind a parapet, with some plant on top of a taller block.
fn flat(b: &mut MeshBuilder, frame: &Frame, building: &Building, eaves: f32) {
    let (hx, hz) = (building.half.x, building.half.y);
    let top = eaves + 0.9;
    let trim = palette::pick(&[STONE * 1.2, ROOFING * 1.4], building.tone >> 3);
    frame.block(
        b,
        Vec2::new(0.0, 0.0),
        Vec2::new(hx - 0.2, hz - 0.2),
        (eaves - 0.1, eaves + 0.05),
        ROOFING,
        Code::Roofing,
    );
    for (x, z, half) in [
        (0.0, hz - 0.15, Vec2::new(hx, 0.15)),
        (0.0, -hz + 0.15, Vec2::new(hx, 0.15)),
        (hx - 0.15, 0.0, Vec2::new(0.15, hz)),
        (-hx + 0.15, 0.0, Vec2::new(0.15, hz)),
    ] {
        frame.block(
            b,
            Vec2::new(x, z),
            half,
            (eaves - 0.2, top),
            trim,
            Code::Stone,
        );
    }
    if building.floors >= 4 {
        let size = Vec2::new(hx.min(4.0) * 0.6, hz.min(4.0) * 0.6);
        let x = if building.tone & 1 == 0 {
            hx * 0.3
        } else {
            -hx * 0.3
        };
        frame.block(
            b,
            Vec2::new(x, 0.0),
            size,
            (eaves, eaves + 2.2),
            ROOFING * 1.25,
            Code::Paint,
        );
    }
}

/// A church's square tower at one end, and its spire.
fn tower(b: &mut MeshBuilder, frame: &Frame, building: &Building) {
    let base = building.base;
    let half = Vec2::splat(2.6);
    let x = -building.half.x + half.x;
    frame.block(
        b,
        Vec2::new(x, 0.0),
        half + Vec2::splat(0.1),
        (building.foot, base + 0.35),
        STONE,
        Code::Stone,
    );
    frame.block(
        b,
        Vec2::new(x, 0.0),
        half,
        (base + 0.35, base + TOWER),
        STONE * 1.15,
        Code::Stone,
    );
    // Belfry openings on all four sides.
    for (fx, fz) in [(1.0f32, 0.0f32), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        let p = Vec2::new(x, 0.0) + Vec2::new(fx, fz) * (half.x + FACE_OFFSET);
        panel(
            b,
            frame.at(p.x, base + TOWER - 2.2, p.y),
            frame.dir(fx, fz),
            (1.3, 2.4),
            GLASS * 0.6,
            Code::Paint,
        );
    }
    let apex = frame.at(x, base + TOWER + SPIRE, 0.0);
    let corners = [
        frame.at(x - half.x, base + TOWER, -half.y),
        frame.at(x + half.x, base + TOWER, -half.y),
        frame.at(x + half.x, base + TOWER, half.y),
        frame.at(x - half.x, base + TOWER, half.y),
    ];
    let slate = Vec3::new(0.24, 0.26, 0.30);
    for k in 0..4 {
        b.triangle(
            corners[(k + 1) % 4],
            corners[k],
            apex,
            slate,
            Code::Tiles.alpha(),
        );
    }
}
