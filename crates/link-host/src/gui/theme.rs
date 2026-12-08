use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui, Visuals};

pub const BG_BASE: Color32 = Color32::from_rgb(15, 23, 42); // #0f172a
pub const BG_SURFACE: Color32 = Color32::from_rgb(22, 31, 49);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(30, 41, 59); // #1e293b
pub const BG_EXTREME: Color32 = Color32::from_rgb(9, 13, 24);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(45, 59, 86);
pub const BORDER_ACCENT: Color32 = Color32::from_rgb(99, 102, 241); // #6366f1

pub const ACCENT_INDIGO: Color32 = Color32::from_rgb(99, 102, 241);
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 189, 248);
pub const ACCENT_PURPLE: Color32 = Color32::from_rgb(168, 85, 247);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(241, 245, 249);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(148, 163, 184);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(100, 116, 139);

pub const STATUS_OK: Color32 = Color32::from_rgb(52, 211, 153);
pub const STATUS_WARN: Color32 = Color32::from_rgb(251, 191, 36);
pub const STATUS_ERR: Color32 = Color32::from_rgb(248, 113, 113);

pub const BTN_PRIMARY: Color32 = Color32::from_rgb(79, 70, 229);
pub const BTN_DANGER: Color32 = Color32::from_rgb(220, 38, 38);
pub const BTN_SUCCESS: Color32 = Color32::from_rgb(22, 163, 74);

pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_BASE;
    visuals.window_fill = BG_SURFACE;
    visuals.extreme_bg_color = BG_EXTREME;
    visuals.faint_bg_color = BG_ELEVATED;
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(99, 102, 241, 90);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_INDIGO);

    visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(41, 55, 79);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(41, 55, 79);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_INDIGO);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = Color32::from_rgb(55, 65, 110);
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, ACCENT_CYAN);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    ctx.set_style(style);
}

pub fn card_frame() -> Frame {
    Frame::new()
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(10)
        .inner_margin(Margin::same(14))
}

pub fn sub_card_frame() -> Frame {
    Frame::new()
        .fill(BG_ELEVATED)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(8)
        .inner_margin(Margin::same(10))
}

pub fn warn_frame() -> Frame {
    Frame::new()
        .fill(Color32::from_rgb(45, 34, 15))
        .stroke(Stroke::new(1.5_f32, STATUS_WARN))
        .corner_radius(10)
        .inner_margin(Margin::same(12))
}

pub fn hud_frame() -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(15, 23, 42, 236))
        .stroke(Stroke::new(1.0_f32, BORDER_ACCENT))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(12, 8))
}

pub fn pill_badge(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, fg.linear_multiply(0.35)))
        .corner_radius(99)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().strong().color(fg));
        });
}

pub fn status_indicator(ui: &mut Ui, label: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(RichText::new("●").color(color));
        ui.label(RichText::new(label).strong().color(color));
    });
}

pub fn primary_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.to_string())
            .color(Color32::WHITE)
            .strong(),
    )
    .fill(BTN_PRIMARY)
}

pub fn danger_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.to_string())
            .color(Color32::WHITE)
            .strong(),
    )
    .fill(BTN_DANGER)
}

pub fn success_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.to_string())
            .color(Color32::WHITE)
            .strong(),
    )
    .fill(BTN_SUCCESS)
}
