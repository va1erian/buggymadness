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

/// Widest a ribbon column may be, in metres.
const RIBBON_COLUMN_STEP: f32 = 3.0;

impl Terrain {
    /// Lays the circuit's side roads (see [`crate::world::structures::forks`])
    /// into the world: each one's stamp under the overlay's stronger cells,
    /// its ribbon after every other road's (so where it meets the circuit,
    /// the circuit wins), and its centreline - linked to nothing, like the
    /// circuit's, so the network's lap finder never takes it.
    fn add_forks(&mut self, circuit: &[CrossSection], former: &[Vec<Vec2>]) {
        let network: Vec<Vec<Vec2>> = self.road_centrelines.iter().skip(1).cloned().collect();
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
        crate::world::erosion::generate(&mut field, seed);
        crate::loading::stage(crate::loading::BIOMES);
        biomes::generate(&mut field, seed);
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
            structures: Structures::default(),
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
        let circuit = crate::world::circuit::generate(&terrain);
        // The roads left out are remembered: a fork may run out along one.
        let mut former = Vec::new();
        if let Some(circuit) = &circuit {
            let (near, far): (Vec<_>, Vec<_>) = std::mem::take(&mut network.edges)
                .into_iter()
                .partition(|edge| comes_near(&edge.polyline, circuit, CIRCUIT_CLEARANCE));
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
                &crate::world::circuit::RACE,
                &mut stamped.overlay,
                &mut |sections| {
                    sites = crate::world::settlements::site(&terrain, sections);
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
            let covered: Vec<(usize, usize)> = terrain
                .structures
                .list
                .iter()
                .map(|s| (s.first, s.last))
                .collect();
            if let Some(first) = terrain.road_ribbons.first_mut() {
                *first = first.clone().into_race().with_covered(&covered);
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
            let mut towns = crate::world::settlements::build(&terrain, sections, &sites);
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
            terrain.add_forks(sections, &former);
        }
        terrain.structures.build_walls();

        terrain
    }
}
