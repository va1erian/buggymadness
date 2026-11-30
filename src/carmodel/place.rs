//! Where a shape or group lands: its frame, the copies `around` spins and
//! `mirror` reflects, and the check that they still fit a part.

use std::f32::consts::TAU;

use macroquad::math::{Quat, Vec3};

use super::prims::frame;
use super::syntax::{Args, Env};
use crate::mesh::MeshBuilder;

/// Copies of a shape or group spun round an axis through the origin.
pub(super) struct Around {
    count: usize,
    axis: Vec3,
    phase: f32,
}

/// Where a shape or group lands: moved by its frame, spun round, mirrored.
pub(super) struct Placement {
    at: Vec3,
    pub rot: Quat,
    scale: f32,
    around: Option<Around>,
    mirror: bool,
}

impl Placement {
    /// The modifiers any shape takes: `mirror`, `around=`, `around_axis=`,
    /// `around_phase=`.
    pub fn modifiers(args: &mut Args, env: &Env) -> Result<Self, String> {
        let around = match args.take("around") {
            Some(text) => {
                let count = env.number(text)?;
                if count.fract() != 0.0 || !(1.0..=256.0).contains(&count) {
                    return Err("`around` must be a whole number from 1 to 256".to_owned());
                }
                let axis = match args.take("around_axis") {
                    Some(text) => env.vec3(text)?.normalize_or(Vec3::X),
                    None => Vec3::X,
                };
                let phase = match args.take("around_phase") {
                    Some(text) => env.number(text)?.to_radians(),
                    None => 0.0,
                };
                Some(Around {
                    count: count as usize,
                    axis,
                    phase,
                })
            }
            None => None,
        };
        Ok(Self {
            at: Vec3::ZERO,
            rot: Quat::IDENTITY,
            scale: 1.0,
            around,
            mirror: args.flag("mirror"),
        })
    }

    /// Moved to `at`, and nothing else: one copy of a `row` or a `stack`.
    pub fn translate(at: Vec3) -> Self {
        Self {
            at,
            rot: Quat::IDENTITY,
            scale: 1.0,
            around: None,
            mirror: false,
        }
    }

    /// A group's placement: the modifiers, plus a frame and a `scale`.
    pub fn group(args: &mut Args, env: &Env) -> Result<Self, String> {
        let mut placement = Self::modifiers(args, env)?;
        (placement.at, placement.rot) = frame(args, env)?;
        if let Some(text) = args.take("scale") {
            placement.scale = env.number(text)?;
            if placement.scale <= 0.0 {
                return Err("`scale` must be above zero".to_owned());
            }
        }
        Ok(placement)
    }

    pub fn point(&self, p: Vec3) -> Vec3 {
        self.at + self.rot * (p * self.scale)
    }

    /// Applies the placement to everything built into `b` since `start`,
    /// first checking the copies it makes still fit a part.
    pub fn apply(&self, b: &mut MeshBuilder, (v0, i0): (usize, usize)) -> Result<(), String> {
        let copies = self.around.as_ref().map_or(1, |a| a.count) * if self.mirror { 2 } else { 1 };
        fits(b, (b.vertices.len() - v0) * (copies - 1))?;
        for v in &mut b.vertices[v0..] {
            v.position = self.point(v.position);
            v.normal = (self.rot * v.normal.truncate()).extend(v.normal.w);
        }
        if let Some(around) = &self.around {
            if around.phase != 0.0 {
                turn(b, v0, Quat::from_axis_angle(around.axis, around.phase));
            }
            let (v1, i1) = (b.vertices.len(), b.indices.len());
            for k in 1..around.count {
                let start = b.vertices.len();
                copy(b, (v0, v1), (i0, i1), false);
                let angle = k as f32 / around.count as f32 * TAU;
                turn(b, start, Quat::from_axis_angle(around.axis, angle));
            }
        }
        if self.mirror {
            let (v1, i1) = (b.vertices.len(), b.indices.len());
            let start = b.vertices.len();
            copy(b, (v0, v1), (i0, i1), true);
            for v in &mut b.vertices[start..] {
                v.position.x = -v.position.x;
                v.normal.x = -v.normal.x;
            }
        }
        Ok(())
    }
}

/// Fails if `extra` more vertices would take `b` past what a `u16` index
/// can reach - checked before building, so the index arithmetic never
/// overflows.
pub(super) fn fits(b: &MeshBuilder, extra: usize) -> Result<(), String> {
    if b.vertices.len() + extra > u16::MAX as usize {
        return Err(format!(
            "that would make the part more than {} vertices",
            u16::MAX
        ));
    }
    Ok(())
}

/// Rotates the vertices from `start` on about the origin.
fn turn(b: &mut MeshBuilder, start: usize, rot: Quat) {
    for v in &mut b.vertices[start..] {
        v.position = rot * v.position;
        v.normal = (rot * v.normal.truncate()).extend(v.normal.w);
    }
}

/// Appends a copy of a run of vertices and the triangles over them, wound
/// the other way round if `flip` (for a mirror image).
fn copy(b: &mut MeshBuilder, (v0, v1): (usize, usize), (i0, i1): (usize, usize), flip: bool) {
    let offset = (b.vertices.len() - v0) as u16;
    b.vertices.extend_from_within(v0..v1);
    for t in (i0..i1).step_by(3) {
        let [a, c, d] = [b.indices[t], b.indices[t + 1], b.indices[t + 2]];
        let tri = if flip { [a, d, c] } else { [a, c, d] };
        b.indices.extend(tri.map(|i| i + offset));
    }
}
