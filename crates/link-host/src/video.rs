use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use chrono::{DateTime, Utc};
use encoding_rs::Encoding;
use link_capture::encoder::probe_ffmpeg_and_hw_encoders;
use link_protocol::{convert_subtitle_to_vtt, ResumeState, SubtitleTrack, VideoItem};
use serde::Deserialize;
use tokio::process::Command;
use tokio_util::io::ReaderStream;

use crate::files::{
    ensure_files_allowed, err, resolve_safe_path, serve_file_with_range, ApiErr,
    ContentDispositionMode,
};
use crate::server::AppState;

const VIDEO_EXTS: &[&str] = &["mp4", "mov", "mkv", "webm", "avi", "m4v"];
const NATIVE_EXTS: &[&str] = &["mp4", "mov", "webm", "m4v"];
const SUB_EXTS: &[&str] = &["vtt", "srt", "smi", "ass", "ssa"];
/// The library shows this many videos, newest first.
const LIBRARY_SIZE: usize = 250;
/// Stop looking after this many, however large the shared folders are.
const MAX_SCANNED_VIDEOS: usize = 20_000;
const MAX_SUBTITLE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct LibraryQuery {
    pub root: Option<String>,
}

pub async fn library(
    State(state): State<AppState>,
    Query(query): Query<LibraryQuery>,
) -> Result<Json<Vec<VideoItem>>, ApiErr> {
    ensure_files_allowed(&state)?;
    let shared = state.store.shared_roots();
    let resumes = state.store.resumes.read().expect("resumes lock").clone();

    // Walking the shared folders can take seconds; that must not hold up the screen stream.
    tokio::task::spawn_blocking(move || {
        let roots = match query.root.filter(|s| !s.is_empty()) {
            Some(r) => vec![resolve_safe_path(&shared, &r)?],
            None => shared,
        };
        let mut found = Vec::new();
        for root in roots {
            if let Ok(root) = fs::canonicalize(root) {
                find_videos(&root, 0, &mut found);
            }
        }
        found.sort_by_key(|v| std::cmp::Reverse(v.modified_ts));
        found.truncate(LIBRARY_SIZE);

        let (transmux_available, _) = probe_ffmpeg_and_hw_encoders();
        for video in &mut found {
            video.transmux_available = transmux_available;
            video.resume = resumes.get(&video.path).cloned();
        }
        Ok(Json(found))
    })
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

fn lowercase_extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

fn find_videos(dir: &Path, depth: usize, out: &mut Vec<VideoItem>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut folders = Vec::new();
    let mut videos = Vec::new();
    let mut subtitles = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        let path = entry.path();
        let ext = lowercase_extension(&path);
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            folders.push(path);
        } else if VIDEO_EXTS.contains(&ext.as_str()) {
            videos.push((name, path, ext, entry.metadata()));
        } else if SUB_EXTS.contains(&ext.as_str()) {
            subtitles.push(path);
        }
    }
    subtitles.sort();

    for (name, path, extension, meta) in videos {
        if out.len() >= MAX_SCANNED_VIDEOS {
            return;
        }
        let Ok(meta) = meta else { continue };
        out.push(VideoItem {
            name,
            size: meta.len(),
            modified_ts: meta
                .modified()
                .ok()
                .map(|t| DateTime::<Utc>::from(t).timestamp()),
            native_playable: NATIVE_EXTS.contains(&extension.as_str()),
            subtitles: subtitles_of(&path, &subtitles),
            path: path.to_string_lossy().into_owned(),
            extension,
            transmux_available: false,
            resume: None,
        });
    }
    for folder in folders {
        find_videos(&folder, depth + 1, out);
    }
}

pub fn find_sidecar_subtitles(video_path: &Path) -> Vec<SubtitleTrack> {
    let Some(Ok(entries)) = video_path.parent().map(fs::read_dir) else {
        return Vec::new();
    };
    let mut candidates: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| SUB_EXTS.contains(&lowercase_extension(p).as_str()))
        .collect();
    candidates.sort();
    subtitles_of(video_path, &candidates)
}

/// Those of `candidates` that are named like the video: `clip.srt` or `clip.ko.srt` for `clip.mp4`.
fn subtitles_of(video_path: &Path, candidates: &[PathBuf]) -> Vec<SubtitleTrack> {
    let stem = |p: &Path| p.file_stem().and_then(|s| s.to_str()).map(str::to_owned);
    let Some(video) = stem(video_path) else {
        return Vec::new();
    };
    let mut tracks = Vec::new();
    for path in candidates {
        let Some(name) = stem(path) else { continue };
        let Some(rest) = name.strip_prefix(&video) else {
            continue;
        };
        let lang = match rest.strip_prefix('.') {
            Some(lang) => lang,
            None if rest.is_empty() => "und",
            None => continue,
        };
        let format = lowercase_extension(path);
        let label = if lang == "und" {
            format!("Subtitle ({})", format.to_uppercase())
        } else {
            format!("{} ({})", lang.to_uppercase(), format.to_uppercase())
        };
        tracks.push(SubtitleTrack {
            id: format!("sub-{}", tracks.len()),
            label,
            lang: lang.to_string(),
            path: path.to_string_lossy().into_owned(),
            format,
        });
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
    let mut ffmpeg = Command::new("ffmpeg");
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        ffmpeg.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = ffmpeg
        // Without -nostdin it would take key presses from the terminal the host runs in.
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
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
        .stdin(Stdio::null())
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
    ensure_files_allowed(&state)?;
    let path = resolve_safe_path(&state.store.shared_roots(), &query.path)?;
    let tracks = tokio::task::spawn_blocking(move || find_sidecar_subtitles(&path)).await;
    Ok(Json(tracks.unwrap_or_default()))
}

pub async fn serve_subtitle_vtt(
    State(state): State<AppState>,
    Query(query): Query<PathOnlyQuery>,
) -> Result<Response, ApiErr> {
    ensure_files_allowed(&state)?;
    let path = resolve_safe_path(&state.store.shared_roots(), &query.path)?;
    let ext = lowercase_extension(&path);
    if !SUB_EXTS.contains(&ext.as_str()) {
        return Err(err(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Not a subtitle file",
        ));
    }
    let not_found = |e: std::io::Error| err(StatusCode::NOT_FOUND, e.to_string());
    if tokio::fs::metadata(&path).await.map_err(not_found)?.len() > MAX_SUBTITLE_BYTES {
        return Err(err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Subtitle file is too large",
        ));
    }
    let raw = decode_text(&tokio::fs::read(&path).await.map_err(not_found)?);
    let vtt = convert_subtitle_to_vtt(&ext, &raw)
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
    ensure_files_allowed(&state)?;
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
    ensure_files_allowed(&state)?;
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

/// Subtitle files rarely say how they are encoded; many Korean ones are not UTF-8.
fn decode_text(bytes: &[u8]) -> String {
    if let Some((encoding, _)) = Encoding::for_bom(bytes) {
        return encoding.decode(bytes).0.into_owned();
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    let encoding = detector.guess(None, Utf8Detection::Deny);
    encoding.decode_without_bom_handling(bytes).0.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_encodings_are_recognised() {
        let korean = "1\n00:00:01,000 --> 00:00:02,000\n그날 밤, 무슨 일이 있었던 거야?\n";
        let japanese = "1\n00:00:01,000 --> 00:00:02,000\nあの夜、何があったんですか？\n";
        let chinese = "1\n00:00:01,000 --> 00:00:02,000\n那天晚上到底发生了什么事情？\n";
        for (text, encoding) in [
            (korean, encoding_rs::EUC_KR),
            (japanese, encoding_rs::SHIFT_JIS),
            (chinese, encoding_rs::GBK),
        ] {
            assert_eq!(decode_text(&encoding.encode(text).0), text);
        }
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend(korean.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode_text(&utf16), korean);
        assert_eq!(decode_text(korean.as_bytes()), korean);
    }

    #[test]
    fn the_library_finds_subtitles_next_to_each_video() {
        let dir = tempfile::tempdir().unwrap();
        let season = dir.path().join("season 1");
        fs::create_dir(&season).unwrap();
        for name in [
            "clip.mp4",
            "clip.SMI",
            "clip.en.srt",
            "clip2.mkv",
            "clipart.srt",
        ] {
            fs::write(season.join(name), "x").unwrap();
        }
        let mut found = Vec::new();
        find_videos(dir.path(), 0, &mut found);
        found.sort_by(|a, b| a.name.cmp(&b.name));
        let formats = |v: &VideoItem| -> Vec<String> {
            v.subtitles
                .iter()
                .map(|t| format!("{}/{}", t.lang, t.format))
                .collect()
        };
        assert_eq!(found[0].name, "clip.mp4");
        assert_eq!(formats(&found[0]), ["und/smi", "en/srt"]);
        assert_eq!(found[1].name, "clip2.mkv");
        assert!(formats(&found[1]).is_empty());
        assert_eq!(
            find_sidecar_subtitles(&season.join("clip.mp4")).len(),
            found[0].subtitles.len()
        );
    }
}
