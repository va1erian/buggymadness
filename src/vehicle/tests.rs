//! Tests for the buggy simulation.

use super::*;
use macroquad::math::Vec2;

/// Simulates `seconds` of real time at the fixed physics rate.
fn run(vehicle: &mut Vehicle, terrain: &Terrain, controls: Controls, seconds: f32) {
    let tuning = Tuning::default();
    for _ in 0..(seconds / PHYSICS_DT) as u32 {
        vehicle.step(terrain, &tuning, controls, PHYSICS_DT);
    }
}

/// Finds flat, dry ground, so the handling tests are not secretly testing
/// what happens on a cliff.
fn flat_ground(terrain: &Terrain) -> (f32, f32) {
    for step in 0..600 {
        let angle = step as f32 * 2.4;
        let radius = step as f32 * 2.0;
        let (x, z) = (angle.sin() * radius, angle.cos() * radius);
        // Steepness is 1 - normal.y, so it is far more sensitive than it
        // looks: 0.04 is already a 16 degree slope, which a buggy in neutral
        // will happily roll down. This is about 5 degrees.
        if terrain.height(x, z) > WATER_LEVEL + 6.0 && terrain.steepness(x, z) < 0.004 {
            return (x, z);
        }
    }
    panic!("no flat ground on this seed");
}

/// Finds somewhere on `terrain` with at least `depth` metres of water over
/// it, so the water tests operate on real generated geometry rather than a
/// contrived heightfield.
fn deep_water(terrain: &Terrain, depth: f32) -> (f32, f32) {
    for step in 0..400 {
        // Walk outwards on a coarse spiral; every seed has lakes somewhere.
        let angle = step as f32 * 2.4;
        let radius = step as f32 * 3.0;
        let (x, z) = (angle.sin() * radius, angle.cos() * radius);
        if terrain.height(x, z) < WATER_LEVEL - depth {
            return (x, z);
        }
    }
    panic!("no water deep enough on this seed");
}

#[test]
fn a_submerged_buggy_floats_back_up() {
    let terrain = Terrain::new(1337);
    let (x, z) = deep_water(&terrain, 6.0);

    let bed = terrain.height(x, z);
    let mut vehicle = Vehicle::new(Vec3::new(x, WATER_LEVEL - 4.0, z), 0.0);
    // Stops short of the drowning grace, so this measures buoyancy alone.
    run(
        &mut vehicle,
        &terrain,
        Controls::default(),
        DROWNING_GRACE - 1.0,
    );

    assert!(
        vehicle.pos.y > bed + 2.0,
        "buggy sank to the bed: y = {} against a bed at {bed}",
        vehicle.pos.y
    );
    assert!(
        vehicle.pos.y > WATER_LEVEL - 2.0,
        "buggy is not floating at the surface: y = {} against a water level of {WATER_LEVEL}",
        vehicle.pos.y
    );
}

#[test]
fn a_drowning_buggy_is_recovered_onto_dry_land() {
    let terrain = Terrain::new(1337);
    let (x, z) = deep_water(&terrain, 6.0);

    let mut vehicle = Vehicle::new(Vec3::new(x, WATER_LEVEL - 4.0, z), 0.0);
    run(
        &mut vehicle,
        &terrain,
        Controls::default(),
        DROWNING_GRACE + 2.0,
    );

    let ground = terrain.height(vehicle.pos.x, vehicle.pos.z);
    assert!(
        ground > WATER_LEVEL,
        "recovery left the buggy in water: ground {ground} against a water level of {WATER_LEVEL}"
    );
}

/// Runs with a modified tuning, so the plumbing itself is under test.
fn run_with(
    vehicle: &mut Vehicle,
    terrain: &Terrain,
    tuning: &Tuning,
    controls: Controls,
    seconds: f32,
) {
    for _ in 0..(seconds / PHYSICS_DT) as u32 {
        vehicle.step(terrain, tuning, controls, PHYSICS_DT);
    }
}

#[test]
fn tuning_changes_reach_the_simulation() {
    let terrain = Terrain::new(1337);
    let (x, z) = flat_ground(&terrain);
    let start = Vec3::new(x, terrain.height(x, z) + 1.0, z);
    let throttle = Controls {
        throttle: 1.0,
        ..Default::default()
    };

    let drive_for = |engine_force: f32| {
        let tuning = Tuning {
            engine_force,
            ..Default::default()
        };
        let mut vehicle = Vehicle::new(start, 0.0);
        run_with(&mut vehicle, &terrain, &tuning, Controls::default(), 1.5);
        run_with(&mut vehicle, &terrain, &tuning, throttle, 2.5);
        vehicle.forward_speed()
    };

    // A quarter of the drive force must not get anywhere near as far. This
    // exists because a tuning panel that silently edits a value nothing
    // reads looks exactly like a physics problem.
    let (weak, strong) = (drive_for(4_000.0), drive_for(16_000.0));
    assert!(
        strong > weak * 1.5,
        "engine force had little effect: {weak} m/s at 4 kN against {strong} m/s at 16 kN"
    );
}

#[test]
fn the_buggy_holds_a_line_under_power() {
    let terrain = Terrain::new(1337);
    let (x, z) = flat_ground(&terrain);

    let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.0, z), 0.0);
    run(
        &mut vehicle,
        &terrain,
        Controls {
            throttle: 1.0,
            ..Default::default()
        },
        3.0,
    );

    // Turn while still on the throttle - the case that used to spin it.
    let cornering = Controls {
        throttle: 1.0,
        steer: 0.7,
        ..Default::default()
    };
    run(&mut vehicle, &terrain, cornering, 2.0);

    // Sideslip: the angle between where the nose points and where the car is
    // actually going. A car with grip corners with a few degrees of it; a
    // car whose drive has eaten the whole friction circle is travelling
    // sideways and this is near a right angle.
    let heading = Vec2::new(vehicle.forward().x, vehicle.forward().z).normalize_or_zero();
    let travel = Vec2::new(vehicle.vel.x, vehicle.vel.z);
    assert!(
        travel.length() > 4.0,
        "buggy barely moved: {} m/s",
        travel.length()
    );

    let sideslip = heading.perp_dot(travel.normalize()).abs().asin();
    assert!(
        sideslip < 0.5,
        "buggy is sliding sideways at {:.0} degrees of sideslip",
        sideslip.to_degrees()
    );
}

#[test]
fn the_buggy_slides_before_it_tips() {
    let terrain = Terrain::new(1337);
    let (x, z) = flat_ground(&terrain);
    let tuning = Tuning::default();

    let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.5, z), 0.0);
    run(&mut vehicle, &terrain, Controls::default(), 4.0);
    assert_eq!(vehicle.grounded_wheels(), 4, "buggy did not settle");

    // The static rollover threshold, in g: half the track width over the
    // height of the centre of mass above the contact patch. Below the
    // tyre's mu the buggy reaches the tipping point before it reaches the
    // sliding point, so every hard corner ends on its roof instead of in a
    // slide. This is a geometric property of the car and worth pinning
    // down, because it is invisible until someone drives it - the fleet
    // benchmark went from a crash every 8 seconds to one every 40 on the
    // strength of getting it the right way round.
    let half_track = vehicle.wheels[0].spec.mount.x.abs();
    let contact = vehicle
        .wheels
        .iter()
        .map(|w| w.contact_point.y)
        .sum::<f32>()
        / 4.0;
    let centre_of_mass_height = vehicle.pos.y - contact;
    let threshold = half_track / centre_of_mass_height;

    assert!(
        threshold > tuning.tyre_grip * 1.1,
        "rollover threshold is {threshold:.2} g against a grip limit of {:.2}:              the buggy tips before it slides",
        tuning.tyre_grip
    );
}

#[test]
fn a_bump_does_not_turn_steering_into_a_roll() {
    let terrain = Terrain::new(1337);
    let (x, z) = flat_ground(&terrain);

    let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.0, z), 0.0);
    run(&mut vehicle, &terrain, Controls::default(), 1.5);

    // Hop the buggy the way a crest does, and hold full steering lock
    // through it. Airborne, that axis is roll - but only once the car has
    // been off the ground long enough to mean it.
    vehicle.vel.y = 4.0;
    let steering = Controls {
        throttle: 1.0,
        steer: 1.0,
        ..Default::default()
    };
    run(&mut vehicle, &terrain, steering, 0.30);

    assert!(
        vehicle.up().y > 0.9,
        "a brief hop rolled the buggy to up.y = {:.2}",
        vehicle.up().y
    );
}

#[test]
fn a_drowned_buggy_is_returned_well_clear_of_the_water() {
    let terrain = Terrain::new(1337);
    let (x, z) = flat_ground(&terrain);

    // Drive on dry land first, so there is a safe spot to go back to.
    let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.0, z), 0.0);
    run(
        &mut vehicle,
        &terrain,
        Controls {
            throttle: 1.0,
            ..Default::default()
        },
        3.0,
    );

    // Then drop it in a lake and let it drown.
    let (wx, wz) = deep_water(&terrain, 6.0);
    vehicle.pos = Vec3::new(wx, WATER_LEVEL - 4.0, wz);
    vehicle.vel = Vec3::ZERO;
    run(
        &mut vehicle,
        &terrain,
        Controls::default(),
        DROWNING_GRACE + 2.0,
    );

    // Not merely dry: far enough above the water line that it does not just
    // slide back in.
    let ground = terrain.height(vehicle.pos.x, vehicle.pos.z);
    assert!(
        ground > WATER_LEVEL + SAFE_GROUND_CLEARANCE - 1.0,
        "recovered onto the water's edge: ground {ground} against a water level of {WATER_LEVEL}"
    );
}

#[test]
fn a_buggy_on_its_roof_rights_itself() {
    let terrain = Terrain::new(1337);
    let (x, z) = flat_ground(&terrain);
    let ground = terrain.height(x, z);

    let mut vehicle = Vehicle::new(Vec3::new(x, ground + 1.0, z), 0.0);
    // Flip it over and let it settle.
    vehicle.rot = Quat::from_rotation_z(std::f32::consts::PI);
    let _ = ground;
    run(&mut vehicle, &terrain, Controls::default(), 6.0);

    assert!(
        vehicle.up().y > 0.5,
        "buggy is still upside down: up = {:?}",
        vehicle.up()
    );
}

#[test]
fn the_buggy_settles_on_its_suspension_rather_than_its_floor() {
    let terrain = Terrain::new(1337);
    let (x, z) = flat_ground(&terrain);

    let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 2.0, z), 0.0);
    run(&mut vehicle, &terrain, Controls::default(), 6.0);

    assert_eq!(
        vehicle.grounded_wheels(),
        4,
        "buggy is resting on only {} wheels",
        vehicle.grounded_wheels()
    );
    assert!(
        vehicle.speed() < 0.2,
        "buggy is creeping at {} m/s",
        vehicle.speed()
    );

    // The floor of the chassis must still clear the ground, or the buggy
    // beaches itself on crests with no wheel able to find traction.
    let floor = vehicle.pos.y + CHASSIS_CENTRE.y - CHASSIS_HALF.y;
    assert!(
        floor - terrain.height(vehicle.pos.x, vehicle.pos.z) > 0.15,
        "no ground clearance: floor sits {} above the ground",
        floor - terrain.height(vehicle.pos.x, vehicle.pos.z)
    );
}

#[test]
fn throttle_accelerates_the_buggy_forwards() {
    let terrain = Terrain::new(1337);
    let (x, z) = flat_ground(&terrain);

    let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.0, z), 0.0);
    run(&mut vehicle, &terrain, Controls::default(), 2.0);

    let controls = Controls {
        throttle: 1.0,
        ..Default::default()
    };
    run(&mut vehicle, &terrain, controls, 3.0);

    assert!(
        vehicle.forward_speed() > 8.0,
        "throttle produced only {} m/s",
        vehicle.forward_speed()
    );
}

#[test]
fn steering_right_yaws_the_buggy_to_the_right() {
    let terrain = Terrain::new(1337);
    let (x, z) = flat_ground(&terrain);

    let mut vehicle = Vehicle::new(Vec3::new(x, terrain.height(x, z) + 1.0, z), 0.0);
    run(
        &mut vehicle,
        &terrain,
        Controls {
            throttle: 1.0,
            ..Default::default()
        },
        2.5,
    );

    let controls = Controls {
        throttle: 0.6,
        steer: 1.0,
        ..Default::default()
    };
    run(&mut vehicle, &terrain, controls, 0.8);

    // Measured as a yaw rate rather than a heading change: given long enough
    // at full lock the car spins, and a heading comparison then reports
    // whichever way it happens to be pointing. Right is a negative rotation
    // about +Y, since the nose is -Z.
    assert!(
        vehicle.ang_vel.y < -0.05,
        "steering right produced a yaw rate of {} rad/s, expected negative",
        vehicle.ang_vel.y
    );
}

/// #33's own framing, checked directly against the lookup table rather
/// than through a full simulated lap: a road surface should grip
/// better than ordinary ground, and wetland - the one archetype this
/// hook singles out as distinctly worse - should grip noticeably less,
/// so the drop felt driving off a road's shoulder into marsh is a real
/// step down, not lost in the same-as-everywhere-else baseline.
#[test]
fn road_surfaces_grip_better_than_baseline_and_wetland_grips_worse() {
    let baseline = grip_scale_for_surface(0);
    assert_eq!(baseline, 1.0);

    for road_class in [
        road_geometry::ROAD_FLAT,
        road_geometry::ROAD_CUT,
        road_geometry::ROAD_FILL,
        road_geometry::ROAD_BRIDGE,
    ] {
        assert!(
            grip_scale_for_surface(road_class) > baseline,
            "surface class {road_class} (a road) should grip better than baseline"
        );
    }

    assert!(
        grip_scale_for_surface(WETLAND_SURFACE_CLASS) < baseline,
        "wetland should grip worse than baseline"
    );
}

/// The other half of "a lap along the network is measurably faster":
/// a road corridor should also drag less than open ground, not just
/// grip better - wetland the reverse, for the same reason it grips
/// worse.
#[test]
fn road_surfaces_drag_less_than_baseline_and_wetland_drags_more() {
    let baseline = rolling_resistance_scale_for_surface(0);
    assert_eq!(baseline, 1.0);

    for road_class in [
        road_geometry::ROAD_FLAT,
        road_geometry::ROAD_CUT,
        road_geometry::ROAD_FILL,
        road_geometry::ROAD_BRIDGE,
    ] {
        assert!(
            rolling_resistance_scale_for_surface(road_class) < baseline,
            "surface class {road_class} (a road) should drag less than baseline"
        );
    }

    assert!(
        rolling_resistance_scale_for_surface(WETLAND_SURFACE_CLASS) > baseline,
        "wetland should drag more than baseline"
    );
}

/// A wheel's `surface` field should follow it from a real
/// `apply_suspension` call, not just from `grip_scale_for_surface`'s
/// own table - this is what actually wires the physics up to
/// `Terrain::surface_class` in the first place.
#[test]
fn a_wheel_on_the_ground_picks_up_the_terrain_surface_class_under_it() {
    let terrain = Terrain::new(7);
    let (x, z) = flat_ground(&terrain);
    let mut vehicle = Vehicle::new(
        Vec3::new(x, terrain.height(x, z) + 3.0, z),
        std::f32::consts::PI,
    );
    run(&mut vehicle, &terrain, Controls::default(), 1.0);

    assert!(
        vehicle.wheels.iter().any(|w| w.grounded),
        "the buggy should have settled onto the ground within 1 s"
    );
    for wheel in vehicle.wheels.iter().filter(|w| w.grounded) {
        assert_eq!(
            wheel.surface,
            terrain.surface_class(wheel.contact_point.x, wheel.contact_point.z),
            "a grounded wheel's cached surface class should match a fresh lookup at its own contact point"
        );
    }
}
