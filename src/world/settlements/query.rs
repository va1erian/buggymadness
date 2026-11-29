//! Questions asked of the finished towns: whether a point is in one, and
//! whether a car is up against one of its buildings.

use super::*;

/// A car touching a building's wall: which way to push it, and how far.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Contact {
    /// Unit vector out of the wall, horizontal.
    pub normal: Vec2,
    pub depth: f32,
}

impl Town {
    /// Whether `p` is within the built-up area, give or take `margin`
    /// metres: on one of its streets between the pavements, or in the yards and
    /// lanes round its buildings. Measured from the streets and the buildings
    /// themselves, not a band either side of them, so another stretch
    /// of road passing behind a town is not counted as in it.
    pub(crate) fn contains(&self, p: Vec2, margin: f32) -> bool {
        /// How far round a building its yard and lanes count as town.
        const YARD: f32 = 5.0;
        let limit = self.radius + margin;
        if p.distance_squared(self.centre) > limit * limit {
            return false;
        }
        let street = PAVEMENT + margin;
        std::iter::once(&self.spine)
            .chain(&self.streets)
            .flat_map(|line| line.windows(2))
            .any(|pair| segment_distance(p, pair[0].pos, pair[1].pos) <= street)
            || self
                .buildings
                .iter()
                .any(|building| building.contact(p, margin + YARD).is_some())
    }
}

impl Building {
    /// Where a circle of `radius` at `p` overlaps the footprint, if it does.
    pub(crate) fn contact(&self, p: Vec2, radius: f32) -> Option<Contact> {
        let across = perp(self.along);
        let d = p - self.centre;
        let (lu, lv) = (d.dot(self.along), d.dot(across));
        let (hx, hy) = (self.half.x, self.half.y);
        if lu.abs() < hx && lv.abs() < hy {
            // Inside the walls: out through the nearest one.
            let (pu, pv) = (hx - lu.abs(), hy - lv.abs());
            return Some(if pu < pv {
                Contact {
                    normal: self.along * lu.signum(),
                    depth: pu + radius,
                }
            } else {
                Contact {
                    normal: across * lv.signum(),
                    depth: pv + radius,
                }
            });
        }
        let closest = self.centre + self.along * lu.clamp(-hx, hx) + across * lv.clamp(-hy, hy);
        let delta = p - closest;
        let distance = delta.length();
        (distance < radius && distance > 1e-5).then(|| Contact {
            normal: delta / distance,
            depth: radius - distance,
        })
    }
}

/// The deepest contact a circle of `radius` at `p`, at height `y`, makes
/// with any building in `towns`.
pub(crate) fn contact(towns: &[Town], p: Vec2, y: f32, radius: f32) -> Option<Contact> {
    let mut deepest: Option<Contact> = None;
    for town in towns {
        let limit = town.radius + radius;
        if p.distance_squared(town.centre) > limit * limit {
            continue;
        }
        for building in &town.buildings {
            if y < building.foot - 2.0 || y > building.base + building.top() + 1.0 {
                continue;
            }
            let reach = building.half.length() + radius;
            if p.distance_squared(building.centre) > reach * reach {
                continue;
            }
            if let Some(hit) = building.contact(p, radius) {
                if deepest.is_none_or(|d| hit.depth > d.depth) {
                    deepest = Some(hit);
                }
            }
        }
    }
    deepest
}
