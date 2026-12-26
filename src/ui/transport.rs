use std::sync::atomic::Ordering::Relaxed;

use eframe::egui::{self, Align, Layout, RichText, Sense, Vec2};

use super::{
    clock,
    icons::{self, Icon},
    row, theme,
};
use crate::{
    app::App,
    audio::engine::{Route, Status},
};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        buttons(app, ui);
        seek_bar(app, ui);
    });
    row(ui, 34.0, |ui| {
        routes(app, ui);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| volumes(app, ui));
    });
}

fn clicked(ui: &mut egui::Ui, icon: Icon, hint: &str, highlighted: bool) -> bool {
    let color = if highlighted { theme::ACCENT } else { theme::TEXT };
    icons::button(ui, icon, color, hint).clicked()
}

fn buttons(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    let playing = !app.engine.playbacks().is_empty();
    let paused = app.engine.controls.paused.load(Relaxed);

    if clicked(ui, Icon::Previous, text.previous, false) {
        app.step(-1, ui.ctx());
    }
    if playing && !paused {
        if clicked(ui, Icon::Pause, text.pause, true) {
            app.toggle_pause();
        }
    } else if clicked(ui, Icon::Play, text.play, playing) {
        if playing {
            app.toggle_pause();
        } else {
            app.step(0, ui.ctx());
        }
    }
    if clicked(ui, Icon::Stop, text.stop, false) {
        app.stop();
    }
    if clicked(ui, Icon::Next, text.next, false) {
        app.step(1, ui.ctx());
    }
    if clicked(ui, Icon::Repeat, text.repeat, app.library.settings.looped) {
        app.library.settings.looped ^= true;
        app.apply_levels();
    }
}

fn seek_bar(app: &mut App, ui: &mut egui::Ui) {
    let current = app.engine.playbacks().last().map(|playback| {
        let position = playback.position.load(Relaxed) as f32 / playback.audio.rate as f32;
        (position.min(playback.audio.seconds()), playback.audio.seconds())
    });
    let (position, length) = current.unwrap_or_default();
    ui.monospace(clock(position));
    let width = (ui.available_width() - 48.0).max(40.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click_and_drag());
    let rail = egui::Rect::from_center_size(rect.center(), Vec2::new(rect.width(), 6.0));
    ui.painter().rect_filled(rail, 3.0, theme::OUTLINE);
    if length > 0.0 {
        let mut filled = rail;
        filled.set_width(rail.width() * position / length);
        ui.painter().rect_filled(filled, 3.0, theme::ACCENT);
        ui.painter().circle_filled(filled.right_center(), 7.0, theme::ACCENT);
        if let Some(pointer) = response.interact_pointer_pos() {
            app.engine.seek((pointer.x - rail.left()) / rail.width());
        }
    }
    ui.monospace(clock(length));
}

fn routes(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    ui.label(RichText::new(text.play_for).color(theme::MUTED));
    ui.spacing_mut().item_spacing.x = 4.0;
    for (route, label) in [
        (Route::Everyone, text.everyone),
        (Route::OnlyMe, text.only_me),
        (Route::OnlyOthers, text.only_others),
    ] {
        ui.selectable_value(&mut app.library.settings.route, route, label);
    }
}

fn volumes(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    ui.spacing_mut().slider_width = 80.0;
    ui.spacing_mut().item_spacing.x = 6.0;

    let muted = app.engine.controls.mic_muted.load(Relaxed);
    let connected = matches!(app.engine.mic_status, Status::Running(_));
    let settings = &mut app.library.settings;
    let mut changed = false;
    let mut slider = |ui: &mut egui::Ui, value: &mut f32, max: f32, hint: &str| {
        let slider = egui::Slider::new(value, 0.0..=max).show_value(false);
        let response = ui.add(slider);
        changed |= response.changed();
        response.on_hover_text(format!("{hint}: {:.0}%", *value * 100.0));
    };

    slider(ui, &mut settings.virtual_mic_volume, 1.0, text.others_volume);
    icons::label(ui, Icon::Speaker, text.others_volume);
    ui.add_space(8.0);
    slider(ui, &mut settings.monitor_volume, 1.0, text.monitor_volume);
    icons::label(ui, Icon::Headphones, text.monitor_volume);
    ui.add_space(8.0);
    slider(ui, &mut settings.mic_gain, 2.0, text.mic_volume);
    if changed {
        app.apply_levels();
    }

    let hint = if muted { text.unmute_mic } else { text.mute_mic };
    let color = match (connected, muted) {
        (false, _) => theme::MUTED,
        (true, true) => theme::ERROR,
        (true, false) => theme::TEXT,
    };
    let icon = if muted { Icon::MicOff } else { Icon::Mic };
    let button = ui.add_enabled_ui(connected, |ui| icons::button(ui, icon, color, hint)).inner;
    if button.clicked() {
        app.toggle_mute();
    }
}
