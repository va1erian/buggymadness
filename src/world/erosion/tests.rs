//! Tests for the erosion and hydrology pass.

use super::*;

/// Not a correctness assertion - `cargo test` runs a debug build, so
/// timing it here would say nothing about the release budget - just a
/// convenient way to see the actual number while developing: `cargo test
/// --release measured_generation_time -- --ignored --nocapture`.
#[test]
#[ignore]
fn measured_generation_time() {
    let mut field = WorldField::empty(2024);
    let start = std::time::Instant::now();
    generate(&mut field, 2024);
    println!("generate(): {:?}", start.elapsed());
}

#[test]
fn generation_is_bit_for_bit_deterministic() {
    let mut a = WorldField::empty(2024);
    generate(&mut a, 2024);
    let mut b = WorldField::empty(2024);
    generate(&mut b, 2024);
    assert_eq!(
        a.content_hash(),
        b.content_hash(),
        "two runs of the same seed through generate() produced different fields"
    );
}

#[test]
fn generation_actually_changes_the_field() {
    let mut field = WorldField::empty(99);
    let baseline = field.content_hash();
    generate(&mut field, 99);
    assert_ne!(
        field.content_hash(),
        baseline,
        "generate() left the field exactly as WorldField::empty() made it"
    );
}

#[test]
fn valleys_drain_more_than_ridges() {
    // The acceptance test: drainage should coincide with terrain lows, not
    // read as noise.
    //
    // A plain "lowest cells drain most" comparison is confounded by lake
    // beds: `priority_flood_fill` flattens a closed basin to one level
    // before flow accumulation runs, and D8 (see
    // `flow_accumulate_d8`'s doc comment) finds no downhill direction out
    // of most of that flat interior - so a basin's lowest ground can carry
    // *less* individual flow than the slope feeding it, despite catching
    // all of that slope's drainage. That is a real limitation of D8 on
    // flats, not a bug worth chasing here (see the doc comment), but it
    // means the test has to look at cells the fill pass did not touch -
    // ordinary, well-drained hillside - to isolate the actual claim: on
    // *that* terrain, low ground drains more than high ground.
    let resolution = 1024;
    let spacing = 4.0;
    let half = (resolution - 1) as f32 * spacing / 2.0;
    let seed = 4242;
    let params = AnalyticParams::derive(seed, &crate::world::WorldScale::default());

    let origin = macroquad::math::Vec2::splat(-half);
    let base = build_base_heights(&params, seed, resolution, spacing, origin);
    let mut height = base.clone();
    erode_droplets(&mut height, resolution, seed);
    thermal_relax(&mut height, resolution, spacing);
    let filled = priority_flood_fill(&height, resolution);
    let (area, _) = flow_accumulate_d8(&filled, resolution);

    let mut samples = Vec::new();
    // A coarse stride keeps this fast while still covering the whole
    // arena.
    let stride = 4;
    for iz in (1..resolution - 1).step_by(stride) {
        for ix in (1..resolution - 1).step_by(stride) {
            let idx = iz * resolution + ix;
            // Skip anything the depression fill actually raised: that is
            // exactly the flat sink interior described above, not the
            // ordinary hillside this test is about.
            if filled[idx] > height[idx] + 1e-3 {
                continue;
            }
            samples.push((height[idx], area[idx]));
        }
    }
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));

    let bucket = samples.len() / 10; // lowest and highest tenth by height.
    let average_area = |slice: &[(f32, f32)]| -> f64 {
        let sum: f64 = slice.iter().map(|&(_, a)| f64::from(a)).sum();
        sum / slice.len() as f64
    };

    let area_low = average_area(&samples[..bucket]);
    let area_high = average_area(&samples[samples.len() - bucket..]);
    assert!(
        area_low > area_high,
        "the lowest tenth of well-drained sample points averaged {area_low} \
         drainage area, not more than the highest tenth's {area_high}"
    );
}

#[test]
fn thermal_relaxation_pulls_a_steep_step_towards_the_repose_cap() {
    // Unit-tests `thermal_relax` directly on a synthetic cliff, rather
    // than through the full pipeline where droplet erosion and the
    // analytic base's own slope would make "how steep is too steep"
    // ambiguous. A single 20 m step over one 4 m cell is far steeper than
    // any repose angle allows.
    let resolution = 16;
    let spacing = 4.0;
    let mut heights = vec![0.0f32; resolution * resolution];
    for iz in 0..resolution {
        for ix in 8..resolution {
            heights[iz * resolution + ix] = 20.0;
        }
    }

    let max_diff = spacing * REPOSE_ANGLE_DEGREES.to_radians().tan();
    let before = heights[7] - heights[8]; // straddles the step, one row in

    thermal_relax(&mut heights, resolution, spacing);

    let mut worst_after = 0.0f32;
    for iz in 0..resolution {
        for ix in 0..resolution - 1 {
            let diff = (heights[iz * resolution + ix] - heights[iz * resolution + ix + 1]).abs();
            worst_after = worst_after.max(diff);
        }
    }

    assert!(
        before.abs() > max_diff * 2.0,
        "the synthetic step should start out well over the repose cap"
    );
    assert!(
        worst_after < before.abs(),
        "thermal relaxation did not reduce the worst slope at all: before {before}, after {worst_after}"
    );
}
