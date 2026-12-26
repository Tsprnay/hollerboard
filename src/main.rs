#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod download;
#[cfg(windows)]
mod effect;
mod hotkeys;
mod i18n;
mod library;
mod starter;
mod ui;

use std::path::PathBuf;

use eframe::egui;

fn main() -> eframe::Result {
    #[cfg(windows)]
    {
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        if let Some((effect::setup::ARGUMENT, rest)) = arguments.split_first().map(|(a, b)| (a.as_str(), b)) {
            std::process::exit(effect::setup::main(rest));
        }
    }

    let icon =
        eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("hollerboard")
            .with_inner_size([940.0, 640.0])
            .with_min_inner_size([640.0, 420.0])
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "Hollerboard",
        options,
        Box::new(|cc| {
            ui::theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::App::new(&cc.egui_ctx, library_path())))
        }),
    )
}

/// The portable build ships with a `portable` marker and keeps its data next to the program.
fn library_path() -> PathBuf {
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned()));
    if let Some(folder) = beside.filter(|folder| folder.join("portable").exists()) {
        return folder.join("library.toml");
    }
    directories::ProjectDirs::from("", "", "hollerboard")
        .map(|dirs| dirs.config_dir().join("library.toml"))
        .unwrap_or_else(|| "library.toml".into())
}
