//! Road race checkpoint gates and the start lights.

use super::*;

// ---------------------------------------------------------------------------
// Road race checkpoint gates
// ---------------------------------------------------------------------------

/// How far either side of the centreline a gate's pillars stand, in metres:
/// clear of the carriageway and its kerbs.
const GATE_HALF_SPAN: f32 = 11.0;
/// Clearance under a gate's banner, above the road, in metres.
const GATE_CLEARANCE: f32 = 6.0;
const GATE_BANNER_DEPTH: f32 = 1.3;

/// A gate's two pillar feet (left, right) and the height its banner's
/// underside sits at.
fn gate_frame(course: &Course, terrain: &Terrain, index: usize) -> Option<(Vec3, Vec3, f32)> {
    let route = &course.route;
    let flag = course.flags.get(index)?;
    let (centre, dir) = route.at(flag.route_s);
    let right = Vec2::new(-dir.y, dir.x);
    let foot = |p: Vec2| Vec3::new(p.x, terrain.height(p.x, p.y), p.y);
    let (left, right) = (
        foot(centre - right * GATE_HALF_SPAN),
        foot(centre + right * GATE_HALF_SPAN),
    );
    let road = terrain.height(centre.x, centre.y);
    let under = road.max(left.y.min(right.y)) + GATE_CLEARANCE;
    Some((left, right, under))
}

/// A box from `a` to `b` (horizontal), `half_thickness` deep and spanning
/// heights `low..high`.
fn beam(
    builder: &mut MeshBuilder,
    a: Vec3,
    b: Vec3,
    low: f32,
    high: f32,
    half_thickness: f32,
    colour: Vec3,
) {
    let d = b - a;
    let yaw = (-d.z).atan2(d.x);
    let mid = (a + b) * 0.5;
    builder.box_at(
        Vec3::new(mid.x, (low + high) * 0.5, mid.z),
        Quat::from_rotation_y(yaw),
        Vec3::ZERO,
        Vec3::new(
            Vec2::new(d.x, d.z).length() * 0.5,
            (high - low) * 0.5,
            half_thickness,
        ),
        colour,
        1.0,
    );
}

/// Checkpoint gates for a road race: a pillar either side of the road and a
/// banner across it - yellow for the one being hunted, blue for those still
/// ahead, grey once taken, and chequered for the finish.
pub fn gates_mesh(course: &Course, terrain: &Terrain, time: f32) -> Mesh {
    let mut builder = MeshBuilder::new();
    let last = course.flags.len().saturating_sub(1);
    let lap = course.route.is_closed();
    for (index, flag) in course.flags.iter().enumerate() {
        // A lap finishes under the start gantry, which is its own gate.
        if lap && index == last {
            continue;
        }
        let Some((left, right, under)) = gate_frame(course, terrain, index) else {
            continue;
        };
        let top = under + GATE_BANNER_DEPTH;
        let pillar = Vec3::new(0.82, 0.82, 0.86);
        for foot in [left, right] {
            builder.box_at(
                Vec3::new(foot.x, (foot.y - 1.0 + top + 0.3) * 0.5, foot.z),
                Quat::IDENTITY,
                Vec3::ZERO,
                Vec3::new(0.35, (top + 0.3 - foot.y + 1.0) * 0.5, 0.35),
                pillar,
                1.0,
            );
        }
        let colour = if flag.split.is_some() {
            Vec3::new(0.40, 0.42, 0.44)
        } else if index == course.next {
            let pulse = 0.85 + 0.15 * (time * 4.0).sin();
            Vec3::new(1.0, 0.80, 0.08) * pulse
        } else {
            Vec3::new(0.10, 0.32, 0.78)
        };
        if index == last && flag.split.is_none() {
            // Chequered: two rows of alternating blocks.
            const BLOCKS: usize = 14;
            for row in 0..2 {
                for k in 0..BLOCKS {
                    let (t0, t1) = (k as f32 / BLOCKS as f32, (k + 1) as f32 / BLOCKS as f32);
                    let (a, b) = (left.lerp(right, t0), left.lerp(right, t1));
                    let low = under + row as f32 * GATE_BANNER_DEPTH * 0.5;
                    let white = (k + row) % 2 == 0;
                    beam(
                        &mut builder,
                        a,
                        b,
                        low,
                        low + GATE_BANNER_DEPTH * 0.5,
                        0.15,
                        if white {
                            Vec3::splat(0.92)
                        } else {
                            Vec3::splat(0.05)
                        },
                    );
                }
            }
        } else {
            beam(&mut builder, left, right, under, top, 0.15, colour);
            // A dark band along the bottom edge, so the banner reads as a
            // printed sign rather than a block.
            beam(
                &mut builder,
                left,
                right,
                under - 0.12,
                under,
                0.17,
                Vec3::splat(0.08),
            );
        }
    }
    builder.finish()
}

/// A faint, pulsing curtain of light filling the gate being hunted, so it can
/// be picked out from a distance and down a straight. `light` is the sky's
/// brightness over midday's (`SkyPalette::unlit`): the night's exposure would
/// blow a midday glow out over everything seen through the gate, so it fades
/// to a quarter of it.
pub fn gate_curtain(course: &Course, terrain: &Terrain, time: f32, light: f32) -> Option<Mesh> {
    let (left, right, under) = gate_frame(course, terrain, course.next)?;
    let pulse = 0.5 + 0.5 * (time * 2.4).sin();
    let mut builder = MeshBuilder::new();
    builder.glowing(|builder| {
        let low = left.y.min(right.y) - 0.5;
        let d = right - left;
        let yaw = (-d.z).atan2(d.x);
        let mid = (left + right) * 0.5;
        builder.box_at(
            Vec3::new(mid.x, (low + under) * 0.5, mid.z),
            Quat::from_rotation_y(yaw),
            Vec3::ZERO,
            Vec3::new(
                Vec2::new(d.x, d.z).length() * 0.5 - 0.4,
                (under - low) * 0.5,
                0.05,
            ),
            Vec3::new(1.0, 0.9, 0.4),
            (0.06 + 0.05 * pulse) * (0.25 + 0.75 * light.clamp(0.0, 1.0)),
        );
    });
    Some(builder.finish())
}

/// The five start lights hanging from the gantry: they light red one by one
/// through the countdown and all turn green on "go", then go dark a few
/// seconds into the race.
pub fn start_lights_mesh(
    course: &Course,
    terrain: &Terrain,
    countdown: f32,
    clock: f32,
) -> Option<Mesh> {
    let route = &course.route;
    if clock > 4.0 {
        return None;
    }
    let (centre, dir) = route.at(course.start_s);
    let yaw = (-dir.y).atan2(dir.x);
    let spin = Quat::from_rotation_y(yaw);
    let road = terrain.height(centre.x, centre.y);
    let mid = Vec3::new(
        centre.x,
        road + crate::trackside::GANTRY_HEIGHT - 1.9,
        centre.y,
    );
    let mut builder = MeshBuilder::new();
    builder.box_at(
        mid,
        spin,
        Vec3::ZERO,
        Vec3::new(0.3, 0.7, 4.2),
        Vec3::splat(0.08),
        1.0,
    );
    // Countdown runs 3 -> 0: a light per 0.6 s.
    let lit = if countdown > 0.0 {
        (((crate::COUNTDOWN - countdown) / crate::COUNTDOWN) * 5.0).floor() as i32 + 1
    } else {
        5
    };
    for k in 0..5 {
        let on = k < lit;
        let colour = if countdown <= 0.0 {
            Vec3::new(0.15, 1.0, 0.25)
        } else if on {
            Vec3::new(1.0, 0.12, 0.06)
        } else {
            Vec3::new(0.12, 0.04, 0.04)
        };
        // A light that is on burns bright enough to bloom.
        let gain = if on || countdown <= 0.0 { 6.0 } else { 0.0 };
        builder.lamp(gain, false, |builder| {
            for face in [-1.0f32, 1.0] {
                builder.box_at(
                    mid,
                    spin,
                    Vec3::new(face * 0.32, 0.0, (k as f32 - 2.0) * 1.6),
                    Vec3::new(0.05, 0.33, 0.33),
                    colour,
                    1.0,
                );
            }
        });
    }
    Some(builder.finish())
}
