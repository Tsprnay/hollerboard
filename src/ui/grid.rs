use std::sync::atomic::Ordering::Relaxed;

use eframe::egui::{
    self, Align2, Color32, Painter, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextStyle, Vec2,
};

use super::{
    clock, elided,
    icons::{self, Icon},
    swatches, theme,
};
use crate::{
    app::{App, Draft},
    audio::engine::Route,
    hotkeys::{self, HotKey},
    library::{Clip, Color, View},
};

const PIN_WIDTH: f32 = 18.0;
const GAP: f32 = 10.0;

enum Request {
    Play(Route),
    Edit,
    Remove,
    Pin,
    Paint(Option<Color>),
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let clips = app.library.filter(app.category, &app.query);
    if clips.is_empty() {
        empty(app, ui);
        return;
    }

    let view = app.library.settings.view;
    let (min_width, height, gap) = match view {
        View::Tiles => (160.0, 92.0, GAP),
        View::Compact => (160.0, 38.0, 8.0),
        View::Table => (f32::INFINITY, 34.0, 4.0),
    };
    let columns = (((ui.available_width() + gap) / (min_width + gap)) as usize).max(1);
    let mut request = None;
    ui.spacing_mut().item_spacing = Vec2::splat(gap);
    if view == View::Table {
        table_header(app, ui);
    }
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(
        ui,
        height,
        clips.len().div_ceil(columns),
        |ui, rows| {
            let width = (ui.available_width() - gap * (columns - 1) as f32) / columns as f32;
            for row in clips.chunks(columns).skip(rows.start).take(rows.len()) {
                ui.horizontal(|ui| {
                    for &id in row {
                        if let Some(clip) = app.library.clip(id)
                            && let Some(chosen) = pad(app, ui, clip, Vec2::new(width, height))
                        {
                            request = Some((id, chosen));
                        }
                    }
                });
            }
        },
    );

    let Some((id, chosen)) = request else { return };
    match chosen {
        Request::Play(route) => app.play(id, route, ui.ctx()),
        Request::Remove => app.remove_clip(id),
        Request::Edit => {
            app.draft = app.library.clip(id).map(|clip| Draft {
                id,
                name: clip.name.clone(),
                category: clip.category,
                gain: clip.gain,
                hotkey: clip.hotkey,
                color: clip.color,
            });
        }
        Request::Pin => {
            if let Some(clip) = app.library.clip_mut(id) {
                clip.pinned = !clip.pinned;
            }
        }
        Request::Paint(color) => {
            if let Some(clip) = app.library.clip_mut(id) {
                clip.color = color;
            }
        }
    }
}

fn pad(app: &App, ui: &mut egui::Ui, clip: &Clip, size: Vec2) -> Option<Request> {
    let view = app.library.settings.view;
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let progress = app
        .engine
        .playbacks()
        .iter()
        .rev()
        .find(|playback| playback.clip == clip.id)
        .map(|playback| playback.position.load(Relaxed) as f32 / playback.audio.frames.len() as f32);

    let (mut fill, mut outline) = if progress.is_some() || response.is_pointer_button_down_on() {
        (theme::CARD_ACTIVE, theme::ACCENT)
    } else if response.hovered() || response.has_focus() {
        (theme::CARD_HOVER, theme::ACCENT_DARK)
    } else {
        (theme::CARD, theme::CARD)
    };
    if let Some([red, green, blue]) = clip.color {
        let color = Color32::from_rgb(red, green, blue);
        fill = fill.lerp_to_gamma(color, 0.25);
        if outline == theme::CARD {
            outline = theme::CARD.lerp_to_gamma(color, 0.6);
        }
    }
    let painter = ui.painter_at(rect);
    let (rounding, bar_offset) = if view == View::Tiles { (12.0, 7.0) } else { (8.0, 4.0) };
    painter.rect(rect, rounding, fill, Stroke::new(1.0, outline), StrokeKind::Inside);
    match view {
        View::Tiles => tile(ui, &painter, rect.shrink(12.0), clip),
        View::Compact => {
            let mut inner = rect.shrink2(Vec2::new(12.0, 0.0));
            if let Some(hotkey) = clip.hotkey {
                inner.max.x =
                    badge(&painter, ui, inner.right_center(), Align2::RIGHT_CENTER, hotkey).left() - 8.0;
            }
            title(ui, &painter, inner, clip);
        }
        View::Table => {
            let columns = Columns::new(rect);
            title(ui, &painter, columns.name, clip);
            let small = TextStyle::Small.resolve(ui.style());
            let category = app.library.categories.iter().find(|category| Some(category.id) == clip.category);
            if let Some(category) = category {
                let area = columns.category;
                let name = elided(ui, &category.name, small.clone(), theme::MUTED, area.width(), 1);
                let position = area.left_center() - Vec2::new(0.0, name.size().y / 2.0);
                painter.galley(position, name, theme::MUTED);
            }
            if clip.seconds > 0.0 {
                let position = columns.length.left_center();
                painter.text(position, Align2::LEFT_CENTER, clock(clip.seconds), small, theme::MUTED);
            }
            if let Some(hotkey) = clip.hotkey {
                badge(&painter, ui, columns.hotkey.left_center(), Align2::LEFT_CENTER, hotkey);
            }
        }
    }
    if let Some(progress) = progress {
        let bar = Rect::from_min_size(
            rect.left_bottom() + Vec2::new(12.0, -bar_offset),
            Vec2::new((rect.width() - 24.0) * progress.clamp(0.0, 1.0), 3.0),
        );
        painter.rect_filled(bar, 1.5, theme::ACCENT);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &clip.name));

    let text = app.text();
    let mut request = response.clicked().then_some(Request::Play(app.library.settings.route));
    response.context_menu(|ui| {
        for (label, chosen) in [
            (format!("{}: {}", text.play, text.everyone), Request::Play(Route::Everyone)),
            (format!("{}: {}", text.play, text.only_me), Request::Play(Route::OnlyMe)),
            (format!("{}: {}", text.play, text.only_others), Request::Play(Route::OnlyOthers)),
            (if clip.pinned { text.unpin } else { text.pin }.to_owned(), Request::Pin),
            (text.edit.to_owned(), Request::Edit),
            (text.remove.to_owned(), Request::Remove),
        ] {
            if ui.button(label).clicked() {
                request = Some(chosen);
                ui.close();
            }
        }
        ui.horizontal(|ui| {
            if let Some(color) = swatches::show(ui, clip.color, text.clear) {
                request = Some(Request::Paint(color));
                ui.close();
            }
        });
    });
    request
}

fn tile(ui: &egui::Ui, painter: &Painter, area: Rect, clip: &Clip) {
    let mut width = area.width();
    if clip.pinned {
        width -= PIN_WIDTH;
        icons::paint(painter, area.right_top() + Vec2::new(-5.0, 7.0), Icon::Pin, theme::ACCENT);
    }
    let name = elided(ui, &clip.name, TextStyle::Body.resolve(ui.style()), theme::TEXT, width, 2);
    painter.galley(area.min, name, theme::TEXT);
    if clip.seconds > 0.0 {
        let small = TextStyle::Small.resolve(ui.style());
        painter.text(area.left_bottom(), Align2::LEFT_BOTTOM, clock(clip.seconds), small, theme::MUTED);
    }
    if let Some(hotkey) = clip.hotkey {
        badge(painter, ui, area.max, Align2::RIGHT_BOTTOM, hotkey);
    }
}

/// The name on a single line, with the pin at the end.
fn title(ui: &egui::Ui, painter: &Painter, mut area: Rect, clip: &Clip) {
    if clip.pinned {
        icons::paint(painter, area.right_center() - Vec2::new(5.0, 0.0), Icon::Pin, theme::ACCENT);
        area.max.x -= PIN_WIDTH;
    }
    let name = elided(ui, &clip.name, TextStyle::Body.resolve(ui.style()), theme::TEXT, area.width(), 1);
    painter.galley(area.left_center() - Vec2::new(0.0, name.size().y / 2.0), name, theme::TEXT);
}

fn badge(painter: &Painter, ui: &egui::Ui, anchor: Pos2, align: Align2, hotkey: HotKey) -> Rect {
    let small = TextStyle::Small.resolve(ui.style());
    let label = painter.layout_no_wrap(hotkeys::label(hotkey), small, theme::ACCENT);
    let area = align.anchor_size(anchor, label.size() + Vec2::new(12.0, 6.0));
    painter.rect_filled(area, 6.0, theme::BACKGROUND);
    painter.galley(area.min + Vec2::new(6.0, 3.0), label, theme::ACCENT);
    area
}

struct Columns {
    name: Rect,
    category: Rect,
    length: Rect,
    hotkey: Rect,
}

impl Columns {
    fn new(row: Rect) -> Self {
        let mut rest = row.shrink2(Vec2::new(12.0, 0.0));
        let mut take = |width: f32| {
            let (left, column) = rest.split_left_right_at_x(rest.right() - width);
            rest = left;
            column.with_max_x(column.right() - GAP)
        };
        let hotkey = take(130.0);
        let length = take(80.0);
        let category = take(150.0);
        Self { name: rest.with_max_x(rest.right() - GAP), category, length, hotkey }
    }
}

fn table_header(app: &App, ui: &mut egui::Ui) {
    let text = app.text();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), Sense::hover());
    let columns = Columns::new(rect);
    for (column, name) in [
        (columns.name, text.name),
        (columns.category, text.category),
        (columns.length, text.length),
        (columns.hotkey, text.hotkey),
    ] {
        let name = elided(ui, name, TextStyle::Small.resolve(ui.style()), theme::MUTED, column.width(), 1);
        ui.painter().galley(column.min, name, theme::MUTED);
    }
}

fn empty(app: &mut App, ui: &mut egui::Ui) {
    let text = app.text();
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.36);
        if app.library.clips.is_empty() || app.query.is_empty() {
            ui.label(RichText::new(text.empty_title).size(22.0));
            ui.label(RichText::new(text.empty_hint).color(theme::MUTED));
            if app.library.clips.is_empty() {
                ui.add_space(8.0);
                if ui.button(text.starter_sounds).clicked() {
                    app.add_starter_sounds();
                }
                if ui.button(text.import_soundpad).clicked() {
                    app.import_soundpad();
                }
            }
        } else {
            ui.label(RichText::new(text.nothing_found).size(22.0));
        }
    });
}
