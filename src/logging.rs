use crate::config::Config;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(PartialEq, PartialOrd, Eq, Ord, Debug, Clone, Copy)]
pub enum LogLevel {
    Debug = 0,
    Info = 1,
    Error = 2,
}

impl LogLevel {
    fn from_str(s: &str) -> LogLevel {
        match s.to_lowercase().as_str() {
            "debug" => LogLevel::Debug,
            "error" => LogLevel::Error,
            _ => LogLevel::Info,
        }
    }

    fn as_str(&self) -> &'static str {
        match self {
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Error => "ERROR",
        }
    }
}

/// Single-line log format, easy to grep/parse from journald:
/// `2026-09-08T12:00:00Z [INFO] message`
pub fn log(cfg: &Config, level: LogLevel, msg: &str) {
    let min_level = LogLevel::from_str(&cfg.log_level);
    if level < min_level {
        return;
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    println!("{} [{}] {}", secs, level.as_str(), msg);
}

/// For use before a Config exists yet (e.g. during install/bootstrap).
pub fn log_raw(level: LogLevel, msg: &str) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    println!("{} [{}] {}", secs, level.as_str(), msg);
}
