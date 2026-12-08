use egui::{Align2, Color32, CornerRadius, FontId, RichText, Stroke, StrokeKind};

use super::icons::{draw_icon, Icon};
use super::theme::{self, semibold_family, ThemePalette};
use super::widgets::{
    icon_button, primary_cta_button, secondary_button, section_header, segmented_control,
    soft_danger_button, ToastKind,
};
use super::{build_breadcrumbs, format_bytes, ActiveTab, FileSortMode, LinkAnythingApp};

fn file_icon_and_color(is_dir: bool, name: &str, pal: &ThemePalette) -> (Icon, Color32) {
    if is_dir {
        return (Icon::Folder, pal.accent_cyan);
    }
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" => (Icon::FileVideo, pal.accent_violet),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" => (Icon::FileImage, pal.ok_fg),
        "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "c" | "cpp" | "h" | "json" | "toml"
        | "yaml" | "yml" | "md" | "html" | "css" => (Icon::FileCode, pal.accent_indigo),
        "zip" | "tar" | "gz" | "7z" | "rar" | "xz" => (Icon::FileArchive, pal.warn_fg),
        _ => (Icon::File, pal.text_secondary),
    }
}

impl LinkAnythingApp {
    pub(super) fn render_files_tab(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        if !self.is_viewer_connected() {
            ui.centered_and_justified(|ui| {
                ui.set_max_width(440.0);
                theme::card_frame(pal).show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(10.0);
                        draw_icon(ui, Icon::Folder, 32.0, pal.accent_indigo);
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("원격 호스트에 먼저 연결하세요")
                                .font(FontId::new(16.0, semibold_family()))
                                .color(pal.text_primary),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("접속 탭에서 원격 PC와 연결하면 공유 폴더를 탐색하고 파일을 주고받을 수 있습니다.")
                                .size(12.5)
                                .color(pal.text_secondary),
                        );
                        ui.add_space(12.0);
                        if primary_cta_button(ui, pal, Some(Icon::Plug), "접속 탭으로 이동")
                            .clicked()
                        {
                            self.tab = ActiveTab::Connect;
                        }
                        ui.add_space(6.0);
                    });
                });
            });
            return;
        }

        let current_dir = self
            .file_list
            .as_ref()
            .map(|l| l.path.clone())
            .unwrap_or_default();

        // Handle dropped files from OS
        let dropped = ui.ctx().input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() && !current_dir.is_empty() {
            let mut upload_batch = Vec::new();
            for df in dropped {
                if let Some(bytes) = df.bytes {
                    upload_batch.push((df.name, bytes.to_vec()));
                } else if let Some(path) = df.path {
                    if let Ok(bytes) = std::fs::read(&path) {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| "upload.bin".to_string());
                        upload_batch.push((name, bytes));
                    }
                }
            }
            if !upload_batch.is_empty() {
                self.trigger_upload_files(current_dir.clone(), upload_batch);
            }
        }

        let panel_rect = ui.available_rect_before_wrap();

        // Header & root pills
        theme::card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                section_header(ui, pal, Icon::Folder, "원격 파일 탐색기", None);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, pal, Some(Icon::Refresh), "새로고침").clicked() {
                        let target = if current_dir.is_empty() {
                            None
                        } else {
                            Some(current_dir.clone())
                        };
                        self.trigger_load_files(target);
                    }
                    if let Some(parent) = self.file_list.as_ref().and_then(|l| l.parent.clone()) {
                        if secondary_button(ui, pal, Some(Icon::ArrowUp), "상위 폴더").clicked()
                        {
                            self.trigger_load_files(Some(parent));
                        }
                    }
                });
            });

            if !self.file_roots.is_empty() {
                ui.add_space(8.0);
                let mut picked_root: Option<String> = None;
                ui.horizontal_wrapped(|ui| {
                    for root in &self.file_roots {
                        let active = current_dir.starts_with(root);
                        let btn = egui::Button::new(
                            RichText::new(root).size(11.5).monospace().color(if active {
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
                        .corner_radius(CornerRadius::same(99));
                        if ui.add(btn).clicked() {
                            picked_root = Some(root.clone());
                        }
                    }
                });
                if let Some(r) = picked_root {
                    self.trigger_load_files(Some(r));
                }
            }

            // Chevron breadcrumbs
            let crumbs = build_breadcrumbs(&self.file_roots, &current_dir);
            if !crumbs.is_empty() {
                ui.add_space(6.0);
                let mut nav_to: Option<String> = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (i, (label, path)) in crumbs.iter().enumerate() {
                        if i > 0 {
                            draw_icon(ui, Icon::ChevronRight, 13.0, pal.text_muted);
                        }
                        let is_last = i + 1 == crumbs.len();
                        let lbl = RichText::new(label).size(12.5).color(if is_last {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        });
                        if ui.selectable_label(is_last, lbl).clicked() && !is_last {
                            nav_to = Some(path.clone());
                        }
                    }
                });
                if let Some(p) = nav_to {
                    self.trigger_load_files(Some(p));
                }
            }

            ui.add_space(8.0);

            // Search + Segmented Sort + New Folder
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.files_search)
                        .hint_text("현재 폴더 검색…")
                        .desired_width(200.0),
                );
                if segmented_control(
                    ui,
                    pal,
                    "files_sort_seg",
                    &mut self.files_sort,
                    &[
                        (FileSortMode::Name, "이름"),
                        (FileSortMode::Size, "크기"),
                        (FileSortMode::Modified, "수정일"),
                    ],
                ) {
                    let target = if current_dir.is_empty() {
                        None
                    } else {
                        Some(current_dir.clone())
                    };
                    self.trigger_load_files(target);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, pal, Some(Icon::Plus), "새 폴더").clicked() {
                        let name = self.new_folder_name.trim().to_string();
                        if !name.is_empty() && !current_dir.is_empty() {
                            self.trigger_create_folder(current_dir.clone(), name);
                            self.new_folder_name.clear();
                        } else {
                            self.push_toast(ToastKind::Warning, "새 폴더 이름을 입력하세요.");
                        }
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_folder_name)
                            .hint_text("새 폴더 이름")
                            .desired_width(140.0),
                    );
                });
            });
        });

        ui.add_space(10.0);

        if let Some(err) = self.files_error.clone() {
            theme::err_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    draw_icon(ui, Icon::AlertTriangle, 16.0, pal.err_fg);
                    ui.label(RichText::new(err).color(pal.err_fg));
                });
            });
            ui.add_space(8.0);
        }

        // Delete confirm banner
        if let Some((del_path, del_name)) = self.confirm_delete_path.clone() {
            theme::warn_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    draw_icon(ui, Icon::AlertTriangle, 16.0, pal.warn_fg);
                    ui.label(
                        RichText::new(format!("'{del_name}' 항목을 삭제하시겠습니까?"))
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if secondary_button(ui, pal, None, "취소").clicked() {
                            self.confirm_delete_path = None;
                        }
                        if soft_danger_button(ui, pal, Some(Icon::Trash), "삭제 확인").clicked()
                        {
                            self.confirm_delete_path = None;
                            self.trigger_delete_item(del_path, current_dir.clone());
                        }
                    });
                });
            });
            ui.add_space(8.0);
        }

        // File table
        theme::card_frame(pal).show(ui, |ui| {
            if self.files_loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("목록 불러오는 중…").color(pal.text_secondary));
                });
                return;
            }

            let Some(list) = self.file_list.clone() else {
                ui.label(RichText::new("폴더를 선택하세요.").color(pal.text_muted));
                return;
            };

            let q = self.files_search.trim().to_ascii_lowercase();
            let items: Vec<_> = list
                .entries
                .into_iter()
                .filter(|e| q.is_empty() || e.name.to_ascii_lowercase().contains(&q))
                .collect();

            if items.is_empty() {
                ui.label(RichText::new("표시할 항목이 없습니다.").color(pal.text_muted));
                return;
            }

            let mut nav_dir: Option<String> = None;
            let mut download_req: Option<(String, String)> = None;
            let mut commit_rename: Option<(String, String)> = None;

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for entry in items {
                        let (ic, ic_col) = file_icon_and_color(entry.is_dir, &entry.name, pal);
                        let is_renaming =
                            self.renaming_path.as_deref() == Some(entry.path.as_str());

                        egui::Frame::new()
                            .fill(Color32::TRANSPARENT)
                            .inner_margin(egui::Margin::symmetric(6, 5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    draw_icon(ui, ic, 16.0, ic_col);
                                    if is_renaming {
                                        let resp = ui.add(
                                            egui::TextEdit::singleline(&mut self.rename_draft)
                                                .desired_width(240.0),
                                        );
                                        if secondary_button(ui, pal, Some(Icon::Check), "저장")
                                            .clicked()
                                            || (resp.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                                        {
                                            let next = self.rename_draft.trim().to_string();
                                            if !next.is_empty() {
                                                commit_rename = Some((entry.path.clone(), next));
                                            }
                                            self.renaming_path = None;
                                        }
                                        if icon_button(ui, pal, Icon::X, 13.0, "취소", false)
                                            .clicked()
                                        {
                                            self.renaming_path = None;
                                        }
                                    } else {
                                        let name_lbl = RichText::new(&entry.name)
                                            .size(13.0)
                                            .color(pal.text_primary);
                                        if ui.selectable_label(false, name_lbl).clicked() {
                                            if entry.is_dir {
                                                nav_dir = Some(entry.path.clone());
                                            } else {
                                                download_req =
                                                    Some((entry.path.clone(), entry.name.clone()));
                                            }
                                        }
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if icon_button(
                                                ui,
                                                pal,
                                                Icon::Trash,
                                                14.0,
                                                "삭제",
                                                false,
                                            )
                                            .clicked()
                                            {
                                                self.confirm_delete_path =
                                                    Some((entry.path.clone(), entry.name.clone()));
                                            }
                                            if icon_button(
                                                ui,
                                                pal,
                                                Icon::Edit,
                                                14.0,
                                                "이름 바꾸기",
                                                false,
                                            )
                                            .clicked()
                                            {
                                                self.renaming_path = Some(entry.path.clone());
                                                self.rename_draft = entry.name.clone();
                                            }
                                            if !entry.is_dir
                                                && icon_button(
                                                    ui,
                                                    pal,
                                                    Icon::Download,
                                                    14.0,
                                                    "다운로드",
                                                    false,
                                                )
                                                .clicked()
                                            {
                                                download_req =
                                                    Some((entry.path.clone(), entry.name.clone()));
                                            }
                                            let size_txt = if entry.is_dir {
                                                "폴더".to_string()
                                            } else {
                                                format_bytes(entry.size)
                                            };
                                            ui.label(
                                                RichText::new(size_txt)
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(pal.text_muted),
                                            );
                                        },
                                    );
                                });
                            });
                        ui.separator();
                    }
                });

            if let Some(d) = nav_dir {
                self.trigger_load_files(Some(d));
            }
            if let Some((p, n)) = download_req {
                self.trigger_download_file(p, n);
            }
            if let Some((p, new_name)) = commit_rename {
                self.trigger_rename_item(p, new_name, current_dir.clone());
            }
        });

        // Full-panel drag-and-drop glass overlay
        let hovering_files = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        if hovering_files {
            let painter = ui.painter();
            painter.rect_filled(
                panel_rect,
                CornerRadius::same(12),
                Color32::from_rgba_unmultiplied(
                    pal.accent_indigo.r(),
                    pal.accent_indigo.g(),
                    pal.accent_indigo.b(),
                    42,
                ),
            );
            painter.rect_stroke(
                panel_rect.shrink(4.0),
                CornerRadius::same(12),
                Stroke::new(2.0_f32, pal.accent_cyan),
                StrokeKind::Inside,
            );
            painter.text(
                panel_rect.center(),
                Align2::CENTER_CENTER,
                "여기에 파일을 놓아 원격 폴더로 업로드",
                FontId::new(18.0, semibold_family()),
                Color32::WHITE,
            );
        }
    }
}
