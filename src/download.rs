//! Fetches a sound from a direct link.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use ureq::{
    Agent,
    http::Uri,
    tls::{RootCerts, TlsConfig, TlsProvider},
};

use crate::audio::{
    Audio,
    decode::{EXTENSIONS, decode_bytes},
};

const MAX_BYTES: u64 = 100 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(120);
const MAX_NAME: usize = 80;

pub struct Download {
    pub name: String,
    pub audio: Arc<Audio>,
    extension: String,
    bytes: Vec<u8>,
}

pub fn agent() -> Agent {
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier);
    Agent::config_builder().timeout_global(Some(TIMEOUT)).tls_config(tls.build()).build().into()
}

pub fn fetch(link: &str) -> Result<Download> {
    let link = link.trim();
    let uri: Uri = link.parse().context("this is not a link")?;
    if !matches!(uri.scheme_str(), Some("http" | "https")) {
        bail!("the link must start with http:// or https://");
    }
    let mut response = agent().get(link).call().context("cannot download the file")?;
    let kind = response.body().mime_type().unwrap_or_default().to_owned();
    if kind == "text/html" {
        bail!("this link opens a web page, not an audio file");
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_vec()
        .context("cannot download the file")?;

    let (name, extension) = file_name(uri.path());
    let extension = extension.or_else(|| extension_of(&kind).map(str::to_owned));
    let audio = decode_bytes(bytes.clone(), extension.as_deref())?;
    Ok(Download { name, audio: Arc::new(audio), extension: extension.unwrap_or("mp3".into()), bytes })
}

impl Download {
    pub fn save(&self, folder: &Path) -> Result<PathBuf> {
        fs::create_dir_all(folder)?;
        let path = (1..)
            .map(|number| match number {
                1 => folder.join(format!("{}.{}", self.name, self.extension)),
                _ => folder.join(format!("{} ({number}).{}", self.name, self.extension)),
            })
            .find(|path| !path.exists())
            .context("no free file name")?;
        fs::write(&path, &self.bytes).with_context(|| format!("cannot write {}", path.display()))?;
        Ok(path)
    }
}

/// Splits the last part of a link into a safe file name and a known extension.
fn file_name(path: &str) -> (String, Option<String>) {
    let last = path.rsplit('/').next().unwrap_or_default();
    let last = percent_encoding::percent_decode_str(last).decode_utf8_lossy();
    let (stem, extension) = match last.rsplit_once('.') {
        Some((stem, end)) if EXTENSIONS.contains(&end.to_lowercase().as_str()) => {
            (stem, Some(end.to_lowercase()))
        }
        _ => (&*last, None),
    };
    let safe = |c: char| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { ' ' } else { c };
    let name: String = stem.chars().map(safe).take(MAX_NAME).collect();
    let name = name.trim_matches([' ', '.']);
    (if name.is_empty() { "sound".to_owned() } else { name.to_owned() }, extension)
}

fn extension_of(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/ogg" | "application/ogg" => "ogg",
        "audio/mp4" | "audio/x-m4a" | "video/mp4" => "m4a",
        "audio/aac" => "aac",
        "audio/aiff" | "audio/x-aiff" => "aiff",
        _ => return None,
    })
}

#[cfg(test)]
pub mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    use super::*;
    use crate::audio::decode::tests::write_wav;

    /// Answers a single request and returns the address to ask.
    pub fn serve(kind: &str, body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        });
        format!("http://{address}")
    }

    #[test]
    fn downloads_and_saves_without_overwriting() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("source.wav");
        write_wav(&source, 48_000, 1, &[8_192; 4_800]);
        let bytes = fs::read(&source).unwrap();

        let link = serve("audio/wav", bytes.clone()) + "/files/Big%20Horn.wav?key=1";
        let download = fetch(&link).unwrap();
        assert_eq!(download.audio.frames.len(), 4_800);

        let sounds = folder.path().join("sounds");
        assert_eq!(download.save(&sounds).unwrap(), sounds.join("Big Horn.wav"));
        assert_eq!(download.save(&sounds).unwrap(), sounds.join("Big Horn (2).wav"));
        assert_eq!(fs::read(sounds.join("Big Horn.wav")).unwrap(), bytes);
    }

    #[test]
    fn refuses_pages_and_other_schemes() {
        let page = serve("text/html; charset=utf-8", b"<html></html>".to_vec());
        assert!(fetch(&page).err().unwrap().to_string().contains("web page"));
        assert!(fetch("file:///etc/passwd").is_err());
        assert!(fetch("not a link").is_err());
    }

    #[test]
    fn names_are_safe() {
        assert_eq!(file_name("/a/b/Boom.MP3"), ("Boom".into(), Some("mp3".into())));
        assert_eq!(file_name("/%D0%97%D0%B2%D1%83%D0%BA.ogg"), ("Звук".into(), Some("ogg".into())));
        assert_eq!(file_name("/..%2F..%5Cevil.wav"), ("evil".into(), Some("wav".into())));
        assert_eq!(file_name("/sound.php"), ("sound.php".into(), None));
        assert_eq!(file_name("/"), ("sound".into(), None));
    }
}
