use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use egui::{Pos2, Rect};
use link_protocol::{FileEntry, FileListResponse};

use crate::config::default_home_dir;

use super::i18n::{key, t, tf};
use super::FileSortMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneSide {
    Left,
    Right,
}

impl PaneSide {
    pub fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommanderItem {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_parent: bool,
    pub size: u64,
    pub modified_ts: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferDirection {
    LocalToRemote,
    RemoteToLocal,
}

impl TransferDirection {
    pub fn label(self) -> &'static str {
        match self {
            Self::LocalToRemote => t("보내는 중"),
            Self::RemoteToLocal => t("받는 중"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferSourceItem {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct TransferProgress {
    pub direction: TransferDirection,
    pub total_files: usize,
    pub completed_files: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current_item: String,
}

#[derive(Debug, Clone)]
pub struct TransferSummary {
    pub direction: TransferDirection,
    pub files_ok: usize,
    pub dirs_ok: usize,
    pub bytes: u64,
    pub errors: Vec<String>,
    pub dest_dir: String,
}

#[derive(Debug, Clone)]
pub struct PendingDelete {
    pub side: PaneSide,
    pub paths: Vec<String>,
    pub summary_label: String,
}

#[derive(Debug, Clone)]
pub struct MarqueeDrag {
    pub side: PaneSide,
    pub origin: Pos2,
    pub current: Pos2,
    pub additive: bool,
    pub base_selected: BTreeSet<String>,
    pub started_on_item: Option<TransferSourceItem>,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct CrossPaneDrag {
    pub source: PaneSide,
    pub items: Vec<TransferSourceItem>,
    pub origin: Pos2,
    pub active: bool,
}

pub struct PaneState {
    pub roots: Vec<String>,
    pub current_dir: String,
    pub parent_dir: Option<String>,
    pub entries: Vec<FileEntry>,
    pub loading: bool,
    pub error: Option<String>,
    pub writable: bool,
    pub search: String,
    pub sort: FileSortMode,
    pub cursor_idx: usize,
    pub anchor_idx: Option<usize>,
    pub selected: BTreeSet<String>,
    pub scroll_to_cursor: bool,
    pub renaming_path: Option<String>,
    pub rename_draft: String,
    pub rename_focus_requested: bool,
    pub mkdir_open: bool,
    pub mkdir_draft: String,
    pub mkdir_focus_requested: bool,
}

impl Default for PaneState {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            current_dir: String::new(),
            parent_dir: None,
            entries: Vec::new(),
            loading: false,
            error: None,
            writable: true,
            search: String::new(),
            sort: FileSortMode::Name,
            cursor_idx: 0,
            anchor_idx: None,
            selected: BTreeSet::new(),
            scroll_to_cursor: false,
            renaming_path: None,
            rename_draft: String::new(),
            rename_focus_requested: false,
            mkdir_open: false,
            mkdir_draft: String::new(),
            mkdir_focus_requested: false,
        }
    }
}

impl PaneState {
    pub fn reset_remote(&mut self) {
        self.roots.clear();
        self.current_dir.clear();
        self.parent_dir = None;
        self.entries.clear();
        self.loading = false;
        self.error = None;
        self.writable = false;
        self.cursor_idx = 0;
        self.anchor_idx = None;
        self.selected.clear();
        self.renaming_path = None;
        self.mkdir_open = false;
    }

    pub fn apply_dir_listing(&mut self, list: FileListResponse) {
        let same_dir = self.current_dir == list.path;
        self.current_dir = list.path;
        self.parent_dir = list.parent;
        self.entries = list.entries;
        self.writable = list.writable;
        self.loading = false;
        self.error = None;

        if same_dir {
            let valid: BTreeSet<&str> = self.entries.iter().map(|e| e.path.as_str()).collect();
            self.selected.retain(|p| valid.contains(p.as_str()));
        } else {
            self.selected.clear();
            self.cursor_idx = 0;
            self.anchor_idx = None;
        }
        let vis_len = self.visible_items().len();
        self.clamp_cursor(vis_len);
    }

    pub fn visible_items(&self) -> Vec<CommanderItem> {
        let q = self.search.trim().to_ascii_lowercase();
        let mut out = Vec::with_capacity(self.entries.len() + 1);
        if let Some(parent) = &self.parent_dir {
            out.push(CommanderItem {
                name: "..".to_string(),
                path: parent.clone(),
                is_dir: true,
                is_parent: true,
                size: 0,
                modified_ts: None,
            });
        }
        for e in &self.entries {
            if !q.is_empty() && !e.name.to_ascii_lowercase().contains(&q) {
                continue;
            }
            out.push(CommanderItem {
                name: e.name.clone(),
                path: e.path.clone(),
                is_dir: e.is_dir,
                is_parent: false,
                size: e.size,
                modified_ts: e.modified_ts,
            });
        }
        out
    }

    pub fn clamp_cursor(&mut self, len: usize) {
        if len == 0 {
            self.cursor_idx = 0;
        } else if self.cursor_idx >= len {
            self.cursor_idx = len - 1;
        }
    }

    pub fn move_cursor(&mut self, delta: isize, extend_shift: bool, visible: &[CommanderItem]) {
        if visible.is_empty() {
            self.cursor_idx = 0;
            return;
        }
        let prev = self.cursor_idx.min(visible.len() - 1);
        let next = (prev as isize + delta).clamp(0, (visible.len() - 1) as isize) as usize;
        self.jump_cursor(next, extend_shift, visible);
    }

    pub fn jump_cursor(
        &mut self,
        target_idx: usize,
        extend_shift: bool,
        visible: &[CommanderItem],
    ) {
        if visible.is_empty() {
            self.cursor_idx = 0;
            return;
        }
        let prev = self.cursor_idx.min(visible.len() - 1);
        let next = target_idx.min(visible.len() - 1);
        if extend_shift {
            let anchor = self.anchor_idx.unwrap_or(prev);
            self.anchor_idx = Some(anchor);
            self.select_range(anchor, next, visible);
        } else {
            self.anchor_idx = Some(next);
        }
        self.cursor_idx = next;
        self.scroll_to_cursor = true;
    }

    pub fn click_row(&mut self, idx: usize, ctrl: bool, shift: bool, visible: &[CommanderItem]) {
        let Some(item) = visible.get(idx) else {
            return;
        };
        if shift {
            let anchor = self.anchor_idx.unwrap_or(self.cursor_idx);
            self.anchor_idx = Some(anchor);
            self.select_range(anchor, idx, visible);
            self.cursor_idx = idx;
        } else if ctrl {
            if !item.is_parent && !self.selected.remove(&item.path) {
                self.selected.insert(item.path.clone());
            }
            self.cursor_idx = idx;
            self.anchor_idx = Some(idx);
        } else {
            self.selected.clear();
            if !item.is_parent {
                self.selected.insert(item.path.clone());
            }
            self.cursor_idx = idx;
            self.anchor_idx = Some(idx);
        }
    }

    pub fn toggle_cursor_selection_and_advance(&mut self, visible: &[CommanderItem]) {
        if visible.is_empty() {
            return;
        }
        let idx = self.cursor_idx.min(visible.len() - 1);
        if let Some(item) = visible.get(idx) {
            if !item.is_parent && !self.selected.remove(&item.path) {
                self.selected.insert(item.path.clone());
            }
        }
        if idx + 1 < visible.len() {
            self.cursor_idx = idx + 1;
            self.scroll_to_cursor = true;
        }
    }

    pub fn select_all(&mut self, visible: &[CommanderItem]) {
        self.selected.clear();
        for item in visible {
            if !item.is_parent {
                self.selected.insert(item.path.clone());
            }
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor_idx = None;
    }

    pub fn apply_marquee_rect(
        &mut self,
        rect: Rect,
        row_rects: &[(usize, Rect)],
        visible: &[CommanderItem],
        additive: bool,
        base: &BTreeSet<String>,
    ) {
        self.selected = if additive {
            base.clone()
        } else {
            BTreeSet::new()
        };
        for &(idx, row_rect) in row_rects {
            if row_rect.intersects(rect) {
                if let Some(item) = visible.get(idx) {
                    if !item.is_parent {
                        self.selected.insert(item.path.clone());
                    }
                }
            }
        }
    }

    pub fn action_targets(&self, visible: &[CommanderItem]) -> Vec<TransferSourceItem> {
        if !self.selected.is_empty() {
            let mut out = Vec::new();
            for item in visible {
                if !item.is_parent && self.selected.contains(&item.path) {
                    out.push(TransferSourceItem {
                        path: item.path.clone(),
                        name: item.name.clone(),
                        is_dir: item.is_dir,
                    });
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
        if let Some(item) = visible.get(self.cursor_idx) {
            if !item.is_parent {
                return vec![TransferSourceItem {
                    path: item.path.clone(),
                    name: item.name.clone(),
                    is_dir: item.is_dir,
                }];
            }
        }
        Vec::new()
    }

    pub fn selected_stats(&self, visible: &[CommanderItem]) -> (usize, u64) {
        let mut count = 0usize;
        let mut bytes = 0u64;
        for item in visible {
            if !item.is_parent && self.selected.contains(&item.path) {
                count += 1;
                if !item.is_dir {
                    bytes = bytes.saturating_add(item.size);
                }
            }
        }
        (count, bytes)
    }

    fn select_range(&mut self, a: usize, b: usize, visible: &[CommanderItem]) {
        self.selected.clear();
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        for item in visible.iter().take(hi + 1).skip(lo) {
            if !item.is_parent {
                self.selected.insert(item.path.clone());
            }
        }
    }
}

pub struct CommanderState {
    pub active_pane: PaneSide,
    pub left: PaneState,
    pub right: PaneState,
    pub transfer: Option<TransferProgress>,
    pub pending_delete: Option<PendingDelete>,
    pub marquee: Option<MarqueeDrag>,
    pub cross_drag: Option<CrossPaneDrag>,
    pub left_pane_rect: Option<Rect>,
    pub right_pane_rect: Option<Rect>,
}

impl Default for CommanderState {
    fn default() -> Self {
        Self {
            active_pane: PaneSide::Left,
            left: PaneState::default(),
            right: PaneState {
                writable: false,
                ..Default::default()
            },
            transfer: None,
            pending_delete: None,
            marquee: None,
            cross_drag: None,
            left_pane_rect: None,
            right_pane_rect: None,
        }
    }
}

impl CommanderState {
    pub fn pane(&self, side: PaneSide) -> &PaneState {
        match side {
            PaneSide::Left => &self.left,
            PaneSide::Right => &self.right,
        }
    }

    pub fn pane_mut(&mut self, side: PaneSide) -> &mut PaneState {
        match side {
            PaneSide::Left => &mut self.left,
            PaneSide::Right => &mut self.right,
        }
    }
}

/// Discovers browsable root directories on the local host OS.
pub fn local_roots() -> Vec<String> {
    let mut roots = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if p.exists() {
            let s = p.to_string_lossy().into_owned();
            if !roots.contains(&s) {
                roots.push(s);
            }
        }
    };

    push_unique(default_home_dir());

    #[cfg(target_os = "windows")]
    {
        for drive in b'A'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", drive as char));
            if root.exists() {
                push_unique(root);
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        push_unique(PathBuf::from("/"));
        for extra in ["/mnt", "/media", "/Volumes"] {
            push_unique(PathBuf::from(extra));
        }
    }

    roots
}

pub fn list_local_dir(dir: &Path, sort: FileSortMode) -> Result<FileListResponse> {
    let canon = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if !canon.is_dir() {
        bail!(tf!("폴더가 아닙니다: {path}", path = canon.display()));
    }

    let read_dir = fs::read_dir(&canon)
        .with_context(|| tf!("폴더를 열지 못했습니다: {path}", path = canon.display()))?;
    let mut entries = Vec::new();
    for item in read_dir.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        let Ok(meta) = item.metadata() else {
            continue;
        };
        let path = item.path();
        entries.push(build_local_file_entry(&name, &path, &meta));
    }

    entries.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| match sort {
            FileSortMode::Size => b.size.cmp(&a.size),
            FileSortMode::Modified => b.modified_ts.cmp(&a.modified_ts),
            FileSortMode::Name => a
                .name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase()),
        })
    });

    let parent = canon
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|p| !p.is_empty());

    Ok(FileListResponse {
        path: canon.to_string_lossy().into_owned(),
        parent,
        entries,
        writable: true,
    })
}

fn build_local_file_entry(name: &str, path: &Path, meta: &fs::Metadata) -> FileEntry {
    let is_dir = meta.is_dir();
    let modified_ts = meta.modified().ok().map(|t| {
        let dt: DateTime<Utc> = t.into();
        dt.timestamp()
    });
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let is_image = !is_dir
        && matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg"
        );
    let is_video =
        !is_dir && matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v");
    let is_pdf = !is_dir && ext == "pdf";
    let is_text = !is_dir
        && matches!(
            ext.as_str(),
            "txt"
                | "md"
                | "rs"
                | "ts"
                | "js"
                | "json"
                | "toml"
                | "yaml"
                | "yml"
                | "py"
                | "sh"
                | "log"
                | "csv"
        );

    FileEntry {
        name: name.to_string(),
        path: path.to_string_lossy().into_owned(),
        is_dir,
        size: if is_dir { 0 } else { meta.len() },
        modified_ts,
        mime: String::new(),
        is_image,
        is_video,
        is_pdf,
        is_text,
    }
}

pub fn validate_child_name(raw: &str) -> Result<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        bail!(t("쓸 수 없는 이름입니다."));
    }
    Ok(trimmed)
}

pub fn local_mkdir(dir: &Path, name: &str) -> Result<PathBuf> {
    let clean = validate_child_name(name)?;
    let dst = dir.join(clean);
    fs::create_dir(&dst)
        .with_context(|| tf!("폴더를 만들지 못했습니다: {why}", why = dst.display()))?;
    Ok(dst)
}

pub fn local_rename(path: &Path, new_name: &str) -> Result<PathBuf> {
    let clean = validate_child_name(new_name)?;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!(t("맨 위 폴더의 이름은 바꿀 수 없습니다.")))?;
    let dst = parent.join(clean);
    fs::rename(path, &dst)
        .with_context(|| tf!("이름을 바꾸지 못했습니다: {why}", why = path.display()))?;
    Ok(dst)
}

pub fn local_delete(paths: &[String]) -> Result<usize> {
    let mut removed = 0usize;
    for raw in paths {
        let p = Path::new(raw);
        let deleted = if p.is_dir() {
            fs::remove_dir_all(p)
        } else {
            fs::remove_file(p)
        };
        deleted.with_context(|| tf!("삭제하지 못했습니다: {path}", path = p.display()))?;
        removed += 1;
    }
    Ok(removed)
}

/// Why nothing can be changed in the folders of the other computer.
pub const REMOTE_READ_ONLY: &str = key(
    "상대 PC가 파일 바꾸기를 허용하지 않습니다. 상대 PC의 '이 PC' 화면에서 '파일 바꾸기'를 켜 주세요.",
);

pub fn format_friendly_file_error(raw: &str) -> String {
    if raw.contains("File modification disabled by host") || raw.contains("403 Forbidden") {
        return t(REMOTE_READ_ONLY).to_string();
    }
    raw.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Vec2;

    fn sample_pane() -> PaneState {
        let mut p = PaneState::default();
        p.apply_dir_listing(FileListResponse {
            path: "/work".into(),
            parent: Some("/".into()),
            writable: true,
            entries: vec![
                FileEntry {
                    name: "docs".into(),
                    path: "/work/docs".into(),
                    is_dir: true,
                    size: 0,
                    modified_ts: None,
                    mime: String::new(),
                    is_image: false,
                    is_video: false,
                    is_pdf: false,
                    is_text: false,
                },
                FileEntry {
                    name: "alpha.txt".into(),
                    path: "/work/alpha.txt".into(),
                    is_dir: false,
                    size: 100,
                    modified_ts: None,
                    mime: String::new(),
                    is_image: false,
                    is_video: false,
                    is_pdf: false,
                    is_text: true,
                },
                FileEntry {
                    name: "beta.bin".into(),
                    path: "/work/beta.bin".into(),
                    is_dir: false,
                    size: 250,
                    modified_ts: None,
                    mime: String::new(),
                    is_image: false,
                    is_video: false,
                    is_pdf: false,
                    is_text: false,
                },
            ],
        });
        p
    }

    #[test]
    fn visible_items_prepends_parent_and_cursor_navigation_works() {
        let mut pane = sample_pane();
        let vis = pane.visible_items();
        assert_eq!(vis.len(), 4);
        assert!(vis[0].is_parent);
        assert_eq!(vis[0].name, "..");

        // Space on ".." advances without selecting ".."
        pane.toggle_cursor_selection_and_advance(&vis);
        assert!(pane.selected.is_empty());
        assert_eq!(pane.cursor_idx, 1);

        // Space on "docs" selects it and advances to "alpha.txt"
        pane.toggle_cursor_selection_and_advance(&vis);
        assert!(pane.selected.contains("/work/docs"));
        assert_eq!(pane.cursor_idx, 2);

        // Ctrl+A selects all non-parent items
        pane.select_all(&vis);
        assert_eq!(pane.selected.len(), 3);
        assert!(!pane.selected.contains("/"));

        let (cnt, bytes) = pane.selected_stats(&vis);
        assert_eq!(cnt, 3);
        assert_eq!(bytes, 350);
    }

    #[test]
    fn shift_range_and_ctrl_click_and_action_targets() {
        let mut pane = sample_pane();
        let vis = pane.visible_items();

        // Plain click on index 1 ("docs")
        pane.click_row(1, false, false, &vis);
        assert_eq!(pane.selected.len(), 1);
        assert!(pane.selected.contains("/work/docs"));

        // Shift+click on index 3 ("beta.bin") selects 1..=3
        pane.click_row(3, false, true, &vis);
        assert_eq!(pane.selected.len(), 3);

        // Ctrl+click on index 2 ("alpha.txt") toggles it off
        pane.click_row(2, true, false, &vis);
        assert_eq!(pane.selected.len(), 2);
        assert!(!pane.selected.contains("/work/alpha.txt"));

        // Clear selection -> action_targets falls back to focused cursor item
        pane.clear_selection();
        pane.cursor_idx = 2;
        let targets = pane.action_targets(&vis);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].name, "alpha.txt");
    }

    #[test]
    fn marquee_rect_selects_intersecting_rows_and_respects_additive() {
        let mut pane = sample_pane();
        let vis = pane.visible_items();
        let row_rects: Vec<(usize, Rect)> = (0..vis.len())
            .map(|i| {
                (
                    i,
                    Rect::from_min_size(Pos2::new(0.0, i as f32 * 24.0), Vec2::new(300.0, 24.0)),
                )
            })
            .collect();

        // Marquee covering rows 0..2 ("..", "docs", "alpha.txt") -> skips ".."
        let sel_rect = Rect::from_min_max(Pos2::new(10.0, 5.0), Pos2::new(100.0, 60.0));
        pane.apply_marquee_rect(sel_rect, &row_rects, &vis, false, &BTreeSet::new());
        assert_eq!(pane.selected.len(), 2);
        assert!(pane.selected.contains("/work/docs"));
        assert!(pane.selected.contains("/work/alpha.txt"));

        // Additive marquee covering row 3 ("beta.bin") keeps previous selection
        let base = pane.selected.clone();
        let sel_rect2 = Rect::from_min_max(Pos2::new(10.0, 74.0), Pos2::new(100.0, 90.0));
        pane.apply_marquee_rect(sel_rect2, &row_rects, &vis, true, &base);
        assert_eq!(pane.selected.len(), 3);
    }

    #[test]
    fn local_fs_operations_work_end_to_end_in_tempdir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir_path = local_mkdir(tmp.path(), "sub").expect("mkdir");
        assert!(dir_path.is_dir());

        let file_path = tmp.path().join("hello.txt");
        fs::write(&file_path, b"hello").expect("write");

        let listed = list_local_dir(tmp.path(), FileSortMode::Name).expect("list");
        assert_eq!(listed.entries.len(), 2);
        assert!(listed.entries[0].is_dir);
        assert_eq!(listed.entries[0].name, "sub");
        assert_eq!(listed.entries[1].name, "hello.txt");

        let renamed = local_rename(&file_path, "renamed.txt").expect("rename");
        assert!(renamed.exists());
        assert!(!file_path.exists());

        let removed = local_delete(&[
            dir_path.to_string_lossy().into_owned(),
            renamed.to_string_lossy().into_owned(),
        ])
        .expect("delete");
        assert_eq!(removed, 2);
        assert!(list_local_dir(tmp.path(), FileSortMode::Name)
            .unwrap()
            .entries
            .is_empty());
    }
}
