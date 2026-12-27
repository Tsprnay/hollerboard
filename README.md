<p align="center"><img src="assets/icon-256.png" width="112" alt=""></p>
<h1 align="center">Hollerboard</h1>
<p align="center">
  A soundboard for voice chat. Press a key, everyone hears it.
</p>
<p align="center">
  <a href="https://github.com/Tsprnay/hollerboard/actions/workflows/ci.yml"><img src="https://github.com/Tsprnay/hollerboard/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/Tsprnay/hollerboard/releases/latest"><img src="https://img.shields.io/github/v/release/Tsprnay/hollerboard?color=f9731c" alt="Release"></a>
  <a href="https://github.com/Tsprnay/hollerboard/releases"><img src="https://img.shields.io/github/downloads/Tsprnay/hollerboard/total?color=f9731c" alt="Downloads"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-f9731c" alt="License"></a>
  <a href="https://rustyard.store/apps/hollerboard/"><img src="https://rustyard.store/badge.svg" alt="Listed on Rustyard"></a>
</p>

<p align="center"><img src="docs/screenshot.png" width="860" alt="The main window with a grid of sounds"></p>

Hollerboard plays sound clips straight into your microphone. On Windows there is no
virtual cable to install and nothing to change in Discord or your game: keep using the
same microphone, and your friends hear both you and the sounds.

- Global hotkeys, including the numpad, that work while a game is in focus
- Play a sound for everyone, only for yourself, or only for others
- Separate volumes for your headphones, your friends and your voice
- Categories, search, drag and drop
- Colors for sounds, and pins that keep your favorites on top
- Tiles, small tiles or a table
- MP3, WAV, FLAC, OGG Vorbis, M4A/AAC and AIFF
- Twelve starter sounds, and more from any direct link to an audio file
- English, German, French, Spanish, Italian, Portuguese, Polish, Ukrainian and Russian
- Import of sounds, categories and hotkeys from Soundpad, and of sound packs with an `.spl` list
- Updates from Settings with one button, or automatically if you turn that on
- No account and no tracking. The network is used only for links you paste and for updates

## Download

Get the latest build from [Releases](https://github.com/Tsprnay/hollerboard/releases/latest).

| | Package | Portable |
| --- | --- | --- |
| Windows x64, ARM64 | `.zip` | `-portable.zip` |
| Linux x64, ARM64 | `.deb` | `-portable.tar.gz` |
| macOS Apple silicon, Intel | `.dmg` | |

On Windows, unpack the archive and run `hollerboard.exe`. The portable version keeps its
library next to the program, the others keep it in your user profile. Release notes link to the
VirusTotal scan of every file, and `SHA256SUMS` holds the checksums. To check that a
file was built from this repository, run `gh attestation verify <file> -R Tsprnay/hollerboard`.

The builds are not signed yet. Windows SmartScreen may show a warning, and macOS needs
a right click and **Open** the first time.

## Setting up

### Windows

1. Open **Settings** and choose the microphone you talk into.
2. Press **Connect microphone** and allow the administrator prompt. Windows restarts its
   audio, so calls drop for a few seconds.
3. Use the same microphone in your chat app as before.

If short sounds get cut off, turn off noise suppression in the chat app.

<details>
<summary>How it works, and what it changes</summary>

Hollerboard registers an [audio processing object][apo], the same kind of component that
sound card vendors use for effects. Windows runs it inside its audio service, where it
adds your sounds to the microphone signal. While Hollerboard is closed, your voice passes
through unchanged.

Setup copies one library to `Program Files\Hollerboard Microphone`, registers it, and
adds it to the effects of the chosen microphone. Existing effects stay in place.
**Disconnect** puts everything back, so press it before deleting Hollerboard.

The library has no paid signature yet. If Windows refuses to load it, Hollerboard offers
to allow unsigned audio effects (`DisableProtectedAudioDG`). That applies to the whole
system and may silence some copy-protected video, so it is never done without asking.

Programs that open the microphone in raw or exclusive mode skip all effects and will not
hear the sounds.

[apo]: https://learn.microsoft.com/windows-hardware/drivers/audio/audio-processing-object-architecture

</details>

### macOS and Linux

These systems need a virtual cable, which you choose as the microphone in your chat app.

- **macOS:** install [BlackHole 2ch](https://existential.audio/blackhole/). Hollerboard
  finds it by itself.
- **Linux:** create a sink with the command below. In **Settings**, choose `pipewire`,
  `pulse` or `default` as the virtual cable, then move that stream to the Hollerboard sink
  with `pavucontrol`. Global hotkeys need an X11 session.

```sh
pactl load-module module-null-sink sink_name=hollerboard \
  sink_properties=device.description=Hollerboard
```

## Building

You need [Rust](https://rustup.rs) 1.95 or newer, and `libasound2-dev libssl-dev` on Debian or Ubuntu.

```sh
cargo build --release --workspace
cargo test --workspace
```

## Contributing

Bug reports and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md)
first, especially the part about where code may come from.

## License

Copyright 2026 [Tsprnay](https://github.com/Tsprnay). If you use the code or share a modified version,
keep this copyright notice and the license text with it.

Hollerboard is available under the [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE)
license, at your option. Third-party licenses are included with every download.

Hollerboard is an independent project. It is not affiliated with or endorsed by
Leppsoft, the maker of Soundpad, or by the makers of the virtual cable listed above.
