//! Two grounds in one place: over a tunnel and under a bridge, what a body
//! stands on depends on how high it is.
//!
//! The overlay holds a structure's road - the bore's floor, the deck - across
//! its footprint, while the ground drawn there is the natural one (see
//! `ribbon::Kind::Cover`): the hill over the bore, the valley floor under the
//! deck. [`Terrain::ground`] picks between them by height, so a buggy driven
//! across the hill over a tunnel stays on the hill, and one down in the
//! valley drives under the bridge, while the field on the circuit drives
//! through the one and over the other.

use super::*;

/// How far under the hill's surface a body still stands on it rather than
/// on the bore's floor, in metres - a fair margin, since the hill is at least
/// [`crate::world::structures::TUNNEL_COVER`] over the road.
pub(crate) const HILL_REACH: f32 = 2.0;
/// How far under a deck a body still stands on it rather than on the ground
/// below, in metres: just past the slab's depth.
const DECK_REACH: f32 = crate::world::structures::DECK_DEPTH + 0.2;

impl Terrain {
    /// If a body at height `y` over `(x, z)` stands on the natural ground
    /// rather than the stamped one, that ground's height.
    fn natural_layer(&self, x: f32, z: f32, y: f32) -> Option<f32> {
        let structure = self.structures.footprint(Vec2::new(x, z))?;
        let natural = self.natural_height(x, z);
        if structure.is_tunnel() {
            (y > natural - HILL_REACH).then_some(natural)
        } else {
            (y < self.height(x, z) - DECK_REACH).then_some(natural)
        }
    }

    /// The ground a body at height `y` meets at `(x, z)`: [`Self::height`],
    /// but for over a tunnel or under a bridge - see this module.
    pub fn ground(&self, x: f32, z: f32, y: f32) -> f32 {
        self.natural_layer(x, z, y)
            .unwrap_or_else(|| self.height(x, z))
    }

    /// [`Self::normal`] of the ground a body at height `y` meets.
    pub fn ground_normal(&self, x: f32, z: f32, y: f32) -> Vec3 {
        if self.natural_layer(x, z, y).is_some() {
            self.natural_normal(x, z)
        } else {
            self.normal(x, z)
        }
    }

    /// [`Self::surface_class`] of the ground a body at height `y` meets: the
    /// natural ground's own cover, off the road.
    pub fn ground_surface(&self, x: f32, z: f32, y: f32) -> u8 {
        if self.natural_layer(x, z, y).is_some() {
            self.field.surface().sample_nearest(x, z).unwrap_or(0)
        } else {
            self.surface_class(x, z)
        }
    }

    /// The bed under the water at `(x, z)`: under a bridge, the natural
    /// ground, not its deck.
    pub fn seabed(&self, x: f32, z: f32) -> f32 {
        if self.structures.footprint(Vec2::new(x, z)).is_some() {
            self.natural_height(x, z)
        } else {
            self.height(x, z)
        }
    }
}
