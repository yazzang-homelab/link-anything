//! What the desktop app does with a connected host over HTTP: its displays and files.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures_util::TryStreamExt;
use link_protocol::{DisplayInfo, FileListResponse};
use reqwest::{Method, RequestBuilder};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::file_commander::{
    TransferDirection, TransferProgress, TransferSourceItem, TransferSummary,
};
use super::i18n::tf;
use crate::client_cli::parse_api_json;
use crate::files::{OnConflict, PartialFile};

/// For requests that carry no file contents. Transfers take as long as they take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// Deleting a large folder keeps the host busy for a while.
const DELETE_TIMEOUT: Duration = Duration::from_secs(600);
/// A download that brings nothing for this long has lost its connection.
const STALLED: Duration = Duration::from_secs(60);
const MAX_DEPTH: usize = 32;

/// A signed-in connection to one host. Clones share their open connections, so the files of a folder
/// do not need a handshake each.
#[derive(Clone)]
pub struct HostApi {
    client: reqwest::Client,
    base_url: String,
    token: String,
}

impl HostApi {
    pub fn new(client: reqwest::Client, base_url: String, token: String) -> Self {
        Self {
            client,
            base_url,
            token,
        }
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.base_url))
            .bearer_auth(&self.token)
    }

    pub async fn displays(&self) -> Result<Vec<DisplayInfo>> {
        let request = self.request(Method::GET, "/api/remote/displays");
        parse_api_json(request.timeout(REQUEST_TIMEOUT).send().await?).await
    }

    pub async fn roots(&self) -> Result<Vec<String>> {
        let request = self.request(Method::GET, "/api/files/roots");
        parse_api_json(request.timeout(REQUEST_TIMEOUT).send().await?).await
    }

    pub async fn list_dir(&self, path: &str, sort: Option<&str>) -> Result<FileListResponse> {
        let mut request = self
            .request(Method::GET, "/api/files/list")
            .query(&[("path", path)]);
        if let Some(sort) = sort {
            request = request.query(&[("sort", sort)]);
        }
        parse_api_json(request.timeout(REQUEST_TIMEOUT).send().await?).await
    }

    /// Returns the path of the new folder.
    pub async fn create_folder(&self, dir: &str, name: &str, exist_ok: bool) -> Result<String> {
        let request = self
            .request(Method::POST, "/api/files/mkdir")
            .json(&json!({ "dir": dir, "name": name, "exist_ok": exist_ok }));
        let reply: serde_json::Value =
            parse_api_json(request.timeout(REQUEST_TIMEOUT).send().await?).await?;
        reply["created"]
            .as_str()
            .map(str::to_string)
            .context("the host did not say where the folder is")
    }

    pub async fn rename(&self, path: &str, new_name: &str) -> Result<()> {
        let request = self
            .request(Method::POST, "/api/files/rename")
            .json(&json!({ "path": path, "new_name": new_name }));
        parse_api_json::<serde_json::Value>(request.timeout(REQUEST_TIMEOUT).send().await?).await?;
        Ok(())
    }

    pub async fn delete(&self, path: &str) -> Result<()> {
        let request = self
            .request(Method::DELETE, "/api/files/item")
            .query(&[("path", path)]);
        parse_api_json::<serde_json::Value>(request.timeout(DELETE_TIMEOUT).send().await?).await?;
        Ok(())
    }

    /// Uploads files that are already in memory and returns their paths on the host.
    pub async fn upload(&self, dir: &str, files: Vec<(String, Vec<u8>)>) -> Result<Vec<String>> {
        let form = files
            .into_iter()
            .fold(reqwest::multipart::Form::new(), |form, (name, data)| {
                form.part(
                    "file",
                    reqwest::multipart::Part::bytes(data).file_name(name),
                )
            });
        self.send_files(dir, form).await
    }

    /// Returns the size of the file. `on_sent` gets the number of bytes sent so far.
    async fn upload_file(
        &self,
        dir: &str,
        name: &str,
        local_path: &Path,
        on_sent: impl Fn(u64),
    ) -> Result<u64> {
        let file = tokio::fs::File::open(local_path).await?;
        let len = file.metadata().await?.len();
        let sent = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&sent);
        // A log file may grow in the meantime; the host was promised `len` bytes.
        let contents = tokio_util::io::ReaderStream::new(file.take(len)).inspect_ok(move |chunk| {
            counter.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        });
        let body = reqwest::Body::wrap_stream(contents);
        let part =
            reqwest::multipart::Part::stream_with_length(body, len).file_name(name.to_string());
        let form = reqwest::multipart::Form::new().part("file", part);
        let sending = self.send_files(dir, form);
        tokio::pin!(sending);
        let mut tick = tokio::time::interval(Duration::from_millis(200));
        loop {
            tokio::select! {
                done = &mut sending => return done.map(|_| len),
                _ = tick.tick() => on_sent(sent.load(Ordering::Relaxed)),
            }
        }
    }

    async fn send_files(&self, dir: &str, form: reqwest::multipart::Form) -> Result<Vec<String>> {
        let request = self
            .request(Method::POST, "/api/files/upload")
            .query(&[("dir", dir)])
            .multipart(form);
        let reply: serde_json::Value = parse_api_json(request.send().await?).await?;
        Ok(serde_json::from_value(reply["uploaded"].clone())?)
    }

    /// Saves a file of the host in `dest_dir`, under another name if its own is taken there.
    async fn download(
        &self,
        remote_path: &str,
        name: &str,
        dest_dir: &Path,
        mut on_chunk: impl FnMut(u64),
    ) -> Result<PathBuf> {
        let request = self
            .request(Method::GET, "/api/files/download")
            .query(&[("path", remote_path)]);
        let stalled = || {
            tf!(
                "{seconds}초 동안 데이터가 오지 않았습니다",
                seconds = STALLED.as_secs()
            )
        };
        let mut response = tokio::time::timeout(STALLED, request.send())
            .await
            .with_context(stalled)??;
        let status = response.status();
        if !status.is_success() {
            bail!(
                "Download failed ({status}): {}",
                response.text().await.unwrap_or_default()
            );
        }

        tokio::fs::create_dir_all(dest_dir).await?;
        let target = dest_dir.join(local_name(name));
        let partial = PartialFile::beside(&target);
        let mut file = tokio::fs::File::create(partial.path()).await?;
        while let Some(chunk) = tokio::time::timeout(STALLED, response.chunk())
            .await
            .with_context(stalled)??
        {
            file.write_all(&chunk).await?;
            on_chunk(chunk.len() as u64);
        }
        file.flush().await?;
        drop(file);
        Ok(partial.finish(&target, OnConflict::Rename)?)
    }

    /// Copies files and folders of this computer into a folder of the host.
    pub async fn copy_to_host(
        &self,
        items: Vec<TransferSourceItem>,
        remote_dest_dir: String,
        on_progress: impl Fn(TransferProgress) + Send + Sync,
    ) -> TransferSummary {
        let mut found = LocalTree::default();
        for item in &items {
            found.walk(Path::new(&item.path), &[], 0);
        }
        let LocalTree {
            dirs,
            files,
            total_bytes,
            mut errors,
        } = found;
        let progress = |completed_files, bytes_done, current_item| {
            on_progress(TransferProgress {
                direction: TransferDirection::LocalToRemote,
                total_files: files.len().max(1),
                completed_files,
                bytes_done,
                bytes_total: total_bytes,
                current_item,
            });
        };

        let (mut dirs_ok, mut files_ok, mut bytes) = (0, 0, 0u64);
        let mut refused = false;
        // Where each local folder ended up on the host.
        let mut remote_dirs = HashMap::from([(Vec::new(), remote_dest_dir.clone())]);
        for rel in &dirs {
            let Some((name, parent)) = rel.split_last() else {
                continue;
            };
            let Some(parent) = remote_dirs.get(parent) else {
                continue;
            };
            progress(0, 0, tf!("폴더 만드는 중: {name}", name = name));
            match self.create_folder(parent, name, true).await {
                Ok(created) => {
                    remote_dirs.insert(rel.clone(), created);
                    dirs_ok += 1;
                }
                Err(e) => {
                    refused = is_refusal(&e);
                    errors.push(e.to_string());
                    if refused {
                        break;
                    }
                }
            }
        }

        for file in files.iter().filter(|_| !refused) {
            let Some(dir) = remote_dirs.get(&file.rel_dir) else {
                continue;
            };
            let uploaded = self
                .upload_file(dir, &file.name, &file.local_path, |sent| {
                    progress(files_ok, bytes.saturating_add(sent), file.name.clone());
                })
                .await;
            match uploaded {
                Ok(sent) => {
                    files_ok += 1;
                    bytes = bytes.saturating_add(sent);
                }
                Err(e) => {
                    errors.push(format!("{}: {e}", file.name));
                    if is_refusal(&e) {
                        break;
                    }
                }
            }
        }

        TransferSummary {
            direction: TransferDirection::LocalToRemote,
            files_ok,
            dirs_ok,
            bytes,
            errors,
            dest_dir: remote_dest_dir,
        }
    }

    /// Copies files and folders of the host into a folder of this computer.
    pub async fn copy_from_host(
        &self,
        items: Vec<TransferSourceItem>,
        local_dest_dir: PathBuf,
        on_progress: impl Fn(TransferProgress) + Send + Sync,
    ) -> TransferSummary {
        struct RemoteFile {
            path: String,
            name: String,
            target_dir: PathBuf,
        }

        let mut local_dirs = Vec::new();
        let mut files = Vec::new();
        let mut errors = Vec::new();
        let mut total_bytes = 0u64;
        let mut to_list = Vec::new();
        for item in items {
            if item.is_dir {
                let dir = local_dest_dir.join(local_name(&item.name));
                local_dirs.push(dir.clone());
                to_list.push((item.path, dir, 0));
            } else {
                files.push(RemoteFile {
                    path: item.path,
                    name: item.name,
                    target_dir: local_dest_dir.clone(),
                });
            }
        }
        while let Some((remote_dir, local_dir, depth)) = to_list.pop() {
            if depth > MAX_DEPTH {
                errors.push(tf!(
                    "폴더가 너무 깊어 건너뛰었습니다: {path}",
                    path = remote_dir
                ));
                continue;
            }
            let entries = match self.list_dir(&remote_dir, None).await {
                Ok(list) => list.entries,
                Err(e) => {
                    errors.push(tf!(
                        "폴더를 열지 못했습니다 ({path}): {e}",
                        path = remote_dir,
                        e = e
                    ));
                    continue;
                }
            };
            for entry in entries {
                if entry.is_dir {
                    let dir = local_dir.join(local_name(&entry.name));
                    local_dirs.push(dir.clone());
                    to_list.push((entry.path, dir, depth + 1));
                } else {
                    total_bytes = total_bytes.saturating_add(entry.size);
                    files.push(RemoteFile {
                        path: entry.path,
                        name: entry.name,
                        target_dir: local_dir.clone(),
                    });
                }
            }
        }

        let mut dirs_ok = 0;
        for dir in &local_dirs {
            match tokio::fs::create_dir_all(dir).await {
                Ok(()) => dirs_ok += 1,
                Err(e) => errors.push(tf!(
                    "폴더를 만들지 못했습니다 ({path}): {e}",
                    path = dir.display(),
                    e = e
                )),
            }
        }

        let total_files = files.len();
        let (mut files_ok, mut bytes) = (0, 0u64);
        for file in files {
            let progress = |bytes_done: u64| {
                on_progress(TransferProgress {
                    direction: TransferDirection::RemoteToLocal,
                    total_files: total_files.max(1),
                    completed_files: files_ok,
                    bytes_done,
                    bytes_total: total_bytes.max(bytes_done),
                    current_item: file.name.clone(),
                });
            };
            progress(bytes);
            let mut done = bytes;
            let saved = self
                .download(&file.path, &file.name, &file.target_dir, |chunk| {
                    done = done.saturating_add(chunk);
                    progress(done);
                })
                .await;
            match saved {
                Ok(_) => {
                    files_ok += 1;
                    bytes = done;
                }
                Err(e) => errors.push(format!("{}: {e}", file.name)),
            }
        }

        TransferSummary {
            direction: TransferDirection::RemoteToLocal,
            files_ok,
            dirs_ok,
            bytes,
            errors,
            dest_dir: local_dest_dir.to_string_lossy().into_owned(),
        }
    }
}

/// The host does not allow changes at all, so there is no point in trying the next file.
fn is_refusal(e: &anyhow::Error) -> bool {
    let text = e.to_string();
    text.contains("File modification disabled by host") || text.contains("(403 Forbidden)")
}

struct LocalFile {
    local_path: PathBuf,
    rel_dir: Vec<String>,
    name: String,
}

#[derive(Default)]
struct LocalTree {
    /// Parents come before their children.
    dirs: Vec<Vec<String>>,
    files: Vec<LocalFile>,
    total_bytes: u64,
    errors: Vec<String>,
}

impl LocalTree {
    fn walk(&mut self, path: &Path, rel_dir: &[String], depth: usize) {
        if depth > MAX_DEPTH {
            self.errors.push(tf!(
                "폴더가 너무 깊어 건너뛰었습니다: {path}",
                path = path.display()
            ));
            return;
        }
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            self.errors
                .push(tf!("읽지 못했습니다: {path}", path = path.display()));
            return;
        };
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return;
        };
        if meta.is_dir() {
            let mut dir = rel_dir.to_vec();
            dir.push(name);
            self.dirs.push(dir.clone());
            match std::fs::read_dir(path) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        self.walk(&entry.path(), &dir, depth + 1);
                    }
                }
                Err(e) => self.errors.push(tf!(
                    "폴더를 열지 못했습니다 ({path}): {e}",
                    path = path.display(),
                    e = e
                )),
            }
        } else if meta.is_file() {
            self.total_bytes = self.total_bytes.saturating_add(meta.len());
            self.files.push(LocalFile {
                local_path: path.to_path_buf(),
                rel_dir: rel_dir.to_vec(),
                name,
            });
        }
    }
}

/// A name sent by the host, made safe to use inside a folder of this computer.
fn local_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| c != '/' && c != '\\' && c != '\0')
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' if cfg!(windows) => '_',
            c => c,
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "download.bin".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::PairOutcome;
    use crate::config::HostStore;
    use crate::server::{build_router, AppState};
    use axum::extract::{ConnectInfo, Request};
    use axum::middleware::{from_fn, Next};
    use axum::routing::get;
    use axum::Router;
    use link_protocol::OsKind;
    use std::collections::HashSet;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::Mutex;

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = app.into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, app).await });
        url
    }

    fn folder(path: &Path) -> Vec<TransferSourceItem> {
        vec![TransferSourceItem {
            path: path.to_string_lossy().into_owned(),
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            is_dir: true,
        }]
    }

    #[tokio::test]
    async fn folders_are_copied_both_ways_over_one_connection() {
        let dirs = [(); 4].map(|_| tempfile::tempdir().unwrap());
        let [config, shared, from, back] = dirs.each_ref().map(|d| d.path());
        let state = AppState::new(HostStore::for_testing(config.into(), vec![shared.into()]));
        let PairOutcome::Approved { token } = state
            .auth
            .pair_with_code(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                &state.auth.current_code(),
                "viewer".into(),
                "Viewer".into(),
                OsKind::Linux,
                None,
            )
            .unwrap()
        else {
            panic!("not let in");
        };
        let connections = Arc::new(Mutex::new(HashSet::new()));
        let seen = Arc::clone(&connections);
        let app = build_router(state).layer(from_fn(
            move |ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request, next: Next| {
                seen.lock().unwrap().insert(peer.port());
                next.run(request)
            },
        ));
        let api = HostApi::new(reqwest::Client::new(), serve(app).await, token);

        let photos = from.join("photos");
        std::fs::create_dir_all(photos.join("2026/empty")).unwrap();
        for n in 0..20 {
            std::fs::write(photos.join(format!("2026/{n}.txt")), format!("file {n}")).unwrap();
        }
        let large: Vec<u8> = (0..3_000_000u32).map(|n| n as u8).collect();
        std::fs::write(photos.join("large.bin"), &large).unwrap();

        let last = Mutex::new(0);
        let sent = api
            .copy_to_host(folder(&photos), shared.to_string_lossy().into(), |p| {
                *last.lock().unwrap() = p.bytes_total;
            })
            .await;
        assert_eq!(sent.errors, Vec::<String>::new());
        assert_eq!((sent.files_ok, sent.dirs_ok), (21, 3));
        assert_eq!(*last.lock().unwrap(), sent.bytes);

        let source = folder(&shared.join("photos"));
        for copy in ["2026/7.txt", "2026/7 (1).txt"] {
            let received = api
                .copy_from_host(source.clone(), back.into(), |_| {})
                .await;
            assert_eq!(received.errors, Vec::<String>::new());
            assert_eq!((received.files_ok, received.dirs_ok), (21, 3));
            let text = std::fs::read_to_string(back.join("photos").join(copy)).unwrap();
            assert_eq!(text, "file 7");
        }
        assert_eq!(std::fs::read(back.join("photos/large.bin")).unwrap(), large);
        assert_eq!(connections.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_interrupted_download_leaves_nothing_behind() {
        let app = Router::new().route(
            "/api/files/download",
            get(|| async {
                let chunks = [
                    Ok("first half"),
                    Err(std::io::Error::other("the host went away")),
                ];
                axum::body::Body::from_stream(futures_util::stream::iter(chunks))
            }),
        );
        let api = HostApi::new(reqwest::Client::new(), serve(app).await, String::new());
        let dir = tempfile::tempdir().unwrap();
        let result = api
            .download("/shared/film.mkv", "film.mkv", dir.path(), |_| {})
            .await;
        assert!(result.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
