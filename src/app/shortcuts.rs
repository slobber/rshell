use eframe::egui::{self, Key, Modifiers};

use crate::domain::ShortcutAction;

pub(crate) enum CapturedBinding {
    Binding(String),
    Cancel,
}

pub(crate) fn parse_binding(binding: &str) -> Option<(Modifiers, Key)> {
    let binding = binding.trim();
    if binding.is_empty() {
        return None;
    }
    let mut modifiers = Modifiers::default();
    let mut key = None;
    for part in binding.split('+') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" | "super" => modifiers.command = true,
            "shift" => modifiers.shift = true,
            "alt" | "option" => modifiers.alt = true,
            _ => key = Key::from_name(part),
        }
    }
    key.map(|key| (modifiers, key))
}

pub(crate) fn format_binding(modifiers: Modifiers, key: Key) -> String {
    let mut parts = Vec::new();
    if modifiers.command || modifiers.ctrl {
        parts.push("Ctrl");
    }
    if modifiers.alt {
        parts.push("Alt");
    }
    if modifiers.shift {
        parts.push("Shift");
    }
    parts.push(key.name());
    parts.join("+")
}

pub(crate) fn capture_key(ctx: &egui::Context) -> Option<CapturedBinding> {
    ctx.input_mut(|input| {
        let mut captured = None;
        input.events.retain(|event| match event {
            egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } => {
                if is_modifier_key(*key) {
                    return true;
                }
                captured = Some(if *key == Key::Escape {
                    CapturedBinding::Cancel
                } else {
                    CapturedBinding::Binding(format_binding(*modifiers, *key))
                });
                false
            }
            egui::Event::Copy => {
                captured = Some(CapturedBinding::Binding("Ctrl+C".to_owned()));
                false
            }
            egui::Event::Cut => {
                captured = Some(CapturedBinding::Binding("Ctrl+X".to_owned()));
                false
            }
            egui::Event::Paste(_) => {
                captured = Some(CapturedBinding::Binding("Ctrl+V".to_owned()));
                false
            }
            egui::Event::Text(_) | egui::Event::Ime(egui::ImeEvent::Commit(_)) => false,
            _ => true,
        });
        captured
    })
}

pub(crate) fn apply_captured(
    bindings: &mut crate::domain::ShortcutBindings,
    action: ShortcutAction,
    captured: &CapturedBinding,
) {
    let CapturedBinding::Binding(binding) = captured else {
        return;
    };
    for other in ShortcutAction::ALL {
        if other != action && bindings.get(other) == binding {
            bindings.set(other, String::new());
        }
    }
    bindings.set(action, binding.clone());
}

fn is_modifier_key(key: Key) -> bool {
    matches!(
        key,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
            | Key::Fn
    )
}

#[cfg(test)]
mod tests {
    use super::{format_binding, parse_binding};
    use eframe::egui::{Key, Modifiers};

    #[test]
    fn bindings_round_trip() {
        for binding in [
            "Ctrl+T",
            "Ctrl+Shift+S",
            "Ctrl+Tab",
            "Ctrl+Shift+Tab",
            "Ctrl+Shift+F",
            "Ctrl+P",
            "Ctrl+Shift+R",
        ] {
            let (modifiers, key) = parse_binding(binding).expect("binding should parse");
            assert_eq!(format_binding(modifiers, key), binding);
        }
    }

    #[test]
    fn bindings_treat_ctrl_as_command() {
        let (modifiers, key) = parse_binding("Ctrl+Shift+S").expect("binding should parse");
        assert!(modifiers.command);
        assert!(modifiers.shift);
        assert_eq!(key, Key::S);

        let (modifiers, _) = parse_binding("Alt+1").expect("binding should parse");
        assert_eq!(modifiers, Modifiers::ALT);
    }

    #[test]
    fn empty_bindings_do_not_parse() {
        assert!(parse_binding("").is_none());
        assert!(parse_binding("   ").is_none());
        assert!(parse_binding("Ctrl+NotAKey").is_none());
    }
}
