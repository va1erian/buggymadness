//! Checks on the buggy model: it fits the draw budget, sits where the
//! physics says the car is, and every vertex is something the shader reads
//! as intended.

use super::*;
use crate::config::WHEEL_RADIUS;

fn parked() -> Vehicle {
    Vehicle::new(Vec3::new(10.0, 5.0, -3.0), 0.7)
}

#[test]
fn the_model_fits_one_draw_call() {
    let near = buggy_mesh(&parked(), Vec3::new(12.0, 6.0, 0.0));
    let far = buggy_mesh(&parked(), Vec3::new(500.0, 6.0, 0.0));
    // Well inside the batch buffer (`MAX_BATCH_VERTICES`), with room for the
    // boost flame, and the far version well inside that.
    assert!(
        near.vertices.len() < 24_000,
        "{} vertices",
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
    let mesh = buggy_mesh(&parked(), Vec3::ZERO);
    for v in &mesh.vertices {
        assert!(v.position.is_finite() && v.normal.is_finite());
        // A lit surface's alpha below 0.9 would be read as a road material.
        assert_eq!(v.color[3], 255);
        // Gloss flag only: no emissive, no race-track flag.
        assert!((-0.4..=0.0).contains(&v.normal.w), "w = {}", v.normal.w);
        let n = v.normal.truncate().length();
        assert!((n - 1.0).abs() < 0.02, "normal length {n}");
    }
}

#[test]
fn the_model_stays_inside_the_car() {
    let vehicle = parked();
    let mesh = buggy_mesh(&vehicle, Vec3::ZERO);
    let inverse = vehicle.rot.inverse();
    for v in &mesh.vertices {
        let p = inverse * (v.position - vehicle.pos);
        // Wheels out to the track plus half a tyre, the whip flag up top.
        assert!(p.x.abs() < 1.15 && p.z.abs() < 2.0, "{p}");
        assert!(p.y > -1.2 && p.y < 2.7, "{p}");
    }
}

#[test]
fn the_tread_reaches_the_contact_radius() {
    let t = templates();
    let reach = t
        .wheel
        .vertices
        .iter()
        .map(|v| v.position.y.hypot(v.position.z))
        .fold(0.0f32, f32::max);
    assert!(
        (reach - WHEEL_RADIUS).abs() < 0.005,
        "tread reaches {reach}"
    );
}

#[test]
fn the_boost_flame_glows() {
    let mut vehicle = parked();
    vehicle.boosting = true;
    let mesh = buggy_mesh(&vehicle, Vec3::ZERO);
    assert!(mesh.vertices.iter().any(|v| v.normal.w > 0.5));
}

#[test]
#[ignore = "prints the model's size; run with --ignored --nocapture"]
fn print_vertex_budget() {
    let t = templates();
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
    let near = buggy_mesh(&parked(), Vec3::new(12.0, 6.0, 0.0));
    let far = buggy_mesh(&parked(), Vec3::new(500.0, 6.0, 0.0));
    println!(
        "near: {} vertices, far: {}",
        near.vertices.len(),
        far.vertices.len()
    );
    let start = std::time::Instant::now();
    for _ in 0..100 {
        std::hint::black_box(buggy_mesh(&parked(), Vec3::ZERO));
    }
    println!("build: {:.3} ms each", start.elapsed().as_secs_f64() * 10.0);
}

#[test]
#[ignore = "timing breakdown; run with --ignored --nocapture"]
fn print_build_breakdown() {
    let t = templates();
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
        std::hint::black_box(buggy(&v, None, Vec3::ZERO, true));
    });
    time("retained far", &|| {
        std::hint::black_box(buggy(&v, None, Vec3::splat(500.0), true));
    });
    time("cpu only", &|| {
        std::hint::black_box(buggy(&v, None, Vec3::ZERO, false));
    });
}
