//! Tests for sketching a world and finishing the sketch.

use super::*;

/// Seeds the sketch tests build. Seed 16 lays out a figure eight, crossing
/// itself on an overpass.
const SEEDS: [u64; 4] = [1, 7, 1000, 16];

/// What a sketch says about its track is exactly what the finished world
/// builds: the same lap, the same structures in the same places, the same
/// towns and set pieces - and finishing a sketch builds the same world as
/// generating it in one go.
#[test]
fn a_sketch_describes_the_finished_track_exactly() {
    // Seed 10 has a cave, whose tunnel the sketch plans before its massif
    // is bored.
    for seed in SEEDS.into_iter().chain([10]) {
        let sketch = Terrain::sketch(seed, WorldScale::active());
        assert!(sketch.has_circuit(), "seed {seed}: no circuit");
        let lap = sketch.lap().to_vec();
        let length = sketch.length();
        let structures = sketch.structures();
        let towns = sketch.towns();
        let pieces = sketch.set_pieces();
        let terrain = sketch.finish();

        assert_eq!(terrain.race_circuit(), Some(&lap[..]), "seed {seed}: lap");
        let built: Vec<_> = terrain
            .structures()
            .list
            .iter()
            .map(|s| (s.kind, s.start, s.end))
            .collect();
        let planned: Vec<_> = structures
            .iter()
            .map(|s| (s.kind, s.start, s.end))
            .collect();
        assert_eq!(built, planned, "seed {seed}: structures");
        let built_towns: Vec<_> = terrain.towns().iter().map(|t| t.kind).collect();
        assert_eq!(built_towns, towns, "seed {seed}: towns");
        let built_pieces: Vec<_> = terrain.circuit_features().iter().map(|f| f.kind).collect();
        assert_eq!(built_pieces, pieces, "seed {seed}: set pieces");
        if seed == 10 {
            use crate::world::circuit::features::Kind;
            assert!(pieces.contains(&Kind::Cave), "seed 10 lost its cave");
            assert!(
                terrain.structures().tunnels().any(|t| t.cave.is_some()),
                "seed 10's cave is not bored"
            );
        }
        let route = crate::route::Route::new(lap.clone(), true).unwrap();
        assert!(
            (route.length() - length).abs() < length * 0.01,
            "seed {seed}: the lap is {} m, the sketch said {length} m",
            route.length()
        );

        let whole = Terrain::new(seed);
        assert_eq!(
            terrain.field().content_hash(),
            whole.field().content_hash(),
            "seed {seed}: finishing a sketch built a different world"
        );
    }
}

/// Sketches built at once on threads of their own come out the same as one
/// built alone: nothing in generation is shared between them.
#[test]
fn sketches_built_at_once_match_one_built_alone() {
    let fingerprint = |sketch: &Sketch| {
        (
            sketch.terrain.field().content_hash(),
            sketch.lap().to_vec(),
            sketch.structures(),
        )
    };
    let alone: Vec<_> = SEEDS
        .iter()
        .map(|&seed| fingerprint(&Terrain::sketch(seed, WorldScale::active())))
        .collect();
    let at_once: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = SEEDS
            .iter()
            .map(|&seed| scope.spawn(move || Terrain::sketch(seed, WorldScale::active())))
            .collect();
        handles
            .into_iter()
            .map(|h| fingerprint(&h.join().expect("sketch thread panicked")))
            .collect()
    });
    assert!(alone == at_once, "a sketch built alongside others differs");
}

/// A sketch's field covers its lap, set pieces and towns included, well
/// clear of the fade at its edge. Seeds 55, 72 and 93 once spliced a set
/// piece into the fade.
#[test]
fn the_baked_area_holds_the_lap() {
    for seed in SEEDS.into_iter().chain([55, 72, 93]) {
        let sketch = Terrain::sketch(seed, WorldScale::active());
        let (lo, hi) = sketch.bounds();
        assert!(
            hi.x - lo.x < 3_000.0,
            "seed {seed}: baked {} m across",
            hi.x - lo.x
        );
        for &p in sketch.lap() {
            assert!(
                sketch.terrain.field().inside(p, crate::world::EDGE_FADE),
                "seed {seed}: the lap runs into the field's fade at {p}"
            );
        }
    }
}
