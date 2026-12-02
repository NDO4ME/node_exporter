use super::{Collector, CollectResult};
use serde_json::{json, Value};
use std::fs;
use std::thread;
use std::time::Duration;

/// Raw jiffy counters parsed from one `/proc/stat` "cpu*" line.
struct CpuTimes {
    label: String,
    user: u64,
    nice: u64,
    system: u64,
    idle: u64,
    iowait: u64,
    irq: u64,
    softirq: u64,
    steal: u64,
}

impl CpuTimes {
    fn total(&self) -> u64 {
        self.user
            + self.nice
            + self.system
            + self.idle
            + self.iowait
            + self.irq
            + self.softirq
            + self.steal
    }

    fn idle_total(&self) -> u64 {
        self.idle + self.iowait
    }
}

fn parse_line(line: &str) -> Option<CpuTimes> {
    let mut fields = line.split_whitespace();
    let label = fields.next()?.to_string();
    if !label.starts_with("cpu") {
        return None;
    }
    let nums: Vec<u64> = fields.filter_map(|f| f.parse::<u64>().ok()).collect();
    if nums.len() < 4 {
        return None;
    }
    Some(CpuTimes {
        label,
        user: nums[0],
        nice: nums[1],
        system: nums[2],
        idle: nums[3],
        iowait: *nums.get(4).unwrap_or(&0),
        irq: *nums.get(5).unwrap_or(&0),
        softirq: *nums.get(6).unwrap_or(&0),
        steal: *nums.get(7).unwrap_or(&0),
    })
}

fn read_stat() -> Result<Vec<CpuTimes>, String> {
    let contents = fs::read_to_string("/proc/stat")
        .map_err(|e| format!("read_error: {}", e))?;
    let cpus: Vec<CpuTimes> = contents.lines().filter_map(parse_line).collect();
    if cpus.is_empty() {
        return Err("parse_error".to_string());
    }
    Ok(cpus)
}

fn usage_percent(before: &CpuTimes, after: &CpuTimes) -> f64 {
    let total_delta = after.total().saturating_sub(before.total());
    let idle_delta = after.idle_total().saturating_sub(before.idle_total());
    if total_delta == 0 {
        return 0.0;
    }
    let busy_delta = total_delta.saturating_sub(idle_delta);
    (busy_delta as f64 / total_delta as f64) * 100.0
}

pub struct CpuCollector {
    pub sample_interval: Duration,
}

impl Default for CpuCollector {
    fn default() -> Self {
        CpuCollector {
            sample_interval: Duration::from_millis(100),
        }
    }
}

impl Collector for CpuCollector {
    fn name(&self) -> &'static str {
        "cpu"
    }

    fn collect(&self) -> CollectResult {
        let before = match read_stat() {
            Ok(v) => v,
            Err(reason) => {
                return CollectResult {
                    value: super::unavailable_value(&reason),
                    unavailable: vec!["cpu".to_string()],
                }
            }
        };

        thread::sleep(self.sample_interval);

        let after = match read_stat() {
            Ok(v) => v,
            Err(reason) => {
                return CollectResult {
                    value: super::unavailable_value(&reason),
                    unavailable: vec!["cpu".to_string()],
                }
            }
        };

        let mut per_core: Vec<Value> = Vec::new();
        let mut total_percent = 0.0;

        for b in &before {
            if let Some(a) = after.iter().find(|c| c.label == b.label) {
                let pct = usage_percent(b, a);
                if b.label == "cpu" {
                    total_percent = pct;
                } else {
                    per_core.push(json!({
                        "core": b.label,
                        "usage_percent": round2(pct),
                    }));
                }
            }
        }

        CollectResult {
            value: json!({
                "available": true,
                "total_usage_percent": round2(total_percent),
                "core_count": per_core.len(),
                "per_core": per_core,
            }),
            unavailable: vec![],
        }
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
