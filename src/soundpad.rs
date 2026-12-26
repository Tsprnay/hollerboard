//! Reads the sound list that Soundpad keeps for its user.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use roxmltree::{Document, Node};

use crate::library::Library;

pub const EXTENSION: &str = "spl";

pub struct SoundList {
    sounds: Vec<Sound>,
}

struct Sound {
    path: PathBuf,
    title: String,
    category: Option<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Imported {
    pub clips: Vec<(u64, PathBuf)>,
    pub missing: Vec<String>,
}

pub fn default_path() -> Option<PathBuf> {
    let path = directories::BaseDirs::new()?.config_dir().join("Leppsoft").join("soundlist.spl");
    path.exists().then_some(path)
}

impl SoundList {
    pub fn read(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("{} is not a Soundpad list", path.display()))
    }

    fn parse(text: &str) -> Result<Self> {
        let document = Document::parse(text.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        ensure!(root.has_tag_name("Soundlist"), "no sound list inside");
        let mut sounds: Vec<Sound> = children(root, "Sound")
            .map(|sound| Sound {
                path: sound.attribute("url").unwrap_or_default().into(),
                title: sound.attribute("title").unwrap_or_default().trim().to_owned(),
                category: None,
            })
            .collect();
        for categories in children(root, "Categories") {
            assign(categories, None, &mut sounds);
        }
        Ok(Self { sounds })
    }

    /// Adds what the library does not have yet. The sound files stay where they are.
    pub fn import(self, library: &mut Library) -> Imported {
        let mut imported = Imported::default();
        for sound in self.sounds {
            if !sound.path.is_file() {
                imported.missing.push(sound.title);
                continue;
            }
            if library.clips.iter().any(|clip| clip.path == sound.path) {
                continue;
            }
            let category = sound.category.map(|name| {
                let known = library.categories.iter().find(|category| category.name == name);
                known.map(|category| category.id).unwrap_or_else(|| library.add_category(&name))
            });
            let Some(id) = library.add_clip(sound.path.clone(), category) else { continue };
            if let Some(clip) = library.clip_mut(id).filter(|_| !sound.title.is_empty()) {
                clip.name = sound.title;
            }
            imported.clips.push((id, sound.path));
        }
        imported
    }
}

fn children<'a>(node: Node<'a, 'a>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'a>> {
    node.children().filter(move |child| child.has_tag_name(tag))
}

/// Categories refer to sounds by their place in the list. The first one wins, because a clip has one category.
fn assign(parent: Node, prefix: Option<&str>, sounds: &mut [Sound]) {
    for category in children(parent, "Category") {
        let own = category.attribute("name").map(str::trim).filter(|name| !name.is_empty());
        let name = match (prefix, own) {
            (Some(prefix), Some(own)) => Some(format!("{prefix} / {own}")),
            (prefix, own) => own.or(prefix).map(str::to_owned),
        };
        if let Some(name) = &name {
            for reference in children(category, "Sound") {
                let index = reference.attribute("id").and_then(|id| id.parse::<usize>().ok());
                if let Some(sound) = index.and_then(|index| sounds.get_mut(index)) {
                    sound.category.get_or_insert_with(|| name.clone());
                }
            }
        }
        assign(category, name.as_deref(), sounds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(folder: &Path) -> String {
        for name in ["horn.mp3", "rain.mp3", "loose.mp3"] {
            fs::write(folder.join(name), "").unwrap();
        }
        let sound = |file: &str, title: &str| {
            format!(r#"<Sound url="{}" artist="" title="{title}"/>"#, folder.join(file).display())
        };
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <Soundlist>{}{}{}{}
              <Categories>
                <Category type="1" icon="a" hidden="true"/>
                <Category name="Мемы"><Sound id="0"/><Sound id="3"/><Sound id="99"/>
                  <Category name="Rain"><Sound id="1"/><Sound id="0"/></Category>
                </Category>
              </Categories>
              <Hotbar><HotbarPage/></Hotbar>
            </Soundlist>"#,
            sound("horn.mp3", "Horn &amp; co"),
            sound("rain.mp3", "Rain"),
            sound("loose.mp3", ""),
            sound("gone.mp3", "Gone"),
        )
    }

    #[test]
    fn keeps_names_and_categories() {
        let folder = tempfile::tempdir().unwrap();
        let mut library = Library::default();
        let known = library.add_category("Мемы");
        let imported = SoundList::parse(&list(folder.path())).unwrap().import(&mut library);

        assert_eq!(imported.missing, ["Gone"]);
        assert_eq!(imported.clips.len(), 3);
        let names: Vec<&str> = library.clips.iter().map(|clip| clip.name.as_str()).collect();
        assert_eq!(names, ["Horn & co", "Rain", "loose"]);
        let categories: Vec<&str> = library.categories.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(categories, ["Мемы", "Мемы / Rain"]);
        assert_eq!(library.clips[0].category, Some(known));
        assert_eq!(library.clips[1].category, Some(library.categories[1].id));
        assert_eq!(library.clips[2].category, None);
    }

    #[test]
    fn a_second_import_adds_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let text = list(folder.path());
        let mut library = Library::default();
        SoundList::parse(&text).unwrap().import(&mut library);
        let before = library.clone();
        assert!(SoundList::parse(&text).unwrap().import(&mut library).clips.is_empty());
        assert_eq!(library, before);
    }

    #[test]
    fn refuses_other_files() {
        assert!(SoundList::parse("<Playlist/>").is_err());
        assert!(SoundList::parse("not xml").is_err());
    }
}
