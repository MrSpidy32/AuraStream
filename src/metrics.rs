use crate::db::MetaDb;
use crate::utils::read_proc_mem_mib;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

const HISTORY_LEN: usize = 60;
const SMOOTH_WINDOW: usize = 3;

#[derive(Clone, Debug, Default)]
pub struct BandwidthSnapshot {
    pub current_bytes_per_sec: f64,
    pub current_mib_s: f64,
    pub current_mbps: f64,
    pub instant_mbps: f64,
    pub peak_mbps: f64,
    pub total_bytes_served: u64,
    pub total_requests: u64,
    pub completed_requests: u64,
    pub aborted_requests: u64,
    pub rss_mib: f64,
    pub peak_rss_mib: f64,
    pub total_files: u64,
    pub total_users: u64,
    pub bandwidth_history_mbps: Vec<f64>,
    pub rss_history_mib: Vec<f64>,
}

struct History {
    bw_mbps: VecDeque<f64>,
    recent_bps: VecDeque<f64>,
    rss_mib: VecDeque<f64>,
    current_bps: f64,
    instant_bps: f64,
    peak_mbps: f64,
    latest_rss_mib: f64,
    latest_peak_rss_mib: f64,
    total_files: u64,
    total_users: u64,
}

pub struct Metrics {
    bytes_total: AtomicU64,
    total_requests: AtomicU64,
    completed_requests: AtomicU64,
    aborted_requests: AtomicU64,
    history: RwLock<History>,
}

impl Metrics {
    pub fn new() -> Arc<Self> {
        let (rss, peak) = read_proc_mem_mib();
        let rounded_rss = (rss * 10.0).round() / 10.0;
        let rounded_peak = (peak * 10.0).round() / 10.0;
        let mut rss_mib = VecDeque::with_capacity(HISTORY_LEN);
        rss_mib.push_back(rounded_rss);
        let mut bw_mbps = VecDeque::with_capacity(HISTORY_LEN);
        bw_mbps.push_back(0.0);
        Arc::new(Self {
            bytes_total: AtomicU64::new(0),
            total_requests: AtomicU64::new(0),
            completed_requests: AtomicU64::new(0),
            aborted_requests: AtomicU64::new(0),
            history: RwLock::new(History {
                bw_mbps,
                recent_bps: VecDeque::with_capacity(SMOOTH_WINDOW),
                rss_mib,
                current_bps: 0.0,
                instant_bps: 0.0,
                peak_mbps: 0.0,
                latest_rss_mib: rounded_rss,
                latest_peak_rss_mib: rounded_peak,
                total_files: 0,
                total_users: 0,
            }),
        })
    }

    pub fn add_bytes(&self, n: usize) {
        self.bytes_total.fetch_add(n as u64, Ordering::Relaxed);
    }

    pub fn inc_request(&self) {
        self.total_requests.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_completed(&self) {
        self.completed_requests.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_aborted(&self) {
        self.aborted_requests.fetch_add(1, Ordering::Relaxed);
    }

    pub fn spawn_sampler(self: &Arc<Self>) {
        self.spawn_sampler_with_db(None);
    }

    pub fn spawn_sampler_with_db(self: &Arc<Self>, db: Option<MetaDb>) {
        let metrics = self.clone();
        if let Some(ref d) = db {
            let f = d.total_files().unwrap_or(0);
            let u = d.total_users().unwrap_or(0);
            if let Ok(mut h) = metrics.history.write() {
                h.total_files = f;
                h.total_users = u;
            }
        }
        tokio::spawn(async move {
            let mut prev_bytes = metrics.bytes_total.load(Ordering::Relaxed);
            let mut prev_time = Instant::now();
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            let mut ticks = 0u64;
            loop {
                tick.tick().await;
                ticks += 1;
                let now = Instant::now();
                let dt = now.duration_since(prev_time).as_secs_f64();
                let cur_bytes = metrics.bytes_total.load(Ordering::Relaxed);
                let delta = cur_bytes.saturating_sub(prev_bytes);
                prev_bytes = cur_bytes;
                prev_time = now;

                if dt <= 0.0 {
                    continue;
                }
                let bps = delta as f64 / dt;
                let (rss, peak) = read_proc_mem_mib();
                let rounded_rss = (rss * 10.0).round() / 10.0;
                let rounded_peak = (peak * 10.0).round() / 10.0;

                // Refresh DB counts every 3s off the HTTP hot path so /status never blocks on redb.
                let db_counts = if ticks % 3 == 0 {
                    if let Some(d) = db.clone() {
                        tokio::task::spawn_blocking(move || {
                            (d.total_files().ok(), d.total_users().ok())
                        })
                        .await
                        .ok()
                    } else {
                        None
                    }
                } else {
                    None
                };

                if let Ok(mut h) = metrics.history.write() {
                    h.instant_bps = bps;
                    h.latest_rss_mib = rounded_rss;
                    h.latest_peak_rss_mib = rounded_peak;
                    if let Some((Some(f), Some(u))) = db_counts {
                        h.total_files = f;
                        h.total_users = u;
                    }
                    if h.recent_bps.len() >= SMOOTH_WINDOW {
                        h.recent_bps.pop_front();
                    }
                    h.recent_bps.push_back(bps);
                    let avg_bps =
                        h.recent_bps.iter().sum::<f64>() / h.recent_bps.len().max(1) as f64;
                    h.current_bps = avg_bps;
                    let mbps = avg_bps * 8.0 / 1_000_000.0;
                    let rounded_mbps = (mbps * 100.0).round() / 100.0;
                    if mbps > h.peak_mbps {
                        h.peak_mbps = mbps;
                    }
                    if h.bw_mbps.len() >= HISTORY_LEN {
                        h.bw_mbps.pop_front();
                    }
                    h.bw_mbps.push_back(rounded_mbps);
                    if h.rss_mib.len() >= HISTORY_LEN {
                        h.rss_mib.pop_front();
                    }
                    h.rss_mib.push_back(rounded_rss);
                }
            }
        });
    }

    pub fn snapshot(&self) -> BandwidthSnapshot {
        let total_bytes_served = self.bytes_total.load(Ordering::Relaxed);
        let total_requests = self.total_requests.load(Ordering::Relaxed);
        let completed_requests = self.completed_requests.load(Ordering::Relaxed);
        let aborted_requests = self.aborted_requests.load(Ordering::Relaxed);
        if let Ok(h) = self.history.read() {
            let current_mib_s = h.current_bps / (1024.0 * 1024.0);
            let current_mbps = h.current_bps * 8.0 / 1_000_000.0;
            let instant_mbps = h.instant_bps * 8.0 / 1_000_000.0;
            BandwidthSnapshot {
                current_bytes_per_sec: (h.current_bps * 10.0).round() / 10.0,
                current_mib_s: (current_mib_s * 100.0).round() / 100.0,
                current_mbps: (current_mbps * 100.0).round() / 100.0,
                instant_mbps: (instant_mbps * 100.0).round() / 100.0,
                peak_mbps: (h.peak_mbps * 100.0).round() / 100.0,
                total_bytes_served,
                total_requests,
                completed_requests,
                aborted_requests,
                rss_mib: h.latest_rss_mib,
                peak_rss_mib: h.latest_peak_rss_mib,
                total_files: h.total_files,
                total_users: h.total_users,
                bandwidth_history_mbps: h.bw_mbps.iter().copied().collect(),
                rss_history_mib: h.rss_mib.iter().copied().collect(),
            }
        } else {
            BandwidthSnapshot {
                total_bytes_served,
                total_requests,
                completed_requests,
                aborted_requests,
                ..Default::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_bytes_and_request_counters() {
        let m = Metrics::new();
        m.inc_request();
        m.inc_request();
        m.add_bytes(2 * 1024 * 1024);
        m.inc_completed();
        m.inc_aborted();
        let snap = m.snapshot();
        assert_eq!(snap.total_bytes_served, 2 * 1024 * 1024);
        assert_eq!(snap.total_requests, 2);
        assert_eq!(snap.completed_requests, 1);
        assert_eq!(snap.aborted_requests, 1);
        assert!(!snap.bandwidth_history_mbps.is_empty());
        assert!(!snap.rss_history_mib.is_empty());
    }
}
