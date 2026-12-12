//! Two grounds in one place: over a tunnel and under a bridge, what a body
//! stands on depends on how high it is.
//!
//! The overlay holds a structure's road - the bore's floor, the deck - across
//! its footprint, while the ground drawn there is the natural one (see
//! `ribbon::Kind::Cover`): the hill over the bore, the valley floor under the
//! deck. [`Terrain::ground`] picks between them by height, so a buggy driven
//! across the hill over a tunnel stays on the hill, and one down in the
//! valley drives under the bridge, while the field on the circuit drives
//! through the one and over the other. Under an overpass the ground below
//! the deck is the lower road, kept apart from the overlay (see
//! `world::structures::LowerGround`).

use super::*;
use crate::world::structures::Structure;

/// How far under the hill's surface a body still stands on it rather than
/// on the bore's floor, in metres - a fair margin, since the hill is at least
/// [`crate::world::structures::TUNNEL_COVER`] over the road.
pub(crate) const HILL_REACH: f32 = 2.0;
/// How far under a deck a body still stands on it rather than on the ground
/// below, in metres: just past the slab's depth.
const DECK_REACH: f32 = crate::world::structures::DECK_DEPTH + 0.2;

/// How far under a deck's road the ground drawn beneath it stays at most, in
/// metres: just past the slab's depth.
const SOFFIT_CLEAR: f32 = crate::world::structures::DECK_DEPTH + 0.1;

impl Terrain {
    /// If a body at height `y` over `(x, z)` stands on the ground drawn
    /// rather than the stamped one, that ground's height.
    fn natural_layer(&self, x: f32, z: f32, y: f32) -> Option<f32> {
        let p = Vec2::new(x, z);
        let structure = self.structures.footprint(p)?;
        if structure.is_tunnel() {
            let natural = self.natural_height(x, z);
            (y > natural - HILL_REACH).then_some(natural)
        } else {
            // An overpass's deck is judged by its own height, not the
            // overlay's: along the deck's edge the overlay blends from the
            // deck down to the road beneath, and that blend is no kerb.
            let deck = match structure.lower {
                Some(_) => structure.footprint(p).map_or(f32::MAX, |at| at.height),
                None => self.height(x, z),
            };
            (y < deck - DECK_REACH).then(|| self.cover_of(structure, x, z))
        }
    }

    /// The ground drawn over or under `structure` at `(x, z)`: the natural
    /// ground, but for under an overpass's deck, where it is the lower road
    /// and its cutting.
    ///
    /// Under a deck it is kept below the slab, so where the deck's end
    /// meets a bank higher than itself the bank does not show through it.
    fn cover_of(&self, structure: &Structure, x: f32, z: f32) -> f32 {
        let natural = self.natural_height(x, z);
        match &structure.lower {
            Some(lower) => {
                let ground = lower.height(natural, x, z);
                match structure.locate(Vec2::new(x, z)) {
                    Some(at) => ground.min(at.height - SOFFIT_CLEAR),
                    None => ground,
                }
            }
            None => natural,
        }
    }

    /// The ground drawn where a structure's road is stamped over or through
    /// it (`ribbon::Kind::Cover`): the hill over a bore, the valley floor
    /// under a bridge, the lower road under an overpass's deck - and the
    /// natural ground anywhere else.
    pub fn cover_height(&self, x: f32, z: f32) -> f32 {
        let p = Vec2::new(x, z);
        match self.structures.footprint(p) {
            Some(structure) => self.cover_of(structure, x, z),
            // The ground drawn under a deck reaches its footprint's edge,
            // where it may land a hair outside: next to a deck the ground is
            // the stamped one - the lower road's cutting - and not the
            // natural ground, which there can stand metres over it.
            None if self.structures.beside_deck(p) => self.height(x, z),
            None => self.natural_height(x, z),
        }
    }

    /// [`Self::normal`], of [`Self::cover_height`].
    pub fn cover_normal(&self, x: f32, z: f32) -> Vec3 {
        let Some(structure) = self
            .structures
            .footprint(Vec2::new(x, z))
            .filter(|s| s.lower.is_some())
        else {
            return self.natural_normal(x, z);
        };
        let h = |x: f32, z: f32| self.cover_of(structure, x, z);
        let dx = h(x + NORMAL_EPS, z) - h(x - NORMAL_EPS, z);
        let dz = h(x, z + NORMAL_EPS) - h(x, z - NORMAL_EPS);
        Vec3::new(-dx, 2.0 * NORMAL_EPS, -dz).normalize()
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
            self.cover_normal(x, z)
        } else {
            self.normal(x, z)
        }
    }

    /// [`Self::surface_class`] of the ground a body at height `y` meets: the
    /// natural ground's own cover off the road, or the lower road's under an
    /// overpass.
    pub fn ground_surface(&self, x: f32, z: f32, y: f32) -> u8 {
        if self.natural_layer(x, z, y).is_some() {
            let lower = self
                .structures
                .footprint(Vec2::new(x, z))
                .and_then(|s| s.lower.as_ref())
                .and_then(|lower| lower.surface(x, z));
            lower.unwrap_or_else(|| self.field.surface().sample_nearest(x, z).unwrap_or(0))
        } else {
            self.surface_class(x, z)
        }
    }

    /// The road's height at `p` for a car heading along `dir`: where the lap
    /// passes over itself, the deck or the road under it, whichever runs
    /// that way; [`Self::height`] anywhere else.
    pub fn road_height(&self, p: Vec2, dir: Vec2) -> f32 {
        if self.structures.below_deck(p, dir) {
            self.cover_height(p.x, p.y)
        } else {
            self.height(p.x, p.y)
        }
    }

    /// The bed under the water at `(x, z)`: under a bridge, the natural
    /// ground, not its deck.
    pub fn seabed(&self, x: f32, z: f32) -> f32 {
        if self.structures.footprint(Vec2::new(x, z)).is_some() {
            self.cover_height(x, z)
        } else {
            self.height(x, z)
        }
    }
}
