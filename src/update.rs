//! Looks for a newer release on GitHub, when asked to or when automatic updates are on.

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::download::agent;

pub const PAGE: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://api.github.com/repos/Tsprnay/hollerboard/releases/latest";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[cfg_attr(not(windows), allow(dead_code))]
    assets: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    /// The archive this copy can install by itself.
    pub archive: Option<Asset>,
}

pub fn check() -> Result<Option<Update>> {
    check_at(LATEST, VERSION)
}

fn check_at(link: &str, current: &str) -> Result<Option<Update>> {
    let mut response = agent().get(link).call().context("cannot check for updates")?;
    let release: Release = response.body_mut().read_json().context("cannot check for updates")?;
    let version = release.tag_name.trim_start_matches('v').to_owned();
    let latest = parse(&version).context("the latest release has an unknown version")?;
    if Some(latest) <= parse(current) {
        return Ok(None);
    }
    #[cfg(windows)]
    let archive = {
        let name = install::archive_name(&version, crate::portable_folder().is_some());
        release.assets.into_iter().find(|asset| asset.name == name)
    };
    #[cfg(not(windows))]
    let archive = None;
    Ok(Some(Update { version, archive }))
}

fn parse(version: &str) -> Option<[u64; 3]> {
    let parts: Option<Vec<u64>> = version.split('.').map(|part| part.parse().ok()).collect();
    parts?.try_into().ok()
}

#[cfg(windows)]
pub mod install {
    use std::{
        env, fs,
        io::{Cursor, Read},
        path::{Path, PathBuf},
        thread,
        time::Duration,
    };

    use anyhow::{Context, Result, ensure};
    use sha2::{Digest, Sha256};
    use zip::ZipArchive;

    use super::Asset;
    use crate::download::agent;

    const MAX_BYTES: u64 = 100 * 1024 * 1024;
    const PROGRAM: &str = "hollerboard.exe";
    const SHIPPED: [&str; 7] = [
        "hollerboard_mic.dll",
        "README.md",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "NOTICE",
        "THIRD_PARTY_LICENSES.html",
        "portable",
    ];
    const OLD: &str = ".old";
    const NEW: &str = ".new";

    pub fn archive_name(version: &str, portable: bool) -> String {
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        let suffix = if portable { "-portable" } else { "" };
        format!("hollerboard-{version}-windows-{arch}{suffix}.zip")
    }

    pub fn install(asset: &Asset) -> Result<()> {
        let program = env::current_exe()?;
        let folder = program.parent().context("the program has no folder")?;
        let digest = asset.digest.as_deref().context("the release has no checksum")?;
        let mut response =
            agent().get(&asset.browser_download_url).call().context("cannot download the update")?;
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_to_vec()
            .context("cannot download the update")?;
        verify(&bytes, digest)?;
        replace(folder, unpack(&bytes)?)
    }

    fn verify(bytes: &[u8], digest: &str) -> Result<()> {
        let sum: String = Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect();
        ensure!(digest.strip_prefix("sha256:") == Some(&sum), "the downloaded update is damaged");
        Ok(())
    }

    /// Everything in a release archive lies in a single folder.
    fn unpack(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).context("cannot open the update")?;
        let mut files = Vec::new();
        for index in 0..archive.len() {
            let file = archive.by_index(index)?;
            if file.is_dir() {
                continue;
            }
            let name = file.name()?.split_once('/').map_or("", |(_, name)| name).to_owned();
            let plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
            ensure!(!name.is_empty() && name.chars().all(plain), "unexpected file in the update");
            let mut content = Vec::new();
            file.take(MAX_BYTES).read_to_end(&mut content).context("cannot unpack the update")?;
            files.push((name, content));
        }
        ensure!(files.iter().any(|(name, _)| name == PROGRAM), "the update has no program");
        Ok(files)
    }

    fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        name.into()
    }

    /// Windows does not let a running program be overwritten, but it can be renamed.
    fn replace(folder: &Path, files: Vec<(String, Vec<u8>)>) -> Result<()> {
        let paths: Vec<PathBuf> = files.iter().map(|(name, _)| folder.join(name)).collect();
        for (path, (_, content)) in paths.iter().zip(&files) {
            if let Err(error) = fs::write(with_suffix(path, NEW), content) {
                discard(&paths);
                return Err(error).context("cannot write to the program folder");
            }
        }
        for (done, path) in paths.iter().enumerate() {
            if let Err(error) = swap(path) {
                for path in &paths[..done] {
                    let _ = fs::remove_file(path);
                    let _ = fs::rename(with_suffix(path, OLD), path);
                }
                discard(&paths);
                return Err(error).context("cannot replace the program");
            }
        }
        Ok(())
    }

    fn swap(path: &Path) -> std::io::Result<()> {
        let old = with_suffix(path, OLD);
        let _ = fs::remove_file(&old);
        let existed = path.exists();
        if existed {
            fs::rename(path, &old)?;
        }
        fs::rename(with_suffix(path, NEW), path).inspect_err(|_| {
            if existed {
                let _ = fs::rename(&old, path);
            }
        })
    }

    fn discard(paths: &[PathBuf]) {
        for path in paths {
            let _ = fs::remove_file(with_suffix(path, NEW));
        }
    }

    /// Removes what the previous version left behind. It may still be closing.
    pub fn clean_up() {
        let Ok(program) = env::current_exe() else { return };
        if !with_suffix(&program, OLD).exists() {
            return;
        }
        thread::spawn(move || {
            let old = with_suffix(&program, OLD);
            for _ in 0..50 {
                if fs::remove_file(&old).is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(200));
            }
            for name in SHIPPED {
                let _ = fs::remove_file(with_suffix(&program.with_file_name(name), OLD));
            }
        });
    }

    #[cfg(test)]
    mod tests {
        use std::io::Write;

        use zip::{ZipWriter, write::SimpleFileOptions};

        use super::*;

        fn archive(files: &[(&str, &str)]) -> Vec<u8> {
            let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
            for (name, content) in files {
                writer.start_file(*name, SimpleFileOptions::default()).unwrap();
                writer.write_all(content.as_bytes()).unwrap();
            }
            writer.finish().unwrap().into_inner()
        }

        #[test]
        fn replaces_the_program_and_keeps_the_library() {
            let folder = tempfile::tempdir().unwrap();
            let read = |name: &str| fs::read_to_string(folder.path().join(name)).unwrap();
            fs::write(folder.path().join(PROGRAM), "one").unwrap();
            fs::write(folder.path().join("library.toml"), "mine").unwrap();

            let files = unpack(&archive(&[("h/hollerboard.exe", "two"), ("h/NOTICE", "n")])).unwrap();
            replace(folder.path(), files).unwrap();
            assert_eq!(read(PROGRAM), "two");
            assert_eq!(read("hollerboard.exe.old"), "one");
            assert_eq!(read("NOTICE"), "n");
            assert_eq!(read("library.toml"), "mine");
        }

        #[test]
        fn a_failed_update_changes_nothing() {
            let folder = tempfile::tempdir().unwrap();
            fs::write(folder.path().join(PROGRAM), "one").unwrap();
            // The second file cannot be put aside, because a folder is in the way.
            fs::write(folder.path().join("NOTICE"), "old").unwrap();
            fs::create_dir_all(folder.path().join("NOTICE.old").join("x")).unwrap();

            let files = vec![(PROGRAM.to_owned(), b"two".to_vec()), ("NOTICE".to_owned(), b"new".to_vec())];
            assert!(replace(folder.path(), files).is_err());
            assert_eq!(fs::read_to_string(folder.path().join(PROGRAM)).unwrap(), "one");
            assert_eq!(fs::read_to_string(folder.path().join("NOTICE")).unwrap(), "old");
            assert!(!folder.path().join("hollerboard.exe.new").exists());
        }

        #[test]
        fn refuses_strange_archives() {
            assert!(unpack(&archive(&[("h/readme", "")])).is_err());
            assert!(unpack(&archive(&[("h/hollerboard.exe", ""), ("h/../evil.exe", "")])).is_err());
            assert!(unpack(&archive(&[("h/hollerboard.exe", ""), (r"h/..\evil.exe", "")])).is_err());
            assert!(unpack(b"not a zip").is_err());
        }

        #[test]
        fn checks_the_sum() {
            let sum = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
            assert!(verify(b"abc", sum).is_ok());
            assert!(verify(b"abd", sum).is_err());
            assert!(verify(b"abc", "md5:900150983cd24fb0d6963f7d28e17f72").is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::tests::serve;

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(parse("0.10.0") > parse("0.9.9"));
        assert_eq!(parse("1.0"), None);
        assert_eq!(parse("1.0.0-beta"), None);
    }

    #[test]
    fn finds_only_newer_releases() {
        let release = |version: &str| {
            let names = ["x64", "arm64"].map(|arch| {
                format!(
                    r#"{{"name":"hollerboard-{version}-windows-{arch}.zip","browser_download_url":"u","digest":"sha256:00"}}"#
                )
            });
            serve(
                "application/json",
                format!(r#"{{"tag_name":"v{version}","assets":[{}]}}"#, names.join(",")).into(),
            )
        };
        assert_eq!(check_at(&release("0.2.0"), "0.2.0").unwrap(), None);
        assert_eq!(check_at(&release("0.1.9"), "0.2.0").unwrap(), None);
        let update = check_at(&release("0.10.0"), "0.2.0").unwrap().unwrap();
        assert_eq!(update.version, "0.10.0");
        assert_eq!(update.archive.is_some(), cfg!(windows));
    }
}
