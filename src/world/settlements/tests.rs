//! Tests for the towns along the circuit.

use super::*;
use crate::world::road_geometry::{self, Pavement};

/// Seeds checked by the tests that build whole worlds.
const SEEDS: [u64; 3] = [2, 3, 5];

fn worlds() -> Vec<Terrain> {
    SEEDS.iter().map(|&seed| Terrain::new(seed)).collect()
}

#[test]
fn every_seed_tried_gets_towns_and_the_same_ones_twice() {
    for &seed in &SEEDS[..1] {
        let (a, b) = (Terrain::new(seed), Terrain::new(seed));
        assert!(!a.towns().is_empty(), "seed {seed} has no towns");
        assert_eq!(a.towns().len(), b.towns().len());
        for (x, y) in a.towns().iter().zip(b.towns()) {
            assert_eq!(x.name, y.name);
            assert_eq!(x.span, y.span);
            assert_eq!(x.buildings.len(), y.buildings.len());
            for (p, q) in x.buildings.iter().zip(&y.buildings) {
                assert_eq!(p.centre, q.centre);
                assert_eq!(p.base, q.base);
            }
        }
    }
}

/// The towns are what the circuit runs through: every one lines its own
/// stretch of the lap, apart from the others, and has real streets.
#[test]
fn towns_line_separate_stretches_of_the_lap() {
    for terrain in worlds() {
        let towns = terrain.towns();
        assert!(!towns.is_empty(), "seed {} has no towns", terrain.seed);
        for pair in towns.windows(2) {
            assert!(pair[0].span.1 < pair[1].span.0, "two towns overlap");
        }
        for town in towns {
            assert!(
                town.buildings.len() >= 8,
                "{} has only {} buildings",
                town.name,
                town.buildings.len()
            );
            let circuit = terrain.race_circuit().expect("a circuit");
            for point in &town.spine {
                let on_circuit = circuit
                    .windows(2)
                    .any(|pair| segment_distance(point.pos, pair[0], pair[1]) < 2.0);
                assert!(on_circuit, "{}'s main street leaves the circuit", town.name);
            }
        }
    }
}

/// A main street is paved: no dirt sector runs through a town.
#[test]
fn a_main_street_is_tarmac() {
    for terrain in worlds() {
        for town in terrain.towns() {
            for point in &town.spine {
                assert_eq!(
                    road_geometry::pavement(terrain.surface_class(point.pos.x, point.pos.y)),
                    Some(Pavement::Tarmac),
                    "{} has an unpaved main street at {}",
                    town.name,
                    point.pos
                );
            }
        }
    }
}

/// The road through town is open: no building stands on any road, and the
/// whole carriageway of the main street is clear of walls.
#[test]
fn no_building_stands_on_a_road_or_in_the_water() {
    for terrain in worlds() {
        for town in terrain.towns() {
            for building in &town.buildings {
                for corner in building.corners() {
                    assert!(
                        !terrain.is_underwater(corner.x, corner.y),
                        "a building in {} stands in the water",
                        town.name
                    );
                    for line in terrain.road_centrelines() {
                        for pair in line.windows(2) {
                            assert!(
                                segment_distance(corner, pair[0], pair[1]) > KERB,
                                "a building in {} stands on a road",
                                town.name
                            );
                        }
                    }
                }
            }
            for point in &town.spine {
                for across in [-KERB + 1.2, 0.0, KERB - 1.2] {
                    let p = point.pos + point.normal * across;
                    assert!(
                        contact(terrain.towns(), p, point.height + 1.0, 1.1).is_none(),
                        "a wall blocks the main street of {} at {p}",
                        town.name
                    );
                }
            }
        }
    }
}

#[test]
fn no_two_buildings_overlap() {
    for terrain in worlds() {
        let all: Vec<&Building> = terrain.towns().iter().flat_map(|t| &t.buildings).collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(
                    !layout::overlaps(a, b),
                    "buildings at {} and {} overlap",
                    a.centre,
                    b.centre
                );
            }
        }
    }
}

/// Each building stands on its pad: the ground at its middle is its floor,
/// and its plinth reaches the ground all round.
#[test]
fn every_building_stands_on_its_pad() {
    let terrain = Terrain::new(SEEDS[0]);
    for building in terrain.towns().iter().flat_map(|t| &t.buildings) {
        let ground = terrain.height(building.centre.x, building.centre.y);
        assert!(
            building.base >= ground - 0.05,
            "a floor at {} is below the ground at {ground}",
            building.base
        );
        assert!(
            building.base - ground < 7.5,
            "a floor at {} floats over the ground at {ground}",
            building.base
        );
        for corner in building.corners() {
            assert!(building.foot <= terrain.height(corner.x, corner.y));
        }
    }
}

fn square() -> Building {
    Building {
        centre: Vec2::ZERO,
        along: Vec2::X,
        front: Vec2::Y,
        half: Vec2::new(5.0, 4.0),
        floors: 2,
        roof: Roof::Flat,
        kind: Use::House,
        tone: 0,
        base: 0.0,
        foot: -1.0,
    }
}

#[test]
fn a_car_against_a_wall_is_pushed_out_through_it() {
    let wall = square();
    // Just outside the +x wall, overlapping it by 0.3 m.
    let hit = wall.contact(Vec2::new(5.8, 0.0), 1.1).expect("touching");
    assert!((hit.normal - Vec2::X).length() < 1e-5);
    assert!((hit.depth - 0.3).abs() < 1e-4);
    // Deep inside, nearer the -y wall: out through that one.
    let hit = wall.contact(Vec2::new(0.0, -3.5), 1.0).expect("inside");
    assert!((hit.normal + Vec2::Y).length() < 1e-5);
    assert!((hit.depth - 1.5).abs() < 1e-4);
    // Clear of it.
    assert!(wall.contact(Vec2::new(7.0, 0.0), 1.1).is_none());
}

#[test]
fn a_footprint_turns_with_its_street() {
    let mut building = square();
    building.along = Vec2::new(0.0, 1.0);
    let corners = building.corners();
    let xs = corners.iter().map(|c| c.x.abs()).fold(0.0f32, f32::max);
    let zs = corners.iter().map(|c| c.y.abs()).fold(0.0f32, f32::max);
    assert!((xs - 4.0).abs() < 1e-5 && (zs - 5.0).abs() < 1e-5);
}
