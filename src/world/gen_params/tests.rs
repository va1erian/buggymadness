//! Tests for the generation parameters: defaults, presets, overrides and fingerprints.

use super::*;
use crate::terrain::Terrain;

#[test]
fn the_defaults_are_the_constants_they_replaced() {
    // Each was a constant in the generator that now reads it; a default
    // that moves changes every seed's world.
    let d = GenParams::DEFAULT;
    assert_eq!(d.lap_length, 3000.0);
    assert_eq!(d.crossing_chance, 0.4);
    assert_eq!(d.cave_chance, 0.25);
    assert_eq!(d.max_towns, 3);
    assert!(d.switchbacks && d.hairpin && d.corkscrew && d.jumps);
    assert_eq!((d.max_tunnels, d.max_bridges), (3, 4));
    assert_eq!((d.min_tunnel, d.tunnel_cover), (30.0, 7.5));
    assert_eq!((d.max_forks, d.dead_ends), (3, 2));
    assert_eq!(d.dirt, 1.0);
    assert_eq!(d.lap_scale(), 1.0);
    assert_eq!(d.sanitised(), d, "the defaults sit inside every range");
}

#[test]
fn the_tuning_table_defaults_are_the_default_params() {
    let mut tuning = crate::tuning::Tuning::default();
    assert_eq!(tuning.gen_params(), GenParams::DEFAULT);
    let generation = tuning
        .fields()
        .iter()
        .filter(|f| f.name.starts_with("gen_"))
        .count();
    assert_eq!(generation, KNOBS.len(), "one tuning field per knob");
    for preset in GenParams::PRESETS.map(|(_, p)| p) {
        tuning.set_gen_params(&preset);
        assert_eq!(tuning.gen_params(), preset);
    }
}

#[test]
fn default_params_keep_the_plain_world_fingerprint() {
    let spec = WorldSpec::new(WorldScale::default(), GenParams::DEFAULT);
    assert_eq!(spec.fingerprint(), WorldScale::default().fingerprint());
    let caves = WorldSpec {
        generation: GenParams::TUNNELS_AND_CAVES,
        ..spec
    };
    assert_ne!(caves.fingerprint(), spec.fingerprint());
}

#[test]
fn presets_are_distinct_and_found_by_name() {
    for (i, (name, params)) in GenParams::PRESETS.iter().enumerate() {
        assert_eq!(GenParams::preset(name), Some(*params));
        assert_eq!(params.preset_name(), Some(*name));
        assert_eq!(params.sanitised(), *params, "{name} is inside the ranges");
        for (other, _) in &GenParams::PRESETS[i + 1..] {
            assert_ne!(GenParams::preset(other), Some(*params), "{name} = {other}");
        }
    }
    assert_eq!(
        GenParams::preset("Quiet_Country"),
        Some(GenParams::QUIET_COUNTRY)
    );
    assert_eq!(GenParams::preset("nope"), None);
}

#[test]
fn overrides_change_only_the_keys_named_and_reject_typos() {
    let params = GenParams::DEFAULT
        .apply_overrides("cave=1, crossing_chance=1, hairpin=off, tunnels=5")
        .unwrap();
    assert_eq!(params.cave_chance, 1.0);
    assert_eq!(params.crossing_chance, 1.0);
    assert!(!params.hairpin);
    assert_eq!(params.max_tunnels, 5);
    assert_eq!(params.max_bridges, GenParams::DEFAULT.max_bridges);
    assert!(GenParams::DEFAULT.apply_overrides("caves=1").is_err());
    assert!(GenParams::DEFAULT.apply_overrides("cave=lots").is_err());
    assert!(GenParams::DEFAULT.apply_overrides("cave").is_err());
    // The spec it writes reads back as itself.
    let spec = GenParams::QUIET_COUNTRY.overrides();
    assert_eq!(
        GenParams::DEFAULT.apply_overrides(&spec),
        Ok(GenParams::QUIET_COUNTRY)
    );
}

#[test]
fn stepping_a_knob_away_and_back_lands_on_the_default() {
    for (i, knob) in KNOBS.iter().enumerate() {
        let start = (knob.get)(&GenParams::DEFAULT);
        let mut params = GenParams::DEFAULT;
        for steps in [1, -1] {
            let mut moved = 0;
            while (knob.get)(&params) != if steps > 0 { knob.max } else { knob.min } {
                params = params.with(i, knob.stepped((knob.get)(&params), steps, false));
                moved += 1;
                assert!(moved < 100, "{} never reaches its end", knob.key);
            }
            for _ in 0..moved {
                params = params.with(i, knob.stepped((knob.get)(&params), -steps, false));
            }
            assert_eq!((knob.get)(&params), start, "{} drifted", knob.key);
            assert_eq!(params, GenParams::DEFAULT, "{}", knob.key);
            params = GenParams::DEFAULT;
        }
    }
}

#[test]
fn a_switch_flips_and_a_number_wraps_only_when_asked() {
    let switch = KNOBS.iter().find(|k| k.key == "jumps").unwrap();
    assert_eq!(switch.stepped(1.0, 1, false), 0.0);
    assert_eq!(switch.stepped(0.0, -1, false), 1.0);
    let towns = KNOBS.iter().find(|k| k.key == "max-towns").unwrap();
    assert_eq!(towns.stepped(4.0, 1, false), 4.0);
    assert_eq!(towns.stepped(4.0, 1, true), 0.0);
    assert_eq!(towns.stepped(0.0, -1, true), 4.0);
    let cave = KNOBS.iter().find(|k| k.key == "cave-chance").unwrap();
    assert_eq!(cave.stepped(0.25, 0, false), 0.25);
    assert_eq!(cave.stepped(0.2, 1, false), 0.25);
}

#[test]
fn sanitising_clamps_and_rounds() {
    let params = GenParams {
        cave_chance: 7.0,
        lap_length: f32::NAN,
        max_forks: 1,
        dead_ends: 5,
        ..GenParams::DEFAULT
    }
    .sanitised();
    assert_eq!(params.cave_chance, 1.0);
    assert_eq!(params.lap_length, GenParams::DEFAULT.lap_length);
    assert_eq!((params.max_forks, params.dead_ends), (1, 5));
    assert_eq!(GenParams::DEFAULT.with(3, 2.6).max_towns, 3);
}

/// A world built with the default params spelled out is the world
/// `Terrain::new` builds - nothing reads a generation constant any more
/// but through the params - and params that ask for something else build
/// something else. (That the defaults build the same worlds as before the
/// params existed was checked against the old build's content hashes; a
/// pinned hash here would not survive another platform's maths library.)
#[test]
fn default_params_build_the_world_they_always_did() {
    let seed = 1;
    let default = Terrain::with_spec(
        seed,
        WorldSpec::new(WorldScale::default(), GenParams::DEFAULT),
    );
    let plain = Terrain::new(seed);
    assert_eq!(default.field().content_hash(), plain.field().content_hash());
    let caves = Terrain::with_spec(
        seed,
        WorldSpec::new(WorldScale::default(), GenParams::TUNNELS_AND_CAVES),
    );
    assert_ne!(caves.field().content_hash(), default.field().content_hash());
}

/// Every preset lays a circuit out, and a world remembers what it was
/// built with.
#[test]
fn every_preset_builds_a_circuit() {
    std::thread::scope(|scope| {
        let handles: Vec<_> = GenParams::PRESETS[1..]
            .iter()
            .map(|&(name, params)| {
                scope.spawn(move || {
                    let spec = WorldSpec::new(WorldScale::default(), params);
                    let sketch = Terrain::sketch(7, spec);
                    assert!(sketch.has_circuit(), "{name}: no circuit");
                    assert_eq!(sketch.spec(), spec, "{name}");
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("a preset's world panicked");
        }
    });
}

#[test]
fn changes_names_only_the_knobs_moved_off_the_default() {
    assert_eq!(GenParams::DEFAULT.changes(), "");
    let caves = GenParams::DEFAULT.apply_overrides("cave=1").unwrap();
    assert_eq!(caves.changes(), "cave-chance=1");
    assert_eq!(
        GenParams::DEFAULT.apply_overrides(&caves.changes()),
        Ok(caves)
    );
}
