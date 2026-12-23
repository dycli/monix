use serde::Deserialize;

pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Render basic Markdown (`**bold**`, `` `code` ``, `[label](https://...)`, newlines)
/// into Matrix-safe HTML. Returns `None` for plain single-line text.
pub fn markdown_to_html(text: &str) -> Option<String> {
    let has_markup =
        text.contains("**") || text.contains('`') || text.contains("](") || text.contains('\n');
    if !has_markup {
        return None;
    }

    let mut out = String::with_capacity(text.len() + 32);
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Fenced code block ```...```
        if text[i..].starts_with("```") {
            let after_ticks = i + 3;
            let body_start = text[after_ticks..]
                .find('\n')
                .map(|n| after_ticks + n + 1)
                .unwrap_or(after_ticks);
            if let Some(end_rel) = text[body_start..].find("```") {
                let code = &text[body_start..body_start + end_rel];
                out.push_str("<pre><code>");
                out.push_str(&escape_html(code));
                out.push_str("</code></pre>");
                i = body_start + end_rel + 3;
                if text[i..].starts_with('\n') {
                    i += 1;
                }
                continue;
            }
        }

        // Inline code `...`
        if bytes[i] == b'`'
            && let Some(end_rel) = text[i + 1..].find('`')
        {
            let inner = &text[i + 1..i + 1 + end_rel];
            if !inner.contains('\n') && !inner.is_empty() {
                out.push_str("<code>");
                out.push_str(&escape_html(inner));
                out.push_str("</code>");
                i += end_rel + 2;
                continue;
            }
        }

        // Bold **...**
        if text[i..].starts_with("**")
            && let Some(end_rel) = text[i + 2..].find("**")
        {
            let inner = &text[i + 2..i + 2 + end_rel];
            if !inner.is_empty() && !inner.contains('\n') {
                out.push_str("<strong>");
                out.push_str(&escape_html(inner));
                out.push_str("</strong>");
                i += end_rel + 4;
                continue;
            }
        }

        // Link [label](https://...)
        if bytes[i] == b'['
            && let Some(mid_rel) = text[i + 1..].find("](")
        {
            let label = &text[i + 1..i + 1 + mid_rel];
            let url_start = i + 1 + mid_rel + 2;
            if let Some(end_rel) = text[url_start..].find(')') {
                let url = &text[url_start..url_start + end_rel];
                if (url.starts_with("https://") || url.starts_with("http://"))
                    && !url.contains(char::is_whitespace)
                    && !label.contains('\n')
                {
                    out.push_str("<a href=\"");
                    out.push_str(&escape_html(url));
                    out.push_str("\">");
                    out.push_str(&escape_html(label));
                    out.push_str("</a>");
                    i = url_start + end_rel + 1;
                    continue;
                }
            }
        }

        let ch = text[i..].chars().next().unwrap();
        match ch {
            '\n' => out.push_str("<br/>"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
        i += ch.len_utf8();
    }

    Some(out)
}

pub fn format_alert(
    title: &str,
    body: &str,
    level: &str,
    source: Option<&str>,
    url: Option<&str>,
) -> (String, String) {
    let lvl = level.trim().to_ascii_lowercase();
    let (prefix, color) = match lvl.as_str() {
        "ok" => ("[OK]", Some("#2e7d32")),
        "warn" | "warning" => ("[WARN]", Some("#b26a00")),
        "error" => ("[ERROR]", Some("#c62828")),
        "urgent" => ("[URGENT]", Some("#c62828")),
        _ => ("", None),
    };

    let src = source.map(str::trim).filter(|s| !s.is_empty());
    let link = url.map(str::trim).filter(|s| !s.is_empty());
    let trimmed_body = body.trim();

    let mut plain_lines = Vec::new();
    let mut head = String::new();
    if !prefix.is_empty() {
        head.push_str(prefix);
        head.push(' ');
    }
    head.push_str(title.trim());
    if let Some(s) = src {
        head.push_str(" (");
        head.push_str(s);
        head.push(')');
    }
    plain_lines.push(head);
    if !trimmed_body.is_empty() {
        plain_lines.push(trimmed_body.to_owned());
    }
    if let Some(u) = link {
        plain_lines.push(u.to_owned());
    }

    let mut html_parts = Vec::new();
    let mut head_html = String::new();
    if !prefix.is_empty() {
        if let Some(c) = color {
            head_html.push_str(&format!(
                "<font color=\"{c}\"><strong>{}</strong></font> ",
                escape_html(prefix)
            ));
        } else {
            head_html.push_str(&format!("<strong>{}</strong> ", escape_html(prefix)));
        }
    }
    head_html.push_str(&format!("<strong>{}</strong>", escape_html(title.trim())));
    if let Some(s) = src {
        head_html.push_str(&format!(" <em>({})</em>", escape_html(s)));
    }
    html_parts.push(head_html);

    if !trimmed_body.is_empty() {
        html_parts
            .push(markdown_to_html(trimmed_body).unwrap_or_else(|| escape_html(trimmed_body)));
    }
    if let Some(u) = link {
        let esc = escape_html(u);
        html_parts.push(format!("<a href=\"{esc}\">{esc}</a>"));
    }

    (plain_lines.join("\n"), html_parts.join("<br/>"))
}

#[derive(Debug, Deserialize)]
pub struct EndgrainEvent {
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub staff: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub day: Option<String>,
    #[serde(default)]
    pub start: Option<String>,
    #[serde(default)]
    pub end: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

pub fn format_endgrain_event(ev: &EndgrainEvent) -> (String, String) {
    let kind = ev
        .kind
        .as_deref()
        .unwrap_or("request")
        .trim()
        .to_ascii_lowercase();
    let staff = ev
        .staff
        .as_deref()
        .or(ev.name.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Staff");
    let date = ev
        .date
        .as_deref()
        .or(ev.day.as_deref())
        .map(str::trim)
        .unwrap_or("");
    let start = ev.start.as_deref().map(str::trim).unwrap_or("");
    let end = ev.end.as_deref().map(str::trim).unwrap_or("");
    let note = ev
        .note
        .as_deref()
        .or(ev.reason.as_deref())
        .map(str::trim)
        .unwrap_or("");
    let status = ev.status.as_deref().map(str::trim).unwrap_or("");
    let url = ev
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("https://endgrain.su.is");

    let title = match kind.as_str() {
        "off" => format!("Time-off request — {staff}"),
        "cover" => format!("Shift cover offer — {staff}"),
        "withdraw" => format!("Request withdrawn — {staff}"),
        "decision" => {
            let st = if status.is_empty() { "updated" } else { status };
            format!("Request {st} — {staff}")
        }
        other => format!("Endgrain {other} — {staff}"),
    };

    let mut details = Vec::new();
    if !date.is_empty() {
        if !start.is_empty() && !end.is_empty() {
            details.push(format!("When: {date} ({start}–{end})"));
        } else if !start.is_empty() {
            details.push(format!("When: {date} (from {start})"));
        } else {
            details.push(format!("When: {date}"));
        }
    }
    if !status.is_empty() && kind != "decision" {
        details.push(format!("Status: {status}"));
    }
    if !note.is_empty() {
        details.push(format!("Note: {note}"));
    }

    let level = if matches!(kind.as_str(), "off" | "cover") {
        "warn"
    } else if status.eq_ignore_ascii_case("approved") {
        "ok"
    } else {
        "info"
    };

    format_alert(
        &title,
        &details.join("\n"),
        level,
        Some("endgrain"),
        Some(url),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_skips_html() {
        assert_eq!(markdown_to_html("hello world"), None);
    }

    #[test]
    fn markdown_escapes_xss_and_renders() {
        let html = markdown_to_html("Check **<script>** & `code` [su](https://su.is)\nnext")
            .expect("html");
        assert!(!html.contains("<script>"));
        assert!(html.contains("<strong>&lt;script&gt;</strong>"));
        assert!(html.contains("<code>code</code>"));
        assert!(html.contains("<a href=\"https://su.is\">su</a>"));
        assert!(html.contains("<br/>next"));
    }

    #[test]
    fn endgrain_off_request_formats_cleanly() {
        let ev: EndgrainEvent = serde_json::from_value(serde_json::json!({
            "kind": "off",
            "staff": "Alex",
            "date": "2026-12-28",
            "start": "07:00",
            "end": "13:00",
            "note": "dentist"
        }))
        .unwrap();
        let (plain, html) = format_endgrain_event(&ev);
        assert!(plain.contains("[WARN] Time-off request — Alex (endgrain)"));
        assert!(plain.contains("When: 2026-12-28 (07:00–13:00)"));
        assert!(plain.contains("Note: dentist"));
        assert!(plain.contains("https://endgrain.su.is"));
        assert!(html.contains("<strong>Time-off request — Alex</strong>"));
    }
}
