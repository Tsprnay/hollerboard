use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, Vec2, style::HandleShape,
};

pub const BACKGROUND: Color32 = Color32::from_rgb(0x13, 0x10, 0x0E);
pub const PANEL: Color32 = Color32::from_rgb(0x1B, 0x17, 0x14);
pub const CARD: Color32 = Color32::from_rgb(0x27, 0x21, 0x1C);
pub const CARD_HOVER: Color32 = Color32::from_rgb(0x33, 0x2A, 0x23);
pub const CARD_ACTIVE: Color32 = Color32::from_rgb(0x42, 0x2A, 0x1A);
pub const OUTLINE: Color32 = Color32::from_rgb(0x3D, 0x32, 0x29);
pub const ACCENT: Color32 = Color32::from_rgb(0xF9, 0x73, 0x1C);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(0xB8, 0x4A, 0x0B);
pub const TEXT: Color32 = Color32::from_rgb(0xF4, 0xEB, 0xE3);
pub const MUTED: Color32 = Color32::from_rgb(0xA8, 0x99, 0x8C);
pub const ERROR: Color32 = Color32::from_rgb(0xFF, 0x7A, 0x6B);
pub const GOOD: Color32 = Color32::from_rgb(0x8F, 0xC9, 0x6B);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::new(19.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
        ]
        .into();
        style.interaction.selectable_labels = false;
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style.spacing.interact_size.y = 24.0;
        style.spacing.slider_rail_height = 4.0;
        style.spacing.window_margin = Margin::same(20);
        style.spacing.menu_margin = Margin::same(8);

        let visuals = &mut style.visuals;
        visuals.panel_fill = BACKGROUND;
        visuals.window_fill = PANEL;
        visuals.window_stroke = Stroke::new(1.0, OUTLINE);
        visuals.window_corner_radius = CornerRadius::same(14);
        visuals.menu_corner_radius = CornerRadius::same(10);
        visuals.extreme_bg_color = BACKGROUND;
        visuals.text_edit_bg_color = Some(BACKGROUND);
        visuals.weak_text_color = Some(MUTED);
        visuals.hyperlink_color = ACCENT;
        visuals.warn_fg_color = ACCENT;
        visuals.error_fg_color = ERROR;
        visuals.selection.bg_fill = ACCENT_DARK;
        visuals.selection.stroke = Stroke::new(1.0, TEXT);
        visuals.slider_trailing_fill = true;
        visuals.handle_shape = HandleShape::Circle;

        let widgets = &mut visuals.widgets;
        for (widget, fill, outline) in [
            (&mut widgets.noninteractive, PANEL, OUTLINE),
            (&mut widgets.inactive, CARD, OUTLINE),
            (&mut widgets.hovered, CARD_HOVER, ACCENT_DARK),
            (&mut widgets.active, CARD_ACTIVE, ACCENT),
            (&mut widgets.open, CARD_HOVER, ACCENT_DARK),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke = Stroke::new(1.0, outline);
            widget.fg_stroke = Stroke::new(1.0, TEXT);
            widget.corner_radius = CornerRadius::same(8);
            widget.expansion = 0.0;
        }
        widgets.inactive.bg_fill = OUTLINE;
    });
}
