use std::sync::mpsc::{Receiver, channel};

use eframe::egui;
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, Modifiers},
};

pub use global_hotkey::hotkey::HotKey;

use crate::library::Library;

const NUMPAD: [Code; 15] = [
    Code::Numpad0,
    Code::Numpad1,
    Code::Numpad2,
    Code::Numpad3,
    Code::Numpad4,
    Code::Numpad5,
    Code::Numpad6,
    Code::Numpad7,
    Code::Numpad8,
    Code::Numpad9,
    Code::NumpadAdd,
    Code::NumpadSubtract,
    Code::NumpadMultiply,
    Code::NumpadDivide,
    Code::NumpadDecimal,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Play(u64),
    Stop,
    Pause,
    Mute,
}

pub enum Pressed {
    Action(Action),
    Captured(HotKey),
}

pub struct Hotkeys {
    manager: Option<GlobalHotKeyManager>,
    events: Receiver<u32>,
    bound: Vec<(HotKey, Action)>,
    /// Numpad keys registered while the user picks a shortcut. egui reports
    /// them as ordinary digits, so they are caught at the system level.
    capture: Vec<HotKey>,
}

impl Hotkeys {
    pub fn new(ctx: &egui::Context) -> Self {
        let (sender, events) = channel();
        let ctx = ctx.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state() == HotKeyState::Pressed {
                let _ = sender.send(event.id());
                ctx.request_repaint();
            }
        }));
        Self { manager: GlobalHotKeyManager::new().ok(), events, bound: Vec::new(), capture: Vec::new() }
    }

    /// Registers the shortcuts of a library and returns those the system refused.
    pub fn bind(&mut self, library: &Library) -> Vec<HotKey> {
        self.clear();
        if !library.settings.hotkeys_enabled {
            return Vec::new();
        }
        let mut refused = Vec::new();
        for (hotkey, action) in wanted(library) {
            match self.manager.as_ref().map(|manager| manager.register(hotkey)) {
                Some(Ok(())) => self.bound.push((hotkey, action)),
                _ => refused.push(hotkey),
            }
        }
        refused
    }

    pub fn begin_capture(&mut self) {
        self.clear();
        let Some(manager) = &self.manager else { return };
        for modifiers in [Modifiers::empty(), Modifiers::CONTROL, Modifiers::ALT] {
            for code in NUMPAD {
                let hotkey = HotKey::new(Some(modifiers), code);
                if manager.register(hotkey).is_ok() {
                    self.capture.push(hotkey);
                }
            }
        }
    }

    fn clear(&mut self) {
        if let Some(manager) = &self.manager {
            for hotkey in self.bound.iter().map(|(hotkey, _)| hotkey).chain(&self.capture) {
                let _ = manager.unregister(*hotkey);
            }
        }
        self.bound.clear();
        self.capture.clear();
    }

    pub fn poll(&self) -> Option<Pressed> {
        while let Ok(id) = self.events.try_recv() {
            if let Some((_, action)) = self.bound.iter().find(|(hotkey, _)| hotkey.id() == id) {
                return Some(Pressed::Action(*action));
            }
            if let Some(hotkey) = self.capture.iter().find(|hotkey| hotkey.id() == id) {
                return Some(Pressed::Captured(*hotkey));
            }
        }
        None
    }
}

fn wanted(library: &Library) -> Vec<(HotKey, Action)> {
    let settings = &library.settings;
    [
        (settings.stop_hotkey, Action::Stop),
        (settings.pause_hotkey, Action::Pause),
        (settings.mute_hotkey, Action::Mute),
    ]
    .into_iter()
    .chain(library.clips.iter().map(|clip| (clip.hotkey, Action::Play(clip.id))))
    .filter_map(|(hotkey, action)| Some((hotkey?, action)))
    .collect()
}

pub enum Capture {
    Waiting,
    Cancelled,
    /// A system-wide shortcut on this key would make it impossible to type.
    NeedsModifier,
    Done(HotKey),
}

pub fn read_capture(input: &egui::InputState) -> Capture {
    for event in &input.events {
        let egui::Event::Key { key, physical_key, pressed: true, modifiers, .. } = event else { continue };
        if *key == egui::Key::Escape {
            return Capture::Cancelled;
        }
        let Some(code) = code_of(physical_key.unwrap_or(*key)) else { continue };
        let modifiers = modifiers_of(*modifiers);
        let is_function_key = code.to_string().strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok());
        if !is_function_key && !modifiers.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META) {
            return Capture::NeedsModifier;
        }
        return Capture::Done(HotKey::new(Some(modifiers), code));
    }
    Capture::Waiting
}

fn modifiers_of(modifiers: egui::Modifiers) -> Modifiers {
    let mut result = Modifiers::empty();
    result.set(Modifiers::CONTROL, modifiers.ctrl);
    result.set(Modifiers::ALT, modifiers.alt);
    result.set(Modifiers::SHIFT, modifiers.shift);
    result.set(Modifiers::META, modifiers.mac_cmd);
    result
}

fn code_of(key: egui::Key) -> Option<Code> {
    use egui::Key;
    let code = match key {
        Key::ArrowUp => Code::ArrowUp,
        Key::ArrowDown => Code::ArrowDown,
        Key::ArrowLeft => Code::ArrowLeft,
        Key::ArrowRight => Code::ArrowRight,
        Key::Space => Code::Space,
        Key::Enter => Code::Enter,
        Key::Insert => Code::Insert,
        Key::Delete => Code::Delete,
        Key::Home => Code::Home,
        Key::End => Code::End,
        Key::PageUp => Code::PageUp,
        Key::PageDown => Code::PageDown,
        Key::Minus => Code::Minus,
        Key::Equals => Code::Equal,
        Key::Comma => Code::Comma,
        Key::Period => Code::Period,
        Key::Slash => Code::Slash,
        Key::Backslash => Code::Backslash,
        Key::Semicolon => Code::Semicolon,
        Key::Quote => Code::Quote,
        Key::OpenBracket => Code::BracketLeft,
        Key::CloseBracket => Code::BracketRight,
        Key::Backtick => Code::Backquote,
        _ => {
            let name = key.name();
            let text = match name.as_bytes() {
                [b'A'..=b'Z'] => format!("Key{name}"),
                [b'0'..=b'9'] => format!("Digit{name}"),
                [b'F', b'0'..=b'9', ..] => name.to_owned(),
                _ => return None,
            };
            return text.parse().ok();
        }
    };
    Some(code)
}

pub fn label(hotkey: HotKey) -> String {
    let names = [
        (Modifiers::CONTROL, "Ctrl"),
        (Modifiers::ALT, "Alt"),
        (Modifiers::SHIFT, "Shift"),
        (Modifiers::META, if cfg!(target_os = "macos") { "Cmd" } else { "Win" }),
    ];
    let mut parts: Vec<String> = names
        .into_iter()
        .filter(|(modifier, _)| hotkey.mods.contains(*modifier))
        .map(|(_, name)| name.to_owned())
        .collect();
    let code = hotkey.key.to_string();
    parts.push(match hotkey.key {
        Code::NumpadAdd => "Num +".into(),
        Code::NumpadSubtract => "Num -".into(),
        Code::NumpadMultiply => "Num *".into(),
        Code::NumpadDivide => "Num /".into(),
        Code::NumpadDecimal => "Num .".into(),
        Code::Minus => "-".into(),
        Code::Equal => "=".into(),
        Code::Comma => ",".into(),
        Code::Period => ".".into(),
        Code::Slash => "/".into(),
        Code::Backslash => "\\".into(),
        Code::Semicolon => ";".into(),
        Code::Quote => "'".into(),
        Code::BracketLeft => "[".into(),
        Code::BracketRight => "]".into(),
        Code::Backquote => "`".into(),
        _ => match code.strip_prefix("Numpad") {
            Some(rest) => format!("Num {rest}"),
            None => code.trim_start_matches("Key").trim_start_matches("Digit").to_owned(),
        },
    });
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: egui::Key, modifiers: egui::Modifiers) -> Capture {
        let mut input = egui::InputState::default();
        input.events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        });
        read_capture(&input)
    }

    #[test]
    fn labels_are_readable() {
        assert_eq!(label("shift+control+KeyA".parse().unwrap()), "Ctrl+Shift+A");
        assert_eq!(label("alt+Digit3".parse().unwrap()), "Alt+3");
        assert_eq!(label("Numpad7".parse().unwrap()), "Num 7");
        assert_eq!(label("control+NumpadAdd".parse().unwrap()), "Ctrl+Num +");
        assert_eq!(label("F12".parse().unwrap()), "F12");
        assert_eq!(label("alt+BracketRight".parse().unwrap()), "Alt+]");
    }

    #[test]
    fn plain_letters_need_a_modifier() {
        assert!(matches!(press(egui::Key::A, egui::Modifiers::NONE), Capture::NeedsModifier));
        assert!(matches!(press(egui::Key::A, egui::Modifiers::SHIFT), Capture::NeedsModifier));
        assert!(
            matches!(press(egui::Key::F5, egui::Modifiers::NONE), Capture::Done(key) if key.key == Code::F5)
        );
        assert!(
            matches!(press(egui::Key::A, egui::Modifiers::CTRL), Capture::Done(key) if key.key == Code::KeyA)
        );
        assert!(matches!(press(egui::Key::Escape, egui::Modifiers::NONE), Capture::Cancelled));
    }

    #[test]
    fn collects_clip_and_global_shortcuts() {
        let mut library = Library::default();
        let id = library.add_clip("a.mp3".into(), None).unwrap();
        library.add_clip("b.mp3".into(), None).unwrap();
        library.clip_mut(id).unwrap().hotkey = Some("F1".parse().unwrap());
        library.settings.stop_hotkey = Some("F2".parse().unwrap());
        let actions: Vec<Action> = wanted(&library).into_iter().map(|(_, action)| action).collect();
        assert_eq!(actions, [Action::Stop, Action::Play(id)]);
    }
}
