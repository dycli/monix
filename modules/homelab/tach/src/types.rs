use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopProc {
    pub pid: i32,
    pub name: String,
    pub cpu_pct: f32,
    pub mem_mb: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GpuInfo {
    pub name: String,
    pub util_pct: Option<f32>,
    pub vram_used_mb: Option<f32>,
    pub vram_total_mb: Option<f32>,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sample {
    pub ts: i64,
    pub host: String,
    pub os: String,
    pub arch: String,
    pub boot_id: String,
    pub uptime_secs: u64,
    pub cpu_cores: u32,
    pub cpu_pct: f32,
    pub load_1m: f32,
    pub psi_cpu_10: Option<f32>,
    pub psi_mem_10: Option<f32>,
    pub psi_io_10: Option<f32>,
    pub mem_used_mb: f32,
    pub mem_avail_mb: f32,
    pub mem_total_mb: f32,
    pub swap_used_mb: f32,
    pub swap_total_mb: f32,
    pub cpu_temp_c: Option<f32>,
    pub disk_used_gb: f32,
    pub disk_total_gb: f32,
    pub disk_read_mbs: f32,
    pub disk_write_mbs: f32,
    pub net_rx_mbs: f32,
    pub net_tx_mbs: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<GpuInfo>,
    #[serde(default)]
    pub top_procs: Vec<TopProc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostTarget {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostOverview {
    pub name: String,
    pub url: String,
    pub online: bool,
    pub last_seen: Option<i64>,
    pub uptime_24h_pct: f32,
    pub uptime_30d_pct: f32,
    pub latest: Option<Sample>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesPoint {
    pub ts: i64,
    pub cpu_avg: f32,
    pub cpu_max: f32,
    pub mem_pct_avg: f32,
    pub mem_pct_max: f32,
    pub mem_used_mb_max: f32,
    pub gpu_avg: Option<f32>,
    pub gpu_max: Option<f32>,
    pub vram_pct_avg: Option<f32>,
    pub vram_pct_max: Option<f32>,
    pub cpu_temp_max: Option<f32>,
    pub gpu_temp_max: Option<f32>,
    pub gpu_power_avg: Option<f32>,
    pub psi_mem_max: Option<f32>,
    pub psi_io_max: Option<f32>,
    pub disk_rw_max: f32,
    pub net_mbs_max: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostEvent {
    pub id: i64,
    pub ts: i64,
    pub host: String,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostSummary {
    pub host: String,
    pub range: String,
    pub samples: usize,
    pub cpu_avg: f32,
    pub cpu_p95: f32,
    pub cpu_max: f32,
    pub mem_pct_avg: f32,
    pub mem_pct_max: f32,
    pub gpu_avg: Option<f32>,
    pub gpu_max: Option<f32>,
    pub vram_pct_avg: Option<f32>,
    pub vram_pct_max: Option<f32>,
    pub cpu_temp_max: Option<f32>,
    pub gpu_temp_max: Option<f32>,
    pub uptime_pct: f32,
}
