//! Laying out each settlement's buildings along the circuit.

use super::siting::index_at;
use super::*;

/// Gap between the pavement's edge (or the embankment's, if that reaches
/// further) and a building's front wall, in metres.
const FRONT_GAP: f32 = 0.5;
/// Width of the lane behind one row of buildings, before the next row.
const BACK_LANE: f32 = 7.0;
/// Clearance every footprint keeps from any road's centreline, in metres:
/// past the carriageway and a little of the verge.
const ROAD_CLEARANCE: f32 = KERB + 2.5;
/// Most the finished ground may rise or fall across one footprint before it
/// is left empty, in metres. Hilly country is the norm along the circuit, so
/// this is generous: the pad under a building terraces, and its plinth
/// reaches down to the lowest ground round it.
const MAX_RELIEF: f32 = 7.0;
/// Gap kept between two buildings' walls, at least, in metres.
const WALL_GAP: f32 = 0.25;
/// How far in from the arena's edge every building stays, in metres.
pub(super) const ARENA_MARGIN: f32 = 60.0;

/// A road centreline and its bounding box, for quick rejection.
pub(super) struct Road<'a> {
    lo: Vec2,
    hi: Vec2,
    points: &'a [Vec2],
}

/// True if every one of `points` stays [`ROAD_CLEARANCE`] from every road.
pub(super) fn clear_of_roads(points: &[Vec2], roads: &[Road]) -> bool {
    let margin = Vec2::splat(ROAD_CLEARANCE);
    roads.iter().all(|road| {
        points.iter().all(|&p| {
            if p.cmplt(road.lo - margin).any() || p.cmpgt(road.hi + margin).any() {
                return true;
            }
            road.points
                .windows(2)
                .all(|pair| segment_distance(p, pair[0], pair[1]) >= ROAD_CLEARANCE)
        })
    })
}

/// Whether two footprints come within [`WALL_GAP`] of each other: a
/// separating-axis test over both rectangles' own axes.
pub(super) fn overlaps(a: &Building, b: &Building) -> bool {
    overlaps_by(a, b, WALL_GAP)
}

/// Whether two footprints come within `gap` of each other.
pub(super) fn overlaps_by(a: &Building, b: &Building, gap: f32) -> bool {
    rects_overlap(
        (a.centre, a.along, a.half),
        (b.centre, b.along, b.half),
        gap,
    )
}

/// Whether two rectangles, each `(centre, along, half)`, come within `gap`
/// of each other: a separating-axis test over both rectangles' own axes.
pub(super) fn rects_overlap(a: (Vec2, Vec2, Vec2), b: (Vec2, Vec2, Vec2), gap: f32) -> bool {
    let delta = b.0 - a.0;
    let reach = a.2.length() + b.2.length() + gap;
    if delta.length_squared() > reach * reach {
        return false;
    }
    let radius = |(_, along, half): (Vec2, Vec2, Vec2), axis: Vec2| {
        half.x * axis.dot(along).abs() + half.y * axis.dot(perp(along)).abs()
    };
    [a.1, perp(a.1), b.1, perp(b.1)]
        .iter()
        .all(|&axis| delta.dot(axis).abs() < radius(a, axis) + radius(b, axis) + gap)
}

/// Whether `building` can stand where it is: dry, on ground it can be
/// levelled on, clear of every road and of every building already placed.
fn fits(terrain: &Terrain, building: &Building, roads: &[Road], placed: &[Building]) -> bool {
    let corners = building.corners();
    let mut points = corners.to_vec();
    for k in 0..4 {
        points.push((corners[k] + corners[(k + 1) % 4]) * 0.5);
    }
    points.push(building.centre);
    let limit = terrain.field().height_residual().half_extent() - ARENA_MARGIN;
    if points
        .iter()
        .any(|p| p.x.abs() > limit || p.y.abs() > limit)
    {
        return false;
    }
    // A river can run between the corners: look over the whole footprint,
    // every few metres, for one.
    let steps = |half: f32| (half / 3.0).ceil().max(1.0) as usize;
    let (across, along) = (steps(building.half.x), steps(building.half.y));
    for i in 0..=across {
        for j in 0..=along {
            let (u, v) = (i as f32 / across as f32, j as f32 / along as f32);
            let p = corners[0]
                .lerp(corners[1], u)
                .lerp(corners[3].lerp(corners[2], u), v);
            if terrain.near_river(p, 2.0) {
                return false;
            }
        }
    }
    let mut lowest = f32::MAX;
    let mut highest = f32::MIN;
    for p in &points {
        if terrain.is_underwater(p.x, p.y) {
            return false;
        }
        let h = terrain.height(p.x, p.y);
        lowest = lowest.min(h);
        highest = highest.max(h);
    }
    highest - lowest <= MAX_RELIEF
        && clear_of_roads(&points, roads)
        && !placed.iter().rev().any(|other| overlaps(building, other))
}

/// What one settlement's buildings look like at a point `core` of the way
/// from its edge (0) to its centre (1).
#[derive(Clone, Copy)]
struct Plot {
    width: f32,
    depth: f32,
    floors: u8,
    roof: Roof,
    kind: Use,
}

fn plot(kind: Kind, rng: &mut Rng, core: f32, row: usize) -> Plot {
    match kind {
        Kind::Village => Plot {
            width: rng.range(8.0, 12.0),
            depth: rng.range(7.0, 10.0),
            floors: if core > 0.4 && rng.next_f32() < 0.5 {
                2
            } else {
                1
            },
            roof: Roof::Gable,
            kind: Use::House,
        },
        Kind::Town => Plot {
            width: rng.range(9.0, 15.0),
            depth: rng.range(10.0, 13.0),
            floors: 2 + (core * 2.4 * rng.next_f32()).round() as u8,
            roof: if rng.next_f32() < 0.6 {
                Roof::Gable
            } else {
                Roof::Flat
            },
            kind: if row == 0 && core > 0.3 {
                Use::Shop
            } else {
                Use::House
            },
        },
        Kind::City => {
            let tower = row > 0 && core > 0.6 && rng.next_f32() < 0.3;
            let floors = if tower {
                rng.range(10.0, 17.0) as u8
            } else {
                3 + (core.powf(1.4) * 7.0 * rng.range(0.5, 1.0)).round() as u8
            };
            Plot {
                width: rng.range(13.0, 22.0),
                depth: if row == 0 {
                    rng.range(13.0, 17.0)
                } else {
                    rng.range(15.0, 21.0)
                },
                floors,
                roof: if floors <= 4 && rng.next_f32() < 0.35 {
                    Roof::Gable
                } else {
                    Roof::Flat
                },
                kind: if row == 0 { Use::Shop } else { Use::Block },
            }
        }
    }
}

/// How many rows deep a settlement is at `core` of the way to its centre.
fn rows(kind: Kind, rng: &mut Rng, core: f32) -> usize {
    match kind {
        Kind::Village => 1 + usize::from(core > 0.55 && rng.next_f32() < 0.5),
        Kind::Town => 1 + usize::from(core > 0.3),
        Kind::City => 1 + usize::from(core > 0.15) + usize::from(core > 0.5),
    }
}

/// Gap left after one building along the street, in metres.
fn frontage_gap(kind: Kind, rng: &mut Rng, core: f32) -> f32 {
    match kind {
        Kind::Village if rng.next_f32() < 0.15 => rng.range(14.0, 24.0),
        Kind::Village => rng.range(3.0, 11.0),
        Kind::Town if core > 0.5 => WALL_GAP + 0.05,
        Kind::Town => rng.range(1.0, 4.0),
        Kind::City => WALL_GAP + 0.05,
    }
}

/// Grows every settlement in `sites` along the stamped circuit `sections`
/// and, index for index, its stamped side `streets`. A site where too few
/// buildings fit is dropped.
pub(crate) fn build(
    terrain: &Terrain,
    sections: &[CrossSection],
    sites: &[Site],
    streets: &[Vec<Vec<CrossSection>>],
) -> Vec<Town> {
    let roads: Vec<Road> = terrain
        .road_centrelines()
        .iter()
        .filter(|line| line.len() >= 2)
        .map(|line| Road {
            lo: line.iter().fold(Vec2::splat(f32::MAX), |a, &b| a.min(b)),
            hi: line.iter().fold(Vec2::splat(f32::MIN), |a, &b| a.max(b)),
            points: line,
        })
        .collect();
    let mut towns: Vec<Town> = sites
        .iter()
        .enumerate()
        .filter_map(|(k, site)| {
            let side = streets.get(k).map_or(&[][..], Vec::as_slice);
            grow(terrain, sections, &roads, site, side, k as u64)
        })
        .collect();
    super::outskirts::grow(terrain, sections, sites, &mut towns, &roads);
    towns
}

/// One settlement's buildings as they are laid.
struct Grower<'a> {
    terrain: &'a Terrain,
    roads: &'a [Road<'a>],
    plan: &'a TownPlan,
    rng: Rng,
    buildings: Vec<Building>,
    reach: f32,
    church: bool,
}

impl Grower<'_> {
    /// How far towards the town's centre `p` is, from 0 at the edge of its
    /// grid to 1 at the middle.
    fn core(&self, p: Vec2) -> f32 {
        let l = self.plan.frame.local(p);
        let (hu, hv) = (self.plan.frame.u.1, self.plan.frame.w.1);
        (1.0 - (l.x.abs() / hu).max(l.y.abs() / hv)).clamp(0.0, 1.0)
    }

    /// Lays a frontage along both sides of the street `sections` between
    /// arc lengths `lo` and `hi` (`s` holds each section's arc length).
    fn frontage(&mut self, sections: &[CrossSection], s: &[f32], (lo, hi): (f32, f32), main: bool) {
        let kind = self.plan.kind;
        for side in [1.0f32, -1.0] {
            let mut cursor = lo + self.rng.range(0.0, 4.0);
            while cursor < hi - 6.0 {
                let core = self.core(sections[index_at(s, cursor)].pos);
                let mut first = plot(kind, &mut self.rng, core, 0);
                let wants_church = main && !self.church && core > 0.7 && side > 0.0;
                if wants_church {
                    first = Plot {
                        width: 20.0,
                        depth: 10.0,
                        floors: 2,
                        roof: Roof::Gable,
                        kind: Use::Church,
                    };
                }
                let end = (cursor + first.width).min(hi);
                let width = end - cursor;
                let gap = frontage_gap(kind, &mut self.rng, core);
                if width < 6.0 {
                    cursor = end + gap;
                    continue;
                }
                let centre_s = cursor + width * 0.5;
                let i = index_at(s, centre_s);
                let section = &sections[i];
                let along = (sections[(i + 1).min(sections.len() - 1)].pos
                    - sections[i.saturating_sub(1)].pos)
                    .normalize_or(perp(section.normal));
                let embankment = [cursor, centre_s, end]
                    .iter()
                    .map(|&at| sections[index_at(s, at)].extent)
                    .fold(0.0f32, f32::max);
                let mut front = embankment.max(PAVEMENT) + FRONT_GAP;
                let deep = rows(kind, &mut self.rng, core);
                for row in 0..deep {
                    let p = if row == 0 {
                        first
                    } else {
                        plot(kind, &mut self.rng, core, row)
                    };
                    let building = Building {
                        centre: section.pos + section.normal * side * (front + p.depth * 0.5),
                        along,
                        front: -section.normal * side,
                        half: Vec2::new(width * 0.5, p.depth * 0.5),
                        floors: p.floors,
                        roof: p.roof,
                        kind: p.kind,
                        tone: self.rng.next_u64() as u32,
                        base: section.height,
                        foot: section.height,
                    };
                    if self.place(building, width) {
                        self.reach = self.reach.max(front + p.depth);
                    }
                    front += p.depth + BACK_LANE;
                }
                cursor = end + gap;
            }
        }
    }

    /// Places `building` if it fits in the town, narrowed if need be (on the
    /// inside of a bend neighbours fan in towards each other, and at a
    /// corner the next street cuts in); whether it went in.
    fn place(&mut self, mut building: Building, width: f32) -> bool {
        if !self.plan.frame.contains(building.centre, 8.0) {
            return false;
        }
        let mut fitted = fits(self.terrain, &building, self.roads, &self.buildings);
        if !fitted && width > 9.0 {
            building.half.x = width * 0.32;
            fitted = fits(self.terrain, &building, self.roads, &self.buildings);
        }
        if fitted {
            if building.kind == Use::Church {
                self.church = true;
            }
            self.buildings.push(building);
        }
        fitted
    }
}

/// The centreline of a street, as spine points every other section, at
/// the finished road's height.
fn spine_of(terrain: &Terrain, sections: &[CrossSection]) -> Vec<SpinePoint> {
    sections
        .iter()
        .step_by(2)
        .map(|section| SpinePoint {
            pos: section.pos,
            normal: section.normal,
            height: terrain.height(section.pos.x, section.pos.y),
        })
        .collect()
}

fn grow(
    terrain: &Terrain,
    sections: &[CrossSection],
    roads: &[Road],
    site: &Site,
    streets: &[Vec<CrossSection>],
    salt: u64,
) -> Option<Town> {
    let s = arc_lengths(sections);
    let mut grower = Grower {
        terrain,
        roads,
        plan: &site.plan,
        rng: Rng::new(terrain.seed ^ 0xB01D_1265_0000_0000 ^ salt.wrapping_mul(0x9E37_79B9)),
        buildings: Vec::new(),
        reach: PAVEMENT,
        church: site.kind != Kind::Village,
    };
    grower.frontage(sections, &s, site.span, true);
    for street in streets {
        let along = arc_lengths(street);
        let length = along.last().copied().unwrap_or(0.0);
        grower.frontage(street, &along, (0.0, length), false);
    }
    let Grower {
        buildings, reach, ..
    } = grower;
    if buildings.len() < 4 {
        return None;
    }
    let (first, last) = (index_at(&s, site.span.0), index_at(&s, site.span.1));
    let spine = spine_of(terrain, &sections[first..=last]);
    let streets: Vec<Vec<SpinePoint>> = streets.iter().map(|st| spine_of(terrain, st)).collect();
    let centre = site.plan.frame.origin;
    let radius = buildings
        .iter()
        .flat_map(|b| b.corners())
        .chain(spine.iter().chain(streets.iter().flatten()).map(|p| p.pos))
        .map(|p| p.distance(centre))
        .fold(0.0f32, f32::max)
        + PAVEMENT;
    Some(Town {
        name: site.name.clone(),
        kind: site.kind,
        span: site.span,
        spine,
        streets,
        reach,
        centre,
        radius,
        core: buildings.len(),
        buildings,
        props: Vec::new(),
        lots: Vec::new(),
    })
}
