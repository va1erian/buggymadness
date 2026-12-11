//! The autopilot that drives CPU buggies and the demo mode, and car-to-car contact.

use macroquad::prelude::*;

use crate::course::Course;
use crate::terrain::Terrain;
use crate::vehicle::{Controls, Vehicle};
use crate::{course, noise};

/// Magnitudes fanned out from a base heading, checked in order of increasing
/// deviation so the first clear one is also the straightest. Wide enough
/// (past 90 degrees) to turn back along a shoreline that runs across the
/// whole line to the flag rather than just dodging its near edge. Radians.
const AVOIDANCE_MAGNITUDES: [f32; 5] = [0.3, 0.6, 0.9, 1.3, 1.8];

/// Spacing between samples taken along a candidate heading, in metres. Finer
/// than a car-length so a probe can't jump clean over a narrow spit of water.
const AVOIDANCE_STEP: f32 = 5.0;

/// How far ahead to look for water when picking a heading, in metres.
///
/// Scales with speed: a crawling buggy only needs to see a few car-lengths
/// ahead, but at anything near top speed it needs several seconds of warning
/// to actually turn before it reaches the shore instead of steering into the
/// lake it just spotted.
fn avoidance_lookahead(speed: f32) -> f32 {
    (speed * 2.0 + 15.0).min(90.0)
}

/// Whether every sample along the ray from `pos` towards `dir` out to
/// `lookahead` stays clear of water.
fn path_is_dry(terrain: &Terrain, pos: Vec2, dir: Vec2, lookahead: f32) -> bool {
    clear_distance(terrain, pos, dir, lookahead) >= lookahead
}

/// How far before a jump's lip the autopilot stops braking and goes flat
/// out, in metres.
const JUMP_COMMIT: f32 = 45.0;

/// How far the ray from `pos` towards `dir` gets before hitting water, capped
/// at `lookahead`. Equal to `lookahead` itself when the whole ray is dry.
fn clear_distance(terrain: &Terrain, pos: Vec2, dir: Vec2, lookahead: f32) -> f32 {
    let steps = (lookahead / AVOIDANCE_STEP).ceil() as u32;
    for step in 1..=steps {
        let distance = (step as f32 * AVOIDANCE_STEP).min(lookahead);
        let probe = pos + dir * distance;
        if terrain.is_deep_water(probe.x, probe.y) {
            return distance - AVOIDANCE_STEP;
        }
    }
    lookahead
}

/// How far along the road a route-following driver aims, in metres. Grows with
/// speed so a fast car looks far enough ahead to set up for a bend instead of
/// weaving about the centreline.
fn route_lookahead(speed: f32) -> f32 {
    (10.0 + speed * 0.7).min(45.0)
}

/// How hard a route-following driver pushes: the sideways acceleration, in
/// m/s^2, it plans its corners for, and the deceleration it counts on when
/// braking for one. Road grip is well above open ground's, but a car right at
/// the limit runs wide at the first bump, so even the quickest driver leaves a
/// margin.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    pub corner: f32,
    pub braking: f32,
    /// Preferred distance from the centreline, in metres (positive to the
    /// right), so the field spreads across the road.
    pub lane: f32,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            corner: 12.0,
            braking: 8.0,
            lane: 0.0,
        }
    }
}

/// For a driver that has taken every checkpoint of a lap: the checkpoint to
/// carry on round towards and an easy pace. Anything else is unchanged.
pub fn cool_down(course: &Course, next: usize, pace: Pace) -> (usize, Pace) {
    let len = course.flags.len();
    let lap = course.route.is_closed();
    if lap && len > 0 && next >= len {
        (
            next % len,
            Pace {
                corner: 5.0,
                braking: 4.0,
                ..pace
            },
        )
    } else {
        (next, pace)
    }
}

/// CPU driver `index`'s pace on `seed`: spread between a cautious and a
/// committed driver, the same every time the seed is raced.
pub fn cpu_pace(seed: u64, index: usize) -> Pace {
    let roll = noise::hash01(index as i32, 17, seed ^ 0xD21E_5EED);
    // Measured with `FIELD=5 --race-sim 24`, with each corner braked for
    // before it starts (see `safe_speed`): up to 14 m/s^2 the field keeps to
    // the road; at 15 the most committed driver runs off a 30 m hairpin.
    let side = if index.is_multiple_of(2) { 1.0 } else { -1.0 };
    Pace {
        corner: 10.0 + roll * 4.0,
        braking: 7.0 + roll * 2.0,
        lane: side * (0.8 + noise::hash01(index as i32, 29, seed) * 2.0),
    }
}

/// The fastest a route-following driver should be going right now, in m/s,
/// given how the road ahead turns (see [`course::RouteGuide::turns`]).
///
/// Each stretch of road has a corner speed - `sqrt(accel * radius)`, from how
/// sharply it turns - and the car has to be able to brake down to it by the time
/// it gets there, so a corner further off allows more speed now than one right
/// ahead. Steering alone cannot save a car that carries straight-line speed
/// into a tight bend: it runs wide, leaves the road and ends up bouncing about
/// on the verge, so the speed has to be right before the turn-in.
fn safe_speed(turns: &[f32], pace: Pace) -> f32 {
    turns
        .iter()
        .enumerate()
        .map(|(index, &turn)| {
            // `turns[index]` is how far the road turns over the stretch
            // from `index` to `index + 1` steps ahead, so the car has to be
            // at its corner speed where that stretch starts. The stretch it
            // is already on leaves no room to brake: counting a step of it
            // let a car hold 23 m/s round a 30 m hairpin meant for 17, run
            // wide and off the outside of the exit.
            let distance = index as f32 * course::TURN_STEP;
            let curvature = (turn / course::TURN_STEP).max(1e-4);
            let corner_squared = pace.corner / curvature;
            (corner_squared + 2.0 * pace.braking * distance).sqrt()
        })
        .fold(f32::INFINITY, f32::min)
}

/// Drives the buggy towards the active flag.
pub fn autopilot(vehicle: &Vehicle, course: &Course, terrain: &Terrain) -> Controls {
    autopilot_towards(vehicle, course, terrain, course.next, Pace::default(), &[])
}

/// Keeps the cars from driving through each other: any two closer than a
/// car's width are pushed apart, and their closing speed along the line
/// between them is traded off (a soft, mostly inelastic knock). Returns the
/// hardest knock the first car took, in m/s.
pub fn collide_cars(cars: &mut [&mut Vehicle]) -> f32 {
    /// Centre-to-centre distance at which two cars touch, in metres: a
    /// circle a little wider than the chassis is broad.
    const CONTACT: f32 = 2.3;
    const RESTITUTION: f32 = 0.25;
    let mut first_impact: f32 = 0.0;
    for i in 0..cars.len() {
        let (head, tail) = cars.split_at_mut(i + 1);
        let a = &mut head[i];
        for b in tail.iter_mut() {
            let delta = Vec2::new(b.pos.x - a.pos.x, b.pos.z - a.pos.z);
            let distance = delta.length();
            if distance >= CONTACT || distance < 1e-4 || (b.pos.y - a.pos.y).abs() > 1.6 {
                continue;
            }
            let n = delta / distance;
            let push = (CONTACT - distance) * 0.5;
            a.pos.x -= n.x * push;
            a.pos.z -= n.y * push;
            b.pos.x += n.x * push;
            b.pos.z += n.y * push;
            let closing = Vec2::new(a.vel.x - b.vel.x, a.vel.z - b.vel.z).dot(n);
            if closing > 0.0 {
                let j = closing * (1.0 + RESTITUTION) * 0.5;
                a.vel.x -= n.x * j;
                a.vel.z -= n.y * j;
                b.vel.x += n.x * j;
                b.vel.z += n.y * j;
                if i == 0 {
                    first_impact = first_impact.max(closing);
                }
            }
        }
    }
    first_impact
}

/// Widest a route-following driver lets its line stray from the centreline,
/// in metres: the carriageway is 9 m each side, less the car and a margin.
const MAX_LINE_OFFSET: f32 = 5.5;
/// How far ahead, in metres, a driver watches for a car in its way.
const TRAFFIC_LOOKAHEAD: f32 = 28.0;
/// Side-by-side spacing a driver keeps when passing, centre to centre.
const PASSING_GAP: f32 = 3.6;

/// The line a route-following driver takes past the traffic ahead: its own
/// preferred `lane` if that is clear, otherwise beside whichever car is in
/// the way, on the side with more road. Also how much throttle to allow:
/// `1.0` for a clear road, less when closing on a car with no room to pass.
fn line_through_traffic(
    vehicle: &Vehicle,
    guide: &course::RouteGuide,
    lane: f32,
    traffic: &[(Vec3, Vec3)],
) -> (f32, f32) {
    let right = Vec2::new(-guide.dir.y, guide.dir.x);
    let me = Vec2::new(vehicle.pos.x, vehicle.pos.z);
    let my_speed = Vec2::new(vehicle.vel.x, vehicle.vel.z).dot(guide.dir);
    let mut offset = lane;
    let mut lift: f32 = 1.0;
    // Every car near enough to matter: alongside, or ahead within reach.
    let mut near: Vec<(f32, f32, f32)> = traffic
        .iter()
        .filter_map(|&(pos, vel)| {
            let rel = Vec2::new(pos.x, pos.z) - me;
            let along = rel.dot(guide.dir);
            let side = guide.lateral + rel.dot(right);
            let closing = my_speed - Vec2::new(vel.x, vel.z).dot(guide.dir);
            (along > -4.0 && along < TRAFFIC_LOOKAHEAD && (pos.y - vehicle.pos.y).abs() < 3.0)
                .then_some((along, side, closing))
        })
        .collect();
    near.sort_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
    for &(along, side, closing) in &near {
        if (offset - side).abs() >= PASSING_GAP {
            continue;
        }
        if along < 4.0 {
            // Alongside: hold the gap on whichever side this car already is.
            let mine = if guide.lateral >= side { 1.0 } else { -1.0 };
            offset = side + mine * PASSING_GAP;
            continue;
        }
        // Ahead: pass on whichever side leaves more road, unless a car
        // alongside already holds that side.
        let left = side - PASSING_GAP;
        let right = side + PASSING_GAP;
        let blocked = |line: f32| {
            near.iter()
                .any(|&(a, s, _)| a.abs() < 4.0 && (line - s).abs() < PASSING_GAP * 0.9)
        };
        let mut options = [left, right];
        options.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
        match options
            .iter()
            .find(|&&line| line.abs() <= MAX_LINE_OFFSET && !blocked(line))
        {
            Some(&line) => offset = line,
            None => {
                // No room either side: tuck in behind and wait.
                if closing > 0.0 {
                    lift = lift.min(((along - 6.0) / 10.0).clamp(0.0, 1.0));
                }
            }
        }
    }
    (offset.clamp(-MAX_LINE_OFFSET, MAX_LINE_OFFSET), lift)
}

/// Drives the buggy towards flag `next`.
///
/// Deliberately simple: aim at the flag, steering around any water in the
/// way, and lift off when badly out of shape. It exists to exercise the
/// simulation, not to set records. On a road race it aims at a point a little
/// way along the road instead, and trusts the road to keep it dry.
pub fn autopilot_towards(
    vehicle: &Vehicle,
    course: &Course,
    terrain: &Terrain,
    next: usize,
    pace: Pace,
    traffic: &[(Vec3, Vec3)],
) -> Controls {
    let Some(flag) = course.flags.get(next) else {
        return Controls::default();
    };

    let pos = Vec2::new(vehicle.pos.x, vehicle.pos.z);
    let to_flag = Vec2::new(flag.pos.x - vehicle.pos.x, flag.pos.z - vehicle.pos.z);
    let flag_dir = to_flag.normalize_or(Vec2::new(0.0, 1.0));
    let heading = vehicle.forward();
    let facing = Vec2::new(heading.x, heading.z).normalize_or(flag_dir);

    let lookahead = route_lookahead(vehicle.speed());
    let mut lift = 1.0;
    let guide = course
        .route_guide(pos, next, lookahead, 0.0)
        .and_then(|centre| {
            // A preferred lane is for the straights: through a bend every
            // driver comes back towards the middle of the road.
            let bend: f32 = centre.turns[..3].iter().sum();
            let lane = pace.lane * (1.0 - (bend * 2.5).min(1.0));
            let (offset, allowed) = line_through_traffic(vehicle, &centre, lane, traffic);
            lift = allowed;
            course.route_guide(pos, next, lookahead, offset)
        });
    let desired = if let Some(guide) = &guide {
        (guide.aim - pos).normalize_or(flag_dir)
    } else if terrain.is_underwater(pos.x, pos.y) {
        // Already in the water: the logic below only prevents driving in, it
        // does nothing once that has already happened. Head straight for the
        // nearest shore instead of continuing towards a flag that is likely
        // still across the lake. This only actually steers anything while the
        // wheels still touch bottom - once genuinely afloat, the vehicle
        // treats itself as airborne and stops taking steering input at all,
        // so getting fished out at that point is down to the drowning
        // recovery rather than the autopilot.
        let shore = terrain.nearest_dry_land(pos.x, pos.y);
        (shore - pos).normalize_or(flag_dir)
    } else {
        let lookahead = avoidance_lookahead(vehicle.speed());
        if path_is_dry(terrain, pos, flag_dir, lookahead) {
            flag_dir
        } else {
            // Water blocks the direct line to the flag. Fan out from the way
            // the car is *already pointing* - not from the bearing to the
            // flag - and commit to the smallest deviation that stays dry.
            //
            // Fanning from the flag bearing instead seems more direct, but
            // that bearing swings around fast as the car closes in, so the
            // smallest clear deviation it finds can flip from a gentle nudge
            // to a near U-turn one physics step apart. A car doing 15 m/s
            // cannot act on that in the distance left before the water - it
            // just carries on mostly forward under its own momentum and ends
            // up in the lake anyway. Current heading barely moves step to
            // step, so anchoring here keeps every correction a small,
            // physically achievable nudge from whatever the car is already
            // doing, and the chosen heading rotates smoothly as the car
            // actually turns into it, which is what skirts the shore instead
            // of beaching on it.
            //
            // Ties are broken towards whichever side the flag is on, so the
            // detour still drifts back towards the flag rather than away.
            //
            // A lake wide enough that nothing in the fan gets fully clear
            // (a shoreline running the whole width of the search, rather than
            // a headland poking into the direct line) used to fall back to
            // aiming straight at the flag - which is exactly the direction
            // already known to be wet. Tracking the *distance* each candidate
            // stays dry, not just whether it fully clears, means that even
            // then the car turns to nose along whichever heading buys it the
            // most room, instead of driving flat out into the water it
            // cannot get around.
            let facing_angle = facing.y.atan2(facing.x);
            let side = (facing.x * flag_dir.y - facing.y * flag_dir.x).signum();
            let side = if side == 0.0 { 1.0 } else { side };

            let mut chosen = facing;
            let mut best = clear_distance(terrain, pos, facing, lookahead);
            'search: for &magnitude in &AVOIDANCE_MAGNITUDES {
                for offset in [side * magnitude, -side * magnitude] {
                    let angle = facing_angle + offset;
                    let candidate = Vec2::new(angle.cos(), angle.sin());
                    let clear = clear_distance(terrain, pos, candidate, lookahead);
                    if clear > best {
                        best = clear;
                        chosen = candidate;
                    }
                    if clear >= lookahead {
                        break 'search;
                    }
                }
            }
            chosen
        }
    };

    // Signed angle from where we are pointing to where we want to go, positive
    // when the target direction is off to the right.
    let error = (facing.x * desired.y - facing.y * desired.x)
        .atan2(facing.x * desired.x + facing.y * desired.y);
    let steer = (error * 2.0).clamp(-1.0, 1.0);

    // On a jump's run-up, commit: flat out, whatever the bend past it, or
    // the car drops short into the river.
    let committed = terrain.structures().before_jump(pos, JUMP_COMMIT);

    // On the road, brake for a bend ahead until the car is at a speed it can
    // take it at.
    let too_fast = !committed
        && guide
            .as_ref()
            .is_some_and(|guide| vehicle.speed() > safe_speed(&guide.turns, pace));

    // Back off the power when pointing well away from the flag, so the car can
    // actually turn instead of understeering past it.
    let throttle = if committed {
        1.0
    } else if too_fast {
        -0.6
    } else if error.abs() > 1.2 && vehicle.speed() > 14.0 {
        -0.4
    } else if lift < 0.35 {
        -0.3
    } else {
        lift
    };

    // Airborne, the steering axis becomes roll - so let go of it, or the
    // autopilot barrel-rolls itself on every jump.
    let airborne = vehicle.airborne();

    // Boost on the straights: only when pointing more or less at the flag.
    Controls {
        throttle,
        steer: if airborne { 0.0 } else { steer },
        handbrake: false,
        air_pitch: 0.0,
        boost: !airborne && (committed || (!too_fast && error.abs() < 0.4 && lift >= 1.0)),
    }
}
