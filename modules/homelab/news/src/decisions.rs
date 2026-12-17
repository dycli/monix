//! Zero-dependency stdlib Unix-socket client for Gemini Decisions
//! (`POST /v1beta/decisions` via Water's `key-proxy` socket).
//!
//! Scores newly ingested items with `gemini-decision-2` for editorial signal,
//! briefing worthiness, and topic classification. Never holds an API key.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MODEL: &str = "gemini-decision-2";
const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
const MAX_SUMMARY_CHARS: usize = 600;

#[derive(Debug, Clone)]
pub struct ScoreCandidate {
    pub id: i64,
    pub source_title: String,
    pub category: String,
    pub title: String,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemScore {
    pub signal: f64,
    pub briefing_worthy: f64,
    pub topic: String,
}

fn truncate_str(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

/// Builds the `POST /v1beta/decisions` JSON request payload for one news item.
pub fn build_request_body(item: &ScoreCandidate) -> Value {
    let summary = truncate_str(item.summary.trim(), MAX_SUMMARY_CHARS);
    let input = format!(
        "Source: {} ({})\nTitle: {}\nSummary: {}",
        item.source_title.trim(),
        item.category.trim(),
        item.title.trim(),
        summary,
    );

    json!({
        "model": MODEL,
        "input": input,
        "questions": {
            "signal": {
                "type": "score",
                "instructions": "Rate the editorial signal vs noise of this news item.",
                "criteria": [
                    "0: Noise, spam, clickbait, or redundant wire rehash",
                    "1: Minor update or routine coverage",
                    "2: Substantive development worth knowing",
                    "3: Major breaking event or high-impact deep analysis"
                ]
            },
            "briefing_worthy": {
                "type": "noul",
                "instructions": "Should this item be included in Dylan's daily Situation Briefing?",
                "criteria": {
                    "true_description": "Worth including in Dylan's daily Situation Briefing (significant tech/AI, markets/macro, policy, or real-world news)",
                    "false_description": "Not worth briefing (fluff, listicle, routine filler, or redundant rehash)"
                }
            },
            "topic": {
                "type": "choice",
                "instructions": "Classify the primary topic bucket of this news item.",
                "criteria": {
                    "ai_tech": "AI, software, semiconductors, cybersecurity, and technology industry",
                    "markets_econ": "Financial markets, macroeconomics, central banks, and business",
                    "policy_world": "Geopolitics, law, government policy, conflicts, and world affairs",
                    "science_eng": "Science, engineering, space, energy, medicine, and research",
                    "culture_other": "Culture, media, lifestyle, sports, local filler, or other"
                }
            }
        }
    })
}

/// Parses a `POST /v1beta/decisions` JSON response body into an [`ItemScore`].
pub fn parse_response_body(raw: &[u8]) -> Result<ItemScore, String> {
    let v: Value =
        serde_json::from_slice(raw).map_err(|e| format!("invalid decisions JSON: {e}"))?;
    if let Some(err) = v.get("error") {
        return Err(format!("decisions API error: {err}"));
    }
    let answers = v
        .get("answers")
        .ok_or_else(|| "missing answers object in decisions response".to_owned())?;

    let signal = answers
        .pointer("/signal/score")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .ok_or_else(|| "missing numeric answers.signal.score".to_owned())?;

    let briefing_worthy = answers
        .pointer("/briefing_worthy/noul")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .ok_or_else(|| "missing numeric answers.briefing_worthy.noul".to_owned())?;

    let topic = answers
        .pointer("/topic/choice")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing string answers.topic.choice".to_owned())?
        .to_owned();

    Ok(ItemScore {
        signal,
        briefing_worthy,
        topic,
    })
}

fn find_header_end(raw: &[u8]) -> Option<(usize, usize)> {
    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some((pos, pos + 4));
    }
    raw.windows(2)
        .position(|w| w == b"\n\n")
        .map(|pos| (pos, pos + 2))
}

fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let crlf = data
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| "malformed chunked response (missing size line)".to_owned())?;
        let size_str = std::str::from_utf8(&data[..crlf])
            .map_err(|e| format!("invalid chunk size utf8: {e}"))?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16)
            .map_err(|e| format!("invalid chunk size '{size_str}': {e}"))?;
        data = &data[crlf + 2..];
        if size == 0 {
            break;
        }
        if data.len() < size + 2 {
            return Err("truncated chunked response body".to_owned());
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
    Ok(out)
}

fn parse_http_response(raw: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let (hdr_end, body_start) =
        find_header_end(raw).ok_or_else(|| "incomplete HTTP response headers".to_owned())?;
    let headers = std::str::from_utf8(&raw[..hdr_end])
        .map_err(|e| format!("invalid HTTP header UTF-8: {e}"))?;
    let status_line = headers
        .lines()
        .next()
        .ok_or_else(|| "empty HTTP status line".to_owned())?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("unparseable HTTP status line: {status_line}"))?;

    let is_chunked = headers.lines().skip(1).any(|line| {
        if let Some((k, v)) = line.split_once(':') {
            k.trim().eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
        } else {
            false
        }
    });
    let raw_body = &raw[body_start..];
    let body = if is_chunked {
        decode_chunked(raw_body)?
    } else {
        raw_body.to_vec()
    };
    Ok((status, body))
}

/// Sends a single HTTP/1.0 `POST /v1beta/decisions` request over the key-proxy
/// Unix socket and parses the resulting [`ItemScore`].
pub fn score_item(socket_path: &Path, item: &ScoreCandidate) -> Result<ItemScore, String> {
    let payload = serde_json::to_vec(&build_request_body(item))
        .map_err(|e| format!("serialize decisions payload: {e}"))?;

    let mut stream = UnixStream::connect(socket_path)
        .map_err(|e| format!("connect {}: {e}", socket_path.display()))?;
    stream
        .set_read_timeout(Some(TIMEOUT))
        .map_err(|e| format!("set read timeout: {e}"))?;
    stream
        .set_write_timeout(Some(TIMEOUT))
        .map_err(|e| format!("set write timeout: {e}"))?;

    let head = format!(
        "POST /v1beta/decisions HTTP/1.0\r\n\
         Host: generativelanguage.googleapis.com\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n",
        payload.len()
    );
    stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(&payload))
        .and_then(|()| stream.flush())
        .map_err(|e| format!("write decisions request: {e}"))?;

    let mut raw = Vec::new();
    stream
        .take(MAX_RESPONSE_BYTES)
        .read_to_end(&mut raw)
        .map_err(|e| format!("read decisions response: {e}"))?;

    let (status, body) = parse_http_response(&raw)?;
    if status != 200 {
        let preview = String::from_utf8_lossy(&body);
        let snippet = truncate_str(preview.trim(), 240);
        return Err(format!("decisions HTTP {status}: {snippet}"));
    }
    parse_response_body(&body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    fn sample_candidate() -> ScoreCandidate {
        ScoreCandidate {
            id: 42,
            source_title: "SemiAnalysis".to_owned(),
            category: "AI & Chips".to_owned(),
            title: "TSMC 2nm Yield Ramp Beats Expectations".to_owned(),
            summary: "New fab telemetry indicates strong GAA yield ahead of Q4 volume.".to_owned(),
        }
    }

    #[test]
    fn request_serialization_matches_gemini_decision_2_schema() {
        let body = build_request_body(&sample_candidate());
        assert_eq!(body["model"], "gemini-decision-2");
        let input = body["input"].as_str().expect("input string");
        assert!(input.contains("SemiAnalysis"));
        assert!(input.contains("TSMC 2nm Yield Ramp"));

        // score.criteria MUST be an ordered JSON array of strings (0..3)
        let signal = &body["questions"]["signal"];
        assert_eq!(signal["type"], "score");
        let criteria = signal["criteria"]
            .as_array()
            .expect("score.criteria must be a JSON array");
        assert_eq!(criteria.len(), 4);
        assert!(criteria[0].as_str().unwrap().starts_with("0:"));
        assert!(criteria[3].as_str().unwrap().starts_with("3:"));

        // noul.criteria is { true_description, false_description }
        let brief = &body["questions"]["briefing_worthy"];
        assert_eq!(brief["type"], "noul");
        assert!(brief["criteria"]["true_description"].is_string());
        assert!(brief["criteria"]["false_description"].is_string());

        // choice.criteria is a JSON object mapping topic keys to descriptions
        let topic = &body["questions"]["topic"];
        assert_eq!(topic["type"], "choice");
        let topic_map = topic["criteria"]
            .as_object()
            .expect("choice.criteria must be a JSON object");
        for key in [
            "ai_tech",
            "markets_econ",
            "policy_world",
            "science_eng",
            "culture_other",
        ] {
            assert!(topic_map.contains_key(key), "missing topic key {key}");
        }
    }

    #[test]
    fn response_parsing_extracts_score_noul_and_choice() {
        let raw = br#"{
            "answers": {
                "signal": {
                    "type": "score",
                    "score": 2.41,
                    "confidence": 0.78,
                    "probabilities": {"0": 0.01, "1": 0.08, "2": 0.40, "3": 0.51}
                },
                "briefing_worthy": {
                    "type": "noul",
                    "noul": 0.89,
                    "confidence": 0.89
                },
                "topic": {
                    "type": "choice",
                    "choice": "ai_tech",
                    "confidence": 0.96
                }
            },
            "usage": {"total_input_tokens": 398, "total_output_tokens": 0}
        }"#;
        let score = parse_response_body(raw).expect("parse score");
        assert!((score.signal - 2.41).abs() < 1e-9);
        assert!((score.briefing_worthy - 0.89).abs() < 1e-9);
        assert_eq!(score.topic, "ai_tech");
    }

    #[test]
    fn response_parsing_rejects_errors_and_missing_fields() {
        assert!(parse_response_body(br#"{"error":{"message":"bad key"}}"#).is_err());
        assert!(parse_response_body(br#"{"answers":{"signal":{"score":1.0}}}"#).is_err());
    }

    #[test]
    fn unix_socket_round_trip_and_non_200_handling() {
        let sock_path =
            std::env::temp_dir().join(format!("news-decisions-test-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path).expect("bind test unix socket");

        let server = std::thread::spawn(move || {
            // Request 1: return 200 with valid decisions JSON, then close EOF
            {
                let (mut conn, _) = listener.accept().expect("accept 1");
                let mut req_buf = vec![0u8; 4096];
                let n = conn.read(&mut req_buf).expect("read req 1");
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                assert!(req_str.starts_with("POST /v1beta/decisions HTTP/1.0\r\n"));
                assert!(req_str.contains("Host: generativelanguage.googleapis.com\r\n"));
                let body = r#"{"answers":{"signal":{"score":2.75},"briefing_worthy":{"noul":0.92},"topic":{"choice":"ai_tech"}}}"#;
                let resp = format!(
                    "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                conn.write_all(resp.as_bytes()).expect("write resp 1");
            }

            // Request 2: return 403 error, then close EOF
            {
                let (mut conn2, _) = listener.accept().expect("accept 2");
                let mut req_buf = vec![0u8; 4096];
                let _ = conn2.read(&mut req_buf);
                let resp2 = "HTTP/1.0 403 Forbidden\r\nContent-Type: application/json\r\n\r\n{\"code\":\"not_allowed\"}";
                conn2.write_all(resp2.as_bytes()).expect("write resp 2");
            }
        });

        let ok = score_item(&sock_path, &sample_candidate()).expect("round-trip ok");
        assert_eq!(ok.topic, "ai_tech");
        assert!((ok.signal - 2.75).abs() < 1e-9);
        assert!((ok.briefing_worthy - 0.92).abs() < 1e-9);

        let err = score_item(&sock_path, &sample_candidate()).expect_err("expected 403 error");
        assert!(err.contains("403"), "err was: {err}");

        server.join().expect("server thread");
        let _ = std::fs::remove_file(&sock_path);
    }
}
