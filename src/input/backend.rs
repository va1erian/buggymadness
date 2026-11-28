//! The desktop gamepad backend: the first connected pad, through gilrs.

use std::collections::VecDeque;

use gilrs::{EventType, GamepadId, Gilrs};
use macroquad::time::get_time;

use super::rumble::Rumble;
use super::{PadEvent, PadInput, PadPoll};

pub(super) struct Backend {
    /// `None` when no gamepad backend works on this machine - the game is
    /// keyboard-only then, not broken.
    gilrs: Option<Gilrs>,
    /// The pad being read, while one is connected.
    pad: Option<GamepadId>,
    rumble: Rumble,
}

impl Backend {
    pub(super) fn new() -> Self {
        Self {
            gilrs: Gilrs::new().ok(),
            pad: None,
            rumble: Rumble::default(),
        }
    }

    /// Fills `values` (in [`PadInput::ALL`] order) from the pad being read,
    /// and queues pads coming and going onto `events`.
    pub(super) fn poll(
        &mut self,
        values: &mut [f32; PadInput::ALL.len()],
        events: &mut VecDeque<PadEvent>,
    ) -> PadPoll {
        let Some(gilrs) = &mut self.gilrs else {
            return PadPoll::default();
        };
        // Draining the event queue is what keeps gilrs's per-pad state
        // current; the comings and goings are kept for a banner.
        while let Some(event) = gilrs.next_event() {
            let name = || gilrs.gamepad(event.id).name().to_owned();
            match event.event {
                EventType::Connected => events.push_back(PadEvent::Connected(name())),
                EventType::Disconnected => {
                    let active = self.pad == Some(event.id);
                    if active {
                        self.rumble.stop();
                    }
                    events.push_back(PadEvent::Disconnected {
                        name: name(),
                        active,
                    });
                }
                _ => {}
            }
        }
        let gamepad = gilrs
            .gamepads()
            .find(|(_, pad)| pad.is_connected())
            .map(|(id, _)| id);
        let switched = gamepad != self.pad;
        self.pad = gamepad;
        if let Some(id) = self.pad {
            let gamepad = gilrs.gamepad(id);
            for (value, input) in values.iter_mut().zip(PadInput::ALL) {
                *value = input.value(&gamepad);
            }
        }
        PadPoll {
            connected: self.pad.is_some(),
            switched,
        }
    }

    /// A short force-feedback pulse on the pad being read.
    pub(super) fn rumble(&mut self, strength: f32, ms: u32) {
        if let (Some(gilrs), Some(id)) = (&mut self.gilrs, self.pad) {
            self.rumble.pulse(gilrs, id, strength, ms, get_time());
        }
    }

    /// The name of the gamepad being read, if one is connected.
    pub(super) fn pad_name(&self) -> Option<String> {
        let (gilrs, id) = (self.gilrs.as_ref()?, self.pad?);
        Some(gilrs.gamepad(id).name().to_owned())
    }
}
