use eframe::egui::{self, Align, ComboBox, Frame, Id, Layout, Margin, Modal, RichText};

use super::{primary, swatches, theme};
#[cfg(not(windows))]
use crate::library::VirtualOutput;
#[cfg(windows)]
use crate::{app::EffectRequest, effect::setup};
use crate::{
    app::{App, CaptureTarget, LinkRequest, UpdateState},
    audio::{devices::DeviceInfo, engine::Status},
    hotkeys::{self, HotKey},
    i18n::Language,
    update,
};

pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.draft.is_some() {
        clip_editor(app, ctx);
    } else if app.link.is_some() {
        link(app, ctx);
    } else if app.settings_open {
        settings(app, ctx);
    }
}

fn modal(name: &str) -> Modal {
    let frame = Frame::new()
        .fill(theme::PANEL)
        .stroke(egui::Stroke::new(1.0, theme::OUTLINE))
        .corner_radius(14)
        .inner_margin(Margin::same(20));
    Modal::new(Id::unique(name)).frame(frame)
}

fn clip_editor(app: &mut App, ctx: &egui::Context) {
    let text = app.text();
    let Some(mut draft) = app.draft.take() else { return };
    let (mut save, mut cancel) = (false, false);
    let response = modal("clip").show(ctx, |ui| {
        ui.set_width(380.0);
        ui.heading(text.edit);
        ui.add_space(6.0);
        egui::Grid::new("clip").num_columns(2).spacing([16.0, 12.0]).show(ui, |ui| {
            ui.label(text.name);
            ui.add(
                egui::TextEdit::singleline(&mut draft.name)
                    .margin(Margin::symmetric(10, 6))
                    .desired_width(f32::INFINITY),
            );
            ui.end_row();

            ui.label(text.category);
            let categories = &app.library.categories;
            let selected = categories.iter().find(|c| Some(c.id) == draft.category);
            ComboBox::from_id_salt("category")
                .width(240.0)
                .selected_text(selected.map_or(text.no_category, |c| &c.name))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut draft.category, None, text.no_category);
                    for category in categories {
                        ui.selectable_value(&mut draft.category, Some(category.id), &category.name);
                    }
                });
            ui.end_row();

            ui.label(text.color);
            ui.horizontal(|ui| {
                if let Some(color) = swatches::show(ui, draft.color, text.clear) {
                    draft.color = color;
                }
                let mut custom = draft.color.unwrap_or(theme::ACCENT.to_array()[..3].try_into().unwrap());
                if ui.color_edit_button_srgb(&mut custom).changed() {
                    draft.color = Some(custom);
                }
            });
            ui.end_row();

            ui.label(text.volume);
            ui.spacing_mut().slider_width = 180.0;
            let percent = |value: f64, _| format!("{:.0}%", value * 100.0);
            ui.add(egui::Slider::new(&mut draft.gain, 0.0..=2.0).custom_formatter(percent));
            ui.end_row();

            ui.label(text.hotkey);
            hotkey_field(app, ui, CaptureTarget::Draft, &mut draft.hotkey);
            ui.end_row();
        });
        capture_hint(app, ui);

        ui.add_space(10.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            save = primary(ui, text.save).clicked();
            cancel = ui.button(text.cancel).clicked();
        });
    });
    cancel |= response.should_close() && app.capturing.is_none();
    if save || cancel {
        app.cancel_capture();
    }
    if !cancel {
        app.draft = Some(draft);
    }
    if save {
        app.save_draft();
    }
}

fn link(app: &mut App, ctx: &egui::Context) {
    let text = app.text();
    let Some(dialog) = &mut app.link else { return };
    let (mut request, mut cancel) = (None, false);
    let response = modal("link").show(ctx, |ui| {
        ui.set_width(440.0);
        ui.heading(text.link_title);
        ui.add_space(6.0);
        let busy = dialog.is_busy();
        let field = egui::TextEdit::singleline(&mut dialog.url)
            .hint_text(text.link_hint)
            .margin(Margin::symmetric(10, 6))
            .desired_width(f32::INFINITY);
        let field = ui.add_enabled(!busy, field);
        if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
            request = Some(LinkRequest::Listen);
        }
        if let Some(error) = &dialog.error {
            ui.add(egui::Label::new(RichText::new(error).color(theme::ERROR)).wrap());
        }
        ui.add_space(10.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let ready = !busy && !dialog.url.trim().is_empty();
            ui.add_enabled_ui(ready, |ui| {
                if primary(ui, text.save).clicked() {
                    request = Some(LinkRequest::Add);
                }
                if ui.button(text.listen).clicked() {
                    request = Some(LinkRequest::Listen);
                }
            });
            cancel = ui.button(text.cancel).clicked();
            if busy {
                ui.spinner();
                ui.label(RichText::new(text.downloading).color(theme::MUTED));
            }
        });
        request = request.filter(|_| !dialog.url.trim().is_empty());
    });
    if cancel || response.should_close() {
        app.close_link();
    } else if let Some(request) = request {
        app.request_link(request, ctx);
    }
}

fn hotkey_field(app: &mut App, ui: &mut egui::Ui, target: CaptureTarget, hotkey: &mut Option<HotKey>) {
    let text = app.text();
    ui.horizontal(|ui| {
        if app.capturing == Some(target) {
            ui.label(RichText::new(text.press_keys).color(theme::ACCENT));
            return;
        }
        let label = hotkey.map_or(text.assign.to_owned(), hotkeys::label);
        if ui.button(label).clicked() {
            app.begin_capture(target);
        }
        if hotkey.is_some() && ui.button(text.clear).clicked() {
            *hotkey = None;
        }
    });
}

fn capture_hint(app: &App, ui: &mut egui::Ui) {
    if app.capturing.is_some() && app.capture_hint {
        ui.label(RichText::new(app.text().needs_modifier).color(theme::MUTED));
    }
}

fn settings(app: &mut App, ctx: &egui::Context) {
    let text = app.text();
    let response = modal("settings").show(ctx, |ui| {
        ui.set_width(520.0);
        ui.heading(text.settings);
        let height = (ctx.content_rect().height() - 130.0).max(200.0);
        egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
            section(ui, text.audio);
            audio(app, ui);
            section(ui, text.hotkeys);
            shortcuts(app, ui);
            section(ui, text.behaviour);
            ui.checkbox(&mut app.library.settings.overlap, text.overlap);
            ui.horizontal(|ui| {
                ui.label(text.language);
                let current = &mut app.library.settings.language;
                ComboBox::from_id_salt("language").selected_text(current.native_name()).show_ui(ui, |ui| {
                    for (language, _, name) in Language::ALL {
                        ui.selectable_value(current, language, name);
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(text.import_soundpad).clicked() {
                        app.import_soundpad();
                    }
                });
            });
            section(ui, text.updates);
            ui.checkbox(&mut app.library.settings.auto_update, text.auto_update);
            updates(app, ui);
        });
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if primary(ui, text.close).clicked() {
                app.cancel_capture();
                app.settings_open = false;
            }
        });
    });
    if response.should_close() && app.capturing.is_none() {
        app.settings_open = false;
    }
}

fn updates(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    let busy = |ui: &mut egui::Ui, label: &str| {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(label);
        });
    };
    let mut check = false;
    match &app.update {
        UpdateState::Checking(_) => return busy(ui, text.checking),
        #[cfg(windows)]
        UpdateState::Installing(_) => return busy(ui, text.downloading),
        #[cfg(windows)]
        UpdateState::Installed => {
            ui.label(text.update_ready);
            if primary(ui, text.restart).clicked() {
                app.restart(ui.ctx());
            }
            return;
        }
        UpdateState::Available(update) => {
            ui.label(format!("{} {}", text.update_available, update.version));
            #[cfg(windows)]
            let archive = update.archive.clone();
            ui.horizontal(|ui| {
                #[cfg(windows)]
                if let Some(archive) = archive
                    && primary(ui, text.install_update).clicked()
                {
                    app.install_update(archive, ui.ctx());
                }
                if ui.button(text.open_page).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(update::PAGE));
                }
            });
            return;
        }
        UpdateState::Unknown => {
            ui.label(RichText::new(format!("Hollerboard {}", update::VERSION)).color(theme::MUTED));
        }
        UpdateState::Latest => {
            ui.label(RichText::new(format!("{} {}", text.up_to_date, update::VERSION)).color(theme::MUTED));
        }
        UpdateState::Failed(error) => {
            ui.label(RichText::new(error).color(theme::ERROR));
        }
    }
    ui.horizontal(|ui| {
        check = ui.button(text.check_updates).clicked();
        if matches!(app.update, UpdateState::Failed(_)) && ui.button(text.open_page).clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(update::PAGE));
        }
    });
    if check {
        app.check_updates(ui.ctx());
    }
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).strong().color(theme::ACCENT));
}

fn speakers(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    let mut monitor = app.library.settings.monitor_device.clone();
    ui.label(text.speakers);
    device_box(ui, "monitor", &app.devices.outputs, &mut monitor, text.system_default);
    status(ui, &app.engine.monitor_status);
    ui.end_row();
    if monitor != app.library.settings.monitor_device {
        app.library.settings.monitor_device = monitor;
        app.connect_monitor();
    }
}

#[cfg(windows)]
fn audio(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    let mut microphone = app.library.settings.mic_device.clone();
    egui::Grid::new("devices").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
        speakers(app, ui);
        ui.label(text.microphone);
        device_box(ui, "mic", &app.devices.inputs, &mut microphone, text.system_default);
        status(ui, &app.engine.virtual_mic_status);
        ui.end_row();
    });
    if microphone != app.library.settings.mic_device {
        app.library.settings.mic_device = microphone;
        app.effect_blocked = false;
    }

    let endpoint = app.microphone().and_then(|device| setup::endpoint_of(&device.id));
    let connected =
        endpoint.is_some_and(|endpoint| !app.effect_outdated && setup::connected().contains(&endpoint));
    let mut request = None;
    if app.effect_task.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(text.please_wait);
        });
        return;
    }
    if connected && app.effect_blocked {
        ui.label(RichText::new(text.effect_blocked).color(theme::ERROR));
        if ui.button(text.allow_unsigned).clicked() {
            request = Some(EffectRequest::EnableUnprotected);
        }
    } else {
        let hint = if connected { text.effect_ready } else { text.effect_hint };
        ui.label(RichText::new(hint).color(theme::MUTED));
    }
    ui.horizontal(|ui| {
        if connected {
            if ui.button(text.disconnect).clicked() {
                request = Some(EffectRequest::Disable);
            }
        } else if primary(ui, text.connect).clicked() {
            request = Some(EffectRequest::Enable);
        }
        if ui.button(text.refresh).clicked() {
            app.refresh_devices();
        }
    });
    if let Some(request) = request {
        app.change_effect(request, ui.ctx());
    }
}

#[cfg(not(windows))]
fn audio(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    let mut mic = app.library.settings.mic_device.clone();
    let mut output = app.library.settings.virtual_output.clone();
    let mut mix = app.library.settings.mic_enabled;

    egui::Grid::new("devices").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
        speakers(app, ui);
        ui.label(text.virtual_mic);
        let selected = match &output {
            VirtualOutput::Auto => text.automatic.to_owned(),
            VirtualOutput::Off => text.off.to_owned(),
            VirtualOutput::Device(id) => device_name(&app.devices.outputs, id),
        };
        ComboBox::from_id_salt("virtual").width(300.0).truncate().selected_text(selected).show_ui(ui, |ui| {
            ui.selectable_value(&mut output, VirtualOutput::Auto, text.automatic);
            ui.selectable_value(&mut output, VirtualOutput::Off, text.off);
            for device in &app.devices.outputs {
                ui.selectable_value(&mut output, VirtualOutput::Device(device.id.clone()), &device.name);
            }
        });
        status(ui, &app.engine.virtual_mic_status);
        ui.end_row();

        ui.label(text.microphone);
        ui.add_enabled_ui(mix, |ui| {
            device_box(ui, "mic", &app.devices.inputs, &mut mic, text.system_default)
        });
        status(ui, &app.engine.mic_status);
        ui.end_row();
    });
    ui.checkbox(&mut mix, text.mix_mic);

    if let Status::Running(name) = &app.engine.virtual_mic_status {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(text.choose_in_chat).color(theme::MUTED));
            ui.label(RichText::new(name).strong());
        });
    }
    if ui.button(text.refresh).clicked() {
        app.refresh_devices();
    }

    let settings = &mut app.library.settings;
    if (&output, &mic, mix) != (&settings.virtual_output, &settings.mic_device, settings.mic_enabled) {
        settings.virtual_output = output;
        settings.mic_device = mic;
        settings.mic_enabled = mix;
        app.connect_virtual_mic();
    }
}

fn device_box(
    ui: &mut egui::Ui,
    id: &str,
    devices: &[DeviceInfo],
    chosen: &mut Option<String>,
    default: &str,
) {
    let selected = chosen.as_ref().map_or(default.to_owned(), |id| device_name(devices, id));
    ComboBox::from_id_salt(id).width(300.0).truncate().selected_text(selected).show_ui(ui, |ui| {
        ui.selectable_value(chosen, None, default);
        for device in devices {
            ui.selectable_value(chosen, Some(device.id.clone()), &device.name);
        }
    });
}

fn device_name(devices: &[DeviceInfo], id: &str) -> String {
    devices.iter().find(|device| device.id == id).map_or("?".to_owned(), |device| device.name.clone())
}

fn status(ui: &mut egui::Ui, status: &Status) {
    let (color, hint) = match status {
        Status::Off => (theme::MUTED, ""),
        Status::Running(name) => (theme::GOOD, name.as_str()),
        Status::Failed(error) => (theme::ERROR, error.as_str()),
    };
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(18.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 5.0, color);
    if !hint.is_empty() {
        response.on_hover_text(hint);
    }
}

fn shortcuts(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    let settings = &app.library.settings;
    let before =
        (settings.hotkeys_enabled, settings.stop_hotkey, settings.pause_hotkey, settings.mute_hotkey);
    let (mut enabled, mut stop, mut pause, mut mute) = before;

    ui.checkbox(&mut enabled, text.hotkeys_enabled);
    egui::Grid::new("shortcuts").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
        for (label, target, hotkey) in [
            (text.stop, CaptureTarget::Stop, &mut stop),
            (text.pause, CaptureTarget::Pause, &mut pause),
            (text.mute_mic, CaptureTarget::Mute, &mut mute),
        ] {
            ui.label(label);
            hotkey_field(app, ui, target, hotkey);
            ui.end_row();
        }
    });
    capture_hint(app, ui);

    if (enabled, stop, pause, mute) != before {
        let settings = &mut app.library.settings;
        settings.hotkeys_enabled = enabled;
        settings.stop_hotkey = stop;
        settings.pause_hotkey = pause;
        settings.mute_hotkey = mute;
        app.bind_hotkeys();
    }
}
