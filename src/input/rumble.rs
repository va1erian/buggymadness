//! Short force-feedback pulses on the active gamepad, best-effort.

use gilrs::ff::{BaseEffect, BaseEffectType, EffectBuilder, Repeat, Replay, Ticks};
use gilrs::{GamepadId, Gilrs};

/// The pulse being played, kept alive because dropping a gilrs effect stops it.
#[derive(Default)]
pub(super) struct Rumble {
    effect: Option<gilrs::ff::Effect>,
    /// When the current pulse ends, in seconds of game time, and how strong
    /// it is - a weaker knock while it plays is absorbed into it.
    until: f64,
    strength: f32,
}

impl Rumble {
    /// Plays a pulse of `strength` (0 to 1) for `ms` on pad `id`, unless a
    /// stronger one is already playing. Pads without force feedback, and
    /// backends that refuse, are skipped silently.
    pub(super) fn pulse(
        &mut self,
        gilrs: &mut Gilrs,
        id: GamepadId,
        strength: f32,
        ms: u32,
        now: f64,
    ) {
        let strength = strength.clamp(0.0, 1.0);
        if strength <= 0.0 || (now < self.until && strength <= self.strength) {
            return;
        }
        let supported = gilrs
            .connected_gamepad(id)
            .is_some_and(|pad| pad.is_ff_supported());
        if !supported {
            return;
        }
        let duration = Ticks::from_ms(ms.max(1));
        let magnitude = (strength * f32::from(u16::MAX)) as u16;
        let base = |kind| BaseEffect {
            kind,
            scheduling: Replay {
                play_for: duration,
                ..Default::default()
            },
            envelope: Default::default(),
        };
        let effect = EffectBuilder::new()
            .add_effect(base(BaseEffectType::Strong { magnitude }))
            .add_effect(base(BaseEffectType::Weak { magnitude }))
            .gamepads(&[id])
            .repeat(Repeat::For(duration))
            .finish(gilrs);
        if let Ok(effect) = effect {
            if effect.play().is_ok() {
                self.effect = Some(effect);
                self.until = now + f64::from(ms) / 1000.0;
                self.strength = strength;
            }
        }
    }

    /// Stops whatever is playing - the pad it was on has gone.
    pub(super) fn stop(&mut self) {
        self.effect = None;
        self.until = 0.0;
    }
}
