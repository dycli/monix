//! Live Situation Monitor telemetry fetchers (cached in SQLite so the desk
//! renders instantaneously with zero browser rate-limit or CORS issues):
//! - Markets & Macro strip (Yahoo Finance public chart API: SPY, QQQ, Gold, Oil, 10Y, VIX, BTC, ETH)
//! - New Hampshire Active Weather Alerts (NOAA/NWS public API)
//! - Global Significant Seismic Activity (USGS M4.5+ last 24h GeoJSON)
//! - Hacker News Live Top Stories velocity (Firebase public API)

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::Agent;

use crate::store::Store;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Quote {
    pub symbol: String,
    pub label: String,
    pub price: f64,
    pub change_pct: f64,
    pub prefix: String,
    pub suffix: String,
    pub spark: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Quake {
    pub id: String,
    pub mag: f64,
    pub place: String,
    pub time_ms: i64,
    pub url: String,
    pub depth_km: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeatherAlert {
    pub event: String,
    pub severity: String,
    pub headline: String,
    pub area: String,
    pub expires: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HnStory {
    pub id: i64,
    pub title: String,
    pub url: String,
    pub hn_url: String,
    pub score: i64,
    pub comments: i64,
}

pub fn refresh_all_telemetry(agent: &Agent, store: &Store) {
    if let Ok(quotes) = fetch_markets(agent)
        && !quotes.is_empty()
    {
        let _ = store.set_telemetry("markets", &json!(quotes));
    }
    if let Ok(quakes) = fetch_usgs_quakes(agent) {
        let _ = store.set_telemetry("quakes", &json!(quakes));
    }
    if let Ok(alerts) = fetch_nh_weather_alerts(agent) {
        let _ = store.set_telemetry("nh_alerts", &json!(alerts));
    }
    if let Ok(hn) = fetch_hn_top(agent)
        && !hn.is_empty()
    {
        let _ = store.set_telemetry("hn_top", &json!(hn));
    }
}

fn fetch_markets(agent: &Agent) -> Result<Vec<Quote>, String> {
    const TICKERS: &[(&str, &str, &str, &str)] = &[
        ("^GSPC", "S&P 500", "", ""),
        ("^IXIC", "Nasdaq", "", ""),
        ("BTC-USD", "BTC", "$", ""),
        ("GC=F", "Gold", "$", ""),
        ("CL=F", "WTI Oil", "$", ""),
        ("^TNX", "US 10Y", "", "%"),
        ("^VIX", "VIX", "", ""),
    ];

    let mut out = Vec::new();
    for &(sym, label, prefix, suffix) in TICKERS {
        let encoded = sym.replace('^', "%5E").replace('=', "%3D");
        let url = format!(
            "https://query1.finance.yahoo.com/v8/finance/chart/{encoded}?range=5d&interval=1h"
        );
        let Ok(mut resp) = agent.get(&url).header("Accept", "application/json").call() else {
            continue;
        };
        if resp.status().as_u16() != 200 {
            continue;
        }
        let Ok(v): Result<Value, _> = resp.body_mut().read_json() else {
            continue;
        };
        let Some(res) = v["chart"]["result"].get(0) else {
            continue;
        };
        let meta = &res["meta"];
        let price = meta["regularMarketPrice"].as_f64().unwrap_or(0.0);
        let prev = meta["chartPreviousClose"]
            .as_f64()
            .or_else(|| meta["previousClose"].as_f64())
            .unwrap_or(price);
        if price <= 0.0 {
            continue;
        }
        let change_pct = if prev > 0.0 {
            ((price - prev) / prev) * 100.0
        } else {
            0.0
        };
        let closes: Vec<f64> = res["indicators"]["quote"]
            .get(0)
            .and_then(|q| q["close"].as_array())
            .map(|arr| {
                let vals: Vec<f64> = arr.iter().filter_map(|x| x.as_f64()).collect();
                downsample(&vals, 24)
            })
            .unwrap_or_default();

        out.push(Quote {
            symbol: sym.to_owned(),
            label: label.to_owned(),
            price,
            change_pct,
            prefix: prefix.to_owned(),
            suffix: suffix.to_owned(),
            spark: closes,
        });
    }
    Ok(out)
}

fn fetch_usgs_quakes(agent: &Agent) -> Result<Vec<Quake>, String> {
    let url = "https://earthquake.usgs.gov/earthquakes/feed/v1.0/summary/4.5_day.geojson";
    let mut resp = agent.get(url).call().map_err(|e| e.to_string())?;
    if resp.status().as_u16() != 200 {
        return Err(format!("USGS HTTP {}", resp.status().as_u16()));
    }
    let v: Value = resp.body_mut().read_json().map_err(|e| e.to_string())?;
    let mut quakes = Vec::new();
    if let Some(feats) = v["features"].as_array() {
        for f in feats {
            let p = &f["properties"];
            let mag = p["mag"].as_f64().unwrap_or(0.0);
            if mag < 4.8 {
                continue;
            }
            let depth = f["geometry"]["coordinates"]
                .get(2)
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0);
            quakes.push(Quake {
                id: f["id"].as_str().unwrap_or("").to_owned(),
                mag,
                place: p["place"].as_str().unwrap_or("Unknown").to_owned(),
                time_ms: p["time"].as_i64().unwrap_or(0),
                url: p["url"].as_str().unwrap_or("").to_owned(),
                depth_km: depth,
            });
        }
    }
    quakes.sort_by(|a, b| b.mag.total_cmp(&a.mag));
    quakes.truncate(8);
    Ok(quakes)
}

fn fetch_nh_weather_alerts(agent: &Agent) -> Result<Vec<WeatherAlert>, String> {
    let url = "https://api.weather.gov/alerts/active?area=NH";
    let mut resp = agent
        .get(url)
        .header("Accept", "application/geo+json")
        .call()
        .map_err(|e| e.to_string())?;
    if resp.status().as_u16() != 200 {
        return Err(format!("NWS HTTP {}", resp.status().as_u16()));
    }
    let v: Value = resp.body_mut().read_json().map_err(|e| e.to_string())?;
    let mut alerts = Vec::new();
    if let Some(feats) = v["features"].as_array() {
        for f in feats.iter().take(6) {
            let p = &f["properties"];
            alerts.push(WeatherAlert {
                event: p["event"].as_str().unwrap_or("Alert").to_owned(),
                severity: p["severity"].as_str().unwrap_or("Unknown").to_owned(),
                headline: p["headline"].as_str().unwrap_or("").to_owned(),
                area: p["areaDesc"].as_str().unwrap_or("NH").to_owned(),
                expires: p["expires"].as_str().unwrap_or("").to_owned(),
            });
        }
    }
    Ok(alerts)
}

fn fetch_hn_top(agent: &Agent) -> Result<Vec<HnStory>, String> {
    let mut resp = agent
        .get("https://hacker-news.firebaseio.com/v0/topstories.json")
        .call()
        .map_err(|e| e.to_string())?;
    if resp.status().as_u16() != 200 {
        return Err(format!("HN HTTP {}", resp.status().as_u16()));
    }
    let ids: Vec<i64> = resp.body_mut().read_json().map_err(|e| e.to_string())?;
    let mut stories = Vec::new();
    for id in ids.into_iter().take(12) {
        let item_url = format!("https://hacker-news.firebaseio.com/v0/item/{id}.json");
        let Ok(mut r) = agent.get(&item_url).call() else {
            continue;
        };
        if r.status().as_u16() != 200 {
            continue;
        }
        let Ok(v): Result<Value, _> = r.body_mut().read_json() else {
            continue;
        };
        let title = v["title"].as_str().unwrap_or("").to_owned();
        if title.is_empty() {
            continue;
        }
        let hn_url = format!("https://news.ycombinator.com/item?id={id}");
        let url = v["url"].as_str().unwrap_or(&hn_url).to_owned();
        stories.push(HnStory {
            id,
            title,
            url,
            hn_url,
            score: v["score"].as_i64().unwrap_or(0),
            comments: v["descendants"].as_i64().unwrap_or(0),
        });
    }
    Ok(stories)
}

fn downsample(vals: &[f64], target: usize) -> Vec<f64> {
    if vals.len() <= target || target == 0 {
        return vals.to_vec();
    }
    let step = (vals.len() - 1) as f64 / (target - 1) as f64;
    (0..target)
        .map(|i| vals[((i as f64 * step).round() as usize).min(vals.len() - 1)])
        .collect()
}
