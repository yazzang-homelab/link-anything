use std::collections::VecDeque;
use std::time::{Duration, Instant};

use egui::epaint::Shadow;
use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Id, Margin, Order, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use link_protocol::DisplayInfo;

use super::i18n::t;
use super::icons::{draw_icon, paint_icon, Icon};
use super::theme::{semibold_family, ThemePalette};

// ─────────────────────────────────────────────────────────────────────────────
// Toast Stack
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct ToastItem {
    pub id: u64,
    pub kind: ToastKind,
    pub message: String,
    pub created_at: Instant,
    pub ttl: Duration,
}

#[derive(Debug, Default)]
pub struct ToastStack {
    items: Vec<ToastItem>,
    next_id: u64,
}

impl ToastStack {
    pub fn push(&mut self, kind: ToastKind, message: impl Into<String>) {
        self.push_with_ttl(kind, message, Duration::from_secs(4));
    }

    pub fn push_with_ttl(&mut self, kind: ToastKind, message: impl Into<String>, ttl: Duration) {
        self.next_id += 1;
        let id = self.next_id;
        self.items.push(ToastItem {
            id,
            kind,
            message: message.into(),
            created_at: Instant::now(),
            ttl,
        });
        if self.items.len() > 5 {
            let overflow = self.items.len() - 5;
            self.items.drain(0..overflow);
        }
    }

    pub fn prune(&mut self, now: Instant) {
        self.items
            .retain(|t| now.saturating_duration_since(t.created_at) < t.ttl);
    }

    pub fn dismiss(&mut self, id: u64) {
        self.items.retain(|t| t.id != id);
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }
}

pub fn render_toasts(ctx: &egui::Context, pal: &ThemePalette, stack: &mut ToastStack) {
    let now = Instant::now();
    stack.prune(now);
    if stack.is_empty() {
        return;
    }

    ctx.request_repaint_after(Duration::from_millis(200));
    let mut dismissed: Vec<u64> = Vec::new();

    egui::Area::new(Id::new("studio_toast_stack"))
        .anchor(Align2::RIGHT_BOTTOM, egui::vec2(-18.0, -18.0))
        .order(Order::Foreground)
        .show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for item in &stack.items {
                    let (accent, icon) = match item.kind {
                        ToastKind::Info => (pal.info_fg, Icon::Info),
                        ToastKind::Success => (pal.ok_fg, Icon::Check),
                        ToastKind::Warning => (pal.warn_fg, Icon::AlertTriangle),
                        ToastKind::Error => (pal.err_fg, Icon::AlertTriangle),
                    };

                    let frame_resp = Frame::new()
                        .fill(pal.bg_hud)
                        .stroke(Stroke::new(1.0_f32, pal.border_strong))
                        .corner_radius(10)
                        .shadow(Shadow {
                            offset: [0, 6],
                            blur: 18,
                            spread: 0,
                            color: pal.shadow_color,
                        })
                        .inner_margin(Margin {
                            left: 14,
                            right: 10,
                            top: 10,
                            bottom: 10,
                        })
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                draw_icon(ui, icon, 16.0, accent);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&item.message)
                                            .size(12.5)
                                            .color(pal.text_primary),
                                    )
                                    .wrap(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if icon_button(ui, pal, Icon::X, 13.0, t("닫기"), false)
                                            .clicked()
                                        {
                                            dismissed.push(item.id);
                                        }
                                    },
                                );
                            });
                        });

                    // Colored left accent bar
                    let r = frame_resp.response.rect;
                    let bar = Rect::from_min_max(
                        Pos2::new(r.left() + 1.0, r.top() + 6.0),
                        Pos2::new(r.left() + 4.5, r.bottom() - 6.0),
                    );
                    ui.painter().rect_filled(bar, CornerRadius::same(2), accent);
                }
            });
        });

    for id in dismissed {
        stack.dismiss(id);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Telemetry History & Sparkline
// ─────────────────────────────────────────────────────────────────────────────

pub const TELEMETRY_CAPACITY: usize = 48;

#[derive(Debug, Clone)]
pub struct TelemetryHistory {
    pub fps: VecDeque<f32>,
    pub rtt_ms: VecDeque<f32>,
    pub bitrate_mbps: VecDeque<f32>,
    pub decode_ms: VecDeque<f32>,
    last_sample: Option<Instant>,
}

impl Default for TelemetryHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryHistory {
    pub fn new() -> Self {
        Self {
            fps: VecDeque::with_capacity(TELEMETRY_CAPACITY),
            rtt_ms: VecDeque::with_capacity(TELEMETRY_CAPACITY),
            bitrate_mbps: VecDeque::with_capacity(TELEMETRY_CAPACITY),
            decode_ms: VecDeque::with_capacity(TELEMETRY_CAPACITY),
            last_sample: None,
        }
    }

    pub fn push(&mut self, fps: f32, rtt_ms: f32, bitrate_mbps: f32, decode_ms: f32) {
        push_ring(&mut self.fps, fps);
        push_ring(&mut self.rtt_ms, rtt_ms);
        push_ring(&mut self.bitrate_mbps, bitrate_mbps);
        push_ring(&mut self.decode_ms, decode_ms);
    }

    pub fn push_throttled(
        &mut self,
        now: Instant,
        interval: Duration,
        fps: f32,
        rtt_ms: f32,
        bitrate_mbps: f32,
        decode_ms: f32,
    ) {
        if let Some(prev) = self.last_sample {
            if now.saturating_duration_since(prev) < interval {
                return;
            }
        }
        self.last_sample = Some(now);
        self.push(fps, rtt_ms, bitrate_mbps, decode_ms);
    }

    pub fn clear(&mut self) {
        self.fps.clear();
        self.rtt_ms.clear();
        self.bitrate_mbps.clear();
        self.decode_ms.clear();
        self.last_sample = None;
    }
}

fn push_ring(q: &mut VecDeque<f32>, v: f32) {
    if q.len() >= TELEMETRY_CAPACITY {
        q.pop_front();
    }
    q.push_back(if v.is_finite() { v.max(0.0) } else { 0.0 });
}

#[allow(clippy::too_many_arguments)]
pub fn sparkline_chart(
    ui: &mut Ui,
    pal: &ThemePalette,
    title: &str,
    value_text: &str,
    samples: &VecDeque<f32>,
    color: Color32,
    width: f32,
    height: f32,
    floor_max: f32,
) {
    Frame::new()
        .fill(pal.bg_elevated)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(11.0).color(pal.text_muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(value_text)
                                .font(FontId::new(12.0, semibold_family()))
                                .color(color),
                        );
                    });
                });
                ui.add_space(4.0);
                let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(rect, CornerRadius::same(4), pal.bg_input);

                if samples.len() >= 2 {
                    let max_val = samples.iter().copied().fold(floor_max.max(1.0), f32::max);
                    let n = samples.len();
                    let mut pts = Vec::with_capacity(n);
                    for (i, &val) in samples.iter().enumerate() {
                        let tx = i as f32 / (n - 1) as f32;
                        let ty = (val / max_val).clamp(0.0, 1.0);
                        let x = rect.left() + 2.0 + tx * (rect.width() - 4.0);
                        let y = rect.bottom() - 2.0 - ty * (rect.height() - 4.0);
                        pts.push(Pos2::new(x, y));
                    }
                    // Subtle translucent fill under curve
                    let fill_color =
                        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28);
                    for w in pts.windows(2) {
                        let quad = vec![
                            w[0],
                            w[1],
                            Pos2::new(w[1].x, rect.bottom() - 1.0),
                            Pos2::new(w[0].x, rect.bottom() - 1.0),
                        ];
                        painter.add(egui::Shape::convex_polygon(quad, fill_color, Stroke::NONE));
                    }
                    painter.add(egui::Shape::line(pts, Stroke::new(1.6_f32, color)));
                }
            })
        });
}

// ─────────────────────────────────────────────────────────────────────────────
// Pages, Rows & Text Fields
// ─────────────────────────────────────────────────────────────────────────────

/// A page that scrolls down. It is as wide as the window allows, up to `max_width`.
pub fn page(ui: &mut Ui, id: &str, max_width: f32, content: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(max_width));
            content(ui);
            ui.add_space(16.0);
        });
}

/// A row that is filled from its right end: first the buttons, then the rest in the space they leave.
pub fn row_from_right(ui: &mut Ui, height: f32, content: impl FnOnce(&mut Ui)) {
    let size = Vec2::new(ui.available_width(), height);
    let from_right = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(size, from_right, content);
}

/// An icon with a title and a line below it, in what is left of a row. Long texts are cut off.
pub fn two_lines(ui: &mut Ui, pal: &ThemePalette, icon: Icon, title: &str, about: &str) {
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        draw_icon(ui, icon, 17.0, pal.accent_cyan);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let title = RichText::new(title)
                .font(FontId::new(13.0, semibold_family()))
                .color(pal.text_primary);
            ui.add(egui::Label::new(title).truncate());
            let about = RichText::new(about).size(11.5).color(pal.text_muted);
            ui.add(egui::Label::new(about).truncate());
        });
    });
}

pub fn text_field(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    let margin = Margin::symmetric(10, 7);
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .margin(margin)
            .desired_width(width - margin.sum().x),
    )
}

// ─────────────────────────────────────────────────────────────────────────────
// Setting with a Switch
// ─────────────────────────────────────────────────────────────────────────────

/// A click anywhere in the row turns the setting on or off.
pub fn toggle_setting_row(
    ui: &mut Ui,
    pal: &ThemePalette,
    icon: Icon,
    title: &str,
    subtitle: &str,
    value: &mut bool,
) -> Response {
    let id = ui.id().with(("setting", title));
    let frame = Frame::new()
        .fill(pal.bg_elevated)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            row_from_right(ui, 34.0, |ui| {
                let (switch, _) = ui.allocate_exact_size(Vec2::new(38.0, 20.0), Sense::hover());
                paint_switch(ui, pal, switch, id, *value);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let color = if *value {
                        pal.accent_indigo
                    } else {
                        pal.text_muted
                    };
                    draw_icon(ui, icon, 17.0, color);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let title = RichText::new(title)
                            .font(FontId::new(13.0, semibold_family()))
                            .color(pal.text_primary);
                        ui.add(egui::Label::new(title).selectable(false));
                        let subtitle = RichText::new(subtitle).size(11.5).color(pal.text_muted);
                        ui.add(egui::Label::new(subtitle).selectable(false));
                    });
                });
            });
        });
    let mut row = ui
        .interact(frame.response.rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if row.clicked() {
        *value = !*value;
        row.mark_changed();
    }
    row
}

fn paint_switch(ui: &Ui, pal: &ThemePalette, rect: Rect, id: Id, on: bool) {
    let how_on = ui.ctx().animate_bool_responsive(id, on);
    let color = if on {
        pal.accent_indigo
    } else {
        pal.border_strong
    };
    let radius = rect.height() * 0.5;
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(radius.round() as u8), color);
    let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
    let knob = Pos2::new(knob_x, rect.center().y);
    painter.circle_filled(knob, radius - 2.5, Color32::WHITE);
}

// ─────────────────────────────────────────────────────────────────────────────
// Segmented Control
// ─────────────────────────────────────────────────────────────────────────────

pub fn segmented_control<T: Copy + PartialEq>(
    ui: &mut Ui,
    pal: &ThemePalette,
    id_salt: &str,
    current: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .corner_radius(9)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.push_id(id_salt, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for &(val, label) in options {
                        let active = *current == val;
                        let fill = if active {
                            pal.accent_indigo
                        } else {
                            Color32::TRANSPARENT
                        };
                        let text_col = if active {
                            Color32::WHITE
                        } else {
                            pal.text_secondary
                        };
                        let btn = egui::Button::new(
                            RichText::new(label)
                                .font(FontId::new(12.0, semibold_family()))
                                .color(text_col),
                        )
                        .fill(fill)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(6));
                        if ui.add(btn).clicked() && !active {
                            *current = val;
                            changed = true;
                        }
                    }
                });
            });
        });
    changed
}

// ─────────────────────────────────────────────────────────────────────────────
// Layered Commercial Buttons
// ─────────────────────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn layered_button(
    ui: &mut Ui,
    pal: &ThemePalette,
    icon: Option<Icon>,
    label: &str,
    bg: Color32,
    bg_hover: Color32,
    border: Color32,
    fg: Color32,
) -> Response {
    let font_id = FontId::new(13.0, semibold_family());
    let galley = ui.painter().layout_no_wrap(label.to_string(), font_id, fg);
    let icon_w = if icon.is_some() { 15.0 + 6.0 } else { 0.0 };
    let desired = Vec2::new(
        (galley.size().x + icon_w + 24.0).max(40.0),
        (galley.size().y + 13.0).max(30.0),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() || resp.is_pointer_button_down_on() {
            bg_hover
        } else {
            bg
        };
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(8), fill);
        painter.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        // Subtle 1px top highlight
        painter.line_segment(
            [
                Pos2::new(rect.left() + 6.0, rect.top() + 1.0),
                Pos2::new(rect.right() - 6.0, rect.top() + 1.0),
            ],
            Stroke::new(1.0_f32, pal.top_highlight),
        );

        let total_w = galley.size().x + icon_w;
        let mut x = rect.center().x - total_w * 0.5;
        if let Some(ic) = icon {
            let icon_rect =
                Rect::from_center_size(Pos2::new(x + 7.5, rect.center().y), Vec2::splat(15.0));
            paint_icon(painter, icon_rect, ic, fg);
            x += icon_w;
        }
        let text_pos = Pos2::new(x, rect.center().y - galley.size().y * 0.5);
        painter.galley(text_pos, galley, fg);
    }
    resp
}

pub fn primary_cta_button(
    ui: &mut Ui,
    pal: &ThemePalette,
    icon: Option<Icon>,
    label: &str,
) -> Response {
    layered_button(
        ui,
        pal,
        icon,
        label,
        pal.accent_indigo,
        pal.accent_indigo_hover,
        pal.accent_indigo_hover,
        Color32::WHITE,
    )
}

pub fn secondary_button(
    ui: &mut Ui,
    pal: &ThemePalette,
    icon: Option<Icon>,
    label: &str,
) -> Response {
    layered_button(
        ui,
        pal,
        icon,
        label,
        pal.bg_elevated,
        pal.bg_hover,
        pal.border_strong,
        pal.text_primary,
    )
}

pub fn soft_danger_button(
    ui: &mut Ui,
    pal: &ThemePalette,
    icon: Option<Icon>,
    label: &str,
) -> Response {
    let hover = Color32::from_rgba_unmultiplied(pal.err_fg.r(), pal.err_fg.g(), pal.err_fg.b(), 54);
    layered_button(
        ui, pal, icon, label, pal.err_bg, hover, pal.err_fg, pal.err_fg,
    )
}

pub fn soft_success_button(
    ui: &mut Ui,
    pal: &ThemePalette,
    icon: Option<Icon>,
    label: &str,
) -> Response {
    let hover = Color32::from_rgba_unmultiplied(pal.ok_fg.r(), pal.ok_fg.g(), pal.ok_fg.b(), 54);
    layered_button(ui, pal, icon, label, pal.ok_bg, hover, pal.ok_fg, pal.ok_fg)
}

pub fn icon_button(
    ui: &mut Ui,
    pal: &ThemePalette,
    icon: Icon,
    size: f32,
    tooltip: &str,
    active: bool,
) -> Response {
    let box_size = (size + 12.0).max(26.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(box_size), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if active {
            Color32::from_rgba_unmultiplied(
                pal.accent_indigo.r(),
                pal.accent_indigo.g(),
                pal.accent_indigo.b(),
                48,
            )
        } else if resp.hovered() {
            pal.bg_hover
        } else {
            Color32::TRANSPARENT
        };
        let fg = if active {
            pal.accent_cyan
        } else if resp.hovered() {
            pal.text_primary
        } else {
            pal.text_secondary
        };
        ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
        if active {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(7),
                Stroke::new(1.0_f32, pal.accent_indigo),
                StrokeKind::Inside,
            );
        }
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(size));
        paint_icon(ui.painter(), icon_rect, icon, fg);
    }
    resp.on_hover_text(tooltip)
}

// ─────────────────────────────────────────────────────────────────────────────
// Badges, Dots, OTP Tiles, Readiness Ring, Section Header
// ─────────────────────────────────────────────────────────────────────────────

pub fn pill_badge(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, fg.linear_multiply(0.35)))
        .corner_radius(99)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .font(FontId::new(11.0, semibold_family()))
                    .color(fg),
            );
        });
}

/// Shows that something is going on. While `active` it also keeps the window up to date: often in the
/// window that is being used, now and then in others, which may stay open for days.
pub fn pulsing_dot(ui: &mut Ui, color: Color32, active: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
    let in_use = ui.input(|i| i.focused);
    if active && !in_use {
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }
    if ui.is_rect_visible(rect) {
        let c = rect.center();
        if active && in_use {
            let t = ui.input(|i| i.time) as f32;
            let pulse = (t * 2.6).sin() * 0.5 + 0.5;
            let ring_r = 3.5 + pulse * 3.0;
            let alpha = ((1.0 - pulse) * 110.0) as u8;
            ui.painter().circle_filled(
                c,
                ring_r,
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha),
            );
            ui.ctx().request_repaint_after(Duration::from_millis(60));
        }
        ui.painter().circle_filled(c, 3.8, color);
    }
}

/// The digits of a pairing code, in two groups.
pub fn code_tiles(ui: &mut Ui, pal: &ThemePalette, code: &str) {
    let digits: Vec<char> = code.chars().filter(char::is_ascii_digit).collect();
    ui.spacing_mut().item_spacing.x = 4.0;
    for (i, digit) in digits.iter().enumerate() {
        if i == digits.len() / 2 {
            ui.add_space(8.0);
        }
        let (rect, _) = ui.allocate_exact_size(Vec2::new(30.0, 40.0), Sense::hover());
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(8),
            pal.bg_input,
            Stroke::new(1.2_f32, pal.border_strong),
            StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            digit,
            FontId::new(20.0, egui::FontFamily::Monospace),
            pal.accent_cyan,
        );
    }
}

pub fn readiness_ring(ui: &mut Ui, pal: &ThemePalette, score: u8) {
    let size = 96.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let c = rect.center();
        let r = size * 0.42;
        let sw = 7.5_f32;
        painter.circle_stroke(c, r, Stroke::new(sw, pal.border_subtle));

        let frac = (score.min(100) as f32) / 100.0;
        let color = if score >= 80 {
            pal.ok_fg
        } else if score >= 50 {
            pal.warn_fg
        } else {
            pal.err_fg
        };
        let segs = ((frac * 48.0).round() as usize).max(2);
        let start = -std::f32::consts::FRAC_PI_2;
        let end = start + std::f32::consts::TAU * frac;
        let mut pts = Vec::with_capacity(segs + 1);
        for i in 0..=segs {
            let t = i as f32 / segs as f32;
            let a = start + (end - start) * t;
            pts.push(Pos2::new(c.x + r * a.cos(), c.y + r * a.sin()));
        }
        painter.add(egui::Shape::line(pts, Stroke::new(sw, color)));

        painter.text(
            c,
            Align2::CENTER_CENTER,
            format!("{score}%"),
            FontId::new(20.0, semibold_family()),
            pal.text_primary,
        );
    }
}

pub fn section_header(
    ui: &mut Ui,
    pal: &ThemePalette,
    icon: Icon,
    title: &str,
    subtitle: Option<&str>,
) {
    ui.horizontal(|ui| {
        draw_icon(ui, icon, 18.0, pal.accent_indigo);
        ui.label(
            RichText::new(title)
                .font(FontId::new(15.5, semibold_family()))
                .color(pal.text_primary),
        );
        if let Some(sub) = subtitle {
            ui.label(RichText::new(sub).size(12.0).color(pal.text_muted));
        }
    });
}

// ─────────────────────────────────────────────────────────────────────────────
// Monitor Spatial Topology Map
// ─────────────────────────────────────────────────────────────────────────────

pub fn compute_topology_rects(displays: &[DisplayInfo], bounds: Rect) -> Vec<(String, Rect)> {
    if displays.is_empty() || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return Vec::new();
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for d in displays {
        let x0 = d.x as f32;
        let y0 = d.y as f32;
        let x1 = x0 + (d.width.max(1) as f32);
        let y1 = y0 + (d.height.max(1) as f32);
        min_x = min_x.min(x0);
        min_y = min_y.min(y0);
        max_x = max_x.max(x1);
        max_y = max_y.max(y1);
    }

    let span_w = (max_x - min_x).max(1.0);
    let span_h = (max_y - min_y).max(1.0);
    let pad = 8.0_f32.min(bounds.width() * 0.1).min(bounds.height() * 0.1);
    let inner = bounds.shrink(pad);
    let scale = (inner.width() / span_w).min(inner.height() / span_h);
    let used_w = span_w * scale;
    let used_h = span_h * scale;
    let ox = inner.left() + (inner.width() - used_w) * 0.5;
    let oy = inner.top() + (inner.height() - used_h) * 0.5;

    displays
        .iter()
        .map(|d| {
            let x0 = ox + (d.x as f32 - min_x) * scale;
            let y0 = oy + (d.y as f32 - min_y) * scale;
            let w = (d.width.max(1) as f32 * scale).max(24.0);
            let h = (d.height.max(1) as f32 * scale).max(18.0);
            let r = Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(w, h)).shrink(2.0);
            (d.id.clone(), r)
        })
        .collect()
}

pub fn monitor_topology_map(
    ui: &mut Ui,
    pal: &ThemePalette,
    displays: &[DisplayInfo],
    selected_id: Option<&str>,
) -> Option<String> {
    let mut picked: Option<String> = None;
    let (bounds, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().clamp(220.0, 340.0), 120.0),
        Sense::hover(),
    );
    ui.painter()
        .rect_filled(bounds, CornerRadius::same(8), pal.bg_input);
    ui.painter().rect_stroke(
        bounds,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, pal.border_subtle),
        StrokeKind::Inside,
    );

    let rects = compute_topology_rects(displays, bounds);
    for (idx, (id, rect)) in rects.iter().enumerate() {
        let resp = ui.interact(*rect, ui.id().with(("topo_disp", id)), Sense::click());
        let is_selected = selected_id == Some(id.as_str());
        let fill = if is_selected {
            Color32::from_rgba_unmultiplied(
                pal.accent_indigo.r(),
                pal.accent_indigo.g(),
                pal.accent_indigo.b(),
                75,
            )
        } else if resp.hovered() {
            pal.bg_hover
        } else {
            pal.bg_elevated
        };
        let border = if is_selected {
            pal.accent_cyan
        } else if resp.hovered() {
            pal.accent_indigo
        } else {
            pal.border_strong
        };
        ui.painter().rect_filled(*rect, CornerRadius::same(5), fill);
        ui.painter().rect_stroke(
            *rect,
            CornerRadius::same(5),
            Stroke::new(if is_selected { 1.6_f32 } else { 1.0_f32 }, border),
            StrokeKind::Inside,
        );

        let num = format!("{}", idx + 1);
        ui.painter().text(
            Pos2::new(rect.center().x, rect.center().y - 6.0),
            Align2::CENTER_CENTER,
            num,
            FontId::new(13.0, semibold_family()),
            if is_selected {
                Color32::WHITE
            } else {
                pal.text_primary
            },
        );
        if let Some(d) = displays.get(idx) {
            ui.painter().text(
                Pos2::new(rect.center().x, rect.center().y + 8.0),
                Align2::CENTER_CENTER,
                format!("{}x{}", d.width, d.height),
                FontId::new(9.5, egui::FontFamily::Monospace),
                pal.text_secondary,
            );
            let hover_txt = format!("{} ({}x{}, {},{})", d.name, d.width, d.height, d.x, d.y);
            if resp.on_hover_text(hover_txt).clicked() {
                picked = Some(id.clone());
            }
        }
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_history_ring_buffer_caps_at_48_samples() {
        let mut hist = TelemetryHistory::new();
        for i in 0..64 {
            hist.push(i as f32, (i * 2) as f32, 12.5, 4.0);
        }
        assert_eq!(hist.fps.len(), TELEMETRY_CAPACITY);
        assert_eq!(hist.rtt_ms.len(), TELEMETRY_CAPACITY);
        assert_eq!(*hist.fps.front().unwrap(), 16.0);
        assert_eq!(*hist.fps.back().unwrap(), 63.0);
    }

    #[test]
    fn toast_stack_prunes_expired_and_caps_count() {
        let mut stack = ToastStack::default();
        for i in 0..7 {
            stack.push_with_ttl(ToastKind::Info, format!("msg {i}"), Duration::from_secs(10));
        }
        assert_eq!(stack.len(), 5);
        let future = Instant::now() + Duration::from_secs(20);
        stack.prune(future);
        assert!(stack.is_empty());
    }

    #[test]
    fn compute_topology_rects_handles_negative_offsets_within_bounds() {
        let displays = vec![
            DisplayInfo {
                id: "left".into(),
                name: "Left".into(),
                width: 1920,
                height: 1080,
                x: -1920,
                y: -293,
                scale: 1.0,
                primary: false,
            },
            DisplayInfo {
                id: "main".into(),
                name: "Main".into(),
                width: 2560,
                height: 1440,
                x: 0,
                y: 0,
                scale: 1.0,
                primary: true,
            },
        ];
        let bounds = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(320.0, 120.0));
        let rects = compute_topology_rects(&displays, bounds);
        assert_eq!(rects.len(), 2);
        for (_, r) in &rects {
            assert!(
                bounds.contains_rect(*r),
                "rect {:?} outside {:?}",
                r,
                bounds
            );
        }
        assert!(rects[0].1.center().x < rects[1].1.center().x);
    }
}
