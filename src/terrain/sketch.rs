//! A world generated as far as its race track: the [`Sketch`] a track picker previews and [`Sketch::finish`] resumes.

use super::*;
use crate::loading::{self, Progress, Silent};
use crate::world::circuit::features::{self, Layout};
use crate::world::road_geometry::CircuitPlan;
use crate::world::settlements::Site;

/// A world generated as far as it takes to know its race track exactly: the
/// ground baked round the circuit's country (erosion, biomes, rivers), the
/// circuit routed, its set pieces and towns laid out and sculpted in, and its
/// height profile and structures planned. Nothing is stamped yet - no road
/// network, ribbons, towns or side roads, and no chunk is built.
///
/// [`Sketch::finish`] resumes from here into the full [`Terrain`], redoing
/// none of it, and builds exactly the track the sketch describes. A sketch
/// is `Send`, so several can be built at once on worker threads.
pub struct Sketch {
    pub(super) terrain: Terrain,
    pub(super) layout: Layout,
    /// The circuit's plan; `None` if no circuit could be laid out.
    pub(super) plan: Option<CircuitPlan>,
    /// The towns sited along the circuit.
    pub(super) sites: Vec<Site>,
}

/// One planned structure on a sketched lap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SketchStructure {
    pub(crate) kind: crate::world::structures::Kind,
    /// Where it starts and ends, in metres along the lap from the start line.
    pub(crate) start: f32,
    pub(crate) end: f32,
}

impl Terrain {
    /// [`Self::sketch_with`], reporting nowhere.
    pub fn sketch(seed: u64, spec: WorldSpec) -> Sketch {
        Self::sketch_with(seed, spec, &Silent)
    }

    /// Generates `seed`'s world as far as its race track - see [`Sketch`].
    ///
    /// The circuit's country is scouted first, on the analytic terrain alone
    /// (see [`crate::world::circuit::scout`]), and only the square round it is
    /// baked: erosion and hydrology (see [`crate::world::erosion`]) carve the
    /// height residual and flow layers, biome provinces (see
    /// [`crate::world::biomes`]) fill in the biome and surface layers - the
    /// two write to disjoint grids - and the rivers are carved in. The circuit
    /// is then routed over that ground (see [`crate::world::circuit`]), its
    /// set pieces and towns spliced in and their landforms sculpted, and its
    /// profile and structures planned (see
    /// [`crate::world::road_geometry::plan_circuit`]). Should no candidate
    /// route in the best country, the next is baked and tried.
    pub fn sketch_with(seed: u64, spec: WorldSpec, progress: &dyn Progress) -> Sketch {
        let spec = WorldSpec::new(spec.scale.sanitised(), spec.generation.sanitised());
        progress.stage(loading::SCOUTING);
        let countries = crate::world::circuit::scout(seed, &spec);
        let mut tried = None;
        for country in &countries {
            let terrain = Self::bake(seed, spec, country.area, progress);
            // The race circuit is laid out on purpose (see `world::circuit`).
            progress.stage(loading::CIRCUIT);
            let routed = crate::world::circuit::generate(&terrain, country);
            let found = routed.is_some();
            tried = Some((terrain, routed));
            if found {
                break;
            }
        }
        let (terrain, routed) = tried.unwrap_or_else(|| {
            (
                Self::bake(seed, spec, crate::world::Area::DEFAULT, progress),
                None,
            )
        });
        Self::lay_out(terrain, routed, progress)
    }

    /// A terrain with its field baked over `area`, and nothing built on it.
    fn bake(seed: u64, spec: WorldSpec, area: crate::world::Area, progress: &dyn Progress) -> Self {
        progress.stage(loading::TERRAIN);
        let mut field = WorldField::over(seed, spec.scale, area);
        let traces = crate::world::erosion::generate(&mut field, seed);
        progress.stage(loading::BIOMES);
        biomes::generate(&mut field, seed);
        progress.stage(loading::RIVERS);
        let watercourses = crate::world::watercourses::build(&mut field, seed, &traces);
        Self {
            seed,
            generation: spec.generation,
            params: AnalyticParams::derive(seed, field.scale()),
            field,
            road_centrelines: Vec::new(),
            road_links: Vec::new(),
            road_ribbons: Vec::new(),
            race_circuit: None,
            race_dirt: DirtSectors::default(),
            towns: Vec::new(),
            circuit_features: Vec::new(),
            structures: Structures::default(),
            watercourses,
        }
    }

    /// The sketch of `terrain` with the circuit `routed` round it: set
    /// pieces and towns spliced in, landforms sculpted, profile planned.
    fn lay_out(mut terrain: Self, routed: Option<Vec<Vec2>>, progress: &dyn Progress) -> Sketch {
        progress.stage(loading::SET_PIECES);
        // The towns' street grids and the set pieces are spliced into the
        // routed lap, and the landforms under the set pieces raised into the
        // ground before anything is built on it.
        let layout = routed
            .as_ref()
            .map(|points| features::plan(&terrain, points))
            .unwrap_or_default();
        features::apply_sculpts(&mut terrain.field, &layout.sculpts);
        terrain.circuit_features = layout.features.clone();
        // The towns along the circuit are sited on its cross-sections before
        // it is stamped, so their main streets can be kept paved.
        progress.stage(loading::PROFILE);
        let mut sites = Vec::new();
        let plan = routed.map(|_| {
            crate::world::road_geometry::plan_circuit(
                &terrain,
                &layout.points,
                &layout.zones,
                &crate::world::circuit::RACE,
                &mut |sections| {
                    sites = crate::world::settlements::site(&layout.towns, sections);
                    sites.iter().map(|site| site.span).collect()
                },
            )
        });
        Sketch {
            terrain,
            layout,
            plan,
            sites,
        }
    }
}

impl Sketch {
    pub fn seed(&self) -> u64 {
        self.terrain.seed
    }

    pub fn scale(&self) -> &WorldScale {
        self.terrain.scale()
    }

    /// Everything the sketch was generated from besides its seed.
    pub fn spec(&self) -> WorldSpec {
        self.terrain.spec()
    }

    /// Whether a circuit could be laid out on this seed at all.
    pub fn has_circuit(&self) -> bool {
        self.plan.is_some()
    }

    /// The lap's centreline, closed (the last point repeats the first), from
    /// the start line - exactly the [`Terrain::race_circuit`] the finished
    /// world will have. Empty without a circuit.
    pub fn lap(&self) -> &[Vec2] {
        self.plan.as_ref().map_or(&[], |plan| &plan.stations)
    }

    /// The lap's length, in metres.
    pub fn length(&self) -> f32 {
        self.plan.as_ref().map_or(0.0, CircuitPlan::length)
    }

    /// The road round the lap as `(position, road height)` at each of its
    /// cross-sections, a few metres apart; the last repeats the first.
    pub fn lap_profile(&self) -> Vec<(Vec2, f32)> {
        self.plan.as_ref().map_or_else(Vec::new, |plan| {
            plan.sections.iter().map(|s| (s.pos, s.height)).collect()
        })
    }

    /// How far the road climbs in one lap, in metres: every rise added up.
    pub fn climb(&self) -> f32 {
        self.plan.as_ref().map_or(0.0, |plan| {
            plan.sections
                .windows(2)
                .map(|pair| (pair[1].height - pair[0].height).max(0.0))
                .sum()
        })
    }

    /// The towns the lap runs through, in lap order.
    pub(crate) fn towns(&self) -> Vec<crate::world::settlements::Kind> {
        self.sites.iter().map(|site| site.kind).collect()
    }

    /// The set pieces spliced into the lap.
    pub(crate) fn set_pieces(&self) -> Vec<crate::world::circuit::features::Kind> {
        self.layout.features.iter().map(|f| f.kind).collect()
    }

    /// The lap's tunnels, bridges and jumps, in lap order.
    pub(crate) fn structures(&self) -> Vec<SketchStructure> {
        self.plan.as_ref().map_or_else(Vec::new, |plan| {
            plan.structures
                .iter()
                .map(|&(kind, first, last)| SketchStructure {
                    kind,
                    start: plan.along[first],
                    end: plan.along[last],
                })
                .collect()
        })
    }

    /// Where the lap passes over itself, the stretch over the deck and a
    /// little either side, as a line to draw over the rest of the lap - as
    /// [`crate::course::Course::over_lines`] has it once finished. A deck
    /// carried on as a viaduct is drawn only where it passes over the road.
    pub(crate) fn over(&self) -> Vec<Vec<Vec2>> {
        use crate::world::structures::Kind;
        const RUN: f32 = 14.0;
        let Some(plan) = &self.plan else {
            return Vec::new();
        };
        let under: Vec<Vec2> = plan
            .structures
            .iter()
            .filter(|(kind, _, _)| *kind == Kind::Underpass)
            .flat_map(|&(_, first, last)| plan.sections[first..=last].iter().map(|s| s.pos))
            .collect();
        plan.structures
            .iter()
            .filter(|(kind, _, _)| *kind == Kind::Overpass)
            .map(|&(_, first, last)| {
                let (from, to) = (plan.along[first] - RUN, plan.along[last] + RUN);
                let run: Vec<Vec2> = plan
                    .sections
                    .iter()
                    .zip(&plan.along)
                    .filter(|(_, &s)| s >= from && s <= to)
                    .map(|(section, _)| section.pos)
                    .collect();
                let over = |p: &Vec2| crate::course::over_the_road(*p, &under);
                match (run.iter().position(over), run.iter().rposition(over)) {
                    (Some(lo), Some(hi)) => run[lo..=hi].to_vec(),
                    _ => run,
                }
            })
            .collect()
    }

    /// The ground's height at `(x, z)`, as nature and the set pieces left it -
    /// the lap's road is not stamped in. Cheap enough to draw a thumbnail with.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        self.terrain.natural_height(x, z)
    }

    /// Whether `(x, z)` is under open water.
    pub fn is_water(&self, x: f32, z: f32) -> bool {
        self.height(x, z) < crate::config::WATER_LEVEL
    }

    /// The square the world was baked over, as its least and greatest
    /// corners: past it the ground is plain analytic terrain.
    pub fn bounds(&self) -> (Vec2, Vec2) {
        self.terrain.field.bounds()
    }
}

/// A sketch is built on a worker thread and handed back to the game's.
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<Sketch>();
};
