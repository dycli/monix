use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::MatrixClient;
use crate::config::{Config, ct_eq, load_config};
use crate::format::{EndgrainEvent, format_alert, format_endgrain_event};

#[derive(Clone)]
pub struct GatewayState {
    pub client: MatrixClient,
    pub cfg: Arc<Config>,
    pub config_path: Option<PathBuf>,
}

impl GatewayState {
    fn active_config(&self) -> Arc<Config> {
        self.config_path
            .as_deref()
            .and_then(|p| load_config(Some(p)).ok())
            .map(Arc::new)
            .unwrap_or_else(|| self.cfg.clone())
    }
}

pub fn build_router(state: GatewayState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/send", post(send))
        .route("/messages", get(messages))
        .route("/hooks/endgrain", post(hook_endgrain))
        .with_state(state)
}

fn check_auth(headers: &HeaderMap, expected: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    let Some(raw) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some(token) = raw.strip_prefix("Bearer ").map(str::trim) else {
        return false;
    };
    ct_eq(token, expected)
}

fn err_resp(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

async fn health(State(st): State<GatewayState>) -> Json<Value> {
    let cfg = st.active_config();
    let channels: Vec<&str> = cfg.channels.keys().map(String::as_str).collect();
    Json(json!({
        "ok": true,
        "user_id": cfg.user_id,
        "channels": channels,
    }))
}

#[derive(Deserialize)]
struct SendBody {
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    notice: bool,
    #[serde(default)]
    reply_to: Option<String>,
}

async fn send(
    State(st): State<GatewayState>,
    headers: HeaderMap,
    Json(body): Json<SendBody>,
) -> Response {
    let cfg = st.active_config();
    if !check_auth(&headers, &cfg.gateway.token) {
        return err_resp(StatusCode::UNAUTHORIZED, "unauthorized");
    }

    let room_id = match cfg.resolve_room(body.channel.as_deref()) {
        Ok(r) => r,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
    };

    let text = body.text.or(body.body).unwrap_or_default();
    let (plain, html_body) = if let Some(title) = body.title.as_deref()
        && !title.trim().is_empty()
    {
        let level = body.level.as_deref().unwrap_or("info");
        let (p, h) = format_alert(
            title,
            &text,
            level,
            body.source.as_deref(),
            body.url.as_deref(),
        );
        (p, Some(h))
    } else {
        if text.trim().is_empty() {
            return err_resp(StatusCode::BAD_REQUEST, "text or title is required");
        }
        (text, body.html)
    };

    let client = st.client.clone();
    let rid = room_id.clone();
    let notice = body.notice;
    let reply_to = body.reply_to;

    let res = tokio::task::spawn_blocking(move || {
        client.send_text(
            &rid,
            &plain,
            html_body.as_deref(),
            notice,
            reply_to.as_deref(),
        )
    })
    .await;

    match res {
        Ok(Ok(event_id)) => Json(json!({
            "ok": true,
            "room_id": room_id,
            "event_id": event_id,
        }))
        .into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_GATEWAY, e.to_string()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct MessagesQuery {
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn messages(
    State(st): State<GatewayState>,
    headers: HeaderMap,
    Query(q): Query<MessagesQuery>,
) -> Response {
    let cfg = st.active_config();
    if !check_auth(&headers, &cfg.gateway.token) {
        return err_resp(StatusCode::UNAUTHORIZED, "unauthorized");
    }

    let room_id = match cfg.resolve_room(q.channel.as_deref()) {
        Ok(r) => r,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
    };
    let limit = q.limit.unwrap_or(20).clamp(1, 100);
    let client = st.client.clone();
    let rid = room_id.clone();

    let res = tokio::task::spawn_blocking(move || client.get_messages(&rid, limit)).await;
    match res {
        Ok(Ok(msgs)) => Json(json!({
            "room_id": room_id,
            "messages": msgs,
        }))
        .into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_GATEWAY, e.to_string()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn hook_endgrain(
    State(st): State<GatewayState>,
    headers: HeaderMap,
    Json(ev): Json<EndgrainEvent>,
) -> Response {
    let cfg = st.active_config();
    if !check_auth(&headers, &cfg.gateway.token) {
        return err_resp(StatusCode::UNAUTHORIZED, "unauthorized");
    }

    let target = ev
        .channel
        .as_deref()
        .or_else(|| cfg.channels.contains_key("endgrain").then_some("endgrain"));
    let room_id = match cfg.resolve_room(target) {
        Ok(r) => r,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
    };

    let (plain, html_body) = format_endgrain_event(&ev);
    let client = st.client.clone();
    let rid = room_id.clone();
    let res = tokio::task::spawn_blocking(move || {
        client.send_text(&rid, &plain, Some(&html_body), false, None)
    })
    .await;

    match res {
        Ok(Ok(event_id)) => Json(json!({
            "ok": true,
            "room_id": room_id,
            "event_id": event_id,
        }))
        .into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_GATEWAY, e.to_string()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use axum::extract::Path;
    use axum::routing::put;

    use super::*;
    use crate::config::{GatewayConfig, random_hex};
    use crate::sync_loop::{SyncOptions, load_since, process_sync};

    #[derive(Default)]
    struct MockState {
        register_calls: usize,
        rooms: BTreeMap<String, Value>,
        sent: Vec<(String, String, Value)>,
        joined: Vec<String>,
        next_event: usize,
        next_room: usize,
    }

    async fn spawn_mock_matrix() -> (String, Arc<Mutex<MockState>>) {
        let st = Arc::new(Mutex::new(MockState::default()));

        let app = Router::new()
            .route(
                "/_matrix/client/versions",
                get(|| async { Json(json!({"versions": ["v1.11"]})) }),
            )
            .route(
                "/_matrix/client/v3/register",
                post(
                    |State(ms): State<Arc<Mutex<MockState>>>, Json(body): Json<Value>| async move {
                        let mut g = ms.lock().unwrap();
                        g.register_calls += 1;
                        let Some(auth) = body.get("auth") else {
                            return (
                                StatusCode::UNAUTHORIZED,
                                Json(json!({
                                    "flows": [{"stages": ["m.login.registration_token"]}],
                                    "session": "sess_1",
                                })),
                            );
                        };
                        if auth.get("token").and_then(Value::as_str) == Some("reg_tok")
                            && auth.get("session").and_then(Value::as_str) == Some("sess_1")
                        {
                            return (
                                StatusCode::OK,
                                Json(json!({
                                    "user_id": "@water:chat.su.is",
                                    "access_token": "bot_tok_1",
                                    "device_id": "DEV1",
                                })),
                            );
                        }
                        (
                            StatusCode::UNAUTHORIZED,
                            Json(json!({"errcode": "M_FORBIDDEN", "error": "bad token"})),
                        )
                    },
                ),
            )
            .route(
                "/_matrix/client/v3/account/whoami",
                get(|headers: HeaderMap| async move {
                    if headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        == Some("Bearer bot_tok_1")
                    {
                        (
                            StatusCode::OK,
                            Json(json!({"user_id": "@water:chat.su.is", "device_id": "DEV1"})),
                        )
                    } else {
                        (
                            StatusCode::UNAUTHORIZED,
                            Json(json!({"errcode": "M_UNKNOWN_TOKEN", "error": "bad"})),
                        )
                    }
                }),
            )
            .route(
                "/_matrix/client/v3/createRoom",
                post(
                    |State(ms): State<Arc<Mutex<MockState>>>, Json(body): Json<Value>| async move {
                        let mut g = ms.lock().unwrap();
                        g.next_room += 1;
                        let rid = format!("!room{}:chat.su.is", g.next_room);
                        g.rooms.insert(rid.clone(), body);
                        Json(json!({"room_id": rid}))
                    },
                ),
            )
            .route(
                "/_matrix/client/v3/join/{room}",
                post(
                    |State(ms): State<Arc<Mutex<MockState>>>, Path(room): Path<String>| async move {
                        let mut g = ms.lock().unwrap();
                        g.joined.push(room.clone());
                        Json(json!({"room_id": room}))
                    },
                ),
            )
            .route(
                "/_matrix/client/v3/rooms/{room}/send/{ev_type}/{txn}",
                put(
                    |State(ms): State<Arc<Mutex<MockState>>>,
                     Path((room, _ev_type, _txn)): Path<(String, String, String)>,
                     Json(body): Json<Value>| async move {
                        let mut g = ms.lock().unwrap();
                        g.next_event += 1;
                        let ev_id = format!("$ev{}", g.next_event);
                        g.sent.push((room, ev_id.clone(), body));
                        Json(json!({"event_id": ev_id}))
                    },
                ),
            )
            .route(
                "/_matrix/client/v3/rooms/{room}/messages",
                get(
                    |State(ms): State<Arc<Mutex<MockState>>>, Path(room): Path<String>| async move {
                        let g = ms.lock().unwrap();
                        let mut chunk: Vec<Value> = g
                            .sent
                            .iter()
                            .enumerate()
                            .filter(|(_, (r, _, _))| r == &room)
                            .map(|(idx, (_, ev_id, content))| {
                                json!({
                                    "type": "m.room.message",
                                    "event_id": ev_id,
                                    "sender": "@water:chat.su.is",
                                    "origin_server_ts": 1_700_000_000_000i64 + idx as i64,
                                    "content": content,
                                })
                            })
                            .collect();
                        chunk.reverse();
                        Json(json!({"chunk": chunk}))
                    },
                ),
            )
            .with_state(st.clone());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), st)
    }

    #[tokio::test]
    async fn end_to_end_client_sync_and_gateway() {
        let (hs_url, mock) = spawn_mock_matrix().await;

        // 1. UIAA register + createRoom + send_text + get_messages
        let hs = hs_url.clone();
        let (room_id, ev1, ev2) = tokio::task::spawn_blocking(move || {
            let mut client = MatrixClient::new(&hs, "");
            let auth = client
                .register("water", "pw", Some("reg_tok"), "matrix-bridge")
                .unwrap();
            assert_eq!(auth.user_id, "@water:chat.su.is");
            let rid = client
                .create_room("Alerts", Some("topic"), &["@dylan:chat.su.is".to_owned()])
                .unwrap();
            let e1 = client
                .send_text(&rid, "hello **world**", None, false, None)
                .unwrap();
            let e2 = client
                .send_text(&rid, "quiet", None, true, Some(&e1))
                .unwrap();
            let _react = client.react(&rid, &e1, "👀").unwrap();
            let msgs = client.get_messages(&rid, 10).unwrap();
            assert_eq!(msgs.len(), 2);
            assert_eq!(msgs[0].event_id, e1);
            assert_eq!(msgs[1].event_id, e2);
            (rid, e1, e2)
        })
        .await
        .unwrap();
        assert_eq!(mock.lock().unwrap().register_calls, 2);
        assert_ne!(ev1, ev2);

        // 2. Sync worker: skips initial backlog, auto-joins allowed invite only, ignores stranger
        let dir = std::env::temp_dir().join(format!("mx-sync-test-{}", random_hex(8).unwrap()));
        let state_path = dir.join("sync.json");
        let mut cfg = Config {
            homeserver: hs_url.clone(),
            user_id: "@water:chat.su.is".to_owned(),
            access_token: "bot_tok_1".to_owned(),
            default_channel: "alerts".to_owned(),
            allowed_senders: vec!["@dylan:chat.su.is".to_owned()],
            gateway: GatewayConfig {
                listen: "127.0.0.1:0".to_owned(),
                token: "gw_secret".to_owned(),
            },
            ..Config::default()
        };
        cfg.channels.insert("alerts".to_owned(), room_id.clone());
        cfg.channels
            .insert("endgrain".to_owned(), "!eg:chat.su.is".to_owned());

        let sync_cfg = cfg.clone();
        let sp = state_path.clone();
        tokio::task::spawn_blocking(move || {
            let client = MatrixClient::from_config(&sync_cfg);
            let opts = SyncOptions {
                config_path: None,
                state_path: sp.clone(),
                auto_join: true,
                exec_cmd: None,
                print_json: false,
                print_events: false,
            };
            let initial = json!({
                "next_batch": "b1",
                "rooms": {
                    "join": {
                        "!eg:chat.su.is": {
                            "timeline": {
                                "events": [{
                                    "type": "m.room.message",
                                    "event_id": "$old",
                                    "sender": "@dylan:chat.su.is",
                                    "origin_server_ts": 10,
                                    "content": {"msgtype": "m.text", "body": "old"}
                                }]
                            }
                        }
                    }
                }
            });
            assert!(process_sync(&client, &sync_cfg, &initial, true, &opts).is_empty());
            assert_eq!(load_since(&sp).as_deref(), Some("b1"));

            let incr = json!({
                "next_batch": "b2",
                "rooms": {
                    "invite": {
                        "!ok:chat.su.is": {
                            "invite_state": {
                                "events": [{
                                    "type": "m.room.member",
                                    "state_key": "@water:chat.su.is",
                                    "sender": "@dylan:chat.su.is",
                                    "content": {"membership": "invite"}
                                }]
                            }
                        },
                        "!nope:chat.su.is": {
                            "invite_state": {
                                "events": [{
                                    "type": "m.room.member",
                                    "state_key": "@water:chat.su.is",
                                    "sender": "@stranger:chat.su.is",
                                    "content": {"membership": "invite"}
                                }]
                            }
                        }
                    },
                    "join": {
                        "!eg:chat.su.is": {
                            "timeline": {
                                "events": [
                                    {
                                        "type": "m.room.message",
                                        "event_id": "$self",
                                        "sender": "@water:chat.su.is",
                                        "origin_server_ts": 20,
                                        "content": {"msgtype": "m.text", "body": "echo"}
                                    },
                                    {
                                        "type": "m.room.message",
                                        "event_id": "$in1",
                                        "sender": "@dylan:chat.su.is",
                                        "origin_server_ts": 21,
                                        "content": {"msgtype": "m.text", "body": "hi water"}
                                    }
                                ]
                            }
                        }
                    }
                }
            });
            let got = process_sync(&client, &sync_cfg, &incr, false, &opts);
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].body, "hi water");
            assert_eq!(got[0].channel.as_deref(), Some("endgrain"));
            assert_eq!(load_since(&sp).as_deref(), Some("b2"));
        })
        .await
        .unwrap();
        assert_eq!(mock.lock().unwrap().joined, vec!["!ok:chat.su.is"]);
        let _ = std::fs::remove_dir_all(&dir);

        // 3. Gateway: /health (with hot-reloaded config), 401 without token, /send, /hooks/endgrain, /messages
        let cfg_dir =
            std::env::temp_dir().join(format!("mx-gw-cfg-test-{}", random_hex(8).unwrap()));
        let cfg_file = cfg_dir.join("config.json");
        crate::config::save_config(&cfg, Some(&cfg_file)).unwrap();
        let gw_state = GatewayState {
            client: MatrixClient::from_config(&cfg),
            cfg: Arc::new(cfg.clone()),
            config_path: Some(cfg_file.clone()),
        };
        let gw_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gw_addr = gw_listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(gw_listener, build_router(gw_state)).await;
        });

        let gw_base = format!("http://{gw_addr}");
        tokio::task::spawn_blocking(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .into();

            let health: Value = agent
                .get(&format!("{gw_base}/health"))
                .call()
                .unwrap()
                .into_body()
                .read_json()
                .unwrap();
            assert_eq!(health["ok"], true);

            let unauth = agent
                .post(&format!("{gw_base}/send"))
                .send_json(json!({"text": "blocked"}))
                .unwrap();
            assert_eq!(unauth.status().as_u16(), 401);

            let sent: Value = agent
                .post(&format!("{gw_base}/send"))
                .header("Authorization", "Bearer gw_secret")
                .send_json(json!({
                    "channel": "alerts",
                    "title": "Backup OK",
                    "text": "3.2 GB synced",
                    "level": "ok"
                }))
                .unwrap()
                .into_body()
                .read_json()
                .unwrap();
            assert_eq!(sent["ok"], true);

            let eg: Value = agent
                .post(&format!("{gw_base}/hooks/endgrain"))
                .header("Authorization", "Bearer gw_secret")
                .send_json(json!({
                    "kind": "cover",
                    "staff": "Sam",
                    "date": "2026-12-29",
                    "note": "can cover AM"
                }))
                .unwrap()
                .into_body()
                .read_json()
                .unwrap();
            assert_eq!(eg["room_id"], "!eg:chat.su.is");

            let hist: Value = agent
                .get(&format!("{gw_base}/messages?channel=endgrain&limit=5"))
                .header("Authorization", "Bearer gw_secret")
                .call()
                .unwrap()
                .into_body()
                .read_json()
                .unwrap();
            let arr = hist["messages"].as_array().unwrap();
            assert_eq!(arr.len(), 1);
            assert!(
                arr[0]["body"]
                    .as_str()
                    .unwrap()
                    .contains("Shift cover offer — Sam")
            );

            // Hot-reload: adding a new channel to config.json is visible immediately on /health
            let mut updated = cfg.clone();
            updated
                .channels
                .insert("bob".to_owned(), "!bob:chat.su.is".to_owned());
            crate::config::save_config(&updated, Some(&cfg_file)).unwrap();
            let health2: Value = agent
                .get(&format!("{gw_base}/health"))
                .call()
                .unwrap()
                .into_body()
                .read_json()
                .unwrap();
            let chans = health2["channels"].as_array().unwrap();
            assert!(chans.iter().any(|c| c.as_str() == Some("bob")));
        })
        .await
        .unwrap();
        let _ = std::fs::remove_dir_all(&cfg_dir);
    }
}
