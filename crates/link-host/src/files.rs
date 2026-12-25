use std::fs;
use std::io::SeekFrom;
use std::path::{Component, Path, PathBuf};

use axum::body::Body;
use axum::extract::{Multipart, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use chrono::{DateTime, Utc};
use image::{DynamicImage, ImageDecoder, ImageReader};
use link_protocol::{FavoriteEntry, FileEntry, FileListResponse};
use serde::Deserialize;
use serde_json::json;
use tokio_util::io::ReaderStream;

use crate::server::AppState;

pub type ApiErr = (StatusCode, Json<serde_json::Value>);

pub fn err(status: StatusCode, msg: impl Into<String>) -> ApiErr {
    (status, Json(json!({ "error": msg.into() })))
}

/// Validates and canonicalizes a requested path strictly inside one of `roots`.
pub fn resolve_safe_path(roots: &[PathBuf], raw_path: &str) -> Result<PathBuf, ApiErr> {
    if raw_path.is_empty() || raw_path.contains('\0') {
        return Err(err(StatusCode::BAD_REQUEST, "Invalid path"));
    }
    let req = Path::new(raw_path);
    if req.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(err(StatusCode::FORBIDDEN, "Path traversal denied"));
    }

    let canon = fs::canonicalize(req).map_err(|_| err(StatusCode::NOT_FOUND, "Path not found"))?;
    for root in roots {
        if let Ok(canon_root) = fs::canonicalize(root) {
            if canon.starts_with(&canon_root) {
                return Ok(canon);
            }
        }
    }
    Err(err(StatusCode::FORBIDDEN, "Path outside shared roots"))
}

/// Like [`resolve_safe_path`], but names the directory entry itself: a symlink stays the link
/// instead of becoming its target. Renaming or deleting must use this one, otherwise deleting a link
/// to a folder deletes the folder.
pub fn resolve_safe_entry(roots: &[PathBuf], raw_path: &str) -> Result<PathBuf, ApiErr> {
    let req = Path::new(raw_path);
    let (Some(parent), Some(name)) = (req.parent(), req.file_name()) else {
        return Err(err(StatusCode::FORBIDDEN, "Path outside shared roots"));
    };
    let entry = resolve_safe_path(roots, &parent.to_string_lossy())?.join(name);
    if fs::symlink_metadata(&entry).is_err() {
        return Err(err(StatusCode::NOT_FOUND, "Path not found"));
    }
    Ok(entry)
}

/// Validates a new child entry inside an existing canonicalized directory inside `roots`.
pub fn resolve_safe_new_child(
    roots: &[PathBuf],
    dir_raw: &str,
    child_name: &str,
) -> Result<PathBuf, ApiErr> {
    if child_name.is_empty()
        || child_name == "."
        || child_name == ".."
        || child_name.contains('/')
        || child_name.contains('\\')
        || child_name.contains('\0')
    {
        return Err(err(StatusCode::BAD_REQUEST, "Invalid file or folder name"));
    }
    let dir = resolve_safe_path(roots, dir_raw)?;
    if !dir.is_dir() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "Target parent is not a directory",
        ));
    }
    Ok(dir.join(child_name))
}

pub(crate) fn ensure_files_allowed(state: &AppState) -> Result<(), ApiErr> {
    if !state.store.permissions().allow_files {
        return Err(err(StatusCode::FORBIDDEN, "File browsing disabled by host"));
    }
    Ok(())
}

fn ensure_write_allowed(state: &AppState) -> Result<(), ApiErr> {
    ensure_files_allowed(state)?;
    if !state.store.permissions().allow_file_write {
        return Err(err(
            StatusCode::FORBIDDEN,
            "File modification disabled by host",
        ));
    }
    Ok(())
}

pub async fn get_roots(State(state): State<AppState>) -> Result<Json<Vec<String>>, ApiErr> {
    ensure_files_allowed(&state)?;
    let roots = state
        .store
        .shared_roots()
        .into_iter()
        .filter_map(|p| fs::canonicalize(p).ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    Ok(Json(roots))
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub path: Option<String>,
    pub sort: Option<String>,
    pub q: Option<String>,
}

pub async fn list_dir(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<FileListResponse>, ApiErr> {
    ensure_files_allowed(&state)?;
    let roots = state.store.shared_roots();
    let req_path = match query.path.filter(|s| !s.is_empty()) {
        Some(p) => p,
        None => roots
            .first()
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "No shared roots"))?
            .to_string_lossy()
            .into_owned(),
    };

    let filter = query.q.unwrap_or_default().trim().to_lowercase();
    let sort = query.sort.unwrap_or_default();
    let writable = state.store.permissions().allow_file_write;
    // A network drive can take seconds to answer; that must not hold up the screen stream.
    tokio::task::spawn_blocking(move || {
        let dir = resolve_safe_path(&roots, &req_path)?;
        if !dir.is_dir() {
            return Err(err(StatusCode::BAD_REQUEST, "Not a directory"));
        }
        let entries = read_entries(&roots, &dir, &filter, &sort)
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let parent = dir.parent().and_then(|p| {
            let p_str = p.to_string_lossy().into_owned();
            resolve_safe_path(&roots, &p_str).ok().map(|_| p_str)
        });
        Ok(Json(FileListResponse {
            path: dir.to_string_lossy().into_owned(),
            parent,
            entries,
            writable,
        }))
    })
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// Lists `dir`, folders first. Links within the shared folders count as what they point to, so that
/// a link to a folder can be opened.
fn read_entries(
    roots: &[PathBuf],
    dir: &Path,
    filter: &str,
    sort: &str,
) -> std::io::Result<Vec<FileEntry>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)?.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if !filter.is_empty() && !name.to_lowercase().contains(filter) {
            continue;
        }
        let Ok(mut meta) = item.metadata() else {
            continue;
        };
        let path = item.path();
        if meta.is_symlink() && resolve_safe_path(roots, &path.to_string_lossy()).is_ok() {
            meta = fs::metadata(&path).unwrap_or(meta);
        }
        entries.push(build_file_entry(&name, &path, &meta));
    }
    entries.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| match sort {
            "size" => b.size.cmp(&a.size),
            "mtime" => b.modified_ts.cmp(&a.modified_ts),
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        })
    });
    Ok(entries)
}

#[derive(Debug, Deserialize)]
pub struct PathQuery {
    pub path: String,
    pub size: Option<u32>,
    #[serde(default)]
    pub download: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentDispositionMode {
    None,
    Inline,
    Attachment,
}

pub async fn download_file(
    State(state): State<AppState>,
    Query(query): Query<PathQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiErr> {
    ensure_files_allowed(&state)?;
    let path = resolve_safe_path(&state.store.shared_roots(), &query.path)?;
    if !path.is_file() {
        return Err(err(StatusCode::BAD_REQUEST, "Target is not a file"));
    }
    let mode = if query.download.unwrap_or(0) != 0 {
        ContentDispositionMode::Attachment
    } else {
        ContentDispositionMode::Inline
    };
    serve_file_with_range(&path, &headers, mode).await
}

pub async fn serve_file_with_range(
    path: &Path,
    headers: &HeaderMap,
    disposition: ContentDispositionMode,
) -> Result<Response, ApiErr> {
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|e| err(StatusCode::NOT_FOUND, e.to_string()))?;
    let total = meta.len();
    let mime = guess_mime(path);
    let raw_filename = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());

    let range_hdr = headers.get(header::RANGE).and_then(|v| v.to_str().ok());

    let (start, end, status) = if let Some(raw_range) = range_hdr {
        if total == 0 {
            return Err(err(StatusCode::RANGE_NOT_SATISFIABLE, "Empty file"));
        }
        let (s, e) = parse_single_range(raw_range, total)
            .ok_or_else(|| err(StatusCode::RANGE_NOT_SATISFIABLE, "Invalid Range header"))?;
        (s, e, StatusCode::PARTIAL_CONTENT)
    } else {
        (0, total.saturating_sub(1), StatusCode::OK)
    };

    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if start > 0 {
        use tokio::io::AsyncSeekExt;
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }

    let len = if total == 0 { 0 } else { end - start + 1 };
    let limited = tokio::io::AsyncReadExt::take(file, len);
    let stream = ReaderStream::new(limited);
    let body = Body::from_stream(stream);

    let mut resp = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, len.to_string());
    // Opened on its own, a web page among the files must not get at the login of the viewer. The PDF
    // viewers of browsers do not work with this.
    if mime != "application/pdf" {
        resp = resp.header(header::CONTENT_SECURITY_POLICY, "sandbox");
    }

    match disposition {
        ContentDispositionMode::None => {}
        ContentDispositionMode::Inline => {
            resp = resp.header(
                header::CONTENT_DISPOSITION,
                build_content_disposition("inline", &raw_filename),
            );
        }
        ContentDispositionMode::Attachment => {
            resp = resp.header(
                header::CONTENT_DISPOSITION,
                build_content_disposition("attachment", &raw_filename),
            );
        }
    }
    if status == StatusCode::PARTIAL_CONTENT {
        resp = resp.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total}"),
        );
    }

    resp.body(body)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

pub fn parse_single_range(hdr: &str, total: u64) -> Option<(u64, u64)> {
    let spec = hdr.strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (s_str, e_str) = first.split_once('-')?;
    if s_str.is_empty() {
        let suffix: u64 = e_str.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        Some((start, total - 1))
    } else {
        let start: u64 = s_str.parse().ok()?;
        if start >= total {
            return None;
        }
        let end = if e_str.is_empty() {
            total - 1
        } else {
            e_str.parse::<u64>().ok()?.min(total - 1)
        };
        if start <= end {
            Some((start, end))
        } else {
            None
        }
    }
}

pub async fn thumbnail(
    State(state): State<AppState>,
    Query(query): Query<PathQuery>,
) -> Result<Response, ApiErr> {
    ensure_files_allowed(&state)?;
    let path = resolve_safe_path(&state.store.shared_roots(), &query.path)?;
    let max_edge = query.size.unwrap_or(256).clamp(64, 512);

    let img_bytes = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<u8>> {
        let mut decoder = ImageReader::open(&path)?
            .with_guessed_format()?
            .into_decoder()?;
        // Phones store photos as the sensor saw them and note which way is up.
        let orientation = decoder.orientation()?;
        let mut thumb = DynamicImage::from_decoder(decoder)?.thumbnail(max_edge, max_edge);
        thumb.apply_orientation(orientation);
        let mut buf = std::io::Cursor::new(Vec::new());
        thumb.write_to(&mut buf, image::ImageFormat::Jpeg)?;
        Ok(buf.into_inner())
    })
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| err(StatusCode::UNSUPPORTED_MEDIA_TYPE, e.to_string()))?;

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "image/jpeg")
        .body(Body::from(img_bytes))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// What an upload does when a file of that name is already there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnConflict {
    /// Keep both: the new file becomes `name (1).ext`.
    #[default]
    Rename,
    Overwrite,
}

#[derive(Debug, Deserialize)]
pub struct UploadQuery {
    pub dir: String,
    #[serde(default)]
    pub on_conflict: OnConflict,
}

/// A file being received. It lives under a temporary name next to its destination, so an
/// interrupted transfer never touches an existing file, and is removed unless it was finished.
pub(crate) struct PartialFile {
    tmp: PathBuf,
    finished: bool,
}

impl PartialFile {
    pub(crate) fn beside(dst: &Path) -> Self {
        Self {
            tmp: dst.with_file_name(format!(".link-anything-{}.part", uuid::Uuid::new_v4())),
            finished: false,
        }
    }

    #[cfg(feature = "gui")]
    pub(crate) fn path(&self) -> &Path {
        &self.tmp
    }

    /// Moves the finished file into place and returns its final path.
    pub(crate) fn finish(
        mut self,
        dst: &Path,
        on_conflict: OnConflict,
    ) -> std::io::Result<PathBuf> {
        let target = match on_conflict {
            OnConflict::Overwrite => dst.to_path_buf(),
            OnConflict::Rename => reserve_free_name(dst)?,
        };
        fs::rename(&self.tmp, &target)?;
        self.finished = true;
        Ok(target)
    }
}

impl Drop for PartialFile {
    fn drop(&mut self) {
        if !self.finished {
            let _ = fs::remove_file(&self.tmp);
        }
    }
}

/// Creates an empty file called `dst`, or `dst (1)`, `dst (2)`… if that is taken, so two uploads of
/// the same name cannot end up in the same place.
fn reserve_free_name(dst: &Path) -> std::io::Result<PathBuf> {
    let stem = dst.file_stem().unwrap_or_default().to_string_lossy();
    let ext = dst
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut candidate = dst.to_path_buf();
    for n in 1..10_000 {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(_) => return Ok(candidate),
            // A folder of that name reports "already exists" on Unix, "access denied" on Windows.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists || candidate.is_dir() => {
                candidate = dst.with_file_name(format!("{stem} ({n}){ext}"));
            }
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

pub async fn upload_files(
    State(state): State<AppState>,
    Query(query): Query<UploadQuery>,
    mut multipart: Multipart,
) -> Result<Json<serde_json::Value>, ApiErr> {
    use tokio::io::AsyncWriteExt;

    ensure_write_allowed(&state)?;
    let roots = state.store.shared_roots();
    let mut saved = Vec::new();
    let failed = |e: std::io::Error| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string()))?
    {
        let raw_name = field
            .file_name()
            .map(str::to_string)
            .unwrap_or_else(|| "upload.bin".to_string());
        let safe_name = Path::new(&raw_name)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "upload.bin".to_string());
        let dst = resolve_safe_new_child(&roots, &query.dir, &safe_name)?;
        if query.on_conflict == OnConflict::Overwrite && dst.is_dir() {
            return Err(err(
                StatusCode::CONFLICT,
                format!("A folder named {safe_name} is already there"),
            ));
        }

        let upload = PartialFile::beside(&dst);
        let mut file = tokio::fs::File::create(&upload.tmp).await.map_err(failed)?;
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string()))?
        {
            file.write_all(&chunk).await.map_err(failed)?;
        }
        file.flush().await.map_err(failed)?;
        drop(file);
        let stored = upload.finish(&dst, query.on_conflict).map_err(failed)?;
        saved.push(stored.to_string_lossy().into_owned());
    }

    Ok(Json(json!({ "uploaded": saved })))
}

#[derive(Debug, Deserialize)]
pub struct MkdirBody {
    pub dir: String,
    pub name: String,
    #[serde(default)]
    pub exist_ok: bool,
}

pub async fn mkdir(
    State(state): State<AppState>,
    Json(body): Json<MkdirBody>,
) -> Result<Json<serde_json::Value>, ApiErr> {
    ensure_write_allowed(&state)?;
    let dst = resolve_safe_new_child(&state.store.shared_roots(), &body.dir, &body.name)?;
    if body.exist_ok && dst.is_dir() {
        return Ok(Json(json!({
            "created": dst.to_string_lossy(),
            "existed": true
        })));
    }
    tokio::fs::create_dir(&dst)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({
        "created": dst.to_string_lossy(),
        "existed": false
    })))
}

#[derive(Debug, Deserialize)]
pub struct RenameBody {
    pub path: String,
    pub new_name: String,
}

pub async fn rename_item(
    State(state): State<AppState>,
    Json(body): Json<RenameBody>,
) -> Result<Json<serde_json::Value>, ApiErr> {
    ensure_write_allowed(&state)?;
    let roots = state.store.shared_roots();
    let src = resolve_safe_entry(&roots, &body.path)?;
    refuse_shared_root(&roots, &src)?;
    let parent = src
        .parent()
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "Cannot rename root"))?;
    let dst = resolve_safe_new_child(&roots, &parent.to_string_lossy(), &body.new_name)?;
    // Renaming only the case of a name finds the file itself on Windows and macOS.
    let taken = fs::symlink_metadata(&dst).is_ok()
        && fs::canonicalize(&dst).ok() != fs::canonicalize(&src).ok();
    if taken {
        return Err(err(
            StatusCode::CONFLICT,
            format!("{} already exists", body.new_name),
        ));
    }
    tokio::fs::rename(&src, &dst)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({ "path": dst.to_string_lossy() })))
}

fn refuse_shared_root(roots: &[PathBuf], target: &Path) -> Result<(), ApiErr> {
    let is_root = roots
        .iter()
        .any(|root| fs::canonicalize(root).is_ok_and(|r| r == target));
    if is_root {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Cannot rename or delete a shared root",
        ));
    }
    Ok(())
}

pub async fn delete_item(
    State(state): State<AppState>,
    Query(query): Query<PathQuery>,
) -> Result<Json<serde_json::Value>, ApiErr> {
    ensure_write_allowed(&state)?;
    let roots = state.store.shared_roots();
    let target = resolve_safe_entry(&roots, &query.path)?;
    refuse_shared_root(&roots, &target)?;
    let kind = fs::symlink_metadata(&target)
        .map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string()))?
        .file_type();
    let deleted = if kind.is_dir() {
        tokio::fs::remove_dir_all(&target).await
    } else {
        remove_file_or_link(&target).await
    };
    deleted.map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({ "deleted": query.path })))
}

/// Removes a file, or a symlink without touching what it points to.
async fn remove_file_or_link(target: &Path) -> std::io::Result<()> {
    let removed = tokio::fs::remove_file(target).await;
    // Windows removes links to folders with the folder call.
    if cfg!(windows) && removed.is_err() {
        return tokio::fs::remove_dir(target).await;
    }
    removed
}

pub async fn get_favorites(
    State(state): State<AppState>,
) -> Result<Json<Vec<FavoriteEntry>>, ApiErr> {
    ensure_files_allowed(&state)?;
    Ok(Json(
        state.store.favorites.read().expect("fav lock").clone(),
    ))
}

pub async fn add_favorite(
    State(state): State<AppState>,
    Json(body): Json<FavoriteEntry>,
) -> Result<Json<Vec<FavoriteEntry>>, ApiErr> {
    ensure_files_allowed(&state)?;
    let canon = resolve_safe_path(&state.store.shared_roots(), &body.path)?;
    let canon_str = canon.to_string_lossy().into_owned();
    let updated = {
        let mut favs = state.store.favorites.write().expect("fav lock");
        if !favs.iter().any(|f| f.path == canon_str) {
            favs.push(FavoriteEntry {
                label: body.label,
                path: canon_str,
            });
        }
        favs.clone()
    };
    let _ = state.store.save_favorites();
    Ok(Json(updated))
}

pub async fn remove_favorite(
    State(state): State<AppState>,
    Query(query): Query<PathQuery>,
) -> Result<Json<Vec<FavoriteEntry>>, ApiErr> {
    ensure_files_allowed(&state)?;
    let updated = {
        let mut favs = state.store.favorites.write().expect("fav lock");
        favs.retain(|f| f.path != query.path);
        favs.clone()
    };
    let _ = state.store.save_favorites();
    Ok(Json(updated))
}

fn build_file_entry(name: &str, path: &Path, meta: &fs::Metadata) -> FileEntry {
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
                | "html"
                | "css"
                | "xml"
        );

    FileEntry {
        name: name.to_string(),
        path: path.to_string_lossy().into_owned(),
        is_dir,
        size: if is_dir { 0 } else { meta.len() },
        modified_ts,
        mime: if is_dir {
            "inode/directory".into()
        } else {
            guess_mime(path).into()
        },
        is_image,
        is_video,
        is_pdf,
        is_text,
    }
}

pub fn guess_mime(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "txt" | "md" | "log" | "rs" | "ts" | "js" | "toml" | "yaml" | "yml" | "py" | "sh" => {
            "text/plain; charset=utf-8"
        }
        "json" => "application/json",
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Builds an RFC 6266 / RFC 5987 ASCII-safe `Content-Disposition` header value
/// so non-ASCII (e.g. Korean) or control characters in filenames never fail
/// HTTP header validation.
pub fn build_content_disposition(disposition: &str, raw_filename: &str) -> String {
    let sanitized: String = raw_filename
        .chars()
        .map(|c| if c.is_control() || c == '\0' { '_' } else { c })
        .collect();

    let ascii_raw: String = sanitized
        .chars()
        .map(|c| {
            if c.is_ascii()
                && (0x20..=0x7E).contains(&(c as u32))
                && c != '"'
                && c != '\\'
                && c != ';'
            {
                c
            } else {
                '_'
            }
        })
        .collect();

    let ascii_trimmed = ascii_raw.trim();
    let stem_has_alnum = Path::new(ascii_trimmed)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.chars().any(|c| c.is_ascii_alphanumeric()))
        .unwrap_or(false);
    let ascii_fallback = if stem_has_alnum {
        ascii_trimmed.to_string()
    } else if let Some(ext) = Path::new(&sanitized)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
    {
        format!("download.{ext}")
    } else {
        "download".to_string()
    };

    let mut utf8_encoded = String::with_capacity(sanitized.len() * 2);
    for &b in sanitized.as_bytes() {
        let is_attr_char = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            );
        if is_attr_char {
            utf8_encoded.push(b as char);
        } else {
            utf8_encoded.push_str(&format!("%{b:02X}"));
        }
    }

    format!("{disposition}; filename=\"{ascii_fallback}\"; filename*=UTF-8''{utf8_encoded}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn content_disposition_handles_korean_unicode_quotes_and_newlines_as_valid_header() {
        let cases = [
            ("attachment", "보고서 최종 (2026).pdf"),
            ("inline", "weird\"name\nline.txt"),
            ("attachment", "한글만"),
            ("attachment", "normal-file_1.zip"),
        ];
        for (disp, name) in cases {
            let hdr = build_content_disposition(disp, name);
            assert!(
                HeaderValue::from_str(&hdr).is_ok(),
                "invalid HeaderValue for {name:?}: {hdr}"
            );
            assert!(hdr.starts_with(&format!("{disp}; filename=\"")));
            assert!(hdr.contains("filename*=UTF-8''"));
        }

        let ko_pdf = build_content_disposition("attachment", "보고서.pdf");
        assert!(ko_pdf.contains("filename=\"download.pdf\""));
        assert!(ko_pdf.contains("filename*=UTF-8''%EB%B3%B4%EA%B3%A0%EC%84%9C.pdf"));
    }
}
