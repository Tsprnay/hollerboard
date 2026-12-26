//! Installs the effect on a microphone, and removes it without a trace.
//!
//! Changing audio devices needs administrator rights, so the app starts a
//! second, elevated copy of itself: `hollerboard --mic-effect enable <id>`.

use std::{
    env, fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use hollerboard_link::{SECTION_FILE, Section};
use hollerboard_mic::{CLSID, FRIENDLY_NAME, INTERFACE};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_CANCELLED},
        System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
        UI::{
            Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::SW_HIDE,
        },
    },
    core::{HSTRING, PCWSTR, w},
};
use winreg::{
    RegKey, RegValue,
    enums::{HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE},
};

pub const ARGUMENT: &str = "--mic-effect";

const CAPTURE: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture";
const AUDIO: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Audio";
const UNPROTECTED: &str = "DisableProtectedAudioDG";
const STORE: &str = r"SOFTWARE\Hollerboard";
const MICROPHONES: &str = r"SOFTWARE\Hollerboard\Microphones";
const LIBRARY: &str = "hollerboard_mic.dll";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const EFFECT_PROPERTY: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}";
const MODES_PROPERTY: &str = "{d3993a3f-99c2-4402-b5ec-a92a0367664b}";
const DISABLE_EFFECTS: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
const DEFAULT_MODE: &str = "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}";

const LEGACY_SLOTS: [u32; 2] = [2, 1];
/// Mode, endpoint and stream effects, in order of preference.
const SLOTS: [u32; 3] = [6, 7, 5];

fn class_id() -> String {
    format!("{{{CLSID:?}}}")
}

fn effect_name(slot: u32) -> String {
    format!("{EFFECT_PROPERTY},{slot}")
}

fn modes_name(slot: u32) -> String {
    format!("{MODES_PROPERTY},{slot}")
}

/// Extracts the endpoint GUID from a device id such as `wasapi:{0.0.1.00000000}.{guid}`.
pub fn endpoint_of(device_id: &str) -> Option<String> {
    let guid = device_id.rsplit_once('.')?.1;
    is_guid(guid).then(|| guid.to_lowercase())
}

fn is_guid(text: &str) -> bool {
    let Some(inner) = text.strip_prefix('{').and_then(|rest| rest.strip_suffix('}')) else { return false };
    let groups: Vec<&str> = inner.split('-').collect();
    groups.iter().map(|group| group.len()).eq([8, 4, 4, 4, 12])
        && groups.iter().all(|group| group.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// Endpoints that have the effect.
pub fn connected() -> Vec<String> {
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
    machine.open_subkey(MICROPHONES).map(|key| key.enum_keys().flatten().collect()).unwrap_or_default()
}

/// Whether the installed effect differs from the one that came with this version.
pub fn is_outdated() -> bool {
    let shipped = env::current_exe().and_then(|program| fs::read(program.with_file_name(LIBRARY)));
    let installed = library_folder().and_then(|folder| Ok(fs::read(folder.join(LIBRARY))?));
    matches!((shipped, installed), (Ok(shipped), Ok(installed)) if shipped != installed)
}

/// Repeats the request with administrator rights and waits for the result.
pub fn run_elevated(arguments: &[&str]) -> Result<()> {
    let program = HSTRING::from(env::current_exe()?.as_path());
    let parameters = HSTRING::from(format!("{ARGUMENT} {}", arguments.join(" ")));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    let mut code = 1;
    // SAFETY: the strings outlive the call, and the process handle is closed once.
    unsafe {
        if let Err(error) = ShellExecuteExW(&mut info) {
            if error.code() == ERROR_CANCELLED.to_hresult() {
                bail!("administrator rights were not granted");
            }
            return Err(error.into());
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let finished = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        finished?;
    }
    if code != 0 {
        let store = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(STORE);
        let reason = store.and_then(|key| key.get_value::<String, _>("LastError"));
        bail!(reason.unwrap_or_else(|_| "the setup did not finish".into()));
    }
    Ok(())
}

/// Entry point of the elevated copy. Returns the exit code.
pub fn main(arguments: &[String]) -> i32 {
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match arguments[..] {
        ["enable", endpoint] => enable(endpoint, false),
        ["enable", endpoint, "unprotected"] => enable(endpoint, true),
        ["disable", endpoint] => disable(&[endpoint.to_owned()]),
        ["remove"] => disable(&connected()),
        _ => Err(anyhow::anyhow!("unknown request")),
    };
    let Err(error) = result else { return 0 };
    if let Ok((store, _)) = RegKey::predef(HKEY_LOCAL_MACHINE).create_subkey(STORE) {
        let _ = store.set_value("LastError", &format!("{error:#}"));
    }
    1
}

fn enable(endpoint: &str, unprotected: bool) -> Result<()> {
    ensure!(is_guid(endpoint), "invalid microphone id");
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
    let properties = open_properties(&machine, endpoint)
        .context("this microphone does not support effects, a virtual device was probably chosen")?;
    let source = env::current_exe()?.with_file_name(LIBRARY);
    ensure!(source.exists(), "{LIBRARY} is missing next to the program");

    with_audio_stopped(|| {
        let library = install_library(&source)?;
        register(&machine, &library)?;
        if unprotected {
            allow_unsigned(&machine)?;
        }
        let (backup, _) = machine.create_subkey(format!(r"{MICROPHONES}\{endpoint}"))?;
        attach(&properties, &backup).inspect_err(|_| {
            let _ = machine.delete_subkey_all(format!(r"{MICROPHONES}\{endpoint}"));
        })
    })?;
    // A microphone that stopped working is worse than one without sounds.
    if !super::opens(&format!("wasapi:{{0.0.1.00000000}}.{endpoint}")) {
        disable(&[endpoint.to_owned()])?;
        bail!("the microphone did not start with the effect, so everything was put back");
    }
    Ok(())
}

fn disable(endpoints: &[String]) -> Result<()> {
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
    with_audio_stopped(|| {
        for endpoint in endpoints {
            ensure!(is_guid(endpoint), "invalid microphone id");
            let path = format!(r"{MICROPHONES}\{endpoint}");
            let Ok(backup) = machine.open_subkey(&path) else { continue };
            // An unplugged device can be gone from the registry altogether.
            if let Ok(properties) = open_properties(&machine, endpoint) {
                detach(&properties, &backup)?;
            }
            machine.delete_subkey_all(&path)?;
        }
        if connected().is_empty() { unregister(&machine) } else { Ok(()) }
    })
}

fn open_properties(machine: &RegKey, endpoint: &str) -> io::Result<RegKey> {
    machine.open_subkey_with_flags(
        format!(r"{CAPTURE}\{endpoint}\FxProperties"),
        KEY_QUERY_VALUE | KEY_SET_VALUE,
    )
}

/// Puts the effect into a free slot and remembers everything it changes.
fn attach(properties: &RegKey, backup: &RegKey) -> Result<()> {
    let value = |slot| properties.get_value::<String, _>(effect_name(slot)).unwrap_or_default();
    let is_free = |slot: &u32| value(*slot).is_empty();
    if SLOTS.iter().chain(&LEGACY_SLOTS).any(|&slot| value(slot).eq_ignore_ascii_case(&class_id())) {
        return Ok(());
    }
    // Windows ignores legacy effects as soon as a modern one exists, which
    // would switch off the effects of an old driver.
    let legacy = SLOTS.iter().all(is_free) && !LEGACY_SLOTS.iter().all(is_free);
    let slots = if legacy { &LEGACY_SLOTS[..] } else { &SLOTS[..] };
    let slot = *slots.iter().find(|slot| is_free(slot)).context("other effects occupy this microphone")?;

    backup.set_value("Slot", &slot)?;
    set_with_backup(properties, backup, &effect_name(slot), |name| properties.set_value(name, &class_id()))?;
    if !legacy {
        set_with_backup(properties, backup, &modes_name(slot), |name| {
            properties.set_value(name, &vec![DEFAULT_MODE])
        })?;
    }
    if properties.get_value::<u32, _>(DISABLE_EFFECTS).is_ok_and(|value| value != 0) {
        set_with_backup(properties, backup, DISABLE_EFFECTS, |name| properties.set_value(name, &0u32))?;
    }
    Ok(())
}

fn set_with_backup(
    from: &RegKey,
    backup: &RegKey,
    name: &str,
    set: impl FnOnce(&str) -> io::Result<()>,
) -> Result<()> {
    if let Ok(old) = from.get_raw_value(name) {
        backup.set_raw_value(format!("Old {name}"), &old)?;
    }
    backup.set_value(format!("Set {name}"), &1u32)?;
    set(name)?;
    Ok(())
}

fn detach(properties: &RegKey, backup: &RegKey) -> Result<()> {
    let slot: u32 = backup.get_value("Slot").unwrap_or(SLOTS[0]);
    let current: String = properties.get_value(effect_name(slot)).unwrap_or_default();
    if !current.eq_ignore_ascii_case(&class_id()) {
        // A driver update has replaced the settings since, so they are not ours to restore.
        return Ok(());
    }
    restore(properties, backup)
}

fn restore(to: &RegKey, backup: &RegKey) -> Result<()> {
    let changed: Vec<String> = backup.enum_values().flatten().map(|(name, _)| name).collect();
    for name in changed.iter().filter_map(|name| name.strip_prefix("Set ")) {
        match backup.get_raw_value(format!("Old {name}")) {
            Ok(old) => {
                to.set_raw_value(name, &RegValue { bytes: old.bytes.clone(), vtype: old.vtype.clone() })?
            }
            Err(_) => ignore_missing(to.delete_value(name))?,
        }
    }
    Ok(())
}

fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// The library must live where only administrators can replace it, because a system service loads it.
pub fn library_folder() -> Result<PathBuf> {
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
    let windows = machine.open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion")?;
    let programs: String = windows.get_value("ProgramFilesDir")?;
    Ok(Path::new(&programs).join("Hollerboard Microphone"))
}

fn install_library(source: &Path) -> Result<PathBuf> {
    let folder = library_folder()?;
    fs::create_dir_all(&folder)?;
    let section = folder.join(SECTION_FILE);
    if !section.exists() {
        Section::create(&section).context("cannot create the shared file")?;
    }
    let target = folder.join(LIBRARY);
    let content = fs::read(source)?;
    if fs::read(&target).is_ok_and(|existing| existing == content) {
        return Ok(target);
    }
    // The audio process needs a moment to exit and let go of the old file.
    retry(|| fs::write(&target, &content)).context("cannot copy the effect")?;
    Ok(target)
}

fn retry(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..30 {
        if action().is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    action()
}

fn register(machine: &RegKey, library: &Path) -> Result<()> {
    let id = class_id();
    let (class, _) = machine.create_subkey(format!(r"SOFTWARE\Classes\CLSID\{id}"))?;
    class.set_value("", &FRIENDLY_NAME)?;
    let (server, _) = class.create_subkey("InprocServer32")?;
    server.set_value("", &library.as_os_str())?;
    server.set_value("ThreadingModel", &"Both")?;

    let (object, _) =
        machine.create_subkey(format!(r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{id}"))?;
    object.set_value("FriendlyName", &FRIENDLY_NAME)?;
    object.set_value("Copyright", &"Hollerboard contributors")?;
    object.set_value("APOInterface0", &format!("{{{INTERFACE:?}}}"))?;
    for (name, value) in [
        ("MajorVersion", 1),
        ("MinorVersion", 0),
        ("Flags", 15),
        ("MinInputConnections", 1),
        ("MaxInputConnections", 1),
        ("MinOutputConnections", 1),
        ("MaxOutputConnections", 1),
        ("MaxInstances", u32::MAX),
        ("NumAPOInterfaces", 1),
    ] {
        object.set_value(name, &value)?;
    }
    Ok(())
}

fn unregister(machine: &RegKey) -> Result<()> {
    let id = class_id();
    if let Ok(store) = machine.open_subkey(STORE) {
        let audio = machine.open_subkey_with_flags(AUDIO, KEY_QUERY_VALUE | KEY_SET_VALUE)?;
        restore(&audio, &store)?;
    }
    for path in [
        format!(r"SOFTWARE\Classes\CLSID\{id}"),
        format!(r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{id}"),
        STORE.to_owned(),
    ] {
        ignore_missing(machine.delete_subkey_all(path))?;
    }
    let folder = library_folder()?;
    if folder.exists() {
        for file in [LIBRARY, SECTION_FILE] {
            retry(|| ignore_missing(fs::remove_file(folder.join(file))))
                .context("cannot delete the effect")?;
        }
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

/// Lets the audio service load effects without a trusted signature.
fn allow_unsigned(machine: &RegKey) -> Result<()> {
    let audio = machine.open_subkey_with_flags(AUDIO, KEY_QUERY_VALUE | KEY_SET_VALUE)?;
    if audio.get_value::<u32, _>(UNPROTECTED).is_ok_and(|value| value == 1) {
        return Ok(());
    }
    let (store, _) = machine.create_subkey(STORE)?;
    set_with_backup(&audio, &store, UNPROTECTED, |name| audio.set_value(name, &1u32))
}

/// Restarts the audio service around a change, even if the change fails.
fn with_audio_stopped(change: impl FnOnce() -> Result<()>) -> Result<()> {
    let _ = service("stop");
    let result = change();
    let started = service("start");
    result.and(started)
}

fn service(action: &str) -> Result<()> {
    let root: String = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")?
        .get_value("SystemRoot")?;
    let status = Command::new(Path::new(&root).join(r"System32\net.exe"))
        .args([action, "audiosrv", "/y"])
        .creation_flags(CREATE_NO_WINDOW)
        .status()?;
    ensure!(status.success(), "cannot {action} the Windows audio service");
    Ok(())
}

#[cfg(test)]
mod tests {
    use winreg::enums::HKEY_CURRENT_USER;

    use super::*;

    const VENDOR: &str = "{27384E53-9860-0AC3-9519-C60EBCAA2C71}";

    struct Sandbox {
        path: String,
        properties: RegKey,
        backup: RegKey,
    }

    impl Sandbox {
        fn new(name: &str) -> Self {
            let path = format!(r"SOFTWARE\Hollerboard Tests\{}-{name}", std::process::id());
            let (root, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(&path).unwrap();
            let (properties, _) = root.create_subkey("FxProperties").unwrap();
            let (backup, _) = root.create_subkey("Backup").unwrap();
            Self { path, properties, backup }
        }

        fn snapshot(&self) -> Vec<(String, Vec<u8>, String)> {
            let mut values: Vec<_> = self
                .properties
                .enum_values()
                .flatten()
                .map(|(name, value)| (name, value.bytes.to_vec(), format!("{:?}", value.vtype)))
                .collect();
            values.sort();
            values
        }

        fn slot(&self, slot: u32) -> String {
            self.properties.get_value(effect_name(slot)).unwrap_or_default()
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let user = RegKey::predef(HKEY_CURRENT_USER);
            let _ = user.delete_subkey_all(&self.path);
            let _ = user.delete_subkey(r"SOFTWARE\Hollerboard Tests");
        }
    }

    #[test]
    fn lives_next_to_another_effect_and_leaves_no_trace() {
        let sandbox = Sandbox::new("neighbour");
        sandbox.properties.set_value(effect_name(7), &VENDOR).unwrap();
        sandbox.properties.set_value(modes_name(7), &vec![DEFAULT_MODE]).unwrap();
        sandbox.properties.set_value(DISABLE_EFFECTS, &1u32).unwrap();
        let before = sandbox.snapshot();

        attach(&sandbox.properties, &sandbox.backup).unwrap();
        attach(&sandbox.properties, &sandbox.backup).unwrap();
        assert_eq!(sandbox.slot(7), VENDOR);
        assert_eq!(sandbox.slot(6), class_id());
        assert_eq!(sandbox.properties.get_value::<u32, _>(DISABLE_EFFECTS).unwrap(), 0);

        detach(&sandbox.properties, &sandbox.backup).unwrap();
        assert_eq!(sandbox.snapshot(), before);
    }

    #[test]
    fn keeps_legacy_effects_working() {
        let sandbox = Sandbox::new("legacy");
        sandbox.properties.set_value(effect_name(1), &VENDOR).unwrap();
        attach(&sandbox.properties, &sandbox.backup).unwrap();
        assert_eq!(sandbox.slot(2), class_id());
        assert!(SLOTS.iter().all(|&slot| sandbox.slot(slot).is_empty()));
    }

    #[test]
    fn refuses_when_every_slot_is_taken() {
        let sandbox = Sandbox::new("full");
        for slot in SLOTS {
            sandbox.properties.set_value(effect_name(slot), &VENDOR).unwrap();
        }
        let before = sandbox.snapshot();
        assert!(attach(&sandbox.properties, &sandbox.backup).is_err());
        assert_eq!(sandbox.snapshot(), before);
    }

    #[test]
    fn does_not_undo_a_driver_update() {
        let sandbox = Sandbox::new("update");
        attach(&sandbox.properties, &sandbox.backup).unwrap();
        sandbox.properties.set_value(effect_name(6), &VENDOR).unwrap();
        let updated = sandbox.snapshot();
        detach(&sandbox.properties, &sandbox.backup).unwrap();
        assert_eq!(sandbox.snapshot(), updated);
    }

    #[test]
    fn only_real_ids_reach_the_registry() {
        let guid = "{075de4a2-1347-492e-b041-1b060cc6ac35}";
        assert_eq!(endpoint_of(&format!("wasapi:{{0.0.1.00000000}}.{guid}")).as_deref(), Some(guid));
        assert!(endpoint_of("alsa:default").is_none());
        assert!(!is_guid(r"{075de4a2-1347-492e-b041-1b060cc6ac35}\.."));
        assert!(!is_guid(r"..\..\Render"));
        assert_eq!(class_id().to_uppercase(), "{5F1D7C1E-8A0B-4C55-9D43-2B7E60F1A9C4}");
    }
}
