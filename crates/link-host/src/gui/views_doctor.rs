//! The page that shows what works on this computer.

use egui::{FontId, RichText};
use link_capture::DoctorReport;

use super::i18n::{from_english, t, tf};
use super::icons::{draw_icon, Icon};
use super::theme::{self, semibold_family, ThemePalette};
use super::widgets::{
    page, pill_badge, primary_cta_button, readiness_ring, row_from_right, secondary_button,
    section_header, ToastKind,
};
use super::LinkAnythingApp;

impl LinkAnythingApp {
    pub(super) fn render_doctor_tab(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        page(ui, "doctor_page", 1160.0, |ui| {
            let Some(report) = self.doctor.clone() else {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.spinner();
                    ui.add_space(8.0);
                    ui.label(RichText::new(t("검사하는 중…")).color(pal.text_secondary));
                });
                return;
            };
            let total = report.checks.len().max(1);
            let passed = report.checks.iter().filter(|(_, ok, _)| *ok).count();

            theme::card_frame(pal).show(ui, |ui| {
                row_from_right(ui, 96.0, |ui| {
                    if primary_cta_button(ui, pal, Some(Icon::Refresh), t("다시 검사")).clicked()
                    {
                        self.check_system();
                    }
                    if secondary_button(ui, pal, Some(Icon::Copy), t("결과 복사")).clicked() {
                        ui.ctx().copy_text(summary(&report));
                        self.push_toast(ToastKind::Success, t("검사 결과를 복사했습니다."));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        readiness_ring(ui, pal, ((passed * 100) / total) as u8);
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.add_space(26.0);
                            let result = tf!(
                                "{total}개 항목 중 {passed}개 정상",
                                total = total,
                                passed = passed
                            );
                            ui.label(
                                RichText::new(result)
                                    .font(FontId::new(18.0, semibold_family()))
                                    .color(pal.text_primary),
                            );
                            let system = format!("{:?} · {}", report.os, report.session_type);
                            ui.label(RichText::new(system).size(12.0).color(pal.text_muted));
                        });
                    });
                });
            });
            ui.add_space(14.0);

            theme::card_frame(pal).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_header(ui, pal, Icon::Check, t("항목별 결과"), None);
                ui.add_space(8.0);
                for (label, ok, detail) in &report.checks {
                    row_from_right(ui, 28.0, |ui| {
                        let detail = RichText::new(from_english(detail)).size(12.0);
                        ui.label(detail.color(pal.text_muted));
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let (icon, color) = if *ok {
                                (Icon::Check, pal.ok_fg)
                            } else {
                                (Icon::AlertTriangle, pal.warn_fg)
                            };
                            draw_icon(ui, icon, 16.0, color);
                            let label = RichText::new(from_english(label)).size(13.5);
                            ui.label(label.color(pal.text_primary));
                            if !ok {
                                pill_badge(ui, t("확인 필요"), pal.warn_fg, pal.warn_bg);
                            }
                        });
                    });
                }
            });

            if !report.hints.is_empty() {
                ui.add_space(14.0);
                theme::card_frame(pal).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_header(ui, pal, Icon::Info, t("이렇게 해 보세요"), None);
                    ui.add_space(8.0);
                    for hint in &report.hints {
                        ui.horizontal(|ui| {
                            draw_icon(ui, Icon::ChevronRight, 13.0, pal.accent_cyan);
                            let hint = RichText::new(from_english(hint)).size(12.5);
                            ui.add(egui::Label::new(hint.color(pal.text_secondary)).wrap());
                        });
                    }
                });
            }
        });
    }
}

/// For reports of problems, so always in English.
fn summary(report: &DoctorReport) -> String {
    let mut text = format!(
        "Link Anything {}, {:?}, {}\nCapture: {}\nInput: {}\nSound: {}\nClipboard: {}\n",
        env!("CARGO_PKG_VERSION"),
        report.os,
        report.session_type,
        report.capture_backend,
        report.input_backend,
        report.audio_backend,
        report.clipboard_backend,
    );
    for (label, ok, detail) in &report.checks {
        let state = if *ok { "OK" } else { "--" };
        text.push_str(&format!("[{state}] {label} ({detail})\n"));
    }
    text
}
