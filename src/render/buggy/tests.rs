//! Checks on the car models: each fits the draw budget, sits where the
//! physics says the car is, and every vertex is something the shader reads
//! as intended.

use super::*;
use crate::config::WHEEL_RADIUS;

/// How far each car may reach from its centre of mass: x, z, and y up.
/// The rail's whip flag stands tall; the Stratos's body overhangs the
/// wheels further than the rail's bumpers.
fn reach(car: Car) -> (f32, f32, f32) {
    match car {
        Car::Buggy => (1.15, 2.0, 2.7),
        Car::Stratos => (1.2, 2.5, 1.05),
    }
}

fn parked() -> Vehicle {
    Vehicle::new(Vec3::new(10.0, 5.0, -3.0), 0.7)
}

#[test]
fn the_model_fits_one_draw_call() {
    for car in Car::ALL {
        fits_one_draw_call(car);
    }
}

fn fits_one_draw_call(car: Car) {
    let near = buggy_mesh(&parked(), car, Vec3::new(12.0, 6.0, 0.0));
    let far = buggy_mesh(&parked(), car, Vec3::new(500.0, 6.0, 0.0));
    // Well inside the batch buffer (`MAX_BATCH_VERTICES`), with room for the
    // boost flame, and the far version well inside that.
    assert!(
        near.vertices.len() < 24_000,
        "{car:?}: {} vertices",
        near.vertices.len()
    );
    assert!(far.vertices.len() < near.vertices.len() * 3 / 4);
    assert!(near
        .indices
        .iter()
        .all(|&i| (i as usize) < near.vertices.len()));
    assert!(far
        .indices
        .iter()
        .all(|&i| (i as usize) < far.vertices.len()));
}

#[test]
fn every_vertex_is_opaque_lit_and_finite() {
    for car in Car::ALL {
        let mesh = buggy_mesh(&parked(), car, Vec3::ZERO);
        for v in &mesh.vertices {
            vertex_is_opaque_lit_and_finite(v);
        }
    }
}

fn vertex_is_opaque_lit_and_finite(v: &Vertex) {
    assert!(v.position.is_finite() && v.normal.is_finite());
    // A lit surface's alpha below 0.9 would be read as a road material.
    assert_eq!(v.color[3], 255);
    // A gloss flag, or a lamp that is lit only after dusk (`light_flag`):
    // no plain emissive, no race-track flag.
    let w = v.normal.w;
    assert!((-0.4..=0.0).contains(&w) || w >= 2.0, "w = {w}");
    let n = v.normal.truncate().length();
    assert!((n - 1.0).abs() < 0.02, "normal length {n}");
}

#[test]
fn the_model_stays_inside_the_car() {
    let vehicle = parked();
    let inverse = vehicle.rot.inverse();
    for car in Car::ALL {
        let (x, z, top) = reach(car);
        let mesh = buggy_mesh(&vehicle, car, Vec3::ZERO);
        for v in &mesh.vertices {
            let p = inverse * (v.position - vehicle.pos);
            // Wheels out to the track plus half a tyre, the body and its
            // fittings inside the car's own reach.
            assert!(p.x.abs() < x && p.z.abs() < z, "{car:?}: {p}");
            assert!(p.y > -1.2 && p.y < top, "{car:?}: {p}");
        }
    }
}

/// The body clears the ground the physics puts the tyres on, so a parked
/// car is not drawn sunk into the road.
#[test]
fn the_body_clears_the_ground() {
    let vehicle = parked();
    let lowest_hub = vehicle
        .wheels
        .iter()
        .map(|w| w.spec.mount.y - w.suspension_length)
        .fold(f32::MAX, f32::min);
    for car in Car::ALL {
        let floor = templates(car)
            .fixed
            .vertices
            .iter()
            .chain(&templates(car).paint.vertices)
            .map(|v| v.position.y)
            .fold(f32::MAX, f32::min);
        assert!(
            floor > lowest_hub - WHEEL_RADIUS + 0.1,
            "{car:?}: body reaches down to {floor}"
        );
    }
}

#[test]
fn the_tread_reaches_the_contact_radius() {
    for car in Car::ALL {
        let reach = templates(car)
            .wheel
            .vertices
            .iter()
            .map(|v| v.position.y.hypot(v.position.z))
            .fold(0.0f32, f32::max);
        assert!(
            (reach - WHEEL_RADIUS).abs() < 0.005,
            "{car:?}: tread reaches {reach}"
        );
    }
}

#[test]
fn every_car_has_lamps_for_the_night() {
    for car in Car::ALL {
        let mesh = buggy_mesh(&parked(), car, Vec3::ZERO);
        assert!(mesh.vertices.iter().any(|v| v.normal.w >= 2.0), "{car:?}");
    }
}

#[test]
fn the_boost_flame_glows() {
    let mut vehicle = parked();
    vehicle.boosting = true;
    for car in Car::ALL {
        let mesh = buggy_mesh(&vehicle, car, Vec3::ZERO);
        assert!(mesh.vertices.iter().any(|v| v.normal.w > 0.5), "{car:?}");
    }
}

#[test]
#[ignore = "prints the model's size; run with --ignored --nocapture"]
fn print_vertex_budget() {
    for car in Car::ALL {
        println!("{car:?}");
        print_budget(car);
    }
}

fn print_budget(car: Car) {
    let t = templates(car);
    for (name, part) in [
        ("paint", &t.paint),
        ("fixed", &t.fixed),
        ("wheel", &t.wheel),
        ("wheel_far", &t.wheel_far),
    ] {
        println!(
            "{name:>10}: {} vertices, {} triangles",
            part.vertices.len(),
            part.indices.len() / 3
        );
    }
    let near = buggy_mesh(&parked(), car, Vec3::new(12.0, 6.0, 0.0));
    let far = buggy_mesh(&parked(), car, Vec3::new(500.0, 6.0, 0.0));
    println!(
        "near: {} vertices, far: {}",
        near.vertices.len(),
        far.vertices.len()
    );
    let start = std::time::Instant::now();
    for _ in 0..100 {
        std::hint::black_box(buggy_mesh(&parked(), car, Vec3::ZERO));
    }
    println!("build: {:.3} ms each", start.elapsed().as_secs_f64() * 10.0);
}

#[test]
#[ignore = "timing breakdown; run with --ignored --nocapture"]
fn print_build_breakdown() {
    let car = Car::Buggy;
    let t = templates(car);
    let v = parked();
    // Best of many batches: the minimum is the cost, the rest is noise.
    let time = |name: &str, f: &dyn Fn()| {
        let best = (0..30)
            .map(|_| {
                let start = std::time::Instant::now();
                for _ in 0..50 {
                    f();
                }
                start.elapsed().as_secs_f64() * 1000.0 / 50.0
            })
            .fold(f64::MAX, f64::min);
        println!("{name:>12}: {best:.4} ms");
    };
    time("suspension", &|| {
        let mut b = MeshBuilder::new();
        suspension::suspension(&mut b, &v, &t.suspension, true);
        std::hint::black_box(b);
    });
    time("retained", &|| {
        std::hint::black_box(buggy(&v, car, None, Vec3::ZERO, true));
    });
    time("retained far", &|| {
        std::hint::black_box(buggy(&v, car, None, Vec3::splat(500.0), true));
    });
    time("cpu only", &|| {
        std::hint::black_box(buggy(&v, car, None, Vec3::ZERO, false));
    });
}
