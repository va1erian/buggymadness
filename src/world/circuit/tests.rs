//! Tests for the race circuit generator.

use super::*;

/// The steepest the stamped circuit climbs over any 8 m of centreline away
/// from its set pieces, which may be steeper (see `features`' own tests),
/// and from its jumps, whose kicker and landing are meant to be.
fn steepest(terrain: &Terrain) -> (f32, Vec2) {
    let route = Route::new(terrain.race_circuit().unwrap().to_vec(), true).unwrap();
    let ramps: Vec<Vec2> = terrain
        .structures()
        .list
        .iter()
        .filter(|s| s.is_jump())
        .flat_map(|s| s.sections_ends().map(|end| end.pos))
        .collect();
    let mut worst = (0.0f32, Vec2::ZERO);
    let mut s = 0.0;
    while s < route.length() {
        let ((a, da), (b, db)) = (route.at(s), route.at(s + 8.0));
        if terrain.in_feature(a, 45.0) || ramps.iter().any(|r| r.distance(a) < 40.0) {
            s += 2.0;
            continue;
        }
        // Where a figure eight passes under itself, the road is the one
        // under the deck.
        let rise = terrain.road_height(b, db) - terrain.road_height(a, da);
        let grade = rise.abs() / a.distance(b).max(1e-3);
        if grade > worst.0 {
            worst = (grade, a);
        }
        s += 2.0;
    }
    worst
}

/// The circuit is generated on every seed, tours several biome
/// provinces, and never climbs steeper than its design grade - read back
/// from the stamped terrain, which is what the buggy actually drives on.
///
/// Provinces are kilometres across at the default world scale
/// (`world::WorldScale::GRAND`), so a three-kilometre lap can no longer
/// be relied on to cross three different *kinds* of country: it must cross
/// at least two, through at least three provinces.
#[test]
fn every_circuit_is_a_gentle_multi_biome_loop() {
    for seed in [1u64, 37, 1000] {
        let terrain = Terrain::new(seed);
        let circuit = terrain.race_circuit().expect("every seed has a circuit");
        let (biomes, provinces) = biome_tour(&terrain, circuit, 120.0);
        assert!(
            biomes >= 2 && provinces >= 3,
            "seed {seed}: the circuit only visits {biomes} biomes in {provinces} provinces"
        );
        let (grade, at) = steepest(&terrain);
        assert!(
            grade <= super::super::road_geometry::CIRCUIT_MAX_GRADE + 0.005,
            "seed {seed}: the circuit climbs {:.1}% at {at}",
            grade * 100.0
        );
    }
}

/// Diagnostic: biome counts and lengths over many seeds.
#[test]
#[ignore]
fn print_circuit_stats() {
    for seed in 0..24u64 {
        let terrain = Terrain::new(seed);
        let circuit = terrain.race_circuit().unwrap();
        let route = Route::new(circuit.to_vec(), true).unwrap();
        let (biomes, changes) = biome_tour(&terrain, circuit, 120.0);
        println!(
            "seed {seed:>3}: {:>5.0} m  {biomes} biomes, {changes} provinces  closest approach {:.0} m",
            route.length(),
            route.closest_approach()
        );
    }
}
