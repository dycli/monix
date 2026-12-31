use std::fs;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};

use crate::types::{HostEvent, HostSummary, Sample, SeriesPoint};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS host_state (
    host        TEXT PRIMARY KEY,
    online      INTEGER NOT NULL DEFAULT 0,
    last_seen   INTEGER,
    boot_id     TEXT,
    latest_json TEXT
);

CREATE TABLE IF NOT EXISTS heartbeats (
    ts      INTEGER NOT NULL,
    host    TEXT NOT NULL,
    online  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_hb_host_ts ON heartbeats(host, ts);

CREATE TABLE IF NOT EXISTS samples_raw (
    ts              INTEGER NOT NULL,
    host            TEXT NOT NULL,
    cpu_pct         REAL NOT NULL,
    mem_pct         REAL NOT NULL,
    mem_used_mb     REAL NOT NULL,
    gpu_pct         REAL,
    vram_pct        REAL,
    cpu_temp_c      REAL,
    gpu_temp_c      REAL,
    gpu_power_w     REAL,
    psi_mem_10      REAL,
    psi_io_10       REAL,
    disk_rw_mbs     REAL NOT NULL,
    net_mbs         REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_raw_host_ts ON samples_raw(host, ts);

CREATE TABLE IF NOT EXISTS samples_5m (
    bucket          INTEGER NOT NULL,
    host            TEXT NOT NULL,
    cpu_avg         REAL NOT NULL,
    cpu_max         REAL NOT NULL,
    mem_pct_avg     REAL NOT NULL,
    mem_pct_max     REAL NOT NULL,
    mem_used_mb_max REAL NOT NULL,
    gpu_avg         REAL,
    gpu_max         REAL,
    vram_pct_avg    REAL,
    vram_pct_max    REAL,
    cpu_temp_max    REAL,
    gpu_temp_max    REAL,
    gpu_power_avg   REAL,
    psi_mem_max     REAL,
    psi_io_max      REAL,
    disk_rw_max     REAL NOT NULL,
    net_mbs_max     REAL NOT NULL,
    PRIMARY KEY (host, bucket)
);

CREATE TABLE IF NOT EXISTS samples_1h (
    bucket          INTEGER NOT NULL,
    host            TEXT NOT NULL,
    cpu_avg         REAL NOT NULL,
    cpu_max         REAL NOT NULL,
    mem_pct_avg     REAL NOT NULL,
    mem_pct_max     REAL NOT NULL,
    mem_used_mb_max REAL NOT NULL,
    gpu_avg         REAL,
    gpu_max         REAL,
    vram_pct_avg    REAL,
    vram_pct_max    REAL,
    cpu_temp_max    REAL,
    gpu_temp_max    REAL,
    gpu_power_avg   REAL,
    psi_mem_max     REAL,
    psi_io_max      REAL,
    disk_rw_max     REAL NOT NULL,
    net_mbs_max     REAL NOT NULL,
    PRIMARY KEY (host, bucket)
);

CREATE TABLE IF NOT EXISTS events (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    ts      INTEGER NOT NULL,
    host    TEXT NOT NULL,
    kind    TEXT NOT NULL,
    message TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_events_ts ON events(ts DESC);
"#;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("create db dir {}: {e}", parent.display()))?;
        }
        let conn = Connection::open(path).map_err(|e| format!("open db: {e}"))?;
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|e| format!("busy_timeout: {e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA temp_store = MEMORY;",
        )
        .map_err(|e| format!("pragmas: {e}"))?;
        conn.execute_batch(SCHEMA)
            .map_err(|e| format!("init schema: {e}"))?;
        Ok(Self { conn })
    }

    pub fn record_sample(&mut self, host: &str, s: &Sample) -> Result<Option<String>, String> {
        let mem_pct = if s.mem_total_mb > 0.0 {
            (s.mem_used_mb / s.mem_total_mb * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let gpu_pct = s.gpu.as_ref().and_then(|g| g.util_pct);
        let vram_pct = s.gpu.as_ref().and_then(|g| {
            match (g.vram_used_mb, g.vram_total_mb) {
                (Some(u), Some(t)) if t > 0.0 => Some((u / t * 100.0).clamp(0.0, 100.0)),
                _ => None,
            }
        });
        let gpu_temp = s.gpu.as_ref().and_then(|g| g.temp_c);
        let gpu_power = s.gpu.as_ref().and_then(|g| g.power_w);
        let disk_rw = s.disk_read_mbs + s.disk_write_mbs;
        let net_mbs = s.net_rx_mbs + s.net_tx_mbs;

        let prev: Option<(i64, Option<String>)> = self
            .conn
            .query_row(
                "SELECT online, boot_id FROM host_state WHERE host = ?1",
                params![host],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| format!("read host_state: {e}"))?;

        let mut alert_msg = None;
        if let Some((was_online, prev_boot)) = prev {
            if was_online == 0 {
                let msg = format!("{host} is back online");
                self.insert_event(s.ts, host, "up", &msg)?;
                alert_msg = Some(msg);
            } else if let Some(pb) = prev_boot
                && !pb.is_empty()
                && pb != s.boot_id
            {
                let msg = format!("{host} rebooted (new boot_id, uptime {}s)", s.uptime_secs);
                self.insert_event(s.ts, host, "reboot", &msg)?;
                alert_msg = Some(msg);
            }
        }

        let latest_json = serde_json::to_string(s).map_err(|e| format!("json: {e}"))?;
        self.conn
            .execute(
                "INSERT INTO host_state (host, online, last_seen, boot_id, latest_json)
                 VALUES (?1, 1, ?2, ?3, ?4)
                 ON CONFLICT(host) DO UPDATE SET
                   online = 1, last_seen = excluded.last_seen,
                   boot_id = excluded.boot_id, latest_json = excluded.latest_json",
                params![host, s.ts, &s.boot_id, latest_json],
            )
            .map_err(|e| format!("upsert host_state: {e}"))?;

        self.conn
            .execute(
                "INSERT INTO heartbeats (ts, host, online) VALUES (?1, ?2, 1)",
                params![s.ts, host],
            )
            .map_err(|e| format!("insert heartbeat: {e}"))?;

        self.conn
            .execute(
                "INSERT INTO samples_raw (
                    ts, host, cpu_pct, mem_pct, mem_used_mb, gpu_pct, vram_pct,
                    cpu_temp_c, gpu_temp_c, gpu_power_w, psi_mem_10, psi_io_10, disk_rw_mbs, net_mbs
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    s.ts,
                    host,
                    s.cpu_pct,
                    mem_pct,
                    s.mem_used_mb,
                    gpu_pct,
                    vram_pct,
                    s.cpu_temp_c,
                    gpu_temp,
                    gpu_power,
                    s.psi_mem_10,
                    s.psi_io_10,
                    disk_rw,
                    net_mbs
                ],
            )
            .map_err(|e| format!("insert raw: {e}"))?;

        Ok(alert_msg)
    }

    pub fn record_down(&mut self, host: &str, ts: i64, err: &str) -> Result<Option<String>, String> {
        let prev: Option<(i64, Option<i64>)> = self
            .conn
            .query_row(
                "SELECT online, last_seen FROM host_state WHERE host = ?1",
                params![host],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| format!("read host_state down: {e}"))?;

        self.conn
            .execute(
                "INSERT INTO heartbeats (ts, host, online) VALUES (?1, ?2, 0)",
                params![ts, host],
            )
            .map_err(|e| format!("insert down hb: {e}"))?;

        let mut alert_msg = None;
        if let Some((was_online, last_seen)) = prev {
            // Mark down & alert only if unreachable for >= 45s (avoids transient 1-poll blips)
            let stale = last_seen.is_none_or(|ls| ts - ls >= 45);
            if was_online == 1 && stale {
                self.conn
                    .execute(
                        "UPDATE host_state SET online = 0 WHERE host = ?1",
                        params![host],
                    )
                    .map_err(|e| format!("mark down: {e}"))?;
                let msg = format!("{host} went offline ({err})");
                self.insert_event(ts, host, "down", &msg)?;
                alert_msg = Some(msg);
            }
        } else {
            self.conn
                .execute(
                    "INSERT INTO host_state (host, online, last_seen) VALUES (?1, 0, NULL)",
                    params![host],
                )
                .map_err(|e| format!("init down host: {e}"))?;
        }
        Ok(alert_msg)
    }

    pub fn insert_event(&self, ts: i64, host: &str, kind: &str, msg: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO events (ts, host, kind, message) VALUES (?1, ?2, ?3, ?4)",
                params![ts, host, kind, msg],
            )
            .map_err(|e| format!("insert event: {e}"))?;
        Ok(())
    }

    /// Rolls up raw samples -> 5m -> 1h and prunes expired high-res data.
    pub fn rollup_and_prune(&self, now: i64) -> Result<(), String> {
        let cutoff_5m = now - 3600; // recompute recent 1h of 5m buckets
        self.conn
            .execute(
                "INSERT OR REPLACE INTO samples_5m (
                    bucket, host, cpu_avg, cpu_max, mem_pct_avg, mem_pct_max, mem_used_mb_max,
                    gpu_avg, gpu_max, vram_pct_avg, vram_pct_max, cpu_temp_max, gpu_temp_max,
                    gpu_power_avg, psi_mem_max, psi_io_max, disk_rw_max, net_mbs_max
                 )
                 SELECT (ts / 300) * 300 AS bucket, host,
                        AVG(cpu_pct), MAX(cpu_pct), AVG(mem_pct), MAX(mem_pct), MAX(mem_used_mb),
                        AVG(gpu_pct), MAX(gpu_pct), AVG(vram_pct), MAX(vram_pct),
                        MAX(cpu_temp_c), MAX(gpu_temp_c), AVG(gpu_power_w),
                        MAX(psi_mem_10), MAX(psi_io_10), MAX(disk_rw_mbs), MAX(net_mbs)
                 FROM samples_raw WHERE ts >= ?1
                 GROUP BY host, bucket",
                params![cutoff_5m],
            )
            .map_err(|e| format!("rollup 5m: {e}"))?;

        let cutoff_1h = now - 86400; // recompute recent 24h of 1h buckets
        self.conn
            .execute(
                "INSERT OR REPLACE INTO samples_1h (
                    bucket, host, cpu_avg, cpu_max, mem_pct_avg, mem_pct_max, mem_used_mb_max,
                    gpu_avg, gpu_max, vram_pct_avg, vram_pct_max, cpu_temp_max, gpu_temp_max,
                    gpu_power_avg, psi_mem_max, psi_io_max, disk_rw_max, net_mbs_max
                 )
                 SELECT (bucket / 3600) * 3600 AS hbucket, host,
                        AVG(cpu_avg), MAX(cpu_max), AVG(mem_pct_avg), MAX(mem_pct_max), MAX(mem_used_mb_max),
                        AVG(gpu_avg), MAX(gpu_max), AVG(vram_pct_avg), MAX(vram_pct_max),
                        MAX(cpu_temp_max), MAX(gpu_temp_max), AVG(gpu_power_avg),
                        MAX(psi_mem_max), MAX(psi_io_max), MAX(disk_rw_max), MAX(net_mbs_max)
                 FROM samples_5m WHERE bucket >= ?1
                 GROUP BY host, hbucket",
                params![cutoff_1h],
            )
            .map_err(|e| format!("rollup 1h: {e}"))?;

        // Prune: raw > 48h, 5m > 30d, heartbeats > 30d (1h kept forever!)
        self.conn
            .execute("DELETE FROM samples_raw WHERE ts < ?1", params![now - 48 * 3600])
            .map_err(|e| format!("prune raw: {e}"))?;
        self.conn
            .execute("DELETE FROM samples_5m WHERE bucket < ?1", params![now - 30 * 86400])
            .map_err(|e| format!("prune 5m: {e}"))?;
        self.conn
            .execute("DELETE FROM heartbeats WHERE ts < ?1", params![now - 30 * 86400])
            .map_err(|e| format!("prune hb: {e}"))?;
        Ok(())
    }

    pub fn host_state(&self, host: &str) -> Result<(bool, Option<i64>, Option<Sample>), String> {
        let row: Option<(i64, Option<i64>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT online, last_seen, latest_json FROM host_state WHERE host = ?1",
                params![host],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| format!("query host_state: {e}"))?;
        let Some((on, ls, raw)) = row else {
            return Ok((false, None, None));
        };
        let sample = raw.and_then(|s| serde_json::from_str::<Sample>(&s).ok());
        Ok((on != 0, ls, sample))
    }

    pub fn uptime_pct(&self, host: &str, since_ts: i64) -> Result<f32, String> {
        let (tot, up): (i64, i64) = self
            .conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(online), 0) FROM heartbeats WHERE host = ?1 AND ts >= ?2",
                params![host, since_ts],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| format!("uptime_pct: {e}"))?;
        if tot == 0 {
            return Ok(100.0);
        }
        Ok(((up as f64 / tot as f64) * 1000.0).round() as f32 / 10.0)
    }

    pub fn series(&self, host: &str, range: &str, now: i64) -> Result<Vec<SeriesPoint>, String> {
        let (table, col, since) = match range {
            "1h" => ("samples_raw", "ts", now - 3600),
            "6h" => ("samples_raw", "ts", now - 6 * 3600),
            "24h" => ("samples_5m", "bucket", now - 86400),
            "7d" => ("samples_5m", "bucket", now - 7 * 86400),
            "30d" => ("samples_1h", "bucket", now - 30 * 86400),
            "1y" | "all" => ("samples_1h", "bucket", now - 365 * 86400),
            _ => ("samples_5m", "bucket", now - 86400),
        };

        let sql = if table == "samples_raw" {
            format!(
                "SELECT {col}, cpu_pct, cpu_pct, mem_pct, mem_pct, mem_used_mb,
                        gpu_pct, gpu_pct, vram_pct, vram_pct, cpu_temp_c, gpu_temp_c,
                        gpu_power_w, psi_mem_10, psi_io_10, disk_rw_mbs, net_mbs
                 FROM samples_raw WHERE host = ?1 AND {col} >= ?2 ORDER BY {col} ASC"
            )
        } else {
            format!(
                "SELECT {col}, cpu_avg, cpu_max, mem_pct_avg, mem_pct_max, mem_used_mb_max,
                        gpu_avg, gpu_max, vram_pct_avg, vram_pct_max, cpu_temp_max, gpu_temp_max,
                        gpu_power_avg, psi_mem_max, psi_io_max, disk_rw_max, net_mbs_max
                 FROM {table} WHERE host = ?1 AND {col} >= ?2 ORDER BY {col} ASC"
            )
        };

        let mut stmt = self.conn.prepare(&sql).map_err(|e| format!("prepare series: {e}"))?;
        let rows = stmt
            .query_map(params![host, since], |r| {
                Ok(SeriesPoint {
                    ts: r.get(0)?,
                    cpu_avg: r.get(1)?,
                    cpu_max: r.get(2)?,
                    mem_pct_avg: r.get(3)?,
                    mem_pct_max: r.get(4)?,
                    mem_used_mb_max: r.get(5)?,
                    gpu_avg: r.get(6)?,
                    gpu_max: r.get(7)?,
                    vram_pct_avg: r.get(8)?,
                    vram_pct_max: r.get(9)?,
                    cpu_temp_max: r.get(10)?,
                    gpu_temp_max: r.get(11)?,
                    gpu_power_avg: r.get(12)?,
                    psi_mem_max: r.get(13)?,
                    psi_io_max: r.get(14)?,
                    disk_rw_max: r.get(15)?,
                    net_mbs_max: r.get(16)?,
                })
            })
            .map_err(|e| format!("query series: {e}"))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| format!("row series: {e}"))?);
        }
        // Fallback to raw if 5m/1h hasn't rolled up yet on a brand-new install
        if out.is_empty() && table != "samples_raw" {
            return self.series(host, "6h", now);
        }
        Ok(out)
    }

    pub fn summary(&self, host: &str, range: &str, now: i64) -> Result<HostSummary, String> {
        let pts = self.series(host, range, now)?;
        let since = match range {
            "1h" => now - 3600,
            "6h" => now - 6 * 3600,
            "24h" => now - 86400,
            "7d" => now - 7 * 86400,
            "30d" => now - 30 * 86400,
            _ => now - 365 * 86400,
        };
        let uptime_pct = self.uptime_pct(host, since)?;
        if pts.is_empty() {
            return Ok(HostSummary {
                host: host.to_owned(),
                range: range.to_owned(),
                samples: 0,
                cpu_avg: 0.0,
                cpu_p95: 0.0,
                cpu_max: 0.0,
                mem_pct_avg: 0.0,
                mem_pct_max: 0.0,
                gpu_avg: None,
                gpu_max: None,
                vram_pct_avg: None,
                vram_pct_max: None,
                cpu_temp_max: None,
                gpu_temp_max: None,
                uptime_pct,
            });
        }
        let n = pts.len() as f32;
        let mut cpus: Vec<f32> = pts.iter().map(|p| p.cpu_max).collect();
        cpus.sort_by(|a, b| a.total_cmp(b));
        let p95_idx = ((cpus.len() as f32 * 0.95) as usize).min(cpus.len() - 1);

        let gpu_vals: Vec<f32> = pts.iter().filter_map(|p| p.gpu_avg).collect();
        let gpu_maxs: Vec<f32> = pts.iter().filter_map(|p| p.gpu_max).collect();
        let vram_vals: Vec<f32> = pts.iter().filter_map(|p| p.vram_pct_avg).collect();
        let vram_maxs: Vec<f32> = pts.iter().filter_map(|p| p.vram_pct_max).collect();

        Ok(HostSummary {
            host: host.to_owned(),
            range: range.to_owned(),
            samples: pts.len(),
            cpu_avg: r1(pts.iter().map(|p| p.cpu_avg).sum::<f32>() / n),
            cpu_p95: r1(cpus[p95_idx]),
            cpu_max: r1(*cpus.last().unwrap_or(&0.0)),
            mem_pct_avg: r1(pts.iter().map(|p| p.mem_pct_avg).sum::<f32>() / n),
            mem_pct_max: r1(pts.iter().map(|p| p.mem_pct_max).fold(0.0f32, f32::max)),
            gpu_avg: (!gpu_vals.is_empty()).then(|| r1(gpu_vals.iter().sum::<f32>() / gpu_vals.len() as f32)),
            gpu_max: gpu_maxs.into_iter().reduce(f32::max).map(r1),
            vram_pct_avg: (!vram_vals.is_empty()).then(|| r1(vram_vals.iter().sum::<f32>() / vram_vals.len() as f32)),
            vram_pct_max: vram_maxs.into_iter().reduce(f32::max).map(r1),
            cpu_temp_max: pts.iter().filter_map(|p| p.cpu_temp_max).reduce(f32::max).map(r1),
            gpu_temp_max: pts.iter().filter_map(|p| p.gpu_temp_max).reduce(f32::max).map(r1),
            uptime_pct,
        })
    }

    pub fn recent_events(&self, limit: usize) -> Result<Vec<HostEvent>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, ts, host, kind, message FROM events ORDER BY id DESC LIMIT ?1")
            .map_err(|e| format!("prepare events: {e}"))?;
        let rows = stmt
            .query_map(params![limit.clamp(1, 200) as i64], |r| {
                Ok(HostEvent {
                    id: r.get(0)?,
                    ts: r.get(1)?,
                    host: r.get(2)?,
                    kind: r.get(3)?,
                    message: r.get(4)?,
                })
            })
            .map_err(|e| format!("query events: {e}"))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| format!("row event: {e}"))?);
        }
        Ok(out)
    }
}

fn r1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::GpuInfo;

    #[test]
    fn records_rollups_and_detects_down_and_reboot() {
        let dir = std::env::temp_dir().join(format!("status-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = Store::open(&dir.join("status.db")).unwrap();

        let make_sample = |ts: i64, boot: &str, cpu: f32, mem: f32| Sample {
            ts,
            host: "water".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            boot_id: boot.into(),
            uptime_secs: 100,
            cpu_cores: 48,
            cpu_pct: cpu,
            load_1m: 2.0,
            psi_cpu_10: Some(0.1),
            psi_mem_10: Some(0.2),
            psi_io_10: Some(0.0),
            mem_used_mb: mem,
            mem_avail_mb: 96000.0 - mem,
            mem_total_mb: 96000.0,
            swap_used_mb: 0.0,
            swap_total_mb: 0.0,
            cpu_temp_c: Some(58.0),
            disk_used_gb: 500.0,
            disk_total_gb: 2000.0,
            disk_read_mbs: 12.0,
            disk_write_mbs: 4.0,
            net_rx_mbs: 1.2,
            net_tx_mbs: 0.5,
            gpu: Some(GpuInfo {
                name: "RX 7900 XTX".into(),
                util_pct: Some(40.0),
                vram_used_mb: Some(8000.0),
                vram_total_mb: Some(24576.0),
                temp_c: Some(52.0),
                power_w: Some(120.0),
            }),
            top_procs: vec![],
        };

        assert!(store.record_sample("water", &make_sample(1000, "b1", 20.0, 48000.0)).unwrap().is_none());
        assert!(store.record_sample("water", &make_sample(1015, "b1", 80.0, 72000.0)).unwrap().is_none());
        // Reboot detection
        let reb = store.record_sample("water", &make_sample(1030, "b2", 10.0, 24000.0)).unwrap();
        assert!(reb.unwrap().contains("rebooted"));
        // Down detection after >= 45s
        assert!(store.record_down("water", 1045, "timeout").unwrap().is_none());
        let dn = store.record_down("water", 1080, "timeout").unwrap();
        assert!(dn.unwrap().contains("offline"));

        store.rollup_and_prune(1080).unwrap();
        let sum = store.summary("water", "24h", 1080).unwrap();
        assert_eq!(sum.cpu_max, 80.0);
        assert!(sum.gpu_max == Some(40.0));
        let _ = fs::remove_dir_all(&dir);
    }
}
