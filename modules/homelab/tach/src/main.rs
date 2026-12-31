mod collect;
mod store;
mod types;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::json;
use tiny_http::{Header, Response, Server};

use crate::collect::{Collector, now_unix};
use crate::store::Store;
use crate::types::{HostOverview, HostTarget, Sample};

const UI_HTML: &str = include_str!("ui.html");

const HELP: &str = "\
tach — minimal fleet compute telemetry, uptime monitor, and long-term peak tracker

USAGE:
  tach sample [--host <name>] [--json]
  tach agent [--bind 0.0.0.0:9199] [--host <name>] [--interval 15]
  tach hub [--bind 127.0.0.1:9190] [--db <path>]
           --target <name>=<url> [--target ...]
           [--interval 15] [--ntfy <url>]
  tach check [--hub http://127.0.0.1:9190] [--host <name>] [--range 24h|7d|30d|1y] [--json]";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    };
    if matches!(cmd, "-h" | "--help" | "help") {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let res = match cmd {
        "sample" => cmd_sample(&args[1..]),
        "agent" => cmd_agent(&args[1..]),
        "hub" => cmd_hub(&args[1..]),
        "check" => cmd_check(&args[1..]),
        other => Err(format!("unknown subcommand '{other}' (run `tach --help`)")),
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tach: {e}");
            ExitCode::FAILURE
        }
    }
}

fn next_val<'a>(args: &'a [String], i: &mut usize, flag: &str) -> Result<&'a str, String> {
    *i += 1;
    args.get(*i)
        .map(String::as_str)
        .ok_or_else(|| format!("missing value after {flag}"))
}

fn default_db_path() -> PathBuf {
    if let Ok(p) = env::var("TACH_DB")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p);
    }
    if let Ok(h) = env::var("HOME") {
        return PathBuf::from(h).join(".local/state/tach/tach.db");
    }
    PathBuf::from("/tmp/tach.db")
}

fn cmd_sample(args: &[String]) -> Result<(), String> {
    let mut host = None;
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--host" => host = Some(next_val(args, &mut i, "--host")?.to_owned()),
            "--json" => json_out = true,
            other => return Err(format!("unknown arg '{other}'")),
        }
        i += 1;
    }
    let mut col = Collector::new(host);
    thread::sleep(Duration::from_millis(400));
    let s = col.sample();
    if json_out {
        println!("{}", serde_json::to_string_pretty(&s).unwrap());
    } else {
        let gpu = s
            .gpu
            .as_ref()
            .map(|g| {
                format!(
                    " | GPU {}% VRAM {:.1}/{:.0}G {:.0}°C {:.0}W",
                    g.util_pct.unwrap_or(0.0),
                    g.vram_used_mb.unwrap_or(0.0) / 1024.0,
                    g.vram_total_mb.unwrap_or(0.0) / 1024.0,
                    g.temp_c.unwrap_or(0.0),
                    g.power_w.unwrap_or(0.0)
                )
            })
            .unwrap_or_default();
        println!(
            "{} ({}c) CPU {:.1}% | RAM {:.1}/{:.0} GiB | Disk {:.0}/{:.0} GB{}",
            s.host,
            s.cpu_cores,
            s.cpu_pct,
            s.mem_used_mb / 1024.0,
            s.mem_total_mb / 1024.0,
            s.disk_used_gb,
            s.disk_total_gb,
            gpu
        );
    }
    Ok(())
}

fn cmd_agent(args: &[String]) -> Result<(), String> {
    let mut bind = "0.0.0.0:9199".to_owned();
    let mut host = None;
    let mut interval = 15u64;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => bind = next_val(args, &mut i, "--bind")?.to_owned(),
            "--host" => host = Some(next_val(args, &mut i, "--host")?.to_owned()),
            "--interval" => {
                interval = next_val(args, &mut i, "--interval")?
                    .parse::<u64>()
                    .map_err(|_| "invalid --interval")?
                    .max(2);
            }
            other => return Err(format!("unknown arg '{other}'")),
        }
        i += 1;
    }

    let mut col = Collector::new(host);
    thread::sleep(Duration::from_millis(250));
    let latest = Arc::new(Mutex::new(col.sample()));

    let latest_bg = Arc::clone(&latest);
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(interval));
        let s = col.sample();
        if let Ok(mut guard) = latest_bg.lock() {
            *guard = s;
        }
    });

    let server = Server::http(&bind).map_err(|e| format!("bind {bind}: {e}"))?;
    eprintln!("tach agent listening on http://{bind}/sample (interval={interval}s)");
    for req in server.incoming_requests() {
        let url = req.url();
        if url == "/sample" || url == "/" {
            let body = latest
                .lock()
                .ok()
                .and_then(|g| serde_json::to_string(&*g).ok())
                .unwrap_or_else(|| "{}".to_owned());
            let _ = req.respond(json_resp(200, body));
        } else if url == "/healthz" {
            let _ = req.respond(Response::from_string("ok\n"));
        } else {
            let _ = req.respond(Response::from_string("not found\n").with_status_code(404));
        }
    }
    Ok(())
}

fn send_ntfy(url: &str, title: &str, body: &str) {
    let _ = ureq::post(url)
        .timeout(Duration::from_secs(5))
        .set("Title", title)
        .send_string(body);
}

fn cmd_hub(args: &[String]) -> Result<(), String> {
    let mut bind = "127.0.0.1:9190".to_owned();
    let mut db_path = default_db_path();
    let mut targets: Vec<HostTarget> = Vec::new();
    let mut interval = 15u64;
    let mut ntfy_url: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => bind = next_val(args, &mut i, "--bind")?.to_owned(),
            "--db" => db_path = PathBuf::from(next_val(args, &mut i, "--db")?),
            "--target" => {
                let raw = next_val(args, &mut i, "--target")?;
                let (name, url) = raw
                    .split_once('=')
                    .ok_or_else(|| format!("invalid --target '{raw}' (expected name=http://host:port)"))?;
                targets.push(HostTarget {
                    name: name.trim().to_owned(),
                    url: url.trim().trim_end_matches('/').to_owned(),
                });
            }
            "--interval" => {
                interval = next_val(args, &mut i, "--interval")?
                    .parse::<u64>()
                    .map_err(|_| "invalid --interval")?
                    .max(5);
            }
            "--ntfy" => ntfy_url = Some(next_val(args, &mut i, "--ntfy")?.to_owned()),
            other => return Err(format!("unknown arg '{other}'")),
        }
        i += 1;
    }

    if targets.is_empty() {
        return Err("at least one --target <name>=<url> is required".to_owned());
    }

    let store = Arc::new(Mutex::new(Store::open(&db_path)?));

    // Background poller + rollup thread
    let store_bg = Arc::clone(&store);
    let targets_bg = targets.clone();
    let ntfy_bg = ntfy_url.clone();
    thread::spawn(move || {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(2))
            .timeout_read(Duration::from_secs(2))
            .timeout(Duration::from_secs(3))
            .build();
        let mut tick: u64 = 0;
        loop {
            let now = now_unix();
            let results: Vec<(&HostTarget, Result<Sample, String>)> = thread::scope(|s| {
                let handles: Vec<_> = targets_bg
                    .iter()
                    .map(|t| {
                        let ag = agent.clone();
                        s.spawn(move || {
                            let endpoint = format!("{}/sample", t.url);
                            let res = match ag.get(&endpoint).call() {
                                Ok(resp) => resp
                                    .into_json::<Sample>()
                                    .map_err(|e| format!("bad json: {e}")),
                                Err(e) => Err(e.to_string()),
                            };
                            (t, res)
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .filter_map(|h| h.join().ok())
                    .collect()
            });

            for (t, res) in results {
                match res {
                    Ok(sample) => {
                        if let Ok(mut st) = store_bg.lock()
                            && let Ok(Some(alert)) = st.record_sample(&t.name, &sample)
                            && let Some(ref nu) = ntfy_bg
                        {
                            send_ntfy(nu, &format!("tach: {}", t.name), &alert);
                        }
                    }
                    Err(e) => {
                        if let Ok(mut st) = store_bg.lock()
                            && let Ok(Some(alert)) = st.record_down(&t.name, now, &e)
                            && let Some(ref nu) = ntfy_bg
                        {
                            send_ntfy(nu, &format!("tach: {} DOWN", t.name), &alert);
                        }
                    }
                }
            }
            if tick % 4 == 0
                && let Ok(st) = store_bg.lock()
            {
                let _ = st.rollup_and_prune(now);
            }
            tick = tick.wrapping_add(1);
            thread::sleep(Duration::from_secs(interval));
        }
    });

    let server = Server::http(&bind).map_err(|e| format!("bind {bind}: {e}"))?;
    eprintln!(
        "tach hub listening on http://{bind} (db={}, targets={})",
        db_path.display(),
        targets.len()
    );

    for req in server.incoming_requests() {
        let url = req.url().to_owned();
        let (path, query) = url.split_once('?').unwrap_or((&url, ""));
        match path {
            "/" => {
                let hdr = Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..]).unwrap();
                let _ = req.respond(Response::from_string(UI_HTML).with_header(hdr));
            }
            "/api/overview" => {
                let now = now_unix();
                let mut out = Vec::new();
                if let Ok(st) = store.lock() {
                    for t in &targets {
                        let (online, last_seen, latest) = st.host_state(&t.name).unwrap_or((false, None, None));
                        let u24 = st.uptime_pct(&t.name, now - 86400).unwrap_or(100.0);
                        let u30 = st.uptime_pct(&t.name, now - 30 * 86400).unwrap_or(100.0);
                        out.push(HostOverview {
                            name: t.name.clone(),
                            url: t.url.clone(),
                            online,
                            last_seen,
                            uptime_24h_pct: u24,
                            uptime_30d_pct: u30,
                            latest,
                        });
                    }
                }
                let _ = req.respond(json_resp(200, serde_json::to_string(&out).unwrap()));
            }
            "/api/events" => {
                let evs = store
                    .lock()
                    .ok()
                    .and_then(|st| st.recent_events(50).ok())
                    .unwrap_or_default();
                let _ = req.respond(json_resp(200, serde_json::to_string(&evs).unwrap()));
            }
            p if p.starts_with("/api/host/") => {
                let host = p.trim_start_matches("/api/host/");
                let range = query
                    .split('&')
                    .find_map(|kv| kv.strip_prefix("range="))
                    .unwrap_or("24h");
                let now = now_unix();
                if let Ok(st) = store.lock() {
                    let series = st.series(host, range, now).unwrap_or_default();
                    let summary = st.summary(host, range, now).ok();
                    let (_, _, latest) = st.host_state(host).unwrap_or((false, None, None));
                    let body = json!({
                        "host": host,
                        "range": range,
                        "summary": summary,
                        "latest": latest,
                        "series": series,
                    });
                    let _ = req.respond(json_resp(200, body.to_string()));
                } else {
                    let _ = req.respond(json_resp(500, "{\"error\":\"lock\"}".to_owned()));
                }
            }
            _ => {
                let _ = req.respond(Response::from_string("not found\n").with_status_code(404));
            }
        }
    }
    Ok(())
}

fn cmd_check(args: &[String]) -> Result<(), String> {
    let mut hub = env::var("TACH_HUB").unwrap_or_else(|_| "http://127.0.0.1:9190".to_owned());
    let mut host: Option<String> = None;
    let mut range = "24h".to_owned();
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--hub" => hub = next_val(args, &mut i, "--hub")?.trim_end_matches('/').to_owned(),
            "--host" => host = Some(next_val(args, &mut i, "--host")?.to_owned()),
            "--range" => range = next_val(args, &mut i, "--range")?.to_owned(),
            "--json" => json_out = true,
            other => return Err(format!("unknown arg '{other}'")),
        }
        i += 1;
    }

    if let Some(h) = host {
        let val: serde_json::Value = ureq::get(&format!("{hub}/api/host/{h}?range={range}"))
            .call()
            .map_err(|e| format!("fetch hub: {e}"))?
            .into_json()
            .map_err(|e| format!("parse hub json: {e}"))?;
        if json_out {
            println!("{}", serde_json::to_string_pretty(&val).unwrap());
        } else if let Some(s) = val.get("summary") {
            println!(
                "{h} ({range}): uptime={}% | CPU avg={}% p95={}% max={}% | RAM avg={}% max={}%{}",
                s["uptime_pct"],
                s["cpu_avg"],
                s["cpu_p95"],
                s["cpu_max"],
                s["mem_pct_avg"],
                s["mem_pct_max"],
                if !s["gpu_max"].is_null() {
                    format!(
                        " | GPU avg={}% max={}% VRAM max={}%",
                        s["gpu_avg"], s["gpu_max"], s["vram_pct_max"]
                    )
                } else {
                    String::new()
                }
            );
        }
        return Ok(());
    }

    let ov: Vec<HostOverview> = ureq::get(&format!("{hub}/api/overview"))
        .call()
        .map_err(|e| format!("fetch hub: {e}"))?
        .into_json()
        .map_err(|e| format!("parse hub json: {e}"))?;
    if json_out {
        println!("{}", serde_json::to_string_pretty(&ov).unwrap());
    } else {
        for h in ov {
            let st = if h.online { "UP  " } else { "DOWN" };
            let detail = h
                .latest
                .map(|s| {
                    let g = s
                        .gpu
                        .map(|g| {
                            format!(
                                " GPU={:.0}% VRAM={:.1}/{:.0}G",
                                g.util_pct.unwrap_or(0.0),
                                g.vram_used_mb.unwrap_or(0.0) / 1024.0,
                                g.vram_total_mb.unwrap_or(0.0) / 1024.0
                            )
                        })
                        .unwrap_or_default();
                    format!(
                        "CPU={:.1}% RAM={:.1}/{:.0}GiB{}",
                        s.cpu_pct,
                        s.mem_used_mb / 1024.0,
                        s.mem_total_mb / 1024.0,
                        g
                    )
                })
                .unwrap_or_else(|| "no samples".to_owned());
            println!("{:<10} [{}] 30d={:>5.1}%  {}", h.name, st, h.uptime_30d_pct, detail);
        }
    }
    Ok(())
}

fn json_resp(code: u16, body: String) -> Response<std::io::Cursor<Vec<u8>>> {
    let hdr = Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap();
    Response::from_string(body)
        .with_status_code(code)
        .with_header(hdr)
}
