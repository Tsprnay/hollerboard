use eframe::egui::{Color32, Response, Role, Sense, Stroke, Ui, Vec2, WidgetInfo};

use super::theme;
use crate::library::Color;

const PRESETS: [Color; 8] = [
    [0xE5, 0x48, 0x4D],
    [0xF2, 0x8C, 0x28],
    [0xF2, 0xC9, 0x3D],
    [0x5D, 0xB8, 0x5B],
    [0x2F, 0xB5, 0xA8],
    [0x4A, 0x90, 0xE2],
    [0x9B, 0x6B, 0xE8],
    [0xE8, 0x6B, 0xB0],
];

/// Returns the color the user picked, `Some(None)` clears it.
pub fn show(ui: &mut Ui, current: Option<Color>, clear: &str) -> Option<Option<Color>> {
    ui.spacing_mut().item_spacing.x = 4.0;
    let mut chosen = None;
    if swatch(ui, None, current.is_none(), clear).on_hover_text(clear).clicked() {
        chosen = Some(None);
    }
    for color in PRESETS {
        let [red, green, blue] = color;
        let name = format!("#{red:02X}{green:02X}{blue:02X}");
        if swatch(ui, Some(color), current == Some(color), &name).clicked() {
            chosen = Some(Some(color));
        }
    }
    chosen
}

fn swatch(ui: &mut Ui, color: Option<Color>, selected: bool, name: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let (center, painter) = (rect.center(), ui.painter());
    match color {
        Some([red, green, blue]) => {
            painter.circle_filled(center, 7.5, Color32::from_rgb(red, green, blue));
        }
        None => {
            let stroke = Stroke::new(1.5, theme::MUTED);
            painter.circle_stroke(center, 6.75, stroke);
            painter.line_segment([center + Vec2::new(-4.5, 4.5), center + Vec2::new(4.5, -4.5)], stroke);
        }
    }
    if selected || response.hovered() || response.has_focus() {
        let ring = if selected { theme::TEXT } else { theme::MUTED };
        painter.circle_stroke(center, 10.0, Stroke::new(1.5, ring));
    }
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, name));
    response
}
