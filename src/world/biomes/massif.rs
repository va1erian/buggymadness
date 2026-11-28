//! The mountain mask: where alpine provinces raise massifs, blurred into foothills.
//!
//! A province's alpine weight drops from 1 to 0 across its border band, a
//! few tens of metres. That is fine for a colour tint, but a mountain several
//! hundred metres tall faded over the same distance is a wall. The mask is
//! that weight box-blurred three times (close to a Gaussian) over about a
//! third of a province, then eased, so a massif rises out of foothills and
//! peaks towards the core of its province.
//!
//! It covers a much bigger square than the biome grid - over 12 km across, as
//! far as the far terrain ring reaches - and is computed straight from the
//! Worley provinces (a pure function of position), so mountains stand on the
//! horizon too, not only inside the 4 km arena.

use super::{biome_cell, Provinces, ALPINE};
use crate::world::WorldField;

/// Cells across one edge of the mask grid.
pub(crate) const MASSIF_RESOLUTION: usize = 400;
/// Spacing of the mask grid, in metres: coarse, since the mask is smooth by
/// construction and the ridges on top are evaluated live.
pub(crate) const MASSIF_SPACING: f32 = 32.0;

/// Stored value of a full-strength mask cell. The grid is an `i16` grid so it
/// samples with the same C1 Catmull-Rom spline as the height residual - the
/// mask multiplies a few hundred metres of mountain, so a kink in it would be
/// a kink in the ground the suspension feels.
pub(crate) const MASK_ONE: f32 = 10_000.0;

/// Blur radius, as a fraction of a province's side.
const BLUR_FRACTION: f32 = 0.3;
/// Blurred weights below this are no mountain at all, and above
/// [`MASK_FULL`] a full one - so an alpine province's core reaches full
/// height and a lone sliver of alpine border never raises anything.
const MASK_START: f32 = 0.15;
const MASK_FULL: f32 = 0.8;

/// Fills `field`'s mountain mask from `provinces`.
pub(super) fn generate(field: &mut WorldField, provinces: &Provinces) {
    let resolution = field.massif().resolution();
    let spacing = field.massif().spacing();

    let mut weight = vec![0.0f32; resolution * resolution];
    for iz in 0..resolution {
        for ix in 0..resolution {
            let (x, z) = field.massif().world_pos(ix, iz);
            weight[iz * resolution + ix] = alpine_weight(biome_cell(x, z, provinces));
        }
    }

    let radius = ((provinces.cell_size() * BLUR_FRACTION / spacing).round() as usize).max(1);
    for _ in 0..3 {
        box_blur(&mut weight, resolution, radius);
    }

    for iz in 0..resolution {
        for ix in 0..resolution {
            let blurred = weight[iz * resolution + ix];
            let t = ((blurred - MASK_START) / (MASK_FULL - MASK_START)).clamp(0.0, 1.0);
            let eased = t * t * (3.0 - 2.0 * t);
            field
                .massif_mut()
                .set_at(ix, iz, (eased * MASK_ONE).round() as i16);
        }
    }
}

/// The alpine share of one encoded biome cell, `0.0..=1.0`.
fn alpine_weight(cell: [u8; 4]) -> f32 {
    let mut weight = 0u16;
    if cell[0] as usize == ALPINE {
        weight += cell[1] as u16;
    }
    if cell[2] as usize == ALPINE {
        weight += cell[3] as u16;
    }
    weight as f32 / 255.0
}

/// One separable box-blur pass of `radius` cells over a square grid, rows
/// then columns, clamping at the edges. Running sums keep it linear in the
/// grid size whatever the radius.
fn box_blur(values: &mut [f32], resolution: usize, radius: usize) {
    let mut line = vec![0.0f32; resolution];
    let window = (2 * radius + 1) as f32;
    let blur_line = |line: &mut [f32], read: &dyn Fn(usize) -> f32| {
        let last = resolution as i64 - 1;
        let at = |i: i64| read(i.clamp(0, last) as usize);
        let r = radius as i64;
        let mut sum: f32 = (-r..=r).map(at).sum();
        for (i, out) in line.iter_mut().enumerate() {
            *out = sum / window;
            let i = i as i64;
            sum += at(i + r + 1) - at(i - r);
        }
    };
    for row in 0..resolution {
        let start = row * resolution;
        let source = values[start..start + resolution].to_vec();
        blur_line(&mut line, &|i| source[i]);
        values[start..start + resolution].copy_from_slice(&line);
    }
    for column in 0..resolution {
        let source: Vec<f32> = (0..resolution)
            .map(|row| values[row * resolution + column])
            .collect();
        blur_line(&mut line, &|i| source[i]);
        for (row, &value) in line.iter().enumerate() {
            values[row * resolution + column] = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_blur_keeps_a_flat_field_flat() {
        let mut values = vec![0.5; 16 * 16];
        box_blur(&mut values, 16, 3);
        assert!(values.iter().all(|v| (v - 0.5).abs() < 1e-5));
    }

    #[test]
    fn a_box_blur_spreads_a_spike_without_losing_it() {
        let mut values = vec![0.0; 21 * 21];
        values[10 * 21 + 10] = 1.0;
        box_blur(&mut values, 21, 2);
        let total: f32 = values.iter().sum();
        assert!((total - 1.0).abs() < 1e-4, "blur lost mass: {total}");
        assert!((values[10 * 21 + 12] - 1.0 / 25.0).abs() < 1e-5);
        assert_eq!(values[10 * 21 + 13], 0.0);
    }
}
