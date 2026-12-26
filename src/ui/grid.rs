use std::sync::atomic::Ordering::Relaxed;

use eframe::egui::{self, Align2, Color32, Rect, RichText, Sense, Stroke, StrokeKind, TextStyle, Vec2};

use super::{
    clock, elided,
    icons::{self, Icon},
    swatches, theme,
};
use crate::{
    app::{App, Draft},
    audio::engine::Route,
    hotkeys,
    library::{Clip, Color},
};

const PAD_WIDTH: f32 = 160.0;
const PAD_HEIGHT: f32 = 92.0;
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

    let columns = (((ui.available_width() + GAP) / (PAD_WIDTH + GAP)) as usize).max(1);
    let mut request = None;
    ui.spacing_mut().item_spacing = Vec2::splat(GAP);
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(
        ui,
        PAD_HEIGHT,
        clips.len().div_ceil(columns),
        |ui, rows| {
            let width = (ui.available_width() - GAP * (columns - 1) as f32) / columns as f32;
            for row in clips.chunks(columns).skip(rows.start).take(rows.len()) {
                ui.horizontal(|ui| {
                    for &id in row {
                        if let Some(clip) = app.library.clip(id)
                            && let Some(chosen) = pad(app, ui, clip, width)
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

fn pad(app: &App, ui: &mut egui::Ui, clip: &Clip, width: f32) -> Option<Request> {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, PAD_HEIGHT), Sense::click());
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
    painter.rect(rect, 12.0, fill, Stroke::new(1.0, outline), StrokeKind::Inside);

    let inner = rect.shrink(12.0);
    let mut name_width = inner.width();
    if clip.pinned {
        name_width -= 18.0;
        icons::paint(&painter, inner.right_top() + Vec2::new(-5.0, 7.0), Icon::Pin, theme::ACCENT);
    }
    let name = elided(ui, &clip.name, TextStyle::Body.resolve(ui.style()), theme::TEXT, name_width, 2);
    painter.galley(inner.min, name, theme::TEXT);

    let small = TextStyle::Small.resolve(ui.style());
    if clip.seconds > 0.0 {
        painter.text(
            inner.left_bottom(),
            Align2::LEFT_BOTTOM,
            clock(clip.seconds),
            small.clone(),
            theme::MUTED,
        );
    }
    if let Some(hotkey) = clip.hotkey {
        let label = painter.layout_no_wrap(hotkeys::label(hotkey), small, theme::ACCENT);
        let badge = Rect::from_min_max(inner.max - label.size() - Vec2::new(12.0, 6.0), inner.max);
        painter.rect_filled(badge, 6.0, theme::BACKGROUND);
        painter.galley(badge.min + Vec2::new(6.0, 3.0), label, theme::ACCENT);
    }
    if let Some(progress) = progress {
        let bar = Rect::from_min_size(
            rect.left_bottom() + Vec2::new(12.0, -7.0),
            Vec2::new(inner.width() * progress.clamp(0.0, 1.0), 3.0),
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
