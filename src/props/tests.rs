//! Tests for the props.
//!
//! That they fall, fly and come to rest believably on real generated
//! ground, and that a struck one leaves its square.

use super::*;
use crate::config::{PHYSICS_DT, WATER_LEVEL};
use crate::terrain::Terrain;
use crate::tuning::Tuning;
use crate::vehicle::{heading_towards, Controls, Vehicle};

/// Flat, dry ground on `terrain`, so a test is not of a cliff.
fn flat_ground(terrain: &Terrain) -> Vec2 {
    for step in 0..600 {
        let angle = step as f32 * 2.4;
        let radius = step as f32 * 2.0;
        let p = Vec2::new(angle.sin() * radius, angle.cos() * radius);
        let open = terrain.towns().is_empty() || !terrain.in_town(p, 30.0);
        if terrain.height(p.x, p.y) > WATER_LEVEL + 6.0
            && terrain.steepness(p.x, p.y) < 0.004
            && open
        {
            return p;
        }
    }
    panic!("no flat ground on this seed");
}

fn ground(terrain: &Terrain, p: Vec2) -> Vec3 {
    Vec3::new(p.x, terrain.height(p.x, p.y), p.y)
}

/// One marker post standing at `foot`, with a lamp so it can be seen to go
/// out.
fn post(foot: Vec3) -> PropSink {
    let mut sink = PropSink::default();
    let shape = [Shape::new(Vec3::Y * 0.65, Vec3::new(0.1, 0.6, 0.1))];
    sink.add(foot, Quat::IDENTITY, 12.0, &shape, |b| {
        b.box_at(
            foot + Vec3::Y * 0.65,
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::new(0.1, 0.6, 0.1),
            Vec3::ONE,
            1.0,
        );
    });
    sink.light(Light {
        pos: foot + Vec3::Y * 1.2,
        colour: Vec3::ONE,
        switched: true,
        halo: 1.0,
        power: 1.0,
        reach: 10.0,
    });
    sink
}

/// Steps `props` (and `cars`, at `controls`) for `seconds`.
fn run(
    props: &mut Props,
    terrain: &Terrain,
    cars: &mut [Vehicle],
    controls: Controls,
    seconds: f32,
    mut each: impl FnMut(&Props, &[Vehicle]),
) {
    let tuning = Tuning::default();
    for _ in 0..(seconds / PHYSICS_DT) as usize {
        for car in cars.iter_mut() {
            car.step(terrain, &tuning, controls, PHYSICS_DT);
        }
        let mut refs: Vec<&mut Vehicle> = cars.iter_mut().collect();
        props.step(terrain, &mut refs, tuning.mass, tuning.gravity, PHYSICS_DT);
        each(props, cars);
    }
}

/// Where prop 0 is, standing or moving.
fn where_is(props: &Props) -> Vec3 {
    match props.poses[0].body {
        Some(b) => props.bodies[b].pos,
        None => props.poses[0].pos,
    }
}

/// Dropped from a height, a post lands, tumbles, and comes to rest on the
/// ground - not under it, not bouncing for ever - and is a standing prop
/// again once it has.
#[test]
fn a_dropped_prop_comes_to_rest_on_the_ground() {
    let terrain = Terrain::new(4);
    let at = flat_ground(&terrain);
    let foot = ground(&terrain, at);
    let mut props = Props::new(post(foot).take(), Vec::new(), Vec::new());
    props.wake(0);
    let b = props.poses[0].body.unwrap();
    props.bodies[b].pos.y += 3.0;
    props.bodies[b].ang_vel = Vec3::new(2.0, 0.5, 1.0);
    let mut lowest = f32::MAX;
    run(
        &mut props,
        &terrain,
        &mut [],
        Controls::default(),
        6.0,
        |p, _| {
            lowest = lowest.min(where_is(p).y);
        },
    );
    let rest = where_is(&props);
    assert!(rest.is_finite(), "the post's position went to {rest}");
    assert_eq!(props.moving(), 0, "the post never came to rest");
    let floor = terrain.height(rest.x, rest.z);
    assert!(
        rest.y > floor && rest.y < floor + 0.7,
        "the post came to rest {:.2} m off the ground",
        rest.y - floor
    );
    assert!(lowest > floor - 0.05, "the post sank into the ground");
}

/// A car driven at a post at speed knocks it flying - well clear, and off
/// the ground - for the loss of only a little of its own speed.
#[test]
fn a_car_sends_a_post_flying() {
    let terrain = Terrain::new(4);
    let at = flat_ground(&terrain);
    let foot = ground(&terrain, at);
    let mut props = Props::new(post(foot).take(), Vec::new(), Vec::new());
    let towards = Vec2::new(1.0, 0.0);
    let start = at - towards * 12.0;
    let mut car = Vehicle::new(
        ground(&terrain, start) + Vec3::Y * 1.1,
        heading_towards(towards.x, towards.y),
    );
    car.vel = Vec3::new(towards.x, 0.0, towards.y) * 22.0;
    let mut cars = [car];
    let throttle = Controls {
        throttle: 1.0,
        ..Controls::default()
    };
    let (mut highest, mut furthest) = (0.0f32, 0.0f32);
    let mut speed_before = 0.0;
    let mut speed_after = None;
    run(&mut props, &terrain, &mut cars, throttle, 3.0, |p, cars| {
        let pos = where_is(p);
        highest = highest.max(pos.y - foot.y);
        furthest = furthest.max(Vec2::new(pos.x, pos.z).distance(at));
        let speed = cars[0].vel.length();
        if p.poses[0].body.is_none() && !p.poses[0].knocked {
            speed_before = speed;
        } else if speed_after.is_none() {
            speed_after = Some(speed);
        }
    });
    let speed_after = speed_after.expect("the car never hit the post");
    assert!(furthest > 8.0, "the post only went {furthest:.1} m");
    assert!(highest > 1.0, "the post never left the ground");
    assert!(
        speed_after > speed_before * 0.85,
        "hitting a post took the car from {speed_before:.1} to {speed_after:.1} m/s"
    );
    assert!(
        props.lights().is_empty(),
        "the knocked post's lamp is still lit"
    );
}

/// A prop dropped on a car's roof stays on it, rather than falling through
/// into the cockpit.
#[test]
fn a_prop_lands_on_a_car_roof() {
    let terrain = Terrain::new(4);
    let at = flat_ground(&terrain);
    let mut cars = [Vehicle::new(ground(&terrain, at) + Vec3::Y * 1.1, 0.0)];
    // Let the car settle on its springs first.
    run(
        &mut Props::new(Vec::new(), Vec::new(), Vec::new()),
        &terrain,
        &mut cars,
        Controls::default(),
        2.0,
        |_, _| {},
    );
    let roof = cars[0].pos + cars[0].rot * (body::CarBox::OFFSET + Vec3::Y * body::CarBox::HALF.y);
    let mut sink = PropSink::default();
    let shape = [Shape::new(Vec3::ZERO, Vec3::new(0.4, 0.2, 0.4))];
    sink.add(roof + Vec3::Y * 2.0, Quat::IDENTITY, 20.0, &shape, |b| {
        b.box_at(
            roof,
            Quat::IDENTITY,
            Vec3::ZERO,
            shape[0].half,
            Vec3::ONE,
            1.0,
        );
    });
    let mut props = Props::new(sink.take(), Vec::new(), Vec::new());
    props.wake(0);
    run(
        &mut props,
        &terrain,
        &mut cars,
        Controls::default(),
        3.0,
        |_, _| {},
    );
    let rest = where_is(&props);
    assert!(
        rest.y > roof.y,
        "the prop sank {:.2} m into the car's roof",
        roof.y - rest.y + 0.2
    );
    assert!(rest.y < roof.y + 0.5, "the prop never came down");
}

/// Knocked over, a prop leaves its square's mesh; a new race stands it
/// back up, lamp lit.
#[test]
fn a_reset_stands_everything_back_up() {
    let terrain = Terrain::new(4);
    let foot = ground(&terrain, flat_ground(&terrain));
    let mut props = Props::new(post(foot).take(), Vec::new(), Vec::new());
    props.prepare(false);
    assert_eq!(props.meshes_near(foot).count(), 1);
    assert_eq!(props.lights().len(), 1);
    props.wake(0);
    props.prepare(false);
    assert_eq!(
        props.meshes_near(foot).count(),
        0,
        "the struck post still drawn"
    );
    assert!(props.moving_mesh().is_some());
    assert!(props.lights().is_empty());
    props.reset();
    props.prepare(false);
    assert_eq!(props.meshes_near(foot).count(), 1);
    assert_eq!(props.lights().len(), 1);
    assert_eq!(props.poses[0].pos, props.defs[0].pos);
}

/// The trackside and the towns give the props something to be: posts and
/// tyre walls round the circuit, lamps along the streets.
#[test]
fn the_furniture_is_knockable() {
    let terrain = Terrain::new(2);
    let course = crate::course::Course::generate(&terrain);
    let mut trackside = crate::trackside::Trackside::build(&course, &terrain);
    let mut towns = crate::townscape::Townscape::build(&terrain);
    let (track, town) = (trackside.take_props(), towns.take_props());
    assert!(track.len() > 50, "only {} trackside props", track.len());
    if !terrain.towns().is_empty() {
        assert!(
            town.iter().any(|d| d.light.is_some()),
            "no street lamp is knockable"
        );
    }
}

/// A street lamp - 120 kg, mostly up in the air - struck at speed comes
/// down, its light goes out, and the car keeps most of its speed.
#[test]
fn a_car_knocks_a_lamp_down() {
    let terrain = Terrain::new(4);
    let at = flat_ground(&terrain);
    let foot = ground(&terrain, at);
    let mut sink = PropSink::default();
    let shapes = [
        Shape::new(Vec3::Y * 3.15, Vec3::new(0.09, 3.05, 0.09)),
        Shape::new(Vec3::new(1.0, 6.1, 0.0), Vec3::new(1.0, 0.12, 0.15)),
    ];
    sink.add(foot, Quat::IDENTITY, 120.0, &shapes, |b| {
        for s in &shapes {
            b.box_at(
                foot + s.centre,
                Quat::IDENTITY,
                Vec3::ZERO,
                s.half,
                Vec3::ONE,
                1.0,
            );
        }
    });
    sink.light(Light {
        pos: foot + Vec3::new(1.5, 6.0, 0.0),
        colour: Vec3::ONE,
        switched: true,
        halo: 1.0,
        power: 1.0,
        reach: 10.0,
    });
    let mut props = Props::new(sink.take(), Vec::new(), Vec::new());
    let towards = Vec2::new(0.0, 1.0);
    let start = at - towards * 12.0;
    let mut car = Vehicle::new(
        ground(&terrain, start) + Vec3::Y * 1.1,
        heading_towards(towards.x, towards.y),
    );
    car.vel = Vec3::new(towards.x, 0.0, towards.y) * 22.0;
    let mut cars = [car];
    let (mut before, mut after) = (0.0, f32::MAX);
    run(
        &mut props,
        &terrain,
        &mut cars,
        Controls::default(),
        5.0,
        |p, cars| {
            if !p.poses[0].knocked {
                before = cars[0].vel.length();
            } else {
                after = after.min(cars[0].vel.length());
            }
        },
    );
    assert!(props.poses[0].knocked, "the car never hit the lamp");
    assert!(
        after > before * 0.6,
        "hitting a lamp took the car from {before:.1} to {after:.1} m/s"
    );
    let rest = where_is(&props);
    let floor = terrain.height(rest.x, rest.z);
    assert!(rest.y < floor + 1.0, "the lamp is still standing");
    assert!(props.lights().is_empty(), "the fallen lamp is still lit");
}

/// What a step costs with as many props moving as there may be, round one
/// car. `cargo test --release -- --ignored time_moving_props --nocapture`.
#[test]
#[ignore]
fn time_moving_props() {
    let terrain = Terrain::new(4);
    let at = flat_ground(&terrain);
    let mut sink = PropSink::default();
    for k in 0..48 {
        let p = at + Vec2::new((k % 8) as f32 - 4.0, (k / 8) as f32 - 3.0) * 1.5;
        let foot = ground(&terrain, p) + Vec3::Y * 2.0;
        let shape = [Shape::new(Vec3::Y * 0.4, Vec3::new(0.62, 0.4, 0.55))];
        sink.add(foot, Quat::from_rotation_y(k as f32), 50.0, &shape, |_| {});
    }
    let mut props = Props::new(sink.take(), Vec::new(), Vec::new());
    for k in 0..props.defs.len() {
        props.wake(k);
    }
    let mut cars = [Vehicle::new(ground(&terrain, at) + Vec3::Y * 1.1, 0.0)];
    let tuning = Tuning::default();
    let steps = 240;
    let started = std::time::Instant::now();
    for _ in 0..steps {
        let mut refs: Vec<&mut Vehicle> = cars.iter_mut().collect();
        props.step(&terrain, &mut refs, tuning.mass, tuning.gravity, PHYSICS_DT);
    }
    let per_step = started.elapsed().as_secs_f64() * 1e6 / steps as f64;
    eprintln!(
        "{} props moving at the end; {per_step:.1} us a step, {:.2} ms a second of play",
        props.moving(),
        per_step * 240.0 / 1000.0
    );
}

/// A prop resting on another, off the ground, still counts as at rest.
#[test]
fn a_prop_resting_on_another_settles() {
    let terrain = Terrain::new(4);
    let foot = ground(&terrain, flat_ground(&terrain));
    let mut sink = PropSink::default();
    let half = Vec3::new(0.6, 0.2, 0.6);
    for k in 0..2 {
        let at = foot + Vec3::Y * (0.2 + 0.45 * k as f32);
        sink.add(
            at,
            Quat::IDENTITY,
            30.0,
            &[Shape::new(Vec3::ZERO, half)],
            |b| {
                b.box_at(at, Quat::IDENTITY, Vec3::ZERO, half, Vec3::ONE, 1.0);
            },
        );
    }
    let mut props = Props::new(sink.take(), Vec::new(), Vec::new());
    props.wake(0);
    props.wake(1);
    run(
        &mut props,
        &terrain,
        &mut [],
        Controls::default(),
        3.0,
        |_, _| {},
    );
    assert_eq!(props.moving(), 0, "the stacked prop never came to rest");
}

/// A lamp knocked over is drawn dark: its head no longer glows.
#[test]
fn a_fallen_lamp_is_dark() {
    let foot = Vec3::ZERO;
    let mut sink = PropSink::default();
    let shape = [Shape::new(Vec3::Y, Vec3::splat(0.2))];
    sink.add(foot, Quat::IDENTITY, 50.0, &shape, |b| {
        b.lamp(10.0, true, |b| {
            b.box_at(
                Vec3::Y,
                Quat::IDENTITY,
                Vec3::ZERO,
                Vec3::splat(0.2),
                Vec3::ONE,
                1.0,
            );
        });
    });
    sink.light(Light {
        pos: Vec3::Y,
        colour: Vec3::ONE,
        switched: true,
        halo: 1.0,
        power: 1.0,
        reach: 10.0,
    });
    let def = &sink.take()[0];
    assert!(def.vertices(false).iter().all(|v| v.normal.w > 1.0));
    assert!(def.vertices(true).iter().all(|v| v.normal.w <= 0.0));
}
