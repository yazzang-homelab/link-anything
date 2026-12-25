use std::path::PathBuf;

use egui::{Color32, CornerRadius, FontId, RichText};
use link_protocol::{ArbitrationPolicy, InputRole};

use crate::auth::formatted_code;
use crate::auth::AuthManager;
use crate::client_cli::open_in_browser;

use super::icons::{draw_icon, Icon};
use super::theme::{self, semibold_family, ThemePalette};
use super::widgets::{
    icon_button, otp_code_tiles, pill_badge, primary_cta_button, pulsing_dot, secondary_button,
    section_header, segmented_control, soft_danger_button, soft_success_button, toggle_setting_row,
    ToastKind,
};
use super::{url_network_tag, LinkAnythingApp};

impl LinkAnythingApp {
    pub(super) fn render_host_tab(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(1260.0);
                self.render_host_hero_banner(ui, pal);
                ui.add_space(14.0);

                if let Some(err) = self.host_error.clone() {
                    theme::err_frame(pal).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            draw_icon(ui, Icon::AlertTriangle, 16.0, pal.err_fg);
                            ui.label(RichText::new(err).color(pal.err_fg));
                        });
                    });
                    ui.add_space(12.0);
                }

                // Pending approvals banner (if any)
                self.render_host_pending_approvals(ui, pal);

                // Two-column responsive layout
                let wide = ui.available_width() >= 840.0;
                if wide {
                    ui.columns(2, |cols| {
                        self.render_host_left_column(&mut cols[0], pal);
                        self.render_host_right_column(&mut cols[1], pal);
                    });
                } else {
                    self.render_host_left_column(ui, pal);
                    ui.add_space(14.0);
                    self.render_host_right_column(ui, pal);
                }
                ui.add_space(16.0);
            });
    }

    fn render_host_hero_banner(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let running = self.running_host.is_some();
        let host_name = self
            .store
            .config
            .read()
            .map(|c| c.host_name.clone())
            .unwrap_or_else(|_| "link-anything-host".into());
        let viewer_count = self
            .running_host
            .as_ref()
            .map(|h| h.state.remote.sessions_summary().viewers.len())
            .unwrap_or(0);

        theme::card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                pulsing_dot(
                    ui,
                    if running { pal.ok_fg } else { pal.text_muted },
                    running,
                );
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Host Mission Control")
                                .font(FontId::new(18.0, semibold_family()))
                                .color(pal.text_primary),
                        );
                        if running {
                            pill_badge(ui, "ONLINE", pal.ok_fg, pal.ok_bg);
                            if viewer_count > 0 {
                                pill_badge(
                                    ui,
                                    &format!("{viewer_count}명 접속 중"),
                                    pal.info_fg,
                                    pal.info_bg,
                                );
                            }
                        } else {
                            pill_badge(ui, "STANDBY", pal.text_muted, pal.bg_elevated);
                        }
                    });
                    ui.label(
                        RichText::new(format!(
                            "{host_name} · 바인드 {} · 캡처 {}",
                            self.bind_input, self.backend_input
                        ))
                        .size(12.0)
                        .color(pal.text_secondary),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if running {
                        if soft_danger_button(ui, pal, Some(Icon::Power), "호스트 중지").clicked()
                        {
                            self.stop_host();
                        }
                        if let Some(primary_url) = self
                            .running_host
                            .as_ref()
                            .and_then(|h| h.urls.first())
                            .cloned()
                        {
                            if secondary_button(ui, pal, Some(Icon::ExternalLink), "웹 열기")
                                .clicked()
                            {
                                open_in_browser(&primary_url);
                            }
                        }
                    } else if primary_cta_button(ui, pal, Some(Icon::Power), "호스트 시작")
                        .clicked()
                    {
                        self.start_host();
                    }
                });
            });
        });
    }

    fn render_host_pending_approvals(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let pending = match &self.running_host {
            Some(h) => h.state.auth.pending_approvals(),
            None => return,
        };
        if pending.is_empty() {
            return;
        }

        theme::warn_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                draw_icon(ui, Icon::Shield, 18.0, pal.warn_fg);
                ui.label(
                    RichText::new(format!("수동 승인 대기 ({}건)", pending.len()))
                        .font(FontId::new(14.0, semibold_family()))
                        .color(pal.warn_fg),
                );
            });
            ui.add_space(6.0);
            for req in pending {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} ({})", req.device_name, req.device_id))
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if soft_danger_button(ui, pal, Some(Icon::X), "거절").clicked() {
                            if let Some(h) = &self.running_host {
                                let _ = h.state.auth.decide_approval(&req.request_id, false);
                                self.push_toast(ToastKind::Info, "접속 요청을 거절했습니다.");
                            }
                        }
                        if soft_success_button(ui, pal, Some(Icon::Check), "승인").clicked() {
                            if let Some(h) = &self.running_host {
                                let _ = h.state.auth.decide_approval(&req.request_id, true);
                                self.push_toast(ToastKind::Success, "기기 접속을 승인했습니다.");
                            }
                        }
                    });
                });
            }
        });
        ui.add_space(12.0);
    }

    fn render_host_left_column(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        // 1. Pairing & QR Card
        theme::card_frame(pal).show(ui, |ui| {
            section_header(
                ui,
                pal,
                Icon::QrCode,
                "페어링 및 원격 접속",
                Some("일회용 코드 & QR"),
            );
            ui.add_space(10.0);

            if let Some(host_snapshot) = self
                .running_host
                .as_ref()
                .map(|h| (h.state.auth.clone(), h.urls.clone()))
            {
                let (auth, urls) = host_snapshot;
                let code = auth.current_code();
                let fmt_code = formatted_code(&code);

                ui.horizontal(|ui| {
                    otp_code_tiles(ui, pal, &fmt_code);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(ui, pal, Icon::Refresh, 16.0, "페어링 코드 새로고침", false)
                            .clicked()
                        {
                            auth.rotate_code();
                            self.push_toast(ToastKind::Info, "새 페어링 코드를 발급했습니다.");
                        }
                        if icon_button(ui, pal, Icon::Copy, 16.0, "코드 복사", false).clicked() {
                            ui.ctx().copy_text(code.clone());
                            self.push_toast(ToastKind::Success, "페어링 코드를 복사했습니다.");
                        }
                    });
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                // Network URL tabs
                let mut picked_url: Option<String> = None;
                ui.horizontal_wrapped(|ui| {
                    for u in &urls {
                        let tag = url_network_tag(u);
                        let active = self.qr_url == *u;
                        let btn = egui::Button::new(
                            RichText::new(tag)
                                .size(11.5)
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
                        .corner_radius(CornerRadius::same(6));
                        if ui.add(btn).clicked() {
                            picked_url = Some(u.clone());
                        }
                    }
                });
                let shown_url = picked_url.unwrap_or_else(|| self.qr_url.clone());
                if !shown_url.is_empty() {
                    self.refresh_qr(&shown_url, &code);
                }

                ui.add_space(8.0);
                if !self.qr_url.is_empty() {
                    theme::input_well_frame(pal).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&self.qr_url)
                                    .monospace()
                                    .size(12.0)
                                    .color(pal.accent_cyan),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if icon_button(ui, pal, Icon::Copy, 14.0, "URL 복사", false)
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(self.qr_url.clone());
                                        self.push_toast(
                                            ToastKind::Success,
                                            "접속 URL을 복사했습니다.",
                                        );
                                    }
                                },
                            );
                        });
                    });
                }

                if let Some(tex) = &self.qr_texture {
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        egui::Frame::new()
                            .fill(Color32::WHITE)
                            .corner_radius(10)
                            .inner_margin(egui::Margin::same(8))
                            .show(ui, |ui| {
                                ui.image((tex.id(), egui::vec2(148.0, 148.0)));
                            });
                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("모바일 · 태블릿 빠른 연결")
                                    .font(FontId::new(13.5, semibold_family()))
                                    .color(pal.text_primary),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(
                                    "같은 LAN 또는 Tailscale 네트워크에서 휴대폰으로 QR을 스캔하면 코드를 입력하지 않아도 바로 연결됩니다.",
                                )
                                .size(12.0)
                                .color(pal.text_secondary),
                            );
                        });
                    });
                }
            } else {
                ui.label(
                    RichText::new("호스트를 시작하면 페어링 코드, 접속 URL, QR 코드가 표시됩니다.")
                        .color(pal.text_muted),
                );
            }
        });

        ui.add_space(14.0);

        // 2. Multi-Controller Hub
        theme::card_frame(pal).show(ui, |ui| {
            section_header(
                ui,
                pal,
                Icon::Users,
                "멀티 컨트롤러 허브",
                Some("다중 접속 중재"),
            );
            ui.add_space(10.0);

            let mut policy = self
                .store
                .config
                .read()
                .map(|c| c.arbitration_policy)
                .unwrap_or_default();
            let mut choices = vec![
                (ArbitrationPolicy::Shared, "공유 (Shared)"),
                (ArbitrationPolicy::SingleLock, "단일 잠금"),
            ];
            if crate::host_priority::is_supported() {
                choices.insert(1, (ArbitrationPolicy::HostPriority, "호스트 우선"));
            }
            if segmented_control(ui, pal, "host_arb_policy", &mut policy, &choices) {
                if let Ok(mut cfg) = self.store.config.write() {
                    cfg.arbitration_policy = policy;
                }
                let _ = self.store.save_config();
                if let Some(h) = &self.running_host {
                    h.state.remote.set_policy(policy);
                }
                self.push_toast(ToastKind::Info, "입력 중재 정책을 변경했습니다.");
            }

            ui.add_space(10.0);
            let summary = self
                .running_host
                .as_ref()
                .map(|h| h.state.remote.sessions_summary());
            let viewers = summary
                .as_ref()
                .map(|s| s.viewers.clone())
                .unwrap_or_default();
            let lock_holder = summary.and_then(|s| s.lock_holder_session_id);

            if viewers.is_empty() {
                ui.label(RichText::new("현재 연결된 원격 뷰어가 없습니다.").color(pal.text_muted));
            } else {
                for v in viewers {
                    let has_lock = lock_holder.as_deref() == Some(v.session_id.as_str());
                    theme::elevated_frame(pal).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            draw_icon(ui, Icon::Monitor, 16.0, pal.accent_cyan);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(
                                    RichText::new(&v.device_name)
                                        .font(FontId::new(13.0, semibold_family()))
                                        .color(pal.text_primary),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{:?} · {:?}{}",
                                        v.transport,
                                        v.role,
                                        if has_lock { " · LOCK" } else { "" }
                                    ))
                                    .size(11.0)
                                    .color(pal.text_muted),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let is_ctrl = v.role == InputRole::Controller;
                                    let next_role = if is_ctrl {
                                        InputRole::ViewOnly
                                    } else {
                                        InputRole::Controller
                                    };
                                    let lbl = if is_ctrl {
                                        "보기 전용"
                                    } else {
                                        "제어 허용"
                                    };
                                    if secondary_button(ui, pal, None, lbl).clicked() {
                                        if let Some(h) = &self.running_host {
                                            let _ = h.state.remote.set_viewer_role(
                                                &v.session_id,
                                                next_role,
                                                None,
                                            );
                                        }
                                    }
                                },
                            );
                        });
                    });
                    ui.add_space(6.0);
                }
            }
        });
    }

    fn render_host_right_column(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        // 1. Permissions Card
        theme::card_frame(pal).show(ui, |ui| {
            section_header(ui, pal, Icon::Shield, "권한 및 보안", None);
            ui.add_space(10.0);

            let mut changed = false;
            changed |= toggle_setting_row(
                ui,
                pal,
                Icon::Monitor,
                "원격 화면 제어",
                "마우스 · 키보드 입력 및 화면 스트리밍 허용",
                &mut self.permissions.allow_remote,
            )
            .changed();
            ui.add_space(6.0);
            changed |= toggle_setting_row(
                ui,
                pal,
                Icon::Folder,
                "파일 탐색 · 다운로드",
                "공유 폴더 내 파일 목록 조회 및 다운로드 허용",
                &mut self.permissions.allow_files,
            )
            .changed();
            ui.add_space(6.0);
            changed |= toggle_setting_row(
                ui,
                pal,
                Icon::Upload,
                "파일 업로드 · 수정 · 삭제",
                "원격 클라이언트의 파일 쓰기 작업 허용",
                &mut self.permissions.allow_file_write,
            )
            .changed();
            ui.add_space(6.0);
            changed |= toggle_setting_row(
                ui,
                pal,
                Icon::Clipboard,
                "클립보드 동기화",
                "호스트와 뷰어 간 텍스트 클립보드 양방향 전송",
                &mut self.permissions.allow_clipboard,
            )
            .changed();
            ui.add_space(6.0);
            changed |= toggle_setting_row(
                ui,
                pal,
                Icon::Sparkles,
                "자동 승인 (Auto-Approve)",
                "페어링 코드 일치 시 수동 승인 없이 즉시 연결",
                &mut self.auto_approve_input,
            )
            .changed();

            if changed {
                self.save_host_settings();
            }

            ui.add_space(6.0);
            let start_at_login = toggle_setting_row(
                ui,
                pal,
                Icon::Power,
                "로그인할 때 자동으로 시작",
                "이 컴퓨터에 로그인하면 최소화된 창으로 열려 바로 접속을 받음",
                &mut self.starts_at_login,
            );
            if start_at_login.changed() {
                self.save_start_at_login();
            }
        });

        ui.add_space(14.0);

        // 2. Network & Capture Settings
        theme::card_frame(pal).show(ui, |ui| {
            section_header(ui, pal, Icon::Sliders, "네트워크 · 캡처 설정", None);
            ui.add_space(10.0);

            egui::Grid::new("host_net_grid")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("바인드 주소").color(pal.text_secondary));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.bind_input)
                            .desired_width(f32::INFINITY),
                    );
                    ui.end_row();

                    ui.label(RichText::new("캡처 백엔드").color(pal.text_secondary));
                    egui::ComboBox::from_id_salt("host_backend_combo")
                        .selected_text(&self.backend_input)
                        .show_ui(ui, |ui| {
                            for b in ["auto", "dxgi", "x11", "wayland", "headless"] {
                                ui.selectable_value(&mut self.backend_input, b.to_string(), b);
                            }
                        });
                    ui.end_row();

                    ui.label(RichText::new("릴레이 URL (시험용)").color(pal.text_secondary));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.relay_input)
                            .hint_text("비워 두세요. 릴레이로 화면 보기는 아직 되지 않습니다")
                            .desired_width(f32::INFINITY),
                    );
                    ui.end_row();
                });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.tls_input, "TLS (HTTPS/WSS) 사용");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_cta_button(ui, pal, Some(Icon::Check), "설정 저장").clicked() {
                        self.save_host_settings();
                    }
                });
            });
        });

        ui.add_space(14.0);

        // 3. Shared Folders & Trusted Devices
        theme::card_frame(pal).show(ui, |ui| {
            section_header(ui, pal, Icon::Folder, "공유 폴더", None);
            ui.add_space(8.0);

            let roots = self.store.shared_roots();
            let mut remove_idx: Option<usize> = None;
            for (i, root) in roots.iter().enumerate() {
                ui.horizontal(|ui| {
                    draw_icon(ui, Icon::Folder, 15.0, pal.accent_cyan);
                    ui.label(
                        RichText::new(root.display().to_string())
                            .monospace()
                            .size(12.0)
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(ui, pal, Icon::Trash, 14.0, "공유 폴더 제거", false)
                            .clicked()
                        {
                            remove_idx = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = remove_idx {
                if let Ok(mut cfg) = self.store.config.write() {
                    if i < cfg.shared_roots.len() {
                        cfg.shared_roots.remove(i);
                    }
                }
                let _ = self.store.save_config();
                self.push_toast(ToastKind::Info, "공유 폴더를 제거했습니다.");
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_share_path)
                        .hint_text("추가할 폴더 경로…")
                        .desired_width(ui.available_width() - 88.0),
                );
                if secondary_button(ui, pal, Some(Icon::Plus), "추가").clicked() {
                    let trimmed = self.new_share_path.trim();
                    if !trimmed.is_empty() {
                        let pb = PathBuf::from(trimmed);
                        if let Ok(mut cfg) = self.store.config.write() {
                            if !cfg.shared_roots.contains(&pb) {
                                cfg.shared_roots.push(pb);
                            }
                        }
                        let _ = self.store.save_config();
                        self.new_share_path.clear();
                        self.push_toast(ToastKind::Success, "공유 폴더를 추가했습니다.");
                    }
                }
            });

            ui.add_space(12.0);
            ui.separator();
            ui.add_space(10.0);

            section_header(ui, pal, Icon::Key, "신뢰된 기기", None);
            ui.add_space(8.0);
            let trusted = self
                .store
                .trusted_devices
                .read()
                .map(|g| g.clone())
                .unwrap_or_default();
            if trusted.is_empty() {
                ui.label(RichText::new("등록된 신뢰 기기가 없습니다.").color(pal.text_muted));
            } else {
                let mut revoke_id: Option<String> = None;
                for dev in trusted {
                    ui.horizontal(|ui| {
                        draw_icon(ui, Icon::Shield, 15.0, pal.ok_fg);
                        ui.label(
                            RichText::new(format!("{} ({})", dev.name, dev.device_id))
                                .size(12.5)
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button(ui, pal, Icon::Trash, 14.0, "신뢰 해제", false).clicked()
                            {
                                revoke_id = Some(dev.device_id.clone());
                            }
                        });
                    });
                }
                if let Some(id) = revoke_id {
                    match &self.running_host {
                        Some(h) => h.state.revoke_device(&id),
                        None => AuthManager::new(self.store.clone()).revoke_device(&id),
                    };
                    self.push_toast(ToastKind::Info, "신뢰 기기를 해제했습니다.");
                }
            }
        });
    }
}
