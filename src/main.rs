#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod download;
#[cfg(windows)]
mod effect;
mod hotkeys;
mod i18n;
mod library;
#[cfg(windows)]
mod soundpad;
mod starter;
mod ui;
mod update;

use std::{cell::Cell, path::PathBuf, rc::Rc};

use eframe::egui;

fn main() -> eframe::Result {
    #[cfg(windows)]
    {
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        if let Some((effect::setup::ARGUMENT, rest)) = arguments.split_first().map(|(a, b)| (a.as_str(), b)) {
            std::process::exit(effect::setup::main(rest));
        }
    }

    let program = std::env::current_exe();
    #[cfg(windows)]
    update::install::clean_up();
    let restart = Rc::new(Cell::new(false));
    let requested = restart.clone();

    let icon =
        eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("hollerboard")
            .with_inner_size([940.0, 720.0])
            .with_min_inner_size([640.0, 420.0])
            .with_icon(icon),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Hollerboard",
        options,
        Box::new(move |cc| {
            ui::theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::App::new(&cc.egui_ctx, library_path(), requested)))
        }),
    );
    // Only now are the hotkeys and the microphone free for the next copy.
    if let (true, Ok(program)) = (restart.get(), program) {
        let _ = std::process::Command::new(program).spawn();
    }
    result
}

/// The portable build ships with a `portable` marker and keeps its data next to the program.
fn portable_folder() -> Option<PathBuf> {
    let folder = std::env::current_exe().ok()?.parent()?.to_owned();
    folder.join("portable").exists().then_some(folder)
}

fn library_path() -> PathBuf {
    if let Some(folder) = portable_folder() {
        return folder.join("library.toml");
    }
    directories::ProjectDirs::from("", "", "hollerboard")
        .map(|dirs| dirs.config_dir().join("library.toml"))
        .unwrap_or_else(|| "library.toml".into())
}
