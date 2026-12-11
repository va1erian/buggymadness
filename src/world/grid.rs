//! A square, regularly spaced grid of cells centred on a point of the world.
//!
//! Every coarse layer in [`super::WorldField`] is one of these at its own
//! resolution and cell type: they differ only in what they store, never in how
//! a world position maps to a cell index. Keeping that mapping in one place
//! means every layer agrees on where the arena's edge is.

use std::hash::{Hash, Hasher};

use macroquad::math::Vec2;

/// One dimension of a Catmull-Rom spline through four evenly spaced samples,
/// at fractional position `t` in `[0, 1]` between the middle two.
///
/// This is what makes height sampling C1 - continuous in slope, not just in
/// value - rather than the C0 a bilinear lookup gives. A suspension sampled at
/// 240 Hz feels a C0 seam at every cell edge as a washboard; a spline through
/// the surrounding four points does not have one to feel.
fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

/// A square grid of `resolution * resolution` cells, `spacing` metres apart,
/// covering `centre +- half_extent` on each axis.
#[derive(Clone)]
pub struct Grid<T> {
    cells: Vec<T>,
    resolution: usize,
    spacing: f32,
    centre: Vec2,
}

impl<T: Copy> Grid<T> {
    /// A grid centred on the world origin with every cell set to `value`.
    pub fn filled(resolution: usize, spacing: f32, value: T) -> Self {
        Self::filled_around(Vec2::ZERO, resolution, spacing, value)
    }

    /// A grid centred on `centre` with every cell set to `value`.
    pub fn filled_around(centre: Vec2, resolution: usize, spacing: f32, value: T) -> Self {
        assert!(
            resolution >= 2,
            "a grid needs at least a 2x2 stencil to sample"
        );
        Self {
            cells: vec![value; resolution * resolution],
            resolution,
            spacing,
            centre,
        }
    }

    /// The world position the grid is centred on.
    pub fn centre(&self) -> Vec2 {
        self.centre
    }

    /// How much of [`super::edge_fade`]'s taper remains at `(x, z)`, from
    /// `1.0` deep inside the grid to `0.0` at and past its edge.
    pub fn fade(&self, x: f32, z: f32) -> f32 {
        super::edge_fade(self.centre, self.half_extent(), x, z)
    }

    pub fn resolution(&self) -> usize {
        self.resolution
    }

    /// What the cells take in memory, in bytes.
    pub fn bytes(&self) -> usize {
        self.cells.len() * std::mem::size_of::<T>()
    }

    pub fn spacing(&self) -> f32 {
        self.spacing
    }

    /// Distance from the centre to the last valid sample coordinate, in
    /// metres.
    ///
    /// The grid holds `resolution` sample *points* per edge, `spacing` metres
    /// apart - not `resolution` cells - so the last one sits `resolution - 1`
    /// spacings from the first, and this is exactly half of that. Using
    /// `resolution * spacing / 2` instead is the classic fencepost error: it
    /// overshoots by one spacing, and [`Self::cell_coord`] would then report a
    /// position as in-bounds right up to an edge no sample actually reaches.
    pub fn half_extent(&self) -> f32 {
        (self.resolution - 1) as f32 * self.spacing / 2.0
    }

    /// The fractional cell coordinate for a world position, or `None` if it
    /// falls outside the grid entirely.
    fn cell_coord(&self, x: f32, z: f32) -> Option<(f32, f32)> {
        let half = self.half_extent();
        let last = (self.resolution - 1) as f32;
        let u = (x - self.centre.x + half) / self.spacing;
        let v = (z - self.centre.y + half) / self.spacing;
        if u < 0.0 || v < 0.0 || u > last || v > last {
            None
        } else {
            Some((u, v))
        }
    }

    /// The cell at integer coordinates, clamped to the grid's own edge.
    ///
    /// Clamping rather than panicking or wrapping is deliberate: this is only
    /// ever called for the four points of a sampling stencil around an
    /// in-bounds position, and the stencil legitimately overhangs the grid by
    /// up to one cell right at the arena's own border. Clamping there just
    /// repeats the edge cell, which is exactly what you want a spline to do at
    /// a boundary it was never given data past.
    fn at(&self, ix: i32, iz: i32) -> T {
        let last = self.resolution as i32 - 1;
        let ix = ix.clamp(0, last) as usize;
        let iz = iz.clamp(0, last) as usize;
        self.cells[iz * self.resolution + ix]
    }

    /// Reads one cell by its integer coordinates, clamped to the grid's own
    /// edge exactly like the internal sampling stencil - see [`Self::at`].
    /// Public because callers outside this module (generation passes, tests)
    /// sometimes need the raw cell rather than a world-position sample.
    pub fn get_at(&self, ix: usize, iz: usize) -> T {
        self.at(ix as i32, iz as i32)
    }

    /// Overwrites one cell by its integer coordinates. Out-of-range coordinates
    /// are ignored rather than panicking, since callers stamping a footprint
    /// near the arena's edge should not have to clip it themselves.
    pub fn set_at(&mut self, ix: usize, iz: usize, value: T) {
        if ix < self.resolution && iz < self.resolution {
            self.cells[iz * self.resolution + ix] = value;
        }
    }

    /// The integer cell coordinate a world position rounds to, if it falls
    /// inside the grid.
    pub fn index_at(&self, x: f32, z: f32) -> Option<(usize, usize)> {
        let (u, v) = self.cell_coord(x, z)?;
        Some((u.round() as usize, v.round() as usize))
    }

    /// The world position of a grid sample point - the inverse of
    /// [`Self::cell_coord`]. Used by generation passes that walk every cell of
    /// a grid and need to know what world position each one covers.
    pub fn world_pos(&self, ix: usize, iz: usize) -> (f32, f32) {
        let half = self.half_extent();
        (
            self.centre.x + ix as f32 * self.spacing - half,
            self.centre.y + iz as f32 * self.spacing - half,
        )
    }

    /// The raw value of the cell nearest `(x, z)`, or `None` outside the
    /// grid's extent.
    ///
    /// Unlike [`Grid::sample_height_metres`] this does no interpolation - it
    /// exists for callers that want to look at exactly what a cell holds
    /// rather than a smoothed height, such as the field inspector's debug
    /// view colouring the ground by whichever raw layer is selected.
    pub fn sample_nearest(&self, x: f32, z: f32) -> Option<T> {
        let (u, v) = self.cell_coord(x, z)?;
        Some(self.at(u.round() as i32, v.round() as i32))
    }
}

impl<T: Copy + Hash> Grid<T> {
    /// Feeds the grid's shape and every cell, in row-major order, into
    /// `hasher`. Row-major order over a dense `Vec` is inherently
    /// deterministic, unlike the sparse [`super::Overlay`] - there is no
    /// hash-map ordering to account for here.
    pub fn hash_into<H: Hasher>(&self, hasher: &mut H) {
        self.resolution.hash(hasher);
        self.spacing.to_bits().hash(hasher);
        self.centre.x.to_bits().hash(hasher);
        self.centre.y.to_bits().hash(hasher);
        for cell in &self.cells {
            cell.hash(hasher);
        }
    }
}

impl Grid<i16> {
    /// Catmull-Rom bicubic sample of a height-residual grid storing
    /// centimetres, returned in metres. `None` outside the grid's extent.
    pub fn sample_height_metres(&self, x: f32, z: f32) -> Option<f32> {
        let (u, v) = self.cell_coord(x, z)?;
        let ix = u.floor() as i32;
        let iz = v.floor() as i32;
        let tx = u - ix as f32;
        let tz = v - iz as f32;

        let sample = |dx: i32, dz: i32| self.at(ix + dx, iz + dz) as f32 * 0.01;

        let mut rows = [0.0f32; 4];
        for (row, dz) in (-1..=2).enumerate() {
            rows[row] = catmull_rom(
                sample(-1, dz),
                sample(0, dz),
                sample(1, dz),
                sample(2, dz),
                tx,
            );
        }
        Some(catmull_rom(rows[0], rows[1], rows[2], rows[3], tz))
    }

    /// Bilinear sample of the same grid, in metres. Only ever used to
    /// demonstrate what the bicubic sampler avoids - see the module's tests -
    /// production code always goes through [`Self::sample_height_metres`].
    #[cfg(test)]
    fn sample_height_bilinear_metres(&self, x: f32, z: f32) -> Option<f32> {
        let (u, v) = self.cell_coord(x, z)?;
        let ix = u.floor() as i32;
        let iz = v.floor() as i32;
        let (tx, tz) = (u - ix as f32, v - iz as f32);

        let sample = |dx: i32, dz: i32| self.at(ix + dx, iz + dz) as f32 * 0.01;
        let top = sample(0, 0) + (sample(1, 0) - sample(0, 0)) * tx;
        let bottom = sample(0, 1) + (sample(1, 1) - sample(0, 1)) * tx;
        Some(top + (bottom - top) * tz)
    }
}

impl Grid<[u8; 4]> {
    /// Bilinearly-interpolated weight of one archetype at a world position, in
    /// `0.0..=1.0`. `None` outside the grid.
    ///
    /// This is the biome grid's read side - see
    /// [`crate::world::biomes`] for the `[u8; 4]` encoding it decodes: byte 0
    /// names the dominant archetype at the nearest cell, byte 1 its weight;
    /// bytes 2 and 3 name a secondary archetype and its weight, the two
    /// weights always summing to 255.
    ///
    /// Interpolation happens *after* decoding to a scalar, not on the raw
    /// bytes: two neighbouring cells can name completely different
    /// archetypes in bytes 0 and 2, and averaging index bytes across that
    /// would be meaningless. The weight of one specific, named archetype is
    /// instead a smoothly varying scalar field by construction - the
    /// generation pass blends it across roughly an 80 m band at every
    /// province border - so bilinear interpolation of that scalar is exactly
    /// the right tool, and is what keeps a province border from reading as a
    /// visible seam even though the grid itself only holds a sample every
    /// 16 m.
    pub fn sample_archetype_weight(&self, archetype: u8, x: f32, z: f32) -> Option<f32> {
        let (u, v) = self.cell_coord(x, z)?;
        let ix = u.floor() as i32;
        let iz = v.floor() as i32;
        let tx = u - ix as f32;
        let tz = v - iz as f32;

        let decode = |cell: [u8; 4]| -> f32 {
            let mut weight = 0u16;
            if cell[0] == archetype {
                weight += cell[1] as u16;
            }
            if cell[2] == archetype {
                weight += cell[3] as u16;
            }
            weight as f32 / 255.0
        };

        let sample = |dx: i32, dz: i32| decode(self.at(ix + dx, iz + dz));
        let top = sample(0, 0) + (sample(1, 0) - sample(0, 0)) * tx;
        let bottom = sample(0, 1) + (sample(1, 1) - sample(0, 1)) * tx;
        Some(top + (bottom - top) * tz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_grid_samples_flat_everywhere() {
        let grid = Grid::filled(8, 4.0, 250i16); // 2.50 m, uniformly
        for i in 0..20 {
            let x = -10.0 + i as f32;
            assert!((grid.sample_height_metres(x, 0.3).unwrap() - 2.5).abs() < 1e-4);
        }
    }

    #[test]
    fn sampling_outside_the_grid_returns_none() {
        let grid = Grid::filled(8, 4.0, 0i16);
        let half = grid.half_extent();
        assert!(grid.sample_height_metres(half + 50.0, 0.0).is_none());
        assert!(grid.sample_height_metres(0.0, -half - 50.0).is_none());
    }

    #[test]
    fn bicubic_sampling_smooths_a_step_that_bilinear_leaves_sharp() {
        // A single raised cell in the middle of an otherwise flat grid - the
        // synthetic version of a levelled pad or a road stamp, without needing
        // the actual stamping feature (#32/#36) to exist yet.
        let mut grid = Grid::filled(16, 4.0, 0i16);
        grid.set_at(8, 8, 300); // a 3 m step at the centre cell

        // Walk a fine line straight across the step and track the largest
        // change in *slope* between consecutive samples - the thing an
        // under-damped suspension at 240 Hz actually feels. A true C0 seam
        // shows up as a slope change that does not shrink as the step gets
        // finer; a C1 curve's does.
        let probe = |sampler: &dyn Fn(f32, f32) -> Option<f32>| -> f32 {
            let step = 0.05;
            let mut heights = Vec::new();
            let mut x = -4.0;
            while x <= 4.0 {
                heights.push(sampler(x, 0.0).unwrap());
                x += step;
            }
            let slopes: Vec<f32> = heights.windows(2).map(|w| (w[1] - w[0]) / step).collect();
            slopes
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max)
        };

        let bicubic_kink = probe(&|x, z| grid.sample_height_metres(x, z));
        let bilinear_kink = probe(&|x, z| grid.sample_height_bilinear_metres(x, z));

        assert!(
            bicubic_kink < bilinear_kink * 0.5,
            "bicubic sampling ({bicubic_kink:.3}) did not meaningfully smooth the step \
             bilinear sampling ({bilinear_kink:.3}) leaves sharp"
        );
    }

    #[test]
    fn writes_outside_the_grid_are_ignored_not_panics() {
        let mut grid = Grid::filled(4, 4.0, 0i16);
        grid.set_at(999, 999, 42); // must not panic
        assert!(grid.sample_height_metres(0.0, 0.0).unwrap().abs() < 1e-6);
    }

    #[test]
    fn archetype_weight_is_zero_for_an_absent_archetype() {
        let grid: Grid<[u8; 4]> = Grid::filled(8, 16.0, [3, 255, 0, 0]);
        assert_eq!(grid.sample_archetype_weight(3, 0.0, 0.0), Some(1.0));
        assert_eq!(grid.sample_archetype_weight(1, 0.0, 0.0), Some(0.0));
    }

    #[test]
    fn archetype_weight_blends_smoothly_across_a_cell_boundary() {
        // One half of the grid fully claimed by archetype 0, the other half by
        // archetype 1, with a couple of blended cells at the seam - the same
        // shape the Worley pass leaves behind at a province border.
        let mut grid: Grid<[u8; 4]> = Grid::filled(16, 16.0, [0, 255, 1, 0]);
        for iz in 0..16 {
            grid.set_at(7, iz, [0, 160, 1, 95]);
            grid.set_at(8, iz, [0, 95, 1, 160]);
            for ix in 9..16 {
                grid.set_at(ix, iz, [1, 255, 0, 0]);
            }
        }

        let half = grid.half_extent();
        let step = 0.2;
        let mut previous = grid.sample_archetype_weight(0, -half, 0.0).unwrap();
        let mut max_jump = 0.0f32;
        let mut x = -half + step;
        while x <= half {
            let weight = grid.sample_archetype_weight(0, x, 0.0).unwrap();
            max_jump = max_jump.max((weight - previous).abs());
            previous = weight;
            x += step;
        }

        assert!(
            max_jump < 0.05,
            "archetype weight jumped by {max_jump} between {step} m samples - a visible seam"
        );
    }

    #[test]
    fn sample_nearest_reads_the_written_cell_back_raw() {
        let mut grid = Grid::filled(8, 4.0, 0u8);
        let (ix, iz) = grid.index_at(0.0, 0.0).unwrap();
        grid.set_at(ix, iz, 7);
        assert_eq!(grid.sample_nearest(0.0, 0.0), Some(7));

        let half = grid.half_extent();
        assert_eq!(grid.sample_nearest(half + 50.0, 0.0), None);
    }
}
