mod english;
mod french;
mod german;
mod italian;
mod polish;
mod portuguese;
mod russian;
mod spanish;
mod ukrainian;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    English,
    Russian,
    Ukrainian,
    German,
    French,
    Spanish,
    Italian,
    Portuguese,
    Polish,
}

impl Language {
    /// Languages with their locale code and native name.
    pub const ALL: [(Self, &str, &str); 9] = [
        (Self::English, "en", "English"),
        (Self::Russian, "ru", "Русский"),
        (Self::Ukrainian, "uk", "Українська"),
        (Self::German, "de", "Deutsch"),
        (Self::French, "fr", "Français"),
        (Self::Spanish, "es", "Español"),
        (Self::Italian, "it", "Italiano"),
        (Self::Portuguese, "pt", "Português"),
        (Self::Polish, "pl", "Polski"),
    ];

    pub fn detect() -> Self {
        Self::from_locale(&sys_locale::get_locale().unwrap_or_default())
    }

    fn from_locale(locale: &str) -> Self {
        let code = locale.split(['-', '_']).next().unwrap_or_default();
        Self::ALL
            .iter()
            .find(|(_, known, _)| *known == code)
            .map_or(Self::English, |(language, ..)| *language)
    }

    pub fn native_name(self) -> &'static str {
        Self::ALL.iter().find(|(language, ..)| *language == self).map_or("", |(.., name)| name)
    }

    pub fn text(self) -> &'static Text {
        match self {
            Self::English => &english::TEXT,
            Self::Russian => &russian::TEXT,
            Self::Ukrainian => &ukrainian::TEXT,
            Self::German => &german::TEXT,
            Self::French => &french::TEXT,
            Self::Spanish => &spanish::TEXT,
            Self::Italian => &italian::TEXT,
            Self::Portuguese => &portuguese::TEXT,
            Self::Polish => &polish::TEXT,
        }
    }
}

/// Some texts are only shown on certain systems.
#[allow(dead_code)]
pub struct Text {
    pub add_sounds: &'static str,
    pub add_link: &'static str,
    pub link_title: &'static str,
    pub link_hint: &'static str,
    pub listen: &'static str,
    pub downloading: &'static str,
    pub starter_category: &'static str,
    pub starter_sounds: &'static str,
    pub settings: &'static str,
    pub search: &'static str,
    pub all_sounds: &'static str,
    pub new_category: &'static str,
    pub no_category: &'static str,
    pub delete_category: &'static str,
    pub empty_title: &'static str,
    pub empty_hint: &'static str,
    pub nothing_found: &'static str,
    pub drop_here: &'static str,
    pub everyone: &'static str,
    pub only_me: &'static str,
    pub only_others: &'static str,
    pub play_for: &'static str,
    pub edit: &'static str,
    pub view: &'static str,
    pub tiles: &'static str,
    pub compact_tiles: &'static str,
    pub table: &'static str,
    pub length: &'static str,
    pub pin: &'static str,
    pub unpin: &'static str,
    pub color: &'static str,
    pub remove: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub volume: &'static str,
    pub hotkey: &'static str,
    pub assign: &'static str,
    pub clear: &'static str,
    pub save: &'static str,
    pub cancel: &'static str,
    pub close: &'static str,
    pub press_keys: &'static str,
    pub needs_modifier: &'static str,
    pub previous: &'static str,
    pub next: &'static str,
    pub play: &'static str,
    pub pause: &'static str,
    pub stop: &'static str,
    pub repeat: &'static str,
    pub monitor_volume: &'static str,
    pub others_volume: &'static str,
    pub mic_volume: &'static str,
    pub mute_mic: &'static str,
    pub unmute_mic: &'static str,
    pub audio: &'static str,
    pub speakers: &'static str,
    pub system_default: &'static str,
    pub virtual_mic: &'static str,
    pub automatic: &'static str,
    pub off: &'static str,
    pub microphone: &'static str,
    pub mix_mic: &'static str,
    pub connect: &'static str,
    pub disconnect: &'static str,
    pub please_wait: &'static str,
    pub not_connected: &'static str,
    pub effect_hint: &'static str,
    pub effect_ready: &'static str,
    pub effect_blocked: &'static str,
    pub allow_unsigned: &'static str,
    pub refresh: &'static str,
    pub behaviour: &'static str,
    pub overlap: &'static str,
    pub hotkeys_enabled: &'static str,
    pub hotkeys: &'static str,
    pub language: &'static str,
    pub no_cable: &'static str,
    pub how_to_install: &'static str,
    pub choose_in_chat: &'static str,
    pub hotkey_refused: &'static str,
    pub no_output: &'static str,
    pub library_broken: &'static str,
    pub save_failed: &'static str,
    pub updates: &'static str,
    pub check_updates: &'static str,
    pub checking: &'static str,
    pub up_to_date: &'static str,
    pub update_available: &'static str,
    pub install_update: &'static str,
    pub auto_update: &'static str,
    pub update_ready: &'static str,
    pub restart: &'static str,
    pub import_soundpad: &'static str,
    pub import_missing: &'static str,
    pub import_nothing: &'static str,
    pub open_page: &'static str,
}

#[cfg(test)]
mod tests {
    use super::Language;

    #[test]
    fn picks_the_language_of_the_system() {
        assert_eq!(Language::from_locale("de-AT"), Language::German);
        assert_eq!(Language::from_locale("pt_BR.UTF-8"), Language::Portuguese);
        assert_eq!(Language::from_locale("ja-JP"), Language::English);
        assert_eq!(Language::from_locale(""), Language::English);
    }
}
