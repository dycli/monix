use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::client::MatrixClient;
use crate::config::{Config, load_config};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboundMessage {
    pub event_id: String,
    pub room_id: String,
    pub channel: Option<String>,
    pub sender: String,
    pub body: String,
    pub timestamp_ms: i64,
    pub msgtype: String,
}

#[derive(Serialize, Deserialize)]
struct SyncState {
    next_batch: String,
}

pub fn load_since(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let st: SyncState = serde_json::from_str(&raw).ok()?;
    (!st.next_batch.is_empty()).then_some(st.next_batch)
}

pub fn save_since(path: &Path, next_batch: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    let raw = serde_json::to_string(&SyncState {
        next_batch: next_batch.to_owned(),
    })
    .map_err(|e| format!("failed to serialize sync state: {e}"))?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("failed to open {}: {e}", tmp.display()))?;
    file.write_all(raw.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .map_err(|e| format!("failed to write {}: {e}", tmp.display()))?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("failed to chmod {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| {
        format!(
            "failed to rename {} -> {}: {e}",
            tmp.display(),
            path.display()
        )
    })?;
    Ok(())
}

pub struct SyncOptions {
    pub config_path: Option<PathBuf>,
    pub state_path: PathBuf,
    pub auto_join: bool,
    pub exec_cmd: Option<String>,
    pub print_json: bool,
    pub print_events: bool,
}

pub fn process_sync(
    client: &MatrixClient,
    cfg: &Config,
    payload: &Value,
    initial: bool,
    opts: &SyncOptions,
) -> Vec<InboundMessage> {
    let rooms = payload.get("rooms");

    if opts.auto_join
        && let Some(invites) = rooms
            .and_then(|r| r.get("invite"))
            .and_then(Value::as_object)
    {
        for (room_id, room_data) in invites {
            if let Some(inviter) = invite_sender(room_data, &cfg.user_id)
                && cfg.sender_allowed(&inviter)
            {
                match client.join(room_id) {
                    Ok(_) => {
                        eprintln!("matrix-bridge: joined {room_id} (invited by {inviter})");
                    }
                    Err(e) => {
                        eprintln!("matrix-bridge: failed to join {room_id}: {e}");
                    }
                }
            }
        }
    }

    let mut received = Vec::new();
    if !initial && let Some(joins) = rooms.and_then(|r| r.get("join")).and_then(Value::as_object) {
        for (room_id, room_data) in joins {
            let Some(events) = room_data
                .get("timeline")
                .and_then(|t| t.get("events"))
                .and_then(Value::as_array)
            else {
                continue;
            };
            for ev in events {
                let ev_type = ev.get("type").and_then(Value::as_str).unwrap_or("");
                let sender = ev.get("sender").and_then(Value::as_str).unwrap_or("");
                if sender == cfg.user_id {
                    continue;
                }
                if ev_type == "m.room.encrypted" {
                    eprintln!(
                        "matrix-bridge: warning: encrypted event in {room_id} from {sender} \
                         (use an unencrypted room on chat.su.is)"
                    );
                    continue;
                }
                if ev_type != "m.room.message" {
                    continue;
                }
                let Some(content) = ev.get("content") else {
                    continue;
                };
                let Some(body) = content.get("body").and_then(Value::as_str) else {
                    continue;
                };
                let msg = InboundMessage {
                    event_id: ev
                        .get("event_id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    room_id: room_id.clone(),
                    channel: cfg.channel_for_room(room_id).map(str::to_owned),
                    sender: sender.to_owned(),
                    body: body.to_owned(),
                    timestamp_ms: ev
                        .get("origin_server_ts")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                    msgtype: content
                        .get("msgtype")
                        .and_then(Value::as_str)
                        .unwrap_or("m.text")
                        .to_owned(),
                };
                if opts.print_events {
                    if opts.print_json {
                        if let Ok(line) = serde_json::to_string(&msg) {
                            println!("{line}");
                        }
                    } else {
                        let label = msg.channel.as_deref().unwrap_or(&msg.room_id);
                        println!("[{label}] {}: {}", msg.sender, msg.body);
                    }
                }
                if let Some(cmd) = &opts.exec_cmd
                    && cfg.sender_allowed(&msg.sender)
                {
                    run_exec_hook(client, cmd, &msg);
                }
                received.push(msg);
            }
        }
    }

    if let Some(next_batch) = payload.get("next_batch").and_then(Value::as_str)
        && !next_batch.is_empty()
        && let Err(e) = save_since(&opts.state_path, next_batch)
    {
        eprintln!("matrix-bridge: failed to persist sync cursor: {e}");
    }

    received
}

fn invite_sender(room_data: &Value, my_user_id: &str) -> Option<String> {
    let events = room_data
        .get("invite_state")
        .and_then(|s| s.get("events"))
        .and_then(Value::as_array)?;
    for ev in events {
        let is_member = ev.get("type").and_then(Value::as_str) == Some("m.room.member");
        let is_me = ev.get("state_key").and_then(Value::as_str) == Some(my_user_id);
        let is_invite = ev
            .get("content")
            .and_then(|c| c.get("membership"))
            .and_then(Value::as_str)
            == Some("invite");
        if is_member && is_me && is_invite {
            return ev.get("sender").and_then(Value::as_str).map(str::to_owned);
        }
    }
    None
}

fn run_exec_hook(client: &MatrixClient, cmd: &str, msg: &InboundMessage) {
    let payload = json!(msg).to_string();
    let child = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .env("MX_EVENT_ID", &msg.event_id)
        .env("MX_ROOM_ID", &msg.room_id)
        .env("MX_CHANNEL", msg.channel.as_deref().unwrap_or(""))
        .env("MX_SENDER", &msg.sender)
        .env("MX_BODY", &msg.body)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();

    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            eprintln!("matrix-bridge: hook spawn failed: {e}");
            return;
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload.as_bytes());
    }

    match child.wait_with_output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if !stdout.is_empty()
                && let Err(e) =
                    client.send_text(&msg.room_id, &stdout, None, false, Some(&msg.event_id))
            {
                eprintln!("matrix-bridge: hook reply failed: {e}");
            }
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                if !stderr.is_empty() {
                    eprintln!("matrix-bridge: hook stderr: {stderr}");
                }
            }
        }
        Err(e) => {
            eprintln!("matrix-bridge: hook wait failed: {e}");
        }
    }
}

pub fn run_forever(client: MatrixClient, cfg: Config, opts: SyncOptions, stop: Arc<AtomicBool>) {
    let mut since = load_since(&opts.state_path);
    let mut backoff = Duration::from_secs(2);

    while !stop.load(Ordering::Relaxed) {
        let initial = since.is_none();
        let timeout_ms = if initial { 0 } else { 30_000 };
        match client.sync(since.as_deref(), timeout_ms) {
            Ok(payload) => {
                let active_cfg = opts
                    .config_path
                    .as_deref()
                    .and_then(|p| load_config(Some(p)).ok())
                    .unwrap_or_else(|| cfg.clone());
                process_sync(&client, &active_cfg, &payload, initial, &opts);
                if let Some(nb) = payload.get("next_batch").and_then(Value::as_str)
                    && !nb.is_empty()
                {
                    since = Some(nb.to_owned());
                }
                backoff = Duration::from_secs(2);
            }
            Err(e) => {
                eprintln!(
                    "matrix-bridge: sync error: {e} (retrying in {}s)",
                    backoff.as_secs()
                );
                let mut slept = Duration::ZERO;
                while slept < backoff && !stop.load(Ordering::Relaxed) {
                    let step = Duration::from_millis(250);
                    std::thread::sleep(step);
                    slept += step;
                }
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }
    }
}
