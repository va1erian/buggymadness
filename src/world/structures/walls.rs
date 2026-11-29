//! Solid walls along the structures - tunnel linings, bridge parapets, the
//! barriers closing the side roads - and the buggy's contact with them.

use std::collections::HashMap;

use macroquad::math::Vec2;

use crate::world::settlements::Contact;

/// Bucket size of the wall index, in metres.
const BUCKET: f32 = 16.0;

/// One straight run of wall, standing from `bottom` to `top`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wall {
    pub(crate) a: Vec2,
    pub(crate) b: Vec2,
    pub(crate) bottom: f32,
    pub(crate) top: f32,
}

/// Every wall, indexed by the buckets each one crosses.
#[derive(Default)]
pub(crate) struct Walls {
    walls: Vec<Wall>,
    buckets: HashMap<(i32, i32), Vec<u32>>,
}

fn bucket(p: Vec2) -> (i32, i32) {
    ((p.x / BUCKET).floor() as i32, (p.y / BUCKET).floor() as i32)
}

impl Walls {
    pub(crate) fn push(&mut self, wall: Wall) {
        let index = self.walls.len() as u32;
        let (lo, hi) = (bucket(wall.a.min(wall.b)), bucket(wall.a.max(wall.b)));
        for bx in lo.0 - 1..=hi.0 + 1 {
            for bz in lo.1 - 1..=hi.1 + 1 {
                self.buckets.entry((bx, bz)).or_default().push(index);
            }
        }
        self.walls.push(wall);
    }

    pub(crate) fn len(&self) -> usize {
        self.walls.len()
    }

    /// The deepest any wall standing at height `y` cuts into a circle of
    /// `radius` round `p`, and the way out of it. A wall is thin: the circle
    /// is pushed back to whichever side its centre is on.
    pub(crate) fn contact(&self, p: Vec2, y: f32, radius: f32) -> Option<Contact> {
        let near = self.buckets.get(&bucket(p))?;
        let mut best: Option<Contact> = None;
        for &index in near {
            let wall = &self.walls[index as usize];
            if y < wall.bottom - 1.0 || y > wall.top + 1.0 {
                continue;
            }
            let d = wall.b - wall.a;
            let t = ((p - wall.a).dot(d) / d.length_squared().max(1e-6)).clamp(0.0, 1.0);
            let offset = p - (wall.a + d * t);
            let distance = offset.length();
            if distance >= radius {
                continue;
            }
            let normal = if distance > 1e-4 {
                offset / distance
            } else {
                d.perp().normalize_or_zero()
            };
            let depth = radius - distance;
            if best.as_ref().is_none_or(|c| depth > c.depth) {
                best = Some(Contact { normal, depth });
            }
        }
        best
    }
}
