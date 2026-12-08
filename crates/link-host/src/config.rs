use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::{Context, Result};
use link_capture::CaptureBackend;
use link_protocol::{
    ArbitrationPolicy, DeviceIdentity, FavoriteEntry, HostPermissions, ResumeState, TrustedDevice,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub capture_backend: String,
    #[serde(default)]
    pub arbitration_policy: ArbitrationPolicy,
}

impl Default for HostConfig {
    fn default() -> Self {
        let host_name = std::env::var("HOSTNAME")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "link-anything-host".to_string());

        let home = default_home_dir();
        Self {
            host_name,
            bind: "0.0.0.0:8484".to_string(),
            tls: false,
            relay_url: None,
            stun_servers: vec!["stun:stun.l.google.com:19302".to_string()],
            turn_servers: Vec::new(),
            shared_roots: vec![home],
            permissions: HostPermissions::default(),
            auto_approve: false,
            capture_backend: "auto".to_string(),
            arbitration_policy: ArbitrationPolicy::default(),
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
}

impl HostStore {
    pub fn load_or_init(config_dir: Option<PathBuf>) -> Result<Arc<Self>> {
        let dir = config_dir.unwrap_or_else(default_config_dir);
        fs::create_dir_all(&dir)
            .with_context(|| format!("failed to create config dir {}", dir.display()))?;

        let id_path = dir.join("identity.json");
        let identity = if id_path.exists() {
            let raw = fs::read_to_string(&id_path)?;
            serde_json::from_str(&raw).unwrap_or_else(|_| DeviceIdentity::generate())
        } else {
            let id = DeviceIdentity::generate();
            write_private_file(&id_path, &serde_json::to_string_pretty(&id)?)?;
            id
        };

        let cfg_path = dir.join("config.toml");
        let config = if cfg_path.exists() {
            let raw = fs::read_to_string(&cfg_path)?;
            toml::from_str(&raw).unwrap_or_default()
        } else {
            let cfg = HostConfig::default();
            fs::write(&cfg_path, toml::to_string_pretty(&cfg)?)?;
            cfg
        };

        let trusted_path = dir.join("trusted_devices.json");
        let trusted_devices: Vec<TrustedDevice> = if trusted_path.exists() {
            fs::read_to_string(&trusted_path)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let fav_path = dir.join("favorites.json");
        let favorites: Vec<FavoriteEntry> = if fav_path.exists() {
            fs::read_to_string(&fav_path)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let resume_path = dir.join("resume.json");
        let resumes: HashMap<String, ResumeState> = if resume_path.exists() {
            fs::read_to_string(&resume_path)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        } else {
            HashMap::new()
        };

        Ok(Arc::new(Self {
            config_dir: dir,
            identity,
            config: RwLock::new(config),
            trusted_devices: RwLock::new(trusted_devices),
            favorites: RwLock::new(favorites),
            resumes: RwLock::new(resumes),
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
            config_dir,
            identity: DeviceIdentity::generate(),
            config: RwLock::new(cfg),
            trusted_devices: RwLock::new(Vec::new()),
            favorites: RwLock::new(Vec::new()),
            resumes: RwLock::new(HashMap::new()),
        })
    }

    pub fn save_config(&self) -> Result<()> {
        let cfg = self.config.read().expect("config lock").clone();
        fs::write(
            self.config_dir.join("config.toml"),
            toml::to_string_pretty(&cfg)?,
        )?;
        Ok(())
    }

    pub fn save_trusted(&self) -> Result<()> {
        let list = self.trusted_devices.read().expect("trusted lock").clone();
        write_private_file(
            &self.config_dir.join("trusted_devices.json"),
            &serde_json::to_string_pretty(&list)?,
        )?;
        Ok(())
    }

    pub fn save_favorites(&self) -> Result<()> {
        let list = self.favorites.read().expect("fav lock").clone();
        fs::write(
            self.config_dir.join("favorites.json"),
            serde_json::to_string_pretty(&list)?,
        )?;
        Ok(())
    }

    pub fn save_resumes(&self) -> Result<()> {
        let map = self.resumes.read().expect("resume lock").clone();
        fs::write(
            self.config_dir.join("resume.json"),
            serde_json::to_string_pretty(&map)?,
        )?;
        Ok(())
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

fn write_private_file(path: &Path, content: &str) -> Result<()> {
    fs::write(path, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o600);
        let _ = fs::set_permissions(path, perms);
    }
    Ok(())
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
        assert!(parsed.permissions.allow_file_write);
        assert!(!parsed.permissions.allow_clipboard);
    }
}
