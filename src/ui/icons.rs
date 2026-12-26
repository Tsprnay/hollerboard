use std::f32::consts::{PI, TAU};

use eframe::egui::{
    self, Color32, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, pos2,
};

use super::theme;

#[derive(Clone, Copy)]
pub enum Icon {
    Previous,
    Next,
    Play,
    Pause,
    Stop,
    Repeat,
    Mic,
    MicOff,
    Headphones,
    Speaker,
    Pin,
    Tiles,
    Compact,
    Table,
}

/// Draws an icon designed on a 16 by 16 grid.
pub fn paint(painter: &Painter, center: Pos2, icon: Icon, color: Color32) {
    let at = |x: f32, y: f32| pos2(center.x + x - 8.0, center.y + y - 8.0);
    let area = |x0, y0, x1, y1| Rect::from_min_max(at(x0, y0), at(x1, y1));
    let stroke = Stroke::new(1.6, color);
    let fill = |points: Vec<Pos2>| painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    let arc = |x: f32, y: f32, radius: f32, from: f32, to: f32| {
        let point = |i: u8| {
            let angle = from + (to - from) * f32::from(i) / 16.0;
            at(x + radius * angle.cos(), y + radius * angle.sin())
        };
        painter.add(Shape::line((0..=16).map(point).collect(), stroke));
    };

    match icon {
        Icon::Play => {
            fill(vec![at(4.5, 2.5), at(13.5, 8.0), at(4.5, 13.5)]);
        }
        Icon::Pause => {
            painter.rect_filled(area(3.5, 3.0, 6.7, 13.0), 1.0, color);
            painter.rect_filled(area(9.3, 3.0, 12.5, 13.0), 1.0, color);
        }
        Icon::Stop => {
            painter.rect_filled(area(3.5, 3.5, 12.5, 12.5), 2.0, color);
        }
        Icon::Previous => {
            painter.rect_filled(area(3.0, 3.5, 5.0, 12.5), 1.0, color);
            fill(vec![at(13.0, 3.5), at(13.0, 12.5), at(6.0, 8.0)]);
        }
        Icon::Next => {
            painter.rect_filled(area(11.0, 3.5, 13.0, 12.5), 1.0, color);
            fill(vec![at(3.0, 3.5), at(10.0, 8.0), at(3.0, 12.5)]);
        }
        Icon::Repeat => {
            arc(8.0, 8.0, 5.0, -0.2 * PI, 1.45 * PI);
            fill(vec![at(7.2, 0.2), at(11.4, 3.4), at(6.6, 5.8)]);
        }
        Icon::Mic | Icon::MicOff => {
            painter.rect_filled(area(5.8, 1.5, 10.2, 9.5), 2.2, color);
            arc(8.0, 7.5, 4.6, 0.0, PI);
            painter.line_segment([at(8.0, 12.1), at(8.0, 14.5)], stroke);
            if matches!(icon, Icon::MicOff) {
                painter.line_segment([at(2.5, 1.5), at(13.5, 14.5)], stroke);
            }
        }
        Icon::Headphones => {
            arc(8.0, 8.5, 5.5, PI, TAU);
            painter.rect_filled(area(1.5, 8.5, 5.0, 13.5), 1.4, color);
            painter.rect_filled(area(11.0, 8.5, 14.5, 13.5), 1.4, color);
        }
        Icon::Pin => {
            painter.rect_filled(area(4.5, 1.5, 11.5, 3.5), 0.8, color);
            fill(vec![at(6.0, 3.0), at(10.0, 3.0), at(10.5, 7.0), at(12.5, 9.5), at(3.5, 9.5), at(5.5, 7.0)]);
            painter.line_segment([at(8.0, 9.5), at(8.0, 14.5)], stroke);
        }
        Icon::Tiles => {
            for (x, y) in [(2.0, 2.0), (9.0, 2.0), (2.0, 9.0), (9.0, 9.0)] {
                painter.rect_filled(area(x, y, x + 5.0, y + 5.0), 1.2, color);
            }
        }
        Icon::Compact => {
            for y in [2.5, 6.75, 11.0] {
                painter.rect_filled(area(1.5, y, 7.3, y + 2.5), 0.8, color);
                painter.rect_filled(area(8.7, y, 14.5, y + 2.5), 0.8, color);
            }
        }
        Icon::Table => {
            for y in [3.0, 7.2, 11.4] {
                painter.rect_filled(area(1.5, y, 14.5, y + 1.6), 0.8, color);
            }
        }
        Icon::Speaker => {
            painter.rect_filled(area(1.5, 5.8, 4.5, 10.2), 0.8, color);
            fill(vec![at(4.0, 5.8), at(8.0, 2.5), at(8.0, 13.5), at(4.0, 10.2)]);
            arc(8.5, 8.0, 2.8, -0.3 * PI, 0.3 * PI);
            arc(8.5, 8.0, 5.6, -0.3 * PI, 0.3 * PI);
        }
    }
}

pub fn button(ui: &mut Ui, icon: Icon, color: Color32, hint: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    let visuals = ui.style().interact(&response);
    ui.painter().rect(rect, 8.0, visuals.weak_bg_fill, visuals.bg_stroke, StrokeKind::Inside);
    paint(ui.painter(), rect.center(), icon, if ui.is_enabled() { color } else { theme::MUTED });
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), hint));
    response.on_hover_text(hint)
}

pub fn label(ui: &mut Ui, icon: Icon, hint: &str) {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(20.0), Sense::hover());
    paint(ui.painter(), rect.center(), icon, theme::MUTED);
    response.on_hover_text(hint);
}
