use std::time::{Duration, Instant};

use egui::{Align2, Color32, Context, CornerRadius, Id, Order, Pos2, Rect, RichText, Stroke};
use link_protocol::{
    ArbitrationPolicy, ControlMessage, DisplayInfo, InputRole, QualityPreset, StreamStats,
    TransportMode,
};

use super::gl_video::YuvColorSpace;
use super::icons::{draw_icon, Icon};
use super::theme::{self, ThemePalette};
use super::viewer::{resolve_default_display_id, RemoteSessionHandle, SessionStateSnapshot};
use super::widgets::{
    icon_button, monitor_topology_map, pill_badge, segmented_control, soft_danger_button,
    sparkline_chart, TelemetryHistory,
};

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
        QualityPreset::Auto => "Auto · 60fps",
        QualityPreset::Crisp => "Crisp · 4K",
        QualityPreset::Balanced => "Balanced",
        QualityPreset::Low => "Low",
    }
}

pub struct HudActions {
    pub exit_fullscreen: bool,
    pub selected_display: Option<String>,
    pub selected_quality: Option<QualityPreset>,
    pub selected_transport: Option<TransportMode>,
    pub selected_color_space: Option<YuvColorSpace>,
    pub send_clipboard_text: bool,
    pub toast: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub fn render_fullscreen_hud(
    ctx: &Context,
    pal: &ThemePalette,
    hud: &mut FullscreenHudState,
    telemetry: &TelemetryHistory,
    sess: &RemoteSessionHandle,
    displays: &[DisplayInfo],
    current_display: Option<&str>,
    current_quality: QualityPreset,
    current_transport: TransportMode,
    current_color_space: YuvColorSpace,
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
        selected_color_space: None,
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
        painter.rect_filled(
            pill_rect,
            2.0,
            Color32::from_rgba_unmultiplied(
                pal.text_secondary.r(),
                pal.text_secondary.g(),
                pal.text_secondary.b(),
                150,
            ),
        );
        return actions;
    }

    let stats: Option<StreamStats> = sess.stats.lock().ok().and_then(|g| g.clone());
    let session_state: Option<SessionStateSnapshot> = sess.current_session_state();
    let y_offset = egui::lerp(-52.0..=10.0, reveal);

    let area_resp = egui::Area::new(Id::new("fullscreen_hud"))
        .anchor(Align2::CENTER_TOP, egui::vec2(0.0, y_offset))
        .order(Order::Foreground)
        .show(ctx, |ui| {
            theme::hud_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    // Pin toggle
                    if icon_button(
                        ui,
                        pal,
                        Icon::Pin,
                        15.0,
                        if hud.pinned {
                            "HUD 고정 해제 (자동 숨김)"
                        } else {
                            "HUD 상단 고정"
                        },
                        hud.pinned,
                    )
                    .clicked()
                    {
                        hud.pinned = !hud.pinned;
                    }

                    // 1-click monitor chips + topology map toggle
                    if !displays.is_empty() {
                        ui.separator();
                        let cur_disp = resolve_default_display_id(displays, current_display)
                            .unwrap_or_else(|| displays[0].id.clone());

                        for (idx, d) in displays.iter().enumerate() {
                            let active = cur_disp == d.id;
                            let btn = egui::Button::new(
                                RichText::new(format!("{}", idx + 1))
                                    .size(12.0)
                                    .strong()
                                    .color(if active {
                                        Color32::WHITE
                                    } else {
                                        pal.text_secondary
                                    }),
                            )
                            .fill(if active {
                                pal.accent_indigo
                            } else {
                                pal.bg_elevated
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if active {
                                    pal.accent_cyan
                                } else {
                                    pal.border_subtle
                                },
                            ))
                            .corner_radius(CornerRadius::same(6));
                            if ui
                                .add(btn)
                                .on_hover_text(format!("{} ({}×{})", d.name, d.width, d.height))
                                .clicked()
                            {
                                actions.selected_display = Some(d.id.clone());
                            }
                        }

                        if displays.len() > 1
                            && icon_button(
                                ui,
                                pal,
                                Icon::MultiMonitor,
                                15.0,
                                "모니터 배치 맵",
                                hud.show_monitor_map,
                            )
                            .clicked()
                        {
                            hud.show_monitor_map = !hud.show_monitor_map;
                            if hud.show_monitor_map {
                                hud.show_diagnostics = false;
                            }
                        }
                    }

                    ui.separator();

                    // Input role badge & lock toggle
                    if let Some(st) = &session_state {
                        let (role_txt, role_fg, role_bg) = match st.role {
                            InputRole::ViewOnly => ("View-Only", pal.warn_fg, pal.warn_bg),
                            InputRole::Controller => {
                                if st.policy == ArbitrationPolicy::SingleLock {
                                    if st.lock_holder.as_deref() == Some(st.session_id.as_str()) {
                                        ("Lock", pal.ok_fg, pal.ok_bg)
                                    } else {
                                        ("대기", pal.err_fg, pal.err_bg)
                                    }
                                } else {
                                    ("Controller", pal.ok_fg, pal.ok_bg)
                                }
                            }
                        };
                        pill_badge(ui, role_txt, role_fg, role_bg);

                        if st.role == InputRole::Controller
                            && st.policy == ArbitrationPolicy::SingleLock
                        {
                            let has_lock =
                                st.lock_holder.as_deref() == Some(st.session_id.as_str());
                            if has_lock {
                                if icon_button(
                                    ui,
                                    pal,
                                    Icon::Unlock,
                                    14.0,
                                    "제어권 잠금 해제",
                                    false,
                                )
                                .clicked()
                                {
                                    sess.release_input_control();
                                }
                            } else if icon_button(ui, pal, Icon::Lock, 14.0, "제어권 요청", true)
                                .clicked()
                            {
                                sess.request_input_control();
                            }
                        }
                    }

                    // Live telemetry signal pill -> toggles Diagnostics Drawer
                    let telem_text = format_telemetry_pill(stats.as_ref(), last_codec, last_hw);
                    let telem_btn = egui::Button::new(
                        RichText::new(telem_text)
                            .size(11.5)
                            .monospace()
                            .color(pal.accent_cyan),
                    )
                    .fill(if hud.show_diagnostics {
                        pal.bg_hover
                    } else {
                        pal.bg_elevated
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if hud.show_diagnostics {
                            pal.accent_indigo
                        } else {
                            pal.border_subtle
                        },
                    ))
                    .corner_radius(CornerRadius::same(7));
                    if ui
                        .add(telem_btn)
                        .on_hover_text("실시간 스트림 진단 및 화질 설정")
                        .clicked()
                    {
                        hud.show_diagnostics = !hud.show_diagnostics;
                        if hud.show_diagnostics {
                            hud.show_monitor_map = false;
                        }
                    }

                    ui.separator();

                    // Quick actions: keyboard capture, IME, clipboard, exit fullscreen
                    if icon_button(
                        ui,
                        pal,
                        Icon::Keyboard,
                        15.0,
                        if *capture_keyboard {
                            "키보드 캡처 ON (클릭하여 해제)"
                        } else {
                            "키보드 캡처 OFF (클릭하여 활성)"
                        },
                        *capture_keyboard,
                    )
                    .clicked()
                    {
                        *capture_keyboard = !*capture_keyboard;
                    }

                    if ui
                        .small_button("한/영")
                        .on_hover_text("원격 한/영 전환")
                        .clicked()
                    {
                        sess.send_control(ControlMessage::ToggleIme);
                    }

                    if icon_button(
                        ui,
                        pal,
                        Icon::Clipboard,
                        15.0,
                        "호스트 클립보드 가져오기",
                        false,
                    )
                    .clicked()
                    {
                        sess.send_control(ControlMessage::ClipboardGet);
                        actions.toast = Some("호스트 클립보드를 요청했습니다.".into());
                    }

                    if !clipboard_draft.is_empty()
                        && icon_button(ui, pal, Icon::Upload, 15.0, "클립보드 텍스트 전송", false)
                            .clicked()
                    {
                        actions.send_clipboard_text = true;
                    }

                    if soft_danger_button(ui, pal, Some(Icon::ExitFullscreen), "종료 (F11)")
                        .clicked()
                    {
                        actions.exit_fullscreen = true;
                    }
                });

                // Spatial Monitor Map Drawer
                if hud.show_monitor_map && !displays.is_empty() {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    let cur_disp = resolve_default_display_id(displays, current_display);
                    if let Some(picked) =
                        monitor_topology_map(ui, pal, displays, cur_disp.as_deref())
                    {
                        actions.selected_display = Some(picked);
                        hud.show_monitor_map = false;
                    }
                }

                // Diagnostics & Quality Drawer
                if hud.show_diagnostics {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Sparklines row
                    ui.horizontal(|ui| {
                        let fps_val = stats.as_ref().map(|s| s.fps).unwrap_or(0.0);
                        let rtt_val = stats
                            .as_ref()
                            .and_then(|s| s.rtt_ms)
                            .map(|r| format!("{r} ms"))
                            .unwrap_or_else(|| "-- ms".to_string());
                        sparkline_chart(
                            ui,
                            pal,
                            "FPS",
                            &format!("{fps_val:.0} fps"),
                            &telemetry.fps,
                            pal.ok_fg,
                            160.0,
                            34.0,
                            60.0,
                        );
                        sparkline_chart(
                            ui,
                            pal,
                            "RTT",
                            &rtt_val,
                            &telemetry.rtt_ms,
                            pal.accent_cyan,
                            160.0,
                            34.0,
                            50.0,
                        );
                    });

                    ui.add_space(6.0);

                    // Quality segmented control + Transport + Color space
                    ui.horizontal_wrapped(|ui| {
                        let mut q = current_quality;
                        if segmented_control(
                            ui,
                            pal,
                            "hud_qual_seg",
                            &mut q,
                            &[
                                (QualityPreset::Auto, "Auto"),
                                (QualityPreset::Crisp, "Crisp"),
                                (QualityPreset::Balanced, "Balanced"),
                                (QualityPreset::Low, "Low"),
                            ],
                        ) {
                            actions.selected_quality = Some(q);
                        }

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

                        let mut cs = current_color_space;
                        if segmented_control(
                            ui,
                            pal,
                            "hud_cs_seg",
                            &mut cs,
                            &[
                                (YuvColorSpace::Bt709Limited, "BT.709"),
                                (YuvColorSpace::Bt601Limited, "BT.601"),
                            ],
                        ) {
                            actions.selected_color_space = Some(cs);
                        }
                    });

                    ui.add_space(4.0);
                    let ctrl_tele = sess.control_telemetry.lock().ok().map(|g| g.clone());
                    render_diagnostics_details(
                        ui,
                        pal,
                        stats.as_ref(),
                        session_state.as_ref(),
                        ctrl_tele.as_ref(),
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

#[allow(clippy::too_many_arguments)]
pub fn render_diagnostics_details(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    stats: Option<&StreamStats>,
    session_state: Option<&SessionStateSnapshot>,
    control_telemetry: Option<&super::viewer::ControlTelemetry>,
    last_codec: Option<&str>,
    last_hw: bool,
    decode_ms: f32,
) {
    ui.horizontal_wrapped(|ui| {
        draw_icon(ui, Icon::Activity, 14.0, pal.accent_cyan);
        if let Some(st) = stats {
            ui.label(
                RichText::new(format!("전송: {}", st.transport))
                    .small()
                    .color(pal.text_primary),
            );
            ui.label(
                RichText::new(format!(
                    "코덱: {} ({})",
                    st.codec.as_deref().or(last_codec).unwrap_or("-"),
                    if last_hw { "HW" } else { "SW" }
                ))
                .small()
                .color(pal.accent_cyan),
            );
            if let Some(enc) = &st.encoder_backend {
                ui.label(
                    RichText::new(format!("인코더: {enc}"))
                        .small()
                        .color(pal.text_secondary),
                );
            }
            if let Some(ems) = st.encode_ms {
                ui.label(
                    RichText::new(format!("인코드: {ems:.1}ms"))
                        .small()
                        .color(pal.text_secondary),
                );
            }
            ui.label(
                RichText::new(format!("디코드: {decode_ms:.1}ms"))
                    .small()
                    .color(pal.text_secondary),
            );
            ui.label(
                RichText::new(format!("드롭: {}", st.dropped_frames))
                    .small()
                    .color(if st.dropped_frames > 0 {
                        pal.warn_fg
                    } else {
                        pal.text_secondary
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
                .color(pal.accent_indigo),
            );
        }
        if let Some(ct) = control_telemetry {
            let (ch_label, ch_color) = if ct.dedicated_channel {
                ("제어: 전용 0x05", pal.ok_fg)
            } else {
                ("제어: 기본", pal.warn_fg)
            };
            ui.label(RichText::new(ch_label).small().color(ch_color));
            if let Some(rtt) = ct.input_rtt_ms {
                let p99_str = ct
                    .input_rtt_p99_ms
                    .map(|p| format!(" (p99 {p}ms)"))
                    .unwrap_or_default();
                ui.label(
                    RichText::new(format!("입력 RTT: {rtt}ms{p99_str}"))
                        .small()
                        .color(if rtt > 180 {
                            pal.warn_fg
                        } else {
                            pal.accent_cyan
                        }),
                );
            }
            if let Some(us) = ct.host_exec_us {
                ui.label(
                    RichText::new(format!("주입: {us}µs"))
                        .small()
                        .color(pal.text_secondary),
                );
            }
            if ct.coalesced_moves > 0 {
                ui.label(
                    RichText::new(format!("병합: {}", ct.coalesced_moves))
                        .small()
                        .color(pal.text_secondary),
                );
            }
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
