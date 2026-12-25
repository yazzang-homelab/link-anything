//! The controls for the picture of another computer: shared parts, and the bar of the full screen.

use std::time::{Duration, Instant};

use egui::{Align2, Color32, Context, CornerRadius, Id, Order, Pos2, Rect, RichText, Stroke, Ui};
use link_protocol::{
    ArbitrationPolicy, DisplayInfo, InputRole, QualityPreset, StreamStats, TransportMode,
};

use super::i18n::{t, tf};
use super::icons::Icon;
use super::theme::{self, ThemePalette};
use super::viewer::{
    resolve_default_display_id, ControlTelemetry, RemoteSessionHandle, SessionStateSnapshot,
};
use super::widgets::{
    icon_button, monitor_topology_map, pill_badge, segmented_control, soft_danger_button,
    sparkline_chart, TelemetryHistory,
};
use super::ViewScaleMode;

pub const HUD_AUTO_HIDE_DELAY: Duration = Duration::from_millis(2400);
pub const HUD_TOP_REVEAL_BAND_PX: f32 = 36.0;

#[derive(Debug, Clone)]
pub struct FullscreenHudState {
    pub visible: bool,
    pub pinned: bool,
    pub last_interaction: Instant,
    pub any_dropdown_open: bool,
    pub show_diagnostics: bool,
    pub show_monitor_map: bool,
    pub hud_rect: Option<Rect>,
}

impl FullscreenHudState {
    pub fn new(now: Instant) -> Self {
        Self {
            visible: true,
            pinned: false,
            last_interaction: now,
            any_dropdown_open: false,
            show_diagnostics: false,
            show_monitor_map: false,
            hud_rect: None,
        }
    }

    pub fn reveal_temporarily(&mut self, now: Instant) {
        self.visible = true;
        self.last_interaction = now;
    }

    pub fn update_visibility(
        &mut self,
        pointer_pos: Option<Pos2>,
        screen_rect: Rect,
        pointer_over_hud: bool,
        now: Instant,
    ) {
        let in_top_band = pointer_pos
            .map(|p| (p.y - screen_rect.top()) <= HUD_TOP_REVEAL_BAND_PX)
            .unwrap_or(false);

        if self.pinned
            || pointer_over_hud
            || self.any_dropdown_open
            || self.show_diagnostics
            || self.show_monitor_map
            || in_top_band
        {
            self.visible = true;
            self.last_interaction = now;
        } else if self.visible && now.duration_since(self.last_interaction) >= HUD_AUTO_HIDE_DELAY {
            self.visible = false;
        }
    }

    pub fn blocks_pointer(&self, pointer_pos: Option<Pos2>) -> bool {
        if !self.visible {
            return false;
        }
        let Some(pos) = pointer_pos else {
            return false;
        };
        if let Some(r) = self.hud_rect {
            if r.expand(8.0).contains(pos) {
                return true;
            }
        }
        false
    }
}

/// What is known about the picture right now.
#[derive(Default)]
pub struct PictureFacts {
    pub stats: Option<StreamStats>,
    pub session: Option<SessionStateSnapshot>,
    pub input: Option<ControlTelemetry>,
    pub codec: Option<&'static str>,
    pub hardware: bool,
    pub decode_ms: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PictureChoices {
    pub quality: QualityPreset,
    pub scale: ViewScaleMode,
    pub transport: TransportMode,
}

/// A button for each monitor of the other computer. Returns the one that was clicked.
pub fn monitor_buttons(
    ui: &mut Ui,
    pal: &ThemePalette,
    displays: &[DisplayInfo],
    current: Option<&str>,
) -> Option<String> {
    let mut picked = None;
    for (i, d) in displays.iter().enumerate() {
        let (fg, bg, border) = if current == Some(d.id.as_str()) {
            (Color32::WHITE, pal.accent_indigo, pal.accent_cyan)
        } else {
            (pal.text_secondary, pal.bg_elevated, pal.border_subtle)
        };
        let number = RichText::new((i + 1).to_string()).size(12.0).strong();
        let button = egui::Button::new(number.color(fg))
            .fill(bg)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(CornerRadius::same(6));
        let about = tf!(
            "모니터 {number}: {name} ({width}×{height})",
            number = i + 1,
            name = d.name,
            width = d.width,
            height = d.height
        );
        if ui.add(button).on_hover_text(about).clicked() {
            picked = Some(d.id.clone());
        }
    }
    picked
}

/// Whether this device may use mouse and keyboard, and a button to take or give up its turn.
pub fn control_badge(
    ui: &mut Ui,
    pal: &ThemePalette,
    session: &RemoteSessionHandle,
    state: &SessionStateSnapshot,
) {
    if state.role == InputRole::ViewOnly {
        pill_badge(ui, t("보기 전용"), pal.warn_fg, pal.warn_bg);
        return;
    }
    if state.policy != ArbitrationPolicy::SingleLock {
        pill_badge(ui, t("조작 가능"), pal.ok_fg, pal.ok_bg);
        return;
    }
    if state.lock_holder.as_deref() == Some(state.session_id.as_str()) {
        pill_badge(ui, t("이 기기가 조작 중"), pal.ok_fg, pal.ok_bg);
        if icon_button(ui, pal, Icon::Unlock, 14.0, t("조작 권한 내려놓기"), false).clicked()
        {
            session.release_input_control();
        }
    } else {
        let text = if state.lock_holder.is_some() {
            t("다른 기기가 조작 중")
        } else {
            t("조작 중인 기기 없음")
        };
        pill_badge(ui, text, pal.warn_fg, pal.warn_bg);
        if icon_button(ui, pal, Icon::Lock, 14.0, t("조작 권한 가져오기"), true).clicked() {
            session.request_input_control();
        }
    }
}

/// Shows size, frame rate and delay of the picture. Returns `true` when it is clicked, which opens
/// or closes [`picture_settings`].
pub fn picture_button(
    ui: &mut Ui,
    pal: &ThemePalette,
    facts: &PictureFacts,
    open: bool,
) -> egui::Response {
    let text = match &facts.stats {
        Some(s) => {
            // Nothing is sent while nothing changes. "0 fps" would look like a fault.
            let rate = if s.fps > 0.0 {
                format!("{:.0} fps", s.fps.ceil())
            } else {
                t("변화 없음").into()
            };
            let size = format!("{}×{} · {rate}", s.width, s.height);
            s.rtt_ms
                .map_or(size.clone(), |ms| format!("{size} · {ms} ms"))
        }
        None => t("화질과 연결 상태").into(),
    };
    let (bg, border) = if open {
        (pal.bg_hover, pal.accent_indigo)
    } else {
        (pal.bg_elevated, pal.border_subtle)
    };
    let button = egui::Button::new(RichText::new(text).size(11.5).color(pal.accent_cyan))
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(7));
    ui.add(button).on_hover_text(t("화질과 연결 상태"))
}

pub fn keyboard_button(ui: &mut Ui, pal: &ThemePalette, sends_keys: &mut bool) {
    let about = if *sends_keys {
        t("키보드 입력을 상대 PC로 보냅니다")
    } else {
        t("키보드 입력을 보내지 않습니다")
    };
    if icon_button(ui, pal, Icon::Keyboard, 15.0, about, *sends_keys).clicked() {
        *sends_keys = !*sends_keys;
    }
}

pub fn picture_settings(
    ui: &mut Ui,
    pal: &ThemePalette,
    facts: &PictureFacts,
    history: &TelemetryHistory,
    choices: &mut PictureChoices,
) {
    let stats = facts.stats.as_ref();
    ui.horizontal(|ui| {
        let fps = format!("{:.0} fps", stats.map_or(0.0, |s| s.fps));
        let delay = stats
            .and_then(|s| s.rtt_ms)
            .map_or("-".to_string(), |ms| format!("{ms} ms"));
        for (title, value, samples, color, floor_max) in [
            (t("초당 프레임"), fps, &history.fps, pal.ok_fg, 60.0),
            (
                t("왕복 지연"),
                delay,
                &history.rtt_ms,
                pal.accent_cyan,
                50.0,
            ),
        ] {
            sparkline_chart(
                ui, pal, title, &value, samples, color, 172.0, 36.0, floor_max,
            );
        }
    });

    let title = |ui: &mut Ui, text: &str| {
        ui.add_space(6.0);
        ui.label(RichText::new(text).size(12.0).color(pal.text_muted));
    };
    title(ui, t("화질"));
    segmented_control(
        ui,
        pal,
        "picture_quality",
        &mut choices.quality,
        &[
            (QualityPreset::Auto, t("자동")),
            (QualityPreset::Crisp, t("선명하게")),
            (QualityPreset::Balanced, t("균형")),
            (QualityPreset::Low, t("데이터 절약")),
        ],
    );
    title(ui, t("화면 크기"));
    segmented_control(
        ui,
        pal,
        "picture_scale",
        &mut choices.scale,
        &[
            (ViewScaleMode::Fit, t("창에 맞춤")),
            (ViewScaleMode::Fill, t("창 채우기")),
            (ViewScaleMode::ActualOneToOne, t("원래 크기")),
        ],
    );
    title(ui, t("영상을 보내는 방식"));
    segmented_control(
        ui,
        pal,
        "picture_transport",
        &mut choices.transport,
        &[
            (TransportMode::Auto, t("자동")),
            (TransportMode::WsH264, t("H.264 영상")),
            (TransportMode::WsTile, t("바뀐 부분만")),
            (TransportMode::WsMjpeg, t("JPEG 사진")),
        ],
    );

    ui.add_space(10.0);
    let mut rows: Vec<(&str, String)> = Vec::new();
    if let Some(s) = stats {
        let codec = s.codec.as_deref().or(facts.codec).unwrap_or("-");
        let codec = if facts.hardware {
            format!("{codec} (GPU)")
        } else {
            codec.to_string()
        };
        rows.push((t("영상 형식"), codec));
        let mbps = s.bitrate_kbps as f32 / 1000.0;
        rows.push((t("데이터 속도"), format!("{mbps:.1} Mbps")));
        if let Some(encoder) = &s.encoder_backend {
            rows.push((t("인코더"), encoder.clone()));
        }
        if let Some(ms) = s.encode_ms {
            rows.push((t("인코딩 시간"), format!("{ms:.1} ms")));
        }
        rows.push((t("디코딩 시간"), format!("{:.1} ms", facts.decode_ms)));
        rows.push((t("건너뛴 프레임"), s.dropped_frames.to_string()));
    }
    if let Some(s) = &facts.session {
        rows.push((t("화면 캡처"), s.capture_backend.clone()));
        rows.push((t("접속한 기기 수"), s.viewer_count.to_string()));
    }
    if let Some(i) = &facts.input {
        if let Some(ms) = i.input_rtt_ms {
            rows.push((t("입력 지연"), format!("{ms} ms")));
        }
        if let Some(us) = i.host_exec_us {
            let ms = us as f32 / 1000.0;
            rows.push((t("입력 처리 시간"), format!("{ms:.1} ms")));
        }
    }
    egui::Grid::new("picture_details")
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            for pair in rows.chunks(2) {
                for (name, value) in pair {
                    ui.label(RichText::new(*name).size(11.5).color(pal.text_muted));
                    ui.label(RichText::new(value).size(11.5).color(pal.text_secondary));
                }
                ui.end_row();
            }
        });
}

#[derive(Default)]
pub struct HudActions {
    pub exit_fullscreen: bool,
    pub selected_display: Option<String>,
    pub fetch_clipboard: bool,
    pub send_clipboard: bool,
}

/// The bar at the top of the full screen. It hides by itself while the mouse is elsewhere.
#[allow(clippy::too_many_arguments)]
pub fn render_fullscreen_hud(
    ctx: &Context,
    pal: &ThemePalette,
    hud: &mut FullscreenHudState,
    history: &TelemetryHistory,
    session: &RemoteSessionHandle,
    displays: &[DisplayInfo],
    current_display: Option<&str>,
    facts: &PictureFacts,
    choices: &mut PictureChoices,
    sends_keys: &mut bool,
    has_clipboard_draft: bool,
) -> HudActions {
    let mut actions = HudActions::default();

    let screen_rect = ctx.screen_rect();
    let pointer_pos = ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()));
    let now = Instant::now();
    let pointer_over_hud = hud.blocks_pointer(pointer_pos)
        || egui::Popup::is_any_open(ctx)
        || pointer_pos
            .and_then(|p| ctx.layer_id_at(p))
            .map(|l| l.order != Order::Background)
            .unwrap_or(false);
    hud.update_visibility(pointer_pos, screen_rect, pointer_over_hud, now);

    let reveal = ctx.animate_bool_responsive(Id::new("fullscreen_hud_reveal"), hud.visible);

    if reveal <= 0.02 {
        hud.hud_rect = None;
        let painter = ctx.layer_painter(egui::LayerId::new(
            Order::Foreground,
            Id::new("fullscreen_hud_grabber"),
        ));
        let pill_rect = Rect::from_center_size(
            Pos2::new(screen_rect.center().x, screen_rect.top() + 5.0),
            egui::vec2(72.0, 4.0),
        );
        painter.rect_filled(pill_rect, 2.0, pal.text_secondary.gamma_multiply(0.6));
        return actions;
    }

    let current = resolve_default_display_id(displays, current_display);
    let y_offset = egui::lerp(-52.0..=10.0, reveal);
    let area_resp = egui::Area::new(Id::new("fullscreen_hud"))
        .anchor(Align2::CENTER_TOP, egui::vec2(0.0, y_offset))
        .order(Order::Foreground)
        .show(ctx, |ui| {
            theme::hud_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    let pin = if hud.pinned {
                        t("이 막대를 자동으로 숨기기")
                    } else {
                        t("이 막대를 계속 보이기")
                    };
                    if icon_button(ui, pal, Icon::Pin, 15.0, pin, hud.pinned).clicked() {
                        hud.pinned = !hud.pinned;
                    }

                    if displays.len() > 1 {
                        ui.separator();
                        if let Some(id) = monitor_buttons(ui, pal, displays, current.as_deref()) {
                            actions.selected_display = Some(id);
                        }
                        let (icon, open) = (Icon::MultiMonitor, hud.show_monitor_map);
                        if icon_button(ui, pal, icon, 15.0, t("모니터 배치"), open).clicked() {
                            hud.show_monitor_map = !open;
                            hud.show_diagnostics = false;
                        }
                    }

                    ui.separator();
                    if let Some(state) = &facts.session {
                        control_badge(ui, pal, session, state);
                    }
                    if picture_button(ui, pal, facts, hud.show_diagnostics).clicked() {
                        hud.show_diagnostics = !hud.show_diagnostics;
                        hud.show_monitor_map = false;
                    }

                    ui.separator();
                    keyboard_button(ui, pal, sends_keys);
                    let input_language = RichText::new(t("한/영")).size(12.0).strong();
                    let button = egui::Button::new(input_language.color(pal.text_secondary))
                        .fill(pal.bg_elevated)
                        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                        .corner_radius(CornerRadius::same(6));
                    let about = t("상대 PC의 한/영 전환");
                    if ui.add(button).on_hover_text(about).clicked() {
                        session.send_ime_toggle();
                    }
                    let fetch = t("상대 PC의 클립보드 가져오기");
                    if icon_button(ui, pal, Icon::Clipboard, 15.0, fetch, false).clicked() {
                        actions.fetch_clipboard = true;
                    }
                    if has_clipboard_draft {
                        let send = t("상대 PC의 클립보드로 보내기");
                        if icon_button(ui, pal, Icon::Upload, 15.0, send, false).clicked() {
                            actions.send_clipboard = true;
                        }
                    }
                    let exit = t("전체 화면 끝내기 (F11)");
                    if soft_danger_button(ui, pal, Some(Icon::ExitFullscreen), exit).clicked() {
                        actions.exit_fullscreen = true;
                    }
                });

                if hud.show_monitor_map && displays.len() > 1 {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    if let Some(id) = monitor_topology_map(ui, pal, displays, current.as_deref()) {
                        actions.selected_display = Some(id);
                        hud.show_monitor_map = false;
                    }
                }
                if hud.show_diagnostics {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    picture_settings(ui, pal, facts, history, choices);
                }
            });
        });

    hud.hud_rect = Some(area_resp.response.rect);
    hud.any_dropdown_open = egui::Popup::is_any_open(ctx);
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_auto_hides_after_delay_and_reveals_on_top_band_hover() {
        let t0 = Instant::now();
        let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(1920.0, 1080.0));
        let mut hud = FullscreenHudState::new(t0);
        assert!(hud.visible);

        // Pointer in center of screen -> stays visible before 2.4s, hides after 2.4s
        let center_pos = Some(Pos2::new(960.0, 500.0));
        hud.update_visibility(center_pos, screen, false, t0 + Duration::from_millis(1200));
        assert!(hud.visible);

        hud.update_visibility(center_pos, screen, false, t0 + Duration::from_millis(2500));
        assert!(!hud.visible);

        // Pointer enters top-36px band -> reveals immediately
        let top_pos = Some(Pos2::new(960.0, 20.0));
        hud.update_visibility(top_pos, screen, false, t0 + Duration::from_millis(2600));
        assert!(hud.visible);
    }

    #[test]
    fn hud_pauses_auto_hide_when_hovered_dropdown_open_or_pinned() {
        let t0 = Instant::now();
        let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(1920.0, 1080.0));
        let mut hud = FullscreenHudState::new(t0);

        // Pointer hovering HUD -> never hides even after 5 seconds
        hud.update_visibility(
            Some(Pos2::new(960.0, 40.0)),
            screen,
            true,
            t0 + Duration::from_secs(5),
        );
        assert!(hud.visible);

        // Dropdown open -> pauses auto-hide
        hud.any_dropdown_open = true;
        hud.update_visibility(
            Some(Pos2::new(960.0, 400.0)),
            screen,
            false,
            t0 + Duration::from_secs(10),
        );
        assert!(hud.visible);
        hud.any_dropdown_open = false;

        // Pinned -> stays visible indefinitely
        hud.pinned = true;
        hud.update_visibility(
            Some(Pos2::new(960.0, 400.0)),
            screen,
            false,
            t0 + Duration::from_secs(20),
        );
        assert!(hud.visible);
    }
}
