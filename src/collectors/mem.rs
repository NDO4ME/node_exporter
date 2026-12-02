use super::{Collector, CollectResult};
use serde_json::json;
use std::collections::HashMap;
use std::fs;

pub struct MemCollector;

fn parse_meminfo(contents: &str) -> HashMap<String, u64> {
    let mut map = HashMap::new();
    for line in contents.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let value_kb = rest
            .trim()
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        map.insert(key.trim().to_string(), value_kb);
    }
    map
}

impl Collector for MemCollector {
    fn name(&self) -> &'static str {
        "memory"
    }

    fn collect(&self) -> CollectResult {
        let contents = match fs::read_to_string("/proc/meminfo") {
            Ok(c) => c,
            Err(e) => {
                return CollectResult {
                    value: super::unavailable_value(&format!("read_error: {}", e)),
                    unavailable: vec!["memory".to_string()],
                }
            }
        };

        let m = parse_meminfo(&contents);
        let get = |k: &str| *m.get(k).unwrap_or(&0);

        let total_kb = get("MemTotal");
        let free_kb = get("MemFree");
        let available_kb = if m.contains_key("MemAvailable") {
            get("MemAvailable")
        } else {
            free_kb
        };
        let buffers_kb = get("Buffers");
        let cached_kb = get("Cached");
        let swap_total_kb = get("SwapTotal");
        let swap_free_kb = get("SwapFree");
        let used_kb = total_kb.saturating_sub(available_kb);

        CollectResult {
            value: json!({
                "available": true,
                "total_kb": total_kb,
                "used_kb": used_kb,
                "free_kb": free_kb,
                "available_kb": available_kb,
                "buffers_kb": buffers_kb,
                "cached_kb": cached_kb,
                "swap_total_kb": swap_total_kb,
                "swap_used_kb": swap_total_kb.saturating_sub(swap_free_kb),
                "swap_free_kb": swap_free_kb,
            }),
            unavailable: vec![],
        }
    }
}
