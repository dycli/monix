use std::collections::BTreeMap;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const DEFAULT_HOMESERVER: &str = "http://127.0.0.1:6167";
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8998";
pub const DEFAULT_CONFIG_PATH: &str = "/var/lib/matrix-bridge/config.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayConfig {
    #[serde(default = "default_listen")]
    pub listen: String,
    #[serde(default)]
    pub token: String,
}

fn default_listen() -> String {
    DEFAULT_LISTEN.to_owned()
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            listen: default_listen(),
            token: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_homeserver")]
    pub homeserver: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default = "default_channel")]
    pub default_channel: String,
    #[serde(default)]
    pub allowed_senders: Vec<String>,
    #[serde(default)]
    pub channels: BTreeMap<String, String>,
    #[serde(default)]
    pub gateway: GatewayConfig,
}

fn default_homeserver() -> String {
    DEFAULT_HOMESERVER.to_owned()
}

fn default_channel() -> String {
    "alerts".to_owned()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            homeserver: default_homeserver(),
            user_id: String::new(),
            access_token: String::new(),
            device_id: String::new(),
            default_channel: default_channel(),
            allowed_senders: Vec::new(),
            channels: BTreeMap::new(),
            gateway: GatewayConfig::default(),
        }
    }
}

impl Config {
    pub fn resolve_room(&self, channel_or_room: Option<&str>) -> Result<String, String> {
        let target = match channel_or_room {
            Some(s) if !s.is_empty() => s,
            _ => self.default_channel.as_str(),
        };
        if target.is_empty() {
            return Err("no channel or room ID specified and default_channel is empty".to_owned());
        }
        if target.starts_with('!') {
            return Ok(target.to_owned());
        }
        if let Some(room_id) = self.channels.get(target) {
            return Ok(room_id.clone());
        }
        if channel_or_room.is_none() && self.channels.len() == 1 {
            return Ok(self.channels.values().next().cloned().unwrap_or_default());
        }
        let known: Vec<&str> = self.channels.keys().map(String::as_str).collect();
        let list = if known.is_empty() {
            "(none)".to_owned()
        } else {
            known.join(", ")
        };
        Err(format!(
            "unknown channel '{target}'; configured channels: {list}"
        ))
    }

    pub fn channel_for_room(&self, room_id: &str) -> Option<&str> {
        self.channels
            .iter()
            .find_map(|(k, v)| (v == room_id).then_some(k.as_str()))
    }

    pub fn sender_allowed(&self, sender: &str) -> bool {
        self.allowed_senders.is_empty() || self.allowed_senders.iter().any(|s| s == sender)
    }

    pub fn ensure_gateway_token(&mut self) -> Result<&str, String> {
        if self.gateway.token.is_empty() {
            self.gateway.token = random_hex(32)?;
        }
        Ok(&self.gateway.token)
    }
}

pub fn default_config_path() -> PathBuf {
    if let Ok(path) = env::var("MX_CONFIG")
        && !path.is_empty()
    {
        return PathBuf::from(path);
    }
    let system = PathBuf::from(DEFAULT_CONFIG_PATH);
    if system.exists() {
        return system;
    }
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("mx").join("config.json");
    }
    if let Ok(home) = env::var("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".config")
            .join("mx")
            .join("config.json");
    }
    system
}

pub fn default_state_path(config_path: &Path) -> PathBuf {
    if let Ok(path) = env::var("MX_STATE")
        && !path.is_empty()
    {
        return PathBuf::from(path);
    }
    config_path.with_file_name("sync-state.json")
}

pub fn load_config(path: Option<&Path>) -> Result<Config, String> {
    let cfg_path = path.map(PathBuf::from).unwrap_or_else(default_config_path);

    let mut cfg = if cfg_path.exists() {
        let raw = fs::read_to_string(&cfg_path)
            .map_err(|e| format!("failed to read {}: {e}", cfg_path.display()))?;
        serde_json::from_str::<Config>(&raw)
            .map_err(|e| format!("invalid JSON in {}: {e}", cfg_path.display()))?
    } else if env::var("MX_ACCESS_TOKEN").is_ok_and(|v| !v.is_empty()) {
        Config::default()
    } else {
        return Err(format!(
            "config not found at {} (run `matrix-bridge init` or set MX_ACCESS_TOKEN)",
            cfg_path.display()
        ));
    };

    if let Ok(v) = env::var("MX_HOMESERVER")
        && !v.is_empty()
    {
        cfg.homeserver = v;
    }
    if let Ok(v) = env::var("MX_USER_ID")
        && !v.is_empty()
    {
        cfg.user_id = v;
    }
    if let Ok(v) = env::var("MX_ACCESS_TOKEN")
        && !v.is_empty()
    {
        cfg.access_token = v;
    }
    if let Ok(v) = env::var("MX_DEFAULT_CHANNEL")
        && !v.is_empty()
    {
        cfg.default_channel = v;
    }
    if let Ok(v) = env::var("MX_ROOM")
        && !v.is_empty()
    {
        cfg.channels.insert(cfg.default_channel.clone(), v);
    }
    if let Ok(v) = env::var("MX_GATEWAY_LISTEN")
        && !v.is_empty()
    {
        cfg.gateway.listen = v;
    }
    if let Ok(v) = env::var("MX_GATEWAY_TOKEN")
        && !v.is_empty()
    {
        cfg.gateway.token = v;
    }

    cfg.homeserver = cfg.homeserver.trim_end_matches('/').to_owned();
    Ok(cfg)
}

pub fn save_config(cfg: &Config, path: Option<&Path>) -> Result<PathBuf, String> {
    let cfg_path = path.map(PathBuf::from).unwrap_or_else(default_config_path);
    if let Some(parent) = cfg_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    let mut normalized = cfg.clone();
    normalized.homeserver = normalized.homeserver.trim_end_matches('/').to_owned();
    let json = serde_json::to_string_pretty(&normalized)
        .map_err(|e| format!("failed to serialize config: {e}"))?;

    let tmp = cfg_path.with_extension("json.tmp");
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("failed to open {}: {e}", tmp.display()))?;
    file.write_all(json.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("failed to write {}: {e}", tmp.display()))?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("failed to chmod {}: {e}", tmp.display()))?;
    fs::rename(&tmp, &cfg_path).map_err(|e| {
        format!(
            "failed to rename {} -> {}: {e}",
            tmp.display(),
            cfg_path.display()
        )
    })?;
    Ok(cfg_path)
}

pub fn random_hex(num_bytes: usize) -> Result<String, String> {
    let mut buf = vec![0u8; num_bytes];
    let mut f =
        fs::File::open("/dev/urandom").map_err(|e| format!("failed to open /dev/urandom: {e}"))?;
    f.read_exact(&mut buf)
        .map_err(|e| format!("failed to read /dev/urandom: {e}"))?;
    let mut out = String::with_capacity(num_bytes * 2);
    for b in buf {
        out.push(hex_nibble(b >> 4));
        out.push(hex_nibble(b & 0x0f));
    }
    Ok(out)
}

fn hex_nibble(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'a' + (n - 10)) as char,
        _ => unreachable!(),
    }
}

pub fn ct_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_permissions_and_resolve_room() {
        let dir = env::temp_dir().join(format!("mx-cfg-test-{}", random_hex(8).unwrap()));
        let path = dir.join("config.json");
        let mut cfg = Config {
            homeserver: "http://127.0.0.1:6167/".to_owned(),
            user_id: "@water:chat.su.is".to_owned(),
            access_token: "secret".to_owned(),
            default_channel: "alerts".to_owned(),
            allowed_senders: vec!["@dylan:chat.su.is".to_owned()],
            ..Config::default()
        };
        cfg.channels
            .insert("alerts".to_owned(), "!a:chat.su.is".to_owned());
        cfg.channels
            .insert("endgrain".to_owned(), "!e:chat.su.is".to_owned());
        cfg.ensure_gateway_token().unwrap();

        save_config(&cfg, Some(&path)).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let loaded = load_config(Some(&path)).unwrap();
        assert_eq!(loaded.homeserver, "http://127.0.0.1:6167");
        assert_eq!(loaded.resolve_room(None).unwrap(), "!a:chat.su.is");
        assert_eq!(
            loaded.resolve_room(Some("endgrain")).unwrap(),
            "!e:chat.su.is"
        );
        assert_eq!(
            loaded.resolve_room(Some("!raw:chat.su.is")).unwrap(),
            "!raw:chat.su.is"
        );
        assert_eq!(loaded.channel_for_room("!e:chat.su.is"), Some("endgrain"));
        assert!(loaded.resolve_room(Some("missing")).is_err());
        assert!(loaded.sender_allowed("@dylan:chat.su.is"));
        assert!(!loaded.sender_allowed("@other:chat.su.is"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn constant_time_eq() {
        assert!(ct_eq("abc123", "abc123"));
        assert!(!ct_eq("abc123", "abc124"));
        assert!(!ct_eq("abc", "abcd"));
    }
}
