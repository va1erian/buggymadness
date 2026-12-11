//! Scouting the race circuit's country before any ground is baked, and the square round it the field is baked over.
//!
//! Baking a field - erosion, biomes, rivers - is most of what generating a
//! world costs, and the race only ever reaches the ground round its own lap.
//! So the candidate loops are first scored on what can be known without a
//! field: the analytic terrain, with the mountain ridges raised on a coarse
//! mountain mask, and the biome provinces read straight from their Worley
//! cells. The best one fixes the country: a square [`LOOP_MARGIN`] past its
//! outline, which is all that gets baked. Inside it the circuit is routed as
//! it always was, from that candidate and a few variations on it, judged on
//! the real ground.
//!
//! The margin keeps a catchment round the lap for its rivers, room for the
//! road network the side roads join, and the lap itself clear of the field's
//! fade at the square's edge.

use super::*;
use crate::terrain::{alpine_ridge, analytic_height, AnalyticParams};
use crate::world::biomes::{bake_mask, dominant_archetype, Provinces, MASK_ONE};
use crate::world::{GenParams, Grid, WorldScale, WorldSpec};

/// How far past a candidate's outline the baked square reaches, in metres:
/// [`OUTLINE_MARGIN`] (so the candidate fits once baked) plus the most
/// [`Area::around`]'s snapping can move the square's centre.
const LOOP_MARGIN: f32 = OUTLINE_MARGIN + Area::SNAP;
/// Variations on the scouted candidate routed alongside it.
const VARIANTS: usize = 11;
/// Countries kept in reserve, in case nothing routes in the best one.
const COUNTRIES: usize = 3;
/// Spacing of the coarse mountain mask the scouting judges on, in metres.
const MASK_SPACING: f32 = 64.0;
/// Step of the central differences a slope is read from, in metres.
const SLOPE_STEP: f32 = 0.6;
/// Salt of the variations' own random stream.
const VARIANT_SALT: u64 = 0x5C0_7ED0_0A1E_0002;

/// What a candidate loop is judged on: the ground's height and slope, how
/// strongly a massif claims it, and which biome dominates it.
pub(crate) trait Ground: Sync {
    fn height(&self, p: Vec2) -> f32;
    /// `0` flat to `1` vertical.
    fn steepness(&self, p: Vec2) -> f32;
    fn massif(&self, p: Vec2) -> f32;
    /// Index into [`ARCHETYPES`].
    fn biome(&self, p: Vec2) -> usize;
}

impl Ground for Terrain {
    fn height(&self, p: Vec2) -> f32 {
        Terrain::height(self, p.x, p.y)
    }

    fn steepness(&self, p: Vec2) -> f32 {
        Terrain::steepness(self, p.x, p.y)
    }

    fn massif(&self, p: Vec2) -> f32 {
        self.field().massif_at(p.x, p.y)
    }

    fn biome(&self, p: Vec2) -> usize {
        dominant_biome(self, p)
    }
}

/// The ground as it can be known before anything is baked.
struct Analytic {
    seed: u64,
    scale: WorldScale,
    params: AnalyticParams,
    provinces: Provinces,
    /// The mountain mask over the scouting arena, coarse.
    mask: Grid<i16>,
}

impl Analytic {
    fn new(seed: u64, scale: &WorldScale) -> Self {
        let provinces = Provinces::new(scale, seed);
        // Over the whole arena candidates are dropped in, and as far again
        // as the blur reaches.
        let half = Area::DEFAULT.half_extent + 256.0;
        let resolution = (half * 2.0 / MASK_SPACING).round() as usize + 1;
        let mut mask = Grid::filled_around(Vec2::ZERO, resolution, MASK_SPACING, 0i16);
        bake_mask(&mut mask, &provinces);
        Self {
            seed,
            scale: *scale,
            params: AnalyticParams::derive(seed, scale),
            provinces,
            mask,
        }
    }

    fn at(&self, x: f32, z: f32) -> f32 {
        analytic_height(&self.params, self.seed, x, z)
            + alpine_ridge(self.massif(Vec2::new(x, z)), &self.scale, self.seed, x, z)
    }
}

impl Ground for Analytic {
    fn height(&self, p: Vec2) -> f32 {
        self.at(p.x, p.y)
    }

    fn steepness(&self, p: Vec2) -> f32 {
        let e = SLOPE_STEP;
        let dx = self.at(p.x + e, p.y) - self.at(p.x - e, p.y);
        let dz = self.at(p.x, p.y + e) - self.at(p.x, p.y - e);
        let normal = macroquad::math::Vec3::new(-dx, 2.0 * e, -dz).normalize();
        1.0 - normal.y.clamp(0.0, 1.0)
    }

    fn massif(&self, p: Vec2) -> f32 {
        self.mask
            .sample_height_metres(p.x, p.y)
            .map_or(0.0, |raw| (raw * 100.0 / MASK_ONE).clamp(0.0, 1.0))
    }

    fn biome(&self, p: Vec2) -> usize {
        dominant_archetype(p.x, p.y, &self.provinces)
    }
}

/// Where a circuit is to be laid out: the square to bake, and the candidate
/// loops to route in it once it is baked.
#[derive(Clone)]
pub(crate) struct Country {
    pub(crate) area: Area,
    pub(crate) shapes: Vec<Shape>,
    /// Figure eights to route instead of the blobs: only in the country
    /// scouted round one, on a seed that lays out a figure eight.
    pub(crate) eights: Vec<figure_eight::Eight>,
}

/// The countries a circuit could be laid out in, best first: each the square
/// round one of the seed's candidate loops that pre-scores best on the
/// analytic ground, and no two round the same candidate. Up to [`COUNTRIES`],
/// in case nothing routes in the first.
pub(crate) fn scout(seed: u64, spec: &WorldSpec) -> Vec<Country> {
    let ground = Analytic::new(seed, &spec.scale);
    let params = &spec.generation;
    let mut rng = Rng::new(seed ^ SALT);
    let candidates: Vec<Shape> = (0..CANDIDATES)
        .map(|_| random_shape(&mut rng, params.lap_scale()))
        .collect();
    // Each candidate is scored on its own thread: they only read, and the
    // results come back in candidate order.
    let threads = crate::world::generation_threads();
    let chunk = candidates.len().div_ceil(threads).max(1);
    let ground = &ground;
    let scores: Vec<Option<f32>> = std::thread::scope(|scope| {
        let handles: Vec<_> = candidates
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .map(|shape| prescore(ground, Area::DEFAULT, shape))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("circuit scouting thread panicked"))
            .collect()
    });
    let mut ranked: Vec<(f32, usize)> = scores
        .iter()
        .enumerate()
        .filter_map(|(i, score)| score.map(|s| (s, i)))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));

    let mut countries: Vec<Country> = Vec::new();
    for &(_, i) in &ranked {
        if countries.len() >= COUNTRIES {
            break;
        }
        let winner = &candidates[i];
        // A candidate whose whole outline the last country already holds
        // would be routed there anyway.
        let held = |country: &Country| {
            winner.outline(240).iter().all(|&p| {
                let d = (p - country.area.centre).abs();
                d.x.max(d.y) <= country.area.half_extent - OUTLINE_MARGIN
            })
        };
        if countries.iter().any(held) {
            continue;
        }
        let reach = reach(winner);
        let area = Area::around(winner.centre, reach + LOOP_MARGIN);
        let mut shapes = vec![winner.clone()];
        shapes.extend(variants(seed, i, winner, reach));
        // The other candidates too: any that fits is routed on its merits.
        shapes.extend(
            candidates
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != i)
                .map(|(_, shape)| shape.clone()),
        );
        countries.push(Country {
            area,
            shapes,
            eights: Vec::new(),
        });
    }
    // A seed that lays out a figure eight bakes round the best one first.
    if figure_eight::chosen(seed, params) {
        if let Some(country) = eight_country(ground, seed, params) {
            countries.insert(0, country);
        }
    }
    countries
}

/// The country round `seed`'s best figure eight on the analytic `ground`,
/// with every eight to route there, or `None` if no eight pre-scores.
fn eight_country(ground: &Analytic, seed: u64, params: &GenParams) -> Option<Country> {
    let eights = figure_eight::candidates(seed, params.lap_scale());
    let (_, best) = eights
        .iter()
        .enumerate()
        .filter_map(|(i, eight)| {
            prescore_outline(ground, Area::DEFAULT, &eight.outline(240)).map(|s| (s, i))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))?;
    let winner = &eights[best];
    let reach = winner.reach() + figure_eight::VARIANT_SHIFT * std::f32::consts::SQRT_2;
    let area = Area::around(winner.centre(), reach + LOOP_MARGIN);
    let mut ordered = vec![winner.clone()];
    ordered.extend(figure_eight::variants(seed, winner, params.lap_scale()));
    ordered.extend(
        eights
            .iter()
            .enumerate()
            .filter(|&(j, _)| j != best)
            .map(|(_, e)| e.clone()),
    );
    Some(Country {
        area,
        shapes: Vec::new(),
        eights: ordered,
    })
}

/// How far a shape's outline gets from its centre, in metres.
fn reach(shape: &Shape) -> f32 {
    shape
        .outline(240)
        .iter()
        .map(|p| p.distance(shape.centre))
        .fold(0.0, f32::max)
}

/// [`VARIANTS`] seeded variations on `winner` (the `index`th candidate): the
/// same centre, a radius a little smaller, a fresh wobble and turn - none
/// reaching further than `reach`, so all fit where it does.
fn variants(seed: u64, index: usize, winner: &Shape, reach_limit: f32) -> Vec<Shape> {
    let mut rng = Rng::new(seed ^ SALT ^ VARIANT_SALT ^ index as u64);
    (0..VARIANTS)
        .map(|_| {
            let radius = winner.radius * rng.range(0.8, 1.0);
            let mut shape = random_outline(&mut rng, winner.centre, radius);
            let out = reach(&shape);
            if out > reach_limit {
                shape.radius *= reach_limit / out;
            }
            shape
        })
        .collect()
}
