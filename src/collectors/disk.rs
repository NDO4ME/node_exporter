use super::{CollectResult, Collector};
use serde_json::{json, Value};
use std::ffi::CString;
use std::fs;
use std::mem::MaybeUninit;

pub struct DiskCollector;

/// Pseudo/virtual filesystems we don't report usage for — they either
/// have no meaningful capacity or would just add noise.
const SKIP_FSTYPES: &[&str] = &[
    "proc",
    "sysfs",
    "devtmpfs",
    "devpts",
    "tmpfs",
    "cgroup",
    "cgroup2",
    "pstore",
    "bpf",
    "tracefs",
    "debugfs",
    "securityfs",
    "mqueue",
    "hugetlbfs",
    "autofs",
    "overlay",
    "squashfs",
    "fusectl",
    "configfs",
    "binfmt_misc",
    "rpc_pipefs",
    "nsfs",
];

struct MountPoint {
    device: String,
    mount_point: String,
    fstype: String,
}

fn parse_mounts() -> Result<Vec<MountPoint>, String> {
    let contents = fs::read_to_string("/proc/mounts").map_err(|e| format!("read_error: {}", e))?;
    let mut out = Vec::new();
    for line in contents.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 3 {
            continue;
        }
        let fstype = fields[2].to_string();
        if SKIP_FSTYPES.contains(&fstype.as_str()) {
            continue;
        }
        out.push(MountPoint {
            device: fields[0].to_string(),
            mount_point: fields[1].to_string(),
            fstype,
        });
    }
    Ok(out)
}

// libc statvfs field widths differ per target (u32 on 32-bit); the casts are
// no-ops on x86_64 but keep other targets compiling.
#[allow(clippy::unnecessary_cast)]
fn statvfs_usage(path: &str) -> Option<(u64, u64, u64)> {
    let c_path = CString::new(path).ok()?;
    let mut stat: MaybeUninit<libc::statvfs> = MaybeUninit::uninit();
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), stat.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    let stat = unsafe { stat.assume_init() };
    let block_size = stat.f_frsize as u64;
    let total = stat.f_blocks as u64 * block_size;
    let free = stat.f_bfree as u64 * block_size;
    let available = stat.f_bavail as u64 * block_size;
    let used = total.saturating_sub(free);
    Some((total, used, available))
}

fn collect_usage() -> (Vec<Value>, Vec<String>) {
    let mut mounts_json = Vec::new();
    let mut unavailable = Vec::new();

    let mounts = match parse_mounts() {
        Ok(m) => m,
        Err(reason) => {
            unavailable.push("disk.usage".to_string());
            return (
                vec![json!({"available": false, "reason": reason})],
                unavailable,
            );
        }
    };

    for mp in mounts {
        match statvfs_usage(&mp.mount_point) {
            Some((total, used, available)) => {
                if total == 0 {
                    continue;
                }
                let percent = (used as f64 / total as f64) * 100.0;
                mounts_json.push(json!({
                    "available": true,
                    "device": mp.device,
                    "mount_point": mp.mount_point,
                    "fstype": mp.fstype,
                    "total_bytes": total,
                    "used_bytes": used,
                    "available_bytes": available,
                    "used_percent": (percent * 100.0).round() / 100.0,
                }));
            }
            None => {
                mounts_json.push(json!({
                    "available": false,
                    "reason": "permission_denied",
                    "mount_point": mp.mount_point,
                }));
                unavailable.push(format!("disk.usage[{}]", mp.mount_point));
            }
        }
    }

    (mounts_json, unavailable)
}

struct DiskStat {
    device: String,
    reads_completed: u64,
    reads_merged: u64,
    sectors_read: u64,
    read_time_ms: u64,
    writes_completed: u64,
    writes_merged: u64,
    sectors_written: u64,
    write_time_ms: u64,
    io_in_progress: u64,
    io_time_ms: u64,
}

fn parse_diskstats_line(line: &str) -> Option<DiskStat> {
    let f: Vec<&str> = line.split_whitespace().collect();
    if f.len() < 14 {
        return None;
    }
    Some(DiskStat {
        device: f[2].to_string(),
        reads_completed: f[3].parse().ok()?,
        reads_merged: f[4].parse().ok()?,
        sectors_read: f[5].parse().ok()?,
        read_time_ms: f[6].parse().ok()?,
        writes_completed: f[7].parse().ok()?,
        writes_merged: f[8].parse().ok()?,
        sectors_written: f[9].parse().ok()?,
        write_time_ms: f[10].parse().ok()?,
        io_in_progress: f[11].parse().ok()?,
        io_time_ms: f[12].parse().ok()?,
    })
}

fn collect_io() -> (Value, Vec<String>) {
    let contents = match fs::read_to_string("/proc/diskstats") {
        Ok(c) => c,
        Err(e) => {
            return (
                super::unavailable_value(&format!("read_error: {}", e)),
                vec!["disk.io".to_string()],
            )
        }
    };

    let devices: Vec<Value> = contents
        .lines()
        .filter_map(parse_diskstats_line)
        // Skip loop/ram pseudo devices and partitions to keep output compact;
        // whole disks (sda, nvme0n1, vda, ...) already cover real I/O.
        .filter(|d| !d.device.starts_with("loop") && !d.device.starts_with("ram"))
        .map(|d| {
            json!({
                "device": d.device,
                "reads_completed": d.reads_completed,
                "reads_merged": d.reads_merged,
                "sectors_read": d.sectors_read,
                "read_time_ms": d.read_time_ms,
                "writes_completed": d.writes_completed,
                "writes_merged": d.writes_merged,
                "sectors_written": d.sectors_written,
                "write_time_ms": d.write_time_ms,
                "io_in_progress": d.io_in_progress,
                "io_time_ms": d.io_time_ms,
            })
        })
        .collect();

    (
        json!({
            "available": true,
            "devices": devices,
        }),
        vec![],
    )
}

impl Collector for DiskCollector {
    fn name(&self) -> &'static str {
        "disk"
    }

    fn collect(&self) -> CollectResult {
        let (mounts, mut unavailable) = collect_usage();
        let (io, io_unavailable) = collect_io();
        unavailable.extend(io_unavailable);

        CollectResult {
            value: json!({
                "available": true,
                "usage": mounts,
                "io": io,
            }),
            unavailable,
        }
    }
}
