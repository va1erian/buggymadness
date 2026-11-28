//! Laying out one settlement's streets, blocks and parcels.

use super::*;

/// A local coordinate frame for one settlement: `u` runs along the road's
/// own tangent at the anchor, `v` perpendicular to it, into the
/// settlement. Every block and parcel is built in this frame's `(u, v)`
/// coordinates and only converted to world positions - [`Frame::point`] -
/// once its final shape is settled, so the whole settlement's geometry is
/// exactly axis-aligned relative to the road it grew from regardless of
/// which way that road happens to be facing in the world.
#[derive(Clone, Copy)]
struct Frame {
    origin: Vec2,
    u: Vec2,
    v: Vec2,
}

impl Frame {
    fn point(&self, u: f32, v: f32) -> Vec2 {
        self.origin + self.u * u + self.v * v
    }
}

/// An axis-aligned (in a [`Frame`]'s local coordinates) rectangle - every
/// block and parcel this module produces, before conversion to world-space
/// corners.
#[derive(Clone, Copy)]
pub(super) struct Rect {
    pub(super) centre_u: f32,
    pub(super) centre_v: f32,
    pub(super) half_u: f32,
    pub(super) half_v: f32,
}

impl Rect {
    fn corners(&self, frame: &Frame) -> [Vec2; 4] {
        [
            frame.point(self.centre_u - self.half_u, self.centre_v - self.half_v),
            frame.point(self.centre_u + self.half_u, self.centre_v - self.half_v),
            frame.point(self.centre_u + self.half_u, self.centre_v + self.half_v),
            frame.point(self.centre_u - self.half_u, self.centre_v + self.half_v),
        ]
    }

    /// This rectangle inset by `amount` on every side, or `None` if that
    /// would turn it inside out.
    pub(super) fn inset(&self, amount: f32) -> Option<Rect> {
        let half_u = self.half_u - amount;
        let half_v = self.half_v - amount;
        if half_u <= 0.0 || half_v <= 0.0 {
            None
        } else {
            Some(Rect {
                half_u,
                half_v,
                ..*self
            })
        }
    }
}

pub(super) fn point_segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-9 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// True if any of `corners` is underwater, or within `clearance` of any
/// segment of any edge in `network` - the acceptance test's "no parcel
/// overlaps a road corridor or a river bed," checked directly against
/// real geometry rather than inferred from how the grid was laid out.
pub(super) fn overlaps_road_or_water(
    terrain: &Terrain,
    network: &RoadNetwork,
    clearance: f32,
    corners: &[Vec2; 4],
) -> bool {
    for corner in corners {
        if terrain.is_underwater(corner.x, corner.y) {
            return true;
        }
    }
    for edge in &network.edges {
        for pair in edge.polyline.windows(2) {
            for corner in corners {
                if point_segment_distance(*corner, pair[0], pair[1]) < clearance {
                    return true;
                }
            }
        }
    }
    false
}

/// Recursively halves `rect` along its own longer axis until neither side
/// exceeds `target * 1.5` (close enough to the target frontage that one
/// more split would only produce two pieces further from it than the
/// current one already is) or [`MIN_PARCEL_HALF`]/[`MAX_SUBDIVIDE_DEPTH`]
/// says to stop regardless. Closed-form and always terminating in
/// `O(log(size / target))` splits - no iterative relaxation, unlike
/// `crate::world::road_geometry`'s curvature/grade passes, because a
/// rectangle has no analogous "does this satisfy its neighbours too"
/// coupling to chase.
pub(super) fn subdivide(rect: Rect, target: f32, depth: u32) -> Vec<Rect> {
    let longer = (rect.half_u * 2.0).max(rect.half_v * 2.0);
    if depth == 0 || longer <= target * 1.5 {
        return vec![rect];
    }
    if rect.half_u >= rect.half_v {
        let new_half = rect.half_u / 2.0;
        if new_half < MIN_PARCEL_HALF {
            return vec![rect];
        }
        let left = Rect {
            centre_u: rect.centre_u - new_half,
            half_u: new_half,
            ..rect
        };
        let right = Rect {
            centre_u: rect.centre_u + new_half,
            half_u: new_half,
            ..rect
        };
        let mut out = subdivide(left, target, depth - 1);
        out.extend(subdivide(right, target, depth - 1));
        out
    } else {
        let new_half = rect.half_v / 2.0;
        if new_half < MIN_PARCEL_HALF {
            return vec![rect];
        }
        let near = Rect {
            centre_v: rect.centre_v - new_half,
            half_v: new_half,
            ..rect
        };
        let far = Rect {
            centre_v: rect.centre_v + new_half,
            half_v: new_half,
            ..rect
        };
        let mut out = subdivide(near, target, depth - 1);
        out.extend(subdivide(far, target, depth - 1));
        out
    }
}

/// Builds the regular street grid a settlement's blocks sit inside, in a
/// fixed row-major node order.
fn build_streets(frame: &Frame, clearance: f32) -> (Vec<StreetNode>, Vec<StreetEdge>) {
    let corners_u = (BLOCKS_U + 1) as usize;
    let corners_v = (BLOCKS_V + 1) as usize;

    let mut nodes = Vec::with_capacity(corners_u * corners_v);
    for cv in 0..corners_v {
        let v = clearance + cv as f32 * BLOCK_PITCH;
        for cu in 0..corners_u {
            let u = (cu as f32 - BLOCKS_U as f32 / 2.0) * BLOCK_PITCH;
            nodes.push(StreetNode {
                pos: frame.point(u, v),
            });
        }
    }

    let index = |cu: usize, cv: usize| cv * corners_u + cu;
    let mut edges = Vec::new();
    for cv in 0..corners_v {
        for cu in 0..corners_u - 1 {
            edges.push(StreetEdge {
                a: index(cu, cv),
                b: index(cu + 1, cv),
            });
        }
    }
    for cu in 0..corners_u {
        for cv in 0..corners_v - 1 {
            edges.push(StreetEdge {
                a: index(cu, cv),
                b: index(cu, cv + 1),
            });
        }
    }

    (nodes, edges)
}

/// Grows one settlement from `anchor`, or `None` if every block on its grid
/// failed the slope/overlap test (a real possibility right at the edge of
/// the arena, or on a road that clung to a narrow shelf to get where it's
/// going).
pub(super) fn grow_settlement(
    terrain: &Terrain,
    network: &RoadNetwork,
    profile: &RoadProfile,
    anchor: &Candidate,
) -> Option<Settlement> {
    let perp = Vec2::new(-anchor.tangent.y, anchor.tangent.x);
    let frame = Frame {
        origin: anchor.pos,
        u: anchor.tangent,
        v: perp,
    };
    let clearance = profile.half_width + ROAD_CLEARANCE_MARGIN;
    let (streets, street_edges) = build_streets(&frame, clearance);

    let half_block = (BLOCK_PITCH - STREET_WIDTH) / 2.0;
    let mut blocks = Vec::new();
    for bv in 0..BLOCKS_V {
        for bu in 0..BLOCKS_U {
            let centre_u = (bu as f32 - (BLOCKS_U as f32 - 1.0) / 2.0) * BLOCK_PITCH;
            let centre_v = clearance + bv as f32 * BLOCK_PITCH + BLOCK_PITCH / 2.0;
            let block_rect = Rect {
                centre_u,
                centre_v,
                half_u: half_block,
                half_v: half_block,
            };

            let centre = frame.point(centre_u, centre_v);
            if terrain.steepness(centre.x, centre.y) > BLOCK_SLOPE_CAP {
                continue;
            }
            let raw_corners = block_rect.corners(&frame);
            if raw_corners
                .iter()
                .any(|c| terrain.steepness(c.x, c.y) > BLOCK_SLOPE_CAP * 1.5)
            {
                continue;
            }
            if overlaps_road_or_water(terrain, network, clearance, &raw_corners) {
                continue;
            }

            let Some(verge_rect) = block_rect.inset(VERGE_WIDTH) else {
                continue;
            };
            let verge_corners = verge_rect.corners(&frame);

            let parcels: Vec<Parcel> = subdivide(verge_rect, TARGET_FRONTAGE, MAX_SUBDIVIDE_DEPTH)
                .into_iter()
                .filter_map(|parcel_rect| {
                    let polygon = parcel_rect.corners(&frame);
                    let footprint = parcel_rect.inset(SETBACK)?.corners(&frame);
                    if overlaps_road_or_water(terrain, network, clearance, &footprint) {
                        return None;
                    }
                    Some(Parcel { polygon, footprint })
                })
                .collect();

            blocks.push(Block {
                polygon: verge_corners,
                parcels,
            });
        }
    }

    if blocks.is_empty() {
        return None;
    }

    Some(Settlement {
        anchor: anchor.pos,
        streets,
        street_edges,
        blocks,
    })
}
