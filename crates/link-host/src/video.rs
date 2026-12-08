use std::fs;
use std::path::Path;
use std::process::Stdio;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use chrono::{DateTime, Utc};
use link_capture::encoder::probe_ffmpeg_and_hw_encoders;
use link_protocol::{convert_subtitle_to_vtt, ResumeState, SubtitleTrack, VideoItem};
use serde::Deserialize;
use tokio::process::Command;
use tokio_util::io::ReaderStream;

use crate::files::{err, resolve_safe_path, serve_file_with_range, ApiErr, ContentDispositionMode};
use crate::server::AppState;

const VIDEO_EXTS: &[&str] = &["mp4", "mov", "mkv", "webm", "avi", "m4v"];
const NATIVE_EXTS: &[&str] = &["mp4", "mov", "webm", "m4v"];
const SUB_EXTS: &[&str] = &["vtt", "srt", "ass", "ssa"];

#[derive(Debug, Deserialize)]
pub struct LibraryQuery {
    pub root: Option<String>,
}

pub async fn library(
    State(state): State<AppState>,
    Query(query): Query<LibraryQuery>,
) -> Result<Json<Vec<VideoItem>>, ApiErr> {
    if !state.store.permissions().allow_files {
        return Err(err(StatusCode::FORBIDDEN, "File browsing disabled by host"));
    }
    let roots = if let Some(r) = query.root.filter(|s| !s.is_empty()) {
        vec![resolve_safe_path(&state.store.shared_roots(), &r)?]
    } else {
        state.store.shared_roots()
    };

    let (ffmpeg_ok, _) = probe_ffmpeg_and_hw_encoders();
    let resumes = state.store.resumes.read().expect("resumes lock").clone();
    let mut videos = Vec::new();

    for root in roots {
        if let Ok(canon_root) = fs::canonicalize(root) {
            scan_videos_recursive(&canon_root, 0, ffmpeg_ok, &resumes, &mut videos);
        }
    }

    videos.sort_by_key(|a| std::cmp::Reverse(a.modified_ts));
    Ok(Json(videos))
}

fn scan_videos_recursive(
    dir: &Path,
    depth: usize,
    ffmpeg_ok: bool,
    resumes: &std::collections::HashMap<String, ResumeState>,
    out: &mut Vec<VideoItem>,
) {
    if depth > 4 || out.len() >= 250 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            scan_videos_recursive(&path, depth + 1, ffmpeg_ok, resumes, out);
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !VIDEO_EXTS.contains(&ext.as_str()) {
            continue;
        }
        let path_str = path.to_string_lossy().into_owned();
        let modified_ts = meta.modified().ok().map(|t| {
            let dt: DateTime<Utc> = t.into();
            dt.timestamp()
        });
        let subtitles = find_sidecar_subtitles(&path);
        let native_playable = NATIVE_EXTS.contains(&ext.as_str());
        out.push(VideoItem {
            name,
            path: path_str.clone(),
            size: meta.len(),
            modified_ts,
            extension: ext,
            native_playable,
            transmux_available: ffmpeg_ok,
            subtitles,
            resume: resumes.get(&path_str).cloned(),
        });
    }
}

pub fn find_sidecar_subtitles(video_path: &Path) -> Vec<SubtitleTrack> {
    let Some(parent) = video_path.parent() else {
        return Vec::new();
    };
    let Some(stem) = video_path.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let mut tracks = Vec::new();
    let Ok(entries) = fs::read_dir(parent) else {
        return tracks;
    };

    for (idx, entry) in entries.flatten().enumerate() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !SUB_EXTS.contains(&ext.as_str()) {
            continue;
        }
        let Some(sub_stem) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if sub_stem == stem || sub_stem.starts_with(&format!("{stem}.")) {
            let lang = sub_stem
                .strip_prefix(&format!("{stem}."))
                .unwrap_or("und")
                .to_string();
            let label = if lang == "und" {
                format!("Subtitle ({})", ext.to_uppercase())
            } else {
                format!("{} ({})", lang.to_uppercase(), ext.to_uppercase())
            };
            tracks.push(SubtitleTrack {
                id: format!("sub-{idx}"),
                label,
                lang,
                path: p.to_string_lossy().into_owned(),
                format: ext,
            });
        }
    }
    tracks
}

#[derive(Debug, Deserialize)]
pub struct StreamQuery {
    pub path: String,
    pub transmux: Option<u8>,
}

pub async fn stream_video(
    State(state): State<AppState>,
    Query(query): Query<StreamQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiErr> {
    if !state.store.permissions().allow_files {
        return Err(err(
            StatusCode::FORBIDDEN,
            "File streaming disabled by host",
        ));
    }
    let path = resolve_safe_path(&state.store.shared_roots(), &query.path)?;
    if !path.is_file() {
        return Err(err(StatusCode::NOT_FOUND, "Video file not found"));
    }

    if query.transmux == Some(1) {
        return stream_ffmpeg_transmux(&path).await;
    }

    serve_file_with_range(&path, &headers, ContentDispositionMode::None).await
}

async fn stream_ffmpeg_transmux(path: &Path) -> Result<Response, ApiErr> {
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args([
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-movflags",
            "frag_keyframe+empty_moov+default_base_moof",
            "-f",
            "mp4",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            err(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                format!("ffmpeg unavailable: {e}"),
            )
        })?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| err(StatusCode::INTERNAL_SERVER_ERROR, "missing ffmpeg stdout"))?;
    let stream = ReaderStream::new(stdout);
    tokio::spawn(async move {
        let _ = child.wait().await;
    });

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "video/mp4")
        .body(Body::from_stream(stream))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[derive(Debug, Deserialize)]
pub struct PathOnlyQuery {
    pub path: String,
}

pub async fn get_subtitles(
    State(state): State<AppState>,
    Query(query): Query<PathOnlyQuery>,
) -> Result<Json<Vec<SubtitleTrack>>, ApiErr> {
    if !state.store.permissions().allow_files {
        return Err(err(StatusCode::FORBIDDEN, "File browsing disabled by host"));
    }
    let path = resolve_safe_path(&state.store.shared_roots(), &query.path)?;
    Ok(Json(find_sidecar_subtitles(&path)))
}

pub async fn serve_subtitle_vtt(
    State(state): State<AppState>,
    Query(query): Query<PathOnlyQuery>,
) -> Result<Response, ApiErr> {
    if !state.store.permissions().allow_files {
        return Err(err(StatusCode::FORBIDDEN, "File browsing disabled by host"));
    }
    let path = resolve_safe_path(&state.store.shared_roots(), &query.path)?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("vtt");
    let raw = tokio::fs::read_to_string(&path)
        .await
        .map_err(|e| err(StatusCode::NOT_FOUND, e.to_string()))?;
    let vtt = convert_subtitle_to_vtt(ext, &raw)
        .map_err(|e| err(StatusCode::UNSUPPORTED_MEDIA_TYPE, e.to_string()))?;

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/vtt; charset=utf-8")
        .body(Body::from(vtt))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

pub async fn get_resume(
    State(state): State<AppState>,
    Query(query): Query<PathOnlyQuery>,
) -> Result<Json<Option<ResumeState>>, ApiErr> {
    let canon = resolve_safe_path(&state.store.shared_roots(), &query.path)?;
    let key = canon.to_string_lossy().into_owned();
    let res = state
        .store
        .resumes
        .read()
        .expect("resumes lock")
        .get(&key)
        .cloned();
    Ok(Json(res))
}

#[derive(Debug, Deserialize)]
pub struct PutResumeBody {
    pub path: String,
    pub position_sec: f64,
    pub duration_sec: Option<f64>,
}

pub async fn put_resume(
    State(state): State<AppState>,
    Json(body): Json<PutResumeBody>,
) -> Result<Json<ResumeState>, ApiErr> {
    let canon = resolve_safe_path(&state.store.shared_roots(), &body.path)?;
    let key = canon.to_string_lossy().into_owned();
    let item = ResumeState {
        path: key.clone(),
        position_sec: body.position_sec.max(0.0),
        duration_sec: body.duration_sec,
        updated_at: Utc::now().timestamp(),
    };
    state
        .store
        .resumes
        .write()
        .expect("resumes lock")
        .insert(key, item.clone());
    let _ = state.store.save_resumes();
    Ok(Json(item))
}
