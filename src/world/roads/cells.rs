//! Per-cell terrain samples the router reads instead of re-sampling the ground.

use super::*;

/// What [`edge_cost`] needs to know about every routing-grid cell: its
/// height, whether it is under water, and how much wetland and mountain
/// massif claim it. A* asks about each cell from up to eight neighbours and
/// across dozens of searches, and a height sample is several octaves of
/// noise plus the mountain term - so it is all sampled once, across every
/// core, and read back as plain arrays.
pub(crate) struct RouteCells {
    grid: RouteGrid,
    height: Vec<f32>,
    wet: Vec<bool>,
    wetland: Vec<f32>,
    massif: Vec<f32>,
}

impl RouteCells {
    pub(crate) fn build(terrain: &Terrain) -> Self {
        let grid = RouteGrid::of(terrain.field());
        let n = grid.n();
        let threads = crate::world::generation_threads();
        let rows_per = n.div_ceil(threads);
        // Each thread fills its own band of rows; bands are joined in row
        // order, so the result never depends on scheduling.
        let bands: Vec<Vec<(f32, f32, f32)>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..n)
                .step_by(rows_per)
                .map(|first| {
                    scope.spawn(move || {
                        let mut band = Vec::with_capacity(rows_per * n);
                        for iz in first..(first + rows_per).min(n) {
                            for ix in 0..n {
                                let p = grid.world(ix, iz);
                                let wetland = terrain
                                    .field()
                                    .biome()
                                    .sample_archetype_weight(biomes::WETLAND as u8, p.x, p.y)
                                    .unwrap_or(0.0);
                                band.push((
                                    terrain.height(p.x, p.y),
                                    wetland,
                                    terrain.field().massif_at(p.x, p.y),
                                ));
                            }
                        }
                        band
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("route cell sampling thread panicked"))
                .collect()
        });
        let cells: Vec<(f32, f32, f32)> = bands.into_iter().flatten().collect();
        Self {
            grid,
            wet: cells.iter().map(|c| c.0 < WATER_LEVEL).collect(),
            height: cells.iter().map(|c| c.0).collect(),
            wetland: cells.iter().map(|c| c.1).collect(),
            massif: cells.iter().map(|c| c.2).collect(),
        }
    }

    /// The grid the cells are sampled over.
    pub(crate) fn grid(&self) -> &RouteGrid {
        &self.grid
    }

    /// Ground height at cell `index`, in metres.
    pub(crate) fn height(&self, index: usize) -> f32 {
        self.height[index]
    }

    pub(crate) fn wet(&self, index: usize) -> bool {
        self.wet[index]
    }

    pub(crate) fn wetland(&self, index: usize) -> f32 {
        self.wetland[index]
    }

    /// How strongly a mountain massif claims cell `index`, `0..=1`.
    pub(crate) fn massif(&self, index: usize) -> f32 {
        self.massif[index]
    }
}
