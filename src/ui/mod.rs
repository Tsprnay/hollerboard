mod dialogs;
mod grid;
mod icons;
mod swatches;
pub mod theme;
mod transport;

use eframe::egui::{
    self, Align, Button, CentralPanel, Frame, Key, Layout, Margin, Panel, RichText, Sense, Vec2,
};

use icons::Icon;

use crate::{
    app::App,
    audio::{decode::EXTENSIONS, engine::Status},
    library::View,
    soundpad,
};

#[cfg(not(windows))]
const GUIDE_URL: &str = "https://github.com/Tsprnay/hollerboard#macos-and-linux";

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let dropped: Vec<_> =
        ctx.input(|input| input.raw.dropped_files.iter().map(|file| file.path().to_owned()).collect());
    app.add_files(dropped);

    let panel = |x, y| Frame::new().fill(theme::PANEL).inner_margin(Margin::symmetric(x, y));
    Panel::top("header").frame(panel(16, 12)).show(ui, |ui| header(app, ui));
    Panel::bottom("transport").frame(panel(16, 12)).show(ui, |ui| transport::show(app, ui));
    Panel::left("sidebar")
        .resizable(false)
        .exact_size(200.0)
        .frame(panel(12, 14))
        .show(ui, |ui| sidebar(app, ui));
    CentralPanel::default().frame(Frame::new().fill(theme::BACKGROUND).inner_margin(Margin::same(16))).show(
        ui,
        |ui| {
            notices(app, ui);
            grid::show(app, ui);
        },
    );

    dialogs::show(app, &ctx);
    if ctx.input(|input| !input.raw.hovered_files.is_empty()) {
        drop_overlay(app, &ctx);
    }
}

fn header(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    row(ui, 32.0, |ui| {
        ui.label(RichText::new("hollerboard").heading().strong().color(theme::ACCENT));
        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(text.settings).clicked() {
                app.refresh_devices();
                app.settings_open = true;
            }
            if primary(ui, &format!("+ {}", text.add_sounds)).clicked()
                && let Some(files) = rfd::FileDialog::new()
                    .add_filter(text.audio, &[EXTENSIONS, &[soundpad::EXTENSION]].concat())
                    .pick_files()
            {
                app.add_files(files);
            }
            if ui.button(text.add_link).clicked() {
                app.link = Some(Default::default());
            }
            view_menu(app, ui);
            let search = egui::TextEdit::singleline(&mut app.query)
                .hint_text(text.search)
                .margin(Margin::symmetric(10, 6))
                .desired_width(f32::INFINITY);
            ui.add(search);
        });
    });
}

fn view_menu(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    let view = &mut app.library.settings.view;
    let icon = match view {
        View::Tiles => Icon::Tiles,
        View::Compact => Icon::Compact,
        View::Table => Icon::Table,
    };
    let response = icons::button(ui, icon, theme::TEXT, text.view);
    egui::Popup::menu(&response).show(|ui| {
        ui.spacing_mut().button_padding.x = 10.0;
        for (option, name) in
            [(View::Tiles, text.tiles), (View::Compact, text.compact_tiles), (View::Table, text.table)]
        {
            if ui.selectable_value(view, option, name).clicked() {
                ui.close();
            }
        }
    });
}

fn sidebar(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    let count = |category| app.library.filter(category, "").len();
    let mut rows = vec![(None, text.all_sounds.to_owned(), count(None))];
    rows.extend(app.library.categories.iter().map(|c| (Some(c.id), c.name.clone(), count(Some(c.id)))));

    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        for (id, name, count) in rows {
            let response = category_row(ui, &name, count, app.category == id);
            if response.clicked() {
                app.category = id;
            }
            if let Some(id) = id {
                response.context_menu(|ui| {
                    if ui.button(text.delete_category).clicked() {
                        app.library.remove_category(id);
                        if app.category == Some(id) {
                            app.category = None;
                        }
                        ui.close();
                    }
                });
            }
        }
        ui.add_space(6.0);
        new_category(app, ui);
    });
}

fn category_row(ui: &mut egui::Ui, name: &str, count: usize, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    let fill = match (selected, response.hovered()) {
        (true, _) => theme::CARD_ACTIVE,
        (false, true) => theme::CARD,
        (false, false) => theme::PANEL,
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 8.0, fill);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let color = if selected { theme::ACCENT } else { theme::TEXT };
    let number = painter.text(
        rect.right_center() - Vec2::new(10.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        count,
        egui::TextStyle::Small.resolve(ui.style()),
        theme::MUTED,
    );
    let label = elided(ui, name, font, color, number.left() - rect.left() - 20.0, 1);
    let position = rect.left_center() + Vec2::new(10.0, -label.size().y / 2.0);
    painter.galley(position, label, color);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, name));
    response
}

fn new_category(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    let Some(name) = &mut app.new_category else {
        let button =
            Button::new(RichText::new(format!("+ {}", text.new_category)).color(theme::MUTED)).frame(false);
        if ui.add(button).clicked() {
            app.new_category = Some(String::new());
        }
        return;
    };
    let response =
        ui.add(egui::TextEdit::singleline(name).hint_text(text.name).margin(Margin::symmetric(10, 6)));
    if response.lost_focus() {
        let name = name.trim().to_owned();
        if !name.is_empty() && !ui.input(|input| input.key_pressed(Key::Escape)) {
            app.category = Some(app.library.add_category(&name));
        }
        app.new_category = None;
    } else {
        response.request_focus();
    }
}

fn notices(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    let card = Frame::new().fill(theme::CARD).corner_radius(10).inner_margin(Margin::symmetric(14, 8));
    if let Some(message) = app.message.clone() {
        card.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(text.close).clicked() {
                        app.message = None;
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(message).color(theme::ERROR)).wrap());
                    });
                });
            });
        });
    }
    #[cfg(windows)]
    if app.engine.virtual_mic_status == Status::Off && app.effect_task.is_none() {
        card.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(text.not_connected);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary(ui, text.connect).clicked() {
                        app.refresh_devices();
                        app.settings_open = true;
                    }
                });
            });
        });
    }
    #[cfg(not(windows))]
    if app.library.settings.virtual_output == crate::library::VirtualOutput::Auto
        && app.engine.virtual_mic_status == Status::Off
    {
        card.show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(text.no_cable);
                ui.hyperlink_to(text.how_to_install, GUIDE_URL);
            });
        });
    }
}

fn drop_overlay(app: &App, ctx: &egui::Context) {
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop"));
    let painter = ctx.layer_painter(layer);
    let rect = ctx.content_rect();
    painter.rect_filled(rect, 0.0, theme::BACKGROUND.gamma_multiply(0.85));
    painter.rect_stroke(rect.shrink(16.0), 14.0, (2.0, theme::ACCENT), egui::StrokeKind::Inside);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        app.text().drop_here,
        egui::FontId::proportional(24.0),
        theme::ACCENT,
    );
}

fn row(ui: &mut egui::Ui, height: f32, contents: impl FnOnce(&mut egui::Ui)) {
    let size = Vec2::new(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), contents);
}

fn primary(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let text = RichText::new(label).color(theme::BACKGROUND).strong();
    ui.add(Button::new(text).fill(theme::ACCENT).stroke(egui::Stroke::NONE))
}

fn elided(
    ui: &egui::Ui,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    width: f32,
    rows: usize,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = rows == 1;
    ui.painter().layout_job(job)
}

fn clock(seconds: f32) -> String {
    let total = seconds.round() as u32;
    format!("{}:{:02}", total / 60, total % 60)
}

#[cfg(test)]
mod tests {
    #[test]
    fn clock_pads_seconds() {
        assert_eq!(super::clock(0.2), "0:00");
        assert_eq!(super::clock(65.4), "1:05");
        assert_eq!(super::clock(600.0), "10:00");
    }
}
