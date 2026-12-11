//! The fine overlay: sparse 0.5 m corrections stamped over the coarse field.
//!
//! Nothing writes to this yet - road cut-and-fill and building pads are later
//! issues - but the contract they will write through is worth settling now,
//! since the coarse field's [`super::WorldField::height_residual_at`] already
//! needs somewhere to check for one.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

/// Cell spacing of the fine overlay, in metres.
///
/// A 4 km arena at this spacing densely would be tens of millions of cells,
/// almost all of them empty - roads and building pads cover a tiny fraction of
/// the world. Sparse storage is what makes 0.5 m resolution affordable at all.
const OVERLAY_SPACING: f32 = 0.5;

/// One sparse fine-resolution correction: a road or building pad overriding
/// the terrain height within its own footprint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayCell {
    /// Absolute world height this cell blends towards.
    pub height: f32,
    /// How strongly this cell overrides the height under it, `0` (no effect)
    /// to `1` (replaces it outright). This is what lets a stamp fade at its
    /// own edge - a smoothstep ramp from 0 to 1 across the last metre or two
    /// of a corridor - without any neighbouring cell needing to know about it.
    pub weight: f32,
    /// Surface class this cell paints, for whichever later consumer reads it
    /// (road albedo, tyre grip, ...). `0` means "no override": read the coarse
    /// surface layer instead.
    pub surface: u8,
}

/// The fine overlay itself.
///
/// A `BTreeMap` rather than a `HashMap`: iteration order has to be
/// deterministic for [`Self::hash_into`] to mean anything across runs, and a
/// sorted key order gets that for free instead of needing a separate sort
/// step every time the field is hashed.
pub struct Overlay {
    cells: BTreeMap<(i32, i32), OverlayCell>,
}

impl Overlay {
    pub fn new() -> Self {
        Self {
            cells: BTreeMap::new(),
        }
    }

    fn key(x: f32, z: f32) -> (i32, i32) {
        (
            (x / OVERLAY_SPACING).round() as i32,
            (z / OVERLAY_SPACING).round() as i32,
        )
    }

    /// Stamps one cell, overwriting whatever was there.
    pub fn set(&mut self, x: f32, z: f32, cell: OverlayCell) {
        self.cells.insert(Self::key(x, z), cell);
    }

    /// The cell nearest `(x, z)`, if anything has stamped one there.
    pub fn get(&self, x: f32, z: f32) -> Option<OverlayCell> {
        self.cells.get(&Self::key(x, z)).copied()
    }

    /// A bilinearly interpolated read at continuous `(x, z)`, rather than
    /// [`Self::get`]'s snap-to-nearest-cell lookup - what
    /// [`crate::terrain::Terrain::height`] actually samples through.
    ///
    /// The rest of the terrain reads height through a Catmull-Rom bicubic
    /// sample of the coarse grid (see [`super::Grid::sample_height_metres`]),
    /// smooth everywhere; this overlay's own [`Self::get`] instead snapped
    /// straight to whichever `0.5 m` cell was nearest, a plain step
    /// function. That was invisible as long as nothing sampled it more
    /// than once per cell, but the terrain mesher's own tessellation is
    /// coarser than `0.5 m` - so a road climbing real grade read back as a
    /// visible staircase, each `0.5 m` stamped step surviving straight
    /// into the rendered surface instead of blending smoothly the way
    /// every other height source in the game already does.
    ///
    /// Weight blends by the ordinary four-corner bilinear basis. Height is
    /// a *weight-weighted* average of the same four corners, not a plain
    /// average of `height` alone - an absent corner (nothing stamped
    /// there) carries weight `0` and an arbitrary placeholder height, and
    /// folding that placeholder into a plain average would pull the
    /// blended height toward nonsense right where the corridor's own edge
    /// legitimately fades toward natural ground; weighting by each
    /// corner's own contribution correctly drops it out instead. The
    /// surface class is not interpolated - a fractional class number is
    /// meaningless - so it takes whichever corner contributes the most
    /// weight to the blend, the closest thing to "nearest" that still
    /// respects the same weighting the height and weight blend use.
    pub fn sample(&self, x: f32, z: f32) -> OverlayCell {
        let fx = x / OVERLAY_SPACING;
        let fz = z / OVERLAY_SPACING;
        let ix0 = fx.floor() as i32;
        let iz0 = fz.floor() as i32;
        let tx = fx - ix0 as f32;
        let tz = fz - iz0 as f32;

        let corners = [
            ((1.0 - tx) * (1.0 - tz), self.cells.get(&(ix0, iz0))),
            (tx * (1.0 - tz), self.cells.get(&(ix0 + 1, iz0))),
            ((1.0 - tx) * tz, self.cells.get(&(ix0, iz0 + 1))),
            (tx * tz, self.cells.get(&(ix0 + 1, iz0 + 1))),
        ];

        let mut weight_sum = 0.0f32;
        let mut height_sum = 0.0f32;
        let mut dominant: Option<(f32, u8)> = None;
        for (basis, cell) in corners {
            let Some(cell) = cell else { continue };
            let contribution = basis * cell.weight;
            weight_sum += contribution;
            height_sum += contribution * cell.height;
            if dominant.is_none_or(|(best, _)| contribution > best) {
                dominant = Some((contribution, cell.surface));
            }
        }

        let weight = weight_sum.clamp(0.0, 1.0);
        let height = if weight_sum > 1e-6 {
            height_sum / weight_sum
        } else {
            0.0
        };
        OverlayCell {
            height,
            weight,
            surface: dominant.map_or(0, |(_, surface)| surface),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Folds every cell of `other` into `self`. Where both stamped the same
    /// cell, the one that overrides the ground harder (the higher weight)
    /// wins, and `self`'s on a tie - so a later pass (building pads, #36)
    /// built against a `Terrain` that already has an earlier pass's stamps
    /// (road corridors) baked in can never shave a road's shoulder with the
    /// soft edge of a pad, while a pad's level interior still replaces the
    /// last faded metre of an embankment it reaches into.
    pub(crate) fn merge(&mut self, other: Overlay) {
        for (key, cell) in other.cells {
            match self.cells.entry(key) {
                std::collections::btree_map::Entry::Occupied(mut old) => {
                    if old.get().weight < cell.weight {
                        old.insert(cell);
                    }
                }
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(cell);
                }
            }
        }
    }

    /// Roughly what the cells take in memory, in bytes: each entry and its
    /// share of the tree's nodes.
    pub fn bytes(&self) -> usize {
        self.cells.len() * (std::mem::size_of::<((i32, i32), OverlayCell)>() + 8)
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub(super) fn hash_into<H: Hasher>(&self, hasher: &mut H) {
        self.cells.len().hash(hasher);
        for (&(ix, iz), cell) in &self.cells {
            ix.hash(hasher);
            iz.hash(hasher);
            cell.height.to_bits().hash(hasher);
            cell.weight.to_bits().hash(hasher);
            cell.surface.hash(hasher);
        }
    }
}

impl Default for Overlay {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_overlay_has_nothing_stamped() {
        let overlay = Overlay::new();
        assert!(overlay.is_empty());
        assert_eq!(overlay.get(12.0, -4.0), None);
    }

    #[test]
    fn a_stamped_cell_is_read_back_at_the_same_position() {
        let mut overlay = Overlay::new();
        let cell = OverlayCell {
            height: 11.5,
            weight: 1.0,
            surface: 3,
        };
        overlay.set(100.25, -40.0, cell);

        assert_eq!(overlay.get(100.25, -40.0), Some(cell));
        // Within half a cell either way should round to the same key.
        assert_eq!(overlay.get(100.4, -40.1), Some(cell));
        assert_eq!(overlay.get(50.0, -40.0), None);
    }

    /// [`Overlay::sample`]'s whole reason to exist: unlike [`Overlay::get`],
    /// reading between two stamped cells of different height should land
    /// somewhere in between, not snap to whichever is nearest - the fix for
    /// a road's real grade reading back as a staircase.
    #[test]
    fn sample_interpolates_smoothly_between_two_stamped_cells() {
        let mut overlay = Overlay::new();
        let cell_at = |height: f32| OverlayCell {
            height,
            weight: 1.0,
            surface: 5,
        };
        // Two adjacent cells (one `OVERLAY_SPACING` apart) at z=0 and their
        // z=1-cell neighbours, so every bilinear corner around the gap
        // between the first two is actually stamped.
        overlay.set(0.0, 0.0, cell_at(10.0));
        overlay.set(OVERLAY_SPACING, 0.0, cell_at(12.0));
        overlay.set(0.0, OVERLAY_SPACING, cell_at(10.0));
        overlay.set(OVERLAY_SPACING, OVERLAY_SPACING, cell_at(12.0));

        // Exactly on a stamped cell, sample should match it.
        assert!((overlay.sample(0.0, 0.0).height - 10.0).abs() < 1e-4);
        assert!((overlay.sample(OVERLAY_SPACING, 0.0).height - 12.0).abs() < 1e-4);

        // A quarter and three-quarters of the way across the gap (a
        // fractional cell coordinate no `set` ever wrote directly) should
        // land at the matching blend, not snap to whichever of the two
        // stamped cells happens to be nearer.
        let mid = overlay.sample(OVERLAY_SPACING * 0.25, 0.0).height;
        assert!(
            (mid - 10.5).abs() < 1e-3,
            "expected a smooth blend around 10.5 a quarter of the way across, got {mid}"
        );
        let further = overlay.sample(OVERLAY_SPACING * 0.75, 0.0).height;
        assert!(
            (further - 11.5).abs() < 1e-3,
            "expected a smooth blend around 11.5 three quarters of the way across, got {further}"
        );
        assert!(
            mid < further,
            "height should increase monotonically across the stamped span, not step"
        );
    }

    /// A point past every stamped cell should read as fully unstamped
    /// (weight 0), and a point with only some of its four bilinear corners
    /// stamped should blend towards that rather than being pulled towards
    /// an arbitrary placeholder height from the unstamped ones.
    #[test]
    fn sample_fades_towards_zero_weight_off_the_edge_of_a_stamp() {
        let mut overlay = Overlay::new();
        overlay.set(
            0.0,
            0.0,
            OverlayCell {
                height: 50.0,
                weight: 1.0,
                surface: 7,
            },
        );

        assert_eq!(overlay.sample(100.0, 100.0).weight, 0.0);

        // Only the (0,0) corner of this sample's four is stamped - a
        // quarter of full weight, and a height still exactly 50 (the
        // unstamped corners contribute nothing, not a diluted average).
        let near = overlay.sample(OVERLAY_SPACING * 0.5, OVERLAY_SPACING * 0.5);
        assert!(
            (near.weight - 0.25).abs() < 1e-3,
            "expected roughly a quarter weight with only one of four corners stamped, got {}",
            near.weight
        );
        assert!(
            (near.height - 50.0).abs() < 1e-3,
            "the one stamped corner's height should not be diluted by unstamped placeholders, got {}",
            near.height
        );
    }

    #[test]
    fn hashing_is_order_independent() {
        let mut a = Overlay::new();
        a.set(
            0.0,
            0.0,
            OverlayCell {
                height: 1.0,
                weight: 1.0,
                surface: 1,
            },
        );
        a.set(
            10.0,
            0.0,
            OverlayCell {
                height: 2.0,
                weight: 1.0,
                surface: 2,
            },
        );

        let mut b = Overlay::new();
        b.set(
            10.0,
            0.0,
            OverlayCell {
                height: 2.0,
                weight: 1.0,
                surface: 2,
            },
        );
        b.set(
            0.0,
            0.0,
            OverlayCell {
                height: 1.0,
                weight: 1.0,
                surface: 1,
            },
        );

        use std::collections::hash_map::DefaultHasher;
        let mut ha = DefaultHasher::new();
        let mut hb = DefaultHasher::new();
        a.hash_into(&mut ha);
        b.hash_into(&mut hb);
        assert_eq!(ha.finish(), hb.finish(), "insertion order changed the hash");
    }
}
