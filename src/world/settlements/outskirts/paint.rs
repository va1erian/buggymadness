//! The colour the outskirts' lots paint the ground: crops in rows, mown
//! lawns, concrete, gravel and tarmac.

use macroquad::math::Vec3;

use super::*;

/// The lots one stretch of ground needs to look at, gathered once so each
/// vertex only tests those.
pub(crate) struct Painter<'a> {
    pub(super) lots: Vec<&'a Lot>,
    /// The mesh's vertex spacing, in metres: stripes finer than a few of
    /// these would only alias, so they fade out.
    pub(super) cell: f32,
}

impl<'a> Painter<'a> {
    /// The lots of `towns` reaching into the rectangle `min..max`, painted
    /// onto a mesh whose vertices are `cell` metres apart.
    pub(crate) fn new(towns: &'a [Town], min: Vec2, max: Vec2, cell: f32) -> Self {
        let lots = towns
            .iter()
            .filter(|t| {
                let nearest = t.centre.clamp(min, max);
                nearest.distance_squared(t.centre) <= t.radius * t.radius
            })
            .flat_map(|t| &t.lots)
            .filter(|l| {
                let reach = Vec2::splat(l.half.length());
                (l.centre + reach).cmpge(min).all() && (l.centre - reach).cmple(max).all()
            })
            .collect();
        Self { lots, cell }
    }

    /// `albedo` at `p`, painted over by every lot there, later ones on top.
    pub(crate) fn paint(&self, p: Vec2, mut albedo: Vec3) -> Vec3 {
        for lot in &self.lots {
            let inset = lot.inset(p);
            if inset <= 0.0 {
                continue;
            }
            let (colour, strength, edge) = self.look(lot, p);
            let fade = (inset / edge).min(1.0);
            albedo = albedo.lerp(colour, strength * fade);
        }
        albedo
    }

    /// The colour `lot` has at `p`, how strongly it covers the ground under
    /// it, and over how many metres in from its edge it fades in.
    fn look(&self, lot: &Lot, p: Vec2) -> (Vec3, f32, f32) {
        let d = p - lot.centre;
        // Rows run along the lot's length, so they vary across it.
        let v = d.dot(perp(lot.along));
        let rows = |period: f32, depth: f32| {
            let visible = ((period / self.cell - 2.5) / 1.5).clamp(0.0, 1.0);
            1.0 + (v * std::f32::consts::TAU / period).sin() * depth * visible
        };
        match lot.cover {
            Cover::Field(crop) => {
                let (colour, row) = match crop {
                    Crop::Wheat => (Vec3::new(0.76, 0.64, 0.32), rows(9.0, 0.06)),
                    Crop::Barley => (Vec3::new(0.80, 0.74, 0.47), rows(9.0, 0.05)),
                    Crop::Green => (Vec3::new(0.33, 0.50, 0.18), rows(5.0, 0.14)),
                    Crop::Ploughed => (Vec3::new(0.37, 0.27, 0.18), rows(5.0, 0.2)),
                    Crop::Pasture => (Vec3::new(0.36, 0.50, 0.21), 1.0),
                    Crop::Rapeseed => (Vec3::new(0.86, 0.79, 0.18), rows(7.0, 0.05)),
                };
                (colour * row, 0.88, 2.0)
            }
            Cover::Lawn => (Vec3::new(0.30, 0.50, 0.17) * rows(5.0, 0.07), 0.8, 0.8),
            Cover::Concrete => (Vec3::new(0.58, 0.57, 0.54), 1.0, 0.4),
            Cover::Gravel => (Vec3::new(0.50, 0.46, 0.39), 0.95, 1.0),
            Cover::Hardstand => (Vec3::new(0.46, 0.44, 0.41), 1.0, 0.6),
            Cover::Parking => (Vec3::new(0.19, 0.19, 0.20), 1.0, 0.4),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.lots.is_empty()
    }
}
