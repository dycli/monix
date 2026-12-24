use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{Config, random_hex};
use crate::format::markdown_to_html;

#[derive(Debug)]
pub struct MatrixError {
    pub status: Option<u16>,
    pub errcode: Option<String>,
    pub message: String,
    pub payload: Value,
}

impl std::fmt::Display for MatrixError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for MatrixError {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub event_id: String,
    pub room_id: String,
    pub sender: String,
    pub body: String,
    pub timestamp_ms: i64,
    pub msgtype: String,
}

#[derive(Debug, Clone)]
pub struct AuthResult {
    pub user_id: String,
    pub access_token: String,
    pub device_id: String,
}

#[derive(Debug, Clone)]
pub struct MatrixClient {
    homeserver: String,
    access_token: String,
    timeout: Duration,
}

impl MatrixClient {
    pub fn new(homeserver: impl Into<String>, access_token: impl Into<String>) -> Self {
        Self {
            homeserver: homeserver.into().trim_end_matches('/').to_owned(),
            access_token: access_token.into(),
            timeout: Duration::from_secs(15),
        }
    }

    pub fn from_config(cfg: &Config) -> Self {
        Self::new(cfg.homeserver.clone(), cfg.access_token.clone())
    }

    pub fn homeserver(&self) -> &str {
        &self.homeserver
    }

    pub fn access_token(&self) -> &str {
        &self.access_token
    }

    pub fn set_access_token(&mut self, token: impl Into<String>) {
        self.access_token = token.into();
    }

    fn agent(&self, timeout: Duration) -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .build()
            .into()
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        auth: bool,
        timeout: Option<Duration>,
    ) -> Result<Value, MatrixError> {
        let url = format!("{}{}", self.homeserver, path);
        let agent = self.agent(timeout.unwrap_or(self.timeout));

        let resp = match method {
            "GET" => {
                let mut req = agent.get(&url).header("Accept", "application/json");
                if auth && !self.access_token.is_empty() {
                    req = req.header("Authorization", &format!("Bearer {}", self.access_token));
                }
                req.call()
            }
            "POST" => {
                let mut req = agent.post(&url).header("Accept", "application/json");
                if auth && !self.access_token.is_empty() {
                    req = req.header("Authorization", &format!("Bearer {}", self.access_token));
                }
                match body {
                    Some(b) => req.send_json(b),
                    None => req.send_empty(),
                }
            }
            "PUT" => {
                let mut req = agent.put(&url).header("Accept", "application/json");
                if auth && !self.access_token.is_empty() {
                    req = req.header("Authorization", &format!("Bearer {}", self.access_token));
                }
                match body {
                    Some(b) => req.send_json(b),
                    None => req.send_empty(),
                }
            }
            other => {
                return Err(MatrixError {
                    status: None,
                    errcode: None,
                    message: format!("unsupported HTTP method {other}"),
                    payload: Value::Null,
                });
            }
        }
        .map_err(|e| MatrixError {
            status: None,
            errcode: None,
            message: format!("request failed ({url}): {e}"),
            payload: Value::Null,
        })?;

        let status = resp.status().as_u16();
        let raw = resp.into_body().read_to_string().map_err(|e| MatrixError {
            status: Some(status),
            errcode: None,
            message: format!("failed reading response ({url}): {e}"),
            payload: Value::Null,
        })?;

        let payload: Value = if raw.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&raw).unwrap_or_else(|_| json!({ "raw": raw }))
        };

        if (200..300).contains(&status) {
            return Ok(payload);
        }

        let errcode = payload
            .get("errcode")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let detail = payload
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("request error");
        let msg = match &errcode {
            Some(code) => format!("HTTP {status} {code}: {detail}"),
            None => format!("HTTP {status}: {detail}"),
        };
        Err(MatrixError {
            status: Some(status),
            errcode,
            message: msg,
            payload,
        })
    }

    pub fn versions(&self) -> Result<Value, MatrixError> {
        self.request("GET", "/_matrix/client/versions", None, false, None)
    }

    pub fn whoami(&self) -> Result<Value, MatrixError> {
        self.request("GET", "/_matrix/client/v3/account/whoami", None, true, None)
    }

    pub fn register(
        &mut self,
        username: &str,
        password: &str,
        registration_token: Option<&str>,
        device_name: &str,
    ) -> Result<AuthResult, MatrixError> {
        let base = json!({
            "username": username,
            "password": password,
            "initial_device_display_name": device_name,
        });
        let res = match self.request(
            "POST",
            "/_matrix/client/v3/register",
            Some(&base),
            false,
            None,
        ) {
            Ok(v) => v,
            Err(err) if err.status == Some(401) => {
                let session = err
                    .payload
                    .get("session")
                    .and_then(Value::as_str)
                    .ok_or_else(|| MatrixError {
                        status: Some(401),
                        errcode: err.errcode.clone(),
                        message: format!("registration requires UIAA without session: {err}"),
                        payload: err.payload.clone(),
                    })?;

                let mut stages = Vec::new();
                if let Some(flows) = err.payload.get("flows").and_then(Value::as_array) {
                    for flow in flows {
                        if let Some(arr) = flow.get("stages").and_then(Value::as_array) {
                            for s in arr {
                                if let Some(name) = s.as_str() {
                                    stages.push(name);
                                }
                            }
                        }
                    }
                }

                let auth_obj = if let Some(tok) = registration_token
                    && stages.contains(&"m.login.registration_token")
                {
                    json!({
                        "type": "m.login.registration_token",
                        "token": tok,
                        "session": session,
                    })
                } else if stages.contains(&"m.login.dummy") {
                    json!({
                        "type": "m.login.dummy",
                        "session": session,
                    })
                } else {
                    return Err(MatrixError {
                        status: Some(401),
                        errcode: err.errcode,
                        message: format!("unsupported registration stages: {stages:?}"),
                        payload: err.payload,
                    });
                };

                let retry = json!({
                    "username": username,
                    "password": password,
                    "initial_device_display_name": device_name,
                    "auth": auth_obj,
                });
                self.request(
                    "POST",
                    "/_matrix/client/v3/register",
                    Some(&retry),
                    false,
                    None,
                )?
            }
            Err(err) => return Err(err),
        };

        let auth = parse_auth(&res)?;
        self.access_token = auth.access_token.clone();
        Ok(auth)
    }

    pub fn login(
        &mut self,
        username: &str,
        password: &str,
        device_name: &str,
    ) -> Result<AuthResult, MatrixError> {
        let body = json!({
            "type": "m.login.password",
            "identifier": { "type": "m.id.user", "user": username },
            "password": password,
            "initial_device_display_name": device_name,
        });
        let res = self.request("POST", "/_matrix/client/v3/login", Some(&body), false, None)?;
        let auth = parse_auth(&res)?;
        self.access_token = auth.access_token.clone();
        Ok(auth)
    }

    pub fn set_display_name(&self, user_id: &str, displayname: &str) -> Result<(), MatrixError> {
        let enc = url_encode(user_id);
        let body = json!({ "displayname": displayname });
        self.request(
            "PUT",
            &format!("/_matrix/client/v3/profile/{enc}/displayname"),
            Some(&body),
            true,
            None,
        )?;
        Ok(())
    }

    pub fn joined_rooms(&self) -> Result<Vec<String>, MatrixError> {
        let res = self.request("GET", "/_matrix/client/v3/joined_rooms", None, true, None)?;
        let rooms = res
            .get("joined_rooms")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        Ok(rooms)
    }

    pub fn room_name(&self, room_id: &str) -> Result<Option<String>, MatrixError> {
        let enc = url_encode(room_id);
        match self.request(
            "GET",
            &format!("/_matrix/client/v3/rooms/{enc}/state/m.room.name"),
            None,
            true,
            None,
        ) {
            Ok(v) => Ok(v.get("name").and_then(Value::as_str).map(str::to_owned)),
            Err(err) if err.status == Some(404) => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub fn create_room(
        &self,
        name: &str,
        topic: Option<&str>,
        invite: &[String],
    ) -> Result<String, MatrixError> {
        let mut body = json!({
            "name": name,
            "preset": "private_chat",
            "visibility": "private",
        });
        if let Some(t) = topic
            && !t.is_empty()
        {
            body["topic"] = json!(t);
        }
        if !invite.is_empty() {
            body["invite"] = json!(invite);
        }
        let res = self.request(
            "POST",
            "/_matrix/client/v3/createRoom",
            Some(&body),
            true,
            None,
        )?;
        res.get("room_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| MatrixError {
                status: None,
                errcode: None,
                message: "createRoom response missing room_id".to_owned(),
                payload: res,
            })
    }

    pub fn invite(&self, room_id: &str, user_id: &str) -> Result<(), MatrixError> {
        let enc = url_encode(room_id);
        let body = json!({ "user_id": user_id });
        self.request(
            "POST",
            &format!("/_matrix/client/v3/rooms/{enc}/invite"),
            Some(&body),
            true,
            None,
        )?;
        Ok(())
    }

    pub fn join(&self, room_id_or_alias: &str) -> Result<String, MatrixError> {
        let enc = url_encode(room_id_or_alias);
        let body = json!({});
        let res = self.request(
            "POST",
            &format!("/_matrix/client/v3/join/{enc}"),
            Some(&body),
            true,
            None,
        )?;
        res.get("room_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| MatrixError {
                status: None,
                errcode: None,
                message: "join response missing room_id".to_owned(),
                payload: res,
            })
    }

    pub fn send_text(
        &self,
        room_id: &str,
        text: &str,
        html: Option<&str>,
        notice: bool,
        reply_to: Option<&str>,
    ) -> Result<String, MatrixError> {
        let mut content = json!({
            "msgtype": if notice { "m.notice" } else { "m.text" },
            "body": text,
        });
        let rendered = html.map(str::to_owned).or_else(|| markdown_to_html(text));
        if let Some(h) = rendered {
            content["format"] = json!("org.matrix.custom.html");
            content["formatted_body"] = json!(h);
        }
        if let Some(ev_id) = reply_to
            && !ev_id.is_empty()
        {
            content["m.relates_to"] = json!({
                "m.in_reply_to": { "event_id": ev_id }
            });
        }
        self.send_event(room_id, "m.room.message", &content)
    }

    pub fn react(&self, room_id: &str, event_id: &str, key: &str) -> Result<String, MatrixError> {
        let content = json!({
            "m.relates_to": {
                "rel_type": "m.annotation",
                "event_id": event_id,
                "key": key,
            }
        });
        self.send_event(room_id, "m.reaction", &content)
    }

    pub fn send_event(
        &self,
        room_id: &str,
        event_type: &str,
        content: &Value,
    ) -> Result<String, MatrixError> {
        let enc_room = url_encode(room_id);
        let enc_type = url_encode(event_type);
        let txn = random_hex(12).map_err(|message| MatrixError {
            status: None,
            errcode: None,
            message,
            payload: Value::Null,
        })?;
        let res = self.request(
            "PUT",
            &format!("/_matrix/client/v3/rooms/{enc_room}/send/{enc_type}/{txn}"),
            Some(content),
            true,
            None,
        )?;
        res.get("event_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| MatrixError {
                status: None,
                errcode: None,
                message: "send response missing event_id".to_owned(),
                payload: res,
            })
    }

    pub fn get_messages(&self, room_id: &str, limit: usize) -> Result<Vec<Message>, MatrixError> {
        let enc = url_encode(room_id);
        let clamped = limit.clamp(1, 100);
        let res = self.request(
            "GET",
            &format!("/_matrix/client/v3/rooms/{enc}/messages?dir=b&limit={clamped}"),
            None,
            true,
            None,
        )?;
        let mut out = Vec::new();
        if let Some(chunk) = res.get("chunk").and_then(Value::as_array) {
            for ev in chunk {
                if ev.get("type").and_then(Value::as_str) != Some("m.room.message") {
                    continue;
                }
                let Some(content) = ev.get("content") else {
                    continue;
                };
                let Some(body) = content.get("body").and_then(Value::as_str) else {
                    continue;
                };
                out.push(Message {
                    event_id: ev
                        .get("event_id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    room_id: room_id.to_owned(),
                    sender: ev
                        .get("sender")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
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
                });
            }
        }
        out.reverse();
        Ok(out)
    }

    pub fn sync(&self, since: Option<&str>, timeout_ms: u64) -> Result<Value, MatrixError> {
        let path = match since {
            Some(s) if !s.is_empty() => format!(
                "/_matrix/client/v3/sync?timeout={timeout_ms}&since={}",
                url_encode(s)
            ),
            _ => format!("/_matrix/client/v3/sync?timeout={timeout_ms}"),
        };
        let http_timeout =
            Duration::from_millis(timeout_ms).saturating_add(Duration::from_secs(15));
        self.request("GET", &path, None, true, Some(http_timeout))
    }
}

fn parse_auth(res: &Value) -> Result<AuthResult, MatrixError> {
    let user_id = res
        .get("user_id")
        .and_then(Value::as_str)
        .ok_or_else(|| MatrixError {
            status: None,
            errcode: None,
            message: "auth response missing user_id".to_owned(),
            payload: res.clone(),
        })?
        .to_owned();
    let access_token = res
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| MatrixError {
            status: None,
            errcode: None,
            message: "auth response missing access_token".to_owned(),
            payload: res.clone(),
        })?
        .to_owned();
    let device_id = res
        .get("device_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    Ok(AuthResult {
        user_id,
        access_token,
        device_id,
    })
}

pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
