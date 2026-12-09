use std::path::PathBuf;

use egui::{
    Align2, Color32, CornerRadius, FontId, Id, Key, LayerId, Modifiers, Order, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2,
};

use super::file_commander::{
    CommanderItem, CrossPaneDrag, MarqueeDrag, PaneSide, PendingDelete, TransferDirection,
    TransferSourceItem,
};
use super::icons::{draw_icon, os_icon, Icon};
use super::theme::{self, semibold_family, ThemePalette};
use super::viewer::ViewerPhase;
use super::widgets::{
    icon_button, pill_badge, primary_cta_button, secondary_button, section_header,
    segmented_control, soft_danger_button, ToastKind,
};
use super::{build_breadcrumbs, format_bytes, ActiveTab, FileSortMode, LinkAnythingApp};

fn file_icon_and_color(
    is_dir: bool,
    is_parent: bool,
    name: &str,
    pal: &ThemePalette,
) -> (Icon, Color32) {
    if is_parent {
        return (Icon::ArrowUp, pal.accent_cyan);
    }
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

#[derive(Default)]
struct PaneUiActions {
    activate: bool,
    nav_dir: Option<String>,
    refresh: bool,
    sort_changed: bool,
    commit_mkdir: Option<String>,
    commit_rename: Option<(String, String)>,
    transfer_items: Option<Vec<TransferSourceItem>>,
    row_rects: Vec<(usize, Rect)>,
    list_clip_rect: Option<Rect>,
    pane_rect: Option<Rect>,
}

impl LinkAnythingApp {
    pub(super) fn render_files_tab(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let connected = self.is_viewer_connected();
        let remote_info = self.session.as_ref().and_then(|s| {
            s.phase.lock().ok().and_then(|g| match &*g {
                ViewerPhase::Connected(info) => Some((info.name.clone(), info.os)),
                _ => None,
            })
        });

        // Auto-load remote files once connected if not yet loaded
        if connected
            && self.commander.right.current_dir.is_empty()
            && !self.commander.right.loading
            && self.commander.right.error.is_none()
        {
            self.trigger_load_files(None);
        }

        // Handle OS external dropped files/folders onto the window (upload to remote dir)
        let dropped = ui.ctx().input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() && connected && !self.commander.right.current_dir.is_empty() {
            let remote_dir = self.commander.right.current_dir.clone();
            let mut path_items = Vec::new();
            let mut raw_batch = Vec::new();
            for df in dropped {
                if let Some(path) = df.path {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "upload.bin".to_string());
                    let is_dir = path.is_dir();
                    path_items.push(TransferSourceItem {
                        path: path.to_string_lossy().into_owned(),
                        name,
                        is_dir,
                    });
                } else if let Some(bytes) = df.bytes {
                    raw_batch.push((df.name, bytes.to_vec()));
                }
            }
            if !path_items.is_empty() {
                self.trigger_transfer_local_to_remote(path_items, remote_dir.clone());
            } else if !raw_batch.is_empty() {
                self.trigger_upload_files(remote_dir, raw_batch);
            }
        }

        // Process DOS Commander keyboard shortcuts BEFORE rendering widgets (so Tab switches panes cleanly)
        self.handle_commander_shortcuts(ui.ctx(), connected);

        // 1. Compact Header Bar
        ui.horizontal(|ui| {
            section_header(
                ui,
                pal,
                Icon::Folder,
                "파일 커맨더",
                Some(
                    "왼쪽: 내 호스트 · 오른쪽: 접속 기기 · 드래그 선택 / 양방향 전송 / DOS 단축키",
                ),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if secondary_button(ui, pal, Some(Icon::Refresh), "양쪽 새로고침").clicked() {
                    self.refresh_both_panes(connected);
                }
            });
        });

        ui.add_space(6.0);

        // 2. Active Transfer Progress Banner
        if let Some(prog) = self.commander.transfer.clone() {
            theme::card_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let dir_col = match prog.direction {
                        TransferDirection::LocalToRemote => pal.accent_indigo,
                        TransferDirection::RemoteToLocal => pal.accent_cyan,
                    };
                    pill_badge(ui, prog.direction.label(), Color32::WHITE, dir_col);
                    ui.spinner();
                    ui.label(
                        RichText::new(&prog.current_item)
                            .size(12.5)
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let bytes_str = if prog.bytes_total > 0 {
                            format!(
                                "{} / {}",
                                format_bytes(prog.bytes_done),
                                format_bytes(prog.bytes_total)
                            )
                        } else {
                            format_bytes(prog.bytes_done)
                        };
                        ui.label(
                            RichText::new(format!(
                                "{}/{} 파일 · {bytes_str}",
                                prog.completed_files, prog.total_files
                            ))
                            .monospace()
                            .size(11.5)
                            .color(pal.text_secondary),
                        );
                    });
                });
                ui.add_space(4.0);
                let frac = if prog.bytes_total > 0 {
                    (prog.bytes_done as f32 / prog.bytes_total as f32).clamp(0.0, 1.0)
                } else if prog.total_files > 0 {
                    (prog.completed_files as f32 / prog.total_files as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                ui.add(
                    egui::ProgressBar::new(frac)
                        .desired_height(6.0)
                        .fill(pal.accent_cyan),
                );
            });
            ui.add_space(6.0);
        }

        // 3. Pending Delete Confirmation Banner
        if let Some(del) = self.commander.pending_delete.clone() {
            theme::warn_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    draw_icon(ui, Icon::AlertTriangle, 16.0, pal.warn_fg);
                    ui.label(
                        RichText::new(format!(
                            "[{}] {} 항목을 삭제하시겠습니까?",
                            del.side.label(),
                            del.summary_label
                        ))
                        .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if secondary_button(ui, pal, None, "취소 (Esc)").clicked() {
                            self.commander.pending_delete = None;
                        }
                        if soft_danger_button(ui, pal, Some(Icon::Trash), "삭제 확인 (Enter)")
                            .clicked()
                        {
                            self.execute_pending_delete();
                        }
                    });
                });
            });
            ui.add_space(6.0);
        }

        // 4. Main Dual-Pane Body + Bottom DOS F-Key Bar
        let fkey_bar_h = 36.0;
        let body_h = (ui.available_height() - fkey_bar_h - 8.0).max(220.0);
        let total_w = ui.available_width();
        let gutter_w = 56.0;
        let pane_w = ((total_w - gutter_w - 16.0) / 2.0).max(240.0);

        let left_visible = self.commander.left.visible_items();
        let right_visible = self.commander.right.visible_items();

        let mut left_actions = PaneUiActions::default();
        let mut right_actions = PaneUiActions::default();
        let mut center_copy_l2r = false;
        let mut center_copy_r2l = false;
        let mut center_swap_pane = false;

        ui.allocate_ui_with_layout(
            Vec2::new(total_w, body_h),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                // LEFT PANE: Local Host
                ui.allocate_ui(Vec2::new(pane_w, body_h), |ui| {
                    left_actions = self.render_commander_pane(
                        ui,
                        pal,
                        PaneSide::Left,
                        "내 호스트 (로컬)",
                        link_protocol::OsKind::current_host(),
                        true,
                        &left_visible,
                        body_h,
                    );
                });

                // CENTER ACTION GUTTER
                ui.allocate_ui(Vec2::new(gutter_w, body_h), |ui| {
                    ui.vertical_centered(|ui| {
                        let top_pad = ((body_h - 150.0) / 2.0).max(16.0);
                        ui.add_space(top_pad);

                        let can_l2r = connected
                            && !self.commander.right.current_dir.is_empty()
                            && self.commander.transfer.is_none();
                        let l2r_active = self.commander.active_pane == PaneSide::Left && can_l2r;
                        let l2r_btn = egui::Button::new(
                            RichText::new("→").size(18.0).strong().color(if l2r_active {
                                Color32::WHITE
                            } else {
                                pal.text_primary
                            }),
                        )
                        .min_size(Vec2::new(42.0, 38.0))
                        .fill(if l2r_active {
                            pal.accent_indigo
                        } else {
                            pal.bg_elevated
                        })
                        .stroke(Stroke::new(1.0_f32, pal.border_strong))
                        .corner_radius(CornerRadius::same(8));
                        if ui
                            .add_enabled(can_l2r, l2r_btn)
                            .on_hover_text("선택 항목을 원격 기기로 전송 (F5)")
                            .clicked()
                        {
                            center_copy_l2r = true;
                        }

                        ui.add_space(8.0);

                        let can_r2l = connected
                            && !self.commander.left.current_dir.is_empty()
                            && self.commander.transfer.is_none();
                        let r2l_active = self.commander.active_pane == PaneSide::Right && can_r2l;
                        let r2l_btn = egui::Button::new(
                            RichText::new("←").size(18.0).strong().color(if r2l_active {
                                Color32::WHITE
                            } else {
                                pal.text_primary
                            }),
                        )
                        .min_size(Vec2::new(42.0, 38.0))
                        .fill(if r2l_active {
                            pal.accent_cyan
                        } else {
                            pal.bg_elevated
                        })
                        .stroke(Stroke::new(1.0_f32, pal.border_strong))
                        .corner_radius(CornerRadius::same(8));
                        if ui
                            .add_enabled(can_r2l, r2l_btn)
                            .on_hover_text("선택 항목을 내 호스트로 내려받기 (F5)")
                            .clicked()
                        {
                            center_copy_r2l = true;
                        }

                        ui.add_space(12.0);

                        let swap_btn = egui::Button::new(
                            RichText::new("⇄").size(15.0).color(pal.text_secondary),
                        )
                        .min_size(Vec2::new(42.0, 30.0))
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                        .corner_radius(CornerRadius::same(8));
                        if ui
                            .add(swap_btn)
                            .on_hover_text("활성 패널 전환 (Tab)")
                            .clicked()
                        {
                            center_swap_pane = true;
                        }
                    });
                });

                // RIGHT PANE: Connected Remote Device
                ui.allocate_ui(Vec2::new(pane_w, body_h), |ui| {
                    let (r_title, r_os) = remote_info
                        .clone()
                        .map(|(n, o)| (format!("접속 기기 · {n}"), o))
                        .unwrap_or_else(|| {
                            (
                                "접속 기기 (미연결)".to_string(),
                                link_protocol::OsKind::Other,
                            )
                        });
                    right_actions = self.render_commander_pane(
                        ui,
                        pal,
                        PaneSide::Right,
                        &r_title,
                        r_os,
                        connected,
                        &right_visible,
                        body_h,
                    );
                });
            },
        );

        self.commander.left_pane_rect = left_actions.pane_rect;
        self.commander.right_pane_rect = right_actions.pane_rect;

        // Apply pane actions
        if left_actions.activate {
            self.commander.active_pane = PaneSide::Left;
        }
        if right_actions.activate {
            self.commander.active_pane = PaneSide::Right;
        }
        if center_swap_pane {
            self.commander.active_pane = self.commander.active_pane.opposite();
        }
        if let Some(dir) = left_actions.nav_dir.clone() {
            self.trigger_load_local_dir(Some(dir));
        } else if left_actions.refresh || left_actions.sort_changed {
            self.trigger_load_local_dir(None);
        }
        if let Some(name) = left_actions.commit_mkdir.clone() {
            let dir = self.commander.left.current_dir.clone();
            if !dir.is_empty() {
                self.trigger_local_mkdir(dir, name);
            }
        }
        if let Some((path, new_name)) = left_actions.commit_rename.clone() {
            let dir = self.commander.left.current_dir.clone();
            self.trigger_local_rename(path, new_name, dir);
        }
        if let Some(items) = left_actions.transfer_items.clone() {
            self.start_transfer_from(PaneSide::Left, Some(items), connected);
        }

        if let Some(dir) = right_actions.nav_dir.clone() {
            self.trigger_load_files(Some(dir));
        } else if right_actions.refresh || right_actions.sort_changed {
            let cur = self.commander.right.current_dir.clone();
            self.trigger_load_files(if cur.is_empty() { None } else { Some(cur) });
        }
        if let Some(name) = right_actions.commit_mkdir.clone() {
            let dir = self.commander.right.current_dir.clone();
            if !dir.is_empty() {
                self.trigger_create_folder(dir, name);
            }
        }
        if let Some((path, new_name)) = right_actions.commit_rename.clone() {
            let dir = self.commander.right.current_dir.clone();
            self.trigger_rename_item(path, new_name, dir);
        }
        if let Some(items) = right_actions.transfer_items.clone() {
            self.start_transfer_from(PaneSide::Right, Some(items), connected);
        }

        if center_copy_l2r {
            self.start_transfer_from(PaneSide::Left, None, connected);
        }
        if center_copy_r2l {
            self.start_transfer_from(PaneSide::Right, None, connected);
        }

        // Update Marquee Rubber-Band Selection & Cross-Pane Drag-and-Drop
        self.process_drag_interactions(
            ui.ctx(),
            pal,
            connected,
            &left_visible,
            &right_visible,
            &left_actions,
            &right_actions,
        );

        ui.add_space(6.0);

        // 5. Bottom Classic DOS Commander Function-Key Bar
        self.render_dos_fkey_bar(ui, pal, connected);

        // OS External File Hover Overlay
        let hovering_os_files = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        if hovering_os_files && connected {
            if let Some(r_rect) = self.commander.right_pane_rect {
                let painter = ui
                    .ctx()
                    .layer_painter(LayerId::new(Order::Foreground, Id::new("os_drop_overlay")));
                painter.rect_filled(
                    r_rect,
                    CornerRadius::same(10),
                    Color32::from_rgba_unmultiplied(
                        pal.accent_indigo.r(),
                        pal.accent_indigo.g(),
                        pal.accent_indigo.b(),
                        55,
                    ),
                );
                painter.rect_stroke(
                    r_rect.shrink(3.0),
                    CornerRadius::same(10),
                    Stroke::new(2.0_f32, pal.accent_cyan),
                    StrokeKind::Inside,
                );
                painter.text(
                    r_rect.center(),
                    Align2::CENTER_CENTER,
                    "여기에 놓아 원격 폴더로 업로드",
                    FontId::new(16.0, semibold_family()),
                    Color32::WHITE,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_commander_pane(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        side: PaneSide,
        title: &str,
        os: link_protocol::OsKind,
        is_ready: bool,
        visible: &[CommanderItem],
        pane_height: f32,
    ) -> PaneUiActions {
        let mut actions = PaneUiActions::default();
        let is_active = self.commander.active_pane == side;
        let border_stroke = if is_active {
            Stroke::new(1.8_f32, pal.accent_cyan)
        } else {
            Stroke::new(1.0_f32, pal.border_subtle)
        };

        let frame_resp = egui::Frame::new()
            .fill(pal.bg_card)
            .stroke(border_stroke)
            .corner_radius(CornerRadius::same(10))
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_height((pane_height - 22.0).max(160.0));
                ui.set_max_height((pane_height - 22.0).max(160.0));

                // Pane Header
                ui.horizontal(|ui| {
                    let os_str = format!("{os:?}");
                    draw_icon(
                        ui,
                        os_icon(&os_str),
                        16.0,
                        if is_active {
                            pal.accent_cyan
                        } else {
                            pal.text_secondary
                        },
                    );
                    ui.label(
                        RichText::new(title)
                            .font(FontId::new(13.5, semibold_family()))
                            .color(pal.text_primary),
                    );
                    if is_active {
                        pill_badge(
                            ui,
                            "ACTIVE",
                            pal.accent_cyan,
                            Color32::from_rgba_unmultiplied(
                                pal.accent_cyan.r(),
                                pal.accent_cyan.g(),
                                pal.accent_cyan.b(),
                                32,
                            ),
                        );
                    }
                    if side == PaneSide::Right && is_ready {
                        let writable = self.commander.right.writable;
                        if writable {
                            pill_badge(ui, "쓰기 허용", pal.ok_fg, pal.ok_bg);
                        } else {
                            let badge_resp =
                                ui.horizontal(|ui| pill_badge(ui, "읽기 전용", pal.warn_fg, pal.warn_bg))
                                    .response;
                            badge_resp.on_hover_text(
                                "원격 호스트 [호스트] 탭에서 '파일 쓰기/업로드 허용'을 켜면 업로드·이름변경·삭제가 가능합니다.",
                            );
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if is_ready {
                            if icon_button(ui, pal, Icon::Refresh, 14.0, "새로고침", false).clicked()
                            {
                                actions.activate = true;
                                actions.refresh = true;
                            }
                            if let Some(parent) = self.commander.pane(side).parent_dir.clone() {
                                if icon_button(
                                    ui,
                                    pal,
                                    Icon::ArrowUp,
                                    14.0,
                                    "상위 폴더 (Backspace)",
                                    false,
                                )
                                .clicked()
                                {
                                    actions.activate = true;
                                    actions.nav_dir = Some(parent);
                                }
                            }
                        }
                    });
                });

                if !is_ready {
                    ui.add_space(32.0);
                    ui.vertical_centered(|ui| {
                        draw_icon(ui, Icon::Plug, 30.0, pal.accent_indigo);
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("원격 기기에 연결되지 않았습니다")
                                .font(FontId::new(14.5, semibold_family()))
                                .color(pal.text_primary),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "접속 탭에서 원격 PC에 연결하면\n양방향 파일·폴더 전송이 활성화됩니다.",
                            )
                            .size(12.0)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(12.0);
                        if primary_cta_button(ui, pal, Some(Icon::Plug), "접속 탭으로 이동")
                            .clicked()
                        {
                            self.tab = ActiveTab::Connect;
                        }
                    });
                    return;
                }

                ui.add_space(6.0);

                // Root / Drive Pills
                let roots = self.commander.pane(side).roots.clone();
                let current_dir = self.commander.pane(side).current_dir.clone();
                if !roots.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                        for root in &roots {
                            let active_root = current_dir.starts_with(root);
                            let btn = egui::Button::new(
                                RichText::new(root).size(10.5).monospace().color(if active_root {
                                    Color32::WHITE
                                } else {
                                    pal.text_secondary
                                }),
                            )
                            .fill(if active_root {
                                pal.accent_indigo
                            } else {
                                pal.bg_elevated
                            })
                            .corner_radius(CornerRadius::same(99));
                            if ui.add(btn).clicked() {
                                actions.activate = true;
                                actions.nav_dir = Some(root.clone());
                            }
                        }
                    });
                    ui.add_space(4.0);
                }

                // Breadcrumbs
                let crumbs = build_breadcrumbs(&roots, &current_dir);
                if !crumbs.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        for (i, (label, path)) in crumbs.iter().enumerate() {
                            if i > 0 {
                                draw_icon(ui, Icon::ChevronRight, 11.0, pal.text_muted);
                            }
                            let is_last = i + 1 == crumbs.len();
                            let lbl = RichText::new(label).size(11.5).monospace().color(
                                if is_last {
                                    pal.text_primary
                                } else {
                                    pal.text_secondary
                                },
                            );
                            if ui.selectable_label(is_last, lbl).clicked() && !is_last {
                                actions.activate = true;
                                actions.nav_dir = Some(path.clone());
                            }
                        }
                    });
                    ui.add_space(5.0);
                }

                // Search + Sort Toolbar
                ui.horizontal(|ui| {
                    let pane = self.commander.pane_mut(side);
                    let search_resp = ui.add(
                        egui::TextEdit::singleline(&mut pane.search)
                            .hint_text("필터 검색…")
                            .desired_width((ui.available_width() - 175.0).max(90.0)),
                    );
                    if search_resp.gained_focus() {
                        actions.activate = true;
                    }
                    let sort_id = match side {
                        PaneSide::Left => "cmd_sort_left",
                        PaneSide::Right => "cmd_sort_right",
                    };
                    if segmented_control(
                        ui,
                        pal,
                        sort_id,
                        &mut pane.sort,
                        &[
                            (FileSortMode::Name, "이름"),
                            (FileSortMode::Size, "크기"),
                            (FileSortMode::Modified, "날짜"),
                        ],
                    ) {
                        actions.activate = true;
                        actions.sort_changed = true;
                    }
                });

                // Inline F7 New Folder Bar
                if self.commander.pane(side).mkdir_open {
                    ui.add_space(5.0);
                    egui::Frame::new()
                        .fill(pal.bg_elevated)
                        .stroke(Stroke::new(1.0_f32, pal.accent_indigo))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                draw_icon(ui, Icon::Plus, 14.0, pal.accent_cyan);
                                let pane = self.commander.pane_mut(side);
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut pane.mkdir_draft)
                                        .hint_text("새 폴더 이름 입력 후 Enter…")
                                        .desired_width((ui.available_width() - 96.0).max(100.0)),
                                );
                                if pane.mkdir_focus_requested {
                                    resp.request_focus();
                                    pane.mkdir_focus_requested = false;
                                }
                                let enter = resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(Key::Enter));
                                if enter || secondary_button(ui, pal, None, "생성").clicked() {
                                    let name = pane.mkdir_draft.trim().to_string();
                                    if !name.is_empty() {
                                        actions.commit_mkdir = Some(name);
                                    }
                                    pane.mkdir_draft.clear();
                                    pane.mkdir_open = false;
                                }
                                if icon_button(ui, pal, Icon::X, 13.0, "취소", false).clicked() {
                                    pane.mkdir_draft.clear();
                                    pane.mkdir_open = false;
                                }
                            });
                        });
                }

                // Error Banner
                if let Some(err) = self.commander.pane(side).error.clone() {
                    ui.add_space(5.0);
                    theme::err_frame(pal).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            draw_icon(ui, Icon::AlertTriangle, 14.0, pal.err_fg);
                            ui.label(RichText::new(err).size(11.5).color(pal.err_fg));
                        });
                    });
                }

                ui.add_space(5.0);

                // DOS-Style Column Header
                egui::Frame::new()
                    .fill(pal.bg_elevated)
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(egui::Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("이름")
                                    .monospace()
                                    .size(11.0)
                                    .strong()
                                    .color(pal.text_muted),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new("크기")
                                        .monospace()
                                        .size(11.0)
                                        .strong()
                                        .color(pal.text_muted),
                                );
                            });
                        });
                    });

                ui.add_space(3.0);

                // File List Scroll Area
                let footer_h = 22.0;
                let list_h = (ui.available_height() - footer_h - 6.0).max(80.0);
                let list_clip = Rect::from_min_size(
                    ui.cursor().min,
                    Vec2::new(ui.available_width(), list_h),
                );
                actions.list_clip_rect = Some(list_clip);

                let scroll_id = match side {
                    PaneSide::Left => "commander_left_scroll",
                    PaneSide::Right => "commander_right_scroll",
                };

                egui::ScrollArea::vertical()
                    .id_salt(scroll_id)
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.commander.pane(side).loading {
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(
                                    RichText::new("목록 불러오는 중…")
                                        .size(12.0)
                                        .color(pal.text_secondary),
                                );
                            });
                            return;
                        }

                        if visible.is_empty() {
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new("표시할 항목이 없습니다.")
                                    .size(12.0)
                                    .color(pal.text_muted),
                            );
                            return;
                        }

                        let mut row_clicked: Option<(usize, bool, bool)> = None;
                        let mut row_double_clicked: Option<usize> = None;

                        for (idx, item) in visible.iter().enumerate() {
                            let pane_ref = self.commander.pane(side);
                            let is_selected =
                                !item.is_parent && pane_ref.selected.contains(&item.path);
                            let is_cursor = pane_ref.cursor_idx == idx;
                            let is_renaming =
                                pane_ref.renaming_path.as_deref() == Some(item.path.as_str());

                            let row_bg = if is_selected {
                                Color32::from_rgba_unmultiplied(
                                    pal.accent_indigo.r(),
                                    pal.accent_indigo.g(),
                                    pal.accent_indigo.b(),
                                    if is_active { 68 } else { 40 },
                                )
                            } else if is_cursor && is_active {
                                Color32::from_rgba_unmultiplied(
                                    pal.accent_cyan.r(),
                                    pal.accent_cyan.g(),
                                    pal.accent_cyan.b(),
                                    26,
                                )
                            } else if idx % 2 == 1 {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 4)
                            } else {
                                Color32::TRANSPARENT
                            };

                            let row_stroke = if is_cursor && is_active {
                                Stroke::new(1.0_f32, pal.accent_cyan)
                            } else {
                                Stroke::NONE
                            };

                            let row_frame = egui::Frame::new()
                                .fill(row_bg)
                                .stroke(row_stroke)
                                .corner_radius(CornerRadius::same(4))
                                .inner_margin(egui::Margin::symmetric(6, 3))
                                .show(ui, |ui| {
                                    ui.set_width((ui.available_width() - 4.0).max(120.0));
                                    ui.horizontal(|ui| {
                                        let (ic, ic_col) = file_icon_and_color(
                                            item.is_dir,
                                            item.is_parent,
                                            &item.name,
                                            pal,
                                        );
                                        if is_selected {
                                            draw_icon(ui, Icon::Check, 13.0, pal.warn_fg);
                                        }
                                        draw_icon(ui, ic, 14.0, ic_col);

                                        if is_renaming {
                                            let pane_m = self.commander.pane_mut(side);
                                            let resp = ui.add(
                                                egui::TextEdit::singleline(&mut pane_m.rename_draft)
                                                    .desired_width(180.0),
                                            );
                                            if pane_m.rename_focus_requested {
                                                resp.request_focus();
                                                pane_m.rename_focus_requested = false;
                                            }
                                            if (resp.lost_focus()
                                                && ui.input(|i| i.key_pressed(Key::Enter)))
                                                || icon_button(
                                                    ui,
                                                    pal,
                                                    Icon::Check,
                                                    12.0,
                                                    "저장",
                                                    false,
                                                )
                                                .clicked()
                                            {
                                                let next = pane_m.rename_draft.trim().to_string();
                                                if !next.is_empty() && next != item.name {
                                                    actions.commit_rename =
                                                        Some((item.path.clone(), next));
                                                }
                                                pane_m.renaming_path = None;
                                            }
                                            if icon_button(ui, pal, Icon::X, 12.0, "취소", false)
                                                .clicked()
                                            {
                                                pane_m.renaming_path = None;
                                            }
                                        } else {
                                            let name_text = if item.is_parent {
                                                ".. (상위 폴더)".to_string()
                                            } else {
                                                item.name.clone()
                                            };
                                            let name_col = if is_selected {
                                                pal.warn_fg
                                            } else if item.is_dir {
                                                pal.accent_cyan
                                            } else {
                                                pal.text_primary
                                            };
                                            let mut rt =
                                                RichText::new(name_text).size(12.5).color(name_col);
                                            if is_selected || item.is_dir {
                                                rt = rt.strong();
                                            }
                                            ui.add(egui::Label::new(rt).truncate());
                                        }

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let size_txt = if item.is_parent {
                                                    "<UP>".to_string()
                                                } else if item.is_dir {
                                                    "<DIR>".to_string()
                                                } else {
                                                    format_bytes(item.size)
                                                };
                                                ui.label(
                                                    RichText::new(size_txt)
                                                        .monospace()
                                                        .size(11.0)
                                                        .color(pal.text_muted),
                                                );
                                            },
                                        );
                                    });
                                });

                            let row_rect = row_frame.response.rect;
                            actions.row_rects.push((idx, row_rect));

                            if is_cursor && self.commander.pane(side).scroll_to_cursor {
                                ui.scroll_to_rect(row_rect, None);
                                self.commander.pane_mut(side).scroll_to_cursor = false;
                            }

                            if !is_renaming {
                                let row_resp = ui.interact(
                                    row_rect,
                                    ui.id().with(("cmd_row", side as u8, idx)),
                                    Sense::click(),
                                );
                                if row_resp.double_clicked() {
                                    row_double_clicked = Some(idx);
                                } else if row_resp.clicked() {
                                    let mods = ui.ctx().input(|i| i.modifiers);
                                    row_clicked =
                                        Some((idx, mods.ctrl || mods.command, mods.shift));
                                }
                            }
                        }

                        if let Some((idx, ctrl, shift)) = row_clicked {
                            actions.activate = true;
                            self.commander
                                .pane_mut(side)
                                .click_row(idx, ctrl, shift, visible);
                        }
                        if let Some(idx) = row_double_clicked {
                            actions.activate = true;
                            if let Some(item) = visible.get(idx) {
                                if item.is_dir || item.is_parent {
                                    actions.nav_dir = Some(item.path.clone());
                                } else {
                                    actions.transfer_items = Some(vec![TransferSourceItem {
                                        path: item.path.clone(),
                                        name: item.name.clone(),
                                        is_dir: false,
                                    }]);
                                }
                            }
                        }
                    });

                // Pane Footer
                ui.add_space(4.0);
                let total_non_parent = visible.iter().filter(|i| !i.is_parent).count();
                let (sel_cnt, sel_bytes) = self.commander.pane(side).selected_stats(visible);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if sel_cnt > 0 {
                            format!(
                                "총 {total_non_parent}개 · 선택 {sel_cnt}개 ({})",
                                format_bytes(sel_bytes)
                            )
                        } else {
                            format!("총 {total_non_parent}개")
                        })
                        .monospace()
                        .size(11.0)
                        .color(if sel_cnt > 0 {
                            pal.warn_fg
                        } else {
                            pal.text_muted
                        }),
                    );
                });
            });

        actions.pane_rect = Some(frame_resp.response.rect);
        actions
    }

    #[allow(clippy::too_many_arguments)]
    fn process_drag_interactions(
        &mut self,
        ctx: &egui::Context,
        pal: &ThemePalette,
        connected: bool,
        left_visible: &[CommanderItem],
        right_visible: &[CommanderItem],
        left_actions: &PaneUiActions,
        right_actions: &PaneUiActions,
    ) {
        let pointer_pos = ctx.input(|i| i.pointer.interact_pos());
        let primary_pressed = ctx.input(|i| i.pointer.primary_pressed());
        let primary_down = ctx.input(|i| i.pointer.primary_down());
        let primary_released = ctx.input(|i| i.pointer.primary_released());
        let ctrl_held = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);

        // Start drag on primary press inside either pane's list area
        if primary_pressed {
            if let Some(pos) = pointer_pos {
                for (side, acts, vis) in [
                    (PaneSide::Left, left_actions, left_visible),
                    (PaneSide::Right, right_actions, right_visible),
                ] {
                    if side == PaneSide::Right && !connected {
                        continue;
                    }
                    let Some(clip) = acts.list_clip_rect else {
                        continue;
                    };
                    if !clip.contains(pos) {
                        continue;
                    }
                    self.commander.active_pane = side;
                    let hit_row = acts
                        .row_rects
                        .iter()
                        .find(|(_, r)| r.contains(pos))
                        .and_then(|(idx, _)| vis.get(*idx));

                    let hit_selected = hit_row
                        .map(|it| {
                            !it.is_parent && self.commander.pane(side).selected.contains(&it.path)
                        })
                        .unwrap_or(false);

                    if hit_selected && connected {
                        let items = self.commander.pane(side).action_targets(vis);
                        if !items.is_empty() {
                            self.commander.cross_drag = Some(CrossPaneDrag {
                                source: side,
                                items,
                                origin: pos,
                                active: false,
                            });
                            break;
                        }
                    }

                    let started_item =
                        hit_row
                            .filter(|it| !it.is_parent)
                            .map(|it| TransferSourceItem {
                                path: it.path.clone(),
                                name: it.name.clone(),
                                is_dir: it.is_dir,
                            });
                    self.commander.marquee = Some(MarqueeDrag {
                        side,
                        origin: pos,
                        current: pos,
                        additive: ctrl_held,
                        base_selected: self.commander.pane(side).selected.clone(),
                        started_on_item: started_item,
                        active: false,
                    });
                    break;
                }
            }
        }

        // Update active MarqueeDrag (or promote to CrossPaneDrag if dragged into opposite pane)
        if primary_down {
            if let Some(pos) = pointer_pos {
                let mut promote_to_cross: Option<CrossPaneDrag> = None;
                let mut marquee_apply: Option<(
                    PaneSide,
                    Rect,
                    bool,
                    std::collections::BTreeSet<String>,
                )> = None;
                if let Some(ref mut m) = self.commander.marquee {
                    m.current = pos;
                    if !m.active && m.origin.distance(pos) > 5.0 {
                        m.active = true;
                    }
                    if m.active {
                        let opp_rect = match m.side.opposite() {
                            PaneSide::Left => self.commander.left_pane_rect,
                            PaneSide::Right => self.commander.right_pane_rect,
                        };
                        if connected
                            && opp_rect.map(|r| r.contains(pos)).unwrap_or(false)
                            && m.started_on_item.is_some()
                        {
                            if let Some(it) = m.started_on_item.clone() {
                                promote_to_cross = Some(CrossPaneDrag {
                                    source: m.side,
                                    items: vec![it],
                                    origin: m.origin,
                                    active: true,
                                });
                            }
                        } else {
                            let sel_rect = Rect::from_two_pos(m.origin, m.current);
                            marquee_apply =
                                Some((m.side, sel_rect, m.additive, m.base_selected.clone()));
                        }
                    }
                }
                if let Some((m_side, sel_rect, additive, base_sel)) = marquee_apply {
                    let (acts, vis) = match m_side {
                        PaneSide::Left => (left_actions, left_visible),
                        PaneSide::Right => (right_actions, right_visible),
                    };
                    self.commander.pane_mut(m_side).apply_marquee_rect(
                        sel_rect,
                        &acts.row_rects,
                        vis,
                        additive,
                        &base_sel,
                    );
                    if let Some(clip) = acts.list_clip_rect {
                        let clipped = sel_rect.intersect(clip);
                        if clipped.width() > 1.0 && clipped.height() > 1.0 {
                            let painter = ctx.layer_painter(LayerId::new(
                                Order::Foreground,
                                Id::new("commander_marquee"),
                            ));
                            painter.rect_filled(
                                clipped,
                                CornerRadius::same(2),
                                Color32::from_rgba_unmultiplied(
                                    pal.accent_cyan.r(),
                                    pal.accent_cyan.g(),
                                    pal.accent_cyan.b(),
                                    42,
                                ),
                            );
                            painter.rect_stroke(
                                clipped,
                                CornerRadius::same(2),
                                Stroke::new(1.5_f32, pal.accent_cyan),
                                StrokeKind::Inside,
                            );
                        }
                    }
                }
                if let Some(cd) = promote_to_cross {
                    self.commander.marquee = None;
                    self.commander.cross_drag = Some(cd);
                }

                // Update CrossPaneDrag visuals
                if let Some(ref mut cd) = self.commander.cross_drag {
                    if !cd.active && cd.origin.distance(pos) > 6.0 {
                        cd.active = true;
                    }
                    if cd.active {
                        let painter = ctx.layer_painter(LayerId::new(
                            Order::Foreground,
                            Id::new("commander_cross_drag"),
                        ));
                        let opp_side = cd.source.opposite();
                        let opp_rect = match opp_side {
                            PaneSide::Left => self.commander.left_pane_rect,
                            PaneSide::Right => self.commander.right_pane_rect,
                        };
                        if let Some(r) = opp_rect {
                            let hovered = r.contains(pos);
                            painter.rect_filled(
                                r,
                                CornerRadius::same(10),
                                Color32::from_rgba_unmultiplied(
                                    pal.accent_cyan.r(),
                                    pal.accent_cyan.g(),
                                    pal.accent_cyan.b(),
                                    if hovered { 48 } else { 22 },
                                ),
                            );
                            painter.rect_stroke(
                                r.shrink(2.0),
                                CornerRadius::same(10),
                                Stroke::new(2.0_f32, pal.accent_cyan),
                                StrokeKind::Inside,
                            );
                            let label = match cd.source {
                                PaneSide::Left => {
                                    format!("여기에 놓아 원격으로 전송 ({}개) →", cd.items.len())
                                }
                                PaneSide::Right => {
                                    format!("← 여기에 놓아 로컬로 내려받기 ({}개)", cd.items.len())
                                }
                            };
                            painter.text(
                                r.center(),
                                Align2::CENTER_CENTER,
                                label,
                                FontId::new(15.0, semibold_family()),
                                Color32::WHITE,
                            );
                        }

                        // Floating drag badge near cursor
                        let badge_rect = Rect::from_min_size(
                            pos + Vec2::new(14.0, 14.0),
                            Vec2::new(132.0, 26.0),
                        );
                        painter.rect_filled(badge_rect, CornerRadius::same(6), pal.accent_indigo);
                        painter.text(
                            badge_rect.center(),
                            Align2::CENTER_CENTER,
                            format!("{}개 항목 이동", cd.items.len()),
                            FontId::new(12.0, semibold_family()),
                            Color32::WHITE,
                        );
                    }
                }
            }
        }

        // Release drag
        if primary_released {
            if let Some(cd) = self.commander.cross_drag.take() {
                if cd.active {
                    if let Some(pos) = pointer_pos {
                        let opp_rect = match cd.source.opposite() {
                            PaneSide::Left => self.commander.left_pane_rect,
                            PaneSide::Right => self.commander.right_pane_rect,
                        };
                        if opp_rect.map(|r| r.contains(pos)).unwrap_or(false) {
                            self.start_transfer_from(cd.source, Some(cd.items), connected);
                        }
                    }
                }
            }
            self.commander.marquee = None;
        }
    }

    fn handle_commander_shortcuts(&mut self, ctx: &egui::Context, connected: bool) {
        if self.command_palette.open {
            return;
        }

        // Escape always cancels modals/inline edits/selection
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.commander.pending_delete.is_some() {
                self.commander.pending_delete = None;
                return;
            }
            let side = self.commander.active_pane;
            {
                let pane = self.commander.pane_mut(side);
                if pane.renaming_path.is_some() {
                    pane.renaming_path = None;
                    return;
                }
                if pane.mkdir_open {
                    pane.mkdir_open = false;
                    pane.mkdir_draft.clear();
                    return;
                }
            }
            self.commander.marquee = None;
            self.commander.cross_drag = None;
            self.commander.pane_mut(side).clear_selection();
            return;
        }

        if ctx.wants_keyboard_input() {
            return;
        }

        // Enter confirms pending delete banner
        if self.commander.pending_delete.is_some()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
        {
            self.execute_pending_delete();
            return;
        }

        // Tab switches active pane (consume before egui focus traversal)
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
            self.commander.active_pane = self.commander.active_pane.opposite();
            return;
        }

        let side = self.commander.active_pane;
        if side == PaneSide::Right && !connected {
            return;
        }
        let visible = self.commander.pane(side).visible_items();
        let shift = ctx.input(|i| i.modifiers.shift);

        if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::ArrowUp)
                || i.consume_key(Modifiers::SHIFT, Key::ArrowUp)
        }) {
            self.commander
                .pane_mut(side)
                .move_cursor(-1, shift, &visible);
        } else if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::ArrowDown)
                || i.consume_key(Modifiers::SHIFT, Key::ArrowDown)
        }) {
            self.commander
                .pane_mut(side)
                .move_cursor(1, shift, &visible);
        } else if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::PageUp)
                || i.consume_key(Modifiers::SHIFT, Key::PageUp)
        }) {
            self.commander
                .pane_mut(side)
                .move_cursor(-10, shift, &visible);
        } else if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::PageDown)
                || i.consume_key(Modifiers::SHIFT, Key::PageDown)
        }) {
            self.commander
                .pane_mut(side)
                .move_cursor(10, shift, &visible);
        } else if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Home) || i.consume_key(Modifiers::SHIFT, Key::Home)
        }) {
            self.commander
                .pane_mut(side)
                .jump_cursor(0, shift, &visible);
        } else if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::End) || i.consume_key(Modifiers::SHIFT, Key::End)
        }) {
            let last = visible.len().saturating_sub(1);
            self.commander
                .pane_mut(side)
                .jump_cursor(last, shift, &visible);
        } else if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Space)
                || i.consume_key(Modifiers::NONE, Key::Insert)
        }) {
            self.commander
                .pane_mut(side)
                .toggle_cursor_selection_and_advance(&visible);
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
            self.commander.pane_mut(side).select_all(&visible);
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            let idx = self.commander.pane(side).cursor_idx;
            if let Some(item) = visible.get(idx) {
                if item.is_dir || item.is_parent {
                    let target = item.path.clone();
                    match side {
                        PaneSide::Left => self.trigger_load_local_dir(Some(target)),
                        PaneSide::Right => self.trigger_load_files(Some(target)),
                    }
                }
            }
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace)) {
            if let Some(parent) = self.commander.pane(side).parent_dir.clone() {
                match side {
                    PaneSide::Left => self.trigger_load_local_dir(Some(parent)),
                    PaneSide::Right => self.trigger_load_files(Some(parent)),
                }
            }
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
            self.start_transfer_from(side, None, connected);
        } else if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::F2) || i.consume_key(Modifiers::NONE, Key::F6)
        }) {
            self.begin_rename_active();
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F7)) {
            self.begin_mkdir_active();
        } else if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::F8) || i.consume_key(Modifiers::NONE, Key::Delete)
        }) {
            self.request_delete_active();
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::R)) {
            self.refresh_both_panes(connected);
        }
    }

    fn render_dos_fkey_bar(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, connected: bool) {
        egui::Frame::new()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border_subtle))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                    let fkey = |ui: &mut egui::Ui, key: &str, label: &str, accent: bool| -> bool {
                        let fill = if accent {
                            pal.accent_indigo
                        } else {
                            pal.bg_card
                        };
                        let btn = egui::Button::new(
                            RichText::new(format!("{key} {label}"))
                                .monospace()
                                .size(11.5)
                                .color(if accent {
                                    Color32::WHITE
                                } else {
                                    pal.text_primary
                                }),
                        )
                        .fill(fill)
                        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                        .corner_radius(CornerRadius::same(5));
                        ui.add(btn).clicked()
                    };

                    if fkey(ui, "Tab", "패널전환", false) {
                        self.commander.active_pane = self.commander.active_pane.opposite();
                    }
                    if fkey(ui, "Space", "선택", false) {
                        let side = self.commander.active_pane;
                        let vis = self.commander.pane(side).visible_items();
                        self.commander
                            .pane_mut(side)
                            .toggle_cursor_selection_and_advance(&vis);
                    }
                    if fkey(ui, "F2", "이름변경", false) {
                        self.begin_rename_active();
                    }
                    if fkey(ui, "F5", "복사/전송", true) {
                        let side = self.commander.active_pane;
                        self.start_transfer_from(side, None, connected);
                    }
                    if fkey(ui, "F7", "새폴더", false) {
                        self.begin_mkdir_active();
                    }
                    if fkey(ui, "F8", "삭제", false) {
                        self.request_delete_active();
                    }
                    if fkey(ui, "Ctrl+A", "전체선택", false) {
                        let side = self.commander.active_pane;
                        let vis = self.commander.pane(side).visible_items();
                        self.commander.pane_mut(side).select_all(&vis);
                    }
                    if fkey(ui, "Ctrl+R", "새로고침", false) {
                        self.refresh_both_panes(connected);
                    }
                });
            });
    }

    fn refresh_both_panes(&mut self, connected: bool) {
        self.trigger_load_local_dir(None);
        if connected {
            let cur = self.commander.right.current_dir.clone();
            self.trigger_load_files(if cur.is_empty() { None } else { Some(cur) });
        }
    }

    fn begin_rename_active(&mut self) {
        let side = self.commander.active_pane;
        let vis = self.commander.pane(side).visible_items();
        let idx = self.commander.pane(side).cursor_idx;
        if let Some(item) = vis.get(idx) {
            if !item.is_parent {
                let pane = self.commander.pane_mut(side);
                pane.renaming_path = Some(item.path.clone());
                pane.rename_draft = item.name.clone();
                pane.rename_focus_requested = true;
            }
        }
    }

    fn begin_mkdir_active(&mut self) {
        let side = self.commander.active_pane;
        let pane = self.commander.pane_mut(side);
        pane.mkdir_open = true;
        pane.mkdir_draft.clear();
        pane.mkdir_focus_requested = true;
    }

    fn request_delete_active(&mut self) {
        let side = self.commander.active_pane;
        let vis = self.commander.pane(side).visible_items();
        let targets = self.commander.pane(side).action_targets(&vis);
        if targets.is_empty() {
            self.push_toast(ToastKind::Warning, "삭제할 항목을 선택하세요.");
            return;
        }
        let summary_label = if targets.len() == 1 {
            format!("'{}'", targets[0].name)
        } else {
            format!("'{}' 외 {}개", targets[0].name, targets.len() - 1)
        };
        let paths = targets.into_iter().map(|t| t.path).collect();
        self.commander.pending_delete = Some(PendingDelete {
            side,
            paths,
            summary_label,
        });
    }

    fn execute_pending_delete(&mut self) {
        let Some(del) = self.commander.pending_delete.take() else {
            return;
        };
        match del.side {
            PaneSide::Left => {
                let dir = self.commander.left.current_dir.clone();
                self.trigger_local_delete(del.paths, dir);
            }
            PaneSide::Right => {
                let dir = self.commander.right.current_dir.clone();
                self.trigger_remote_delete_batch(del.paths, dir);
            }
        }
    }

    fn start_transfer_from(
        &mut self,
        source: PaneSide,
        explicit_items: Option<Vec<TransferSourceItem>>,
        connected: bool,
    ) {
        if !connected {
            self.push_toast(ToastKind::Warning, "원격 호스트에 먼저 연결하세요.");
            return;
        }
        let items = match explicit_items {
            Some(v) => v,
            None => {
                let vis = self.commander.pane(source).visible_items();
                self.commander.pane(source).action_targets(&vis)
            }
        };
        if items.is_empty() {
            self.push_toast(ToastKind::Warning, "전송할 파일이나 폴더를 선택하세요.");
            return;
        }

        match source {
            PaneSide::Left => {
                let dest = self.commander.right.current_dir.clone();
                if dest.is_empty() {
                    self.push_toast(ToastKind::Warning, "원격 폴더가 아직 열리지 않았습니다.");
                    return;
                }
                self.trigger_transfer_local_to_remote(items, dest);
            }
            PaneSide::Right => {
                let dest = self.commander.left.current_dir.clone();
                if dest.is_empty() {
                    self.push_toast(ToastKind::Warning, "로컬 폴더가 아직 열리지 않았습니다.");
                    return;
                }
                self.trigger_transfer_remote_to_local(items, PathBuf::from(dest));
            }
        }
    }
}
