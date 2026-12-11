//! Building a world: the pregen passes, the road network, the race circuit and the towns along it.

use super::*;
use crate::world::road_geometry::CrossSection;

/// How close a network road may come to the race circuit, in metres, before
/// it is left out: far enough that the two embankments never meet.
const CIRCUIT_CLEARANCE: f32 = 70.0;

/// Whether any point along `polyline` comes within `distance` of any point
/// along `other`.
fn comes_near(polyline: &[Vec2], other: &[Vec2], distance: f32) -> bool {
    let densify = |line: &[Vec2]| -> Vec<Vec2> {
        let mut out = Vec::new();
        for pair in line.windows(2) {
            let steps = (pair[0].distance(pair[1]) / 8.0).ceil().max(1.0) as usize;
            for k in 0..steps {
                out.push(pair[0].lerp(pair[1], k as f32 / steps as f32));
            }
        }
        out.extend(line.last());
        out
    };
    let (a, b) = (densify(polyline), densify(other));
    let d2 = distance * distance;
    a.iter()
        .any(|p| b.iter().any(|q| p.distance_squared(*q) < d2))
}

/// Whether `polyline` runs over ground a set piece raises or through a
/// town's grid.
fn crosses_plans(polyline: &[Vec2], layout: &crate::world::circuit::features::Layout) -> bool {
    polyline.windows(2).any(|pair| {
        let steps = (pair[0].distance(pair[1]) / 8.0).ceil().max(1.0) as usize;
        (0..=steps).any(|k| {
            let p = pair[0].lerp(pair[1], k as f32 / steps as f32);
            layout.lift(p) > 0.5 || layout.towns.iter().any(|t| t.frame.contains(p, 30.0))
        })
    })
}

/// Widest a ribbon column may be, in metres.
const RIBBON_COLUMN_STEP: f32 = 3.0;

impl Terrain {
    /// Lays the circuit's side roads (see [`crate::world::structures::forks`])
    /// into the world: each one's stamp under the overlay's stronger cells,
    /// its ribbon after every other road's (so where it meets the circuit,
    /// the circuit wins), and its centreline - linked to nothing, like the
    /// circuit's, so the network's lap finder never takes it.
    ///
    /// `network_lines` is how many centrelines there were before any town's
    /// streets were added: the circuit's and the network's own. A side road
    /// joins only the network's.
    fn add_forks(&mut self, circuit: &[CrossSection], former: &[Vec<Vec2>], network_lines: usize) {
        let network: Vec<Vec<Vec2>> = self
            .road_centrelines
            .iter()
            .take(network_lines)
            .skip(1)
            .cloned()
            .collect();
        let spurs = crate::world::structures::forks::plan(
            self,
            circuit,
            &self.structures.list,
            &network,
            former,
        );
        for spur in spurs {
            self.field.overlay_mut().merge(spur.overlay);
            let rows: Vec<(Vec2, Vec2, f32)> = spur
                .fork
                .sections
                .iter()
                .map(|s| (s.pos, s.normal, s.extent))
                .collect();
            if let Some(ribbon) = Ribbon::from_rows(
                &rows,
                crate::world::roads::GRADED.half_width,
                RIBBON_COLUMN_STEP,
            ) {
                self.road_ribbons.push(ribbon);
            }
            self.road_centrelines.push(spur.stations);
            self.road_links.push((usize::MAX, usize::MAX));
            self.structures.forks.push(spur.fork);
        }
    }

    /// Lays a town's side streets (see [`crate::world::settlements::lay_streets`])
    /// into the world the way [`Self::add_forks`] lays a side road, closes
    /// each where it opens onto the lap, and returns their cross-sections
    /// for the town's buildings to line.
    fn add_streets(
        &mut self,
        plan: &crate::world::settlements::TownPlan,
        circuit: &[CrossSection],
    ) -> Vec<Vec<CrossSection>> {
        let streets = crate::world::settlements::lay_streets(self, plan, circuit);
        let mut sections = Vec::with_capacity(streets.len());
        for street in streets {
            self.field.overlay_mut().merge(street.overlay);
            let rows: Vec<(Vec2, Vec2, f32)> = street
                .sections
                .iter()
                .map(|s| (s.pos, s.normal, s.extent))
                .collect();
            if let Some(ribbon) = Ribbon::from_rows(
                &rows,
                crate::world::roads::GRADED.half_width,
                RIBBON_COLUMN_STEP,
            ) {
                self.road_ribbons.push(ribbon);
            }
            self.road_centrelines.push(street.stations);
            self.road_links.push((usize::MAX, usize::MAX));
            sections.push(street.sections);
        }
        // Closed where they open onto the lap, as the forks' side roads are.
        let closed = crate::world::structures::street_closures::plan(circuit, &sections);
        self.structures.closed_streets.extend(closed);
        sections
    }

    /// Derives a terrain flavour from the seed, so different seeds give visibly
    /// different countryside rather than the same hills shuffled around, then
    /// runs the pregen passes that bake into the field before anything ever
    /// samples it: erosion and hydrology (see [`crate::world::erosion`]) carve
    /// the height residual and flow layers, and biome provinces (see
    /// [`crate::world::biomes`]) fill in the biome and surface layers. The two
    /// write to disjoint grids, so the order between them does not matter.
    pub fn new(seed: u64) -> Self {
        Self::with_scale(seed, WorldScale::active())
    }

    /// [`Self::new`], at a given feature scale rather than the active one.
    pub fn with_scale(seed: u64, scale: WorldScale) -> Self {
        let mut field = WorldField::with_scale(seed, scale);
        crate::loading::stage(crate::loading::TERRAIN);
        let traces = crate::world::erosion::generate(&mut field, seed);
        crate::loading::stage(crate::loading::BIOMES);
        biomes::generate(&mut field, seed);
        let watercourses = crate::world::watercourses::build(&mut field, seed, &traces);
        let mut terrain = Self {
            seed,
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
        };

        // Roads run as a third, later pass rather than alongside the two
        // above: unlike erosion and biomes (which only ever write into
        // their own disjoint grids), routing and stamping need a working
        // Terrain to query - `roads::generate` reads `Terrain::height` and
        // `Terrain::steepness`, both already folding in erosion and biome
        // data - so it has to run against a `Terrain` that already has
        // those two passes baked in, not the bare `WorldField` erosion and
        // biomes themselves work from. See `crate::world::roads`'s module
        // doc for why the network and the corridor stamp are computed
        // against the *pristine* terrain (no overlay yet) rather than
        // reading and writing the same field at once.
        crate::loading::stage(crate::loading::NETWORK);
        let mut network = crate::world::roads::generate(&terrain, &crate::world::roads::GRADED);
        // The race circuit is laid out on purpose (see `world::circuit`); the
        // network's own roads give way to it wherever they would come near,
        // so the circuit never shares ground with a junction or a crossing.
        crate::loading::stage(crate::loading::CIRCUIT);
        let routed = crate::world::circuit::generate(&terrain);
        // The towns' street grids and the set pieces are spliced into the
        // routed lap, and the landforms under the set pieces raised into the
        // ground before anything is built on it.
        let layout = routed
            .as_ref()
            .map(|points| crate::world::circuit::features::plan(&terrain, points))
            .unwrap_or_default();
        crate::world::circuit::features::apply_sculpts(&mut terrain.field, &layout.sculpts);
        terrain.circuit_features = layout.features.clone();
        let circuit = routed.map(|_| layout.points.clone());
        // The roads left out are remembered: a fork may run out along one.
        // A road over a raised landform or through a town's grid goes too:
        // it was routed over ground that is no longer there.
        let mut former = Vec::new();
        if let Some(circuit) = &circuit {
            let (near, far): (Vec<_>, Vec<_>) = std::mem::take(&mut network.edges)
                .into_iter()
                .partition(|edge| {
                    comes_near(&edge.polyline, circuit, CIRCUIT_CLEARANCE)
                        || crosses_plans(&edge.polyline, &layout)
                });
            network.edges = far;
            former = near.into_iter().map(|edge| edge.polyline).collect();
        }
        crate::loading::stage(crate::loading::GRADING);
        let mut stamped = crate::world::road_geometry::stamp_network_full(
            &terrain,
            &network,
            &crate::world::roads::GRADED,
        );
        // The towns along the circuit are sited on its cross-sections before
        // it is stamped, so their main streets can be kept paved, and built
        // once it is, against the embankment it actually got.
        let mut sites = Vec::new();
        let mut circuit_sections = None;
        if let Some(circuit) = &circuit {
            // Stamped last so it wins any tie in the overlay, and listed
            // first so its ribbon wins any overlap in the mesher.
            let (surface, dirt, structures) = crate::world::road_geometry::stamp_circuit(
                &terrain,
                circuit,
                &layout.zones,
                &crate::world::circuit::RACE,
                &mut stamped.overlay,
                &mut |sections| {
                    sites = crate::world::settlements::site(&layout.towns, sections);
                    sites.iter().map(|site| site.span).collect()
                },
            );
            circuit_sections = Some(surface.sections.clone());
            terrain.race_circuit = Some(surface.stations.clone());
            terrain.race_dirt = dirt;
            terrain.structures.list = structures;
            stamped.stations.insert(0, surface.stations);
            stamped.sections.insert(0, surface.sections);
        }
        *terrain.field.overlay_mut() = stamped.overlay;
        terrain.road_ribbons = stamped
            .sections
            .iter()
            .filter_map(|sections| {
                let rows: Vec<(Vec2, Vec2, f32)> = sections
                    .iter()
                    .map(|s| (s.pos, s.normal, s.extent))
                    .collect();
                Ribbon::from_rows(
                    &rows,
                    crate::world::roads::GRADED.half_width,
                    RIBBON_COLUMN_STEP,
                )
            })
            .collect();
        if terrain.race_circuit.is_some() {
            let (gaps, covered): (Vec<_>, Vec<_>) =
                terrain.structures.list.iter().partition(|s| s.is_jump());
            let span = |s: &&crate::world::structures::Structure| (s.first, s.last);
            let covered: Vec<(usize, usize)> = covered
                .iter()
                .filter(|s| !s.is_underpass())
                .map(span)
                .collect();
            let gaps: Vec<(usize, usize)> = gaps.iter().map(span).collect();
            let (lower, over) = terrain.structures.level_spans();
            if let Some(first) = terrain.road_ribbons.first_mut() {
                *first = first
                    .clone()
                    .into_race()
                    .with_covered(&covered)
                    .with_gaps(&gaps)
                    .with_levels(&lower, &over);
            }
        }
        terrain.road_centrelines = stamped.stations;
        terrain.road_links = network.edges.iter().map(|e| (e.a, e.b)).collect();
        if terrain.race_circuit.is_some() {
            // The circuit is no edge between sites; a link from nowhere to
            // nowhere keeps the network's lap finder off it.
            terrain.road_links.insert(0, (usize::MAX, usize::MAX));
        }

        // The towns' buildings (#34/#35) and their pads (#36) run as a
        // fourth pass, after the road overlay above is installed: each
        // building is placed against the ground the way the circuit's
        // embankment and every road have already reshaped it, and kept clear
        // of every road centreline just stored. Each building then reads its
        // floor level off its own finished pad.
        crate::loading::stage(crate::loading::TOWNS);
        if let Some(sections) = &circuit_sections {
            // Each town's side streets first, so its buildings keep off them
            // and line them.
            let network_lines = terrain.road_centrelines.len();
            let streets: Vec<Vec<Vec<CrossSection>>> = sites
                .iter()
                .map(|site| terrain.add_streets(&site.plan, sections))
                .collect();
            let mut towns = crate::world::settlements::build(&terrain, sections, &sites, &streets);
            let pads = crate::world::terrain_adapt::adapt(
                &terrain,
                &crate::world::settlements::footprints(&towns),
            );
            terrain.field.overlay_mut().merge(pads);
            crate::world::settlements::settle(&terrain, &mut towns);
            terrain.towns = towns;

            // The forks, last: each side road keeps clear of the towns just
            // built, and runs on to join a network road where one is near.
            crate::loading::stage(crate::loading::FORKS);
            terrain.add_forks(sections, &former, network_lines);
        }
        terrain.structures.build_walls();

        terrain
    }
}
