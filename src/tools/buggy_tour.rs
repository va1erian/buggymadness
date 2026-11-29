//! `--buggy-tour`: close-up screenshots of the player's buggy from all round,
//! for judging the model by eye.

use macroquad::window::gl_set_drawcall_buffer_capacity;

use super::*;
use crate::game::{load_fonts, Game};
use crate::{MAX_BATCH_INDICES, MAX_BATCH_VERTICES, MAX_FRAME_TIME};

/// One framing: the eye and the point looked at, both in the car's own frame
/// (x right, y up, forward -z), a steering angle to hold for the shot, and
/// whether to light the boost.
struct Shot {
    label: &'static str,
    eye: Vec3,
    look: Vec3,
    steer: f32,
    boost: bool,
}

const SHOTS: &[Shot] = &[
    Shot {
        label: "chase",
        eye: Vec3::new(0.0, 2.6, 7.5),
        look: Vec3::new(0.0, 0.5, -2.0),
        steer: 0.0,
        boost: false,
    },
    Shot {
        label: "rear_quarter",
        eye: Vec3::new(3.2, 1.6, 4.0),
        look: Vec3::new(0.0, 0.4, 0.0),
        steer: 0.0,
        boost: false,
    },
    Shot {
        label: "side",
        eye: Vec3::new(5.5, 0.9, 0.0),
        look: Vec3::new(0.0, 0.3, 0.0),
        steer: 0.0,
        boost: false,
    },
    Shot {
        label: "front_quarter",
        eye: Vec3::new(-3.0, 1.4, -4.2),
        look: Vec3::new(0.0, 0.4, 0.0),
        steer: 0.35,
        boost: false,
    },
    Shot {
        label: "front_wheel",
        eye: Vec3::new(2.2, 0.5, -2.6),
        look: Vec3::new(0.9, -0.1, -1.4),
        steer: 0.35,
        boost: false,
    },
    Shot {
        label: "rear_low",
        eye: Vec3::new(-1.2, 0.3, 4.0),
        look: Vec3::new(0.0, 0.3, 0.8),
        steer: 0.0,
        boost: true,
    },
    Shot {
        label: "above",
        eye: Vec3::new(1.5, 4.5, 2.0),
        look: Vec3::new(0.0, 0.4, 0.0),
        steer: 0.0,
        boost: false,
    },
];

pub(crate) async fn buggy_tour(seed: u64) {
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);
    let fonts = load_fonts().await;
    let mut game = Game::new(seed, fonts);
    game.start_race(seed, false);
    game.noclip = true;

    // Let the car settle onto its springs before framing it.
    game.free_cam.position = game.vehicle.pos + game.vehicle.rot * Vec3::new(0.0, 2.0, 8.0);
    game.chunks
        .prime(&game.terrain, game.free_cam.position, game.sun());
    for _ in 0..90 {
        let dt = get_frame_time().min(MAX_FRAME_TIME);
        game.update(dt);
        game.draw();
        next_frame().await;
    }

    println!("buggy-tour: seed {seed}, {} shots", SHOTS.len());
    for shot in SHOTS {
        for frame in 0..12 {
            let dt = get_frame_time().min(MAX_FRAME_TIME);
            game.update(dt);
            let (pos, rot) = (game.vehicle.pos, game.vehicle.rot);
            let eye = pos + rot * shot.eye;
            game.free_cam.position = eye;
            game.free_cam.look_towards(pos + rot * shot.look);
            game.vehicle.steer_angle = shot.steer;
            game.vehicle.boosting = shot.boost;
            game.draw();
            if frame == 11 {
                save_screenshot(
                    &format!("buggy_{}", shot.label),
                    eye,
                    game.free_cam.forward(),
                );
            }
            next_frame().await;
        }
    }
}
