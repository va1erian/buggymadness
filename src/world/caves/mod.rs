//! What the circuit's tunnels look like inside: the classic lined bore, or
//! rock - a rough unlined bore, and the caverns a cave set piece opens up.
//!
//! A tunnel's [`Bore`] is a 3D density field in the tunnel's own frame - `s`
//! along it from its first section, `l` across it along the sections'
//! normals, `y` up from the road - positive in rock and negative in the open
//! (see [`field`]). It is the union of a rounded bore round the road and, in
//! a cave, chained ellipsoid chambers, roughened by seeded noise, with rock
//! pillars stood back in and a guaranteed channel kept open for the road.
//! Everything else reads it:
//!
//! - [`crate::civil`] meshes its surface, inward-facing, with lamps or
//!   glowing crystals on it;
//! - its slice at road height becomes the walls the field collides with
//!   ([`Bore::walls`]), pillars included;
//! - the floor across a chamber is stamped into the overlay, and the
//!   tunnel's footprint widened to the chamber (see
//!   [`crate::world::structures::Structure::footprint`]), so what stands on
//!   the hill stays on it and what drives off the road in a chamber drives on
//!   the cave floor.
//!
//! Each end of a rock bore keeps a short lined stub behind its portal, so the
//! portals are the same as a lined tunnel's and the caverns stay out of the
//! thin cover at either end.

use macroquad::math::{Vec2, Vec3};

use crate::world::circuit::features::Sculpt;
use crate::world::road_geometry::CrossSection;

mod field;
mod layout;
mod slice;
#[cfg(test)]
mod tests;

pub(crate) use field::{
    noise3 as noise, Bore, Chamber, Fitting, Fixture, Pillar, Pool, GRID_L, GRID_S, GRID_Y,
};
pub(crate) use layout::bore_tunnels;

/// Length of the lined stub kept behind each portal of a rock bore, in
/// metres.
pub(crate) const STUB: f32 = 8.0;
/// Least rock kept between a cavern's ceiling and the hill's surface over
/// it, in metres: more than [`crate::terrain::HILL_REACH`], so whatever
/// stands within that of the hill's surface is on the hill, never in the
/// cave.
pub(crate) const ROOF: f32 = crate::terrain::HILL_REACH + 0.6;

/// What a tunnel looks like inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Style {
    /// Tiled lining, lamps and a crown: every tunnel before caves.
    Lined,
    /// An unlined bore blasted through the rock and left rough.
    Rock,
    /// One big chamber.
    Chamber,
    /// A chain of chambers with rock pillars, the road threading between.
    Chain,
    /// A chamber with an underground pool beside the road.
    Pool,
}

impl Style {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Style::Lined => "lined bore",
            Style::Rock => "rock bore",
            Style::Chamber => "chamber",
            Style::Chain => "chain of chambers",
            Style::Pool => "chamber with a pool",
        }
    }
}

/// What lights a rock bore or a cave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Light {
    /// Lamps on posts along the road.
    Lamps,
    /// Glowing crystal clusters on the walls and ceiling.
    Crystals,
}

impl Light {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Light::Lamps => "lamps",
            Light::Crystals => "crystals",
        }
    }
}

/// A cave set piece as planned: how it looks, and the massif raised over
/// it (see `circuit::features::cave`).
#[derive(Clone, Debug)]
pub(crate) struct CaveSite {
    pub(crate) style: Style,
    pub(crate) light: Light,
    pub(crate) sculpt: Option<Sculpt>,
}

/// A tunnel's sections as a continuous frame: the point `l` across and `y`
/// over the road at `s` along it, run on straight past either end.
#[derive(Clone, Debug)]
pub(crate) struct Frames {
    sections: Vec<CrossSection>,
    along: Vec<f32>,
}

/// The tunnel's frame at one `s`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub(crate) pos: Vec2,
    /// Unit, across the road to its left.
    pub(crate) normal: Vec2,
    /// Unit, along the road.
    pub(crate) tangent: Vec2,
    pub(crate) height: f32,
}

impl Frames {
    pub(crate) fn new(sections: &[CrossSection]) -> Self {
        let mut along = vec![0.0];
        for pair in sections.windows(2) {
            along.push(along.last().unwrap() + pair[0].pos.distance(pair[1].pos));
        }
        Self {
            sections: sections.to_vec(),
            along,
        }
    }

    pub(crate) fn length(&self) -> f32 {
        self.along.last().copied().unwrap_or(0.0)
    }

    pub(crate) fn at(&self, s: f32) -> Frame {
        let n = self.sections.len();
        let k = self.along.partition_point(|&a| a <= s).clamp(1, n - 1) - 1;
        let (a, b) = (&self.sections[k], &self.sections[k + 1]);
        let span = (self.along[k + 1] - self.along[k]).max(1e-4);
        let t = (s - self.along[k]) / span;
        let tc = t.clamp(0.0, 1.0);
        let normal = a.normal.lerp(b.normal, tc).normalize_or(a.normal);
        Frame {
            pos: a.pos.lerp(b.pos, t),
            normal,
            tangent: Vec2::new(normal.y, -normal.x),
            height: a.height + (b.height - a.height) * t,
        }
    }

    /// The point `(s, l, y)` of the tunnel's frame, in the world.
    pub(crate) fn world(&self, s: f32, l: f32, y: f32) -> Vec3 {
        let f = self.at(s);
        let p = f.pos + f.normal * l;
        Vec3::new(p.x, f.height + y, p.y)
    }

    /// A direction `(ds, dl, dy)` in the tunnel's frame at `s`, in the world.
    pub(crate) fn direction(&self, s: f32, d: Vec3) -> Vec3 {
        let f = self.at(s);
        let flat = f.tangent * d.x + f.normal * d.y;
        Vec3::new(flat.x, d.z, flat.y)
    }
}

/// For each strip of `structure` (joining sections `k` and `k + 1`),
/// whether it is lined: all of a lined tunnel's, only the stubs of a rock
/// bore's.
pub(crate) fn lined_strips(structure: &crate::world::structures::Structure) -> Vec<bool> {
    let sections = &structure.sections;
    let Some(bore) = &structure.cave else {
        return vec![true; sections.len().saturating_sub(1)];
    };
    let length = bore.length();
    let mut s = 0.0;
    sections
        .windows(2)
        .map(|pair| {
            let mid = s + pair[0].pos.distance(pair[1].pos) * 0.5;
            s += pair[0].pos.distance(pair[1].pos);
            mid < STUB || mid > length - STUB
        })
        .collect()
}
