use std::path::PathBuf;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Id, Key, LayerId, Layout, Margin,
    Modifiers, Order, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    Vec2,
};

use super::file_commander::{
    CommanderItem, CrossPaneDrag, MarqueeDrag, PaneSide, PendingDelete, TransferDirection,
    TransferSourceItem,
};
use super::icons::{draw_icon, os_icon, paint_icon, Icon};
use super::theme::{semibold_family, ThemeMode, ThemePalette};
use super::viewer::ViewerPhase;
use super::widgets::{
    pill_badge, primary_cta_button, secondary_button, soft_danger_button, ToastKind,
};
use super::{
    build_breadcrumbs, display_path_label, format_bytes, longest_matching_root, ActiveTab,
    FileSortMode, LinkAnythingApp,
};

const ROW_HEIGHT: f32 = 24.0;
const RENAME_ROW_HEIGHT: f32 = 30.0;
const SIZE_COL_WIDTH: f32 = 68.0;
const SCROLLBAR_CLEARANCE: f32 = 14.0;

const FKEY_SPECS: &[(&str, &str, bool)] = &[
    ("Tab", "패널전환", false),
    ("Space", "선택", false),
    ("F2", "이름변경", false),
    ("F5", "복사/전송", true),
    ("F7", "새폴더", false),
    ("F8", "삭제", false),
    ("Ctrl+A", "전체선택", false),
    ("Ctrl+R", "새로고침", false),
];

fn commander_text_id(side: PaneSide, kind: &str) -> Id {
    Id::new(("commander_text_edit", side as u8, kind))
}

fn focused_commander_text_edit(ctx: &egui::Context) -> Option<Id> {
    let focused = ctx.memory(|m| m.focused())?;
    for side in [PaneSide::Left, PaneSide::Right] {
        for kind in ["search", "mkdir", "rename"] {
            let id = commander_text_id(side, kind);
            if focused == id {
                return Some(id);
            }
        }
    }
    None
}

fn is_commander_search_focused(ctx: &egui::Context) -> bool {
    let Some(focused) = ctx.memory(|m| m.focused()) else {
        return false;
    };
    focused == commander_text_id(PaneSide::Left, "search")
        || focused == commander_text_id(PaneSide::Right, "search")
}

fn commander_search_prev_focus_key() -> Id {
    Id::new("commander_search_focused_prev")
}

fn pointer_over_foreground_overlay(
    ctx: &egui::Context,
    command_palette_open: bool,
    pos: Option<Pos2>,
) -> bool {
    command_palette_open
        || pos.is_some_and(|p| {
            ctx.layer_id_at(p)
                .is_some_and(|lid| lid.order >= Order::Foreground)
        })
}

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
    list_content_rect: Option<Rect>,
    pane_rect: Option<Rect>,
}

fn measure_fkey_button_size(ui: &Ui, key: &str, label: &str) -> Vec2 {
    let key_font = FontId::new(11.0, FontFamily::Monospace);
    let lbl_font = FontId::new(11.5, FontFamily::Proportional);
    let key_w = ui
        .painter()
        .layout_no_wrap(key.to_string(), key_font, Color32::WHITE)
        .size()
        .x;
    let lbl_w = ui
        .painter()
        .layout_no_wrap(label.to_string(), lbl_font, Color32::WHITE)
        .size()
        .x;
    Vec2::new((key_w + lbl_w + 22.0).ceil(), 24.0)
}

fn layout_fkey_rows(ui: &Ui, inner_w: f32) -> Vec<Vec<usize>> {
    let max_w = inner_w.max(120.0);
    let h_gap = 6.0_f32;
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut cur_x = 0.0_f32;

    for (idx, &(key, label, _)) in FKEY_SPECS.iter().enumerate() {
        let w = measure_fkey_button_size(ui, key, label).x;
        if !current.is_empty() && cur_x + h_gap + w > max_w {
            rows.push(std::mem::take(&mut current));
            current.push(idx);
            cur_x = w;
        } else {
            if !current.is_empty() {
                cur_x += h_gap;
            }
            current.push(idx);
            cur_x += w;
        }
    }
    if !current.is_empty() {
        rows.push(current);
    }
    rows
}

fn compute_fkey_bar_height(ui: &Ui, total_w: f32) -> f32 {
    let inner_w = (total_w - 16.0).max(120.0);
    let v_gap = 4.0_f32;
    let row_h = 24.0_f32;
    let rows = layout_fkey_rows(ui, inner_w).len().max(1);
    rows as f32 * row_h + (rows - 1) as f32 * v_gap + 12.0
}

fn truncate_segment_label(seg: &str, max_chars: usize) -> String {
    let count = seg.chars().count();
    if count <= max_chars || max_chars < 4 {
        return seg.to_string();
    }
    let mut out: String = seg.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn paint_centered_overlay_pill(
    painter: &egui::Painter,
    center: Pos2,
    text: &str,
    font: FontId,
    pal: &ThemePalette,
) {
    let galley = painter.layout_no_wrap(text.to_string(), font, Color32::WHITE);
    let pill_size = galley.size() + Vec2::new(28.0, 16.0);
    let pill_rect = Rect::from_center_size(center, pill_size);
    painter.rect(
        pill_rect,
        CornerRadius::same(8),
        Color32::from_rgba_unmultiplied(15, 23, 42, 224),
        Stroke::new(1.2_f32, pal.accent_cyan),
        StrokeKind::Inside,
    );
    let text_pos = pill_rect.center() - galley.size() * 0.5;
    painter.galley(text_pos, galley, Color32::WHITE);
}

fn fkey_button(ui: &mut Ui, pal: &ThemePalette, key: &str, label: &str, accent: bool) -> Response {
    let size = measure_fkey_button_size(ui, key, label);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if accent {
            if resp.hovered() || resp.is_pointer_button_down_on() {
                pal.accent_indigo_hover
            } else {
                pal.accent_indigo
            }
        } else if resp.hovered() || resp.is_pointer_button_down_on() {
            pal.bg_hover
        } else {
            pal.bg_card
        };
        let border = if accent {
            pal.accent_indigo_hover
        } else if resp.hovered() {
            pal.border_strong
        } else {
            pal.border_subtle
        };
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(5), fill);
        painter.rect_stroke(
            rect,
            CornerRadius::same(5),
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );

        let key_col = if accent {
            Color32::WHITE
        } else {
            pal.accent_cyan
        };
        let lbl_col = if accent {
            Color32::WHITE
        } else {
            pal.text_primary
        };
        let key_galley = painter.layout_no_wrap(
            key.to_string(),
            FontId::new(11.0, FontFamily::Monospace),
            key_col,
        );
        let lbl_galley = painter.layout_no_wrap(
            label.to_string(),
            FontId::new(11.5, FontFamily::Proportional),
            lbl_col,
        );
        let content_w = key_galley.size().x + 5.0 + lbl_galley.size().x;
        let start_x = rect.center().x - content_w * 0.5;
        let key_y = rect.center().y - key_galley.size().y * 0.5;
        let lbl_y = rect.center().y - lbl_galley.size().y * 0.5;
        let key_w = key_galley.size().x;
        painter.galley(Pos2::new(start_x, key_y), key_galley, key_col);
        painter.galley(Pos2::new(start_x + key_w + 5.0, lbl_y), lbl_galley, lbl_col);
    }
    resp
}

#[allow(clippy::too_many_arguments)]
fn gutter_action_button(
    ui: &mut Ui,
    pal: &ThemePalette,
    icon: Icon,
    icon_size: f32,
    btn_size: Vec2,
    active_fill: Option<Color32>,
    enabled: bool,
    tooltip: &str,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(btn_size, sense);
    if ui.is_rect_visible(rect) {
        let (fill, fg, border) = if !enabled {
            (
                pal.bg_card,
                pal.text_muted.linear_multiply(0.55),
                pal.border_subtle,
            )
        } else if let Some(accent) = active_fill {
            let bg = if resp.hovered() {
                accent.linear_multiply(1.1)
            } else {
                accent
            };
            (bg, Color32::WHITE, accent)
        } else {
            let bg = if resp.hovered() {
                pal.bg_hover
            } else {
                pal.bg_elevated
            };
            let bdr = if resp.hovered() {
                pal.accent_cyan
            } else {
                pal.border_strong
            };
            (bg, pal.text_primary, bdr)
        };

        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(8), fill);
        painter.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
        paint_icon(painter, icon_rect, icon, fg);
    }
    resp.on_hover_text(tooltip)
}

fn compact_pill_badge(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    let font = FontId::new(10.5, semibold_family());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let size = Vec2::new((galley.size().x + 14.0).ceil(), 20.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(99),
            bg,
            Stroke::new(1.0_f32, fg.linear_multiply(0.35)),
            StrokeKind::Inside,
        );
        let text_pos = rect.center() - galley.size() * 0.5;
        painter.galley(text_pos, galley, fg);
    }
    resp
}

fn compact_icon_button(
    ui: &mut Ui,
    pal: &ThemePalette,
    icon: Icon,
    icon_size: f32,
    box_size: f32,
    tooltip: &str,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(box_size), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() || resp.is_pointer_button_down_on() {
            pal.bg_hover
        } else {
            Color32::TRANSPARENT
        };
        let fg = if resp.hovered() {
            pal.text_primary
        } else {
            pal.text_secondary
        };
        ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
        paint_icon(ui.painter(), icon_rect, icon, fg);
    }
    resp.on_hover_text(tooltip)
}

const SORT_OPTIONS: &[(FileSortMode, &str)] = &[
    (FileSortMode::Name, "이름"),
    (FileSortMode::Size, "크기"),
    (FileSortMode::Modified, "날짜"),
];

fn measure_sort_control_width(ui: &Ui) -> f32 {
    let font = FontId::new(11.5, semibold_family());
    let mut total = 6.0_f32; // 3px left + 3px right outer padding
    for (idx, &(_, label)) in SORT_OPTIONS.iter().enumerate() {
        if idx > 0 {
            total += 3.0;
        }
        let tw = ui
            .painter()
            .layout_no_wrap(label.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x;
        total += (tw + 14.0).ceil();
    }
    total.ceil()
}

fn render_commander_sort_control(
    ui: &mut Ui,
    pal: &ThemePalette,
    id_salt: &str,
    sort_rect: Rect,
    current: &mut FileSortMode,
) -> bool {
    let mut changed = false;
    ui.painter().rect(
        sort_rect,
        CornerRadius::same(8),
        pal.bg_input,
        Stroke::new(1.0_f32, pal.border_subtle),
        StrokeKind::Inside,
    );
    let inner = sort_rect.shrink(3.0);
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(id_salt)
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.set_clip_rect(child.clip_rect().intersect(inner));
    child.spacing_mut().item_spacing.x = 3.0;

    let font = FontId::new(11.5, semibold_family());
    let btn_h = inner.height().max(18.0);
    for &(val, label) in SORT_OPTIONS {
        let active = *current == val;
        let text_col = if active {
            Color32::WHITE
        } else {
            pal.text_secondary
        };
        let galley = child
            .painter()
            .layout_no_wrap(label.to_string(), font.clone(), text_col);
        let btn_w = (galley.size().x + 14.0).ceil();
        let (btn_rect, resp) = child.allocate_exact_size(Vec2::new(btn_w, btn_h), Sense::click());
        if child.is_rect_visible(btn_rect) {
            let fill = if active {
                pal.accent_indigo
            } else if resp.hovered() {
                pal.bg_hover
            } else {
                Color32::TRANSPARENT
            };
            if fill != Color32::TRANSPARENT {
                child
                    .painter()
                    .rect_filled(btn_rect, CornerRadius::same(6), fill);
            }
            let text_pos = btn_rect.center() - galley.size() * 0.5;
            child.painter().galley(text_pos, galley, text_col);
        }
        if resp.clicked() && !active {
            *current = val;
            changed = true;
        }
    }
    changed
}

impl LinkAnythingApp {
    pub(super) fn render_files_tab(&mut self, ui: &mut Ui, pal: &ThemePalette) {
        // Keep clicks and rubber-band drag selection from accidentally selecting static text labels.
        ui.style_mut().interaction.selectable_labels = false;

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

        let full_w = ui.available_width().max(320.0);

        // 1. Compact Header Bar (right-first so refresh CTA never collides with subtitle)
        let mut refresh_both_clicked = false;
        ui.allocate_ui_with_layout(
            Vec2::new(full_w, 32.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                if secondary_button(ui, pal, Some(Icon::Refresh), "양쪽 새로고침").clicked() {
                    refresh_both_clicked = true;
                }
                let rem_w = ui.available_width().max(0.0);
                if rem_w > 4.0 {
                    ui.allocate_ui_with_layout(
                        Vec2::new(rem_w, 32.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            draw_icon(ui, Icon::Folder, 18.0, pal.accent_indigo);
                            ui.add(
                                egui::Label::new(
                                    RichText::new("파일 커맨더")
                                        .font(FontId::new(15.5, semibold_family()))
                                        .color(pal.text_primary),
                                )
                                .selectable(false),
                            );
                            if ui.available_width() > 90.0 {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(
                                            "왼쪽: 내 호스트 · 오른쪽: 접속 기기 · 드래그 / 단축키 양방향 전송",
                                        )
                                        .size(12.0)
                                        .color(pal.text_muted),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            }
                        },
                    );
                }
            },
        );
        if refresh_both_clicked {
            self.refresh_both_panes(connected);
        }

        ui.add_space(4.0);

        // 2. Active Transfer Progress Banner
        if let Some(prog) = self.commander.transfer.clone() {
            egui::Frame::new()
                .fill(pal.bg_card)
                .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                .corner_radius(10)
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    let banner_w = ui.available_width().max(120.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(banner_w, 22.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            let bytes_str = if prog.bytes_total > 0 {
                                format!(
                                    "{} / {}",
                                    format_bytes(prog.bytes_done),
                                    format_bytes(prog.bytes_total)
                                )
                            } else {
                                format_bytes(prog.bytes_done)
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{}/{} 파일 · {bytes_str}",
                                        prog.completed_files, prog.total_files
                                    ))
                                    .monospace()
                                    .size(11.5)
                                    .color(pal.text_secondary),
                                )
                                .selectable(false),
                            );
                            let rem_w = ui.available_width().max(0.0);
                            if rem_w > 4.0 {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(rem_w, 22.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        let dir_col = match prog.direction {
                                            TransferDirection::LocalToRemote => pal.accent_indigo,
                                            TransferDirection::RemoteToLocal => pal.accent_cyan,
                                        };
                                        pill_badge(
                                            ui,
                                            prog.direction.label(),
                                            Color32::WHITE,
                                            dir_col,
                                        );
                                        ui.spinner();
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&prog.current_item)
                                                    .size(12.0)
                                                    .color(pal.text_primary),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        );
                                    },
                                );
                            }
                        },
                    );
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
                            .desired_width(banner_w)
                            .desired_height(6.0)
                            .fill(pal.accent_cyan),
                    );
                });
            ui.add_space(4.0);
        }

        // 3. Pending Delete Confirmation Banner
        if let Some(del) = self.commander.pending_delete.clone() {
            let mut cancel_del = false;
            let mut confirm_del = false;
            egui::Frame::new()
                .fill(pal.warn_bg)
                .stroke(Stroke::new(1.0_f32, pal.warn_fg.linear_multiply(0.55)))
                .corner_radius(10)
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    let banner_w = ui.available_width().max(120.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(banner_w, 32.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            if secondary_button(ui, pal, None, "취소 (Esc)").clicked() {
                                cancel_del = true;
                            }
                            if soft_danger_button(ui, pal, Some(Icon::Trash), "삭제 확인 (Enter)")
                                .clicked()
                            {
                                confirm_del = true;
                            }
                            let rem_w = ui.available_width().max(0.0);
                            if rem_w > 4.0 {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(rem_w, 32.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        draw_icon(ui, Icon::AlertTriangle, 16.0, pal.warn_fg);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!(
                                                    "[{}] {} 항목을 삭제하시겠습니까?",
                                                    del.side.label(),
                                                    del.summary_label
                                                ))
                                                .size(12.5)
                                                .color(pal.text_primary),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        );
                                    },
                                );
                            }
                        },
                    );
                });
            if cancel_del {
                self.commander.pending_delete = None;
            } else if confirm_del {
                self.execute_pending_delete();
            }
            ui.add_space(4.0);
        }

        // 4. Main Dual-Pane Body + Bottom DOS F-Key Bar (strictly decoupled geometry partitioning)
        let avail = ui.available_rect_before_wrap();
        let total_w = avail.width().max(320.0);
        let fkey_gap = 6.0_f32;
        let fkey_bar_h = compute_fkey_bar_height(ui, total_w);
        let body_h = (avail.height() - fkey_bar_h - fkey_gap).max(0.0);
        let combined_h = body_h + fkey_gap + fkey_bar_h;

        let (_, combined_rect) = ui.allocate_space(Vec2::new(total_w, combined_h));
        let body_rect = Rect::from_min_size(combined_rect.min, Vec2::new(total_w, body_h));
        let fkey_rect = Rect::from_min_size(
            Pos2::new(combined_rect.left(), body_rect.bottom() + fkey_gap),
            Vec2::new(total_w, fkey_bar_h),
        );

        let gap = if total_w < 680.0 { 6.0 } else { 8.0 };
        let gutter_w = if total_w < 680.0 { 44.0 } else { 52.0 };
        let pane_w = ((total_w - gutter_w - gap * 2.0) * 0.5).floor().max(120.0);

        let left_rect = Rect::from_min_size(body_rect.min, Vec2::new(pane_w, body_h));
        let gutter_rect = Rect::from_min_size(
            Pos2::new(left_rect.right() + gap, body_rect.top()),
            Vec2::new(gutter_w, body_h),
        );
        let right_x = gutter_rect.right() + gap;
        let right_w = (body_rect.right() - right_x).max(120.0);
        let right_rect = Rect::from_min_size(
            Pos2::new(right_x, body_rect.top()),
            Vec2::new(right_w, body_h),
        );

        let left_visible = self.commander.left.visible_items();
        let right_visible = self.commander.right.visible_items();

        let mut center_copy_l2r = false;
        let mut center_copy_r2l = false;
        let mut center_swap_pane = false;

        // LEFT PANE: Local Host (isolated child UI — never mutates outer cursor or min_rect)
        let left_actions = {
            let mut pane_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt("commander_left_pane")
                    .max_rect(left_rect)
                    .layout(Layout::top_down(Align::Min)),
            );
            pane_ui.set_clip_rect(pane_ui.clip_rect().intersect(left_rect));
            self.render_commander_pane(
                &mut pane_ui,
                pal,
                PaneSide::Left,
                "내 호스트 (로컬)",
                "내 호스트",
                link_protocol::OsKind::current_host(),
                true,
                &left_visible,
                left_rect,
            )
        };

        // CENTER ACTION GUTTER (isolated child UI centered inside gutter_rect)
        {
            let mut gutter_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt("commander_center_gutter")
                    .max_rect(gutter_rect)
                    .layout(Layout::top_down(Align::Center)),
            );
            gutter_ui.set_clip_rect(gutter_ui.clip_rect().intersect(gutter_rect));
            let btn_w = (gutter_w - 6.0).clamp(36.0, 44.0);
            let transfer_btn_h = 36.0;
            let swap_btn_h = 30.0;
            let stack_h = transfer_btn_h * 2.0 + swap_btn_h + 8.0 + 12.0;
            let top_pad = ((body_h - stack_h) * 0.5).max(4.0);
            gutter_ui.add_space(top_pad);

            let can_l2r = connected
                && !self.commander.right.current_dir.is_empty()
                && self.commander.transfer.is_none();
            let l2r_fill = if self.commander.active_pane == PaneSide::Left && can_l2r {
                Some(pal.accent_indigo)
            } else {
                None
            };
            let l2r_tip = if !connected {
                "원격 기기에 연결되면 원격으로 전송할 수 있습니다"
            } else {
                "선택 항목을 원격 기기로 전송 (F5)"
            };
            if gutter_action_button(
                &mut gutter_ui,
                pal,
                Icon::ArrowRight,
                17.0,
                Vec2::new(btn_w, transfer_btn_h),
                l2r_fill,
                can_l2r,
                l2r_tip,
            )
            .clicked()
            {
                center_copy_l2r = true;
            }

            gutter_ui.add_space(8.0);

            let can_r2l = connected
                && !self.commander.left.current_dir.is_empty()
                && self.commander.transfer.is_none();
            let r2l_fill = if self.commander.active_pane == PaneSide::Right && can_r2l {
                Some(pal.accent_cyan)
            } else {
                None
            };
            let r2l_tip = if !connected {
                "원격 기기에 연결되면 내 호스트로 내려받을 수 있습니다"
            } else {
                "선택 항목을 내 호스트로 내려받기 (F5)"
            };
            if gutter_action_button(
                &mut gutter_ui,
                pal,
                Icon::ArrowLeft,
                17.0,
                Vec2::new(btn_w, transfer_btn_h),
                r2l_fill,
                can_r2l,
                r2l_tip,
            )
            .clicked()
            {
                center_copy_r2l = true;
            }

            gutter_ui.add_space(12.0);

            if gutter_action_button(
                &mut gutter_ui,
                pal,
                Icon::SwapHorizontal,
                15.0,
                Vec2::new(btn_w, swap_btn_h),
                None,
                true,
                "활성 패널 전환 (Tab)",
            )
            .clicked()
            {
                center_swap_pane = true;
            }
        }

        // RIGHT PANE: Connected Remote Device (isolated child UI)
        let (r_title, r_compact_title, r_os) = remote_info
            .clone()
            .map(|(n, o)| (format!("접속 기기 · {n}"), format!("원격 · {n}"), o))
            .unwrap_or_else(|| {
                (
                    "접속 기기 (미연결)".to_string(),
                    "원격 (미연결)".to_string(),
                    link_protocol::OsKind::Other,
                )
            });
        let right_actions = {
            let mut pane_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt("commander_right_pane")
                    .max_rect(right_rect)
                    .layout(Layout::top_down(Align::Min)),
            );
            pane_ui.set_clip_rect(pane_ui.clip_rect().intersect(right_rect));
            self.render_commander_pane(
                &mut pane_ui,
                pal,
                PaneSide::Right,
                &r_title,
                &r_compact_title,
                r_os,
                connected,
                &right_visible,
                right_rect,
            )
        };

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

        // 5. Bottom Classic DOS Commander Function-Key Bar (isolated child UI at exact reserved rect)
        {
            let mut fkey_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt("commander_fkey_bar")
                    .max_rect(fkey_rect)
                    .layout(Layout::top_down(Align::Min)),
            );
            fkey_ui.set_clip_rect(fkey_ui.clip_rect().intersect(fkey_rect));
            self.render_dos_fkey_bar(&mut fkey_ui, pal, connected, fkey_rect);
        }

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
                paint_centered_overlay_pill(
                    &painter,
                    r_rect.center(),
                    "여기에 놓아 원격 폴더로 업로드",
                    FontId::new(14.5, semibold_family()),
                    pal,
                );
            }
        }

        // Remember whether a commander search input is focused at frame end so Escape on the
        // next frame (after egui's begin_pass clears focus) won't wipe file selection.
        // Also lock Tab focus-traversal while any commander TextEdit is focused so pressing
        // Tab never leaks focus onto random toolbar buttons.
        let focused_edit = focused_commander_text_edit(ui.ctx());
        if let Some(edit_id) = focused_edit {
            ui.ctx().memory_mut(|m| {
                m.set_focus_lock_filter(
                    edit_id,
                    egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: false,
                    },
                );
            });
        }
        let search_focused_now = is_commander_search_focused(ui.ctx());
        ui.ctx().data_mut(|d| {
            d.insert_temp(commander_search_prev_focus_key(), search_focused_now);
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_commander_pane(
        &mut self,
        ui: &mut Ui,
        pal: &ThemePalette,
        side: PaneSide,
        title: &str,
        compact_title: &str,
        os: link_protocol::OsKind,
        is_ready: bool,
        visible: &[CommanderItem],
        pane_rect: Rect,
    ) -> PaneUiActions {
        let mut actions = PaneUiActions {
            pane_rect: Some(pane_rect),
            ..Default::default()
        };
        let is_active = self.commander.active_pane == side;
        let border_stroke = if is_active {
            Stroke::new(1.8_f32, pal.accent_cyan)
        } else {
            Stroke::new(1.0_f32, pal.border_subtle)
        };

        // Click anywhere within an inactive pane activates it (unless blocked by a foreground modal/toast)
        let press_pos = ui.input(|i| i.pointer.interact_pos());
        if ui.input(|i| i.pointer.primary_pressed())
            && !pointer_over_foreground_overlay(ui.ctx(), self.command_palette.open, press_pos)
        {
            if let Some(pos) = press_pos {
                if pane_rect.contains(pos) {
                    actions.activate = true;
                }
            }
        }

        // Paint exact pane card container
        ui.painter().rect(
            pane_rect,
            CornerRadius::same(10),
            pal.bg_card,
            border_stroke,
            StrokeKind::Inside,
        );

        let inner_rect = pane_rect.shrink(10.0);
        if inner_rect.width() <= 4.0 || inner_rect.height() <= 4.0 {
            return actions;
        }
        let inner_w = inner_rect.width();

        // Reserve bottom footer BEFORE upper pane chrome & file list so footer can NEVER
        // overlap the column header, error banner, or root pills at small window heights.
        let footer_h = if is_ready { 22.0_f32 } else { 0.0_f32 };
        let footer_gap = if is_ready { 4.0_f32 } else { 0.0_f32 };
        let footer_top = (inner_rect.bottom() - footer_h).max(inner_rect.top());
        let footer_rect = Rect::from_min_max(
            Pos2::new(inner_rect.left(), footer_top),
            Pos2::new(inner_rect.right(), inner_rect.bottom()),
        );
        let upper_bottom = (footer_rect.top() - footer_gap).max(inner_rect.top());
        let upper_rect =
            Rect::from_min_max(inner_rect.min, Pos2::new(inner_rect.right(), upper_bottom));

        {
            let mut upper_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt(("commander_pane_upper", side as u8))
                    .max_rect(upper_rect)
                    .layout(Layout::top_down(Align::Min)),
            );
            upper_ui.set_clip_rect(upper_ui.clip_rect().intersect(upper_rect));
            upper_ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
            let ui = &mut upper_ui;

            // A. Pane Header (right-first so controls & badges never collide with long hostnames)
            let (_, hdr_rect) = ui.allocate_space(Vec2::new(inner_w, 26.0));
            {
                let mut hdr_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("commander_pane_hdr", side as u8))
                        .max_rect(hdr_rect)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                hdr_ui.set_clip_rect(hdr_ui.clip_rect().intersect(hdr_rect));
                hdr_ui.spacing_mut().item_spacing.x = 4.0;

                if is_ready {
                    if compact_icon_button(&mut hdr_ui, pal, Icon::Refresh, 14.0, 24.0, "새로고침")
                        .clicked()
                    {
                        actions.activate = true;
                        actions.refresh = true;
                    }
                    if let Some(parent) = self.commander.pane(side).parent_dir.clone() {
                        if compact_icon_button(
                            &mut hdr_ui,
                            pal,
                            Icon::ArrowUp,
                            14.0,
                            24.0,
                            "상위 폴더 (Backspace)",
                        )
                        .clicked()
                        {
                            actions.activate = true;
                            actions.nav_dir = Some(parent);
                        }
                    }
                }

                if side == PaneSide::Right && is_ready {
                    let writable = self.commander.right.writable;
                    let wide = inner_w >= 340.0;
                    if writable {
                        compact_pill_badge(
                            &mut hdr_ui,
                            if wide { "쓰기 허용" } else { "쓰기" },
                            pal.ok_fg,
                            pal.ok_bg,
                        );
                    } else {
                        compact_pill_badge(
                            &mut hdr_ui,
                            if wide { "읽기 전용" } else { "읽기" },
                            pal.warn_fg,
                            pal.warn_bg,
                        )
                        .on_hover_text(
                            "원격 호스트 [호스트] 탭에서 '파일 쓰기/업로드 허용'을 켜면 업로드·이름변경·삭제가 가능합니다.",
                        );
                    }
                }

                if is_active {
                    compact_pill_badge(
                        &mut hdr_ui,
                        if inner_w >= 320.0 { "ACTIVE" } else { "활성" },
                        pal.accent_cyan,
                        Color32::from_rgba_unmultiplied(
                            pal.accent_cyan.r(),
                            pal.accent_cyan.g(),
                            pal.accent_cyan.b(),
                            32,
                        ),
                    );
                }

                let title_w = hdr_ui.available_width().max(0.0);
                if title_w > 4.0 {
                    let display_title = if inner_w < 320.0 {
                        compact_title
                    } else {
                        title
                    };
                    hdr_ui.allocate_ui_with_layout(
                        Vec2::new(title_w, 26.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let os_str = format!("{os:?}");
                            draw_icon(
                                ui,
                                os_icon(&os_str),
                                15.0,
                                if is_active {
                                    pal.accent_cyan
                                } else {
                                    pal.text_secondary
                                },
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(display_title)
                                        .font(FontId::new(13.0, semibold_family()))
                                        .color(pal.text_primary),
                                )
                                .truncate()
                                .selectable(false),
                            )
                            .on_hover_text(title);
                        },
                    );
                }
            }

            if !is_ready {
                let rem_h = (upper_rect.bottom() - ui.cursor().top()).max(80.0);
                let top_pad = ((rem_h - 150.0) * 0.45).max(12.0);
                ui.add_space(top_pad);
                ui.vertical_centered(|ui| {
                    draw_icon(ui, Icon::Plug, 30.0, pal.accent_indigo);
                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("원격 기기에 연결되지 않았습니다")
                                .font(FontId::new(14.0, semibold_family()))
                                .color(pal.text_primary),
                        )
                        .wrap()
                        .selectable(false),
                    );
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "접속 탭에서 원격 PC에 연결하면 양방향 파일·폴더 전송이 활성화됩니다.",
                            )
                            .size(12.0)
                            .color(pal.text_secondary),
                        )
                        .wrap()
                        .selectable(false),
                    );
                    ui.add_space(12.0);
                    if primary_cta_button(ui, pal, Some(Icon::Plug), "접속 탭으로 이동").clicked()
                    {
                        self.tab = ActiveTab::Connect;
                    }
                });
                return actions;
            }

            // B. Root / Drive Pills (fixed single-row scrollable strip so 12+ drives never crush the list)
            let roots = self.commander.pane(side).roots.clone();
            let current_dir = self.commander.pane(side).current_dir.clone();
            let active_root = longest_matching_root(&roots, &current_dir);
            if !roots.is_empty() {
                let (_, roots_rect) = ui.allocate_space(Vec2::new(inner_w, 24.0));
                let mut roots_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("commander_roots_row", side as u8))
                        .max_rect(roots_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                roots_ui.set_clip_rect(roots_ui.clip_rect().intersect(roots_rect));
                egui::ScrollArea::horizontal()
                    .id_salt(("commander_roots_scroll", side as u8))
                    .max_width(inner_w)
                    .max_height(24.0)
                    .auto_shrink([false, true])
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    )
                    .show(&mut roots_ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                        ui.spacing_mut().button_padding = Vec2::new(8.0, 2.0);
                        ui.horizontal(|ui| {
                            for root in &roots {
                                let is_active_root = active_root == Some(root.as_str());
                                let clean_label = display_path_label(root);
                                let short_label = truncate_segment_label(&clean_label, 28);
                                let btn = egui::Button::new(
                                    RichText::new(short_label).size(10.5).monospace().color(
                                        if is_active_root {
                                            Color32::WHITE
                                        } else {
                                            pal.text_secondary
                                        },
                                    ),
                                )
                                .fill(if is_active_root {
                                    pal.accent_indigo
                                } else {
                                    pal.bg_elevated
                                })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if is_active_root {
                                        pal.accent_indigo_hover
                                    } else {
                                        pal.border_subtle
                                    },
                                ))
                                .corner_radius(CornerRadius::same(99));
                                let resp = ui.add(btn).on_hover_text(&clean_label);
                                if resp.clicked() {
                                    actions.activate = true;
                                    actions.nav_dir = Some(root.clone());
                                }
                            }
                        });
                    });
            }

            // C. Path / Breadcrumbs Bar (fixed single-row scrollable strip, right-stuck to current dir)
            let crumbs = build_breadcrumbs(&roots, &current_dir);
            if !crumbs.is_empty() {
                let max_visible_crumbs = if inner_w < 300.0 { 4 } else { 6 };
                let collapsed = crumbs.len() > max_visible_crumbs;
                let max_seg_chars = if inner_w < 300.0 { 18 } else { 28 };
                let display_cur = display_path_label(&current_dir);

                let (_, crumb_rect) = ui.allocate_space(Vec2::new(inner_w, 24.0));
                ui.painter().rect(
                    crumb_rect,
                    CornerRadius::same(6),
                    pal.bg_input,
                    Stroke::new(1.0_f32, pal.border_subtle),
                    StrokeKind::Inside,
                );
                let crumb_inner = crumb_rect.shrink2(Vec2::new(6.0, 2.0));
                let mut crumb_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("commander_crumbs_row", side as u8))
                        .max_rect(crumb_inner)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                crumb_ui.set_clip_rect(crumb_ui.clip_rect().intersect(crumb_inner));
                egui::ScrollArea::horizontal()
                    .id_salt(("commander_crumbs_scroll", side as u8))
                    .max_width(crumb_inner.width().max(16.0))
                    .max_height(crumb_inner.height().max(16.0))
                    .stick_to_right(true)
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(&mut crumb_ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(2.0, 0.0);
                        ui.spacing_mut().button_padding = Vec2::new(4.0, 1.0);
                        ui.horizontal(|ui| {
                            let render_indices: Vec<Option<usize>> = if collapsed {
                                let tail_count = max_visible_crumbs - 2;
                                let tail_start = crumbs.len().saturating_sub(tail_count);
                                let mut seq = Vec::with_capacity(max_visible_crumbs);
                                seq.push(Some(0));
                                seq.push(None); // ellipsis placeholder
                                for idx in tail_start..crumbs.len() {
                                    seq.push(Some(idx));
                                }
                                seq
                            } else {
                                (0..crumbs.len()).map(Some).collect()
                            };

                            for (pos, maybe_idx) in render_indices.iter().enumerate() {
                                if pos > 0 {
                                    draw_icon(ui, Icon::ChevronRight, 10.0, pal.text_muted);
                                }
                                match maybe_idx {
                                    None => {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new("…")
                                                    .size(11.0)
                                                    .monospace()
                                                    .color(pal.text_muted),
                                            )
                                            .selectable(false),
                                        )
                                        .on_hover_text(&display_cur);
                                    }
                                    Some(i) => {
                                        let (label, path) = &crumbs[*i];
                                        let is_last = *i + 1 == crumbs.len();
                                        let short = truncate_segment_label(label, max_seg_chars);
                                        let was_shortened = short != *label;
                                        let lbl = RichText::new(short)
                                            .size(11.0)
                                            .monospace()
                                            .color(if is_last {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            });
                                        let resp = ui.selectable_label(is_last, lbl);
                                        if resp.clicked() && !is_last {
                                            actions.activate = true;
                                            actions.nav_dir = Some(path.clone());
                                        }
                                        if was_shortened || is_last {
                                            resp.on_hover_text(display_path_label(path));
                                        }
                                    }
                                }
                            }
                        });
                    });
            }

            // D. Search + Sort Toolbar (explicit left-to-right rect partitioning so sort pills are
            //    always ordered [이름 | 크기 | 날짜] and search never overlaps or overflows)
            let (_, toolbar_rect) = ui.allocate_space(Vec2::new(inner_w, 26.0));
            {
                let sort_w = measure_sort_control_width(ui).min(inner_w);
                let sort_rect = Rect::from_min_max(
                    Pos2::new(
                        (toolbar_rect.right() - sort_w).max(toolbar_rect.left()),
                        toolbar_rect.top(),
                    ),
                    toolbar_rect.max,
                );
                let has_search = !self.commander.pane(side).search.is_empty();
                let clear_size = 22.0_f32;
                let clear_gap = 4.0_f32;
                let sort_gap = 6.0_f32;
                let clear_right = (sort_rect.left() - sort_gap).max(toolbar_rect.left());
                let clear_left = if has_search {
                    (clear_right - clear_size).max(toolbar_rect.left())
                } else {
                    clear_right
                };
                let clear_rect = Rect::from_min_max(
                    Pos2::new(clear_left, toolbar_rect.center().y - clear_size * 0.5),
                    Pos2::new(clear_right, toolbar_rect.center().y + clear_size * 0.5),
                );
                let search_right = if has_search {
                    (clear_rect.left() - clear_gap).max(toolbar_rect.left())
                } else {
                    clear_right
                };
                let search_rect = Rect::from_min_max(
                    toolbar_rect.min,
                    Pos2::new(search_right, toolbar_rect.bottom()),
                );

                let pane = self.commander.pane_mut(side);
                if search_rect.width() >= 28.0 {
                    let mut search_ui = ui.new_child(
                        UiBuilder::new()
                            .id_salt(("commander_search_box", side as u8))
                            .max_rect(search_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    search_ui.set_clip_rect(search_ui.clip_rect().intersect(search_rect));
                    let search_resp = search_ui.add(
                        egui::TextEdit::singleline(&mut pane.search)
                            .id(commander_text_id(side, "search"))
                            .hint_text("필터 검색…")
                            .desired_width(search_rect.width()),
                    );
                    if search_resp.gained_focus() {
                        actions.activate = true;
                    }
                }

                if has_search && clear_rect.width() >= clear_size - 1.0 {
                    let mut clear_ui = ui.new_child(
                        UiBuilder::new()
                            .id_salt(("commander_search_clear", side as u8))
                            .max_rect(clear_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    clear_ui.set_clip_rect(clear_ui.clip_rect().intersect(clear_rect));
                    if compact_icon_button(
                        &mut clear_ui,
                        pal,
                        Icon::X,
                        11.0,
                        clear_size,
                        "검색 지우기",
                    )
                    .clicked()
                    {
                        pane.search.clear();
                        actions.activate = true;
                    }
                }

                let sort_id = match side {
                    PaneSide::Left => "cmd_sort_left",
                    PaneSide::Right => "cmd_sort_right",
                };
                if render_commander_sort_control(ui, pal, sort_id, sort_rect, &mut pane.sort) {
                    actions.activate = true;
                    actions.sort_changed = true;
                }
            }

            // E. Inline F7 New Folder Bar (fixed 30px height, right-first controls)
            if self.commander.pane(side).mkdir_open {
                let (_, mkdir_rect) = ui.allocate_space(Vec2::new(inner_w, 30.0));
                ui.painter().rect(
                    mkdir_rect,
                    CornerRadius::same(6),
                    pal.bg_elevated,
                    Stroke::new(1.0_f32, pal.accent_indigo),
                    StrokeKind::Inside,
                );
                let mkdir_inner = mkdir_rect.shrink2(Vec2::new(6.0, 3.0));
                let mut bar_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("commander_mkdir_bar", side as u8))
                        .max_rect(mkdir_inner)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                bar_ui.set_clip_rect(bar_ui.clip_rect().intersect(mkdir_inner));
                bar_ui.spacing_mut().item_spacing.x = 5.0;

                let pane = self.commander.pane_mut(side);
                let cancel_clicked =
                    compact_icon_button(&mut bar_ui, pal, Icon::X, 12.0, 22.0, "취소").clicked();
                let create_clicked = bar_ui
                    .scope(|ui| {
                        ui.spacing_mut().button_padding = Vec2::new(8.0, 2.0);
                        ui.add(
                            egui::Button::new(
                                RichText::new("생성")
                                    .font(FontId::new(11.5, semibold_family()))
                                    .color(Color32::WHITE),
                            )
                            .fill(pal.accent_indigo)
                            .corner_radius(CornerRadius::same(5)),
                        )
                        .clicked()
                    })
                    .inner;

                let rem_w = bar_ui.available_width().max(0.0);
                let enter = if rem_w > 24.0 {
                    bar_ui
                        .allocate_ui_with_layout(
                            Vec2::new(rem_w, mkdir_inner.height()),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                draw_icon(ui, Icon::Plus, 13.0, pal.accent_cyan);
                                let input_w = ui.available_width().max(16.0);
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut pane.mkdir_draft)
                                        .id(commander_text_id(side, "mkdir"))
                                        .hint_text("새 폴더 이름 (Enter)")
                                        .desired_width(input_w),
                                );
                                if pane.mkdir_focus_requested {
                                    resp.request_focus();
                                    pane.mkdir_focus_requested = false;
                                }
                                resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
                            },
                        )
                        .inner
                } else {
                    false
                };

                if cancel_clicked {
                    pane.mkdir_draft.clear();
                    pane.mkdir_open = false;
                } else if enter || create_clicked {
                    let name = pane.mkdir_draft.trim().to_string();
                    if !name.is_empty() {
                        actions.commit_mkdir = Some(name);
                    }
                    pane.mkdir_draft.clear();
                    pane.mkdir_open = false;
                }
            }

            // F. Compact Single-Line Error Banner (hover for full text, click X to dismiss)
            if let Some(err) = self.commander.pane(side).error.clone() {
                let (_, err_rect) = ui.allocate_space(Vec2::new(inner_w, 26.0));
                ui.painter().rect(
                    err_rect,
                    CornerRadius::same(6),
                    pal.err_bg,
                    Stroke::new(1.0_f32, pal.err_fg.linear_multiply(0.5)),
                    StrokeKind::Inside,
                );
                let err_inner = err_rect.shrink2(Vec2::new(6.0, 2.0));
                let mut err_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("commander_err_bar", side as u8))
                        .max_rect(err_inner)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                err_ui.set_clip_rect(err_ui.clip_rect().intersect(err_inner));
                err_ui.spacing_mut().item_spacing.x = 4.0;
                let dismiss =
                    compact_icon_button(&mut err_ui, pal, Icon::X, 11.0, 20.0, "오류 닫기")
                        .clicked();
                let rem_w = err_ui.available_width().max(0.0);
                if rem_w > 16.0 {
                    err_ui.allocate_ui_with_layout(
                        Vec2::new(rem_w, err_inner.height()),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            draw_icon(ui, Icon::AlertTriangle, 13.0, pal.err_fg);
                            ui.add(
                                egui::Label::new(RichText::new(&err).size(11.5).color(pal.err_fg))
                                    .truncate()
                                    .selectable(false),
                            )
                            .on_hover_text(&err);
                        },
                    );
                }
                if dismiss {
                    self.commander.pane_mut(side).error = None;
                }
            }

            // G. DOS-Style Column Header (aligned directly over row name & size columns)
            let (col_hdr_rect, _) =
                ui.allocate_exact_size(Vec2::new(inner_w, 20.0), Sense::hover());
            if ui.is_rect_visible(col_hdr_rect) {
                let painter = ui.painter();
                painter.rect_filled(col_hdr_rect, CornerRadius::same(4), pal.bg_elevated);
                let hdr_font = FontId::new(11.0, FontFamily::Monospace);
                painter.text(
                    Pos2::new(col_hdr_rect.left() + 8.0, col_hdr_rect.center().y),
                    Align2::LEFT_CENTER,
                    "이름",
                    hdr_font.clone(),
                    pal.text_muted,
                );
                painter.text(
                    Pos2::new(
                        col_hdr_rect.right() - SCROLLBAR_CLEARANCE - 6.0,
                        col_hdr_rect.center().y,
                    ),
                    Align2::RIGHT_CENTER,
                    "크기",
                    hdr_font,
                    pal.text_muted,
                );
            }

            // H. File List Scroll Area (fills exact remaining upper_rect height above reserved footer)
            let list_top = ui.cursor().top();
            let list_h = (upper_rect.bottom() - list_top).max(0.0);
            let (_, list_rect) = ui.allocate_space(Vec2::new(inner_w, list_h));
            actions.list_clip_rect = Some(list_rect);
            actions.list_content_rect = Some(Rect::from_min_max(
                list_rect.min,
                Pos2::new(
                    (list_rect.right() - SCROLLBAR_CLEARANCE).max(list_rect.left()),
                    list_rect.bottom(),
                ),
            ));

            let scroll_id = match side {
                PaneSide::Left => "commander_left_scroll",
                PaneSide::Right => "commander_right_scroll",
            };

            let drag_active = self.commander.marquee.as_ref().is_some_and(|m| m.active)
                || self.commander.cross_drag.as_ref().is_some_and(|c| c.active);

            if list_h > 1.0 {
                let mut list_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("commander_list_box", side as u8))
                        .max_rect(list_rect)
                        .layout(Layout::top_down(Align::Min)),
                );
                list_ui.set_clip_rect(list_ui.clip_rect().intersect(list_rect));
                egui::ScrollArea::vertical()
                    .id_salt(scroll_id)
                    .max_height(list_h)
                    .min_scrolled_height(list_h)
                    .auto_shrink([false, false])
                    .show(&mut list_ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;

                        if self.commander.pane(side).loading {
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.add(
                                    egui::Label::new(
                                        RichText::new("목록 불러오는 중…")
                                            .size(12.0)
                                            .color(pal.text_secondary),
                                    )
                                    .selectable(false),
                                );
                            });
                            return;
                        }

                        if visible.is_empty() {
                            ui.add_space(12.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new("표시할 항목이 없습니다.")
                                        .size(12.0)
                                        .color(pal.text_muted),
                                )
                                .selectable(false),
                            );
                            return;
                        }

                        let row_w = (list_rect.width() - SCROLLBAR_CLEARANCE).max(80.0);
                        let mut row_clicked: Option<(usize, bool, bool)> = None;
                        let mut row_double_clicked: Option<usize> = None;

                        for (idx, item) in visible.iter().enumerate() {
                            let pane_ref = self.commander.pane(side);
                            let is_selected =
                                !item.is_parent && pane_ref.selected.contains(&item.path);
                            let is_cursor = pane_ref.cursor_idx == idx;
                            let is_renaming =
                                pane_ref.renaming_path.as_deref() == Some(item.path.as_str());

                            let row_h = if is_renaming {
                                RENAME_ROW_HEIGHT
                            } else {
                                ROW_HEIGHT
                            };
                            let sense = if is_renaming {
                                Sense::hover()
                            } else {
                                Sense::click()
                            };
                            let (row_rect, row_resp) =
                                ui.allocate_exact_size(Vec2::new(row_w, row_h), sense);

                            let visible_row_rect = row_rect.intersect(list_rect);
                            if visible_row_rect.is_positive() {
                                actions.row_rects.push((idx, visible_row_rect));
                            }

                            if is_cursor && self.commander.pane(side).scroll_to_cursor {
                                ui.scroll_to_rect(row_rect, None);
                                self.commander.pane_mut(side).scroll_to_cursor = false;
                            }

                            if is_renaming {
                                if ui.is_rect_visible(row_rect) {
                                    ui.painter().rect(
                                        row_rect,
                                        CornerRadius::same(4),
                                        pal.bg_elevated,
                                        Stroke::new(1.0_f32, pal.accent_cyan),
                                        StrokeKind::Inside,
                                    );
                                }
                                let content_rect = row_rect.shrink2(Vec2::new(6.0, 2.0));
                                let mut ren_ui = ui.new_child(
                                    UiBuilder::new()
                                        .id_salt(("commander_rename_row", side as u8, idx))
                                        .max_rect(content_rect)
                                        .layout(Layout::right_to_left(Align::Center)),
                                );
                                ren_ui.set_clip_rect(ren_ui.clip_rect().intersect(content_rect));
                                ren_ui.spacing_mut().item_spacing.x = 4.0;
                                let pane_m = self.commander.pane_mut(side);
                                let cancel = compact_icon_button(
                                    &mut ren_ui,
                                    pal,
                                    Icon::X,
                                    12.0,
                                    22.0,
                                    "취소",
                                )
                                .clicked();
                                let save = compact_icon_button(
                                    &mut ren_ui,
                                    pal,
                                    Icon::Check,
                                    12.0,
                                    22.0,
                                    "저장",
                                )
                                .clicked();
                                let rem_w = ren_ui.available_width().max(0.0);
                                let enter = if rem_w > 24.0 {
                                    ren_ui
                                        .allocate_ui_with_layout(
                                            Vec2::new(rem_w, content_rect.height()),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                let (ic, ic_col) = file_icon_and_color(
                                                    item.is_dir,
                                                    item.is_parent,
                                                    &item.name,
                                                    pal,
                                                );
                                                draw_icon(ui, ic, 14.0, ic_col);
                                                let input_w = ui.available_width().max(16.0);
                                                let resp = ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut pane_m.rename_draft,
                                                    )
                                                    .id(commander_text_id(side, "rename"))
                                                    .desired_width(input_w),
                                                );
                                                if pane_m.rename_focus_requested {
                                                    resp.request_focus();
                                                    pane_m.rename_focus_requested = false;
                                                }
                                                resp.lost_focus()
                                                    && ui.input(|i| i.key_pressed(Key::Enter))
                                            },
                                        )
                                        .inner
                                } else {
                                    false
                                };

                                if cancel {
                                    pane_m.renaming_path = None;
                                } else if enter || save {
                                    let next = pane_m.rename_draft.trim().to_string();
                                    if !next.is_empty() && next != item.name {
                                        actions.commit_rename = Some((item.path.clone(), next));
                                    }
                                    pane_m.renaming_path = None;
                                }
                                continue;
                            }

                            let mut is_truncated = false;
                            if ui.is_rect_visible(row_rect) {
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
                                } else if row_resp.hovered() {
                                    pal.bg_hover.linear_multiply(0.65)
                                } else if idx % 2 == 1 {
                                    match pal.mode {
                                        ThemeMode::Dark => {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 6)
                                        }
                                        ThemeMode::Light => {
                                            Color32::from_rgba_unmultiplied(15, 23, 42, 7)
                                        }
                                    }
                                } else {
                                    Color32::TRANSPARENT
                                };
                                let row_stroke = if is_cursor && is_active {
                                    Stroke::new(1.0_f32, pal.accent_cyan)
                                } else {
                                    Stroke::NONE
                                };
                                let painter = ui.painter();
                                if row_bg != Color32::TRANSPARENT || row_stroke != Stroke::NONE {
                                    painter.rect(
                                        row_rect,
                                        CornerRadius::same(4),
                                        row_bg,
                                        row_stroke,
                                        StrokeKind::Inside,
                                    );
                                }

                                let content = row_rect.shrink2(Vec2::new(6.0, 2.0));
                                let size_left =
                                    (content.right() - SIZE_COL_WIDTH).max(content.left());
                                let size_rect = Rect::from_min_max(
                                    Pos2::new(size_left, content.top()),
                                    content.max,
                                );
                                let name_area = Rect::from_min_max(
                                    content.min,
                                    Pos2::new(
                                        (size_rect.left() - 6.0).max(content.left()),
                                        content.bottom(),
                                    ),
                                );

                                let (ic, ic_col) = file_icon_and_color(
                                    item.is_dir,
                                    item.is_parent,
                                    &item.name,
                                    pal,
                                );

                                let mut cur_x = name_area.left();
                                let cy = content.center().y;
                                if is_selected {
                                    let chk_rect = Rect::from_center_size(
                                        Pos2::new(cur_x + 6.5, cy),
                                        Vec2::splat(13.0),
                                    );
                                    paint_icon(painter, chk_rect, Icon::Check, pal.warn_fg);
                                    cur_x += 17.0;
                                }
                                let ic_rect = Rect::from_center_size(
                                    Pos2::new(cur_x + 7.0, cy),
                                    Vec2::splat(14.0),
                                );
                                paint_icon(painter, ic_rect, ic, ic_col);
                                cur_x += 19.0;

                                let avail_name_w = (name_area.right() - cur_x).max(16.0);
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
                                let name_font = if is_selected || item.is_dir {
                                    FontId::new(12.5, semibold_family())
                                } else {
                                    FontId::new(12.5, FontFamily::Proportional)
                                };
                                let mut job = LayoutJob::single_section(
                                    name_text,
                                    TextFormat {
                                        font_id: name_font,
                                        color: name_col,
                                        ..Default::default()
                                    },
                                );
                                job.wrap = TextWrapping {
                                    max_width: avail_name_w,
                                    max_rows: 1,
                                    break_anywhere: true,
                                    overflow_character: Some('…'),
                                };
                                let name_galley = painter.layout_job(job);
                                is_truncated = name_galley.elided;
                                let name_y = cy - name_galley.size().y * 0.5;
                                let name_painter =
                                    painter.with_clip_rect(ui.clip_rect().intersect(name_area));
                                name_painter.galley(
                                    Pos2::new(cur_x, name_y),
                                    name_galley,
                                    name_col,
                                );

                                let size_txt = if item.is_parent {
                                    "<UP>".to_string()
                                } else if item.is_dir {
                                    "<DIR>".to_string()
                                } else {
                                    format_bytes(item.size)
                                };
                                let size_painter =
                                    painter.with_clip_rect(ui.clip_rect().intersect(size_rect));
                                size_painter.text(
                                    Pos2::new(size_rect.right(), cy),
                                    Align2::RIGHT_CENTER,
                                    size_txt,
                                    FontId::new(11.0, FontFamily::Monospace),
                                    pal.text_muted,
                                );
                            }

                            if is_truncated {
                                row_resp.clone().on_hover_text(&item.name);
                            }

                            if row_resp.double_clicked() {
                                row_double_clicked = Some(idx);
                            } else if row_resp.clicked() && !drag_active {
                                let mods = ui.ctx().input(|i| i.modifiers);
                                row_clicked = Some((idx, mods.ctrl || mods.command, mods.shift));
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
            }
        }

        // I. Pane Footer (strictly isolated in pre-reserved bottom rect — never overlaps list/chrome)
        if is_ready && footer_rect.height() >= 12.0 {
            ui.painter().line_segment(
                [
                    Pos2::new(footer_rect.left(), footer_rect.top()),
                    Pos2::new(footer_rect.right(), footer_rect.top()),
                ],
                Stroke::new(1.0_f32, pal.border_subtle),
            );
            let total_non_parent = visible.iter().filter(|i| !i.is_parent).count();
            let (sel_cnt, sel_bytes) = self.commander.pane(side).selected_stats(visible);
            let footer_inner = Rect::from_min_max(
                Pos2::new(footer_rect.left(), footer_rect.top() + 3.0),
                Pos2::new(
                    (footer_rect.right() - 2.0).max(footer_rect.left()),
                    footer_rect.bottom(),
                ),
            );
            let mut footer_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt(("commander_pane_footer", side as u8))
                    .max_rect(footer_inner)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            footer_ui.set_clip_rect(footer_ui.clip_rect().intersect(footer_inner));
            if is_active && inner_w >= 320.0 {
                footer_ui.add(
                    egui::Label::new(
                        RichText::new("Space 선택 · F5 전송")
                            .size(10.5)
                            .color(pal.text_muted),
                    )
                    .selectable(false),
                );
            }
            let stats_w = footer_ui.available_width().max(0.0);
            if stats_w > 4.0 {
                footer_ui.allocate_ui_with_layout(
                    Vec2::new(stats_w, footer_inner.height()),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(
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
                            )
                            .truncate()
                            .selectable(false),
                        );
                    },
                );
            }
        }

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
        let shift_held = ctx.input(|i| i.modifiers.shift);
        let blocked_by_overlay =
            pointer_over_foreground_overlay(ctx, self.command_palette.open, pointer_pos);

        // Start drag on primary press inside either pane's list content area (excluding scrollbar strip)
        if primary_pressed && !blocked_by_overlay {
            if let Some(pos) = pointer_pos {
                for (side, acts, vis) in [
                    (PaneSide::Left, left_actions, left_visible),
                    (PaneSide::Right, right_actions, right_visible),
                ] {
                    if side == PaneSide::Right && !connected {
                        continue;
                    }
                    let Some(content_rect) = acts.list_content_rect else {
                        continue;
                    };
                    if !content_rect.contains(pos) {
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

                    if hit_selected && connected && !ctrl_held && !shift_held {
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

                    let started_item = if !ctrl_held && !shift_held {
                        hit_row
                            .filter(|it| !it.is_parent)
                            .map(|it| TransferSourceItem {
                                path: it.path.clone(),
                                name: it.name.clone(),
                                is_dir: it.is_dir,
                            })
                    } else {
                        None
                    };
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

        // Update active MarqueeDrag (or promote single-item drag into opposite pane to CrossPaneDrag)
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
                        let current_sel = match m.side {
                            PaneSide::Left => &self.commander.left.selected,
                            PaneSide::Right => &self.commander.right.selected,
                        };
                        let only_started_item = m.started_on_item.as_ref().is_some_and(|it| {
                            current_sel.is_empty()
                                || (current_sel.len() == 1 && current_sel.contains(&it.path))
                        });
                        if connected
                            && !m.additive
                            && opp_rect.map(|r| r.contains(pos)).unwrap_or(false)
                            && only_started_item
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
                    let clipped = acts
                        .list_clip_rect
                        .map(|clip| sel_rect.intersect(clip))
                        .unwrap_or(sel_rect);
                    self.commander.pane_mut(m_side).apply_marquee_rect(
                        clipped,
                        &acts.row_rects,
                        vis,
                        additive,
                        &base_sel,
                    );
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
                                    format!("여기에 놓아 원격으로 전송 ({}개)", cd.items.len())
                                }
                                PaneSide::Right => {
                                    format!("여기에 놓아 로컬로 내려받기 ({}개)", cd.items.len())
                                }
                            };
                            paint_centered_overlay_pill(
                                &painter,
                                r.center(),
                                &label,
                                FontId::new(14.0, semibold_family()),
                                pal,
                            );
                        }

                        // Floating drag badge near cursor (auto-sized & clamped inside screen)
                        let badge_text = format!("{}개 항목 전송", cd.items.len());
                        let badge_galley = painter.layout_no_wrap(
                            badge_text,
                            FontId::new(12.0, semibold_family()),
                            Color32::WHITE,
                        );
                        let badge_size = Vec2::new((badge_galley.size().x + 22.0).max(112.0), 26.0);
                        let screen = ctx.screen_rect();
                        let bx = (pos.x + 14.0).min((screen.right() - badge_size.x - 4.0).max(0.0));
                        let by =
                            (pos.y + 14.0).min((screen.bottom() - badge_size.y - 4.0).max(0.0));
                        let badge_rect = Rect::from_min_size(Pos2::new(bx, by), badge_size);
                        painter.rect_filled(badge_rect, CornerRadius::same(6), pal.accent_indigo);
                        let text_pos = badge_rect.center() - badge_galley.size() * 0.5;
                        painter.galley(text_pos, badge_galley, Color32::WHITE);
                    }
                }
            }
        }

        // Release drag (or reset stale drag if window lost focus without delivering primary_released)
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
        } else if !primary_down {
            self.commander.marquee = None;
            self.commander.cross_drag = None;
        }
    }

    fn handle_commander_shortcuts(&mut self, ctx: &egui::Context, connected: bool) {
        if self.command_palette.open {
            return;
        }

        // Escape cancels pending delete -> open inline rename/mkdir (active or opposite pane) ->
        // search focus -> selection/drag.
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            // Note: egui::Memory::begin_pass already clears TextEdit focus on Escape before
            // render_files_tab runs, so also check the previous frame's search focus state.
            let search_focused = is_commander_search_focused(ctx)
                || ctx.data(|d| {
                    d.get_temp::<bool>(commander_search_prev_focus_key())
                        .unwrap_or(false)
                });
            if let Some(fid) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(fid));
            }
            if self.commander.pending_delete.is_some() {
                self.commander.pending_delete = None;
                return;
            }
            let active = self.commander.active_pane;
            for check_side in [active, active.opposite()] {
                let pane = self.commander.pane_mut(check_side);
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
            if search_focused {
                return;
            }
            self.commander.marquee = None;
            self.commander.cross_drag = None;
            self.commander.pane_mut(active).clear_selection();
            return;
        }

        // Only pause commander shortcuts when an actual text input (search/mkdir/rename) is focused.
        // Consume Tab and re-request focus on the same TextEdit so egui's begin_pass focus
        // traversal never leaks focus onto random toolbar buttons.
        if let Some(focused_id) = focused_commander_text_edit(ctx) {
            let tab_pressed = ctx.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::Tab)
                    || i.consume_key(Modifiers::SHIFT, Key::Tab)
            });
            if tab_pressed {
                ctx.memory_mut(|m| m.request_focus(focused_id));
            }
            return;
        }

        // Enter confirms pending delete banner
        if self.commander.pending_delete.is_some()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
        {
            self.execute_pending_delete();
            return;
        }

        // Tab switches active pane and clears egui's automatic focus ring
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
            if let Some(fid) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(fid));
            }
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
            self.begin_rename_active(connected);
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F7)) {
            self.begin_mkdir_active(connected);
        } else if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::F8) || i.consume_key(Modifiers::NONE, Key::Delete)
        }) {
            self.request_delete_active(connected);
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::R)) {
            self.refresh_both_panes(connected);
        }
    }

    fn render_dos_fkey_bar(
        &mut self,
        ui: &mut Ui,
        pal: &ThemePalette,
        connected: bool,
        bar_rect: Rect,
    ) {
        ui.painter().rect(
            bar_rect,
            CornerRadius::same(8),
            pal.bg_elevated,
            Stroke::new(1.0_f32, pal.border_subtle),
            StrokeKind::Inside,
        );
        let inner = bar_rect.shrink2(Vec2::new(8.0, 6.0));
        let rows = layout_fkey_rows(ui, inner.width());
        let mut inner_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("commander_fkey_rows")
                .max_rect(inner)
                .layout(Layout::top_down(Align::Min)),
        );
        inner_ui.set_clip_rect(inner_ui.clip_rect().intersect(inner));
        inner_ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
        for row in rows {
            inner_ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for idx in row {
                    let (key, label, accent) = FKEY_SPECS[idx];
                    if fkey_button(ui, pal, key, label, accent).clicked() {
                        match key {
                            "Tab" => {
                                self.commander.active_pane = self.commander.active_pane.opposite();
                            }
                            "Space" => {
                                let side = self.commander.active_pane;
                                if side == PaneSide::Right && !connected {
                                    self.push_toast(
                                        ToastKind::Warning,
                                        "원격 호스트에 먼저 연결하세요.",
                                    );
                                } else {
                                    let vis = self.commander.pane(side).visible_items();
                                    self.commander
                                        .pane_mut(side)
                                        .toggle_cursor_selection_and_advance(&vis);
                                }
                            }
                            "F2" => self.begin_rename_active(connected),
                            "F5" => {
                                let side = self.commander.active_pane;
                                self.start_transfer_from(side, None, connected);
                            }
                            "F7" => self.begin_mkdir_active(connected),
                            "F8" => self.request_delete_active(connected),
                            "Ctrl+A" => {
                                let side = self.commander.active_pane;
                                if side == PaneSide::Right && !connected {
                                    self.push_toast(
                                        ToastKind::Warning,
                                        "원격 호스트에 먼저 연결하세요.",
                                    );
                                } else {
                                    let vis = self.commander.pane(side).visible_items();
                                    self.commander.pane_mut(side).select_all(&vis);
                                }
                            }
                            "Ctrl+R" => self.refresh_both_panes(connected),
                            _ => {}
                        }
                    }
                }
            });
        }
    }

    fn refresh_both_panes(&mut self, connected: bool) {
        self.trigger_load_local_dir(None);
        if connected {
            let cur = self.commander.right.current_dir.clone();
            self.trigger_load_files(if cur.is_empty() { None } else { Some(cur) });
        }
    }

    fn ensure_active_pane_writable(&mut self, connected: bool) -> Option<PaneSide> {
        let side = self.commander.active_pane;
        if side == PaneSide::Right {
            if !connected {
                self.push_toast(ToastKind::Warning, "원격 호스트에 먼저 연결하세요.");
                return None;
            }
            if !self.commander.right.writable {
                self.push_toast(
                    ToastKind::Warning,
                    "원격 호스트가 읽기 전용입니다. 원격 호스트 [호스트] 탭에서 '파일 쓰기/업로드 허용'을 켠 뒤 새로고침(Ctrl+R)하세요.",
                );
                return None;
            }
        }
        Some(side)
    }

    fn begin_rename_active(&mut self, connected: bool) {
        let Some(side) = self.ensure_active_pane_writable(connected) else {
            return;
        };
        let vis = self.commander.pane(side).visible_items();
        let cur_idx = self.commander.pane(side).cursor_idx;
        let target_idx = vis
            .get(cur_idx)
            .filter(|item| !item.is_parent)
            .map(|_| cur_idx)
            .or_else(|| {
                let sel = &self.commander.pane(side).selected;
                vis.iter()
                    .position(|item| !item.is_parent && sel.contains(&item.path))
            });
        if let Some(idx) = target_idx {
            let item = &vis[idx];
            let pane = self.commander.pane_mut(side);
            pane.cursor_idx = idx;
            pane.mkdir_open = false;
            pane.mkdir_draft.clear();
            pane.renaming_path = Some(item.path.clone());
            pane.rename_draft = item.name.clone();
            pane.rename_focus_requested = true;
            pane.scroll_to_cursor = true;
        } else {
            self.push_toast(
                ToastKind::Warning,
                "이름을 변경할 파일이나 폴더를 선택하세요.",
            );
        }
    }

    fn begin_mkdir_active(&mut self, connected: bool) {
        let Some(side) = self.ensure_active_pane_writable(connected) else {
            return;
        };
        let pane = self.commander.pane_mut(side);
        pane.renaming_path = None;
        pane.mkdir_open = true;
        pane.mkdir_draft.clear();
        pane.mkdir_focus_requested = true;
    }

    fn request_delete_active(&mut self, connected: bool) {
        let Some(side) = self.ensure_active_pane_writable(connected) else {
            return;
        };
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

#[cfg(test)]
mod tests {
    use super::super::file_commander::TransferProgress;
    use super::*;
    use link_protocol::{
        FileEntry, FileListResponse, HostCapabilities, HostInfo, HostPermissions, OsKind,
    };

    fn make_entry(dir: &str, name: &str, is_dir: bool, size: u64, sep: &str) -> FileEntry {
        FileEntry {
            name: name.to_string(),
            path: format!("{dir}{sep}{name}"),
            is_dir,
            size,
            modified_ts: Some(1_700_000_000),
            mime: String::new(),
            is_image: false,
            is_video: false,
            is_pdf: false,
            is_text: false,
        }
    }

    fn setup_connected_app(ctx: &egui::Context, tmp: &tempfile::TempDir) -> LinkAnythingApp {
        let mut app = LinkAnythingApp::new_for_test(ctx.clone(), tmp.path().to_path_buf());
        app.session = Some(
            super::super::viewer::RemoteSessionHandle::dummy_connected_for_test(HostInfo {
                host_id: "win-1".into(),
                name: "DESKTOP-YAZZANG-WIN11-WORKSTATION".into(),
                version: "0.6.0".into(),
                os: OsKind::Windows,
                displays: Vec::new(),
                capabilities: HostCapabilities {
                    os: OsKind::Windows,
                    capture_backend: "dxgi".into(),
                    input_backend: "sendinput".into(),
                    audio_available: true,
                    clipboard_available: true,
                    webrtc_h264: true,
                    ffmpeg_available: true,
                    hw_encoders: vec!["h264_amf".into()],
                },
                permissions: HostPermissions {
                    allow_remote: true,
                    allow_files: true,
                    allow_file_write: true,
                    allow_clipboard: true,
                    allow_audio: true,
                },
                view_only: false,
            }),
        );
        app.commander.left.roots = vec!["/home/demo".into(), "/".into(), "/mnt".into()];
        let mut left_entries = vec![
            make_entry("/home/demo/projects/link-anything", "crates", true, 0, "/"),
            make_entry(
                "/home/demo/projects/link-anything",
                "very-long-korean-filename-프로젝트-백업-2026-12-09-최종본_v2_final.tar.gz",
                false,
                152_400_123,
                "/",
            ),
        ];
        for i in 0..25 {
            left_entries.push(make_entry(
                "/home/demo/projects/link-anything",
                &format!("document_report_item_{i:02}.txt"),
                false,
                4096 * (i as u64 + 1),
                "/",
            ));
        }
        app.commander.left.apply_dir_listing(FileListResponse {
            path: "/home/demo/projects/link-anything".into(),
            parent: Some("/home/demo/projects".into()),
            entries: left_entries,
            writable: true,
        });

        app.commander.right.roots = vec!["C:\\".into(), "D:\\".into(), "E:\\".into()];
        let mut right_entries = vec![
            make_entry(
                "C:\\Users\\leesy\\Downloads",
                "WindowsBackupFolder",
                true,
                0,
                "\\",
            ),
            make_entry(
                "C:\\Users\\leesy\\Downloads",
                "extremely_long_windows_installer_package_x86_64_signed_release_2026.exe",
                false,
                842_000_000,
                "\\",
            ),
        ];
        for i in 0..25 {
            right_entries.push(make_entry(
                "C:\\Users\\leesy\\Downloads",
                &format!("remote_file_{i:02}.mkv"),
                false,
                10_485_760 * (i as u64 + 1),
                "\\",
            ));
        }
        app.commander.right.apply_dir_listing(FileListResponse {
            path: "C:\\Users\\leesy\\Downloads".into(),
            parent: Some("C:\\Users\\leesy".into()),
            entries: right_entries,
            writable: true,
        });
        app
    }

    fn run_files_frame(
        ctx: &egui::Context,
        app: &mut LinkAnythingApp,
        w: f32,
        h: f32,
        is_streaming: bool,
    ) -> (Rect, Rect, egui::FullOutput) {
        let mut central_rect = Rect::NOTHING;
        let mut content_rect = Rect::NOTHING;
        let mut last_out = None;
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))),
                ..Default::default()
            };
            let pal = app.palette;
            let out = ctx.run(raw, |ctx| {
                app.render_sidebar(ctx, &pal, is_streaming);
                let central_frame = egui::Frame::new()
                    .fill(pal.bg_canvas)
                    .inner_margin(Margin::same(16));
                egui::CentralPanel::default()
                    .frame(central_frame)
                    .show(ctx, |ui| {
                        central_rect = ui.max_rect();
                        app.render_files_tab(ui, &pal);
                        content_rect = ui.min_rect();
                    });
            });
            last_out = Some(out);
        }
        (central_rect, content_rect, last_out.unwrap())
    }

    #[test]
    fn dual_pane_layout_fits_within_viewport_across_window_sizes_and_states() {
        for (label, w, h, sidebar_collapsed, connected, with_overlays) in [
            (
                "default_1240x800_open",
                1240.0_f32,
                800.0_f32,
                Some(false),
                true,
                false,
            ),
            (
                "default_1240x800_collapsed",
                1240.0,
                800.0,
                Some(true),
                true,
                false,
            ),
            ("min_840x560_open", 840.0, 560.0, Some(false), true, false),
            (
                "min_840x560_collapsed",
                840.0,
                560.0,
                Some(true),
                true,
                false,
            ),
            (
                "min_840x560_all_banners_and_inline_edits",
                840.0,
                560.0,
                Some(false),
                true,
                true,
            ),
            (
                "disconnected_1240x800",
                1240.0,
                800.0,
                Some(false),
                false,
                false,
            ),
            (
                "disconnected_840x560",
                840.0,
                560.0,
                Some(false),
                false,
                false,
            ),
            ("wide_1920x1080", 1920.0, 1080.0, Some(false), true, false),
        ] {
            let ctx = egui::Context::default();
            let tmp = tempfile::tempdir().unwrap();
            let mut app = setup_connected_app(&ctx, &tmp);
            app.sidebar_manual_collapsed = sidebar_collapsed;
            if !connected {
                app.session = None;
                app.commander.right.reset_remote();
            }
            if with_overlays {
                app.commander.transfer = Some(TransferProgress {
                    direction: TransferDirection::LocalToRemote,
                    total_files: 12,
                    completed_files: 4,
                    bytes_done: 48_000_000,
                    bytes_total: 152_400_123,
                    current_item: "very-long-korean-filename-프로젝트-백업-2026-12-09.tar.gz"
                        .into(),
                });
                app.commander.pending_delete = Some(PendingDelete {
                    side: PaneSide::Left,
                    paths: vec!["/home/demo/projects/link-anything/crates".into()],
                    summary_label: "'very-long-korean-filename-프로젝트-백업.tar.gz' 외 3개".into(),
                });
                app.commander.left.mkdir_open = true;
                app.commander.left.error =
                    Some("샘플 오류 메시지 테스트: 원격 호스트 쓰기 권한 확인".into());
                app.commander.right.renaming_path =
                    Some("C:\\Users\\leesy\\Downloads\\WindowsBackupFolder".into());
                app.commander.right.rename_draft = "WindowsBackupFolder".into();
            }

            let (central_rect, content_rect, out) =
                run_files_frame(&ctx, &mut app, w, h, connected);
            let l_rect = app.commander.left_pane_rect.expect("left pane rect");
            let r_rect = app.commander.right_pane_rect.expect("right pane rect");

            // 1. Both panes must stay strictly inside central_rect horizontally and vertically
            assert!(
                l_rect.left() >= central_rect.left() - 1.0,
                "{label}: left pane left overflow: {l_rect:?} vs {central_rect:?}"
            );
            assert!(
                r_rect.right() <= central_rect.right() + 1.0,
                "{label}: right pane right overflow: {r_rect:?} vs {central_rect:?}"
            );
            assert!(
                l_rect.bottom() <= central_rect.bottom() + 1.0,
                "{label}: left pane bottom overflow: {l_rect:?} vs {central_rect:?}"
            );
            assert!(
                r_rect.bottom() <= central_rect.bottom() + 1.0,
                "{label}: right pane bottom overflow: {r_rect:?} vs {central_rect:?}"
            );

            // 2. Left and right panes must NOT overlap and must leave room for the center gutter
            assert!(
                !l_rect.intersects(r_rect),
                "{label}: panes overlap: L={l_rect:?}, R={r_rect:?}"
            );
            let gutter_gap = r_rect.left() - l_rect.right();
            assert!(
                (44.0..=80.0).contains(&gutter_gap),
                "{label}: unexpected center gutter gap {gutter_gap:.1} (L={l_rect:?}, R={r_rect:?})"
            );

            // 3. Symmetric widths and identical top/bottom edges
            assert!(
                (l_rect.width() - r_rect.width()).abs() <= 2.0,
                "{label}: asymmetric pane widths L={} R={}",
                l_rect.width(),
                r_rect.width()
            );
            assert!(
                (l_rect.top() - r_rect.top()).abs() <= 0.5
                    && (l_rect.bottom() - r_rect.bottom()).abs() <= 0.5,
                "{label}: mismatched pane Y bounds L={l_rect:?} R={r_rect:?}"
            );

            // 4. Overall content (including bottom F-key bar) must stay inside central_rect
            assert!(
                content_rect.right() <= central_rect.right() + 2.0,
                "{label}: content horizontal overflow: content={content_rect:?} central={central_rect:?}"
            );
            assert!(
                content_rect.bottom() <= central_rect.bottom() + 2.0,
                "{label}: content vertical overflow (F-key bar clipped?): content={content_rect:?} central={central_rect:?}"
            );

            // 5. All 8 DOS F-key buttons must be visible and unclipped inside central_rect
            for &(_, f_lbl, _) in FKEY_SPECS {
                let found = out.shapes.iter().any(|cs| {
                    if let egui::Shape::Text(ts) = &cs.shape {
                        if ts.galley.text() == f_lbl {
                            let b = cs.shape.visual_bounding_rect();
                            return b.left() >= central_rect.left() - 1.0
                                && b.right() <= central_rect.right() + 1.0
                                && b.bottom() <= central_rect.bottom() + 1.0
                                && b.right() <= cs.clip_rect.right() + 0.5
                                && b.bottom() <= cs.clip_rect.bottom() + 0.5;
                        }
                    }
                    false
                });
                assert!(
                    found,
                    "{label}: DOS F-key label {f_lbl:?} missing or clipped!"
                );
            }

            // 6. Top header title and refresh button must not overlap and must stay inside central_rect
            let mut title_rect = None;
            let mut refresh_rect = None;
            for cs in &out.shapes {
                if let egui::Shape::Text(ts) = &cs.shape {
                    let t = ts.galley.text();
                    let b = cs.shape.visual_bounding_rect();
                    if t == "파일 커맨더" {
                        title_rect = Some(b);
                    } else if t == "양쪽 새로고침" {
                        refresh_rect = Some(b);
                    }
                }
            }
            let tr = title_rect.expect("header title");
            let rr = refresh_rect.expect("refresh button");
            assert!(
                tr.right() < rr.left(),
                "{label}: header title {tr:?} overlaps refresh button {rr:?}"
            );
            assert!(
                rr.right() <= central_rect.right() + 1.0,
                "{label}: refresh button {rr:?} overflows central_rect {central_rect:?}"
            );

            // 7. Sort controls ("이름", "크기", "날짜") in active panes must fit unclipped inside their panes
            for (pane_name, pr, ready) in [("left", l_rect, true), ("right", r_rect, connected)] {
                if !ready {
                    continue;
                }
                for sort_lbl in ["이름", "크기", "날짜"] {
                    let ok = out.shapes.iter().any(|cs| {
                        if let egui::Shape::Text(ts) = &cs.shape {
                            if ts.galley.text() == sort_lbl {
                                let b = cs.shape.visual_bounding_rect();
                                return b.left() >= pr.left()
                                    && b.right() <= pr.right()
                                    && b.right() <= cs.clip_rect.right() + 0.5;
                            }
                        }
                        false
                    });
                    assert!(
                        ok,
                        "{label}: {pane_name} pane sort pill {sort_lbl:?} missing or clipped"
                    );
                }

                // Footer count must be visible inside pane bottom
                let footer_ok = out.shapes.iter().any(|cs| {
                    if let egui::Shape::Text(ts) = &cs.shape {
                        if ts.galley.text().starts_with("총 ") {
                            let b = cs.shape.visual_bounding_rect();
                            return b.left() >= pr.left()
                                && b.right() <= pr.right()
                                && b.bottom() <= pr.bottom() + 1.0
                                && b.bottom() <= cs.clip_rect.bottom() + 0.5;
                        }
                    }
                    false
                });
                assert!(
                    footer_ok,
                    "{label}: {pane_name} pane footer missing or clipped"
                );
            }

            // 8. Verify long filename text shapes never overlap their row's size label
            if connected {
                let mut long_name_rects = Vec::new();
                let mut size_rects = Vec::new();
                for cs in &out.shapes {
                    if let egui::Shape::Text(ts) = &cs.shape {
                        let txt = ts.galley.text();
                        let b = cs.shape.visual_bounding_rect().intersect(cs.clip_rect);
                        if txt.starts_with("very-long-korean")
                            || txt.starts_with("extremely_long_windows")
                        {
                            long_name_rects.push((txt.to_string(), b));
                        } else if txt == "145.3 MB" || txt == "803.0 MB" {
                            size_rects.push((txt.to_string(), b));
                        }
                    }
                }
                assert!(
                    !long_name_rects.is_empty(),
                    "{label}: expected long filename rows to render"
                );
                for (name_txt, nr) in &long_name_rects {
                    for (sz_txt, sr) in &size_rects {
                        let same_row = (nr.center().y - sr.center().y).abs() < 8.0;
                        let same_pane = (nr.left() < r_rect.left()) == (sr.left() < r_rect.left());
                        if same_row && same_pane {
                            assert!(
                                nr.right() <= sr.left() + 0.5,
                                "{label}: filename {name_txt:?} ({nr:?}) overlaps size {sz_txt:?} ({sr:?})"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn deep_breadcrumbs_and_light_theme_never_overflow_panes() {
        let ctx = egui::Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let mut app = setup_connected_app(&ctx, &tmp);
        app.sidebar_manual_collapsed = Some(false);
        app.theme_mode = ThemeMode::Light;
        app.palette = super::super::theme::apply_theme(&ctx, ThemeMode::Light);

        // Deep 10-level path with an 80-char segment
        let deep = r"C:\Users\leesy\OneDrive\Documents\Workspace\2026\Archive\very_long_folder_segment_name_without_breaks_0123456789_abcdefghijklmnopqrstuvwxyz\Final";
        app.commander.right.apply_dir_listing(FileListResponse {
            path: deep.into(),
            parent: Some(r"C:\Users\leesy".into()),
            entries: vec![make_entry(deep, "readme.md", false, 512, "\\")],
            writable: false,
        });

        let (central_rect, content_rect, _out) =
            run_files_frame(&ctx, &mut app, 840.0, 560.0, true);
        let r_rect = app.commander.right_pane_rect.unwrap();
        assert!(r_rect.right() <= central_rect.right() + 1.0);
        assert!(content_rect.bottom() <= central_rect.bottom() + 2.0);
    }

    #[test]
    fn interactive_shortcuts_row_click_and_scrollbar_marquee_guard_work() {
        let ctx = egui::Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let mut app = setup_connected_app(&ctx, &tmp);
        app.sidebar_manual_collapsed = Some(false);

        let run_with_events = |app: &mut LinkAnythingApp, events: Vec<egui::Event>| {
            let mut modifiers = Modifiers::NONE;
            for ev in &events {
                if let egui::Event::PointerButton { modifiers: m, .. }
                | egui::Event::Key { modifiers: m, .. } = ev
                {
                    modifiers = *m;
                }
            }
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 800.0))),
                modifiers,
                events,
                ..Default::default()
            };
            let pal = app.palette;
            ctx.run(raw, |ctx| {
                app.render_sidebar(ctx, &pal, true);
                let central_frame = egui::Frame::new()
                    .fill(pal.bg_canvas)
                    .inner_margin(Margin::same(16));
                egui::CentralPanel::default()
                    .frame(central_frame)
                    .show(ctx, |ui| {
                        app.render_files_tab(ui, &pal);
                    });
            })
        };

        // Stabilize layout and locate a real row ("crates")
        let mut out = run_with_events(&mut app, Vec::new());
        for _ in 0..2 {
            out = run_with_events(&mut app, Vec::new());
        }
        let crates_rect = out
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(ts) if ts.galley.text() == "crates" => {
                    Some(cs.shape.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("crates row text rendered");

        // 1. Clicking directly on row text selects "crates" (proving selectable_labels doesn't eat click)
        let click_pt = crates_rect.center();
        run_with_events(
            &mut app,
            vec![
                egui::Event::PointerMoved(click_pt),
                egui::Event::PointerButton {
                    pos: click_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        run_with_events(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: click_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(
            app.commander
                .left
                .selected
                .contains("/home/demo/projects/link-anything/crates"),
            "clicking row text should select crates, got {:?}",
            app.commander.left.selected
        );

        // 2. Pressing Tab switches active pane to Right, then back to Left
        let key_press = |key: Key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(app.commander.active_pane, PaneSide::Left);
        run_with_events(&mut app, vec![key_press(Key::Tab)]);
        assert_eq!(app.commander.active_pane, PaneSide::Right);
        assert!(
            ctx.memory(|m| m.focused()).is_none(),
            "Tab pane switch must not leave stray button focus"
        );
        run_with_events(&mut app, vec![key_press(Key::Tab)]);
        assert_eq!(app.commander.active_pane, PaneSide::Left);
        assert!(
            ctx.memory(|m| m.focused()).is_none(),
            "Tab pane switch back must not leave stray button focus"
        );

        // Space toggles current cursor selection and advances cursor
        let cursor_before = app.commander.left.cursor_idx;
        run_with_events(&mut app, vec![key_press(Key::Space)]);
        assert_eq!(app.commander.left.cursor_idx, cursor_before + 1);

        // Marquee rubber-band drag across multiple rows selects all spanned rows and preserves them on release
        let drag_start = Pos2::new(crates_rect.left() + 8.0, crates_rect.center().y);
        let drag_end = Pos2::new(
            crates_rect.left() + 40.0,
            crates_rect.center().y + ROW_HEIGHT * 2.5,
        );
        run_with_events(
            &mut app,
            vec![
                egui::Event::PointerMoved(drag_start),
                egui::Event::PointerButton {
                    pos: drag_start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        run_with_events(&mut app, vec![egui::Event::PointerMoved(drag_end)]);
        assert!(
            app.commander.left.selected.len() >= 3,
            "marquee drag across 3 rows should select >= 3 items, got {:?}",
            app.commander.left.selected
        );
        let selected_count_during_drag = app.commander.left.selected.len();
        run_with_events(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: drag_end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert_eq!(
            app.commander.left.selected.len(),
            selected_count_during_drag,
            "releasing marquee drag must not reset multi-selection"
        );

        // While mkdir text input is focused, Tab and Space must NOT fire commander shortcuts
        run_with_events(&mut app, vec![key_press(Key::F7)]);
        assert!(app.commander.left.mkdir_open);
        // One more frame lets request_focus take effect
        run_with_events(&mut app, Vec::new());
        run_with_events(&mut app, vec![key_press(Key::Tab)]);
        assert_eq!(
            app.commander.active_pane,
            PaneSide::Left,
            "Tab while mkdir TextEdit is focused must not switch pane"
        );
        run_with_events(&mut app, vec![key_press(Key::Escape)]);
        assert!(!app.commander.left.mkdir_open);

        run_with_events(&mut app, vec![key_press(Key::F8)]);
        assert!(app.commander.pending_delete.is_some());
        run_with_events(&mut app, vec![key_press(Key::Escape)]);
        assert!(app.commander.pending_delete.is_none());

        // 4. Dragging inside the right-edge scrollbar strip must NOT start a marquee drag
        let l_rect = app.commander.left_pane_rect.unwrap();
        let scrollbar_pt = Pos2::new(l_rect.right() - 12.0, crates_rect.center().y);
        run_with_events(
            &mut app,
            vec![
                egui::Event::PointerMoved(scrollbar_pt),
                egui::Event::PointerButton {
                    pos: scrollbar_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        assert!(
            app.commander.marquee.is_none(),
            "pressing on the scrollbar strip should not start marquee selection"
        );
        run_with_events(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: scrollbar_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
    }

    #[test]
    fn row_positions_stack_vertically_not_horizontally() {
        let ctx = egui::Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let mut app = setup_connected_app(&ctx, &tmp);
        app.sidebar_manual_collapsed = Some(false);

        let (_central, _content, out) = run_files_frame(&ctx, &mut app, 1240.0, 800.0, true);
        let l_rect = app.commander.left_pane_rect.unwrap();

        let mut left_row_ys: Vec<f32> = Vec::new();
        for cs in &out.shapes {
            if let egui::Shape::Text(ts) = &cs.shape {
                let txt = ts.galley.text();
                let b = cs.shape.visual_bounding_rect();
                if txt.starts_with("document_report_item_") && b.left() < l_rect.right() {
                    left_row_ys.push(b.top());
                }
            }
        }
        assert!(
            left_row_ys.len() >= 5,
            "expected multiple visible left rows, found {}",
            left_row_ys.len()
        );
        for pair in left_row_ys.windows(2) {
            assert!(
                pair[1] > pair[0] + 16.0,
                "rows should stack vertically, got y values {left_row_ys:?}"
            );
        }
    }

    #[test]
    fn sort_pills_render_left_to_right_and_never_overlap_search() {
        for (label, w, h, search_text) in [
            ("1240x800_empty_search", 1240.0_f32, 800.0_f32, ""),
            ("840x560_active_search", 840.0, 560.0, "abc"),
        ] {
            let ctx = egui::Context::default();
            let tmp = tempfile::tempdir().unwrap();
            let mut app = setup_connected_app(&ctx, &tmp);
            app.sidebar_manual_collapsed = Some(false);
            app.commander.left.search = search_text.into();
            app.commander.right.search = search_text.into();

            let (_central, _content, out) = run_files_frame(&ctx, &mut app, w, h, true);
            let l_rect = app.commander.left_pane_rect.unwrap();
            let r_rect = app.commander.right_pane_rect.unwrap();

            for (pane_name, pr) in [("left", l_rect), ("right", r_rect)] {
                let mut sort_name = None;
                let mut sort_size = None;
                let mut sort_date = None;
                let mut search_rect = None;
                let expected_search_txt = if search_text.is_empty() {
                    "필터 검색…"
                } else {
                    search_text
                };

                for cs in &out.shapes {
                    if let egui::Shape::Text(ts) = &cs.shape {
                        let b = cs.shape.visual_bounding_rect();
                        if b.left() < pr.left() || b.right() > pr.right() {
                            continue;
                        }
                        let t = ts.galley.text();
                        if t == expected_search_txt {
                            search_rect = Some(b);
                        } else if t == "날짜" {
                            sort_date = Some(b);
                        }
                    }
                }
                let date_r = sort_date
                    .unwrap_or_else(|| panic!("{label}/{pane_name}: missing sort pill '날짜'"));
                // Locate "이름" and "크기" on the SAME toolbar row as "날짜" (distinct from column header)
                for cs in &out.shapes {
                    if let egui::Shape::Text(ts) = &cs.shape {
                        let b = cs.shape.visual_bounding_rect();
                        if b.left() < pr.left()
                            || b.right() > pr.right()
                            || (b.center().y - date_r.center().y).abs() > 6.0
                        {
                            continue;
                        }
                        match ts.galley.text() {
                            "이름" => sort_name = Some(b),
                            "크기" => sort_size = Some(b),
                            _ => {}
                        }
                    }
                }

                let name_r = sort_name
                    .unwrap_or_else(|| panic!("{label}/{pane_name}: missing sort pill '이름'"));
                let size_r = sort_size
                    .unwrap_or_else(|| panic!("{label}/{pane_name}: missing sort pill '크기'"));
                let sr = search_rect
                    .unwrap_or_else(|| panic!("{label}/{pane_name}: missing search box text"));

                // Strict left-to-right order: search < 이름 < 크기 < 날짜
                assert!(
                    sr.right() < name_r.left(),
                    "{label}/{pane_name}: search {sr:?} overlaps sort '이름' {name_r:?}"
                );
                assert!(
                    name_r.right() < size_r.left() && size_r.right() < date_r.left(),
                    "{label}/{pane_name}: sort pills not ordered [이름|크기|날짜]: name={name_r:?}, size={size_r:?}, date={date_r:?}"
                );
                assert!(
                    date_r.right() <= pr.right(),
                    "{label}/{pane_name}: sort pill '날짜' overflows pane: {date_r:?} vs {pr:?}"
                );
            }

            // Clicking the "크기" pill in the left pane must update pane.sort to Size
            let size_click_pt = out
                .shapes
                .iter()
                .find_map(|cs| match &cs.shape {
                    egui::Shape::Text(ts) if ts.galley.text() == "크기" => {
                        let b = cs.shape.visual_bounding_rect();
                        // Pick toolbar pill (above column header y=185)
                        (b.left() < l_rect.right() && b.center().y < 185.0).then_some(b.center())
                    }
                    _ => None,
                })
                .expect("left pane '크기' sort pill");
            let mut run_ev = |events: Vec<egui::Event>| {
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))),
                    events,
                    ..Default::default()
                };
                let pal = app.palette;
                let _ = ctx.run(raw, |ctx| {
                    app.render_sidebar(ctx, &pal, true);
                    egui::CentralPanel::default()
                        .frame(
                            egui::Frame::new()
                                .fill(pal.bg_canvas)
                                .inner_margin(Margin::same(16)),
                        )
                        .show(ctx, |ui| {
                            app.render_files_tab(ui, &pal);
                        });
                });
            };
            run_ev(vec![
                egui::Event::PointerMoved(size_click_pt),
                egui::Event::PointerButton {
                    pos: size_click_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ]);
            run_ev(vec![egui::Event::PointerButton {
                pos: size_click_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }]);
            assert_eq!(
                app.commander.left.sort,
                FileSortMode::Size,
                "{label}: clicking '크기' pill should switch left sort mode"
            );
        }
    }

    #[test]
    fn many_windows_verbatim_roots_and_all_banners_never_overflow_or_overlap_footer() {
        let ctx = egui::Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let mut app = setup_connected_app(&ctx, &tmp);
        app.sidebar_manual_collapsed = Some(false);
        app.commander.active_pane = PaneSide::Right;
        app.commander.right.roots = (b'C'..=b'N')
            .map(|c| format!(r"\\?\{}:\Users\SharedFolder_{}", c as char, c as char))
            .collect();
        let verbatim_dir = r"\\?\C:\Users\SharedFolder_C\Projects\2026\DeepArchive";
        app.commander.right.apply_dir_listing(FileListResponse {
            path: verbatim_dir.into(),
            parent: Some(r"\\?\C:\Users\SharedFolder_C\Projects\2026".into()),
            entries: vec![
                make_entry(verbatim_dir, "WindowsBackupFolder", true, 0, "\\"),
                make_entry(verbatim_dir, "release_pkg.zip", false, 95_000_000, "\\"),
            ],
            writable: true,
        });
        app.commander.transfer = Some(TransferProgress {
            direction: TransferDirection::LocalToRemote,
            total_files: 12,
            completed_files: 4,
            bytes_done: 48_000_000,
            bytes_total: 152_400_123,
            current_item: "very-long-korean-filename-프로젝트-백업-2026-12-09.tar.gz".into(),
        });
        app.commander.pending_delete = Some(PendingDelete {
            side: PaneSide::Left,
            paths: vec!["/home/demo/projects/link-anything/crates".into()],
            summary_label: "'very-long-korean-filename-프로젝트-백업.tar.gz' 외 3개".into(),
        });
        app.commander.left.mkdir_open = true;
        app.commander.left.error = Some(
            "샘플 오류 메시지 테스트: 원격 호스트 쓰기 권한 확인이 필요합니다 (아주 긴 오류 메시지)"
                .into(),
        );
        app.commander.right.renaming_path = Some(format!(r"{verbatim_dir}\WindowsBackupFolder"));
        app.commander.right.rename_draft = "WindowsBackupFolder".into();

        let (central_rect, content_rect, out) = run_files_frame(&ctx, &mut app, 840.0, 560.0, true);
        let l_rect = app.commander.left_pane_rect.unwrap();
        let r_rect = app.commander.right_pane_rect.unwrap();

        // 1. Content (panes + bottom F-key bar) must NEVER overflow central_rect
        assert!(
            content_rect.bottom() <= central_rect.bottom() + 1.0,
            "many roots + overlays overflowed central_rect: content={content_rect:?} central={central_rect:?}"
        );
        assert!(
            content_rect.right() <= central_rect.right() + 1.0,
            "horizontal overflow: content={content_rect:?} central={central_rect:?}"
        );

        // 2. All 8 DOS F-key labels must remain visible & unclipped
        for &(_, f_lbl, _) in FKEY_SPECS {
            let found = out.shapes.iter().any(|cs| {
                if let egui::Shape::Text(ts) = &cs.shape {
                    if ts.galley.text() == f_lbl {
                        let b = cs.shape.visual_bounding_rect();
                        return b.bottom() <= central_rect.bottom() + 1.0
                            && b.bottom() <= cs.clip_rect.bottom() + 0.5;
                    }
                }
                false
            });
            assert!(
                found,
                "F-key {f_lbl:?} disappeared or clipped with 12 roots + all banners"
            );
        }

        // 3. Column header must stay strictly ABOVE the pane footer in BOTH panes (zero overlap)
        for (pane_name, pr) in [("left", l_rect), ("right", r_rect)] {
            let mut col_hdr_y = None;
            let mut footer_y = None;
            for cs in &out.shapes {
                if let egui::Shape::Text(ts) = &cs.shape {
                    let b = cs.shape.visual_bounding_rect();
                    if b.left() < pr.left() || b.right() > pr.right() {
                        continue;
                    }
                    let t = ts.galley.text();
                    if t == "크기" && b.center().y > pr.top() + 120.0 {
                        col_hdr_y = Some(b);
                    } else if t.starts_with("총 ") {
                        footer_y = Some(b);
                    }
                }
            }
            let ch = col_hdr_y.unwrap_or_else(|| panic!("{pane_name}: missing column header"));
            let ft = footer_y.unwrap_or_else(|| panic!("{pane_name}: missing footer"));
            assert!(
                ch.bottom() + 20.0 < ft.top(),
                "{pane_name}: column header {ch:?} too close to / overlapping footer {ft:?} (list collapsed!)"
            );
        }

        // 4. Verbatim `\\?\` prefix must NOT leak into visible root/breadcrumb labels
        let has_verbatim_text = out.shapes.iter().any(
            |cs| matches!(&cs.shape, egui::Shape::Text(ts) if ts.galley.text().contains(r"\\?\")),
        );
        assert!(
            !has_verbatim_text,
            "verbatim \\\\?\\ prefix should be stripped from displayed root/breadcrumb labels"
        );

        // 5. Right pane compact active header ("활성" + "쓰기" + "원격 · ...") must not overlap
        let mut active_badge = None;
        let mut write_badge = None;
        let mut remote_title = None;
        for cs in &out.shapes {
            if let egui::Shape::Text(ts) = &cs.shape {
                let b = cs.shape.visual_bounding_rect();
                if b.left() < r_rect.left() || b.top() > r_rect.top() + 40.0 {
                    continue;
                }
                match ts.galley.text() {
                    "활성" => active_badge = Some(b),
                    "쓰기" => write_badge = Some(b),
                    t if t.starts_with("원격 · ") => remote_title = Some(b),
                    _ => {}
                }
            }
        }
        let ab = active_badge.expect("compact active badge '활성' in narrow right pane");
        let wb = write_badge.expect("compact write badge '쓰기' in narrow right pane");
        let rt = remote_title.expect("compact remote title '원격 · ...' in narrow right pane");
        assert!(
            rt.right() < ab.left() && ab.right() < wb.left(),
            "narrow right pane header overlap: title={rt:?}, active={ab:?}, write={wb:?}"
        );
    }

    #[test]
    fn hidpi_scale_factors_and_themes_keep_layout_clean() {
        for scale in [1.25_f32, 1.5, 2.0] {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let ctx = egui::Context::default();
                let tmp = tempfile::tempdir().unwrap();
                let mut app = setup_connected_app(&ctx, &tmp);
                app.sidebar_manual_collapsed = Some(false);
                app.theme_mode = mode;
                app.palette = super::super::theme::apply_theme(&ctx, mode);

                let mut central_rect = Rect::NOTHING;
                let mut content_rect = Rect::NOTHING;
                let mut last_out = None;
                for _ in 0..3 {
                    let mut raw = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(840.0, 560.0))),
                        ..Default::default()
                    };
                    raw.viewports
                        .entry(egui::ViewportId::ROOT)
                        .or_default()
                        .native_pixels_per_point = Some(scale);
                    let pal = app.palette;
                    let out = ctx.run(raw, |ctx| {
                        app.render_sidebar(ctx, &pal, true);
                        egui::CentralPanel::default()
                            .frame(
                                egui::Frame::new()
                                    .fill(pal.bg_canvas)
                                    .inner_margin(Margin::same(16)),
                            )
                            .show(ctx, |ui| {
                                central_rect = ui.max_rect();
                                app.render_files_tab(ui, &pal);
                                content_rect = ui.min_rect();
                            });
                    });
                    last_out = Some(out);
                }
                let out = last_out.unwrap();
                let l_rect = app.commander.left_pane_rect.unwrap();
                let r_rect = app.commander.right_pane_rect.unwrap();
                assert!(!l_rect.intersects(r_rect), "scale={scale} mode={mode:?}");
                assert!(
                    content_rect.right() <= central_rect.right() + 1.5
                        && content_rect.bottom() <= central_rect.bottom() + 1.5,
                    "scale={scale} mode={mode:?}: content={content_rect:?} central={central_rect:?}"
                );
                for &(_, f_lbl, _) in FKEY_SPECS {
                    let ok = out.shapes.iter().any(|cs| {
                        matches!(&cs.shape, egui::Shape::Text(ts) if ts.galley.text() == f_lbl)
                    });
                    assert!(ok, "scale={scale} mode={mode:?}: missing F-key {f_lbl:?}");
                }
            }
        }
    }

    #[test]
    fn overlay_isolation_escape_tab_focus_drag_and_readonly_guards_work() {
        let ctx = egui::Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let mut app = setup_connected_app(&ctx, &tmp);
        app.sidebar_manual_collapsed = Some(false);

        let run_with_events = |app: &mut LinkAnythingApp, events: Vec<egui::Event>| {
            let mut modifiers = Modifiers::NONE;
            for ev in &events {
                if let egui::Event::PointerButton { modifiers: m, .. }
                | egui::Event::Key { modifiers: m, .. } = ev
                {
                    modifiers = *m;
                }
            }
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 800.0))),
                modifiers,
                events,
                ..Default::default()
            };
            let pal = app.palette;
            ctx.run(raw, |ctx| {
                app.render_sidebar(ctx, &pal, app.is_viewer_connected());
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(pal.bg_canvas)
                            .inner_margin(Margin::same(16)),
                    )
                    .show(ctx, |ui| {
                        app.render_files_tab(ui, &pal);
                    });
            })
        };

        let key_press = |key: Key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };

        let mut out = run_with_events(&mut app, Vec::new());
        for _ in 0..2 {
            out = run_with_events(&mut app, Vec::new());
        }
        let r_rect = app.commander.right_pane_rect.unwrap();
        let crates_rect = out
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(ts) if ts.galley.text() == "crates" => {
                    Some(cs.shape.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("crates row");
        let search_rect = out
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(ts) if ts.galley.text() == "필터 검색…" => {
                    let b = cs.shape.visual_bounding_rect();
                    (b.left() < r_rect.left()).then_some(b)
                }
                _ => None,
            })
            .expect("left search box");

        // 1. Clicking over right pane while command_palette is open must NOT activate right pane or start drag
        app.command_palette.open = true;
        assert_eq!(app.commander.active_pane, PaneSide::Left);
        let right_pt = Pos2::new(r_rect.center().x, crates_rect.center().y);
        run_with_events(
            &mut app,
            vec![
                egui::Event::PointerMoved(right_pt),
                egui::Event::PointerButton {
                    pos: right_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        assert_eq!(
            app.commander.active_pane,
            PaneSide::Left,
            "command palette open must block pane activation underneath"
        );
        assert!(app.commander.marquee.is_none());
        assert!(app.commander.cross_drag.is_none());
        run_with_events(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: right_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        app.command_palette.open = false;

        // 2. Escape while search TextEdit is focused must unfocus search WITHOUT clearing file selection
        app.commander
            .left
            .selected
            .insert("/home/demo/projects/link-anything/crates".into());
        let search_pt = search_rect.center();
        run_with_events(
            &mut app,
            vec![
                egui::Event::PointerMoved(search_pt),
                egui::Event::PointerButton {
                    pos: search_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: search_pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        run_with_events(&mut app, Vec::new());
        assert!(is_commander_search_focused(&ctx));
        run_with_events(&mut app, vec![key_press(Key::Escape)]);
        assert!(!is_commander_search_focused(&ctx));
        assert!(
            app.commander
                .left
                .selected
                .contains("/home/demo/projects/link-anything/crates"),
            "Escape from search must preserve selected files"
        );

        // 3. Tab while mkdir TextEdit is focused must keep focus on mkdir (no focus leak to buttons)
        run_with_events(&mut app, vec![key_press(Key::F7)]);
        run_with_events(&mut app, Vec::new());
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(commander_text_id(PaneSide::Left, "mkdir"))
        );
        run_with_events(&mut app, vec![key_press(Key::Tab)]);
        assert_eq!(app.commander.active_pane, PaneSide::Left);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(commander_text_id(PaneSide::Left, "mkdir")),
            "Tab inside mkdir input must not leak focus to toolbar buttons"
        );
        assert!(
            app.commander.left.mkdir_draft.is_empty(),
            "Tab inside mkdir input must not insert a literal tab character"
        );

        // 4. Escape cancels stale mkdir open in the OPPOSITE pane too
        app.commander.active_pane = PaneSide::Right;
        run_with_events(&mut app, vec![key_press(Key::Escape)]);
        assert!(
            !app.commander.left.mkdir_open,
            "Escape should cancel stale mkdir even if active pane switched"
        );
        app.commander.active_pane = PaneSide::Left;

        // 5. F2 rename after marquee selection works even when cursor_idx is still on ".." (0)
        app.commander.left.cursor_idx = 0;
        app.commander.left.selected.clear();
        app.commander
            .left
            .selected
            .insert("/home/demo/projects/link-anything/crates".into());
        run_with_events(&mut app, vec![key_press(Key::F2)]);
        assert_eq!(
            app.commander.left.renaming_path.as_deref(),
            Some("/home/demo/projects/link-anything/crates"),
            "F2 should fall back to selected item when cursor is on '..'"
        );
        assert_eq!(app.commander.left.cursor_idx, 1);
        run_with_events(&mut app, vec![key_press(Key::Escape)]);
        assert!(app.commander.left.renaming_path.is_none());

        // 6. Ctrl+press+drag on an already-selected item starts additive marquee, NOT cross-pane drag
        let click_pt = crates_rect.center();
        run_with_events(
            &mut app,
            vec![
                egui::Event::PointerMoved(click_pt),
                egui::Event::PointerButton {
                    pos: click_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::CTRL,
                },
            ],
        );
        assert!(
            app.commander.cross_drag.is_none(),
            "Ctrl+press on selected row must not initiate CrossPaneDrag"
        );
        assert!(app.commander.marquee.is_some());
        run_with_events(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: click_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::CTRL,
            }],
        );

        // 7. Multi-row marquee drifting into opposite pane must NOT hijack into 1-item CrossPaneDrag
        app.commander.left.clear_selection();
        let drag_start = Pos2::new(crates_rect.left() + 8.0, crates_rect.center().y);
        let drag_mid = Pos2::new(
            crates_rect.left() + 40.0,
            crates_rect.center().y + ROW_HEIGHT * 2.5,
        );
        let drag_right = Pos2::new(r_rect.center().x, drag_mid.y);
        run_with_events(
            &mut app,
            vec![
                egui::Event::PointerMoved(drag_start),
                egui::Event::PointerButton {
                    pos: drag_start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        run_with_events(&mut app, vec![egui::Event::PointerMoved(drag_mid)]);
        assert!(app.commander.left.selected.len() >= 3);
        run_with_events(&mut app, vec![egui::Event::PointerMoved(drag_right)]);
        assert!(
            app.commander.cross_drag.is_none(),
            "multi-row marquee drifting over opposite pane must not convert to single-file transfer"
        );
        assert!(app.commander.left.selected.len() >= 3);
        run_with_events(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: drag_right,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );

        // 8. Focus loss (no primary_released) must clear stuck drag state
        app.commander.cross_drag = Some(CrossPaneDrag {
            source: PaneSide::Left,
            items: vec![TransferSourceItem {
                path: "/home/demo/projects/link-anything/crates".into(),
                name: "crates".into(),
                is_dir: true,
            }],
            origin: click_pt,
            active: true,
        });
        run_with_events(&mut app, Vec::new());
        assert!(
            app.commander.cross_drag.is_none(),
            "stale CrossPaneDrag must reset when pointer is no longer down"
        );

        // 9. Read-only remote right pane blocks F2/F7/F8 with warning toast
        app.commander.active_pane = PaneSide::Right;
        app.commander.right.writable = false;
        run_with_events(&mut app, vec![key_press(Key::F7)]);
        assert!(!app.commander.right.mkdir_open);
        run_with_events(&mut app, vec![key_press(Key::F2)]);
        assert!(app.commander.right.renaming_path.is_none());
        run_with_events(&mut app, vec![key_press(Key::F8)]);
        assert!(app.commander.pending_delete.is_none());

        // 10. Disconnected right pane blocks bottom F-key bar F7 click too
        app.session = None;
        app.commander.right.reset_remote();
        let out_disc = run_with_events(&mut app, Vec::new());
        let f7_pt = out_disc
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(ts) if ts.galley.text() == "새폴더" => {
                    Some(cs.shape.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("F7 button");
        run_with_events(
            &mut app,
            vec![
                egui::Event::PointerMoved(f7_pt),
                egui::Event::PointerButton {
                    pos: f7_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        run_with_events(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: f7_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(
            !app.commander.right.mkdir_open,
            "clicking F7 while disconnected right pane is active must not open mkdir"
        );
    }

    #[test]
    fn scrolled_hundred_files_marquee_rename_and_cross_pane_drag_transfer() {
        let ctx = egui::Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let mut app = setup_connected_app(&ctx, &tmp);
        app.sidebar_manual_collapsed = Some(false);

        let dir = "/home/demo/projects/link-anything";
        let many_entries: Vec<FileEntry> = (0..120)
            .map(|i| make_entry(dir, &format!("bulk_asset_{i:03}.dat"), false, 8192 + i, "/"))
            .collect();
        app.commander.left.apply_dir_listing(FileListResponse {
            path: dir.into(),
            parent: Some("/home/demo/projects".into()),
            entries: many_entries,
            writable: true,
        });

        let mut sim_time = 0.0_f64;
        let mut run_with_events = |app: &mut LinkAnythingApp, events: Vec<egui::Event>| {
            sim_time += 0.1;
            let mut modifiers = Modifiers::NONE;
            for ev in &events {
                if let egui::Event::PointerButton { modifiers: m, .. }
                | egui::Event::Key { modifiers: m, .. } = ev
                {
                    modifiers = *m;
                }
            }
            let raw = egui::RawInput {
                time: Some(sim_time),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 800.0))),
                modifiers,
                events,
                ..Default::default()
            };
            let pal = app.palette;
            ctx.run(raw, |ctx| {
                app.render_sidebar(ctx, &pal, true);
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(pal.bg_canvas)
                            .inner_margin(Margin::same(16)),
                    )
                    .show(ctx, |ui| {
                        app.render_files_tab(ui, &pal);
                    });
            })
        };

        let key_press = |key: Key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };

        // Jump to bottom of 120-item folder via End; advance simulated clock for ScrollArea animation
        run_with_events(&mut app, Vec::new());
        run_with_events(&mut app, vec![key_press(Key::End)]);
        let mut out = run_with_events(&mut app, Vec::new());
        for _ in 0..6 {
            out = run_with_events(&mut app, Vec::new());
        }
        assert_eq!(app.commander.left.cursor_idx, 120);

        let last_rect = out
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(ts) if ts.galley.text() == "bulk_asset_119.dat" => {
                    Some(cs.shape.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("scrolled-to bottom item bulk_asset_119.dat should be visible");
        let l_rect = app.commander.left_pane_rect.unwrap();
        let r_rect = app.commander.right_pane_rect.unwrap();
        assert!(
            last_rect.top() >= l_rect.top() && last_rect.bottom() <= l_rect.bottom(),
            "scrolled bottom row {last_rect:?} must stay inside left pane {l_rect:?}"
        );

        // Press F2 while scrolled to bottom -> opens rename on bulk_asset_119.dat inside viewport
        run_with_events(&mut app, vec![key_press(Key::F2)]);
        let out_ren = run_with_events(&mut app, Vec::new());
        assert_eq!(
            app.commander.left.renaming_path.as_deref(),
            Some("/home/demo/projects/link-anything/bulk_asset_119.dat")
        );
        let ren_visible = out_ren.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::Shape::Text(ts) if ts.galley.text() == "bulk_asset_119.dat"
                && cs.shape.visual_bounding_rect().bottom() <= l_rect.bottom())
        });
        assert!(
            ren_visible,
            "inline rename box must be visible when scrolled"
        );
        run_with_events(&mut app, vec![key_press(Key::Escape)]);
        assert!(app.commander.left.renaming_path.is_none());

        // Marquee drag across bottom scrolled rows selects visible scrolled items accurately
        let drag_start = Pos2::new(
            last_rect.left() + 8.0,
            last_rect.center().y - ROW_HEIGHT * 2.0,
        );
        let drag_end = Pos2::new(last_rect.left() + 40.0, last_rect.center().y);
        run_with_events(
            &mut app,
            vec![
                egui::Event::PointerMoved(drag_start),
                egui::Event::PointerButton {
                    pos: drag_start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        run_with_events(&mut app, vec![egui::Event::PointerMoved(drag_end)]);
        run_with_events(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: drag_end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(
            app.commander
                .left
                .selected
                .contains("/home/demo/projects/link-anything/bulk_asset_119.dat")
                && app.commander.left.selected.len() >= 2,
            "scrolled marquee should select scrolled bottom items, got {:?}",
            app.commander.left.selected
        );

        // Cross-pane drag from selected scrolled row to right pane renders "전송" badge and starts LocalToRemote transfer
        let start_pt = last_rect.center();
        let drop_pt = r_rect.center();
        run_with_events(
            &mut app,
            vec![
                egui::Event::PointerMoved(start_pt),
                egui::Event::PointerButton {
                    pos: start_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let drag_out = run_with_events(&mut app, vec![egui::Event::PointerMoved(drop_pt)]);
        let has_transfer_badge = drag_out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::Shape::Text(ts) if ts.galley.text().ends_with("개 항목 전송"))
        });
        assert!(
            has_transfer_badge,
            "cross-pane drag should render accurate 'N개 항목 전송' badge"
        );
        run_with_events(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: drop_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        let prog = app
            .commander
            .transfer
            .as_ref()
            .expect("dropping selected items onto right pane must start transfer");
        assert_eq!(prog.direction, TransferDirection::LocalToRemote);
        assert!(prog.total_files >= 2);
    }
}
