pub mod cpu;
pub mod disk;
pub mod load;
pub mod mem;

use serde_json::Value;

/// Every collector produces a JSON value plus a list of sub-fields
/// it could not read (permission denied, missing file, parse error).
/// Nothing panics and nothing takes the whole service down — an
/// unreadable metric is simply reported as absent.
pub struct CollectResult {
    pub value: Value,
    pub unavailable: Vec<String>,
}

pub trait Collector {
    /// Short name used in JSON output and in the `unavailable` list, e.g. "cpu".
    #[allow(dead_code)]
    fn name(&self) -> &'static str;
    fn collect(&self) -> CollectResult;
}

pub fn unavailable_value(reason: &str) -> Value {
    serde_json::json!({
        "available": false,
        "reason": reason,
    })
}
