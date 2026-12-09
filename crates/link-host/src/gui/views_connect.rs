use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align2, Color32, CornerRadius, FontId, Id, Order, Pos2, RichText, Stroke};
use link_protocol::{
    ArbitrationPolicy, ControlMessage, InputRole, MouseBtn, QualityPreset, StreamStats,
    TransportMode,
};

use super::gl_video::YuvColorSpace;
use super::hud::{format_telemetry_pill, render_diagnostics_details, transport_label};
use super::icons::{draw_icon, os_icon, Icon};
use super::peers::PeerSource;
use super::theme::{self, semibold_family, ThemePalette};
use super::viewer::{
    modifiers_from_egui, resolve_default_display_id, resolve_egui_key_code, ViewerPhase,
};
use super::widgets::{
    icon_button, monitor_topology_map, pill_badge, primary_cta_button, pulsing_dot,
    secondary_button, section_header, segmented_control, soft_danger_button, sparkline_chart,
    ToastKind,
};
use super::{
    compute_viewport_rect, normalize_pos_in_rect, scale_scroll_delta, send_key_combo,
    sync_modifier_diff_tx, LinkAnythingApp, PeerFilterMode, StudioPopover, ViewScaleMode,
};

impl LinkAnythingApp {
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

                if let Some(ViewerPhase::Error(err)) = phase {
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
                                },
                            );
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
                                        s.send_control(ControlMessage::ToggleIme);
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
                                        s.send_control(ControlMessage::ClipboardSet {
                                            text: self.clipboard_draft.clone(),
                                        });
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
                                        s.send_control(ControlMessage::ClipboardGet);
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
        let (outer_rect, response) = ui.allocate_exact_size(avail, egui::Sense::click_and_drag());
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
                "원격 화면 프레임 수신 중…",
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

        let hud_visible = self.hud.visible;
        let hud_rect = self.hud.hud_rect;
        let popover_rect = self.popover_rect;
        let palette_open = self.command_palette.open;
        let pointer_over_foreground = |pos: Pos2| -> bool {
            let over_hud = hud_visible
                && hud_rect
                    .map(|r| r.expand(6.0).contains(pos))
                    .unwrap_or(false);
            let over_pop = popover_rect
                .map(|r| r.expand(4.0).contains(pos))
                .unwrap_or(false);
            palette_open || over_pop || over_hud || ui.ctx().memory(|m| m.any_popup_open())
        };

        // Click on canvas dismisses open studio popover without leaking click to remote host
        if response.clicked() && self.active_popover.is_some() {
            if let Some(pos) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                let in_pop = popover_rect.map(|r| r.contains(pos)).unwrap_or(false);
                if !in_pop {
                    self.active_popover = None;
                    return;
                }
            }
        }

        if (response.clicked() || response.drag_started())
            && !ui.ctx().memory(|m| m.any_popup_open())
            && !palette_open
        {
            self.viewer_focused = true;
        }

        let window_focused = ui.ctx().input(|i| i.focused);
        if !window_focused || !self.viewer_focused || !self.capture_keyboard || palette_open {
            self.release_all_held_remote_inputs();
        }

        let events = std::mem::take(&mut self.frame_events);
        let cur_mods = ui.ctx().input(|i| i.modifiers);
        let raw_hover = ui.ctx().input(|i| i.pointer.hover_pos());
        let visible_img_rect = img_rect.intersect(outer_rect);
        let hovered = raw_hover.filter(|p| {
            visible_img_rect.contains(*p)
                && !pointer_over_foreground(*p)
                && (response.hovered() || response.dragged())
        });

        let Some(sess_ref) = self.session.as_ref() else {
            return;
        };
        let ctrl_tx = sess_ref.control_tx.clone();
        let input_queue = Arc::clone(&sess_ref.input_queue);

        if let Some(pos) = hovered {
            if self.last_mouse_sent.elapsed() >= Duration::from_millis(8) {
                let (nx, ny) = normalize_pos_in_rect(pos, img_rect);
                input_queue.push_move(nx, ny, self.selected_display.clone());
                self.last_mouse_sent = Instant::now();
            }
        }

        let wants_kb = ui.ctx().wants_keyboard_input() || palette_open;
        let suppress_mods = self.hotkey_tracker.should_suppress_modifiers(cur_mods);
        let kb_active = self.capture_keyboard && self.viewer_focused && !wants_kb;
        let has_non_ascii_text = kb_active
            && events
                .iter()
                .any(|ev| matches!(ev, egui::Event::Text(t) if !t.is_empty() && !t.is_ascii()));
        let dispatched_key_down = kb_active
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
            });
        let has_ctrl_alt_cmd = cur_mods.ctrl || cur_mods.alt || cur_mods.mac_cmd;

        for ev in events {
            match ev {
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => {
                    let mapped = match button {
                        egui::PointerButton::Primary => Some(MouseBtn::Left),
                        egui::PointerButton::Secondary => Some(MouseBtn::Right),
                        egui::PointerButton::Middle => Some(MouseBtn::Middle),
                        _ => None,
                    };
                    let blocked = pointer_over_foreground(pos);
                    if visible_img_rect.contains(pos) && !blocked {
                        let (nx, ny) = normalize_pos_in_rect(pos, img_rect);
                        if let Some(btn) = mapped {
                            if pressed {
                                if !self.held_remote_buttons.contains(&btn) {
                                    self.held_remote_buttons.push(btn);
                                }
                            } else {
                                self.held_remote_buttons.retain(|b| *b != btn);
                            }
                            if let Some(s) = self.session.as_ref() {
                                s.send_mouse_button_at(
                                    btn,
                                    pressed,
                                    Some((nx, ny)),
                                    self.selected_display.clone(),
                                );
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
                        self.release_all_held_remote_inputs();
                    }
                }
                egui::Event::MouseWheel { unit, delta, .. } => {
                    if hovered.is_some() {
                        let (dx, dy) = scale_scroll_delta(unit, delta);
                        input_queue.push_scroll(dx, dy);
                    }
                }
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed,
                    modifiers,
                    ..
                } => {
                    if kb_active {
                        if pressed
                            && has_non_ascii_text
                            && !modifiers.ctrl
                            && !modifiers.alt
                            && !modifiers.mac_cmd
                        {
                            continue;
                        }
                        if !suppress_mods {
                            sync_modifier_diff_tx(&ctrl_tx, &mut self.prev_modifiers, modifiers);
                        }
                        if let Some(code) = resolve_egui_key_code(key, physical_key) {
                            let key_name = format!("{key:?}");
                            if pressed {
                                self.held_remote_keys.insert(key, (code, key_name.clone()));
                            } else {
                                self.held_remote_keys.remove(&key);
                            }
                            if let Some(s) = self.session.as_ref() {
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
                        && should_forward_text_event(
                            &text,
                            false,
                            dispatched_key_down,
                            has_ctrl_alt_cmd,
                        ) =>
                {
                    if let Some(s) = self.session.as_ref() {
                        s.send_text(text);
                    }
                }
                egui::Event::Paste(text)
                    if kb_active
                        && should_forward_text_event(
                            &text,
                            true,
                            dispatched_key_down,
                            has_ctrl_alt_cmd,
                        ) =>
                {
                    if let Some(s) = self.session.as_ref() {
                        s.send_text(text);
                    }
                }
                egui::Event::Ime(egui::ImeEvent::Commit(text)) if kb_active && !text.is_empty() => {
                    if let Some(s) = self.session.as_ref() {
                        s.send_text(text);
                    }
                }
                egui::Event::Copy if kb_active => {
                    if let Some(s) = self.session.as_ref() {
                        let mod_code = if cfg!(target_os = "macos") {
                            "MetaLeft"
                        } else {
                            "ControlLeft"
                        };
                        send_key_combo(s, &[mod_code, "KeyC"]);
                    }
                }
                egui::Event::Cut if kb_active => {
                    if let Some(s) = self.session.as_ref() {
                        let mod_code = if cfg!(target_os = "macos") {
                            "MetaLeft"
                        } else {
                            "ControlLeft"
                        };
                        send_key_combo(s, &[mod_code, "KeyX"]);
                    }
                }
                _ => {}
            }
        }

        if self.capture_keyboard && self.viewer_focused && !wants_kb && !suppress_mods {
            sync_modifier_diff_tx(&ctrl_tx, &mut self.prev_modifiers, cur_mods);
        }
    }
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
    use super::should_forward_text_event;
    use crate::gui::viewer::resolve_egui_key_code;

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
}
