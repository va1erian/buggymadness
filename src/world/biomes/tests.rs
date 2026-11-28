//! Tests for biome province generation.

use super::*;

#[test]
fn generation_is_deterministic() {
    let mut a = WorldField::empty(4242);
    generate(&mut a, 4242);
    let mut b = WorldField::empty(4242);
    generate(&mut b, 4242);
    assert_eq!(
        a.content_hash(),
        b.content_hash(),
        "two generation passes over the same seed produced different fields"
    );
}

#[test]
fn every_encoded_weight_pair_sums_to_255() {
    let mut field = WorldField::empty(7);
    generate(&mut field, 7);
    let resolution = field.biome().resolution();
    for iz in 0..resolution {
        for ix in 0..resolution {
            let (x, z) = field.biome().world_pos(ix, iz);
            let cell = biome_cell(x, z, &Provinces::new(field.scale(), 7));
            let sum = cell[1] as u16 + cell[3] as u16;
            assert_eq!(
                sum, 255,
                "weights at ({ix}, {iz}) did not sum to 255: {cell:?}"
            );
        }
    }
}

#[test]
fn a_straight_line_across_the_arena_passes_through_different_country() {
    // Acceptance check: driving a straight line across the arena should
    // pass through recognisably different provinces, not sample only a
    // small neighbourhood of the same one.
    let mut field = WorldField::empty(99);
    generate(&mut field, 99);

    let half = field.biome().half_extent();
    let mut dominant = std::collections::HashSet::new();
    let mut z = -half;
    while z <= half {
        // Read the dominant archetype directly off the nearest grid cell.
        if let Some((ix, iz)) = field.biome().index_at(0.0, z) {
            let (cx, cz) = field.biome().world_pos(ix, iz);
            let raw = biome_cell(cx, cz, &Provinces::new(field.scale(), 99));
            dominant.insert(raw[0]);
        }
        z += 30.0;
    }

    assert!(
        dominant.len() > 1,
        "a straight line across the whole arena stayed in a single province"
    );
}

#[test]
fn border_blending_is_gradual_not_a_hard_switch() {
    // Find a place where the biome grid actually blends two archetypes,
    // then check the dominant archetype's weight changes gradually across
    // it rather than jumping - the acceptance criterion for "no visible
    // seam".
    let mut field = WorldField::empty(555);
    generate(&mut field, 555);

    let half = field.biome().half_extent();
    let step = 4.0;
    let mut x = -half;
    let mut previous: Option<f32> = None;
    let mut found_a_border = false;
    while x <= half {
        let weight = field.biome().sample_archetype_weight(0, x, 0.0).unwrap();
        if let Some(prev) = previous {
            let jump = (weight - prev).abs();
            assert!(
                jump < 0.3,
                "archetype weight jumped by {jump} between adjacent {step} m samples at x={x}"
            );
            if weight > 0.05 && weight < 0.95 {
                found_a_border = true;
            }
        }
        previous = Some(weight);
        x += step;
    }

    assert!(
        found_a_border,
        "no province border with a partial weight was found along z=0 - test line unlucky, \
         widen the scan or change the seed"
    );
}
