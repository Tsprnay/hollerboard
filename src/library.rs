use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use global_hotkey::hotkey::HotKey;
use serde::{Deserialize, Serialize};

use crate::{audio::engine::Route, i18n::Language};

/// Red, green and blue.
pub type Color = [u8; 3];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub seconds: f32,
    #[serde(default = "full")]
    pub gain: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<HotKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Category {
    pub id: u64,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VirtualOutput {
    #[default]
    Auto,
    Off,
    Device(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    #[default]
    Tiles,
    Compact,
    Table,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub view: View,
    pub route: Route,
    pub overlap: bool,
    pub auto_update: bool,
    pub looped: bool,
    pub hotkeys_enabled: bool,
    pub monitor_volume: f32,
    pub virtual_mic_volume: f32,
    pub mic_gain: f32,
    pub mic_enabled: bool,
    pub virtual_output: VirtualOutput,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor_device: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mic_device: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_hotkey: Option<HotKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_hotkey: Option<HotKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mute_hotkey: Option<HotKey>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::detect(),
            view: View::Tiles,
            route: Route::Everyone,
            overlap: false,
            auto_update: false,
            looped: false,
            hotkeys_enabled: true,
            monitor_volume: 0.6,
            virtual_mic_volume: 0.8,
            mic_gain: 1.0,
            mic_enabled: true,
            virtual_output: VirtualOutput::Auto,
            monitor_device: None,
            mic_device: None,
            stop_hotkey: None,
            pause_hotkey: None,
            mute_hotkey: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub settings: Settings,
    pub categories: Vec<Category>,
    pub clips: Vec<Clip>,
}

fn full() -> f32 {
    1.0
}

impl Library {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("cannot parse {}", path.display()))
    }

    /// Writes to a temporary file first, so a crash cannot leave a half-written library.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary = path.with_extension("toml.tmp");
        fs::write(&temporary, toml::to_string_pretty(self)?)?;
        fs::rename(&temporary, path).with_context(|| format!("cannot write {}", path.display()))
    }

    pub fn clip(&self, id: u64) -> Option<&Clip> {
        self.clips.iter().find(|clip| clip.id == id)
    }

    pub fn clip_mut(&mut self, id: u64) -> Option<&mut Clip> {
        self.clips.iter_mut().find(|clip| clip.id == id)
    }

    fn next_id(&self) -> u64 {
        let clips = self.clips.iter().map(|clip| clip.id);
        let categories = self.categories.iter().map(|category| category.id);
        clips.chain(categories).max().unwrap_or(0) + 1
    }

    /// Returns `None` if the file is already in the library.
    pub fn add_clip(&mut self, path: PathBuf, category: Option<u64>) -> Option<u64> {
        if self.clips.iter().any(|clip| clip.path == path) {
            return None;
        }
        let id = self.next_id();
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        self.clips.push(Clip {
            id,
            name,
            path,
            seconds: 0.0,
            gain: 1.0,
            category,
            hotkey: None,
            color: None,
            pinned: false,
        });
        Some(id)
    }

    pub fn add_category(&mut self, name: &str) -> u64 {
        let id = self.next_id();
        self.categories.push(Category { id, name: name.to_owned() });
        id
    }

    pub fn remove_category(&mut self, id: u64) {
        self.categories.retain(|category| category.id != id);
        for clip in &mut self.clips {
            clip.category = clip.category.filter(|&category| category != id);
        }
    }

    pub fn uses_hotkey(&self, hotkey: HotKey) -> bool {
        let settings = &self.settings;
        [settings.stop_hotkey, settings.pause_hotkey, settings.mute_hotkey]
            .into_iter()
            .chain(self.clips.iter().map(|clip| clip.hotkey))
            .any(|used| used == Some(hotkey))
    }

    /// Takes a hotkey away from whatever uses it now.
    pub fn release_hotkey(&mut self, hotkey: HotKey) {
        let settings = &mut self.settings;
        let actions = [&mut settings.stop_hotkey, &mut settings.pause_hotkey, &mut settings.mute_hotkey];
        for slot in actions.into_iter().chain(self.clips.iter_mut().map(|clip| &mut clip.hotkey)) {
            if *slot == Some(hotkey) {
                *slot = None;
            }
        }
    }

    /// Pinned clips come first.
    pub fn filter(&self, category: Option<u64>, query: &str) -> Vec<u64> {
        let query = query.trim().to_lowercase();
        let mut clips: Vec<&Clip> = self
            .clips
            .iter()
            .filter(|clip| category.is_none() || clip.category == category)
            .filter(|clip| clip.name.to_lowercase().contains(&query))
            .collect();
        clips.sort_by_key(|clip| !clip.pinned);
        clips.into_iter().map(|clip| clip.id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Library {
        let mut library = Library::default();
        let memes = library.add_category("Memes");
        library.add_clip("sounds/Airhorn.mp3".into(), Some(memes)).unwrap();
        library.add_clip("sounds/Тишина.wav".into(), None).unwrap();
        library
    }

    #[test]
    fn survives_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/library.toml");
        let mut library = sample();
        library.clips[0].hotkey = Some("control+Numpad4".parse().unwrap());
        library.clips[0].color = Some([229, 72, 77]);
        library.clips[1].pinned = true;
        library.settings.view = View::Table;
        library.settings.stop_hotkey = Some("F9".parse().unwrap());
        library.settings.virtual_output = VirtualOutput::Device("wasapi:abc".into());

        library.save(&path).unwrap();
        library.save(&path).unwrap();

        assert_eq!(Library::load(&path).unwrap(), library);
    }

    #[test]
    fn missing_file_gives_an_empty_library() {
        let library = Library::load(Path::new("does/not/exist.toml")).unwrap();
        assert!(library.clips.is_empty());
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let text = "[[clips]]\nid = 3\nname = \"a\"\npath = \"a.mp3\"\n";
        let library: Library = toml::from_str(text).unwrap();
        assert_eq!(library.clips[0].gain, 1.0);
        assert!(library.settings.hotkeys_enabled);
    }

    #[test]
    fn broken_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.toml");
        fs::write(&path, "clips = 12").unwrap();
        assert!(Library::load(&path).is_err());
    }

    #[test]
    fn ids_are_unique_and_duplicates_are_skipped() {
        let mut library = sample();
        assert_eq!(library.add_clip("sounds/Airhorn.mp3".into(), None), None);
        let mut ids: Vec<u64> = library.clips.iter().map(|clip| clip.id).collect();
        ids.extend(library.categories.iter().map(|category| category.id));
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 3);
    }

    #[test]
    fn filters_by_category_and_name() {
        let library = sample();
        let memes = library.categories[0].id;
        assert_eq!(library.filter(None, "").len(), 2);
        assert_eq!(library.filter(Some(memes), "").len(), 1);
        assert_eq!(library.filter(None, "ТИШ"), vec![library.clips[1].id]);
        assert!(library.filter(Some(memes), "тиш").is_empty());
    }

    #[test]
    fn pinned_clips_come_first_in_their_order() {
        let mut library = sample();
        library.add_clip("sounds/Boing.wav".into(), None).unwrap();
        let ids: Vec<u64> = library.clips.iter().map(|clip| clip.id).collect();
        library.clips[1].pinned = true;
        library.clips[2].pinned = true;
        assert_eq!(library.filter(None, ""), vec![ids[1], ids[2], ids[0]]);
        assert_eq!(library.filter(None, "horn"), vec![ids[0]]);
    }

    #[test]
    fn removing_a_category_keeps_its_clips() {
        let mut library = sample();
        library.remove_category(library.categories[0].id);
        assert_eq!(library.clips.len(), 2);
        assert!(library.clips.iter().all(|clip| clip.category.is_none()));
    }

    #[test]
    fn a_hotkey_has_one_owner() {
        let mut library = sample();
        let key: HotKey = "F5".parse().unwrap();
        library.clips[1].hotkey = Some(key);
        library.settings.pause_hotkey = Some(key);
        library.release_hotkey(key);
        assert!(library.clips[1].hotkey.is_none());
        assert!(library.settings.pause_hotkey.is_none());
    }
}
