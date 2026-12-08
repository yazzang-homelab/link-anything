use egui::{FontId, RichText};
use link_capture::diagnose_system;

use super::icons::{draw_icon, Icon};
use super::theme::{self, semibold_family, ThemePalette};
use super::widgets::{
    pill_badge, primary_cta_button, readiness_ring, secondary_button, section_header, ToastKind,
};
use super::LinkAnythingApp;

impl LinkAnythingApp {
    pub(super) fn render_doctor_tab(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let total = self.doctor.checks.len().max(1);
        let passed = self.doctor.checks.iter().filter(|(_, ok, _)| *ok).count();
        let score = ((passed * 100) / total) as u8;

        egui::ScrollArea::vertical()
            .id_salt("doctor_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(1160.0);

                // Hero Scorecard
                theme::card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        readiness_ring(ui, pal, score, "준비도");
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("System Readiness Scorecard")
                                    .font(FontId::new(18.0, semibold_family()))
                                    .color(pal.text_primary),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!(
                                    "{passed}/{total} 항목 통과 · OS: {:?} · 세션: {}",
                                    self.doctor.os, self.doctor.session_type
                                ))
                                .size(12.5)
                                .color(pal.text_secondary),
                            );
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if self.doctor.hw_encoders.is_empty() {
                                    pill_badge(
                                        ui,
                                        "SW OpenH264",
                                        pal.text_secondary,
                                        pal.bg_elevated,
                                    );
                                } else {
                                    for enc in &self.doctor.hw_encoders {
                                        pill_badge(ui, enc, pal.ok_fg, pal.ok_bg);
                                    }
                                }
                            });
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_cta_button(ui, pal, Some(Icon::Refresh), "다시 검사")
                                .clicked()
                            {
                                self.doctor = diagnose_system();
                                self.push_toast(ToastKind::Info, "시스템 진단을 다시 실행했습니다.");
                            }
                            if secondary_button(ui, pal, Some(Icon::Copy), "진단 복사").clicked() {
                                let summary = format!(
                                    "Link Anything Diagnostics\nOS: {:?}\nSession: {}\nCapture: {}\nInput: {}\nAudio: {}\nClipboard: {}\nFFmpeg: {}\nHW Encoders: {:?}\nScore: {}% ({}/{})",
                                    self.doctor.os,
                                    self.doctor.session_type,
                                    self.doctor.capture_backend,
                                    self.doctor.input_backend,
                                    self.doctor.audio_backend,
                                    self.doctor.clipboard_backend,
                                    self.doctor.ffmpeg_available,
                                    self.doctor.hw_encoders,
                                    score,
                                    passed,
                                    total
                                );
                                ui.ctx().copy_text(summary);
                                self.push_toast(
                                    ToastKind::Success,
                                    "진단 요약 정보를 클립보드에 복사했습니다.",
                                );
                            }
                        });
                    });
                });

                ui.add_space(14.0);

                // 2x4 Capability Metric Tiles
                let hw_text = if self.doctor.hw_encoders.is_empty() {
                    "SW (OpenH264)".to_string()
                } else {
                    self.doctor.hw_encoders.join(", ")
                };
                let tiles: [(Icon, &str, String); 8] = [
                    (Icon::Globe, "운영체제", format!("{:?}", self.doctor.os)),
                    (Icon::Sliders, "디스플레이 세션", self.doctor.session_type.clone()),
                    (Icon::Monitor, "화면 캡처", self.doctor.capture_backend.clone()),
                    (Icon::Keyboard, "입력 주입", self.doctor.input_backend.clone()),
                    (Icon::Broadcast, "오디오 백엔드", self.doctor.audio_backend.clone()),
                    (Icon::Clipboard, "클립보드", self.doctor.clipboard_backend.clone()),
                    (
                        Icon::FileVideo,
                        "FFmpeg",
                        if self.doctor.ffmpeg_available {
                            "사용 가능".into()
                        } else {
                            "미설치".into()
                        },
                    ),
                    (Icon::Sparkles, "HW 인코더", hw_text),
                ];

                let cols = if ui.available_width() >= 760.0 { 4 } else { 2 };
                let tile_w = ((ui.available_width() - 10.0 * (cols as f32 - 1.0)) / cols as f32)
                    .max(150.0);
                egui::Grid::new("doctor_metric_tiles")
                    .num_columns(cols)
                    .spacing([10.0, 10.0])
                    .show(ui, |ui| {
                        for (idx, (ic, title, val)) in tiles.iter().enumerate() {
                            theme::elevated_frame(pal).show(ui, |ui| {
                                ui.set_width(tile_w - 24.0);
                                ui.horizontal(|ui| {
                                    draw_icon(ui, *ic, 15.0, pal.accent_indigo);
                                    ui.label(RichText::new(*title).size(11.5).color(pal.text_muted));
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(val)
                                        .font(FontId::new(13.0, semibold_family()))
                                        .color(pal.text_primary),
                                );
                            });
                            if (idx + 1) % cols == 0 {
                                ui.end_row();
                            }
                        }
                    });

                ui.add_space(14.0);

                // Structured Checks
                theme::card_frame(pal).show(ui, |ui| {
                    section_header(ui, pal, Icon::Check, "항목별 점검", None);
                    ui.add_space(8.0);
                    for (label, ok, detail) in &self.doctor.checks {
                        ui.horizontal(|ui| {
                            if *ok {
                                pill_badge(ui, "OK", pal.ok_fg, pal.ok_bg);
                            } else {
                                pill_badge(ui, "CHECK", pal.warn_fg, pal.warn_bg);
                            }
                            ui.label(
                                RichText::new(label)
                                    .font(FontId::new(13.0, semibold_family()))
                                    .color(pal.text_primary),
                            );
                            ui.label(
                                RichText::new(detail)
                                    .monospace()
                                    .size(12.0)
                                    .color(pal.text_secondary),
                            );
                        });
                        ui.add_space(4.0);
                    }
                });

                if !self.doctor.hints.is_empty() {
                    ui.add_space(14.0);
                    theme::card_frame(pal).show(ui, |ui| {
                        section_header(ui, pal, Icon::Info, "권장 사항", None);
                        ui.add_space(8.0);
                        for h in &self.doctor.hints {
                            ui.horizontal(|ui| {
                                draw_icon(ui, Icon::ChevronRight, 13.0, pal.accent_cyan);
                                ui.label(RichText::new(h).size(12.5).color(pal.text_secondary));
                            });
                        }
                    });
                }
                ui.add_space(16.0);
            });
    }
}
