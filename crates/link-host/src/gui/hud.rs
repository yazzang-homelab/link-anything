use std::time::{Duration, Instant};

use egui::{Align2, Color32, Context, Id, Order, Pos2, Rect, RichText};
use link_protocol::{
    ArbitrationPolicy, ControlMessage, DisplayInfo, InputRole, QualityPreset, StreamStats,
    TransportMode,
};

use super::theme::{
    self, ACCENT_CYAN, ACCENT_INDIGO, BG_ELEVATED, STATUS_ERR, STATUS_OK, STATUS_WARN,
    TEXT_PRIMARY, TEXT_SECONDARY,
};
use super::viewer::{resolve_default_display_id, RemoteSessionHandle, SessionStateSnapshot};

pub const HUD_AUTO_HIDE_DELAY: Duration = Duration::from_millis(2400);
pub const HUD_TOP_REVEAL_BAND_PX: f32 = 36.0;

#[derive(Debug, Clone)]
pub struct FullscreenHudState {
    pub visible: bool,
    pub pinned: bool,
    pub last_interaction: Instant,
    pub any_dropdown_open: bool,
    pub show_diagnostics: bool,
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
            if r.expand(6.0).contains(pos) {
                return true;
            }
        }
        false
    }
}

pub fn transport_label(mode: TransportMode) -> &'static str {
    match mode {
        TransportMode::Auto => "Auto (H.264 / Tile)",
        TransportMode::WebRtc => "WebRTC",
        TransportMode::WsH264 => "WS H.264",
        TransportMode::WsTile => "WS Tile (4:4:4)",
        TransportMode::WsMjpeg => "WS MJPEG",
    }
}

pub fn quality_label(q: QualityPreset) -> &'static str {
    match q {
        QualityPreset::Auto => "Auto · 60fps 1080p",
        QualityPreset::Crisp => "Crisp · 60fps 4K",
        QualityPreset::Balanced => "Balanced · 30fps",
        QualityPreset::Low => "Low · 20fps",
    }
}

pub struct HudActions {
    pub exit_fullscreen: bool,
    pub selected_display: Option<String>,
    pub selected_quality: Option<QualityPreset>,
    pub selected_transport: Option<TransportMode>,
    pub send_clipboard_text: bool,
    pub toast: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub fn render_fullscreen_hud(
    ctx: &Context,
    hud: &mut FullscreenHudState,
    sess: &RemoteSessionHandle,
    displays: &[DisplayInfo],
    current_display: Option<&str>,
    current_quality: QualityPreset,
    current_transport: TransportMode,
    capture_keyboard: &mut bool,
    clipboard_draft: &str,
    last_codec: Option<&str>,
    last_hw: bool,
    decode_ms: f32,
) -> HudActions {
    let mut actions = HudActions {
        exit_fullscreen: false,
        selected_display: None,
        selected_quality: None,
        selected_transport: None,
        send_clipboard_text: false,
        toast: None,
    };

    let screen_rect = ctx.screen_rect();
    let pointer_pos = ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()));
    let now = Instant::now();
    let pointer_over_hud = hud.blocks_pointer(pointer_pos)
        || ctx.memory(|m| m.any_popup_open())
        || pointer_pos
            .and_then(|p| ctx.layer_id_at(p))
            .map(|l| l.order != Order::Background)
            .unwrap_or(false);
    hud.update_visibility(pointer_pos, screen_rect, pointer_over_hud, now);

    // Paint subtle top-edge reveal indicator when HUD is auto-hidden
    if !hud.visible {
        hud.hud_rect = None;
        let painter = ctx.layer_painter(egui::LayerId::new(
            Order::Foreground,
            Id::new("fullscreen_hud_grabber"),
        ));
        let pill_rect = Rect::from_center_size(
            Pos2::new(screen_rect.center().x, screen_rect.top() + 5.0),
            egui::vec2(72.0, 4.0),
        );
        painter.rect_filled(
            pill_rect,
            2.0,
            Color32::from_rgba_unmultiplied(148, 163, 184, 140),
        );
        return actions;
    }

    let stats: Option<StreamStats> = sess.stats.lock().ok().and_then(|g| g.clone());
    let session_state: Option<SessionStateSnapshot> = sess.current_session_state();

    let area_resp = egui::Area::new(Id::new("fullscreen_hud"))
        .anchor(Align2::CENTER_TOP, egui::vec2(0.0, 10.0))
        .order(Order::Foreground)
        .show(ctx, |ui| {
            theme::hud_frame().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    // Pin toggle
                    let pin_lbl = if hud.pinned {
                        "📌 고정"
                    } else {
                        "📌 자동"
                    };
                    if ui
                        .selectable_label(hud.pinned, pin_lbl)
                        .on_hover_text("HUD 자동 숨김 고정/해제")
                        .clicked()
                    {
                        hud.pinned = !hud.pinned;
                    }

                    ui.separator();

                    // Display switcher
                    if !displays.is_empty() {
                        let cur_disp = resolve_default_display_id(displays, current_display)
                            .unwrap_or_else(|| displays[0].id.clone());
                        let disp_label = displays
                            .iter()
                            .find(|d| d.id == cur_disp)
                            .map(|d| format!("🖥 {} ({}x{})", d.name, d.width, d.height))
                            .unwrap_or_else(|| cur_disp.clone());

                        egui::ComboBox::from_id_salt("hud_disp_combo")
                            .selected_text(disp_label)
                            .show_ui(ui, |ui| {
                                for d in displays {
                                    let lbl = if d.primary {
                                        format!("★ {} ({}x{})", d.name, d.width, d.height)
                                    } else {
                                        format!("{} ({}x{})", d.name, d.width, d.height)
                                    };
                                    if ui.selectable_label(cur_disp == d.id, lbl).clicked() {
                                        actions.selected_display = Some(d.id.clone());
                                    }
                                }
                            });
                    }

                    // Transport selector
                    egui::ComboBox::from_id_salt("hud_transport_combo")
                        .selected_text(transport_label(current_transport))
                        .show_ui(ui, |ui| {
                            for mode in [
                                TransportMode::Auto,
                                TransportMode::WsH264,
                                TransportMode::WsTile,
                                TransportMode::WsMjpeg,
                            ] {
                                if ui
                                    .selectable_label(
                                        current_transport == mode,
                                        transport_label(mode),
                                    )
                                    .clicked()
                                {
                                    actions.selected_transport = Some(mode);
                                }
                            }
                        });

                    // Quality selector
                    egui::ComboBox::from_id_salt("hud_qual_combo")
                        .selected_text(quality_label(current_quality))
                        .show_ui(ui, |ui| {
                            for q in [
                                QualityPreset::Auto,
                                QualityPreset::Crisp,
                                QualityPreset::Balanced,
                                QualityPreset::Low,
                            ] {
                                if ui
                                    .selectable_label(current_quality == q, quality_label(q))
                                    .clicked()
                                {
                                    actions.selected_quality = Some(q);
                                }
                            }
                        });

                    ui.separator();

                    // Input role badge & lock toggle
                    if let Some(st) = &session_state {
                        let (role_txt, role_color) = match st.role {
                            InputRole::ViewOnly => ("View-Only", STATUS_WARN),
                            InputRole::Controller => {
                                if st.policy == ArbitrationPolicy::SingleLock {
                                    if st.lock_holder.as_deref() == Some(st.session_id.as_str()) {
                                        ("Controller · Lock", STATUS_OK)
                                    } else {
                                        ("Controller · 대기", STATUS_ERR)
                                    }
                                } else {
                                    ("Controller", STATUS_OK)
                                }
                            }
                        };
                        theme::pill_badge(
                            ui,
                            role_txt,
                            role_color,
                            Color32::from_rgba_unmultiplied(30, 41, 59, 220),
                        );

                        if st.role == InputRole::Controller
                            && st.policy == ArbitrationPolicy::SingleLock
                        {
                            let has_lock =
                                st.lock_holder.as_deref() == Some(st.session_id.as_str());
                            if has_lock {
                                if ui.small_button("잠금 해제").clicked() {
                                    sess.release_input_control();
                                }
                            } else if ui.small_button("제어권 요청").clicked() {
                                sess.request_input_control();
                            }
                        }
                    }

                    // Live telemetry pill (clickable to toggle diagnostics popover)
                    let telem_text = format_telemetry_pill(stats.as_ref(), last_codec, last_hw);
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(telem_text)
                                    .small()
                                    .monospace()
                                    .color(ACCENT_CYAN),
                            )
                            .fill(BG_ELEVATED),
                        )
                        .on_hover_text("클릭하여 상세 스트림 진단 보기")
                        .clicked()
                    {
                        hud.show_diagnostics = !hud.show_diagnostics;
                    }

                    ui.separator();

                    // Quick actions: keyboard capture, IME, clipboard, exit fullscreen
                    ui.checkbox(capture_keyboard, "키보드");
                    if ui.small_button("한/영").clicked() {
                        sess.send_control(ControlMessage::ToggleIme);
                    }
                    if ui.small_button("클립보드←").clicked() {
                        sess.send_control(ControlMessage::ClipboardGet);
                        actions.toast = Some("호스트 클립보드를 요청했습니다.".into());
                    }
                    if !clipboard_draft.is_empty() && ui.small_button("→클립보드").clicked() {
                        actions.send_clipboard_text = true;
                    }

                    let exit_btn = theme::danger_button("전체화면 종료 (F11)");
                    if ui.add(exit_btn).clicked() {
                        actions.exit_fullscreen = true;
                    }
                });

                if hud.show_diagnostics {
                    ui.add_space(6.0);
                    ui.separator();
                    render_diagnostics_details(
                        ui,
                        stats.as_ref(),
                        session_state.as_ref(),
                        last_codec,
                        last_hw,
                        decode_ms,
                    );
                }
            });
        });

    hud.hud_rect = Some(area_resp.response.rect);
    hud.any_dropdown_open = ctx.memory(|m| m.any_popup_open());
    actions
}

pub fn format_telemetry_pill(
    stats: Option<&StreamStats>,
    last_codec: Option<&str>,
    last_hw: bool,
) -> String {
    let Some(st) = stats else {
        return "연결됨 · 통계 대기".to_string();
    };
    let mbps = st.bitrate_kbps as f32 / 1000.0;
    let rtt = st
        .rtt_ms
        .map(|r| format!("{r}ms"))
        .unwrap_or_else(|| "--ms".to_string());
    let codec = st.codec.as_deref().or(last_codec).unwrap_or("video");
    let hw_tag = if last_hw
        || st
            .encoder_backend
            .as_deref()
            .map(|b| {
                b.contains("nvenc")
                    || b.contains("vaapi")
                    || b.contains("qsv")
                    || b.contains("amf")
                    || b.contains("mf")
                    || b.contains("videotoolbox")
            })
            .unwrap_or(false)
    {
        "HW"
    } else {
        "SW"
    };
    format!(
        "{}×{} · {:.0}fps · {rtt} · {:.1}Mbps · {} · {hw_tag}",
        st.width, st.height, st.fps, mbps, codec
    )
}

pub fn render_diagnostics_details(
    ui: &mut egui::Ui,
    stats: Option<&StreamStats>,
    session_state: Option<&SessionStateSnapshot>,
    last_codec: Option<&str>,
    last_hw: bool,
    decode_ms: f32,
) {
    ui.horizontal_wrapped(|ui| {
        if let Some(st) = stats {
            ui.label(
                RichText::new(format!("전송: {}", st.transport))
                    .small()
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(format!(
                    "코덱: {} ({})",
                    st.codec.as_deref().or(last_codec).unwrap_or("-"),
                    if last_hw { "HW" } else { "SW" }
                ))
                .small()
                .color(ACCENT_CYAN),
            );
            if let Some(enc) = &st.encoder_backend {
                ui.label(
                    RichText::new(format!("인코더: {enc}"))
                        .small()
                        .color(TEXT_SECONDARY),
                );
            }
            if let Some(ems) = st.encode_ms {
                ui.label(
                    RichText::new(format!("인코드: {ems:.1}ms"))
                        .small()
                        .color(TEXT_SECONDARY),
                );
            }
            ui.label(
                RichText::new(format!("디코드: {decode_ms:.1}ms"))
                    .small()
                    .color(TEXT_SECONDARY),
            );
            ui.label(
                RichText::new(format!("드롭: {}", st.dropped_frames))
                    .small()
                    .color(if st.dropped_frames > 0 {
                        STATUS_WARN
                    } else {
                        TEXT_SECONDARY
                    }),
            );
        }
        if let Some(ss) = session_state {
            ui.label(
                RichText::new(format!(
                    "캡처: {} · 정책: {:?} · 뷰어: {}",
                    ss.capture_backend, ss.policy, ss.viewer_count
                ))
                .small()
                .color(ACCENT_INDIGO),
            );
        }
    });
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
