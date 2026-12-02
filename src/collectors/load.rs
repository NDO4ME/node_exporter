use super::{Collector, CollectResult};
use serde_json::json;
use std::fs;

pub struct LoadCollector;

impl Collector for LoadCollector {
    fn name(&self) -> &'static str {
        "load"
    }

    fn collect(&self) -> CollectResult {
        let contents = match fs::read_to_string("/proc/loadavg") {
            Ok(c) => c,
            Err(e) => {
                return CollectResult {
                    value: super::unavailable_value(&format!("read_error: {}", e)),
                    unavailable: vec!["load".to_string()],
                }
            }
        };

        let fields: Vec<&str> = contents.split_whitespace().collect();
        if fields.len() < 5 {
            return CollectResult {
                value: super::unavailable_value("parse_error"),
                unavailable: vec!["load".to_string()],
            };
        }

        let one: f64 = fields[0].parse().unwrap_or(0.0);
        let five: f64 = fields[1].parse().unwrap_or(0.0);
        let fifteen: f64 = fields[2].parse().unwrap_or(0.0);

        let (running, total) = fields[3]
            .split_once('/')
            .map(|(r, t)| (r.parse().unwrap_or(0), t.parse().unwrap_or(0)))
            .unwrap_or((0u64, 0u64));

        CollectResult {
            value: json!({
                "available": true,
                "load1": one,
                "load5": five,
                "load15": fifteen,
                "runnable_tasks": running,
                "total_tasks": total,
            }),
            unavailable: vec![],
        }
    }
}
