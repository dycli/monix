//! Feed polling, RSS/Atom/JSON Feed parsing, site auto-discovery, readability
//! full-article extraction, HTML sanitization, OPML import, and inbound email
//! newsletter cleaning.

use std::collections::HashSet;
use std::time::Duration;

use ammonia::Builder as AmmoniaBuilder;
use chrono::Utc;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use ureq::Agent;

use crate::store::{NewItem, NewSource, Source, hash_guid};

const USER_AGENT: &str = "news.su.is/1.0 (+https://news.su.is; personal feed reader)";
const MAX_BODY_BYTES: u64 = 12 * 1024 * 1024;

pub fn http_agent() -> Agent {
    Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(USER_AGENT)
        .http_status_as_error(false)
        .build()
        .into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredFeed {
    pub title: String,
    pub feed_url: String,
    pub site_url: String,
    pub description: String,
    pub suggested_kind: String,
    pub item_count: usize,
}

#[derive(Debug, Clone)]
pub struct ExtractedArticle {
    pub title: String,
    pub author: String,
    pub content_html: String,
    pub content_text: String,
    pub summary: String,
    pub image_url: String,
    pub reading_mins: i64,
}

#[derive(Debug)]
pub struct PollOutcome {
    pub items: Vec<NewItem>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub not_modified: bool,
}

pub fn poll_source(agent: &Agent, source: &Source) -> Result<PollOutcome, String> {
    let mut req = agent.get(&source.url).header(
        "Accept",
        "application/rss+xml, application/atom+xml, application/feed+json, application/xml, text/xml;q=0.9, */*;q=0.5",
    );
    if let Some(ref etag) = source.etag
        && !etag.is_empty()
    {
        req = req.header("If-None-Match", etag);
    }
    if let Some(ref lm) = source.last_modified
        && !lm.is_empty()
    {
        req = req.header("If-Modified-Since", lm);
    }

    let mut resp = req.call().map_err(|e| format!("http: {e}"))?;
    let status = resp.status().as_u16();
    if status == 304 {
        return Ok(PollOutcome {
            items: Vec::new(),
            etag: source.etag.clone(),
            last_modified: source.last_modified.clone(),
            not_modified: true,
        });
    }
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }

    let etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let last_modified = resp
        .headers()
        .get("last-modified")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_vec()
        .map_err(|e| format!("read: {e}"))?;

    let feed = feed_rs::parser::parse(&bytes[..]).map_err(|e| format!("parse feed: {e}"))?;
    let mut items = Vec::with_capacity(feed.entries.len());

    for entry in feed.entries {
        let title = entry
            .title
            .as_ref()
            .map(|t| clean_whitespace(&strip_tags(&t.content)))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "(Untitled)".to_owned());

        let url = entry
            .links
            .iter()
            .find(|l| l.rel.as_deref() == Some("alternate") || l.rel.is_none())
            .or_else(|| entry.links.first())
            .map(|l| l.href.clone())
            .unwrap_or_default();

        let guid = if !entry.id.trim().is_empty() {
            entry.id.trim().to_owned()
        } else if !url.is_empty() {
            url.clone()
        } else {
            hash_guid(&[&source.url, &title])
        };

        let author = entry
            .authors
            .iter()
            .map(|a| a.name.trim())
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join(", ");

        let raw_html = entry
            .content
            .as_ref()
            .and_then(|c| c.body.as_deref())
            .or_else(|| entry.summary.as_ref().map(|s| s.content.as_str()))
            .unwrap_or("");

        let raw_summary = entry
            .summary
            .as_ref()
            .map(|s| s.content.as_str())
            .unwrap_or(raw_html);

        let content_html = sanitize_html(
            raw_html,
            if url.is_empty() {
                &source.site_url
            } else {
                &url
            },
        );
        let content_text = html_to_plain_text(&content_html);
        let summary_plain = html_to_plain_text(raw_summary);
        let summary = truncate_chars(
            if summary_plain.is_empty() {
                &content_text
            } else {
                &summary_plain
            },
            280,
        );

        let mut image_url = String::new();
        let mut media_url = String::new();
        for media in &entry.media {
            if image_url.is_empty()
                && let Some(th) = media.thumbnails.first()
            {
                image_url = th.image.uri.clone();
            }
            for content in &media.content {
                if let Some(ref u) = content.url {
                    let mime = content
                        .content_type
                        .as_ref()
                        .map(|m| m.to_string())
                        .unwrap_or_default();
                    if image_url.is_empty() && mime.starts_with("image/") {
                        image_url = u.to_string();
                    } else if media_url.is_empty()
                        && (mime.starts_with("audio/") || mime.starts_with("video/"))
                    {
                        media_url = u.to_string();
                    }
                }
            }
        }
        if media_url.is_empty() {
            for link in &entry.links {
                if link.rel.as_deref() == Some("enclosure")
                    && let Some(ref mt) = link.media_type
                    && (mt.starts_with("audio/") || mt.starts_with("video/"))
                {
                    media_url = link.href.clone();
                    break;
                }
            }
        }
        if image_url.is_empty() {
            image_url = extract_first_image(&content_html);
        }

        let published_at = entry
            .published
            .or(entry.updated)
            .unwrap_or_else(Utc::now)
            .to_rfc3339();

        let reading_mins = estimate_reading_mins(&content_text);

        items.push(NewItem {
            source_id: source.id,
            guid,
            url,
            title,
            author,
            summary,
            content_html,
            content_text,
            image_url,
            media_url,
            published_at,
            reading_mins,
            item_kind: source.kind.clone(),
        });
    }

    Ok(PollOutcome {
        items,
        etag,
        last_modified,
        not_modified: false,
    })
}

/// Auto-discover an RSS/Atom/JSON feed from any pasted website URL, Substack,
/// YouTube channel, Reddit sub, or direct feed URL.
pub fn discover_feed(agent: &Agent, raw_url: &str) -> Result<DiscoveredFeed, String> {
    let input = normalize_url(raw_url)?;

    // Try direct parse first
    if let Ok(found) = try_parse_feed_url(agent, &input, &input) {
        return Ok(found);
    }

    // Fetch HTML and look for <link rel="alternate" type="application/rss+xml|atom+xml|feed+json">
    let mut resp = agent
        .get(&input)
        .header("Accept", "text/html,application/xhtml+xml,*/*;q=0.8")
        .call()
        .map_err(|e| format!("fetch failed: {e}"))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("site returned HTTP {status}"));
    }
    let body = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_string()
        .map_err(|e| format!("read html: {e}"))?;

    let mut candidates = extract_alternate_feeds(&body, &input);
    // Common fallback paths for Substack, WordPress, Ghost, Hugo, Reddit
    let base = input.trim_end_matches('/');
    for suffix in [
        "/feed",
        "/rss",
        "/rss.xml",
        "/atom.xml",
        "/feed.xml",
        "/index.xml",
        "/.rss",
    ] {
        candidates.push(format!("{base}{suffix}"));
    }

    let mut seen = HashSet::new();
    for cand in candidates {
        if !seen.insert(cand.clone()) {
            continue;
        }
        if let Ok(found) = try_parse_feed_url(agent, &cand, &input) {
            return Ok(found);
        }
    }

    Err(
        "No RSS, Atom, or JSON feed found at that URL (try Save URL for a single article)"
            .to_owned(),
    )
}

fn try_parse_feed_url(
    agent: &Agent,
    feed_url: &str,
    site_fallback: &str,
) -> Result<DiscoveredFeed, String> {
    let mut resp = agent.get(feed_url).call().map_err(|e| e.to_string())?;
    if !(200..300).contains(&resp.status().as_u16()) {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    let feed = feed_rs::parser::parse(&bytes[..]).map_err(|e| e.to_string())?;
    let title = feed
        .title
        .as_ref()
        .map(|t| clean_whitespace(&t.content))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| host_of(feed_url));
    let site_url = feed
        .links
        .first()
        .map(|l| l.href.clone())
        .unwrap_or_else(|| site_fallback.to_owned());
    let description = feed
        .description
        .as_ref()
        .map(|d| truncate_chars(&clean_whitespace(&strip_tags(&d.content)), 240))
        .unwrap_or_default();
    let lower = feed_url.to_lowercase();
    let suggested_kind = if lower.contains("substack.com")
        || lower.contains("beehiiv")
        || lower.contains("ghost")
        || lower.contains("stratechery")
        || lower.contains("semianalysis")
    {
        "newsletter"
    } else if lower.contains("bbc.")
        || lower.contains("npr.")
        || lower.contains("reuters")
        || lower.contains("hnrss")
    {
        "wire"
    } else {
        "feed"
    };

    Ok(DiscoveredFeed {
        title,
        feed_url: feed_url.to_owned(),
        site_url,
        description,
        suggested_kind: suggested_kind.to_owned(),
        item_count: feed.entries.len(),
    })
}

fn extract_alternate_feeds(html: &str, base_url: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    let Ok(sel) = Selector::parse("link[rel~='alternate'][href]") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for el in doc.select(&sel) {
        let typ = el.value().attr("type").unwrap_or("").to_lowercase();
        if (typ.contains("rss")
            || typ.contains("atom")
            || typ.contains("feed+json")
            || typ.contains("xml"))
            && let Some(href) = el.value().attr("href")
            && let Some(resolved) = resolve_url(base_url, href)
        {
            out.push(resolved);
        }
    }
    out
}

/// Fetch any web page and extract clean readable article HTML + text + hero image.
pub fn fetch_and_extract_article(agent: &Agent, raw_url: &str) -> Result<ExtractedArticle, String> {
    let url = normalize_url(raw_url)?;
    let mut resp = agent
        .get(&url)
        .header("Accept", "text/html,application/xhtml+xml,*/*;q=0.8")
        .call()
        .map_err(|e| format!("fetch failed: {e}"))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("page returned HTTP {status}"));
    }
    let html = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_string()
        .map_err(|e| format!("read html: {e}"))?;
    Ok(extract_readable_html(&html, &url))
}

pub fn extract_readable_html(raw_html: &str, base_url: &str) -> ExtractedArticle {
    let doc = Html::parse_document(raw_html);

    let title = meta_content(&doc, "meta[property='og:title']")
        .or_else(|| meta_content(&doc, "meta[name='twitter:title']"))
        .or_else(|| first_text(&doc, "h1"))
        .or_else(|| first_text(&doc, "title"))
        .map(|s| clean_whitespace(&s))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| host_of(base_url));

    let author = meta_content(&doc, "meta[name='author']")
        .or_else(|| meta_content(&doc, "meta[property='article:author']"))
        .map(|s| clean_whitespace(&s))
        .unwrap_or_default();

    let image_url = meta_content(&doc, "meta[property='og:image']")
        .or_else(|| meta_content(&doc, "meta[name='twitter:image']"))
        .and_then(|u| resolve_url(base_url, &u))
        .unwrap_or_default();

    // Candidate extraction: prefer semantic <article>, <main>, then richest text container
    let candidates = [
        "article",
        "main",
        "[role='main']",
        ".post-content",
        ".entry-content",
        ".article-body",
        ".available-content",
        ".body.markup",
        "body",
    ];
    let mut best_html = String::new();
    let mut best_score = 0usize;

    for css in candidates {
        if let Ok(sel) = Selector::parse(css) {
            for el in doc.select(&sel) {
                let inner = el.inner_html();
                let plain = html_to_plain_text(&inner);
                let p_count = inner.matches("<p").count();
                let score = plain.len() + p_count * 120;
                if score > best_score {
                    best_score = score;
                    best_html = inner;
                }
            }
            if best_score > 600 && css != "body" {
                break;
            }
        }
    }
    if best_html.is_empty() {
        best_html = raw_html.to_owned();
    }

    let content_html = sanitize_html(&best_html, base_url);
    let content_text = html_to_plain_text(&content_html);
    let summary = truncate_chars(&content_text, 280);
    let reading_mins = estimate_reading_mins(&content_text);

    ExtractedArticle {
        title,
        author,
        content_html,
        content_text,
        summary,
        image_url,
        reading_mins,
    }
}

/// Sanitize untrusted feed/email HTML while preserving clean typography, links,
/// images, code blocks, tables, and audio/video embeds, and stripping tracking pixels.
pub fn sanitize_html(raw: &str, base_url: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }

    // Strip tiny 1x1 tracking pixels and common open-tracking beacons before ammonia
    let cleaned = strip_tracking_pixels(raw);

    let mut builder = AmmoniaBuilder::default();
    builder
        .add_tags([
            "figure",
            "figcaption",
            "picture",
            "source",
            "audio",
            "video",
            "details",
            "summary",
            "mark",
            "time",
        ])
        .add_tag_attributes("img", ["src", "alt", "title", "width", "height"])
        .add_tag_attributes("a", ["href", "title"])
        .add_tag_attributes("audio", ["src", "controls", "preload"])
        .add_tag_attributes("video", ["src", "controls", "poster", "preload"])
        .add_tag_attributes("source", ["src", "type"])
        .link_rel(Some("noopener noreferrer"))
        .url_relative(ammonia::UrlRelative::Deny);

    // If base_url is valid http(s), rewrite relative URLs against it cleanly
    if let Ok(parsed) = ammonia::Url::parse(base_url)
        && (parsed.scheme() == "http" || parsed.scheme() == "https")
    {
        builder.url_relative(ammonia::UrlRelative::RewriteWithBase(parsed));
    }

    builder.clean(&cleaned).to_string()
}

fn strip_tracking_pixels(raw: &str) -> String {
    // Remove script/style/noscript blocks plus obvious 1x1 tracking images
    let doc = Html::parse_fragment(raw);
    let Ok(img_sel) = Selector::parse("img") else {
        return raw.to_owned();
    };
    let mut bad_srcs: Vec<String> = Vec::new();
    for el in doc.select(&img_sel) {
        let w = el.value().attr("width").unwrap_or("").trim();
        let h = el.value().attr("height").unwrap_or("").trim();
        let src = el.value().attr("src").unwrap_or("");
        let lower = src.to_lowercase();
        let is_pixel_dim = matches!(w, "0" | "1" | "1px") || matches!(h, "0" | "1" | "1px");
        let is_tracker = lower.contains("/open?")
            || lower.contains("open.substack.com")
            || lower.contains("list-manage.com/track/open")
            || lower.contains("mailgun")
            || lower.contains("sendgrid.net/wf/open")
            || lower.contains("pixel.gif")
            || lower.contains("spacer.gif");
        if (is_pixel_dim || is_tracker) && !src.is_empty() {
            bad_srcs.push(src.to_owned());
        }
    }
    let mut out = raw.to_owned();
    for src in bad_srcs {
        out = out.replace(&src, "");
    }
    out
}

pub fn html_to_plain_text(html: &str) -> String {
    let doc = Html::parse_fragment(html);
    let mut buf = String::new();
    for text in doc.root_element().text() {
        let t = text.trim();
        if !t.is_empty() {
            if !buf.is_empty() {
                buf.push(' ');
            }
            buf.push_str(t);
        }
    }
    clean_whitespace(&buf)
}

pub fn strip_tags(s: &str) -> String {
    html_to_plain_text(s)
}

pub fn clean_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

pub fn estimate_reading_mins(plain: &str) -> i64 {
    let words = plain.split_whitespace().count();
    ((words as f64 / 225.0).ceil() as i64).max(1)
}

pub fn is_opt_in_confirmation(subject: &str, text: &str) -> bool {
    let s = subject.to_lowercase();
    let t: String = text.chars().take(1200).collect::<String>().to_lowercase();
    let subj_hit = s.contains("confirm your subscription")
        || s.contains("verify your email")
        || s.contains("confirm subscription")
        || s.contains("confirm your email")
        || s.contains("please confirm");
    let body_hit = t.contains("confirm your subscription")
        || t.contains("click here to confirm")
        || t.contains("yes, subscribe me");
    subj_hit || body_hit
}

pub fn parse_opml_sources(xml: &str) -> Vec<NewSource> {
    let doc = Html::parse_document(xml);
    let Ok(sel) = Selector::parse("outline[xmlurl], outline[xmlUrl]") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for el in doc.select(&sel) {
        let url = el
            .value()
            .attr("xmlurl")
            .or_else(|| el.value().attr("xmlUrl"))
            .unwrap_or("")
            .trim()
            .to_owned();
        if url.is_empty() || !seen.insert(url.clone()) {
            continue;
        }
        let title = el
            .value()
            .attr("title")
            .or_else(|| el.value().attr("text"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&url)
            .to_owned();
        let site_url = el
            .value()
            .attr("htmlurl")
            .or_else(|| el.value().attr("htmlUrl"))
            .unwrap_or("")
            .trim()
            .to_owned();
        let description = el
            .value()
            .attr("description")
            .unwrap_or("")
            .trim()
            .to_owned();
        // Check parent outline for category name
        let category = el
            .parent()
            .and_then(|p| p.value().as_element())
            .filter(|e| e.name().eq_ignore_ascii_case("outline"))
            .and_then(|e| e.attr("text").or_else(|| e.attr("title")))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Imported")
            .to_owned();
        let lower = url.to_lowercase();
        let kind = if lower.contains("substack.com")
            || lower.contains("stratechery")
            || lower.contains("semianalysis")
        {
            "newsletter"
        } else {
            "feed"
        };
        out.push(NewSource {
            title,
            url,
            site_url,
            description,
            kind: kind.to_owned(),
            category,
            poll_minutes: 30,
            auto_expire_days: 0,
            priority: 1,
        });
    }
    out
}

fn extract_first_image(html: &str) -> String {
    let doc = Html::parse_fragment(html);
    let Ok(sel) = Selector::parse("img[src]") else {
        return String::new();
    };
    for el in doc.select(&sel) {
        if let Some(src) = el.value().attr("src")
            && (src.starts_with("http://") || src.starts_with("https://"))
        {
            return src.to_owned();
        }
    }
    String::new()
}

fn meta_content(doc: &Html, css: &str) -> Option<String> {
    let sel = Selector::parse(css).ok()?;
    doc.select(&sel)
        .next()
        .and_then(|e| e.value().attr("content"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn first_text(doc: &Html, css: &str) -> Option<String> {
    let sel = Selector::parse(css).ok()?;
    let txt: String = doc.select(&sel).next()?.text().collect();
    let clean = clean_whitespace(&txt);
    if clean.is_empty() { None } else { Some(clean) }
}

fn normalize_url(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("URL is empty".to_owned());
    }
    let with_scheme = if s.starts_with("http://") || s.starts_with("https://") {
        s.to_owned()
    } else {
        format!("https://{s}")
    };
    let parsed = ammonia::Url::parse(&with_scheme).map_err(|e| format!("invalid URL: {e}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("only http and https URLs are supported".to_owned());
    }
    Ok(parsed.to_string())
}

fn resolve_url(base: &str, href: &str) -> Option<String> {
    let base_u = ammonia::Url::parse(base).ok()?;
    base_u.join(href.trim()).ok().map(|u| u.to_string())
}

fn host_of(url: &str) -> String {
    ammonia::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| url.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_scripts_and_trackers() {
        let dirty = r#"<p>Hello <script>alert(1)</script><a href="/post">link</a><img width="1" height="1" src="https://open.substack.com/open?x=1"></p>"#;
        let clean = sanitize_html(dirty, "https://example.com");
        assert!(!clean.contains("script"));
        assert!(!clean.contains("open.substack.com"));
        assert!(clean.contains("https://example.com/post"));
    }

    #[test]
    fn opml_import_extracts_categories() {
        let opml = r#"<opml version="2.0"><body><outline text="Tech"><outline title="Blog" xmlUrl="https://example.com/feed" htmlUrl="https://example.com"/></outline></body></opml>"#;
        let list = parse_opml_sources(opml);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].category, "Tech");
        assert_eq!(list[0].url, "https://example.com/feed");
    }
}
