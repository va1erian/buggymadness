//! Tests for the tunnels, bridges, forks and closed streets along the circuit.

use super::*;
use crate::world::road_geometry::SHOULDER;

/// Seed 3 has tunnels, bridges (one over water) and forks.
fn seed_3() -> Terrain {
    Terrain::new(3)
}

/// A straight run of cross-sections along `x`, `step` metres apart, each at
/// the height `height` gives it.
fn straight(count: usize, step: f32, height: impl Fn(usize) -> f32) -> Vec<CrossSection> {
    (0..count)
        .map(|i| CrossSection {
            pos: Vec2::new(i as f32 * step, 0.0),
            height: height(i),
            normal: Vec2::new(0.0, 1.0),
            extent: HALF_WIDTH + SHOULDER + NARROW_MARGIN,
        })
        .collect()
}

#[test]
fn runs_join_short_gaps_and_drop_short_runs() {
    let along: Vec<f32> = (0..100).map(|i| i as f32 * 2.0).collect();
    // Qualifying: 10..=30, a 6 m gap, 34..=50, then a lone 80..=84.
    let qualifies =
        |i: usize| (10..=30).contains(&i) || (34..=50).contains(&i) || (80..=84).contains(&i);
    let runs = plan::runs(&along, qualifies, |_| true, 20.0);
    assert_eq!(runs, vec![(10, 50)]);
    // A gap that does not nearly qualify is not bridged over.
    let runs = plan::runs(&along, qualifies, |i| !(31..=33).contains(&i), 20.0);
    assert_eq!(runs, vec![(10, 30), (34, 50)]);
}

#[test]
fn a_tunnel_darkens_the_road_from_just_inside_its_portals() {
    let sections = straight(60, 2.0, |_| 0.0);
    let structures = Structures {
        list: vec![Structure::new(Kind::Tunnel, &sections, 10, 50)],
        ..Default::default()
    };
    assert_eq!(structures.tunnel_shade(5.0), 0.0, "open road before it");
    assert!(structures.tunnel_shade(22.0) > 0.0, "the mouth is in shade");
    assert_eq!(structures.tunnel_shade(60.0), 1.0, "deep inside");
    assert_eq!(structures.tunnel_shade(110.0), 0.0, "open road after it");
    let inside = structures.inside_tunnel(Vec2::new(60.0, 8.9), 1.0);
    let (crown, pulled) = inside.expect("a point in the bore is inside it");
    assert_eq!(crown, TUNNEL_CLEAR);
    assert!((pulled.y - (HALF_WIDTH - 1.0)).abs() < 1e-3, "{pulled:?}");
    assert!(structures.inside_tunnel(Vec2::new(5.0, 0.0), 1.0).is_none());
    // The eye: deep in the bore, at the mouth, in the open, over the hill.
    assert_eq!(structures.tunnel_cover(Vec3::new(60.0, 2.0, 0.0)), 1.0);
    assert!(structures.tunnel_cover(Vec3::new(22.0, 2.0, 0.0)) < 1.0);
    assert_eq!(structures.tunnel_cover(Vec3::new(5.0, 2.0, 0.0)), 0.0);
    assert_eq!(structures.tunnel_cover(Vec3::new(60.0, 30.0, 0.0)), 0.0);
}

#[test]
fn structures_keep_clear_of_the_start_and_the_towns() {
    let terrain = seed_3();
    let structures = terrain.structures();
    assert!(structures.tunnels().count() > 0, "seed 3 has a tunnel");
    assert!(structures.bridges().count() > 0, "seed 3 has a bridge");
    for structure in &structures.list {
        assert!(structure.start > 150.0, "{structure:?} is on the grid");
        for section in &structure.sections {
            assert!(
                !terrain.in_town(section.pos, 0.0),
                "a {:?} runs through a town",
                structure.kind
            );
        }
    }
}

/// What the buggy drives on is the deck and the bore's floor - the stamp is
/// held to the carriageway - while the ground either side is as nature left
/// it: the valley well below a bridge, the hill well over a tunnel.
#[test]
fn bridges_and_tunnels_are_driven_on_their_own_surface() {
    let terrain = seed_3();
    // A jump has no surface of its own over its gap: see `river_tests`.
    for structure in terrain.structures().list.iter().filter(|s| !s.is_jump()) {
        let mid = &structure.sections[structure.sections.len() / 2];
        let road = terrain.height(mid.pos.x, mid.pos.y);
        assert!(
            (road - mid.height).abs() < 0.05,
            "{:?}: the road is at {road:.2}, the section at {:.2}",
            structure.kind,
            mid.height
        );
        // Beside a rock bore, past the floor stamped across its chambers.
        let reach = structure.cave.as_ref().map_or(0.0, |c| c.widest() + 2.0);
        let beside = mid.pos + mid.normal * (mid.extent + 1.0).max(reach);
        let ground = terrain.height(beside.x, beside.y);
        let natural = terrain.natural_height(beside.x, beside.y);
        assert!(
            (ground - natural).abs() < 0.01,
            "{:?}: the ground beside is stamped",
            structure.kind
        );
        let natural = terrain.natural_height(mid.pos.x, mid.pos.y);
        match structure.kind {
            Kind::Tunnel => assert!(natural > mid.height + TUNNEL_CLEAR, "a shallow tunnel"),
            Kind::Bridge { over_water: false } => {
                assert!(natural < mid.height - DECK_DEPTH, "a bridge on the ground")
            }
            Kind::Bridge { over_water: true } | Kind::Jump | Kind::Overpass | Kind::Underpass => {}
        }
    }
}

#[test]
fn forks_leave_the_circuit_and_are_closed_clear_of_it() {
    let terrain = seed_3();
    let forks = &terrain.structures().forks;
    assert!(!forks.is_empty(), "seed 3 has forks");
    let circuit = terrain.race_circuit().expect("seed 3 has a circuit");
    let clearance = |p: Vec2| {
        circuit
            .iter()
            .map(|c| c.distance(p))
            .fold(f32::INFINITY, f32::min)
    };
    for fork in forks {
        assert!(
            clearance(fork.sections[0].pos) < 3.0,
            "a side road starts off the circuit"
        );
        let c = fork.closure();
        for side in [-1.0f32, 1.0] {
            let corner = c.pos + c.normal * (side * HALF_WIDTH);
            assert!(
                clearance(corner) > HALF_WIDTH + SHOULDER,
                "a barrier stands on the circuit"
            );
        }
        // The barrier is solid right across, verges and all.
        for k in -4..=4 {
            let p = c.pos + c.normal * (k as f32 / 4.0 * c.extent);
            assert!(
                terrain
                    .structures()
                    .walls
                    .contact(p, terrain.height(p.x, p.y) + 0.5, 0.5)
                    .is_some(),
                "a gap in the barrier at {k}/4 of the way across"
            );
        }
        assert!(!fork.cones.is_empty(), "no cones across the mouth");
    }
}

/// Every end of a town side street that opens onto the lap is closed a little
/// way in, clear of the lap, by a barrier solid across its carriageway and
/// facing back along the street.
#[test]
fn town_streets_are_closed_where_they_meet_the_lap() {
    for seed in [4, 5, 7] {
        let terrain = Terrain::new(seed);
        let structures = terrain.structures();
        let closed = &structures.closed_streets;
        let circuit = terrain.race_circuit().expect("a circuit");
        let clearance = |p: Vec2| {
            circuit
                .iter()
                .map(|c| c.distance(p))
                .fold(f32::INFINITY, f32::min)
        };
        // Each street end on the lap (within a corner's offset of it).
        let mouths: usize = terrain
            .towns()
            .iter()
            .flat_map(|town| &town.streets)
            .map(|street| {
                [street[0].pos, street[street.len() - 1].pos]
                    .iter()
                    .filter(|&&p| clearance(p) < HALF_WIDTH + 8.0)
                    .count()
            })
            .sum();
        assert!(mouths > 0, "seed {seed}: no street opens onto the lap");
        assert_eq!(closed.len(), mouths, "seed {seed}: a street left open");
        for street in closed {
            assert!(!street.joins);
            assert!(street.closure >= 1, "seed {seed}: a barrier facing nowhere");
            assert!(street.closure + 2 < street.sections.len());
            let c = street.closure();
            for side in [-1.0f32, 1.0] {
                let corner = c.pos + c.normal * (side * HALF_WIDTH);
                assert!(
                    clearance(corner) > HALF_WIDTH + SHOULDER,
                    "seed {seed}: a street's barrier stands on the circuit"
                );
            }
            for k in -4..=4 {
                let p = c.pos + c.normal * (k as f32 / 4.0 * HALF_WIDTH);
                assert!(
                    structures
                        .walls
                        .contact(p, terrain.height(p.x, p.y) + 0.5, 0.5)
                        .is_some(),
                    "seed {seed}: a gap in a street's barrier at {k}/4 of the way across"
                );
            }
        }
    }
}

/// No wall stands where the field drives: a car's hull anywhere across the
/// carriageway, all the way round the lap, touches none - the parapets run
/// on along the approaches' own bends, not straight off the ends. Seeds 1,
/// 3 and 4 all have bridges whose approaches bend.
#[test]
fn no_wall_stands_on_the_carriageway() {
    for seed in [1, 3, 4] {
        let terrain = Terrain::new(seed);
        let walls = &terrain.structures().walls;
        let circuit = terrain.race_circuit().expect("a circuit");
        let n = circuit.len() - 1;
        for i in 0..n {
            let (prev, next) = (circuit[(i + n - 1) % n], circuit[(i + 1) % n]);
            let normal = (next - prev).normalize().perp();
            for k in -7..=7 {
                let p = circuit[i] + normal * (k as f32 * 1.1);
                let y = terrain.height(p.x, p.y) + 0.8;
                assert!(
                    walls.contact(p, y, 1.05).is_none(),
                    "seed {seed}: a wall {:.1} m across the road at {p:?}",
                    k as f32 * 1.1
                );
            }
        }
    }
}

/// Over a tunnel a body on the hill stands on the hill and one in the bore
/// on its floor; under a bridge a body on the deck stands on the deck and one
/// down in the valley on the valley floor.
#[test]
fn a_structure_has_a_ground_at_each_level() {
    let terrain = seed_3();
    for structure in &terrain.structures().list {
        let mid = &structure.sections[structure.sections.len() / 2];
        let (x, z) = (mid.pos.x, mid.pos.y);
        let natural = terrain.natural_height(x, z);
        let road = mid.height;
        let on_road = terrain.ground(x, z, road + 0.5);
        assert!(
            (on_road - road).abs() < 0.05,
            "{:?}: {on_road} on the road",
            structure.kind
        );
        if structure.is_tunnel() || natural < road - 3.0 {
            let on_ground = terrain.ground(x, z, natural + 0.5);
            assert!(
                (on_ground - natural).abs() < 1e-3,
                "{:?}: {on_ground} over the natural ground at {natural}",
                structure.kind
            );
        }
    }
}
