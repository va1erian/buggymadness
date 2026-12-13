//! On-screen help text, worded for whichever device the player last used.

use crate::input::{Action, Bindings, Device, MenuAction};

/// `[KEY] what it does` for a menu action on `device`.
fn menu(device: Device, action: MenuAction, does: &str) -> String {
    format!("[{}] {does}", action.label(device))
}

/// What `action` is bound to on `device`.
fn bound(device: Device, bindings: &Bindings, action: Action) -> String {
    match device {
        Device::Keyboard | Device::Touch => bindings.describe_keys(action),
        Device::Pad => bindings.describe_pads(action),
    }
}

/// The title screen's help, top line first: the menu controls, then the
/// driving ones.
pub(super) fn title(device: Device, bindings: &Bindings) -> Vec<String> {
    use MenuAction as M;
    // The touch keypad and buttons take this space, and say it themselves.
    if device == Device::Touch {
        return Vec::new();
    }
    let keys = |action| bound(device, bindings, action);
    let menu_line = match device {
        Device::Keyboard => format!(
            "{}    [ARROWS] pick    [PG UP / PG DN] page    [0-9] seed    {}    [O] options    {}",
            menu(device, M::Confirm, "choose"),
            menu(device, M::Alternate, "random"),
            menu(device, M::Custom, "custom"),
        ),
        Device::Pad => format!(
            "{}    [D-PAD] pick    [{} / {}] page (hold to wind)    {}    {}    {}",
            menu(device, M::Confirm, "choose"),
            M::PagePrev.label(device),
            M::PageNext.label(device),
            menu(device, M::Alternate, "random"),
            menu(device, M::Back, "options"),
            menu(device, M::Custom, "custom"),
        ),
        Device::Touch => String::new(),
    };
    let extras = match device {
        Device::Keyboard => {
            "     F1  input debug     F3  noclip     F12  free mouse     ESC  pause".to_owned()
        }
        Device::Pad | Device::Touch => format!("     {}  pause", keys(Action::Pause)),
    };
    let options = match device {
        Device::Keyboard | Device::Touch => "[O] options",
        Device::Pad => "[B] options",
    };
    vec![
        menu_line,
        format!(
            "{}  throttle      {}  brake      {}  /  {}  steer",
            keys(Action::Throttle),
            keys(Action::Brake),
            keys(Action::SteerLeft),
            keys(Action::SteerRight)
        ),
        format!(
            "{}  boost (recharges)      {}  handbrake",
            keys(Action::Boost),
            keys(Action::Handbrake)
        ),
        format!(
            "{}  respawn     {}  camera{extras}",
            keys(Action::Respawn),
            keys(Action::Camera)
        ),
        format!("every control can be rebound, keyboard or gamepad, under {options}"),
    ]
}

/// The car and time screens' footer; `last` on the time screen, whose
/// confirm races.
pub(super) fn select(device: Device, last: bool) -> String {
    use MenuAction as M;
    // The screen's buttons and arrows say it.
    if device == Device::Touch {
        return String::new();
    }
    let choose = match device {
        Device::Pad => "[D-PAD] choose".to_owned(),
        _ => format!(
            "[{} / {}] choose",
            M::Left.label(device),
            M::Right.label(device)
        ),
    };
    [
        choose,
        menu(device, M::Confirm, if last { "race" } else { "next" }),
        menu(device, M::Back, "back"),
    ]
    .join("    ")
}

/// The track screen's footer; only the way back while `waiting` for its
/// first world.
pub(super) fn track(device: Device, waiting: bool) -> String {
    use MenuAction as M;
    // The screen's buttons and arrows say it.
    if device == Device::Touch {
        return String::new();
    }
    if waiting {
        return menu(device, M::Back, "back");
    }
    let step = match device {
        Device::Pad => "[D-PAD] seed".to_owned(),
        _ => format!(
            "[{} / {}] seed",
            M::Left.label(device),
            M::Right.label(device)
        ),
    };
    [
        step,
        menu(device, M::Alternate, "random"),
        menu(device, M::Confirm, "next"),
        menu(device, M::Back, "back"),
    ]
    .join("    ")
}

/// The results screen's footer.
pub(super) fn results(device: Device) -> String {
    // The screen's buttons say it.
    if device == Device::Touch {
        return String::new();
    }
    [
        menu(device, MenuAction::Confirm, "same seed"),
        menu(device, MenuAction::Alternate, "new seed"),
        menu(device, MenuAction::Back, "menu"),
    ]
    .join("    ")
}

/// The pause menu's footer, with the shortcuts that skip the menu.
pub(super) fn pause(device: Device, bindings: &Bindings) -> String {
    if device == Device::Touch {
        return String::new();
    }
    let choose = format!(
        "[{} / {}] choose",
        MenuAction::Up.label(device),
        MenuAction::Down.label(device)
    );
    let mut parts = vec![
        choose,
        menu(device, MenuAction::Confirm, "select"),
        menu(device, MenuAction::Back, "resume"),
    ];
    if device == Device::Keyboard {
        parts.push(format!(
            "[{}] restart",
            bindings.describe_keys(Action::Respawn)
        ));
        parts.push("[M] menu".to_owned());
    }
    parts.join("    ")
}

/// The options screen's footer: how to move about, or how to finish a rebind.
pub(super) fn options(device: Device, listening: bool, pad_column: bool) -> String {
    use MenuAction as M;
    if listening {
        return if pad_column {
            "press a gamepad button, trigger or stick    [ESC] or wait 5 s to cancel".to_owned()
        } else {
            "press a key to bind it    [ESC / B] cancel".to_owned()
        };
    }
    let clear = match device {
        Device::Keyboard => "[DEL] clear".to_owned(),
        Device::Pad => menu(device, M::Alternate, "clear"),
        Device::Touch => {
            return "UP / DOWN choose    LEFT / RIGHT slot or value    OK pick    CLEAR    BACK"
                .to_owned()
        }
    };
    format!(
        "[{} / {}] choose    [{} / {}] slot or value    {}    {clear}    {}",
        M::Up.label(device),
        M::Down.label(device),
        M::Left.label(device),
        M::Right.label(device),
        menu(device, M::Confirm, "change"),
        menu(device, M::Back, "back"),
    )
}

/// The custom generation screen's help.
pub(super) fn generation(device: Device) -> String {
    use MenuAction as M;
    if device == Device::Touch {
        return "UP / DOWN choose    LEFT / RIGHT change    DEFAULT resets one    BACK".to_owned();
    }
    let default = match device {
        Device::Keyboard => "[TAB] default".to_owned(),
        _ => menu(device, M::Alternate, "default"),
    };
    format!(
        "[{} / {}] choose    [{} / {}] change    {default}    {}",
        M::Up.label(device),
        M::Down.label(device),
        M::Left.label(device),
        M::Right.label(device),
        menu(device, M::Back, "back"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_name_the_device_last_used() {
        let bindings = Bindings::default();
        assert!(track(Device::Keyboard, false).contains("[ENTER] next"));
        assert!(track(Device::Keyboard, false).contains("[TAB] random"));
        assert!(track(Device::Keyboard, false).contains("[LEFT / RIGHT] seed"));
        assert!(track(Device::Pad, false).contains("[A] next"));
        assert_eq!(track(Device::Pad, true), "[B] back");
        assert!(track(Device::Touch, false).is_empty());
        assert!(results(Device::Pad).contains("[Y] new seed"));
        assert!(pause(Device::Pad, &bindings).contains("[B] resume"));
        assert!(pause(Device::Keyboard, &bindings).contains("[R] restart"));
        let pad_title = title(Device::Pad, &bindings).join("\n");
        assert!(pad_title.contains("[LB / RB] page"));
        assert!(pad_title.contains("RT  throttle"));
        assert!(!pad_title.contains("F12"));
        assert!(!pad_title.contains("mode"), "there is only one race now");
        assert!(select(Device::Keyboard, false).contains("[ENTER] next"));
        assert!(select(Device::Pad, true).contains("[A] race"));
        assert!(select(Device::Pad, false).contains("[B] back"));
        assert!(select(Device::Touch, true).is_empty());
        let key_title = title(Device::Keyboard, &bindings).join("\n");
        assert!(key_title.contains("W / Z / UP  throttle"));
    }

    #[test]
    fn a_pad_rebind_is_waited_for_with_the_right_prompt() {
        assert!(options(Device::Pad, true, true).contains("gamepad"));
        assert!(options(Device::Pad, true, false).contains("key"));
        assert!(options(Device::Pad, false, false).contains("[Y] clear"));
    }
}
