use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use std::time::{SystemTime, UNIX_EPOCH};

use crate::known_hosts::KnownHosts;
use anyhow::{Context, Result};
use link_capture::CaptureBackend;
use link_protocol::{
    ArbitrationPolicy, DeviceIdentity, FavoriteEntry, HostPermissions, ResumeState, TrustedDevice,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

fn default_ui_theme() -> String {
    "dark".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecentHostEntry {
    pub url: String,
    pub name: String,
    pub os: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub last_connected_unix: u64,
}

fn normalize_recent_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

pub(crate) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// Missing fields take their defaults, so an older or hand-trimmed file still loads.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HostConfig {
    pub host_name: String,
    pub bind: String,
    pub tls: bool,
    pub relay_url: Option<String>,
    pub stun_servers: Vec<String>,
    pub turn_servers: Vec<String>,
    pub shared_roots: Vec<PathBuf>,
    pub permissions: HostPermissions,
    pub auto_approve: bool,
    /// Set by `host --auto-approve`: applies until this host stops and is never written to disk.
    #[serde(skip)]
    pub auto_approve_this_run: bool,
    pub capture_backend: String,
    pub arbitration_policy: ArbitrationPolicy,
    pub ui_theme: String,
    /// "ko", "en" or "zh"; that of the system if missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_language: Option<String>,
}

/// Saved by versions up to 0.6 on computers whose name they could not find out.
const UNKNOWN_NAME: &str = "link-anything-host";

/// What this computer is called on its network.
fn computer_name() -> String {
    let name = gethostname::gethostname().to_string_lossy().into_owned();
    match name.trim().trim_end_matches(".local") {
        "" | "localhost" => UNKNOWN_NAME.into(),
        name => name.into(),
    }
}

impl Default for HostConfig {
    fn default() -> Self {
        let home = default_home_dir();
        Self {
            host_name: computer_name(),
            bind: "0.0.0.0:8484".to_string(),
            tls: false,
            relay_url: None,
            stun_servers: vec!["stun:stun.l.google.com:19302".to_string()],
            turn_servers: Vec::new(),
            shared_roots: vec![home],
            permissions: HostPermissions::default(),
            auto_approve: false,
            auto_approve_this_run: false,
            capture_backend: "auto".to_string(),
            arbitration_policy: ArbitrationPolicy::default(),
            ui_theme: default_ui_theme(),
            ui_language: None,
        }
    }
}

pub fn default_config_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("link-anything");
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata).join("link-anything");
        }
    }
    #[cfg(target_os = "macos")]
    {
        return default_home_dir()
            .join("Library")
            .join("Application Support")
            .join("link-anything");
    }
    #[allow(unreachable_code)]
    default_home_dir().join(".config").join("link-anything")
}

pub fn default_home_dir() -> PathBuf {
    for var in ["HOME", "USERPROFILE"] {
        if let Ok(v) = std::env::var(var) {
            if !v.is_empty() {
                return PathBuf::from(v);
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub struct HostStore {
    pub config_dir: PathBuf,
    pub identity: DeviceIdentity,
    pub config: RwLock<HostConfig>,
    pub trusted_devices: RwLock<Vec<TrustedDevice>>,
    pub favorites: RwLock<Vec<FavoriteEntry>>,
    pub resumes: RwLock<HashMap<String, ResumeState>>,
    pub recent_hosts: RwLock<Vec<RecentHostEntry>>,
    pub known_hosts: Arc<KnownHosts>,
}

impl HostStore {
    pub fn load_or_init(config_dir: Option<PathBuf>) -> Result<Arc<Self>> {
        let dir = config_dir.unwrap_or_else(default_config_dir);
        fs::create_dir_all(&dir)
            .with_context(|| format!("failed to create config dir {}", dir.display()))?;

        let id_path = dir.join("identity.json");
        let identity = if id_path.exists() {
            let raw = fs::read_to_string(&id_path)?;
            serde_json::from_str(&raw).with_context(|| {
                format!(
                    "{} is damaged; restore it, or delete it to start with a new identity",
                    id_path.display()
                )
            })?
        } else {
            let id = DeviceIdentity::generate();
            write_atomic(&id_path, &serde_json::to_string_pretty(&id)?, true)?;
            id
        };

        let cfg_path = dir.join("config.toml");
        let config = if cfg_path.exists() {
            // Never fall back to defaults here: they share the whole home folder without TLS, which
            // may be exactly what the owner had turned off.
            let raw = fs::read_to_string(&cfg_path)?;
            let mut cfg: HostConfig = toml::from_str(&raw).with_context(|| {
                format!(
                    "cannot read settings from {}; fix the line below or delete the file to reset",
                    cfg_path.display()
                )
            })?;
            if cfg.host_name.trim().is_empty() || cfg.host_name == UNKNOWN_NAME {
                cfg.host_name = computer_name();
            }
            cfg
        } else {
            let cfg = HostConfig::default();
            write_atomic(&cfg_path, &toml::to_string_pretty(&cfg)?, false)?;
            cfg
        };

        let trusted_path = dir.join("trusted_devices.json");
        let trusted_devices: Vec<TrustedDevice> = load_json_or_set_aside(&trusted_path);

        let fav_path = dir.join("favorites.json");
        let favorites: Vec<FavoriteEntry> = load_json_or_set_aside(&fav_path);

        let resume_path = dir.join("resume.json");
        let resumes: HashMap<String, ResumeState> = load_json_or_set_aside(&resume_path);

        let recent_path = dir.join("recent_hosts.json");
        let recent_hosts: Vec<RecentHostEntry> = load_json_or_set_aside(&recent_path);

        Ok(Arc::new(Self {
            known_hosts: KnownHosts::load(dir.join("known_hosts.json")),
            config_dir: dir,
            identity,
            config: RwLock::new(config),
            trusted_devices: RwLock::new(trusted_devices),
            favorites: RwLock::new(favorites),
            resumes: RwLock::new(resumes),
            recent_hosts: RwLock::new(recent_hosts),
        }))
    }

    #[cfg(test)]
    pub fn for_testing(config_dir: PathBuf, shared_roots: Vec<PathBuf>) -> Arc<Self> {
        let _ = fs::create_dir_all(&config_dir);
        let cfg = HostConfig {
            host_name: "test-host".into(),
            bind: "127.0.0.1:0".into(),
            shared_roots,
            auto_approve: true,
            capture_backend: "headless".into(),
            permissions: HostPermissions {
                allow_remote: true,
                allow_files: true,
                allow_file_write: true,
                allow_clipboard: true,
                allow_audio: false,
            },
            ..Default::default()
        };
        Arc::new(Self {
            known_hosts: KnownHosts::load(config_dir.join("known_hosts.json")),
            config_dir,
            identity: DeviceIdentity::generate(),
            config: RwLock::new(cfg),
            trusted_devices: RwLock::new(Vec::new()),
            favorites: RwLock::new(Vec::new()),
            resumes: RwLock::new(HashMap::new()),
            recent_hosts: RwLock::new(Vec::new()),
        })
    }

    pub fn save_config(&self) -> Result<()> {
        let cfg = self.config.read().expect("config lock").clone();
        write_atomic(
            &self.config_dir.join("config.toml"),
            &toml::to_string_pretty(&cfg)?,
            false,
        )
    }

    pub fn save_trusted(&self) -> Result<()> {
        let list = self.trusted_devices.read().expect("trusted lock").clone();
        write_atomic(
            &self.config_dir.join("trusted_devices.json"),
            &serde_json::to_string_pretty(&list)?,
            true,
        )
    }

    /// `None` when the device is not trusted (any more).
    pub fn device_is_view_only(&self, device_id: &str) -> Option<bool> {
        self.trusted_devices
            .read()
            .expect("trusted lock")
            .iter()
            .find(|d| d.device_id == device_id)
            .map(|d| d.view_only)
    }

    /// Remembers a device as view-only (or not) across reconnects and restarts.
    pub fn set_device_view_only(&self, device_id: &str, view_only: bool) {
        let changed = {
            let mut list = self.trusted_devices.write().expect("trusted lock");
            match list.iter_mut().find(|d| d.device_id == device_id) {
                Some(d) if d.view_only != view_only => {
                    d.view_only = view_only;
                    true
                }
                _ => false,
            }
        };
        if changed {
            if let Err(e) = self.save_trusted() {
                tracing::error!("cannot remember view-only setting: {e:#}");
            }
        }
    }

    pub fn save_favorites(&self) -> Result<()> {
        let list = self.favorites.read().expect("fav lock").clone();
        write_atomic(
            &self.config_dir.join("favorites.json"),
            &serde_json::to_string_pretty(&list)?,
            false,
        )
    }

    pub fn save_resumes(&self) -> Result<()> {
        let map = self.resumes.read().expect("resume lock").clone();
        write_atomic(
            &self.config_dir.join("resume.json"),
            &serde_json::to_string_pretty(&map)?,
            false,
        )
    }

    pub fn save_recent_hosts(&self) -> Result<()> {
        let list = self.recent_hosts.read().expect("recent_hosts lock").clone();
        write_atomic(
            &self.config_dir.join("recent_hosts.json"),
            &serde_json::to_string_pretty(&list)?,
            false,
        )
    }

    pub fn record_recent_host(&self, url: String, name: String, os: String) {
        let norm = normalize_recent_url(&url);
        if norm.is_empty() {
            return;
        }
        let now = now_unix_secs();
        {
            let mut list = self.recent_hosts.write().expect("recent_hosts lock");
            let mut pinned = false;
            let mut existing_os = String::new();
            let mut existing_name = String::new();
            list.retain(|e| {
                if normalize_recent_url(&e.url) == norm {
                    pinned = pinned || e.pinned;
                    if existing_os.is_empty() {
                        existing_os = e.os.clone();
                    }
                    if existing_name.is_empty() {
                        existing_name = e.name.clone();
                    }
                    false
                } else {
                    true
                }
            });
            let final_name = if name.trim().is_empty() {
                if existing_name.is_empty() {
                    norm.clone()
                } else {
                    existing_name
                }
            } else {
                name.trim().to_string()
            };
            let final_os = if os.trim().is_empty() {
                existing_os
            } else {
                os.trim().to_string()
            };
            list.push(RecentHostEntry {
                url: norm,
                name: final_name,
                os: final_os,
                pinned,
                last_connected_unix: now,
            });
            list.sort_by(|a, b| {
                b.pinned
                    .cmp(&a.pinned)
                    .then_with(|| b.last_connected_unix.cmp(&a.last_connected_unix))
                    .then_with(|| a.url.cmp(&b.url))
            });
            if list.len() > 12 {
                list.truncate(12);
            }
        }
        let _ = self.save_recent_hosts();
    }

    pub fn toggle_pin_recent_host(&self, url: &str) -> bool {
        let norm = normalize_recent_url(url);
        let mut new_state = false;
        {
            let mut list = self.recent_hosts.write().expect("recent_hosts lock");
            for e in list.iter_mut() {
                if normalize_recent_url(&e.url) == norm {
                    e.pinned = !e.pinned;
                    new_state = e.pinned;
                }
            }
            list.sort_by(|a, b| {
                b.pinned
                    .cmp(&a.pinned)
                    .then_with(|| b.last_connected_unix.cmp(&a.last_connected_unix))
                    .then_with(|| a.url.cmp(&b.url))
            });
        }
        let _ = self.save_recent_hosts();
        new_state
    }

    pub fn remove_recent_host(&self, url: &str) {
        let norm = normalize_recent_url(url);
        {
            let mut list = self.recent_hosts.write().expect("recent_hosts lock");
            list.retain(|e| normalize_recent_url(&e.url) != norm);
        }
        let _ = self.save_recent_hosts();
    }

    pub fn capture_backend(&self) -> CaptureBackend {
        let raw = self
            .config
            .read()
            .expect("config lock")
            .capture_backend
            .clone();
        CaptureBackend::parse(&raw).unwrap_or(CaptureBackend::Auto)
    }

    pub fn permissions(&self) -> HostPermissions {
        self.config.read().expect("config lock").permissions.clone()
    }

    pub fn shared_roots(&self) -> Vec<PathBuf> {
        self.config
            .read()
            .expect("config lock")
            .shared_roots
            .clone()
    }
}

/// Replaces `path` in one step, so a crash or a full disk leaves the previous version intact.
/// `private` files hold secrets and are readable by the owner only from the moment they exist.
pub(crate) fn write_atomic(path: &Path, content: &str, private: bool) -> Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    // Follow a symlinked settings file instead of replacing the link.
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = real.as_path();
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("settings path has no file name")?;
    let tmp = path.with_file_name(format!(
        ".{name}.{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;

    let written = opts
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(content.as_bytes())?;
            f.sync_all()
        })
        .and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written.with_context(|| format!("failed to save {}", path.display()))
}

/// Loads a JSON list or map. A damaged file is renamed instead of being overwritten by the next
/// save, so its contents can still be recovered.
pub(crate) fn load_json_or_set_aside<T: DeserializeOwned + Default>(path: &Path) -> T {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return T::default(),
        Err(e) => {
            tracing::warn!("cannot read {}: {e}", path.display());
            return T::default();
        }
    };
    match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            let aside = path.with_extension(format!("damaged-{}", now_unix_secs()));
            let kept = fs::rename(path, &aside).is_ok();
            tracing::error!(
                "{} is damaged ({e}); starting empty{}",
                path.display(),
                if kept {
                    format!(", old contents kept in {}", aside.display())
                } else {
                    String::new()
                }
            );
            T::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v0_1_1_config_toml_deserializes_preserving_existing_fields() {
        let legacy_toml = r#"
host_name = "workstation-1"
bind = "0.0.0.0:9494"
tls = true
stun_servers = ["stun:stun.example.com:3478"]
turn_servers = []
shared_roots = ["/srv/share"]
auto_approve = true
capture_backend = "x11"

[permissions]
allow_remote = true
allow_files = true
allow_file_write = true
allow_clipboard = false
allow_audio = true
"#;
        let parsed: HostConfig = toml::from_str(legacy_toml).expect("parse legacy config");
        assert_eq!(parsed.host_name, "workstation-1");
        assert_eq!(parsed.bind, "0.0.0.0:9494");
        assert!(parsed.tls);
        assert!(parsed.auto_approve);
        assert_eq!(parsed.capture_backend, "x11");
        assert_eq!(parsed.arbitration_policy, ArbitrationPolicy::Shared);
        assert_eq!(parsed.ui_theme, "dark");
        assert!(parsed.permissions.allow_file_write);
        assert!(!parsed.permissions.allow_clipboard);
    }

    #[test]
    fn recent_hosts_record_pin_dedup_and_persist_round_trip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = HostStore::load_or_init(Some(dir.path().to_path_buf())).expect("load store");

        store.record_recent_host(
            "192.168.1.10:8484/".into(),
            "Studio PC".into(),
            "windows".into(),
        );
        store.record_recent_host(
            "http://192.168.1.20:8484".into(),
            "Linux Box".into(),
            "linux".into(),
        );

        // Pin first host and re-record with normalized URL -> deduplicates and preserves pin
        assert!(store.toggle_pin_recent_host("http://192.168.1.10:8484"));
        store.record_recent_host(
            "http://192.168.1.10:8484/".into(),
            "Studio PC Pro".into(),
            "windows".into(),
        );

        {
            let list = store.recent_hosts.read().unwrap();
            assert_eq!(list.len(), 2);
            assert_eq!(list[0].url, "http://192.168.1.10:8484");
            assert_eq!(list[0].name, "Studio PC Pro");
            assert!(list[0].pinned);
            assert_eq!(list[1].url, "http://192.168.1.20:8484");
            assert!(!list[1].pinned);
        }

        // Reload from disk to verify persistence
        let reloaded =
            HostStore::load_or_init(Some(dir.path().to_path_buf())).expect("reload store");
        {
            let list = reloaded.recent_hosts.read().unwrap();
            assert_eq!(list.len(), 2);
            assert_eq!(list[0].url, "http://192.168.1.10:8484");
            assert!(list[0].pinned);
        }

        reloaded.remove_recent_host("192.168.1.20:8484");
        assert_eq!(reloaded.recent_hosts.read().unwrap().len(), 1);
    }

    #[test]
    fn broken_config_is_reported_and_left_untouched() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        fs::write(&path, "tls = yes\n").unwrap();
        let err = match HostStore::load_or_init(Some(dir.path().to_path_buf())) {
            Ok(_) => panic!("a broken config must not load as defaults"),
            Err(e) => format!("{e:#}"),
        };
        assert!(err.contains("config.toml"), "{err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "tls = yes\n");
    }

    #[test]
    fn config_with_missing_fields_keeps_the_fields_it_has() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(
            dir.path().join("config.toml"),
            "bind = \"100.64.0.7:8484\"\ntls = true\n",
        )
        .unwrap();
        let store = HostStore::load_or_init(Some(dir.path().to_path_buf())).unwrap();
        let cfg = store.config.read().unwrap();
        assert_eq!(cfg.bind, "100.64.0.7:8484");
        assert!(cfg.tls);
        assert!(!cfg.auto_approve);
    }

    #[test]
    fn damaged_device_list_is_set_aside_not_overwritten() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(dir.path().join("trusted_devices.json"), "[{\"device_id\":").unwrap();
        let store = HostStore::load_or_init(Some(dir.path().to_path_buf())).unwrap();
        assert!(store.trusted_devices.read().unwrap().is_empty());
        store.save_trusted().unwrap();
        let kept = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().contains("damaged-"))
            .expect("damaged copy kept");
        assert_eq!(fs::read_to_string(kept.path()).unwrap(), "[{\"device_id\":");
    }

    #[cfg(unix)]
    #[test]
    fn private_files_are_owner_only_and_leave_no_temp_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("secret.json");
        write_atomic(&path, "one", true).unwrap();
        write_atomic(&path, "two", true).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
