//! The page for letting other devices use this computer.

use std::path::PathBuf;

use egui::{Color32, CornerRadius, FontId, RichText};
use link_protocol::{ArbitrationPolicy, InputRole};

use crate::auth::{formatted_code, AuthManager};
use crate::client_cli::open_in_browser;
use crate::config::default_home_dir;

use super::i18n::{key, t, tf};
use super::icons::{draw_icon, os_icon, Icon};
use super::theme::{self, semibold_family, ThemePalette};
use super::widgets::{
    code_tiles, icon_button, page, pill_badge, primary_cta_button, pulsing_dot, row_from_right,
    secondary_button, section_header, segmented_control, soft_danger_button, soft_success_button,
    text_field, toggle_setting_row, two_lines, ToastKind,
};
use super::{network_of, time_since, ActiveTab, LinkAnythingApp, Network};

/// How the screen can be captured here.
#[cfg(target_os = "linux")]
const CAPTURE_CHOICES: &[&str] = &["auto", "wayland", "x11"];
#[cfg(not(target_os = "linux"))]
const CAPTURE_CHOICES: &[&str] = &["auto"];

impl LinkAnythingApp {
    pub(super) fn render_host_tab(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        page(ui, "host_page", 1260.0, |ui| {
            self.render_host_header(ui, pal);
            ui.add_space(14.0);

            if let Some(err) = self.host_error.clone() {
                theme::err_frame(pal).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        draw_icon(ui, Icon::AlertTriangle, 16.0, pal.err_fg);
                        ui.label(RichText::new(err).color(pal.err_fg));
                    });
                });
                ui.add_space(12.0);
            }

            self.render_pending_approvals(ui, pal);
            self.render_what_does_not_work(ui, pal);

            if ui.available_width() >= 840.0 {
                ui.columns(2, |cols| {
                    self.render_connections(&mut cols[0], pal);
                    self.render_host_settings(&mut cols[1], pal);
                });
            } else {
                self.render_connections(ui, pal);
                ui.add_space(14.0);
                self.render_host_settings(ui, pal);
            }
        });
    }

    fn render_host_header(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let running = self.running_host.is_some();
        let viewers = self
            .running_host
            .as_ref()
            .map_or(0, |h| h.state.remote.sessions_summary().viewers.len());
        let local_url = self
            .running_host
            .as_ref()
            .and_then(|h| h.urls.last().cloned());
        let name = self.saved_connection().name;

        theme::card_frame(pal).show(ui, |ui| {
            row_from_right(ui, 44.0, |ui| {
                if running {
                    if soft_danger_button(ui, pal, Some(Icon::Power), t("공유 중지")).clicked() {
                        self.stop_host();
                    }
                    if let Some(url) = local_url {
                        let open = t("브라우저로 열기");
                        if secondary_button(ui, pal, Some(Icon::ExternalLink), open).clicked() {
                            open_in_browser(&url);
                        }
                    }
                } else if primary_cta_button(ui, pal, Some(Icon::Power), t("공유 시작")).clicked()
                {
                    self.start_host();
                }

                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let color = if running { pal.ok_fg } else { pal.text_muted };
                    pulsing_dot(ui, color, running);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(name)
                                    .font(FontId::new(18.0, semibold_family()))
                                    .color(pal.text_primary),
                            );
                            if running {
                                pill_badge(ui, t("접속 받는 중"), pal.ok_fg, pal.ok_bg);
                            } else {
                                pill_badge(ui, t("꺼짐"), pal.text_muted, pal.bg_elevated);
                            }
                            if viewers > 0 {
                                let text = tf!("{count}대 접속", count = viewers);
                                pill_badge(ui, &text, pal.info_fg, pal.info_bg);
                            }
                        });
                        let about = if running {
                            t("새 기기는 아래 코드나 QR로 연결합니다. 등록된 기기는 코드 없이 접속합니다.")
                        } else {
                            t("공유를 시작하면 휴대폰이나 다른 PC에서 이 PC의 화면을 보고 조작할 수 있습니다.")
                        };
                        ui.label(RichText::new(about).size(12.0).color(pal.text_secondary));
                    });
                });
            });
        });
    }

    /// Without the screen or the input, a connection is not of much use.
    fn render_what_does_not_work(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let Some(report) = &self.doctor else { return };
        let problem = if report.failed(link_capture::SCREEN) {
            t("지금은 다른 기기에서 이 PC의 화면을 볼 수 없습니다.")
        } else if report.failed(link_capture::MOUSE_AND_KEYBOARD) {
            t("지금은 다른 기기에서 이 PC의 마우스와 키보드를 쓸 수 없습니다.")
        } else {
            return;
        };
        theme::warn_frame(pal).show(ui, |ui| {
            row_from_right(ui, 32.0, |ui| {
                if secondary_button(ui, pal, None, t("해결 방법 보기")).clicked() {
                    self.tab = ActiveTab::Doctor;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    draw_icon(ui, Icon::AlertTriangle, 16.0, pal.warn_fg);
                    let problem = RichText::new(problem).color(pal.warn_fg);
                    ui.add(egui::Label::new(problem).wrap());
                });
            });
        });
        ui.add_space(12.0);
    }

    fn render_pending_approvals(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let pending = match &self.running_host {
            Some(h) => h.state.auth.pending_approvals(),
            None => return,
        };
        if pending.is_empty() {
            return;
        }

        let mut decision = None;
        theme::warn_frame(pal).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                draw_icon(ui, Icon::Shield, 18.0, pal.warn_fg);
                ui.label(
                    RichText::new(t("이 기기의 접속을 허용할까요?"))
                        .font(FontId::new(14.0, semibold_family()))
                        .color(pal.warn_fg),
                );
            });
            ui.add_space(6.0);
            for req in &pending {
                row_from_right(ui, 38.0, |ui| {
                    if soft_danger_button(ui, pal, Some(Icon::X), t("거절")).clicked() {
                        decision = Some((req.request_id.clone(), false));
                    }
                    if soft_success_button(ui, pal, Some(Icon::Check), t("승인")).clicked() {
                        decision = Some((req.request_id.clone(), true));
                    }
                    let icon = os_icon(&format!("{:?}", req.os));
                    two_lines(ui, pal, icon, &req.device_name, &req.remote_addr);
                });
            }
        });
        ui.add_space(12.0);

        if let (Some((id, allowed)), Some(h)) = (decision, &self.running_host) {
            match h.state.auth.decide_approval(&id, allowed) {
                Ok(()) if allowed => self.push_toast(ToastKind::Success, t("접속을 승인했습니다.")),
                Ok(()) => self.push_toast(ToastKind::Info, t("접속을 거절했습니다.")),
                Err((_, why)) => self.push_toast(ToastKind::Error, why),
            }
        }
    }

    fn render_connections(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        self.render_pairing(ui, pal);
        ui.add_space(14.0);
        self.render_viewers(ui, pal);
        ui.add_space(14.0);
        self.render_paired_devices(ui, pal);
    }

    fn render_pairing(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        theme::card_frame(pal).show(ui, |ui| {
            section_header(
                ui,
                pal,
                Icon::QrCode,
                t("새 기기 연결"),
                Some(t("코드는 한 번만 쓸 수 있습니다")),
            );
            ui.add_space(10.0);

            let Some((auth, urls)) = self
                .running_host
                .as_ref()
                .map(|h| (h.state.auth.clone(), h.urls.clone()))
            else {
                ui.label(
                    RichText::new(t("공유를 시작하면 여기에 연결 코드와 QR 코드가 나옵니다."))
                        .color(pal.text_muted),
                );
                ui.add_space(6.0);
                if primary_cta_button(ui, pal, Some(Icon::Power), t("공유 시작")).clicked() {
                    self.start_host();
                }
                return;
            };

            let code = auth.current_code();
            row_from_right(ui, 42.0, |ui| {
                let new_code = t("새 코드 만들기");
                if icon_button(ui, pal, Icon::Refresh, 16.0, new_code, false).clicked() {
                    auth.rotate_code();
                    self.push_toast(ToastKind::Info, t("새 코드를 만들었습니다."));
                }
                if icon_button(ui, pal, Icon::Copy, 16.0, t("코드 복사"), false).clicked() {
                    ui.ctx().copy_text(formatted_code(&code));
                    self.push_toast(ToastKind::Success, t("코드를 복사했습니다."));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    code_tiles(ui, pal, &code);
                });
            });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);

            // One address, also as a QR code. The others are a click away.
            let mut url = self.qr_url.clone();
            if !urls.contains(&url) {
                url = urls[0].clone();
            }
            ui.horizontal_wrapped(|ui| {
                for u in &urls {
                    let (fg, bg) = if *u == url {
                        (Color32::WHITE, pal.accent_indigo)
                    } else {
                        (pal.text_secondary, pal.bg_elevated)
                    };
                    let label = RichText::new(address_label(u, &urls)).size(11.5).strong();
                    let button = egui::Button::new(label.color(fg))
                        .fill(bg)
                        .corner_radius(CornerRadius::same(6));
                    if ui.add(button).clicked() {
                        url = u.clone();
                    }
                }
            });
            self.refresh_qr(&url, &code);

            ui.add_space(8.0);
            theme::input_well_frame(pal).show(ui, |ui| {
                row_from_right(ui, 26.0, |ui| {
                    if icon_button(ui, pal, Icon::Copy, 14.0, t("주소 복사"), false).clicked() {
                        ui.ctx().copy_text(url.clone());
                        self.push_toast(ToastKind::Success, t("주소를 복사했습니다."));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let text = RichText::new(&url).monospace().size(12.0);
                        ui.label(text.color(pal.accent_cyan));
                    });
                });
            });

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
                            RichText::new(t("휴대폰 카메라로 QR 코드를 찍으세요"))
                                .font(FontId::new(13.5, semibold_family()))
                                .color(pal.text_primary),
                        );
                        ui.add_space(4.0);
                        for line in [who_can_open(&url), t("코드를 입력하지 않아도 연결됩니다.")]
                        {
                            ui.label(RichText::new(line).size(12.0).color(pal.text_secondary));
                        }
                    });
                });
            }
        });
    }

    fn render_viewers(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        theme::card_frame(pal).show(ui, |ui| {
            section_header(ui, pal, Icon::Users, t("접속한 기기"), None);
            ui.add_space(8.0);

            let summary = self
                .running_host
                .as_ref()
                .map(|h| h.state.remote.sessions_summary());
            let viewers = summary.map(|s| s.viewers).unwrap_or_default();
            if viewers.is_empty() {
                ui.label(RichText::new(t("지금 접속한 기기가 없습니다.")).color(pal.text_muted));
            }
            let mut new_role = None;
            let mut ended = None;
            for v in &viewers {
                theme::elevated_frame(pal).show(ui, |ui| {
                    row_from_right(ui, 34.0, |ui| {
                        let end = t("연결 끝내기");
                        if icon_button(ui, pal, Icon::X, 14.0, end, false).clicked() {
                            ended = Some(v.session_id.clone());
                        }
                        let (label, role) = match v.role {
                            InputRole::Controller => (t("보기만 허용"), InputRole::ViewOnly),
                            InputRole::ViewOnly => (t("조작 허용"), InputRole::Controller),
                        };
                        if secondary_button(ui, pal, None, label).clicked() {
                            new_role = Some((v.session_id.clone(), role));
                        }
                        let state = match v.role {
                            InputRole::ViewOnly => t("보기 전용"),
                            InputRole::Controller if v.has_input_lock => t("이 기기가 조작 중"),
                            InputRole::Controller => t("조작 가능"),
                        };
                        let since = tf!("{time} 접속", time = time_since(v.connected_at));
                        let icon = os_icon(&format!("{:?}", v.os));
                        two_lines(ui, pal, icon, &v.device_name, &format!("{state} · {since}"));
                    });
                });
            }
            if let Some(h) = &self.running_host {
                if let Some((id, role)) = new_role {
                    let _ = h.state.remote.set_viewer_role(&id, role, None);
                }
                if let Some(id) = ended {
                    h.state.remote.kick_viewer(&id);
                }
            }

            ui.add_space(6.0);
            ui.label(
                RichText::new(t("여러 기기가 함께 연결됐을 때"))
                    .size(12.0)
                    .color(pal.text_secondary),
            );
            let mut policy = self
                .store
                .config
                .read()
                .map(|c| c.arbitration_policy)
                .unwrap_or_default();
            let mut choices = vec![
                (ArbitrationPolicy::Shared, t("모두 함께 조작")),
                (ArbitrationPolicy::SingleLock, t("한 번에 한 기기만")),
            ];
            if crate::host_priority::is_supported() {
                choices.push((ArbitrationPolicy::HostPriority, t("PC 앞 사용자 우선")));
            }
            if segmented_control(ui, pal, "host_arb_policy", &mut policy, &choices) {
                if let Ok(mut cfg) = self.store.config.write() {
                    cfg.arbitration_policy = policy;
                }
                if let Some(h) = &self.running_host {
                    h.state.remote.set_policy(policy);
                }
                self.save_and_report();
            }
        });
    }

    fn render_paired_devices(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        theme::card_frame(pal).show(ui, |ui| {
            section_header(
                ui,
                pal,
                Icon::Key,
                t("등록된 기기"),
                Some(t("코드 없이 접속합니다")),
            );
            ui.add_space(8.0);
            let trusted = self
                .store
                .trusted_devices
                .read()
                .map(|g| g.clone())
                .unwrap_or_default();
            if trusted.is_empty() {
                ui.label(RichText::new(t("등록된 기기가 없습니다.")).color(pal.text_muted));
            }
            let mut removed = None;
            for dev in &trusted {
                row_from_right(ui, 38.0, |ui| {
                    if icon_button(ui, pal, Icon::Trash, 14.0, t("등록 해제"), false).clicked()
                    {
                        removed = Some(dev.device_id.clone());
                    }
                    let mut about = tf!("마지막 접속 {time}", time = time_since(dev.last_seen));
                    if dev.view_only {
                        about = format!("{} · {about}", t("보기 전용"));
                    }
                    let icon = os_icon(&format!("{:?}", dev.os));
                    two_lines(ui, pal, icon, &dev.name, &about);
                });
            }
            if let Some(id) = removed {
                match &self.running_host {
                    Some(h) => h.state.revoke_device(&id),
                    None => AuthManager::new(self.store.clone()).revoke_device(&id),
                };
                self.push_toast(
                    ToastKind::Info,
                    t("등록을 해제했습니다. 다시 연결하려면 새 코드가 필요합니다."),
                );
            }
        });
    }

    fn render_host_settings(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        self.render_permissions(ui, pal);
        ui.add_space(14.0);
        self.render_shared_folders(ui, pal);
        ui.add_space(14.0);
        self.render_connection_settings(ui, pal);
    }

    fn render_permissions(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        theme::card_frame(pal).show(ui, |ui| {
            section_header(ui, pal, Icon::Shield, t("접속한 기기에 허용하는 것"), None);
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.y = 6.0;

            let no_sound = self
                .doctor
                .as_ref()
                .is_some_and(|d| d.audio_backend.starts_with("none"));
            let allowed = &mut self.permissions;
            let mut changed = false;
            for (icon, title, about, value) in [
                (
                    Icon::Monitor,
                    t("원격 화면"),
                    t("화면을 보고 마우스와 키보드로 조작"),
                    &mut allowed.allow_remote,
                ),
                (
                    Icon::Broadcast,
                    t("소리"),
                    t("다른 기기에서 이 PC의 소리 듣기"),
                    &mut allowed.allow_audio,
                ),
                (
                    Icon::Clipboard,
                    t("클립보드 공유"),
                    t("이 PC와 다른 기기 사이에 글 복사와 붙여넣기"),
                    &mut allowed.allow_clipboard,
                ),
                (
                    Icon::Folder,
                    t("파일과 영상 보기"),
                    t("공유 폴더의 파일을 열고 내려받기"),
                    &mut allowed.allow_files,
                ),
                (
                    Icon::Upload,
                    t("파일 바꾸기"),
                    t("파일 올리기, 이름 바꾸기, 삭제, 새 폴더 만들기"),
                    &mut allowed.allow_file_write,
                ),
            ] {
                if icon == Icon::Broadcast && no_sound {
                    continue;
                }
                changed |= toggle_setting_row(ui, pal, icon, title, about, value).changed();
            }
            if changed {
                self.apply_permissions();
            }

            ui.add_space(8.0);
            section_header(ui, pal, Icon::Sliders, t("시작과 승인"), None);
            ui.add_space(2.0);
            let start_at_login = toggle_setting_row(
                ui,
                pal,
                Icon::Power,
                t("로그인할 때 자동으로 시작"),
                t("최소화된 창으로 열려 바로 접속을 받습니다"),
                &mut self.starts_at_login,
            );
            if start_at_login.changed() {
                self.save_start_at_login();
            }
            let auto_approve = toggle_setting_row(
                ui,
                pal,
                Icon::Unlock,
                t("묻지 않고 등록"),
                t("켜면 코드를 아는 사람은 누구나 승인 없이 접속합니다"),
                &mut self.auto_approve_input,
            );
            if auto_approve.changed() {
                if let Ok(mut cfg) = self.store.config.write() {
                    cfg.auto_approve = self.auto_approve_input;
                }
                self.save_and_report();
            }
        });
    }

    fn render_shared_folders(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        theme::card_frame(pal).show(ui, |ui| {
            section_header(
                ui,
                pal,
                Icon::Folder,
                t("공유 폴더"),
                Some(t("접속한 기기가 볼 수 있는 폴더")),
            );
            ui.add_space(8.0);

            let roots = self.store.shared_roots();
            if roots.is_empty() {
                ui.label(RichText::new(t("공유한 폴더가 없습니다.")).color(pal.text_muted));
            }
            let mut removed = None;
            for root in &roots {
                row_from_right(ui, 28.0, |ui| {
                    if icon_button(ui, pal, Icon::Trash, 14.0, t("공유 해제"), false).clicked()
                    {
                        removed = Some(root.clone());
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        draw_icon(ui, Icon::Folder, 15.0, pal.accent_cyan);
                        let path = RichText::new(root.display().to_string())
                            .monospace()
                            .size(12.0)
                            .color(pal.text_primary);
                        ui.add(egui::Label::new(path).truncate());
                    });
                });
            }
            if let Some(root) = removed {
                if let Ok(mut cfg) = self.store.config.write() {
                    cfg.shared_roots.retain(|r| *r != root);
                }
                self.save_and_report();
            }

            ui.add_space(4.0);
            let mut add = false;
            row_from_right(ui, 34.0, |ui| {
                add = secondary_button(ui, pal, Some(Icon::Plus), t("추가")).clicked();
                let width = ui.available_width();
                let hint = t("공유할 폴더의 경로");
                let field = text_field(ui, &mut self.new_share_path, hint, width);
                add |= field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            });
            if add && !self.new_share_path.trim().is_empty() {
                self.share_folder();
            }
        });
    }

    fn share_folder(&mut self) {
        let typed = self.new_share_path.trim();
        let path = match typed.strip_prefix('~') {
            Some(rest) => default_home_dir().join(rest.trim_start_matches(['/', '\\'])),
            None => PathBuf::from(typed),
        };
        if !path.is_absolute() || !path.is_dir() {
            let text = tf!("폴더를 찾을 수 없습니다: {path}", path = path.display());
            self.push_toast(ToastKind::Error, text);
            return;
        }
        if let Ok(mut cfg) = self.store.config.write() {
            if !cfg.shared_roots.contains(&path) {
                cfg.shared_roots.push(path);
            }
        }
        self.new_share_path.clear();
        self.save_and_report();
    }

    fn render_connection_settings(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        theme::card_frame(pal).show(ui, |ui| {
            section_header(ui, pal, Icon::Globe, t("연결 설정"), None);
            ui.add_space(8.0);

            let row = |ui: &mut egui::Ui, label: &str, content: &mut dyn FnMut(&mut egui::Ui)| {
                ui.horizontal(|ui| {
                    let size = egui::vec2(136.0, 34.0);
                    let left = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(size, left, |ui| {
                        ui.set_min_width(size.x);
                        ui.label(RichText::new(label).color(pal.text_secondary));
                    });
                    let rest = egui::vec2(ui.available_width(), size.y);
                    ui.allocate_ui_with_layout(rest, left, |ui| {
                        ui.spacing_mut().interact_size.y = size.y;
                        content(ui);
                    });
                });
            };
            row(ui, t("PC 이름"), &mut |ui| {
                let width = ui.available_width();
                text_field(ui, &mut self.name_input, "", width);
            });
            row(ui, t("접속 주소와 포트"), &mut |ui| {
                let width = ui.available_width();
                text_field(ui, &mut self.bind_input, "0.0.0.0:8484", width);
            });
            if CAPTURE_CHOICES.len() > 1 || self.backend_input != "auto" {
                row(ui, t("화면 가져오는 방식"), &mut |ui| {
                    let name = |choice: &str| match choice {
                        "auto" => t("자동").to_string(),
                        "wayland" => "Wayland".into(),
                        "x11" => "X11".into(),
                        other => other.into(),
                    };
                    egui::ComboBox::from_id_salt("host_backend_combo")
                        .selected_text(name(&self.backend_input))
                        .show_ui(ui, |ui| {
                            for choice in CAPTURE_CHOICES {
                                let value = choice.to_string();
                                ui.selectable_value(&mut self.backend_input, value, name(choice));
                            }
                        });
                });
            }
            row(ui, t("릴레이 서버 (시험용)"), &mut |ui| {
                let width = ui.available_width();
                let hint = t("비워 두세요. 아직 화면을 볼 수 없습니다");
                text_field(ui, &mut self.relay_input, hint, width);
            });
            ui.add_space(2.0);
            toggle_setting_row(
                ui,
                pal,
                Icon::Lock,
                t("암호화 연결 (TLS)"),
                t("처음 접속할 때 브라우저가 인증서 경고를 보여 줍니다"),
                &mut self.tls_input,
            );

            let typed = self.typed_connection();
            let running_with = self.running_host.as_ref().map(|h| &h.started_with);
            let changed = typed != *running_with.unwrap_or(&self.saved_connection());
            if !changed {
                return;
            }
            let running = running_with.is_some();
            ui.add_space(8.0);
            row_from_right(ui, 32.0, |ui| {
                let label = if running {
                    t("저장하고 다시 시작")
                } else {
                    t("저장")
                };
                if primary_cta_button(ui, pal, Some(Icon::Check), label).clicked() {
                    self.save_connection();
                }
                if running {
                    let about = t("연결된 기기는 잠시 끊겼다가 다시 연결됩니다.");
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(RichText::new(about).size(12.0).color(pal.text_muted));
                    });
                }
            });
        });
    }
}

/// What the button of an address says. It has the address if several are of the same kind.
fn address_label(url: &str, all: &[String]) -> String {
    let network = network_of(url);
    let name = match network {
        Network::Tailscale => "Tailscale",
        Network::Lan => t("같은 Wi-Fi"),
        Network::ThisComputer => t("이 PC"),
        Network::Other => t("기타"),
    };
    let same = all.iter().filter(|u| network_of(u) == network).count();
    match url.split("://").nth(1) {
        Some(address) if same > 1 => {
            let ip = address.rsplit_once(':').map_or(address, |(ip, _)| ip);
            format!("{name} {ip}")
        }
        _ => name.to_string(),
    }
}

fn who_can_open(url: &str) -> &'static str {
    t(match network_of(url) {
        Network::Tailscale => key("휴대폰에 Tailscale이 켜져 있으면 어디서나 열립니다."),
        Network::Lan => key("휴대폰이 이 PC와 같은 Wi-Fi(공유기)에 있어야 열립니다."),
        Network::ThisComputer => key("이 주소는 이 PC에서만 열립니다."),
        Network::Other => {
            key("인터넷에서 이 PC로 바로 들어오는 주소입니다. 암호화 연결을 켜고 쓰세요.")
        }
    })
}
