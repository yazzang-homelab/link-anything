use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align2, Color32, CornerRadius, FontId, Id, Order, Pos2, RichText, Stroke};
use link_protocol::{
    ArbitrationPolicy, InputRole, MouseBtn, OsKind, QualityPreset, StreamStats, TransportMode,
};

use super::gl_video::YuvColorSpace;
use super::hud::{format_telemetry_pill, render_diagnostics_details, transport_label};
use super::icons::{draw_icon, os_icon, Icon};
use super::ime_toggle_key::IME_TOGGLE_SENTINEL;
use super::peers::PeerSource;
use super::theme::{self, semibold_family, ThemePalette};
use super::viewer::{
    capture_state_text, modifiers_from_egui, resolve_default_display_id, resolve_egui_key_code,
    RemoteSessionHandle, ViewerPhase,
};
use super::widgets::{
    icon_button, monitor_topology_map, pill_badge, primary_cta_button, pulsing_dot,
    secondary_button, section_header, segmented_control, soft_danger_button, sparkline_chart,
    ToastKind,
};
use super::{
    compute_viewport_rect, normalize_pos_in_rect, scale_scroll_delta, send_key_combo,
    sync_modifier_diff, LinkAnythingApp, PeerFilterMode, StudioPopover, ViewScaleMode,
};

const REMOTE_CANVAS_ID: &str = "remote_viewer_canvas";
const SWALLOWED_PASTE_RECOVERY_WINDOW: Duration = Duration::from_millis(250);

impl LinkAnythingApp {
    pub(super) fn enforce_remote_canvas_focus(&self, ctx: &egui::Context) {
        let canvas_id = Id::new(REMOTE_CANVAS_ID);
        let need_filter_repaint = ctx.memory_mut(|m| {
            let had = m.had_focus_last_frame(canvas_id);
            if !m.has_focus(canvas_id) {
                m.request_focus(canvas_id);
            }
            m.set_focus_lock_filter(
                canvas_id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
            !had
        });
        if need_filter_repaint {
            ctx.request_repaint();
        }
    }

    pub(super) fn render_connect_tab(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        fullscreen_immersive: bool,
    ) {
        let phase = self
            .session
            .as_ref()
            .and_then(|s| s.phase.lock().ok().map(|g| g.clone()));

        // Connected Studio Viewport (auto-hides connect form)
        if let Some(ViewerPhase::Connected(info)) = phase {
            if !fullscreen_immersive && !self.hide_viewer_toolbar {
                self.render_studio_toolbar(ui, pal, &info);
                ui.add_space(6.0);
            }
            self.render_remote_canvas(ui, pal, fullscreen_immersive);
            return;
        }

        // Cinematic Connecting / WaitingApproval states
        if let Some(ViewerPhase::Connecting(_)) = phase {
            self.render_connecting_card(
                ui,
                pal,
                "원격 호스트에 연결 중…",
                "보안 채널 핸드셰이크 및 디스플레이 정보를 불러오고 있습니다.",
            );
            return;
        }
        if let Some(ViewerPhase::WaitingApproval { .. }) = phase {
            self.render_connecting_card(
                ui,
                pal,
                "호스트의 승인을 기다리는 중…",
                "상대 PC 화면의 Link Anything 창에서 '승인'을 눌러 주세요.",
            );
            return;
        }

        // Devices Hub
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(1260.0);

                if let Some(ViewerPhase::Error(err)) = &phase {
                    theme::err_frame(pal).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            draw_icon(ui, Icon::AlertTriangle, 16.0, pal.err_fg);
                            ui.label(RichText::new(format!("연결 오류: {err}")).color(pal.err_fg));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if secondary_button(ui, pal, Some(Icon::X), "닫기").clicked()
                                    {
                                        self.disconnect_viewer();
                                    }
                                    if !self.connect_target_input.trim().is_empty()
                                        && primary_cta_button(
                                            ui,
                                            pal,
                                            Some(Icon::Refresh),
                                            "다시 연결",
                                        )
                                        .clicked()
                                    {
                                        self.start_connect();
                                    }
                                },
                            );
                        });
                    });
                    ui.add_space(12.0);
                }

                if let Some(ViewerPhase::NotTrusted { url, reason }) = &phase {
                    theme::err_frame(pal).show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            draw_icon(ui, Icon::AlertTriangle, 16.0, pal.err_fg);
                            ui.label(RichText::new(*reason).color(pal.err_fg));
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if primary_cta_button(ui, pal, Some(Icon::X), "연결하지 않기").clicked()
                            {
                                self.disconnect_viewer();
                            }
                            if secondary_button(ui, pal, None, "그래도 연결").clicked() {
                                self.store.known_hosts.forget(url);
                                self.start_connect();
                            }
                        });
                    });
                    ui.add_space(12.0);
                }

                // 1. Quick Connect Strip
                self.render_quick_connect_strip(ui, pal);
                ui.add_space(14.0);

                // 2. Recent & Pinned Hosts Row
                self.render_recent_hosts_row(ui, pal);

                // 3. Peer Discovery Card Grid
                self.render_peer_discovery_grid(ui, pal);
                ui.add_space(16.0);
            });
    }

    fn render_connecting_card(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        title: &str,
        subtitle: &str,
    ) {
        ui.centered_and_justified(|ui| {
            ui.set_max_width(440.0);
            theme::card_frame(pal).show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(12.0);
                    ui.spinner();
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(title)
                            .font(FontId::new(17.0, semibold_family()))
                            .color(pal.text_primary),
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new(subtitle).size(12.5).color(pal.text_secondary));
                    ui.add_space(14.0);
                    if soft_danger_button(ui, pal, Some(Icon::X), "연결 취소").clicked() {
                        self.disconnect_viewer();
                    }
                    ui.add_space(6.0);
                });
            });
        });
    }

    fn render_quick_connect_strip(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        theme::card_frame(pal).show(ui, |ui| {
            section_header(
                ui,
                pal,
                Icon::Plug,
                "빠른 원격 접속",
                Some("IP · Tailscale · URL"),
            );
            ui.add_space(10.0);

            let mut submit = false;
            ui.horizontal(|ui| {
                let target_w = (ui.available_width() - 280.0).max(180.0);
                let r1 = ui.add(
                    egui::TextEdit::singleline(&mut self.connect_target_input)
                        .hint_text("호스트 주소 (예: 192.168.0.10:8484 또는 100.x.y.z:8484)")
                        .desired_width(target_w),
                );
                let r2 = ui.add(
                    egui::TextEdit::singleline(&mut self.connect_code_input)
                        .hint_text("페어링 코드 (선택)")
                        .desired_width(140.0),
                );
                if (r1.lost_focus() || r2.lost_focus())
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                {
                    submit = true;
                }
                if primary_cta_button(ui, pal, Some(Icon::Plug), "연결").clicked() {
                    submit = true;
                }
            });
            if submit {
                self.start_connect();
            }
        });
    }

    fn render_recent_hosts_row(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let recents = self
            .store
            .recent_hosts
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        if recents.is_empty() {
            return;
        }

        theme::card_frame(pal).show(ui, |ui| {
            section_header(ui, pal, Icon::StarFilled, "최근 및 고정 호스트", None);
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for entry in recents {
                    theme::elevated_frame(pal).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            draw_icon(ui, os_icon(&entry.os), 16.0, pal.accent_cyan);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(
                                    RichText::new(&entry.name)
                                        .font(FontId::new(13.0, semibold_family()))
                                        .color(pal.text_primary),
                                );
                                ui.label(
                                    RichText::new(&entry.url)
                                        .monospace()
                                        .size(11.0)
                                        .color(pal.text_muted),
                                );
                            });
                            if icon_button(
                                ui,
                                pal,
                                if entry.pinned {
                                    Icon::StarFilled
                                } else {
                                    Icon::Star
                                },
                                14.0,
                                if entry.pinned {
                                    "고정 해제"
                                } else {
                                    "상단 고정"
                                },
                                entry.pinned,
                            )
                            .clicked()
                            {
                                self.store.toggle_pin_recent_host(&entry.url);
                            }
                            if secondary_button(ui, pal, Some(Icon::Plug), "접속").clicked() {
                                self.connect_target_input = entry.url.clone();
                                self.start_connect();
                            }
                            if icon_button(ui, pal, Icon::X, 13.0, "목록에서 제거", false).clicked()
                            {
                                self.store.remove_recent_host(&entry.url);
                            }
                        });
                    });
                }
            });
        });
        ui.add_space(14.0);
    }

    fn render_peer_discovery_grid(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        theme::card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                section_header(
                    ui,
                    pal,
                    Icon::Wifi,
                    "주변 기기 자동 탐색",
                    Some("mDNS · Tailscale"),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(
                        ui,
                        pal,
                        Some(Icon::Refresh),
                        if self.scanning_peers { "검색 중…" } else { "새로고침" },
                    )
                    .clicked()
                        && !self.scanning_peers
                    {
                        self.trigger_peer_scan();
                    }
                });
            });

            ui.add_space(10.0);

            // Search + Filter segmented control
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.peer_search)
                        .hint_text("기기 이름 · 주소 검색…")
                        .desired_width(220.0),
                );
                segmented_control(
                    ui,
                    pal,
                    "peer_filter_seg",
                    &mut self.peer_filter,
                    &[
                        (PeerFilterMode::All, "전체"),
                        (PeerFilterMode::Lan, "LAN"),
                        (PeerFilterMode::Tailscale, "Tailscale"),
                    ],
                );
            });

            ui.add_space(12.0);

            let query = self.peer_search.trim().to_ascii_lowercase();
            let filtered: Vec<_> = self
                .peers
                .iter()
                .filter(|p| match self.peer_filter {
                    PeerFilterMode::All => true,
                    PeerFilterMode::Lan => p.source == PeerSource::LanMdns,
                    PeerFilterMode::Tailscale => p.source == PeerSource::Tailscale,
                })
                .filter(|p| {
                    query.is_empty()
                        || p.name.to_ascii_lowercase().contains(&query)
                        || p.url().to_ascii_lowercase().contains(&query)
                        || format!("{:?}", p.os).to_ascii_lowercase().contains(&query)
                })
                .cloned()
                .collect();

            if filtered.is_empty() {
                ui.label(
                    RichText::new(if self.scanning_peers {
                        "네트워크에서 Link Anything 호스트를 탐색하고 있습니다…"
                    } else {
                        "발견된 기기가 없습니다. 위 '빠른 원격 접속'에 주소를 직접 입력하거나 새로고침하세요."
                    })
                    .color(pal.text_muted),
                );
                return;
            }

            let cols = if ui.available_width() >= 920.0 {
                3
            } else if ui.available_width() >= 580.0 {
                2
            } else {
                1
            };

            let mut connect_url: Option<String> = None;
            egui::Grid::new("peer_card_grid")
                .num_columns(cols)
                .spacing([12.0, 12.0])
                .show(ui, |ui| {
                    let card_w = ((ui.available_width() - 12.0 * (cols as f32 - 1.0)) / cols as f32)
                        .max(220.0);
                    for (idx, peer) in filtered.iter().enumerate() {
                        let peer_url = peer.url();
                        theme::elevated_frame(pal).show(ui, |ui| {
                            ui.set_width(card_w - 24.0);
                            ui.horizontal(|ui| {
                                draw_icon(
                                    ui,
                                    os_icon(&format!("{:?}", peer.os)),
                                    18.0,
                                    pal.accent_indigo,
                                );
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.label(
                                        RichText::new(&peer.name)
                                            .font(FontId::new(13.5, semibold_family()))
                                            .color(pal.text_primary),
                                    );
                                    ui.label(
                                        RichText::new(&peer_url)
                                            .monospace()
                                            .size(11.0)
                                            .color(pal.text_muted),
                                    );
                                });
                            });
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                let (badge_lbl, badge_fg, badge_bg) = match peer.source {
                                    PeerSource::LanMdns => ("LAN", pal.ok_fg, pal.ok_bg),
                                    PeerSource::Tailscale => ("Tailscale", pal.info_fg, pal.info_bg),
                                };
                                pill_badge(ui, badge_lbl, badge_fg, badge_bg);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if primary_cta_button(ui, pal, Some(Icon::Plug), "연결")
                                            .clicked()
                                        {
                                            connect_url = Some(peer_url.clone());
                                        }
                                    },
                                );
                            });
                        });
                        if (idx + 1) % cols == 0 {
                            ui.end_row();
                        }
                    }
                });

            if let Some(url) = connect_url {
                self.connect_target_input = url;
                self.start_connect();
            }
        });
    }

    fn render_studio_toolbar(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        info: &link_protocol::HostInfo,
    ) {
        let Some(sess) = self.session.as_ref() else {
            return;
        };
        let stats: Option<StreamStats> = sess.stats.lock().ok().and_then(|g| g.clone());
        let session_state = sess.current_session_state();
        let displays = info.displays.clone();
        let cur_disp = resolve_default_display_id(&displays, self.selected_display.as_deref());

        let mut pick_display: Option<String> = None;
        let mut do_disconnect = false;
        let mut do_fullscreen = false;
        let mut do_request_lock = false;
        let mut do_release_lock = false;

        let bar_resp = theme::toolbar_frame(pal).show(ui, |ui| {
            ui.set_min_height(32.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                // Live host indicator
                pulsing_dot(ui, pal.ok_fg, true);
                ui.label(
                    RichText::new(&info.name)
                        .font(FontId::new(13.0, semibold_family()))
                        .color(pal.text_primary),
                );

                // 1-click monitor chips
                if !displays.is_empty() {
                    ui.separator();
                    for (idx, d) in displays.iter().enumerate() {
                        let active = cur_disp.as_deref() == Some(d.id.as_str());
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
                            pick_display = Some(d.id.clone());
                        }
                    }

                    if displays.len() > 1 {
                        let open = self.active_popover == Some(StudioPopover::MonitorMap);
                        if icon_button(ui, pal, Icon::MultiMonitor, 15.0, "모니터 배치 맵", open)
                            .clicked()
                        {
                            self.active_popover = if open {
                                None
                            } else {
                                Some(StudioPopover::MonitorMap)
                            };
                        }
                    }
                }

                ui.separator();

                // Role badge
                if let Some(st) = &session_state {
                    let (txt, fg, bg) = match st.role {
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
                    pill_badge(ui, txt, fg, bg);

                    if st.role == InputRole::Controller
                        && st.policy == ArbitrationPolicy::SingleLock
                    {
                        let has_lock = st.lock_holder.as_deref() == Some(st.session_id.as_str());
                        if has_lock {
                            if icon_button(ui, pal, Icon::Unlock, 14.0, "잠금 해제", false)
                                .clicked()
                            {
                                do_release_lock = true;
                            }
                        } else if icon_button(ui, pal, Icon::Lock, 14.0, "제어권 요청", true)
                            .clicked()
                        {
                            do_request_lock = true;
                        }
                    }
                }

                // Live Telemetry Pill -> Inspector popover
                let telem_open = self.active_popover == Some(StudioPopover::Telemetry);
                let telem_txt =
                    format_telemetry_pill(stats.as_ref(), self.last_codec, self.last_hw_encoded);
                let telem_btn = egui::Button::new(
                    RichText::new(telem_txt)
                        .size(11.5)
                        .monospace()
                        .color(pal.accent_cyan),
                )
                .fill(if telem_open {
                    pal.bg_hover
                } else {
                    pal.bg_elevated
                })
                .stroke(Stroke::new(
                    1.0_f32,
                    if telem_open {
                        pal.accent_indigo
                    } else {
                        pal.border_subtle
                    },
                ))
                .corner_radius(CornerRadius::same(7));
                if ui
                    .add(telem_btn)
                    .on_hover_text("실시간 텔레메트리 · 화질 · 스케일 설정")
                    .clicked()
                {
                    self.active_popover = if telem_open {
                        None
                    } else {
                        Some(StudioPopover::Telemetry)
                    };
                }

                // Right-aligned quick tools
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if soft_danger_button(ui, pal, Some(Icon::Power), "연결 종료").clicked() {
                        do_disconnect = true;
                    }
                    if primary_cta_button(ui, pal, Some(Icon::Fullscreen), "전체화면").clicked()
                    {
                        do_fullscreen = true;
                    }

                    if icon_button(
                        ui,
                        pal,
                        Icon::Keyboard,
                        15.0,
                        if self.capture_keyboard {
                            "키보드 캡처 ON"
                        } else {
                            "키보드 캡처 OFF"
                        },
                        self.capture_keyboard,
                    )
                    .clicked()
                    {
                        self.capture_keyboard = !self.capture_keyboard;
                    }

                    let clip_open = self.active_popover == Some(StudioPopover::Clipboard);
                    if icon_button(ui, pal, Icon::Clipboard, 15.0, "클립보드 동기화", clip_open)
                        .clicked()
                    {
                        self.active_popover = if clip_open {
                            None
                        } else {
                            Some(StudioPopover::Clipboard)
                        };
                    }

                    let keys_open = self.active_popover == Some(StudioPopover::QuickKeys);
                    if icon_button(ui, pal, Icon::Command, 15.0, "단축키 · 한/영", keys_open)
                        .clicked()
                    {
                        self.active_popover = if keys_open {
                            None
                        } else {
                            Some(StudioPopover::QuickKeys)
                        };
                    }
                });
            });
        });

        if do_request_lock {
            if let Some(s) = &self.session {
                s.request_input_control();
            }
        }
        if do_release_lock {
            if let Some(s) = &self.session {
                s.release_input_control();
            }
        }
        if let Some(d_id) = pick_display {
            self.select_remote_display(d_id);
        }
        if do_fullscreen {
            self.active_popover = None;
            self.set_fullscreen(true);
        }
        if do_disconnect {
            self.active_popover = None;
            self.disconnect_viewer();
            return;
        }

        // Foreground Popovers anchored below studio bar
        if let Some(pop) = self.active_popover {
            let anchor = Pos2::new(
                bar_resp.response.rect.center().x.max(220.0),
                bar_resp.response.rect.bottom() + 8.0,
            );
            let area = egui::Area::new(Id::new("studio_toolbar_popover"))
                .fixed_pos(Pos2::new((anchor.x - 190.0).max(16.0), anchor.y))
                .order(Order::Foreground)
                .show(ui.ctx(), |ui| {
                    ui.set_max_width(420.0);
                    theme::popover_frame(pal).show(ui, |ui| match pop {
                        StudioPopover::MonitorMap => {
                            section_header(ui, pal, Icon::MultiMonitor, "모니터 배치 맵", None);
                            ui.add_space(6.0);
                            if let Some(picked) =
                                monitor_topology_map(ui, pal, &displays, cur_disp.as_deref())
                            {
                                self.select_remote_display(picked);
                                self.active_popover = None;
                            }
                        }
                        StudioPopover::Telemetry => {
                            section_header(ui, pal, Icon::Activity, "실시간 텔레메트리", None);
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                let fps_val = stats.as_ref().map(|s| s.fps).unwrap_or(0.0);
                                let rtt_val = stats
                                    .as_ref()
                                    .and_then(|s| s.rtt_ms)
                                    .map(|r| format!("{r} ms"))
                                    .unwrap_or_else(|| "-- ms".into());
                                sparkline_chart(
                                    ui,
                                    pal,
                                    "FPS",
                                    &format!("{fps_val:.0} fps"),
                                    &self.telemetry.fps,
                                    pal.ok_fg,
                                    170.0,
                                    36.0,
                                    60.0,
                                );
                                sparkline_chart(
                                    ui,
                                    pal,
                                    "RTT",
                                    &rtt_val,
                                    &self.telemetry.rtt_ms,
                                    pal.accent_cyan,
                                    170.0,
                                    36.0,
                                    50.0,
                                );
                            });
                            ui.add_space(8.0);
                            ui.label(RichText::new("화질 프리셋").small().color(pal.text_muted));
                            let mut q = self.selected_quality;
                            if segmented_control(
                                ui,
                                pal,
                                "pop_qual_seg",
                                &mut q,
                                &[
                                    (QualityPreset::Auto, "Auto"),
                                    (QualityPreset::Crisp, "Crisp"),
                                    (QualityPreset::Balanced, "Balanced"),
                                    (QualityPreset::Low, "Low"),
                                ],
                            ) {
                                self.selected_quality = q;
                                if let Some(s) = &self.session {
                                    s.set_quality(q);
                                }
                            }
                            ui.add_space(6.0);
                            ui.label(RichText::new("화면 스케일").small().color(pal.text_muted));
                            segmented_control(
                                ui,
                                pal,
                                "pop_scale_seg",
                                &mut self.view_scale_mode,
                                &[
                                    (ViewScaleMode::Fit, "맞춤 (Fit)"),
                                    (ViewScaleMode::ActualOneToOne, "1:1 원본"),
                                    (ViewScaleMode::Fill, "채우기 (Fill)"),
                                ],
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                egui::ComboBox::from_id_salt("pop_transport_combo")
                                    .selected_text(transport_label(self.selected_transport))
                                    .show_ui(ui, |ui| {
                                        for mode in [
                                            TransportMode::Auto,
                                            TransportMode::WsH264,
                                            TransportMode::WsTile,
                                            TransportMode::WsMjpeg,
                                        ] {
                                            if ui
                                                .selectable_label(
                                                    self.selected_transport == mode,
                                                    transport_label(mode),
                                                )
                                                .clicked()
                                            {
                                                self.selected_transport = mode;
                                                if let Some(s) = &self.session {
                                                    s.switch_transport(mode);
                                                }
                                            }
                                        }
                                    });
                                let mut cs = self.gl_video.color_space();
                                if segmented_control(
                                    ui,
                                    pal,
                                    "pop_cs_seg",
                                    &mut cs,
                                    &[
                                        (YuvColorSpace::Bt709Limited, "BT.709"),
                                        (YuvColorSpace::Bt601Limited, "BT.601"),
                                    ],
                                ) {
                                    self.gl_video.set_color_space(cs);
                                }
                            });
                            ui.add_space(6.0);
                            let ctrl_tele = self
                                .session
                                .as_ref()
                                .and_then(|s| s.control_telemetry.lock().ok().map(|g| g.clone()));
                            render_diagnostics_details(
                                ui,
                                pal,
                                stats.as_ref(),
                                session_state.as_ref(),
                                ctrl_tele.as_ref(),
                                self.last_codec,
                                self.last_hw_encoded,
                                self.last_decode_ms,
                            );
                        }
                        StudioPopover::QuickKeys => {
                            section_header(ui, pal, Icon::Command, "원격 단축키 전송", None);
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                if secondary_button(ui, pal, None, "한/영 전환").clicked() {
                                    if let Some(s) = &self.session {
                                        s.send_ime_toggle();
                                    }
                                }
                                if secondary_button(ui, pal, None, "Alt + Tab").clicked() {
                                    if let Some(s) = &self.session {
                                        send_key_combo(s, &["AltLeft", "Tab"]);
                                    }
                                }
                                if secondary_button(ui, pal, None, "Win / Super").clicked() {
                                    if let Some(s) = &self.session {
                                        send_key_combo(s, &["MetaLeft"]);
                                    }
                                }
                                if secondary_button(ui, pal, None, "Ctrl + Shift + Esc").clicked() {
                                    if let Some(s) = &self.session {
                                        send_key_combo(s, &["ControlLeft", "ShiftLeft", "Escape"]);
                                    }
                                }
                            });
                        }
                        StudioPopover::Clipboard => {
                            section_header(ui, pal, Icon::Clipboard, "클립보드 동기화", None);
                            ui.add_space(8.0);
                            ui.add(
                                egui::TextEdit::multiline(&mut self.clipboard_draft)
                                    .hint_text("호스트로 전송할 텍스트…")
                                    .desired_rows(3)
                                    .desired_width(340.0),
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if primary_cta_button(ui, pal, Some(Icon::Upload), "호스트로 전송")
                                    .clicked()
                                {
                                    if let Some(s) = &self.session {
                                        s.send_clipboard_set(self.clipboard_draft.clone());
                                        self.push_toast(
                                            ToastKind::Success,
                                            "클립보드 텍스트를 전송했습니다.",
                                        );
                                    }
                                }
                                if secondary_button(
                                    ui,
                                    pal,
                                    Some(Icon::Download),
                                    "호스트에서 가져오기",
                                )
                                .clicked()
                                {
                                    if let Some(s) = &self.session {
                                        s.request_clipboard_readback();
                                        self.push_toast(
                                            ToastKind::Info,
                                            "호스트 클립보드를 요청했습니다.",
                                        );
                                    }
                                }
                            });
                        }
                    });
                });
            self.popover_rect = Some(area.response.rect);
        } else {
            self.popover_rect = None;
        }
    }

    pub(super) fn render_remote_canvas(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        fullscreen_immersive: bool,
    ) {
        let Some(sess_ref) = self.session.as_ref() else {
            return;
        };
        let frame_snapshot = sess_ref.latest_frame.lock().ok().and_then(|g| g.clone());
        let no_picture_because = sess_ref
            .capture_state
            .lock()
            .ok()
            .and_then(|state| capture_state_text(*state));

        if let Some(frame) = frame_snapshot {
            if frame.seq != self.last_frame_seq {
                self.last_frame_seq = frame.seq;
                self.last_codec = Some(frame.codec);
                self.last_hw_encoded = frame.hw_encoded;
                self.last_decode_ms = frame.decode_ms;
                self.gl_video
                    .update_frame(&self.ctx, frame.seq, &frame.data);
            }
        }

        let avail = ui.available_size();
        let (outer_rect, _) = ui.allocate_exact_size(avail, egui::Sense::hover());
        let canvas_id = Id::new(REMOTE_CANVAS_ID);
        let response = ui.interact(outer_rect, canvas_id, egui::Sense::click_and_drag());
        let bg_color = if fullscreen_immersive {
            Color32::BLACK
        } else {
            Color32::from_rgb(5, 7, 12)
        };
        let rounding = if fullscreen_immersive { 0.0 } else { 10.0 };
        ui.painter().rect_filled(outer_rect, rounding, bg_color);

        let Some(video_dims) = self.gl_video.video_size() else {
            ui.painter().text(
                outer_rect.center(),
                Align2::CENTER_CENTER,
                no_picture_because.unwrap_or("원격 화면을 받는 중…"),
                FontId::proportional(15.0),
                pal.text_secondary,
            );
            return;
        };

        let tex_size = egui::vec2(video_dims[0] as f32, video_dims[1] as f32);
        let img_rect = compute_viewport_rect(outer_rect, tex_size, self.view_scale_mode);
        let clipped_ui_rect = outer_rect;
        {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(clipped_ui_rect));
            child.set_clip_rect(clipped_ui_rect);
            self.gl_video.paint(&mut child, img_rect);
        }
        if let Some(reason) = no_picture_because {
            // The last picture stays visible; without a word it would look like a frozen screen.
            let painter = ui.painter();
            let text = painter.layout_no_wrap(
                reason.to_owned(),
                FontId::proportional(14.0),
                Color32::WHITE,
            );
            let banner = Align2::CENTER_TOP.anchor_size(
                outer_rect.center_top() + egui::vec2(0.0, 12.0),
                text.size() + egui::vec2(28.0, 16.0),
            );
            painter.rect_filled(banner, 8.0, Color32::from_black_alpha(210));
            painter.galley(
                banner.shrink2(egui::vec2(14.0, 8.0)).min,
                text,
                Color32::WHITE,
            );
        }

        let hud_visible = self.hud.visible;
        let hud_rect = self.hud.hud_rect;
        let popover_rect = self.popover_rect;
        let palette_open = self.command_palette.open;
        let any_popup_open = egui::Popup::is_any_open(ui.ctx());
        let popover_open_at_start = self.active_popover.is_some();
        let is_over_hud_or_pop = |pos: Pos2| -> bool {
            let over_hud = hud_visible
                && hud_rect
                    .map(|r| r.expand(6.0).contains(pos))
                    .unwrap_or(false);
            let over_pop = popover_rect
                .map(|r| r.expand(4.0).contains(pos))
                .unwrap_or(false);
            over_pop || over_hud
        };
        let pointer_over_foreground = |pos: Pos2| -> bool {
            palette_open || popover_open_at_start || is_over_hud_or_pop(pos) || any_popup_open
        };

        let events = std::mem::take(&mut self.frame_events);
        let visible_img_rect = img_rect.intersect(outer_rect);

        // Click on canvas outside an open studio popover dismisses it on pointer-down without
        // leaking MouseDown (or leaving MouseDown stuck!) to the remote host.
        if popover_open_at_start && !any_popup_open && !palette_open {
            let dismiss_click = events.iter().any(|ev| {
                matches!(
                    ev,
                    egui::Event::PointerButton {
                        pos,
                        pressed: true,
                        ..
                    } if outer_rect.contains(*pos) && !is_over_hud_or_pop(*pos)
                )
            });
            if dismiss_click {
                self.active_popover = None;
                self.viewer_focused = true;
            }
        }

        let pointer_pressed_in_canvas = events.iter().any(|ev| {
            matches!(
                ev,
                egui::Event::PointerButton {
                    pos,
                    pressed: true,
                    ..
                } if visible_img_rect.contains(*pos) && !pointer_over_foreground(*pos)
            )
        });

        // Use `clicked_by(Primary)` rather than `clicked()` so Space/Enter (`FAKE_PRIMARY_CLICKED`)
        // on a focused canvas can never masquerade as a pointer click.
        if (pointer_pressed_in_canvas
            || response.clicked_by(egui::PointerButton::Primary)
            || response.secondary_clicked()
            || response.drag_started())
            && !any_popup_open
            && !palette_open
            && self.active_popover.is_none()
        {
            self.viewer_focused = true;
        }

        // Hold egui keyboard focus on the remote canvas with an exclusive focus-lock filter so
        // pressing Tab, Arrow keys, or Escape inside the remote desktop never shifts egui focus
        // onto toolbar/sidebar buttons (which would make `wants_keyboard_input()` true and block
        // subsequent shortcuts).
        let should_lock_canvas_focus = self.viewer_focused
            && self.capture_keyboard
            && self.active_popover.is_none()
            && !palette_open
            && !any_popup_open;
        ui.ctx().options_mut(|o| {
            o.zoom_with_keyboard = !should_lock_canvas_focus;
        });
        if should_lock_canvas_focus {
            self.enforce_remote_canvas_focus(ui.ctx());
        } else {
            ui.ctx().memory_mut(|m| m.surrender_focus(canvas_id));
        }

        let window_focused = ui.ctx().input(|i| i.focused);
        let other_widget_focused = ui
            .ctx()
            .memory(|m| m.focused().is_some_and(|id| id != canvas_id));
        let wants_kb =
            other_widget_focused || palette_open || self.active_popover.is_some() || any_popup_open;

        if !window_focused || !self.viewer_focused || !self.capture_keyboard || wants_kb {
            self.release_all_held_remote_inputs();
        }

        let cur_mods = ui.ctx().input(|i| i.modifiers);
        let raw_hover = ui.ctx().input(|i| i.pointer.hover_pos());
        let hovered = raw_hover.filter(|p| {
            visible_img_rect.contains(*p)
                && !pointer_over_foreground(*p)
                && (response.hovered() || response.dragged())
        });

        let Some(sess_ref) = self.session.as_ref() else {
            return;
        };
        let host_os = sess_ref.remote_os();
        let input_queue = Arc::clone(&sess_ref.input_queue);

        if let Some(pos) = hovered {
            if self.last_mouse_sent.elapsed() >= Duration::from_millis(8) {
                let (nx, ny) = normalize_pos_in_rect(pos, img_rect);
                input_queue.push_move(nx, ny, self.selected_display.clone());
                self.last_mouse_sent = Instant::now();
            }
        }

        let suppress_mods = self.hotkey_tracker.should_suppress_modifiers(cur_mods);
        let mut kb_active =
            window_focused && self.capture_keyboard && self.viewer_focused && !wants_kb;
        let prev_mods_before_frame = self.prev_modifiers;
        if kb_active {
            if has_command_modifier(cur_mods) {
                self.last_command_mod = Some((Instant::now(), cur_mods));
            } else if has_command_modifier(prev_mods_before_frame) {
                // Command modifier was just released this frame; preserve chord modifiers briefly
                // so a sloppy Ctrl-up-before-V-up sequence still recovers an empty-clipboard Ctrl+V.
                self.last_command_mod = Some((Instant::now(), prev_mods_before_frame));
            }
        }

        let frame_has_ime_or_text = kb_active
            && events.iter().any(|ev| {
                matches!(ev, egui::Event::Ime(_) | egui::Event::Text(_))
                    && !matches!(ev, egui::Event::Text(t) if t.is_empty())
            });
        let has_non_ascii_text = kb_active
            && events
                .iter()
                .any(|ev| matches!(ev, egui::Event::Text(t) if !t.is_empty() && !t.is_ascii()));
        let has_clipboard_event = kb_active
            && events.iter().any(|ev| {
                matches!(
                    ev,
                    egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)
                )
            });
        let dispatched_key_down = has_clipboard_event
            || (kb_active
                && events.iter().any(|ev| {
                    matches!(
                        ev,
                        egui::Event::Key {
                            key,
                            physical_key,
                            pressed: true,
                            modifiers,
                            ..
                        } if resolve_egui_key_code(*key, *physical_key).is_some()
                            && !(has_non_ascii_text
                                && !modifiers.ctrl
                                && !modifiers.alt
                                && !modifiers.mac_cmd)
                    )
                }));
        let has_ctrl_alt_cmd = cur_mods.ctrl || cur_mods.alt || cur_mods.mac_cmd;

        for idx in 0..events.len() {
            let ev = events[idx].clone();
            let remaining_events = &events[idx + 1..];
            match ev {
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                } => {
                    let mapped = match button {
                        egui::PointerButton::Primary => Some(MouseBtn::Left),
                        egui::PointerButton::Secondary => Some(MouseBtn::Right),
                        egui::PointerButton::Middle => Some(MouseBtn::Middle),
                        _ => None,
                    };
                    let blocked = pointer_over_foreground(pos);
                    if visible_img_rect.contains(pos) && !blocked {
                        if pressed {
                            self.last_command_mod = None;
                        }
                        let (nx, ny) = normalize_pos_in_rect(pos, img_rect);
                        if let Some(btn) = mapped {
                            let should_send = if pressed {
                                if !self.held_remote_buttons.contains(&btn) {
                                    self.held_remote_buttons.push(btn);
                                }
                                true
                            } else {
                                let before = self.held_remote_buttons.len();
                                self.held_remote_buttons.retain(|b| *b != btn);
                                self.held_remote_buttons.len() != before
                            };
                            if should_send {
                                if let Some(s) = self.session.as_ref() {
                                    if kb_active && !suppress_mods {
                                        sync_modifier_diff(s, &mut self.prev_modifiers, modifiers);
                                    }
                                    s.send_mouse_button_at(
                                        btn,
                                        pressed,
                                        Some((nx, ny)),
                                        self.selected_display.clone(),
                                    );
                                }
                            }
                        }
                    } else if !pressed {
                        if let Some(btn) = mapped {
                            let before = self.held_remote_buttons.len();
                            self.held_remote_buttons.retain(|b| *b != btn);
                            if self.held_remote_buttons.len() != before {
                                if let Some(s) = self.session.as_ref() {
                                    s.send_mouse_button_at(btn, false, None, None);
                                }
                            }
                        }
                    } else if pressed && !blocked {
                        self.viewer_focused = false;
                        kb_active = false;
                        ui.ctx().memory_mut(|m| m.surrender_focus(canvas_id));
                        self.release_all_held_remote_inputs();
                    }
                }
                egui::Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                } => {
                    if hovered.is_some() {
                        if kb_active && !suppress_mods {
                            if let Some(s) = self.session.as_ref() {
                                sync_modifier_diff(s, &mut self.prev_modifiers, modifiers);
                            }
                        }
                        let (dx, dy) = scale_scroll_delta(unit, delta);
                        input_queue.push_scroll(dx, dy);
                    }
                }
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed,
                    repeat,
                    modifiers,
                } => {
                    if kb_active && key == IME_TOGGLE_SENTINEL {
                        // 한/영 rewritten by the native key tap: toggle the host IME once per
                        // physical press instead of forwarding a key the host cannot map.
                        if pressed && !repeat {
                            if let Some(s) = self.session.as_ref() {
                                s.send_ime_toggle();
                            }
                        }
                        continue;
                    }
                    if kb_active {
                        if !pressed {
                            if consume_synthesized_clipboard_key(
                                &mut self.synthesized_clipboard_keys,
                                key,
                                physical_key,
                            ) {
                                continue;
                            }
                            if self.suppressed_non_ascii_keys.remove(&key)
                                || physical_key
                                    .is_some_and(|pk| self.suppressed_non_ascii_keys.remove(&pk))
                            {
                                continue;
                            }
                            if let Some(chord_mods) = detect_swallowed_paste_key_up(
                                key,
                                physical_key,
                                modifiers,
                                self.prev_modifiers,
                                frame_has_ime_or_text,
                                &self.held_remote_keys,
                                &mut self.last_command_mod,
                            ) {
                                if let Some(s) = self.session.as_ref() {
                                    send_clipboard_shortcut(
                                        s,
                                        &mut self.prev_modifiers,
                                        chord_mods,
                                        cur_mods,
                                        host_os,
                                        "KeyV",
                                        "V",
                                    );
                                }
                                if !has_command_modifier(cur_mods) {
                                    self.last_command_mod = None;
                                }
                                continue;
                            }
                        } else {
                            consume_synthesized_clipboard_key(
                                &mut self.synthesized_clipboard_keys,
                                key,
                                physical_key,
                            );
                            self.suppressed_non_ascii_keys.remove(&key);
                            if let Some(pk) = physical_key {
                                self.suppressed_non_ascii_keys.remove(&pk);
                            }
                            if !has_command_modifier(modifiers) {
                                self.last_command_mod = None;
                            }
                            if has_non_ascii_text
                                && !modifiers.ctrl
                                && !modifiers.alt
                                && !modifiers.mac_cmd
                            {
                                self.suppressed_non_ascii_keys.insert(key);
                                if let Some(pk) = physical_key {
                                    self.suppressed_non_ascii_keys.insert(pk);
                                }
                                continue;
                            }
                        }
                        if let Some(s) = self.session.as_ref() {
                            if !suppress_mods {
                                sync_modifier_diff(s, &mut self.prev_modifiers, modifiers);
                            }
                            if let Some(code) = resolve_egui_key_code(key, physical_key) {
                                let key_name = format!("{key:?}");
                                if pressed {
                                    self.held_remote_keys.insert(key, (code, key_name.clone()));
                                } else {
                                    self.held_remote_keys.remove(&key);
                                    if let Some(pk) = physical_key {
                                        self.held_remote_keys.remove(&pk);
                                    }
                                }
                                s.send_key(
                                    code.to_string(),
                                    key_name,
                                    pressed,
                                    modifiers_from_egui(&modifiers),
                                );
                            }
                        }
                    }
                }
                egui::Event::Text(text)
                    if kb_active
                        && !text.chars().all(char::is_control)
                        && should_forward_text_event(
                            &text,
                            false,
                            dispatched_key_down,
                            has_ctrl_alt_cmd,
                        ) =>
                {
                    self.last_command_mod = None;
                    if let Some(s) = self.session.as_ref() {
                        s.send_text(text);
                    }
                }
                egui::Event::Paste(text) if kb_active => {
                    if let Some(s) = self.session.as_ref() {
                        let peeked = peek_clipboard_release_modifiers(
                            remaining_events,
                            egui::Key::V,
                            egui::Key::Paste,
                            cfg!(target_os = "windows").then_some(egui::Key::Insert),
                        );
                        let chord_mods =
                            effective_clipboard_chord_mods(peeked, cur_mods, self.prev_modifiers);
                        // Publish the viewer clipboard ahead of the forwarded shortcut in the same
                        // ordered input stream so the host pastes exactly this text.
                        if !text.is_empty() {
                            s.send_clipboard_set(text);
                        }
                        send_clipboard_shortcut(
                            s,
                            &mut self.prev_modifiers,
                            chord_mods,
                            cur_mods,
                            host_os,
                            "KeyV",
                            "V",
                        );
                        record_synthesized_clipboard_keys(
                            &mut self.synthesized_clipboard_keys,
                            egui::Key::V,
                            egui::Key::Paste,
                            cfg!(target_os = "windows") && chord_mods.shift,
                            egui::Key::Insert,
                        );
                        if !has_command_modifier(cur_mods) {
                            self.last_command_mod = None;
                        }
                    }
                }
                egui::Event::Ime(ime_ev) if kb_active => {
                    self.last_command_mod = None;
                    if let egui::ImeEvent::Commit(text) = ime_ev {
                        if !text.is_empty() {
                            if let Some(s) = self.session.as_ref() {
                                s.send_text(text);
                            }
                        }
                    }
                }
                egui::Event::Copy if kb_active => {
                    if let Some(s) = self.session.as_ref() {
                        let peeked = peek_clipboard_release_modifiers(
                            remaining_events,
                            egui::Key::C,
                            egui::Key::Copy,
                            cfg!(target_os = "windows").then_some(egui::Key::Insert),
                        );
                        let chord_mods =
                            effective_clipboard_chord_mods(peeked, cur_mods, self.prev_modifiers);
                        send_clipboard_shortcut(
                            s,
                            &mut self.prev_modifiers,
                            chord_mods,
                            cur_mods,
                            host_os,
                            "KeyC",
                            "C",
                        );
                        s.request_clipboard_readback();
                        record_synthesized_clipboard_keys(
                            &mut self.synthesized_clipboard_keys,
                            egui::Key::C,
                            egui::Key::Copy,
                            cfg!(target_os = "windows") && chord_mods.ctrl,
                            egui::Key::Insert,
                        );
                        if !has_command_modifier(cur_mods) {
                            self.last_command_mod = None;
                        }
                    }
                }
                egui::Event::Cut if kb_active => {
                    if let Some(s) = self.session.as_ref() {
                        let peeked = peek_clipboard_release_modifiers(
                            remaining_events,
                            egui::Key::X,
                            egui::Key::Cut,
                            cfg!(target_os = "windows").then_some(egui::Key::Delete),
                        );
                        let chord_mods =
                            effective_clipboard_chord_mods(peeked, cur_mods, self.prev_modifiers);
                        let is_win_shift_delete = cfg!(target_os = "windows")
                            && chord_mods.shift
                            && !has_command_modifier(chord_mods);
                        if is_win_shift_delete {
                            let shift_only = egui::Modifiers {
                                shift: true,
                                ..Default::default()
                            };
                            sync_modifier_diff(s, &mut self.prev_modifiers, shift_only);
                            let wire_mods = modifiers_from_egui(&shift_only);
                            s.send_key("Delete".into(), "Delete".into(), true, wire_mods);
                            s.send_key("Delete".into(), "Delete".into(), false, wire_mods);
                            sync_modifier_diff(s, &mut self.prev_modifiers, cur_mods);
                            self.synthesized_clipboard_keys.insert(egui::Key::Delete);
                            s.request_clipboard_readback();
                        } else {
                            send_clipboard_shortcut(
                                s,
                                &mut self.prev_modifiers,
                                chord_mods,
                                cur_mods,
                                host_os,
                                "KeyX",
                                "X",
                            );
                            s.request_clipboard_readback();
                            record_synthesized_clipboard_keys(
                                &mut self.synthesized_clipboard_keys,
                                egui::Key::X,
                                egui::Key::Cut,
                                cfg!(target_os = "windows") && chord_mods.shift,
                                egui::Key::Delete,
                            );
                        }
                        if !has_command_modifier(cur_mods) {
                            self.last_command_mod = None;
                        }
                    }
                }
                _ => {}
            }
        }

        if kb_active && !suppress_mods {
            if let Some(s) = self.session.as_ref() {
                sync_modifier_diff(s, &mut self.prev_modifiers, cur_mods);
            }
        }
    }
}

fn has_command_modifier(mods: egui::Modifiers) -> bool {
    mods.ctrl || mods.mac_cmd || mods.command
}

pub(crate) fn remote_clipboard_uses_meta(host_os: Option<OsKind>) -> bool {
    matches!(host_os, Some(OsKind::MacOs))
}

pub(crate) fn build_clipboard_chord_modifiers(
    chord_mods: egui::Modifiers,
    remote_uses_meta: bool,
) -> egui::Modifiers {
    let had_primary_cmd = has_command_modifier(chord_mods);
    egui::Modifiers {
        ctrl: !remote_uses_meta,
        mac_cmd: remote_uses_meta,
        command: true,
        shift: had_primary_cmd && chord_mods.shift,
        alt: had_primary_cmd && chord_mods.alt,
    }
}

fn peek_clipboard_release_modifiers(
    remaining_events: &[egui::Event],
    primary: egui::Key,
    media: egui::Key,
    alt_key: Option<egui::Key>,
) -> Option<egui::Modifiers> {
    remaining_events.iter().find_map(|ev| match ev {
        egui::Event::Key {
            key,
            physical_key,
            pressed: false,
            modifiers,
            ..
        } => {
            let matches_key = *key == primary
                || *physical_key == Some(primary)
                || *key == media
                || alt_key.is_some_and(|ak| *key == ak || *physical_key == Some(ak));
            if matches_key
                && (has_command_modifier(*modifiers) || (alt_key.is_some() && modifiers.shift))
            {
                Some(*modifiers)
            } else {
                None
            }
        }
        _ => None,
    })
}

fn effective_clipboard_chord_mods(
    peeked_release_mods: Option<egui::Modifiers>,
    cur_mods: egui::Modifiers,
    prev_mods: egui::Modifiers,
) -> egui::Modifiers {
    if let Some(pm) = peeked_release_mods {
        if has_command_modifier(pm) || (cfg!(target_os = "windows") && pm.shift) {
            return pm;
        }
    }
    if has_command_modifier(cur_mods) {
        cur_mods
    } else if has_command_modifier(prev_mods) {
        prev_mods
    } else {
        cur_mods
    }
}

fn record_synthesized_clipboard_keys(
    synthesized: &mut HashSet<egui::Key>,
    primary: egui::Key,
    media: egui::Key,
    include_alt: bool,
    alt_key: egui::Key,
) {
    synthesized.insert(primary);
    synthesized.insert(media);
    if include_alt {
        synthesized.insert(alt_key);
    }
}

fn consume_synthesized_clipboard_key(
    synthesized: &mut HashSet<egui::Key>,
    key: egui::Key,
    physical_key: Option<egui::Key>,
) -> bool {
    let mut removed = synthesized.remove(&key);
    if let Some(pk) = physical_key {
        if synthesized.remove(&pk) {
            removed = true;
        }
    }
    if removed {
        // Clear sibling candidate keys from the same clipboard chord so stale entries
        // (e.g. Key::Copy / Key::Insert) never accumulate after release.
        let matched = [Some(key), physical_key];
        for candidate in matched.into_iter().flatten() {
            match candidate {
                egui::Key::C | egui::Key::Copy => {
                    synthesized.remove(&egui::Key::C);
                    synthesized.remove(&egui::Key::Copy);
                    synthesized.remove(&egui::Key::Insert);
                }
                egui::Key::V | egui::Key::Paste => {
                    synthesized.remove(&egui::Key::V);
                    synthesized.remove(&egui::Key::Paste);
                    synthesized.remove(&egui::Key::Insert);
                }
                egui::Key::X | egui::Key::Cut => {
                    synthesized.remove(&egui::Key::X);
                    synthesized.remove(&egui::Key::Cut);
                    synthesized.remove(&egui::Key::Delete);
                }
                egui::Key::Insert => {
                    synthesized.remove(&egui::Key::C);
                    synthesized.remove(&egui::Key::Copy);
                    synthesized.remove(&egui::Key::V);
                    synthesized.remove(&egui::Key::Paste);
                }
                egui::Key::Delete => {
                    synthesized.remove(&egui::Key::X);
                    synthesized.remove(&egui::Key::Cut);
                }
                _ => {}
            }
        }
    }
    removed
}

fn detect_swallowed_paste_key_up(
    key: egui::Key,
    physical_key: Option<egui::Key>,
    ev_mods: egui::Modifiers,
    prev_mods: egui::Modifiers,
    frame_has_ime_or_text: bool,
    held_remote_keys: &HashMap<egui::Key, (&'static str, String)>,
    last_command_mod: &mut Option<(Instant, egui::Modifiers)>,
) -> Option<egui::Modifiers> {
    if held_remote_keys.contains_key(&key)
        || physical_key.is_some_and(|pk| held_remote_keys.contains_key(&pk))
    {
        return None;
    }
    if key == egui::Key::V || physical_key == Some(egui::Key::V) {
        if has_command_modifier(ev_mods) {
            return Some(ev_mods);
        }
        if !frame_has_ime_or_text && has_command_modifier(prev_mods) {
            return Some(prev_mods);
        }
        if !frame_has_ime_or_text {
            if let Some((ts, saved)) = last_command_mod.take() {
                if ts.elapsed() <= SWALLOWED_PASTE_RECOVERY_WINDOW && has_command_modifier(saved) {
                    return Some(saved);
                }
            }
        }
    }
    if cfg!(target_os = "windows")
        && (key == egui::Key::Insert || physical_key == Some(egui::Key::Insert))
        && (ev_mods.shift || prev_mods.shift)
        && !ev_mods.ctrl
        && !prev_mods.ctrl
    {
        return Some(egui::Modifiers::NONE);
    }
    None
}

pub(crate) fn send_clipboard_shortcut(
    sess: &RemoteSessionHandle,
    prev_modifiers: &mut egui::Modifiers,
    chord_mods: egui::Modifiers,
    restore_mods: egui::Modifiers,
    host_os: Option<OsKind>,
    key_code: &'static str,
    key_name: &'static str,
) {
    let desired = build_clipboard_chord_modifiers(chord_mods, remote_clipboard_uses_meta(host_os));
    sync_modifier_diff(sess, prev_modifiers, desired);
    let wire_mods = modifiers_from_egui(&desired);
    sess.send_key(key_code.to_string(), key_name.to_string(), true, wire_mods);
    sess.send_key(key_code.to_string(), key_name.to_string(), false, wire_mods);
    sync_modifier_diff(sess, prev_modifiers, restore_mods);
}

pub(crate) fn should_forward_text_event(
    text: &str,
    is_paste: bool,
    dispatched_key_down: bool,
    has_ctrl_alt_cmd: bool,
) -> bool {
    if text.is_empty() {
        return false;
    }
    if !text.is_ascii() {
        return true;
    }
    if is_paste {
        return !dispatched_key_down;
    }
    if has_ctrl_alt_cmd && dispatched_key_down {
        return false;
    }
    !dispatched_key_down
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use link_protocol::{
        BinaryInputPayload, ControlMessage, DisplayInfo, HostCapabilities, HostInfo,
        HostPermissions, OsKind,
    };
    use tempfile::tempdir;
    use tokio::sync::mpsc;

    use super::{should_forward_text_event, IME_TOGGLE_SENTINEL, REMOTE_CANVAS_ID};
    use crate::gui::gl_video::VideoFrameData;
    use crate::gui::viewer::{resolve_egui_key_code, DecodedFrame, RemoteSessionHandle};
    use crate::gui::{ActiveTab, LinkAnythingApp, StudioPopover};

    fn test_host_info(os: OsKind) -> HostInfo {
        HostInfo {
            host_id: "win-host-1".into(),
            name: "WinPC".into(),
            os,
            version: "0.6.0".into(),
            displays: vec![DisplayInfo {
                id: "win-display1".into(),
                name: "Primary".into(),
                width: 1920,
                height: 1080,
                x: 0,
                y: 0,
                scale: 1.0,
                primary: true,
            }],
            permissions: HostPermissions::default(),
            capabilities: HostCapabilities {
                os,
                capture_backend: "dxgi".into(),
                input_backend: "sendinput".into(),
                audio_available: false,
                clipboard_available: true,
                webrtc_h264: true,
                ffmpeg_available: false,
                hw_encoders: Vec::new(),
            },
            view_only: false,
        }
    }

    fn connected_app_for_test(
        os: OsKind,
    ) -> (
        tempfile::TempDir,
        egui::Context,
        LinkAnythingApp,
        mpsc::UnboundedReceiver<ControlMessage>,
    ) {
        let dir = tempdir().expect("tempdir");
        let ctx = egui::Context::default();
        let mut app = LinkAnythingApp::new_for_test(ctx.clone(), dir.path().to_path_buf());
        let (sess, ctrl_rx) =
            RemoteSessionHandle::dummy_connected_with_ctrl_rx_for_test(test_host_info(os));
        if let Ok(mut g) = sess.latest_frame.lock() {
            *g = Some(DecodedFrame {
                data: VideoFrameData::Rgba(Arc::new(egui::ColorImage::filled(
                    [640, 360],
                    egui::Color32::from_rgb(20, 24, 32),
                ))),
                seq: 1,
                codec: "tile",
                hw_encoded: false,
                decode_ms: 1.0,
            });
        }
        app.session = Some(sess);
        app.tab = ActiveTab::Connect;
        app.viewer_focused = true;
        app.capture_keyboard = true;
        // Run two warm-up frames so gl_video texture is uploaded and canvas_id installs its
        // focus-lock filter cleanly (matching a real running GUI).
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        (dir, ctx, app, ctrl_rx)
    }

    fn run_frame(
        ctx: &egui::Context,
        app: &mut LinkAnythingApp,
        modifiers: egui::Modifiers,
        events: Vec<egui::Event>,
        focused: bool,
    ) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            modifiers,
            events,
            focused,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            app.update_ui(ctx);
        });
    }

    fn key_ev(
        key: egui::Key,
        physical_key: Option<egui::Key>,
        pressed: bool,
        modifiers: egui::Modifiers,
    ) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key,
            pressed,
            repeat: false,
            modifiers,
        }
    }

    fn drain_inputs(app: &LinkAnythingApp) -> Vec<BinaryInputPayload> {
        app.session
            .as_ref()
            .expect("session")
            .input_queue
            .drain_for_test()
    }

    fn drain_control_inputs(
        rx: &mut mpsc::UnboundedReceiver<ControlMessage>,
    ) -> Vec<ControlMessage> {
        let mut out = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            if matches!(msg, ControlMessage::Input(_) | ControlMessage::ToggleIme) {
                out.push(msg);
            }
        }
        out
    }

    fn key_tuples(payloads: &[BinaryInputPayload]) -> Vec<(&str, bool, bool, bool)> {
        payloads
            .iter()
            .filter_map(|p| match p {
                BinaryInputPayload::Key {
                    code,
                    down,
                    modifiers,
                } => Some((code.as_str(), *down, modifiers.ctrl, modifiers.shift)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn suppresses_duplicate_ascii_punctuation_and_space_when_key_dispatched() {
        for ch in [".", ",", "/", "-", ";", "'", "[", "]", "\\", " ", "!", "@"] {
            assert!(
                !should_forward_text_event(ch, false, true, false),
                "expected {ch:?} not to double-fire when Key was dispatched"
            );
        }
    }

    #[test]
    fn forwards_unmapped_ascii_unicode_ime_and_paste_cleanly() {
        assert!(should_forward_text_event(".", false, false, false));
        assert!(should_forward_text_event("한", false, true, false));
        assert!(should_forward_text_event("한글", false, false, false));
        assert!(should_forward_text_event("hello", true, false, true));
        assert!(!should_forward_text_event("hello", true, true, true));
        assert!(!should_forward_text_event("", false, false, false));
    }

    #[test]
    fn resolves_key_code_with_physical_key_fallback() {
        assert_eq!(
            resolve_egui_key_code(egui::Key::Period, Some(egui::Key::Period)),
            Some("Period")
        );
        assert_eq!(
            resolve_egui_key_code(egui::Key::F24, Some(egui::Key::Num1)),
            Some("Digit1")
        );
        assert_eq!(resolve_egui_key_code(egui::Key::F24, None), None);
    }

    #[test]
    fn ctrl_shortcuts_use_single_ordered_input_queue_with_zero_video_channel_split() {
        let (_dir, ctx, mut app, mut ctrl_rx) = connected_app_for_test(OsKind::Windows);
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        // Ctrl+A pressed in same frame, then A released, then Ctrl released.
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![key_ev(egui::Key::A, Some(egui::Key::A), true, ctrl)],
            true,
        );
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![key_ev(egui::Key::A, Some(egui::Key::A), false, ctrl)],
            true,
        );
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);

        let inputs = drain_inputs(&app);
        assert_eq!(
            key_tuples(&inputs),
            vec![
                ("ControlLeft", true, true, false),
                ("KeyA", true, true, false),
                ("KeyA", false, true, false),
                ("ControlLeft", false, false, false),
            ]
        );
        assert!(
            drain_control_inputs(&mut ctrl_rx).is_empty(),
            "modifiers/keys must never split onto the /ws/remote video control channel"
        );
    }

    #[test]
    fn ctrl_c_v_x_chain_forwards_remote_shortcuts_not_local_clipboard_text() {
        let (_dir, ctx, mut app, mut ctrl_rx) = connected_app_for_test(OsKind::Windows);
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        // Hold Ctrl -> C (Event::Copy) -> C up -> V (Event::Paste with stale local Linux text)
        // -> V up -> X (Event::Cut) -> X up -> Z (normal shortcut while Ctrl STILL held!) -> Ctrl up
        run_frame(&ctx, &mut app, ctrl, vec![], true);
        run_frame(&ctx, &mut app, ctrl, vec![egui::Event::Copy], true);
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![key_ev(egui::Key::C, Some(egui::Key::C), false, ctrl)],
            true,
        );
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![egui::Event::Paste("stale-linux-clipboard".into())],
            true,
        );
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![key_ev(egui::Key::V, Some(egui::Key::V), false, ctrl)],
            true,
        );
        run_frame(&ctx, &mut app, ctrl, vec![egui::Event::Cut], true);
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![key_ev(egui::Key::X, Some(egui::Key::X), false, ctrl)],
            true,
        );
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![
                key_ev(egui::Key::Z, Some(egui::Key::Z), true, ctrl),
                key_ev(egui::Key::Z, Some(egui::Key::Z), false, ctrl),
            ],
            true,
        );
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);

        let inputs = drain_inputs(&app);
        assert!(
            !inputs
                .iter()
                .any(|p| matches!(p, BinaryInputPayload::Text { .. })),
            "Ctrl+V inside remote desktop must send Ctrl+V, never type stale local clipboard text: {inputs:?}"
        );
        assert_eq!(
            key_tuples(&inputs),
            vec![
                ("ControlLeft", true, true, false),
                ("KeyC", true, true, false),
                ("KeyC", false, true, false),
                ("KeyV", true, true, false),
                ("KeyV", false, true, false),
                ("KeyX", true, true, false),
                ("KeyX", false, true, false),
                ("KeyZ", true, true, false),
                ("KeyZ", false, true, false),
                ("ControlLeft", false, false, false),
            ]
        );
        assert!(drain_control_inputs(&mut ctrl_rx).is_empty());
    }

    #[test]
    fn ctrl_v_with_empty_local_clipboard_recovers_from_egui_winit_swallowed_keydown() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::Windows);
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        // Case A: Normal release (Ctrl down -> V down swallowed by egui-winit -> V up -> Ctrl up)
        run_frame(&ctx, &mut app, ctrl, vec![], true);
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![key_ev(egui::Key::V, Some(egui::Key::V), false, ctrl)],
            true,
        );
        // Repeated Ctrl+V while still holding Ctrl
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![key_ev(egui::Key::V, Some(egui::Key::V), false, ctrl)],
            true,
        );
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);

        let inputs_a = drain_inputs(&app);
        assert_eq!(
            key_tuples(&inputs_a),
            vec![
                ("ControlLeft", true, true, false),
                ("KeyV", true, true, false),
                ("KeyV", false, true, false),
                ("KeyV", true, true, false),
                ("KeyV", false, true, false),
                ("ControlLeft", false, false, false),
            ]
        );

        // Case B: Sloppy release (Ctrl down -> V down swallowed -> Ctrl up -> V up 1 frame later)
        run_frame(&ctx, &mut app, ctrl, vec![], true);
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![key_ev(
                egui::Key::V,
                Some(egui::Key::V),
                false,
                egui::Modifiers::NONE,
            )],
            true,
        );

        let inputs_b = drain_inputs(&app);
        assert_eq!(
            key_tuples(&inputs_b),
            vec![
                ("ControlLeft", true, true, false),
                ("ControlLeft", false, false, false),
                ("ControlLeft", true, true, false),
                ("KeyV", true, true, false),
                ("KeyV", false, true, false),
                ("ControlLeft", false, false, false),
            ]
        );

        // Case C: Normal typing 'v' right after Ctrl+A must NOT synthesize Ctrl+V
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![
                key_ev(egui::Key::A, Some(egui::Key::A), true, ctrl),
                key_ev(egui::Key::A, Some(egui::Key::A), false, ctrl),
            ],
            true,
        );
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        let _ = drain_inputs(&app);

        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                key_ev(
                    egui::Key::V,
                    Some(egui::Key::V),
                    true,
                    egui::Modifiers::NONE,
                ),
                key_ev(
                    egui::Key::V,
                    Some(egui::Key::V),
                    false,
                    egui::Modifiers::NONE,
                ),
            ],
            true,
        );
        let inputs_c = drain_inputs(&app);
        assert_eq!(
            key_tuples(&inputs_c),
            vec![("KeyV", true, false, false), ("KeyV", false, false, false),]
        );
    }

    #[test]
    fn ctrl_shift_copy_paste_and_fast_single_frame_taps_preserve_modifiers() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::Windows);
        let ctrl_shift = egui::Modifiers {
            ctrl: true,
            command: true,
            shift: true,
            ..Default::default()
        };

        // Ctrl+Shift+C (Windows Terminal / DevTools) and Ctrl+Shift+V (paste plain text)
        run_frame(&ctx, &mut app, ctrl_shift, vec![egui::Event::Copy], true);
        run_frame(
            &ctx,
            &mut app,
            ctrl_shift,
            vec![key_ev(egui::Key::C, Some(egui::Key::C), false, ctrl_shift)],
            true,
        );
        run_frame(
            &ctx,
            &mut app,
            ctrl_shift,
            vec![egui::Event::Paste("clip".into())],
            true,
        );
        run_frame(
            &ctx,
            &mut app,
            ctrl_shift,
            vec![key_ev(egui::Key::V, Some(egui::Key::V), false, ctrl_shift)],
            true,
        );
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);

        let inputs = drain_inputs(&app);
        assert_eq!(
            key_tuples(&inputs),
            vec![
                ("ControlLeft", true, true, false),
                ("ShiftLeft", true, true, true),
                ("KeyC", true, true, true),
                ("KeyC", false, true, true),
                ("KeyV", true, true, true),
                ("KeyV", false, true, true),
                ("ControlLeft", false, false, true),
                ("ShiftLeft", false, false, false),
            ]
        );

        // Single-frame ultra-fast Ctrl+C tap where Ctrl is already released by frame end
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                egui::Event::Copy,
                key_ev(
                    egui::Key::C,
                    Some(egui::Key::C),
                    false,
                    egui::Modifiers::NONE,
                ),
            ],
            true,
        );
        let fast_inputs = drain_inputs(&app);
        assert_eq!(
            key_tuples(&fast_inputs),
            vec![
                ("ControlLeft", true, true, false),
                ("KeyC", true, true, false),
                ("KeyC", false, true, false),
                ("ControlLeft", false, false, false),
            ]
        );
    }

    #[test]
    fn paste_publishes_viewer_clipboard_before_ctrl_v_and_copy_reads_back_after_ctrl_c() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::Linux);
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![egui::Event::Paste("뷰어 클립보드".into())],
            true,
        );
        let paste = drain_inputs(&app);
        let set_idx = paste
            .iter()
            .position(|p| matches!(p, BinaryInputPayload::ClipboardSet { text } if text == "뷰어 클립보드"))
            .expect("paste must publish the viewer clipboard");
        let v_down_idx = paste
            .iter()
            .position(
                |p| matches!(p, BinaryInputPayload::Key { code, down: true, .. } if code == "KeyV"),
            )
            .expect("paste must forward Ctrl+V");
        assert!(
            set_idx < v_down_idx,
            "ClipboardSet must precede Ctrl+V in the ordered stream: {paste:?}"
        );
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![key_ev(egui::Key::V, Some(egui::Key::V), false, ctrl)],
            true,
        );
        let _ = drain_inputs(&app);

        run_frame(&ctx, &mut app, ctrl, vec![egui::Event::Copy], true);
        let copy = drain_inputs(&app);
        let c_up_idx = copy
            .iter()
            .position(|p| matches!(p, BinaryInputPayload::Key { code, down: false, .. } if code == "KeyC"))
            .expect("copy must forward Ctrl+C");
        let readback_idx = copy
            .iter()
            .position(|p| matches!(p, BinaryInputPayload::ClipboardReadback))
            .expect("copy must request a host clipboard readback");
        assert!(
            c_up_idx < readback_idx,
            "readback must follow the forwarded Ctrl+C: {copy:?}"
        );
        assert!(!copy
            .iter()
            .any(|p| matches!(p, BinaryInputPayload::ClipboardSet { .. })));

        // Host replies with clipboard_data: the local clipboard is updated silently.
        if let Some(s) = app.session.as_ref() {
            *s.clipboard_from_host.lock().expect("clip") = Some("호스트 텍스트".into());
        }
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        assert_eq!(app.clipboard_draft, "호스트 텍스트");
        // An empty readback (image selection / clipboard disabled) keeps the previous text.
        if let Some(s) = app.session.as_ref() {
            *s.clipboard_from_host.lock().expect("clip") = Some(String::new());
        }
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        assert_eq!(app.clipboard_draft, "호스트 텍스트");
    }

    #[test]
    fn native_hangul_key_sentinel_sends_one_ordered_ime_toggle_and_never_leaks_a_key() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::Linux);
        let sentinel = IME_TOGGLE_SENTINEL;
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                key_ev(
                    egui::Key::A,
                    Some(egui::Key::A),
                    true,
                    egui::Modifiers::NONE,
                ),
                key_ev(
                    egui::Key::A,
                    Some(egui::Key::A),
                    false,
                    egui::Modifiers::NONE,
                ),
                key_ev(sentinel, Some(sentinel), true, egui::Modifiers::NONE),
                key_ev(sentinel, Some(sentinel), false, egui::Modifiers::NONE),
                key_ev(
                    egui::Key::B,
                    Some(egui::Key::B),
                    true,
                    egui::Modifiers::NONE,
                ),
            ],
            true,
        );
        let inputs = drain_inputs(&app);
        let toggles: Vec<usize> = inputs
            .iter()
            .enumerate()
            .filter(|(_, p)| matches!(p, BinaryInputPayload::ImeToggle))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(toggles.len(), 1, "exactly one toggle per press: {inputs:?}");
        let pos = |c: &str| {
            inputs
                .iter()
                .position(
                    |p| matches!(p, BinaryInputPayload::Key { code, down: true, .. } if code == c),
                )
                .expect(c)
        };
        assert!(pos("KeyA") < toggles[0] && toggles[0] < pos("KeyB"));
        assert!(!inputs.iter().any(
            |p| matches!(p, BinaryInputPayload::Key { code, .. } if code == "F35" || code.is_empty())
        ));

        // Without keyboard capture the sentinel is ignored like any other key.
        app.capture_keyboard = false;
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![key_ev(
                sentinel,
                Some(sentinel),
                true,
                egui::Modifiers::NONE,
            )],
            true,
        );
        assert!(!drain_inputs(&app)
            .iter()
            .any(|p| matches!(p, BinaryInputPayload::ImeToggle)));
    }

    #[test]
    fn tab_arrows_escape_ctrl_k_and_ctrl_zoom_stay_on_remote_canvas_without_stealing_focus() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::Windows);
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        // Press Tab, Arrows, Escape across multiple frames — none may move egui focus off canvas_id
        for key in [
            egui::Key::Tab,
            egui::Key::ArrowRight,
            egui::Key::ArrowDown,
            egui::Key::ArrowLeft,
            egui::Key::ArrowUp,
            egui::Key::Escape,
        ] {
            run_frame(
                &ctx,
                &mut app,
                egui::Modifiers::NONE,
                vec![
                    key_ev(key, Some(key), true, egui::Modifiers::NONE),
                    key_ev(key, Some(key), false, egui::Modifiers::NONE),
                ],
                true,
            );
            assert_eq!(
                ctx.memory(|m| m.focused()),
                Some(egui::Id::new(REMOTE_CANVAS_ID)),
                "key {key:?} must not shift egui focus away from the remote canvas"
            );
        }
        let nav_inputs = drain_inputs(&app);
        assert_eq!(nav_inputs.len(), 12);

        // Ctrl+K must go to remote host, NOT open local command palette.
        // Ctrl+= / Ctrl+- / Ctrl+0 must go to remote host, NOT zoom local egui UI.
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![
                key_ev(egui::Key::K, Some(egui::Key::K), true, ctrl),
                key_ev(egui::Key::K, Some(egui::Key::K), false, ctrl),
                key_ev(egui::Key::Equals, Some(egui::Key::Equals), true, ctrl),
                key_ev(egui::Key::Equals, Some(egui::Key::Equals), false, ctrl),
                key_ev(egui::Key::Minus, Some(egui::Key::Minus), true, ctrl),
                key_ev(egui::Key::Minus, Some(egui::Key::Minus), false, ctrl),
                key_ev(egui::Key::Num0, Some(egui::Key::Num0), true, ctrl),
                key_ev(egui::Key::Num0, Some(egui::Key::Num0), false, ctrl),
            ],
            true,
        );
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);

        assert!(!app.command_palette.open);
        assert!((ctx.zoom_factor() - 1.0).abs() < f32::EPSILON);
        let shortcut_inputs = drain_inputs(&app);
        assert_eq!(
            key_tuples(&shortcut_inputs),
            vec![
                ("ControlLeft", true, true, false),
                ("KeyK", true, true, false),
                ("KeyK", false, true, false),
                ("Equal", true, true, false),
                ("Equal", false, true, false),
                ("Minus", true, true, false),
                ("Minus", false, true, false),
                ("Digit0", true, true, false),
                ("Digit0", false, true, false),
                ("ControlLeft", false, false, false),
            ]
        );

        // And Ctrl+C right after Tab/Arrows/Escape still works immediately!
        run_frame(&ctx, &mut app, ctrl, vec![egui::Event::Copy], true);
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        let copy_inputs = drain_inputs(&app);
        assert_eq!(
            key_tuples(&copy_inputs),
            vec![
                ("ControlLeft", true, true, false),
                ("KeyC", true, true, false),
                ("KeyC", false, true, false),
                ("ControlLeft", false, false, false),
            ]
        );
    }

    #[test]
    fn macos_remote_host_maps_clipboard_shortcuts_to_meta_and_local_popover_isolates_input() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::MacOs);
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        // Linux client pressing Ctrl+C against a macOS host: temporarily swaps ControlLeft -> MetaLeft
        run_frame(&ctx, &mut app, ctrl, vec![egui::Event::Copy], true);
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        let mac_inputs = drain_inputs(&app);
        let mac_codes: Vec<(&str, bool)> = mac_inputs
            .iter()
            .filter_map(|p| match p {
                BinaryInputPayload::Key { code, down, .. } => Some((code.as_str(), *down)),
                _ => None,
            })
            .collect();
        assert_eq!(
            mac_codes,
            vec![
                ("MetaLeft", true),
                ("KeyC", true),
                ("KeyC", false),
                ("MetaLeft", false),
                ("ControlLeft", true),
                ("ControlLeft", false),
            ]
        );

        // Open local clipboard popover -> focus a local widget -> remote must receive ZERO input
        app.active_popover = Some(StudioPopover::Clipboard);
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        let foreign_id = egui::Id::new("local_clipboard_draft_focus");
        ctx.memory_mut(|m| m.request_focus(foreign_id));
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![egui::Event::Copy, egui::Event::Paste("local".into())],
            true,
        );
        assert!(
            drain_inputs(&app).is_empty(),
            "local clipboard popover input must not leak to remote session"
        );
    }

    #[test]
    fn window_blur_releases_held_modifiers_and_keys_on_input_queue() {
        let (_dir, ctx, mut app, mut ctrl_rx) = connected_app_for_test(OsKind::Windows);
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![key_ev(egui::Key::A, Some(egui::Key::A), true, ctrl)],
            true,
        );
        let _ = drain_inputs(&app);

        // Window loses focus (Alt-Tab away) -> must release KeyA and ControlLeft on input_queue
        run_frame(&ctx, &mut app, ctrl, vec![], false);
        let released = drain_inputs(&app);
        assert_eq!(
            key_tuples(&released),
            vec![
                ("KeyA", false, false, false),
                ("ControlLeft", false, false, false),
            ]
        );
        assert!(drain_control_inputs(&mut ctrl_rx).is_empty());
    }

    #[test]
    fn korean_ime_and_period_do_not_double_fire_or_false_trigger_swallowed_paste() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::Windows);
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        // 1. Period key + Text(".") must send only Key("Period"), never duplicate Text(".")
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                key_ev(
                    egui::Key::Period,
                    Some(egui::Key::Period),
                    true,
                    egui::Modifiers::NONE,
                ),
                egui::Event::Text(".".into()),
                key_ev(
                    egui::Key::Period,
                    Some(egui::Key::Period),
                    false,
                    egui::Modifiers::NONE,
                ),
            ],
            true,
        );
        let dot_inputs = drain_inputs(&app);
        assert_eq!(
            key_tuples(&dot_inputs),
            vec![
                ("Period", true, false, false),
                ("Period", false, false, false),
            ]
        );
        assert!(
            !dot_inputs
                .iter()
                .any(|p| matches!(p, BinaryInputPayload::Text { .. })),
            "period key must not double-input via Text event"
        );

        // 2. Ctrl+A followed immediately by Korean IME commit on physical V key ('ㅍ')
        //    must NOT falsely trigger swallowed Ctrl+V on Key::V release!
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![
                key_ev(egui::Key::A, Some(egui::Key::A), true, ctrl),
                key_ev(egui::Key::A, Some(egui::Key::A), false, ctrl),
            ],
            true,
        );
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        let _ = drain_inputs(&app);

        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                egui::Event::Ime(egui::ImeEvent::Commit("ㅍ".into())),
                key_ev(
                    egui::Key::V,
                    Some(egui::Key::V),
                    false,
                    egui::Modifiers::NONE,
                ),
            ],
            true,
        );
        let ime_inputs = drain_inputs(&app);
        assert!(ime_inputs
            .iter()
            .any(|p| matches!(p, BinaryInputPayload::Text { text } if text == "ㅍ")));
        assert!(
            !ime_inputs
                .iter()
                .any(|p| matches!(p, BinaryInputPayload::Key { code, down: true, .. } if code == "ControlLeft" || code == "KeyV")),
            "Korean IME commit on physical V key must never falsely synthesize Ctrl+V: {ime_inputs:?}"
        );

        // 3. Ctrl+C followed immediately by Korean IME Preedit("ㅍ") + Key::V up (both same-frame
        //    and next-frame) or reversed [Key::V up, Ime::Commit("ㅍ")] must never false-fire Ctrl+V.
        run_frame(&ctx, &mut app, ctrl, vec![egui::Event::Copy], true);
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![key_ev(egui::Key::C, Some(egui::Key::C), false, ctrl)],
            true,
        );
        let _ = drain_inputs(&app);
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                egui::Event::Ime(egui::ImeEvent::Preedit("ㅍ".into())),
                key_ev(
                    egui::Key::V,
                    Some(egui::Key::V),
                    false,
                    egui::Modifiers::NONE,
                ),
            ],
            true,
        );
        let preedit_inputs = drain_inputs(&app);
        assert!(
            !preedit_inputs
                .iter()
                .any(|p| matches!(p, BinaryInputPayload::Key { code, down: true, .. } if code == "ControlLeft" || code == "KeyV")),
            "Korean IME preedit on V must never falsely synthesize Ctrl+V: {preedit_inputs:?}"
        );

        // Reversed ordering [Key::V up, Ime::Commit("ㅍ")] right after Ctrl+C
        run_frame(&ctx, &mut app, ctrl, vec![egui::Event::Copy], true);
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![key_ev(egui::Key::C, Some(egui::Key::C), false, ctrl)],
            true,
        );
        let _ = drain_inputs(&app);
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                key_ev(
                    egui::Key::V,
                    Some(egui::Key::V),
                    false,
                    egui::Modifiers::NONE,
                ),
                egui::Event::Ime(egui::ImeEvent::Commit("ㅍ".into())),
            ],
            true,
        );
        let rev_inputs = drain_inputs(&app);
        assert!(rev_inputs
            .iter()
            .any(|p| matches!(p, BinaryInputPayload::Text { text } if text == "ㅍ")));
        assert!(
            !rev_inputs
                .iter()
                .any(|p| matches!(p, BinaryInputPayload::Key { code, down: true, .. } if code == "ControlLeft" || code == "KeyV")),
            "reversed [Key::V up, Ime::Commit] must never synthesize Ctrl+V: {rev_inputs:?}"
        );

        // 4. Suppressed non-ASCII Key::V down + Text("ㅍ") must not emit orphan KeyV up next frame
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                key_ev(
                    egui::Key::V,
                    Some(egui::Key::V),
                    true,
                    egui::Modifiers::NONE,
                ),
                egui::Event::Text("ㅍ".into()),
            ],
            true,
        );
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![key_ev(
                egui::Key::V,
                Some(egui::Key::V),
                false,
                egui::Modifiers::NONE,
            )],
            true,
        );
        let non_ascii_inputs = drain_inputs(&app);
        assert!(non_ascii_inputs
            .iter()
            .any(|p| matches!(p, BinaryInputPayload::Text { text } if text == "ㅍ")));
        assert!(
            !non_ascii_inputs
                .iter()
                .any(|p| matches!(p, BinaryInputPayload::Key { code, .. } if code == "KeyV")),
            "suppressed non-ASCII key must not leak KeyV down or orphan KeyV up: {non_ascii_inputs:?}"
        );
    }

    #[test]
    fn fast_single_frame_ctrl_shift_copy_paste_preserves_shift_modifier() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::Windows);
        let ctrl_shift = egui::Modifiers {
            ctrl: true,
            command: true,
            shift: true,
            ..Default::default()
        };
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        // Ultra-fast single-frame Ctrl+Shift+C (all released before frame end so cur_mods=NONE)
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                egui::Event::Copy,
                key_ev(egui::Key::C, Some(egui::Key::C), false, ctrl_shift),
            ],
            true,
        );
        assert_eq!(
            key_tuples(&drain_inputs(&app)),
            vec![
                ("ControlLeft", true, true, false),
                ("ShiftLeft", true, true, true),
                ("KeyC", true, true, true),
                ("KeyC", false, true, true),
                ("ControlLeft", false, false, true),
                ("ShiftLeft", false, false, false),
            ]
        );
        assert!(
            app.synthesized_clipboard_keys.is_empty(),
            "releasing C must clear all sibling candidate clipboard keys"
        );

        // Ultra-fast single-frame Ctrl+Shift+V (non-empty clipboard) preserves Shift
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                egui::Event::Paste("clip".into()),
                key_ev(egui::Key::V, Some(egui::Key::V), false, ctrl_shift),
            ],
            true,
        );
        assert_eq!(
            key_tuples(&drain_inputs(&app)),
            vec![
                ("ControlLeft", true, true, false),
                ("ShiftLeft", true, true, true),
                ("KeyV", true, true, true),
                ("KeyV", false, true, true),
                ("ControlLeft", false, false, true),
                ("ShiftLeft", false, false, false),
            ]
        );

        // Same-frame Ctrl+Shift+C followed by releasing Shift and tapping Ctrl+V
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![
                egui::Event::Copy,
                key_ev(egui::Key::C, Some(egui::Key::C), false, ctrl_shift),
                egui::Event::Paste("clip".into()),
                key_ev(egui::Key::V, Some(egui::Key::V), false, ctrl),
            ],
            true,
        );
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        assert_eq!(
            key_tuples(&drain_inputs(&app)),
            vec![
                ("ControlLeft", true, true, false),
                ("ShiftLeft", true, true, true),
                ("KeyC", true, true, true),
                ("KeyC", false, true, true),
                ("ShiftLeft", false, true, false),
                ("KeyV", true, true, false),
                ("KeyV", false, true, false),
                ("ControlLeft", false, false, false),
            ]
        );
    }

    #[test]
    fn dismissing_popover_by_canvas_click_never_leaks_or_sticks_mouse_button() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::Windows);
        app.active_popover = Some(StudioPopover::Clipboard);
        // Render one frame so popover_rect is populated
        run_frame(&ctx, &mut app, egui::Modifiers::NONE, vec![], true);
        assert!(app.popover_rect.is_some());
        let _ = drain_inputs(&app);

        // Click on the remote canvas far below the toolbar popover (y = 700, x = 700)
        let canvas_click_pos = egui::pos2(700.0, 700.0);
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                egui::Event::PointerMoved(canvas_click_pos),
                egui::Event::PointerButton {
                    pos: canvas_click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            true,
        );
        assert_eq!(app.active_popover, None, "popover must dismiss on press");
        assert!(app.viewer_focused, "canvas must regain focus on dismiss");
        assert!(
            app.held_remote_buttons.is_empty(),
            "dismiss click must not record remote button as held"
        );

        // Release mouse button on next frame
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerButton {
                pos: canvas_click_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            true,
        );
        let inputs = drain_inputs(&app);
        assert!(
            !inputs
                .iter()
                .any(|p| matches!(p, BinaryInputPayload::MouseButtonWithPos { .. })),
            "dismissing popover via canvas click must leak zero mouse button events: {inputs:?}"
        );
    }

    #[test]
    fn clicking_outside_canvas_surrenders_focus_so_space_and_enter_cannot_hijack_viewer() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::Windows);
        let _ = drain_inputs(&app);

        // Click inside the left navigation sidebar (outside canvas)
        let sidebar_pos = egui::pos2(24.0, 24.0);
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                egui::Event::PointerMoved(sidebar_pos),
                egui::Event::PointerButton {
                    pos: sidebar_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            true,
        );
        assert!(!app.viewer_focused);
        assert_ne!(
            ctx.memory(|m| m.focused()),
            Some(egui::Id::new(REMOTE_CANVAS_ID)),
            "clicking outside canvas must surrender egui focus from canvas_id"
        );

        // Pressing Space or Enter while unfocused must NOT trigger FAKE_PRIMARY_CLICKED refocus
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![
                key_ev(
                    egui::Key::Space,
                    Some(egui::Key::Space),
                    true,
                    egui::Modifiers::NONE,
                ),
                key_ev(
                    egui::Key::Enter,
                    Some(egui::Key::Enter),
                    true,
                    egui::Modifiers::NONE,
                ),
            ],
            true,
        );
        assert!(
            !app.viewer_focused,
            "Space/Enter must not hijack viewer_focused when unfocused"
        );
        assert!(
            drain_inputs(&app).is_empty(),
            "Space/Enter while unfocused must not leak to remote host"
        );
    }

    #[test]
    fn same_frame_ctrl_click_ctrl_scroll_and_tab_switch_preserve_order_and_release_held_keys() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::Windows);
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        let canvas_pos = egui::pos2(700.0, 450.0);

        // Warm hover on canvas
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerMoved(canvas_pos)],
            true,
        );
        let _ = drain_inputs(&app);

        // Same-frame Ctrl + Left Click must enqueue ControlLeft down BEFORE MouseButtonWithPos
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![egui::Event::PointerButton {
                pos: canvas_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: ctrl,
            }],
            true,
        );
        let click_inputs = drain_inputs(&app);
        let ctrl_idx = click_inputs.iter().position(|p| {
            matches!(p, BinaryInputPayload::Key { code, down: true, .. } if code == "ControlLeft")
        });
        let btn_idx = click_inputs.iter().position(|p| {
            matches!(
                p,
                BinaryInputPayload::MouseButtonWithPos {
                    button: link_protocol::MouseBtn::Left,
                    down: true,
                    ..
                }
            )
        });
        assert!(
            matches!((ctrl_idx, btn_idx), (Some(c), Some(b)) if c < b),
            "ControlLeft down must precede MouseButtonWithPos for same-frame Ctrl+Click: {click_inputs:?}"
        );

        // Release mouse + Ctrl, then test same-frame Ctrl + MouseWheel
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerButton {
                pos: canvas_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            true,
        );
        let _ = drain_inputs(&app);

        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![
                egui::Event::PointerMoved(canvas_pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, 2.0),
                    modifiers: ctrl,
                },
            ],
            true,
        );
        let scroll_inputs = drain_inputs(&app);
        let s_ctrl_idx = scroll_inputs.iter().position(|p| {
            matches!(p, BinaryInputPayload::Key { code, down: true, .. } if code == "ControlLeft")
        });
        let scroll_idx = scroll_inputs
            .iter()
            .position(|p| matches!(p, BinaryInputPayload::MouseScroll { .. }));
        assert!(
            matches!((s_ctrl_idx, scroll_idx), (Some(c), Some(s)) if c < s),
            "ControlLeft down must precede MouseScroll for same-frame Ctrl+Scroll: {scroll_inputs:?}"
        );

        // Hold KeyA while Ctrl is held, then switch away to Files tab -> must release KeyA & ControlLeft
        run_frame(
            &ctx,
            &mut app,
            ctrl,
            vec![key_ev(egui::Key::A, Some(egui::Key::A), true, ctrl)],
            true,
        );
        let _ = drain_inputs(&app);

        app.tab = ActiveTab::Files;
        run_frame(&ctx, &mut app, ctrl, vec![], true);
        let tab_release = drain_inputs(&app);
        assert_eq!(
            key_tuples(&tab_release),
            vec![
                ("KeyA", false, false, false),
                ("ControlLeft", false, false, false),
            ],
            "switching away from Connect tab must immediately release held remote inputs"
        );
    }

    #[test]
    fn same_frame_swallowed_paste_consumes_last_command_mod_so_stray_v_up_does_not_double_paste() {
        let (_dir, ctx, mut app, _ctrl_rx) = connected_app_for_test(OsKind::Windows);
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        // Frame 1: Ctrl down, V down swallowed by egui-winit (empty clipboard)
        run_frame(&ctx, &mut app, ctrl, vec![], true);
        // Frame 2: Ctrl released before V in the SAME frame -> recovered via prev_mods
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![key_ev(
                egui::Key::V,
                Some(egui::Key::V),
                false,
                egui::Modifiers::NONE,
            )],
            true,
        );
        assert_eq!(
            key_tuples(&drain_inputs(&app)),
            vec![
                ("ControlLeft", true, true, false),
                ("KeyV", true, true, false),
                ("KeyV", false, true, false),
                ("ControlLeft", false, false, false),
            ]
        );
        // Frame 3: Stray Key::V up (NONE) must NOT synthesize a second Ctrl+V!
        run_frame(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![key_ev(
                egui::Key::V,
                Some(egui::Key::V),
                false,
                egui::Modifiers::NONE,
            )],
            true,
        );
        let stray = drain_inputs(&app);
        assert!(
            !stray
                .iter()
                .any(|p| matches!(p, BinaryInputPayload::Key { code, down: true, .. } if code == "ControlLeft" || code == "KeyV")),
            "stray Key::V up after recovered paste must not trigger a second Ctrl+V: {stray:?}"
        );
    }
}
