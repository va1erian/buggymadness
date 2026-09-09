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

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Folds every cell of `other` into `self`, `other`'s own cell winning
    /// wherever both stamped the same one - the same "last writer wins"
    /// rule a single stamping pass already applies to its own overlapping
    /// cross-sections. Lets a later pass (settlement pad levelling, #36)
    /// build its own overlay against a `Terrain` that already has an
    /// earlier pass's stamps (road corridors) baked in, then combine the
    /// two rather than one silently replacing the other via
    /// `WorldField::overlay_mut`.
    pub(crate) fn merge(&mut self, other: Overlay) {
        self.cells.extend(other.cells);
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
