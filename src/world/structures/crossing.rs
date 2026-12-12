//! Where the lap crosses itself: the ground under the deck, which level a point of the road is on, and the piers between the two.
//!
//! The overlay holds the deck where the upper stretch passes over the lower
//! one (see `road_geometry::levels`). The lower road under it, with its
//! cutting and the ground either side, is kept in a [`LowerGround`] of the
//! overpass's own, which [`crate::terrain::Terrain::ground`] reads for a body
//! under the deck and the mesher draws the ground under it from.

use std::sync::Arc;

use super::structure::Located;
use super::*;
use crate::world::Overlay;

/// Distance from the lower road's centreline to the line of piers either
/// side of it, in metres: just past its shoulder.
pub(crate) const PIER_OFFSET: f32 = HALF_WIDTH + 2.25;
/// Offsets across the deck of each line's columns, in metres.
pub(crate) const PIER_COLUMNS: [f32; 3] = [-6.0, 0.0, 6.0];

/// The ground under an overpass's deck as it was stamped before the deck
/// was: the lower road and its cutting, as overlay cells over the natural
/// ground.
#[derive(Clone)]
pub(crate) struct LowerGround(Arc<Overlay>);

impl std::fmt::Debug for LowerGround {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LowerGround({} cells)", self.0.len())
    }
}

impl LowerGround {
    /// The ground's height at `(x, z)`, where the natural ground is
    /// `natural`.
    pub(crate) fn height(&self, natural: f32, x: f32, z: f32) -> f32 {
        let cell = self.0.sample(x, z);
        natural + (cell.height - natural) * cell.weight
    }

    /// The surface class stamped at `(x, z)`, if any.
    pub(crate) fn surface(&self, x: f32, z: f32) -> Option<u8> {
        self.0
            .get(x, z)
            .filter(|cell| cell.weight > 0.0 && cell.surface != 0)
            .map(|cell| cell.surface)
    }
}

impl Structure {
    /// This overpass, with the ground under its deck.
    pub(crate) fn over(mut self, lower: Option<Overlay>) -> Self {
        self.lower = lower.map(|overlay| LowerGround(Arc::new(overlay)));
        self
    }

    /// The direction the road runs at `at`.
    fn heading(at: &Located) -> Vec2 {
        at.normal.perp()
    }
}

/// How far past an overpass's footprint [`Structures::beside_deck`] reaches,
/// in metres: a little more than the ground drawn under the deck overshoots
/// it by where the two are interpolated differently.
const BESIDE_DECK: f32 = 1.5;

/// A run of the circuit's cross-sections, first and last.
pub(crate) type SectionSpan = (usize, usize);

impl Structures {
    pub(crate) fn overpasses(&self) -> impl Iterator<Item = &Structure> {
        self.list.iter().filter(|s| s.is_overpass())
    }

    pub(crate) fn underpasses(&self) -> impl Iterator<Item = &Structure> {
        self.list.iter().filter(|s| s.is_underpass())
    }

    /// The strips the ribbon draws as the lower stretch under each crossing
    /// (its underpass), and as the upper stretch round it (the deck and as
    /// far again either side), by cross-section index.
    pub(crate) fn level_spans(&self) -> (Vec<SectionSpan>, Vec<SectionSpan>) {
        let reach = (crate::world::road_geometry::LEVEL_REACH
            / crate::world::road_geometry::CROSS_SECTION_STEP) as usize;
        let lower = self.underpasses().map(|s| (s.first, s.last)).collect();
        let over = self
            .overpasses()
            .map(|s| (s.first.saturating_sub(reach), s.last + reach))
            .collect();
        (lower, over)
    }

    /// Whether a car at `p` heading along `dir` is on the road under a
    /// deck rather than on the deck: inside an overpass's footprint and
    /// running nearer the underpass's heading than the deck's. The two
    /// cross at 60 degrees or more, so the heading tells them apart.
    pub(crate) fn below_deck(&self, p: Vec2, dir: Vec2) -> bool {
        let along = |s: &Structure| {
            s.locate(p)
                .filter(|at| at.lateral.abs() <= at.extent + 4.0)
                .map(|at| Structure::heading(&at).dot(dir).abs())
        };
        self.overpasses().any(|deck| {
            deck.footprint(p).is_some()
                && self
                    .underpasses()
                    .filter_map(along)
                    .any(|under| under > along(deck).unwrap_or(0.0))
        })
    }

    /// Whether `p` lies just past an overpass's footprint, within
    /// [`BESIDE_DECK`] of its edge or ends.
    pub(crate) fn beside_deck(&self, p: Vec2) -> bool {
        self.overpasses().any(|deck| {
            deck.locate(p).is_some_and(|at| {
                at.s >= -BESIDE_DECK
                    && at.s <= deck.length() + BESIDE_DECK
                    && at.lateral.abs() <= at.extent + BESIDE_DECK
            })
        })
    }

    /// If `p` is under an overpass's deck and `y` below it, the height of
    /// the deck's soffit there - the ceiling a camera under it keeps below.
    pub(crate) fn under_deck(&self, p: Vec2, y: f32) -> Option<f32> {
        self.overpasses().find_map(|deck| {
            let at = deck.locate(p)?;
            let on =
                at.s >= -1.0 && at.s <= deck.length() + 1.0 && at.lateral.abs() < HALF_WIDTH + 1.5;
            (on && y < at.height - DECK_DEPTH).then_some(at.height - DECK_DEPTH)
        })
    }

    /// Each pier column under an overpass: where it stands and the height of
    /// the deck's soffit over it. Its columns stand in two lines either
    /// side of the lower road, [`PIER_OFFSET`] from its centreline, under
    /// the deck at [`PIER_COLUMNS`] across it.
    pub(crate) fn piers(&self) -> Vec<(Vec2, f32)> {
        let mut out = Vec::new();
        for (deck, under) in self.overpasses().zip(self.underpasses()) {
            for &lateral in &PIER_COLUMNS {
                // Walk along the deck at this offset across it, watching
                // which side of the lower road it is on.
                let mut last: Option<(Vec2, f32, f32)> = None;
                for pair in deck.sections.windows(2) {
                    for step in 0..8 {
                        let t = step as f32 / 8.0;
                        let (a, b) = (&pair[0], &pair[1]);
                        let normal = a.normal.lerp(b.normal, t).normalize_or_zero();
                        let p = a.pos.lerp(b.pos, t) + normal * lateral;
                        let height = a.height + (b.height - a.height) * t;
                        let Some(at) = under.locate(p) else {
                            last = None;
                            continue;
                        };
                        if let Some((q, side, h)) = last {
                            for target in [-PIER_OFFSET, PIER_OFFSET] {
                                if (side - target) * (at.lateral - target) <= 0.0
                                    && side != at.lateral
                                {
                                    let f = (target - side) / (at.lateral - side);
                                    out.push((q.lerp(p, f), h + (height - h) * f - DECK_DEPTH));
                                }
                            }
                        }
                        last = Some((p, at.lateral, height));
                    }
                }
            }
        }
        out
    }

    /// Walls round each pier column, so a car under the deck stops at them.
    pub(super) fn pier_walls(&self, walls: &mut Walls) {
        let Some(under) = self.underpasses().next() else {
            return;
        };
        for (p, soffit) in self.piers() {
            let Some(at) = under.locate(p) else {
                continue;
            };
            let along = Structure::heading(&at) * 0.5;
            walls.push(Wall {
                a: p - along,
                b: p + along,
                bottom: at.height - 3.0,
                top: soffit,
            });
        }
    }
}
