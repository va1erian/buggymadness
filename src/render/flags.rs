//! Flag, pole and beacon meshes.

use super::*;

// ---------------------------------------------------------------------------
// Flags
// ---------------------------------------------------------------------------

/// Builds the solid parts of every flag: pole and banner.
pub fn flags_mesh(course: &Course, terrain: &Terrain, time: f32) -> Mesh {
    if course.route.is_some() {
        return gates_mesh(course, terrain, time);
    }
    let mut builder = MeshBuilder::new();

    for (index, flag) in course.flags.iter().enumerate() {
        let colour = if flag.split.is_some() {
            Vec3::new(0.46, 0.50, 0.52)
        } else if index == course.next {
            Vec3::new(1.0, 0.85, 0.10)
        } else {
            Vec3::new(0.90, 0.25, 0.30)
        };

        builder.box_at(
            flag.pos + Vec3::Y * (POLE_HEIGHT * 0.5),
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::new(0.09, POLE_HEIGHT * 0.5, 0.09),
            Vec3::new(0.85, 0.85, 0.88),
            1.0,
        );

        // Banner, waving on a sine so it reads as cloth rather than a signpost.
        let wave = (time * 3.0 + index as f32).sin() * 0.25;
        let top = flag.pos + Vec3::Y * POLE_HEIGHT;
        let root = top - Vec3::Y * 1.2;
        let tip = Vec3::new(1.7, 0.0, wave);
        // Wound both ways, so the banner is visible from either side.
        builder.quad(
            top,
            root,
            root + tip - Vec3::Y * 0.2,
            top + tip,
            colour,
            1.0,
        );
        builder.quad(
            top + tip,
            root + tip - Vec3::Y * 0.2,
            root,
            top,
            colour * 0.8,
            1.0,
        );
    }

    builder.finish()
}

/// Builds the glowing beacon and ground marker over the flag being hunted, or
/// `None` once the course is complete.
pub fn beacon_mesh(course: &Course, terrain: &Terrain, time: f32) -> Option<Mesh> {
    if course.route.is_some() {
        return gate_curtain(course, terrain, time);
    }
    const SEGMENTS: usize = 5;
    const SEGMENT_HEIGHT: f32 = 14.0;

    let flag = course.target()?;
    let pulse = 0.5 + 0.5 * (time * 2.4).sin();
    let mut builder = MeshBuilder::new();

    builder.glowing(|builder| {
        // Stacked segments that thin out with height, so the beacon reads as a
        // shaft of light rather than a post.
        for segment in 0..SEGMENTS {
            let fade = 1.0 - segment as f32 / SEGMENTS as f32;
            let half = SEGMENT_HEIGHT * 0.5;
            builder.box_at(
                flag.pos + Vec3::Y * (segment as f32 * SEGMENT_HEIGHT + half),
                Quat::from_rotation_y(time * 0.4),
                Vec3::ZERO,
                Vec3::new(0.55 * fade, half, 0.55 * fade),
                Vec3::new(1.0, 0.92, 0.45),
                (0.07 + 0.05 * pulse) * fade,
            );
        }
        // A thin disc hugging the ground, marking where to aim.
        builder.box_at(
            flag.pos + Vec3::Y * 0.08,
            Quat::from_rotation_y(time * 0.8),
            Vec3::ZERO,
            Vec3::new(FLAG_PICKUP_RADIUS * 0.7, 0.06, FLAG_PICKUP_RADIUS * 0.7),
            Vec3::new(1.0, 0.90, 0.35),
            0.35,
        );
    });

    Some(builder.finish())
}
