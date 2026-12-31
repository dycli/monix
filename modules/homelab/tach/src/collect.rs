use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::types::{GpuInfo, Sample, TopProc};

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Default)]
pub struct Collector {
    host: String,
    prev_cpu: Option<(u64, u64)>, // (total, idle)
    prev_disk: Option<(Instant, u64, u64)>, // (time, read_sectors, write_sectors)
    prev_net: Option<(Instant, u64, u64)>,  // (time, rx_bytes, tx_bytes)
}

impl Collector {
    pub fn new(host_override: Option<String>) -> Self {
        let host = host_override.unwrap_or_else(detect_hostname);
        let mut c = Self {
            host,
            ..Default::default()
        };
        // Seed delta counters on startup so first sample is accurate.
        let _ = c.sample();
        c
    }

    pub fn sample(&mut self) -> Sample {
        let ts = now_unix();
        #[cfg(target_os = "linux")]
        {
            self.sample_linux(ts)
        }
        #[cfg(target_os = "macos")]
        {
            self.sample_macos(ts)
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            Sample {
                ts,
                host: self.host.clone(),
                os: std::env::consts::OS.to_owned(),
                arch: std::env::consts::ARCH.to_owned(),
                boot_id: "unknown".to_owned(),
                uptime_secs: 0,
                cpu_cores: 1,
                cpu_pct: 0.0,
                load_1m: 0.0,
                psi_cpu_10: None,
                psi_mem_10: None,
                psi_io_10: None,
                mem_used_mb: 0.0,
                mem_avail_mb: 0.0,
                mem_total_mb: 0.0,
                swap_used_mb: 0.0,
                swap_total_mb: 0.0,
                cpu_temp_c: None,
                disk_used_gb: 0.0,
                disk_total_gb: 0.0,
                disk_read_mbs: 0.0,
                disk_write_mbs: 0.0,
                net_rx_mbs: 0.0,
                net_tx_mbs: 0.0,
                gpu: None,
                top_procs: Vec::new(),
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn sample_linux(&mut self, ts: i64) -> Sample {
        let (cpu_pct, cpu_cores) = self.read_linux_cpu();
        let load_1m = read_linux_load1();
        let uptime_secs = read_linux_uptime();
        let boot_id = fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|_| "unknown".to_owned());
        let psi_cpu_10 = read_linux_psi("/proc/pressure/cpu");
        let psi_mem_10 = read_linux_psi("/proc/pressure/memory");
        let psi_io_10 = read_linux_psi("/proc/pressure/io");
        let (mem_used_mb, mem_avail_mb, mem_total_mb, swap_used_mb, swap_total_mb) =
            read_linux_meminfo();
        let cpu_temp_c = read_linux_cpu_temp();
        let (disk_used_gb, disk_total_gb) = read_df_root();
        let (disk_read_mbs, disk_write_mbs) = self.read_linux_disk_io();
        let (net_rx_mbs, net_tx_mbs) = self.read_linux_net_io();
        let gpu = read_linux_gpu();
        let top_procs = read_top_procs();

        Sample {
            ts,
            host: self.host.clone(),
            os: "linux".to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            boot_id,
            uptime_secs,
            cpu_cores,
            cpu_pct,
            load_1m,
            psi_cpu_10,
            psi_mem_10,
            psi_io_10,
            mem_used_mb,
            mem_avail_mb,
            mem_total_mb,
            swap_used_mb,
            swap_total_mb,
            cpu_temp_c,
            disk_used_gb,
            disk_total_gb,
            disk_read_mbs,
            disk_write_mbs,
            net_rx_mbs,
            net_tx_mbs,
            gpu,
            top_procs,
        }
    }

    #[cfg(target_os = "linux")]
    fn read_linux_cpu(&mut self) -> (f32, u32) {
        let Ok(raw) = fs::read_to_string("/proc/stat") else {
            return (0.0, 1);
        };
        let mut cores = 0u32;
        let mut total = 0u64;
        let mut idle = 0u64;
        for line in raw.lines() {
            if let Some(rest) = line.strip_prefix("cpu ") {
                let nums: Vec<u64> = rest
                    .split_whitespace()
                    .filter_map(|s| s.parse::<u64>().ok())
                    .collect();
                total = nums.iter().sum();
                let idle_j = nums.get(3).copied().unwrap_or(0);
                let iowait = nums.get(4).copied().unwrap_or(0);
                idle = idle_j.saturating_add(iowait);
            } else if line.starts_with("cpu") && line.as_bytes().get(3).is_some_and(u8::is_ascii_digit) {
                cores += 1;
            }
        }
        let pct = if let Some((pt, pi)) = self.prev_cpu {
            let dt = total.saturating_sub(pt);
            let di = idle.saturating_sub(pi);
            if dt > 0 {
                ((dt.saturating_sub(di)) as f64 / dt as f64 * 100.0) as f32
            } else {
                0.0
            }
        } else {
            0.0
        };
        self.prev_cpu = Some((total, idle));
        (round1(pct.clamp(0.0, 100.0)), cores.max(1))
    }

    #[cfg(target_os = "linux")]
    fn read_linux_disk_io(&mut self) -> (f32, f32) {
        let Ok(raw) = fs::read_to_string("/proc/diskstats") else {
            return (0.0, 0.0);
        };
        let mut r_sec = 0u64;
        let mut w_sec = 0u64;
        for line in raw.lines() {
            let p: Vec<&str> = line.split_whitespace().collect();
            if p.len() < 10 {
                continue;
            }
            let dev = p[2];
            // Whole block devices only (nvme0n1, sda, vda), skip partitions & loop/ram/dm
            let is_whole = (dev.starts_with("nvme") && !dev.contains('p'))
                || ((dev.starts_with("sd") || dev.starts_with("vd") || dev.starts_with("hd"))
                    && !dev.chars().last().is_some_and(|c| c.is_ascii_digit()));
            if !is_whole {
                continue;
            }
            r_sec = r_sec.saturating_add(p[5].parse::<u64>().unwrap_or(0));
            w_sec = w_sec.saturating_add(p[9].parse::<u64>().unwrap_or(0));
        }
        let now = Instant::now();
        let res = if let Some((pt, pr, pw)) = self.prev_disk {
            let dt = now.duration_since(pt).as_secs_f64();
            if dt > 0.2 {
                let rmbs = (r_sec.saturating_sub(pr) as f64 * 512.0) / (1024.0 * 1024.0) / dt;
                let wmbs = (w_sec.saturating_sub(pw) as f64 * 512.0) / (1024.0 * 1024.0) / dt;
                (round2(rmbs as f32), round2(wmbs as f32))
            } else {
                (0.0, 0.0)
            }
        } else {
            (0.0, 0.0)
        };
        self.prev_disk = Some((now, r_sec, w_sec));
        res
    }

    #[cfg(target_os = "linux")]
    fn read_linux_net_io(&mut self) -> (f32, f32) {
        let Ok(raw) = fs::read_to_string("/proc/net/dev") else {
            return (0.0, 0.0);
        };
        let mut rx = 0u64;
        let mut tx = 0u64;
        for line in raw.lines().skip(2) {
            let Some((iface, rest)) = line.split_once(':') else {
                continue;
            };
            let iface = iface.trim();
            if iface == "lo" || iface.starts_with("veth") || iface.starts_with("docker") || iface.starts_with("br-") {
                continue;
            }
            let p: Vec<&str> = rest.split_whitespace().collect();
            if p.len() < 10 {
                continue;
            }
            rx = rx.saturating_add(p[0].parse::<u64>().unwrap_or(0));
            tx = tx.saturating_add(p[8].parse::<u64>().unwrap_or(0));
        }
        let now = Instant::now();
        let res = if let Some((pt, prx, ptx)) = self.prev_net {
            let dt = now.duration_since(pt).as_secs_f64();
            if dt > 0.2 {
                let rx_mbs = (rx.saturating_sub(prx) as f64) / (1024.0 * 1024.0) / dt;
                let tx_mbs = (tx.saturating_sub(ptx) as f64) / (1024.0 * 1024.0) / dt;
                (round2(rx_mbs as f32), round2(tx_mbs as f32))
            } else {
                (0.0, 0.0)
            }
        } else {
            (0.0, 0.0)
        };
        self.prev_net = Some((now, rx, tx));
        res
    }

    #[cfg(target_os = "macos")]
    fn sample_macos(&mut self, ts: i64) -> Sample {
        let cores = cmd_stdout("sysctl", &["-n", "hw.ncpu"])
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(1);
        let mem_total_mb = cmd_stdout("sysctl", &["-n", "hw.memsize"])
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|b| (b / (1024.0 * 1024.0)) as f32)
            .unwrap_or(0.0);
        let load_1m = cmd_stdout("sysctl", &["-n", "vm.loadavg"])
            .and_then(|s| {
                s.trim_matches(|c| c == '{' || c == '}' || c == ' ')
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse::<f32>().ok())
            })
            .unwrap_or(0.0);
        let (disk_used_gb, disk_total_gb) = read_df_root();
        let top_procs = read_top_procs();
        let cpu_pct = top_procs.iter().map(|p| p.cpu_pct).sum::<f32>() / (cores as f32);
        Sample {
            ts,
            host: self.host.clone(),
            os: "macos".to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            boot_id: cmd_stdout("sysctl", &["-n", "kern.bootsessionuuid"])
                .map(|s| s.trim().to_owned())
                .unwrap_or_else(|| "macos".to_owned()),
            uptime_secs: 0,
            cpu_cores: cores,
            cpu_pct: round1(cpu_pct.clamp(0.0, 100.0)),
            load_1m: round2(load_1m),
            psi_cpu_10: None,
            psi_mem_10: None,
            psi_io_10: None,
            mem_used_mb: 0.0,
            mem_avail_mb: mem_total_mb,
            mem_total_mb: round1(mem_total_mb),
            swap_used_mb: 0.0,
            swap_total_mb: 0.0,
            cpu_temp_c: None,
            disk_used_gb,
            disk_total_gb,
            disk_read_mbs: 0.0,
            disk_write_mbs: 0.0,
            net_rx_mbs: 0.0,
            net_tx_mbs: 0.0,
            gpu: None,
            top_procs,
        }
    }
}

fn detect_hostname() -> String {
    if let Ok(s) = fs::read_to_string("/etc/hostname") {
        let t = s.trim();
        if !t.is_empty() {
            return t.to_owned();
        }
    }
    cmd_stdout("hostname", &[])
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn cmd_stdout(prog: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(prog).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn round1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

#[cfg(target_os = "linux")]
fn read_linux_load1() -> f32 {
    fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f32>().ok())
        .map(round2)
        .unwrap_or(0.0)
}

#[cfg(target_os = "linux")]
fn read_linux_uptime() -> u64 {
    fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|v| v as u64)
        .unwrap_or(0)
}

#[cfg(target_os = "linux")]
fn read_linux_psi(path: &str) -> Option<f32> {
    let raw = fs::read_to_string(path).ok()?;
    for line in raw.lines() {
        if line.starts_with("some ") {
            for tok in line.split_whitespace() {
                if let Some(val) = tok.strip_prefix("avg10=") {
                    return val.parse::<f32>().ok().map(round2);
                }
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn read_linux_meminfo() -> (f32, f32, f32, f32, f32) {
    let Ok(raw) = fs::read_to_string("/proc/meminfo") else {
        return (0.0, 0.0, 0.0, 0.0, 0.0);
    };
    let mut total_kb = 0f64;
    let mut avail_kb = 0f64;
    let mut swap_total_kb = 0f64;
    let mut swap_free_kb = 0f64;
    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let Some(val) = parts.next().and_then(|v| v.parse::<f64>().ok()) else {
            continue;
        };
        match key {
            "MemTotal:" => total_kb = val,
            "MemAvailable:" => avail_kb = val,
            "SwapTotal:" => swap_total_kb = val,
            "SwapFree:" => swap_free_kb = val,
            _ => {}
        }
    }
    let used_kb = (total_kb - avail_kb).max(0.0);
    let swap_used_kb = (swap_total_kb - swap_free_kb).max(0.0);
    (
        round1((used_kb / 1024.0) as f32),
        round1((avail_kb / 1024.0) as f32),
        round1((total_kb / 1024.0) as f32),
        round1((swap_used_kb / 1024.0) as f32),
        round1((swap_total_kb / 1024.0) as f32),
    )
}

#[cfg(target_os = "linux")]
fn read_linux_cpu_temp() -> Option<f32> {
    let hwmon_root = Path::new("/sys/class/hwmon");
    let entries = fs::read_dir(hwmon_root).ok()?;
    let mut fallback: Option<f32> = None;
    for ent in entries.flatten() {
        let p = ent.path();
        let name = fs::read_to_string(p.join("name"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let is_cpu = matches!(name.as_str(), "k10temp" | "zenpower" | "coretemp" | "cpu_thermal");
        let temp = fs::read_to_string(p.join("temp1_input"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .map(|mc| round1(mc / 1000.0));
        if let Some(t) = temp {
            if is_cpu {
                return Some(t);
            }
            if fallback.is_none() && (15.0..=115.0).contains(&t) {
                fallback = Some(t);
            }
        }
    }
    fallback
}

#[cfg(target_os = "linux")]
fn read_linux_gpu() -> Option<GpuInfo> {
    // 1. Native sysfs AMD GPU (zero subprocess overhead! Skips ASPEED BMC 0x1a03)
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        let mut cards: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.starts_with("card") && !n.contains('-'))
            })
            .collect();
        cards.sort();

        for card in cards {
            let dev = card.join("device");
            let vendor = fs::read_to_string(dev.join("vendor"))
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            if vendor == "0x1a03" {
                continue; // Skip ASPEED BMC VGA
            }
            if vendor == "0x1002" {
                let dev_id = fs::read_to_string(dev.join("device"))
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                let name = match dev_id.as_str() {
                    "0x744c" => "AMD Radeon RX 7900 XTX".to_owned(),
                    other => format!("AMD GPU ({other})"),
                };
                let util_pct = fs::read_to_string(dev.join("gpu_busy_percent"))
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok());
                let vram_used_mb = fs::read_to_string(dev.join("mem_info_vram_used"))
                    .ok()
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .map(|b| round1((b / (1024.0 * 1024.0)) as f32));
                let vram_total_mb = fs::read_to_string(dev.join("mem_info_vram_total"))
                    .ok()
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .map(|b| round1((b / (1024.0 * 1024.0)) as f32));

                let mut temp_c = None;
                let mut power_w = None;
                if let Ok(hw) = fs::read_dir(dev.join("hwmon")) {
                    if let Some(h) = hw.flatten().next() {
                        let hp = h.path();
                        temp_c = fs::read_to_string(hp.join("temp1_input"))
                            .ok()
                            .and_then(|s| s.trim().parse::<f32>().ok())
                            .map(|mc| round1(mc / 1000.0));
                        power_w = fs::read_to_string(hp.join("power1_average"))
                            .or_else(|_| fs::read_to_string(hp.join("power1_input")))
                            .ok()
                            .and_then(|s| s.trim().parse::<f32>().ok())
                            .map(|uw| round1(uw / 1_000_000.0));
                    }
                }
                return Some(GpuInfo {
                    name,
                    util_pct,
                    vram_used_mb,
                    vram_total_mb,
                    temp_c,
                    power_w,
                });
            }
        }
    }

    // 2. Fallback: NVIDIA via nvidia-smi if present
    let out = cmd_stdout(
        "nvidia-smi",
        &[
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw",
            "--format=csv,noheader,nounits",
        ],
    )?;
    let line = out.lines().next()?.trim();
    let p: Vec<&str> = line.split(',').map(str::trim).collect();
    if p.len() < 6 {
        return None;
    }
    Some(GpuInfo {
        name: p[0].to_owned(),
        util_pct: p[1].parse().ok(),
        vram_used_mb: p[2].parse().ok(),
        vram_total_mb: p[3].parse().ok(),
        temp_c: p[4].parse().ok(),
        power_w: p[5].parse().ok(),
    })
}

fn read_df_root() -> (f32, f32) {
    let Some(out) = cmd_stdout("df", &["-k", "/"]) else {
        return (0.0, 0.0);
    };
    let Some(line) = out.lines().nth(1) else {
        return (0.0, 0.0);
    };
    let p: Vec<&str> = line.split_whitespace().collect();
    if p.len() < 4 {
        return (0.0, 0.0);
    }
    let total_kb = p[1].parse::<f64>().unwrap_or(0.0);
    let used_kb = p[2].parse::<f64>().unwrap_or(0.0);
    (
        round1((used_kb / (1024.0 * 1024.0)) as f32),
        round1((total_kb / (1024.0 * 1024.0)) as f32),
    )
}

fn read_top_procs() -> Vec<TopProc> {
    let Some(out) = cmd_stdout("ps", &["-eo", "pid,pcpu,rss,comm", "--sort=-rss"]) else {
        return Vec::new();
    };
    let mut procs = Vec::new();
    for line in out.lines().skip(1).take(5) {
        let p: Vec<&str> = line.split_whitespace().collect();
        if p.len() < 4 {
            continue;
        }
        let pid = p[0].parse::<i32>().unwrap_or(0);
        let cpu_pct = p[1].parse::<f32>().unwrap_or(0.0);
        let rss_kb = p[2].parse::<f64>().unwrap_or(0.0);
        let name = p[3..].join(" ");
        procs.push(TopProc {
            pid,
            name,
            cpu_pct: round1(cpu_pct),
            mem_mb: round1((rss_kb / 1024.0) as f32),
        });
    }
    procs
}
