//! The country round each town: suburbs, strip malls, industrial estates
//! and farmland along the lap's ways in and out.
//!
//! Towns do not stop dead at the end of their grid. Walking out along the
//! lap from either end of a town's main street, each side of the road is
//! laid parcel by parcel, and what a parcel becomes depends on how far out
//! it is: houses on big lawns first, then - past a town or a city, less
//! often a village - a stretch of trade, strip malls behind their car parks
//! and industrial estates of hangars and junk yards, then farmland, fields
//! of crops two deep from the road with the odd farmstead, out to halfway to
//! the next town. Where each band ends is jittered per side, the trade
//! stretch keeps one kind for a few parcels before it changes, and a parcel
//! that does not fit - on a road, in the water, too steep, on a set piece
//! or a bridge, or over anything already claimed - is skipped, so the two
//! sides of a road never mirror each other and open ground breaks every
//! band up.

use macroquad::math::Vec2;

use super::layout::{clear_of_roads, rects_overlap, Road, ARENA_MARGIN};
use super::query::box_contact;
use super::siting::index_at;
use super::*;

mod paint;
mod parcels;
#[cfg(test)]
mod tests;
mod walk;

pub(crate) use paint::Painter;
pub(crate) use parcels::{parking_rows, BAY};
use walk::{bands, countryside, Walk, Zone, START_GAP};

/// What a field is growing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Crop {
    Wheat,
    Barley,
    /// A young green crop in rows.
    Green,
    Ploughed,
    Pasture,
    Rapeseed,
}

/// What a lot of outskirts ground is covered with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Cover {
    Field(Crop),
    /// A mown garden lawn.
    Lawn,
    /// A concrete drive or apron.
    Concrete,
    /// A farmyard of packed gravel.
    Gravel,
    /// An industrial yard: levelled hardstanding.
    Hardstand,
    /// A car park: levelled tarmac and painted bays.
    Parking,
}

impl Cover {
    /// Whether the ground under it is levelled into a pad.
    pub(crate) fn levelled(self) -> bool {
        matches!(self, Cover::Hardstand | Cover::Parking)
    }

    /// Whether it is made ground nothing grows on and no side road crosses.
    pub(crate) fn hard(self) -> bool {
        matches!(
            self,
            Cover::Concrete | Cover::Gravel | Cover::Hardstand | Cover::Parking
        )
    }
}

/// A rectangle of outskirts ground and what covers it.
#[derive(Clone, Debug)]
pub(crate) struct Lot {
    pub centre: Vec2,
    /// Unit vector along the road it fronts.
    pub along: Vec2,
    /// Unit vector from its middle towards that road.
    pub front: Vec2,
    /// Half its length along the road and half its depth, in metres.
    pub half: Vec2,
    pub cover: Cover,
}

impl Lot {
    /// Its four corners, in [`Building::corners`]' winding.
    pub(crate) fn corners(&self) -> [Vec2; 4] {
        let across = perp(self.along);
        let (u, v) = (self.along * self.half.x, across * self.half.y);
        [
            self.centre - u - v,
            self.centre + u - v,
            self.centre + u + v,
            self.centre - u + v,
        ]
    }

    /// The point `x` along it from its middle and `y` back from its front
    /// edge.
    pub(crate) fn point(&self, x: f32, y: f32) -> Vec2 {
        self.centre + self.along * x + self.front * (self.half.y - y)
    }

    /// How far inside it `p` is from its nearest edge, in metres - negative
    /// outside.
    pub(crate) fn inset(&self, p: Vec2) -> f32 {
        let d = p - self.centre;
        let (u, v) = (d.dot(self.along).abs(), d.dot(perp(self.along)).abs());
        (self.half.x - u).min(self.half.y - v)
    }
}

/// What a prop is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PropKind {
    /// A shipping container, stacked `height / 2.6` high.
    Container,
    /// Pallets of crates.
    Crates,
    /// Oil drums standing in a cluster.
    Barrels,
    /// A stack of big pipes lying along its length.
    Pipes,
    /// A heap of scrap.
    Scrap,
    /// A round tank or a farm's silo.
    Tank,
    /// A round bale of straw, lying along its length.
    HayBale,
    /// A parked car, nose to the road or away from it.
    Car,
    /// A strip mall's sign on its pole.
    Sign,
}

/// One thing standing about the outskirts - solid, like a building's walls.
#[derive(Clone, Debug)]
pub(crate) struct Prop {
    pub centre: Vec2,
    /// Unit vector along its length.
    pub along: Vec2,
    /// Half its length and half its width, in metres.
    pub half: Vec2,
    pub height: f32,
    pub kind: PropKind,
    /// Seeds its colours and the details of its make-up.
    pub tone: u32,
    /// The lowest ground under it, where it stands. Set by
    /// [`Prop::settle`].
    pub base: f32,
}

impl Prop {
    /// Stands it on the finished ground: at the lowest point under it, so
    /// no corner hangs in the air.
    pub(crate) fn settle(&mut self, terrain: &Terrain) {
        let across = perp(self.along);
        let (u, v) = (self.along * self.half.x, across * self.half.y);
        self.base = [
            self.centre,
            self.centre - u - v,
            self.centre + u - v,
            self.centre + u + v,
            self.centre - u + v,
        ]
        .iter()
        .map(|p| terrain.height(p.x, p.y))
        .fold(f32::MAX, f32::min);
    }

    /// Where a circle of `radius` at `p` overlaps it, if it does.
    pub(crate) fn contact(&self, p: Vec2, radius: f32) -> Option<Contact> {
        box_contact(self.centre, self.along, self.half, p, radius)
    }
}

/// An oriented rectangle claimed by one parcel.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rect {
    pub centre: Vec2,
    pub along: Vec2,
    pub half: Vec2,
}

impl Rect {
    fn overlaps(&self, other: &Rect, gap: f32) -> bool {
        rects_overlap(
            (self.centre, self.along, self.half),
            (other.centre, other.along, other.half),
            gap,
        )
    }

    /// Points spread over it every `step` metres or so, edges included.
    fn samples(&self, step: f32) -> Vec<Vec2> {
        let across = perp(self.along);
        let (nu, nv) = (
            ((self.half.x * 2.0 / step).ceil() as usize).max(1),
            ((self.half.y * 2.0 / step).ceil() as usize).max(1),
        );
        let mut out = Vec::with_capacity((nu + 1) * (nv + 1));
        for i in 0..=nu {
            for j in 0..=nv {
                let u = (i as f32 / nu as f32 * 2.0 - 1.0) * self.half.x;
                let v = (j as f32 / nv as f32 * 2.0 - 1.0) * self.half.y;
                out.push(self.centre + self.along * u + across * v);
            }
        }
        out
    }
}

/// What one parcel holds once laid.
#[derive(Default)]
pub(super) struct Parcel {
    pub buildings: Vec<Building>,
    pub props: Vec<Prop>,
    pub lots: Vec<Lot>,
}

/// Everything already claimed across every town, and what has to be kept
/// clear: the roads and the towns' grids.
pub(super) struct Claims<'a> {
    pub terrain: &'a Terrain,
    pub roads: &'a [Road<'a>],
    pub grids: Vec<&'a TownPlan>,
    pub taken: Vec<Rect>,
}

impl Claims<'_> {
    /// Whether `rect` is free ground for a parcel: dry, habitable, on the
    /// map, clear of every road, grid, bridge and tunnel and of everything
    /// claimed, with no more than `relief` metres of rise and fall across
    /// it.
    pub(super) fn free(&self, rect: &Rect, relief: f32) -> bool {
        if self.taken.iter().rev().any(|t| t.overlaps(rect, 2.0)) {
            return false;
        }
        let terrain = self.terrain;
        let limit = terrain.field().height_residual().half_extent() - ARENA_MARGIN;
        let points = rect.samples(8.0);
        let (mut lowest, mut highest) = (f32::MAX, f32::MIN);
        for p in &points {
            if p.x.abs() > limit
                || p.y.abs() > limit
                || terrain.is_underwater(p.x, p.y)
                || terrain.near_river(*p, 3.0)
            {
                return false;
            }
            if self.grids.iter().any(|g| g.frame.contains(*p, 12.0))
                || terrain.structures().footprint(*p).is_some()
                || terrain.structures().near(*p, 12.0)
            {
                return false;
            }
            let h = terrain.height(p.x, p.y);
            lowest = lowest.min(h);
            highest = highest.max(h);
        }
        highest - lowest <= relief
            && habitability(terrain, rect.centre) > 0.6
            && clear_of_roads(&rect.samples(2.0), self.roads)
    }

    /// Whether the ground under `rect` rises and falls no more than
    /// `relief` metres - what a building's or a yard's pad can take up.
    pub(super) fn level(&self, rect: &Rect, relief: f32) -> bool {
        let heights: Vec<f32> = rect
            .samples(4.0)
            .iter()
            .map(|p| self.terrain.height(p.x, p.y))
            .collect();
        let lowest = heights.iter().copied().fold(f32::MAX, f32::min);
        let highest = heights.iter().copied().fold(f32::MIN, f32::max);
        highest - lowest <= relief
    }
}

/// Where one parcel lies: off the road at `origin`, on the side `back`
/// points to, its front edge `front` metres out from the centreline.
#[derive(Clone, Copy)]
pub(super) struct Plot {
    pub origin: Vec2,
    pub along: Vec2,
    pub back: Vec2,
    pub front: f32,
}

impl Plot {
    /// The point `x` along the road from the plot's middle and `y` back
    /// from its front edge.
    pub(super) fn at(&self, x: f32, y: f32) -> Vec2 {
        self.origin + self.along * x + self.back * (self.front + y)
    }

    /// The rectangle `x0..x1` along and `y0..y1` back.
    pub(super) fn rect(&self, (x0, x1): (f32, f32), (y0, y1): (f32, f32)) -> Rect {
        Rect {
            centre: self.at((x0 + x1) * 0.5, (y0 + y1) * 0.5),
            along: self.along,
            half: Vec2::new((x1 - x0).abs() * 0.5, (y1 - y0).abs() * 0.5),
        }
    }

    pub(super) fn lot(&self, x: (f32, f32), y: (f32, f32), cover: Cover) -> Lot {
        let r = self.rect(x, y);
        Lot {
            centre: r.centre,
            along: r.along,
            front: -self.back,
            half: r.half,
            cover,
        }
    }
}

/// Grows the outskirts of every town in `towns` along the stamped circuit
/// `sections`, keeping off the grids in `sites` and the `roads`.
pub(super) fn grow(
    terrain: &Terrain,
    sections: &[CrossSection],
    sites: &[Site],
    towns: &mut [Town],
    roads: &[Road],
) {
    let s = arc_lengths(sections);
    let total = s.last().copied().unwrap_or(0.0);
    if total <= 0.0 || sections.len() < 3 {
        return;
    }
    let mut claims = Claims {
        terrain,
        roads,
        grids: sites.iter().map(|site| &site.plan).collect(),
        taken: towns
            .iter()
            .flat_map(|t| &t.buildings)
            .map(|b| Rect {
                centre: b.centre,
                along: b.along,
                half: b.half + Vec2::splat(4.0),
            })
            .collect(),
    };
    let spans: Vec<(f32, f32)> = towns.iter().map(|t| t.span).collect();
    for (k, town) in towns.iter_mut().enumerate() {
        town.core = town.buildings.len();
        let mut rng =
            Rng::new(terrain.seed ^ 0x0075_7C1B_5EED_0000 ^ ((k as u64 + 1) * 0x9E37_79B9));
        let (suburb, commerce, reach) = bands(town.kind);
        for dir in [-1.0f32, 1.0] {
            let start = if dir < 0.0 {
                town.span.0 - START_GAP
            } else {
                town.span.1 + START_GAP
            };
            // Halfway to the next town along the lap, at most.
            let clear = spans
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != k)
                .map(|(_, other)| {
                    if dir > 0.0 {
                        (other.0 - town.span.1).rem_euclid(total)
                    } else {
                        (town.span.0 - other.1).rem_euclid(total)
                    }
                })
                .fold(total - (town.span.1 - town.span.0), f32::min);
            let limit = reach.min(clear * 0.5 - 30.0);
            for side in [1.0f32, -1.0] {
                let suburb_end = suburb * rng.range(0.6, 1.35);
                let trade_end = suburb_end + commerce * rng.range(0.5, 1.4);
                let walk = Walk {
                    sections,
                    s: &s,
                    total,
                    start,
                    dir,
                    side,
                    limit,
                    bands: (suburb_end, trade_end),
                };
                let parcel = walk.lay(&mut rng, town.kind, &mut claims);
                town.buildings.extend(parcel.buildings);
                town.props.extend(parcel.props);
                town.lots.extend(parcel.lots);
            }
        }
        if let Some(site) = sites.iter().find(|site| site.name == town.name) {
            let parcel = countryside(&site.plan, town.kind, &mut rng, &mut claims);
            town.buildings.extend(parcel.buildings);
            town.props.extend(parcel.props);
            town.lots.extend(parcel.lots);
        }
        // The circle round everything now takes in its country too.
        let centre = town.centre;
        let far = town
            .buildings
            .iter()
            .flat_map(|b| b.corners())
            .chain(town.lots.iter().flat_map(|l| l.corners()))
            .chain(
                town.props
                    .iter()
                    .map(|p| p.centre + Vec2::splat(p.half.length())),
            )
            .map(|p| p.distance(centre))
            .fold(0.0f32, f32::max);
        town.radius = town.radius.max(far + 2.0);
    }
}
