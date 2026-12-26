use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::Ordering::Relaxed,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use eframe::egui;

use crate::{
    audio::{
        Audio,
        decode::{decode_file, is_supported},
        devices::DeviceList,
        engine::{Engine, Route, Status},
    },
    download::{Download, fetch},
    hotkeys::{self, Action, Capture, Hotkeys, Pressed},
    i18n::Text,
    library::{Color, Library},
    soundpad::{self, SoundList},
    starter, ui,
    update::{self, Update},
};

#[cfg(windows)]
use crate::{
    audio::devices::DeviceInfo,
    effect::{setup, verify},
};

#[cfg(not(windows))]
use crate::library::VirtualOutput;

const CACHE_BYTES: usize = 256 * 1024 * 1024;
/// Clip ids start at 1.
const PREVIEW: u64 = 0;
const MISSING_SHOWN: usize = 5;
const RECONNECT_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq)]
pub enum CaptureTarget {
    Draft,
    Stop,
    Pause,
    Mute,
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq)]
pub enum EffectRequest {
    Enable,
    EnableUnprotected,
    Disable,
}

#[derive(Clone, Copy, PartialEq)]
pub enum LinkRequest {
    Listen,
    Add,
}

/// The "sound from a link" dialog.
#[derive(Default)]
pub struct LinkDialog {
    pub url: String,
    pub error: Option<String>,
    task: Option<(LinkRequest, Receiver<anyhow::Result<Download>>)>,
    /// The last downloaded sound with the link it came from.
    sound: Option<(String, Download)>,
}

impl LinkDialog {
    pub fn is_busy(&self) -> bool {
        self.task.is_some()
    }
}

#[derive(Default)]
pub enum UpdateState {
    #[default]
    Unknown,
    Checking(Receiver<anyhow::Result<Option<Update>>>),
    Latest,
    Available(Update),
    #[cfg(windows)]
    Installing(Receiver<anyhow::Result<()>>),
    /// The new version is in place and waits for the next start.
    #[cfg(windows)]
    Installed,
    Failed(String),
}

/// Unsaved changes in the clip editor.
pub struct Draft {
    pub id: u64,
    pub name: String,
    pub category: Option<u64>,
    pub gain: f32,
    pub hotkey: Option<hotkeys::HotKey>,
    pub color: Option<Color>,
}

struct PlayRequest {
    route: Route,
    ticket: u64,
}

struct Loaded {
    clip: u64,
    play: Option<PlayRequest>,
    result: anyhow::Result<Arc<Audio>>,
}

#[derive(Default)]
struct Cache(Vec<(u64, Arc<Audio>)>);

impl Cache {
    fn get(&mut self, clip: u64) -> Option<Arc<Audio>> {
        let index = self.0.iter().position(|(id, _)| *id == clip)?;
        let entry = self.0.remove(index);
        let audio = entry.1.clone();
        self.0.push(entry);
        Some(audio)
    }

    fn insert(&mut self, clip: u64, audio: Arc<Audio>) {
        self.0.retain(|(id, _)| *id != clip);
        self.0.push((clip, audio));
        let mut size: usize = self.0.iter().map(|(_, audio)| audio.size_in_bytes()).sum();
        while size > CACHE_BYTES && self.0.len() > 1 {
            size -= self.0.remove(0).1.size_in_bytes();
        }
    }
}

pub struct App {
    pub library: Library,
    pub engine: Engine,
    pub devices: DeviceList,
    pub category: Option<u64>,
    pub query: String,
    pub draft: Option<Draft>,
    pub link: Option<LinkDialog>,
    pub new_category: Option<String>,
    pub settings_open: bool,
    pub capturing: Option<CaptureTarget>,
    pub capture_hint: bool,
    pub message: Option<String>,
    pub last_clip: Option<u64>,
    pub update: UpdateState,
    #[cfg_attr(not(windows), allow(dead_code))]
    restart: Rc<Cell<bool>>,
    #[cfg(windows)]
    pub effect_outdated: bool,
    #[cfg(windows)]
    pub effect_task: Option<Receiver<anyhow::Result<bool>>>,
    /// The effect is installed, but Windows refused to load it.
    #[cfg(windows)]
    pub effect_blocked: bool,
    hotkeys: Hotkeys,
    path: PathBuf,
    saved: Library,
    cache: Cache,
    loaded: Receiver<Loaded>,
    loaded_sender: Sender<Loaded>,
    measure: Sender<(u64, PathBuf)>,
    ticket: u64,
    last_reconnect: Instant,
}

impl App {
    pub fn new(ctx: &egui::Context, path: PathBuf, restart: Rc<Cell<bool>>) -> Self {
        let mut message = None;
        let first_start = !path.exists();
        let library = Library::load(&path).unwrap_or_else(|_| {
            let backup = path.with_extension("toml.broken");
            let _ = std::fs::rename(&path, &backup);
            let library = Library::default();
            message =
                Some(format!("{} {}", library.settings.language.text().library_broken, backup.display()));
            library
        });

        let (loaded_sender, loaded) = channel();
        let measure = spawn_measurer(ctx.clone(), loaded_sender.clone());
        let engine = Engine::new();
        let mut app = Self {
            devices: engine.scan_devices(),
            engine,
            category: None,
            query: String::new(),
            draft: None,
            link: None,
            new_category: None,
            settings_open: false,
            capturing: None,
            capture_hint: false,
            message,
            last_clip: None,
            update: UpdateState::default(),
            restart,
            #[cfg(windows)]
            effect_outdated: setup::is_outdated(),
            #[cfg(windows)]
            effect_task: None,
            #[cfg(windows)]
            effect_blocked: false,
            hotkeys: Hotkeys::new(ctx),
            path,
            saved: library.clone(),
            library,
            cache: Cache::default(),
            loaded,
            loaded_sender,
            measure,
            ticket: 0,
            last_reconnect: Instant::now(),
        };
        if first_start {
            app.add_starter_sounds();
        }
        app.apply_levels();
        app.connect_monitor();
        app.connect_virtual_mic();
        app.bind_hotkeys();
        if app.library.settings.auto_update {
            app.check_updates(ctx);
        }
        app
    }

    pub fn text(&self) -> &'static Text {
        self.library.settings.language.text()
    }

    pub fn connect_monitor(&mut self) {
        self.engine.connect_monitor(self.library.settings.monitor_device.as_deref());
    }

    #[cfg(windows)]
    pub fn connect_virtual_mic(&mut self) {
        let connected = setup::connected();
        let name = |endpoint: &String| {
            let same = |info: &&DeviceInfo| setup::endpoint_of(&info.id).as_ref() == Some(endpoint);
            self.devices.inputs.iter().find(same).map(|info| info.name.clone())
        };
        let names: Vec<String> = connected.iter().filter_map(name).collect();
        self.engine.connect_effect(names.join(", "));
    }

    /// The microphone chosen in the settings.
    #[cfg(windows)]
    pub fn microphone(&self) -> Option<DeviceInfo> {
        match &self.library.settings.mic_device {
            Some(id) => self.devices.inputs.iter().find(|info| info.id == *id).cloned(),
            None => self.engine.default_microphone(),
        }
    }

    #[cfg(windows)]
    pub fn change_effect(&mut self, request: EffectRequest, ctx: &egui::Context) {
        let Some(device) = self.microphone() else { return };
        let Some(endpoint) = setup::endpoint_of(&device.id) else { return };
        let (sender, receiver) = channel();
        self.effect_task = Some(receiver);
        // Setup cannot delete the shared file while it is in use.
        self.engine.connect_effect(String::new());
        self.effect_blocked = false;
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = match request {
                EffectRequest::Enable => setup::run_elevated(&["enable", &endpoint]),
                EffectRequest::EnableUnprotected => {
                    setup::run_elevated(&["enable", &endpoint, "unprotected"])
                }
                EffectRequest::Disable => setup::run_elevated(&["disable", &endpoint]),
            };
            let active = request == EffectRequest::Disable || result.is_ok() && verify(&device.id);
            let _ = sender.send(result.map(|()| active));
            ctx.request_repaint();
        });
    }

    #[cfg(windows)]
    fn poll_effect(&mut self) {
        let Some(result) = self.effect_task.as_ref().and_then(|task| task.try_recv().ok()) else { return };
        self.effect_task = None;
        self.effect_outdated = setup::is_outdated();
        match result {
            Ok(active) => self.effect_blocked = !active,
            Err(error) => self.message = Some(format!("{error:#}")),
        }
        self.refresh_devices();
        self.connect_monitor();
        self.connect_virtual_mic();
    }

    #[cfg(not(windows))]
    pub fn connect_virtual_mic(&mut self) {
        let settings = &self.library.settings;
        let output = match &settings.virtual_output {
            VirtualOutput::Off => None,
            VirtualOutput::Device(id) => Some(id.clone()),
            VirtualOutput::Auto => self.devices.find_virtual_output().map(|info| info.id.clone()),
        };
        self.engine.connect_virtual_mic(
            output.as_deref(),
            settings.mic_enabled,
            settings.mic_device.as_deref(),
        );
    }

    pub fn refresh_devices(&mut self) {
        self.devices = self.engine.scan_devices();
    }

    pub fn apply_levels(&mut self) {
        let settings = &self.library.settings;
        self.engine.monitor_volume.set(settings.monitor_volume);
        self.engine.virtual_mic_volume.set(settings.virtual_mic_volume);
        self.engine.controls.mic_gain.set(settings.mic_gain);
        self.engine.controls.looped.store(settings.looped, Relaxed);
    }

    pub fn bind_hotkeys(&mut self) {
        let refused = self.hotkeys.bind(&self.library);
        if !refused.is_empty() {
            let names: Vec<String> = refused.into_iter().map(hotkeys::label).collect();
            self.message = Some(format!("{} {}", self.text().hotkey_refused, names.join(", ")));
        }
    }

    pub fn play(&mut self, clip: u64, route: Route, ctx: &egui::Context) {
        let Some(entry) = self.library.clip(clip) else { return };
        let path = entry.path.clone();
        self.ticket += 1;
        self.last_clip = Some(clip);
        if let Some(audio) = self.cache.get(clip) {
            self.start(clip, audio, route);
            return;
        }
        let request = PlayRequest { route, ticket: self.ticket };
        let sender = self.loaded_sender.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = decode_file(&path).map(Arc::new);
            let _ = sender.send(Loaded { clip, play: Some(request), result });
            ctx.request_repaint();
        });
    }

    fn start(&mut self, clip: u64, audio: Arc<Audio>, route: Route) {
        let gain = self.library.clip(clip).map_or(1.0, |clip| clip.gain);
        if !self.engine.play(clip, audio, gain, route, self.library.settings.overlap) {
            self.message = Some(self.text().no_output.to_owned());
        }
    }

    pub fn stop(&mut self) {
        // Invalidates clips that are still being decoded.
        self.ticket += 1;
        self.engine.stop();
    }

    pub fn toggle_pause(&mut self) {
        self.engine.controls.paused.fetch_xor(true, Relaxed);
    }

    pub fn toggle_mute(&mut self) {
        self.engine.controls.mic_muted.fetch_xor(true, Relaxed);
    }

    /// Plays the clip `offset` places away from the last one in the visible list.
    pub fn step(&mut self, offset: isize, ctx: &egui::Context) {
        let visible = self.library.filter(self.category, &self.query);
        let current = visible.iter().position(|&id| Some(id) == self.last_clip);
        let Some(next) = neighbour(visible.len(), current, offset) else { return };
        self.play(visible[next], self.library.settings.route, ctx);
    }

    pub fn add_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for path in paths {
            if path.is_dir() {
                let mut entries: Vec<PathBuf> = std::fs::read_dir(&path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path())
                    .collect();
                // A list knows the names and categories of the files around it.
                entries.sort_by_cached_key(|entry| (!soundpad::is_list(entry), entry.clone()));
                for entry in entries.iter().filter(|entry| entry.is_file()) {
                    self.add_entry(entry);
                }
            } else {
                self.add_entry(&path);
            }
        }
    }

    fn add_entry(&mut self, path: &Path) {
        if soundpad::is_list(path) {
            self.import_list(path);
        } else {
            self.add_file(path);
        }
    }

    /// Sounds that the app itself saves live next to the library.
    fn sounds_folder(&self) -> PathBuf {
        self.path.with_file_name("sounds")
    }

    pub fn add_starter_sounds(&mut self) {
        match starter::write(&self.sounds_folder().join("starter")) {
            Ok(files) => {
                let category = self.library.add_category(self.text().starter_category);
                for (name, path) in files {
                    if let Some(id) = self.library.add_clip(path.clone(), Some(category)) {
                        if let Some(clip) = self.library.clip_mut(id) {
                            clip.name = name.to_owned();
                        }
                        let _ = self.measure.send((id, path));
                    }
                }
            }
            Err(error) => self.message = Some(format!("{error:#}")),
        }
    }

    pub fn import_soundpad(&mut self) {
        let chosen = soundpad::default_path()
            .or_else(|| rfd::FileDialog::new().add_filter("Soundpad", &[soundpad::EXTENSION]).pick_file());
        if let Some(path) = chosen {
            self.import_list(&path);
        }
    }

    fn import_list(&mut self, path: &Path) {
        let imported = match SoundList::read(path) {
            Ok(list) => list.import(&mut self.library),
            Err(error) => {
                self.message = Some(format!("{error:#}"));
                return;
            }
        };
        self.settings_open = false;
        self.category = None;
        self.query.clear();
        if !imported.missing.is_empty() {
            let mut names = imported.missing[..imported.missing.len().min(MISSING_SHOWN)].join(", ");
            if imported.missing.len() > MISSING_SHOWN {
                names += &format!(" +{}", imported.missing.len() - MISSING_SHOWN);
            }
            self.message = Some(format!("{} {names}", self.text().import_missing));
        } else if imported.clips.is_empty() {
            self.message = Some(self.text().import_nothing.to_owned());
        }
        for clip in imported.clips {
            let _ = self.measure.send(clip);
        }
        self.bind_hotkeys();
    }

    pub fn request_link(&mut self, request: LinkRequest, ctx: &egui::Context) {
        let Some(dialog) = &mut self.link else { return };
        dialog.error = None;
        let url = dialog.url.trim().to_owned();
        if dialog.sound.as_ref().is_some_and(|(known, _)| *known == url) {
            self.finish_link(request);
            return;
        }
        let (sender, receiver) = channel();
        dialog.task = Some((request, receiver));
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = sender.send(fetch(&url));
            ctx.request_repaint();
        });
    }

    fn poll_link(&mut self) {
        let Some(dialog) = &mut self.link else { return };
        let Some((request, result)) =
            dialog.task.as_ref().and_then(|(request, task)| Some((*request, task.try_recv().ok()?)))
        else {
            return;
        };
        dialog.task = None;
        match result {
            Ok(download) => {
                dialog.sound = Some((dialog.url.trim().to_owned(), download));
                self.finish_link(request);
            }
            Err(error) => dialog.error = Some(format!("{error:#}")),
        }
    }

    fn finish_link(&mut self, request: LinkRequest) {
        let folder = self.sounds_folder();
        let Some(dialog) = &mut self.link else { return };
        let Some((_, download)) = &dialog.sound else { return };
        match request {
            LinkRequest::Listen => {
                self.engine.play(PREVIEW, download.audio.clone(), 1.0, Route::OnlyMe, false);
            }
            LinkRequest::Add => match download.save(&folder) {
                Ok(path) => {
                    let audio = download.audio.clone();
                    if let Some(id) = self.library.add_clip(path, self.category) {
                        if let Some(clip) = self.library.clip_mut(id) {
                            clip.seconds = audio.seconds();
                        }
                        self.cache.insert(id, audio);
                    }
                    self.close_link();
                }
                Err(error) => dialog.error = Some(format!("{error:#}")),
            },
        }
    }

    pub fn close_link(&mut self) {
        self.link = None;
        if self.engine.playbacks().iter().any(|playback| playback.clip == PREVIEW) {
            self.engine.stop();
        }
    }

    pub fn check_updates(&mut self, ctx: &egui::Context) {
        self.update = UpdateState::Checking(in_background(ctx, update::check));
    }

    #[cfg(windows)]
    pub fn install_update(&mut self, archive: update::Asset, ctx: &egui::Context) {
        self.update = UpdateState::Installing(in_background(ctx, move || update::install::install(&archive)));
    }

    #[cfg_attr(not(windows), allow(unused_variables))]
    fn poll_update(&mut self, ctx: &egui::Context) {
        let next = match &self.update {
            UpdateState::Checking(task) => task.try_recv().ok().map(|result| match result {
                Ok(None) => UpdateState::Latest,
                Ok(Some(update)) => UpdateState::Available(update),
                Err(error) => UpdateState::Failed(format!("{error:#}")),
            }),
            #[cfg(windows)]
            UpdateState::Installing(task) => task.try_recv().ok().map(|result| match result {
                Ok(()) => UpdateState::Installed,
                Err(error) => UpdateState::Failed(format!("{error:#}")),
            }),
            _ => None,
        };
        let Some(next) = next else { return };
        self.update = next;
        #[cfg(windows)]
        if self.library.settings.auto_update
            && let UpdateState::Available(Update { archive: Some(archive), .. }) = &self.update
        {
            self.install_update(archive.clone(), ctx);
        }
    }

    #[cfg(windows)]
    pub fn restart(&mut self, ctx: &egui::Context) {
        self.restart.set(true);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn add_file(&mut self, path: &Path) {
        if is_supported(path)
            && let Some(id) = self.library.add_clip(path.to_owned(), self.category)
        {
            let _ = self.measure.send((id, path.to_owned()));
        }
    }

    pub fn remove_clip(&mut self, id: u64) {
        self.library.clips.retain(|clip| clip.id != id);
        self.bind_hotkeys();
    }

    pub fn save_draft(&mut self) {
        let Some(draft) = self.draft.take() else { return };
        if let Some(hotkey) = draft.hotkey {
            self.library.release_hotkey(hotkey);
        }
        if let Some(clip) = self.library.clip_mut(draft.id) {
            if !draft.name.trim().is_empty() {
                clip.name = draft.name.trim().to_owned();
            }
            clip.category = draft.category;
            clip.gain = draft.gain;
            clip.hotkey = draft.hotkey;
            clip.color = draft.color;
        }
        self.bind_hotkeys();
    }

    pub fn begin_capture(&mut self, target: CaptureTarget) {
        self.capturing = Some(target);
        self.capture_hint = false;
        self.hotkeys.begin_capture();
    }

    pub fn cancel_capture(&mut self) {
        if self.capturing.take().is_some() {
            self.bind_hotkeys();
        }
    }

    fn finish_capture(&mut self, hotkey: hotkeys::HotKey) {
        let Some(target) = self.capturing.take() else { return };
        if target != CaptureTarget::Draft {
            self.library.release_hotkey(hotkey);
        }
        let settings = &mut self.library.settings;
        match target {
            CaptureTarget::Draft => {
                if let Some(draft) = &mut self.draft {
                    draft.hotkey = Some(hotkey);
                }
            }
            CaptureTarget::Stop => settings.stop_hotkey = Some(hotkey),
            CaptureTarget::Pause => settings.pause_hotkey = Some(hotkey),
            CaptureTarget::Mute => settings.mute_hotkey = Some(hotkey),
        }
        self.bind_hotkeys();
    }

    fn poll_hotkeys(&mut self, ctx: &egui::Context) {
        while let Some(pressed) = self.hotkeys.poll() {
            match pressed {
                Pressed::Captured(hotkey) => self.finish_capture(hotkey),
                Pressed::Action(Action::Play(clip)) => self.play(clip, self.library.settings.route, ctx),
                Pressed::Action(Action::Stop) => self.stop(),
                Pressed::Action(Action::Pause) => self.toggle_pause(),
                Pressed::Action(Action::Mute) => self.toggle_mute(),
            }
        }
        if self.capturing.is_some() {
            match ctx.input(hotkeys::read_capture) {
                Capture::Waiting => {}
                Capture::Cancelled => self.cancel_capture(),
                Capture::NeedsModifier => self.capture_hint = true,
                Capture::Done(hotkey) => self.finish_capture(hotkey),
            }
        }
    }

    fn poll_loaded(&mut self) {
        while let Ok(Loaded { clip, play, result }) = self.loaded.try_recv() {
            match result {
                Ok(audio) => {
                    if let Some(entry) = self.library.clip_mut(clip) {
                        entry.seconds = audio.seconds();
                    }
                    if let Some(request) = play {
                        self.cache.insert(clip, audio.clone());
                        if request.ticket == self.ticket || self.library.settings.overlap {
                            self.start(clip, audio, request.route);
                        }
                    }
                }
                Err(error) => {
                    let name = self.library.clip(clip).map_or("", |clip| &clip.name);
                    self.message = Some(format!("{name}: {error:#}"));
                }
            }
        }
    }

    fn reconnect(&mut self, ctx: &egui::Context) {
        let failed = |status: &Status| matches!(status, Status::Failed(_));
        let monitor = failed(&self.engine.monitor_status);
        let virtual_mic = failed(&self.engine.virtual_mic_status);
        // Reopening the microphone restarts the cable too, so wait for silence.
        let mic = failed(&self.engine.mic_status) && self.engine.playbacks().is_empty();
        if !(monitor || virtual_mic || mic) {
            return;
        }
        ctx.request_repaint_after(RECONNECT_INTERVAL);
        if self.last_reconnect.elapsed() < RECONNECT_INTERVAL {
            return;
        }
        self.last_reconnect = Instant::now();
        self.refresh_devices();
        if monitor {
            self.connect_monitor();
        }
        if virtual_mic || mic {
            self.connect_virtual_mic();
        }
    }

    fn save_if_changed(&mut self, ctx: &egui::Context) {
        // Sliders change the library on every frame, wait until the drag ends.
        if self.library == self.saved || ctx.input(|input| input.pointer.any_down()) {
            return;
        }
        if let Err(error) = self.library.save(&self.path) {
            self.message = Some(format!("{} {error:#}", self.text().save_failed));
        }
        self.saved = self.library.clone();
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.engine.update();
        self.poll_hotkeys(ctx);
        self.poll_loaded();
        self.poll_link();
        self.poll_update(ctx);
        #[cfg(windows)]
        self.poll_effect();
        self.reconnect(ctx);
        self.save_if_changed(ctx);
        if !self.engine.playbacks().is_empty() {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui::show(self, ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.library.save(&self.path);
    }
}

fn in_background<T: Send + 'static>(
    ctx: &egui::Context,
    work: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (sender, receiver) = channel();
    let ctx = ctx.clone();
    thread::spawn(move || {
        let _ = sender.send(work());
        ctx.request_repaint();
    });
    receiver
}

fn spawn_measurer(ctx: egui::Context, results: Sender<Loaded>) -> Sender<(u64, PathBuf)> {
    let (sender, requests) = channel::<(u64, PathBuf)>();
    thread::spawn(move || {
        for (clip, path) in requests {
            let result = decode_file(&path).map(Arc::new);
            if results.send(Loaded { clip, play: None, result }).is_err() {
                break;
            }
            ctx.request_repaint();
        }
    });
    sender
}

fn neighbour(length: usize, current: Option<usize>, offset: isize) -> Option<usize> {
    if length == 0 {
        return None;
    }
    Some(match current {
        Some(current) => (current as isize + offset).rem_euclid(length as isize) as usize,
        None if offset < 0 => length - 1,
        None => 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepping_wraps_around() {
        assert_eq!(neighbour(3, Some(2), 1), Some(0));
        assert_eq!(neighbour(3, Some(0), -1), Some(2));
        assert_eq!(neighbour(3, None, 1), Some(0));
        assert_eq!(neighbour(3, None, -1), Some(2));
        assert_eq!(neighbour(0, None, 1), None);
    }

    #[test]
    fn cache_drops_the_least_recently_used_clip() {
        let clip = || Arc::new(Audio { frames: vec![[0.0; 2]; CACHE_BYTES / 8 / 2], rate: 48_000 });
        let mut cache = Cache::default();
        cache.insert(1, clip());
        cache.insert(2, clip());
        assert!(cache.get(1).is_some());
        cache.insert(3, clip());
        assert!(cache.get(2).is_none());
        assert!(cache.get(1).is_some());
        assert!(cache.get(3).is_some());
    }
}
