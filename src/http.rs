use crate::collectors::{
    cpu::CpuCollector, disk::DiskCollector, load::LoadCollector, mem::MemCollector, Collector,
};
use crate::config::Config;
use crate::ip_allowlist;
use crate::logging::{log, LogLevel};
use serde_json::json;
use std::io::{Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Hard cap on concurrent handler threads. Excess connections are dropped
/// immediately, so memory and thread usage stay bounded no matter what an
/// allowlisted peer does.
const MAX_CONNECTIONS: usize = 64;

/// Handlers only parse a short request and serialize JSON; a small stack is
/// plenty and keeps per-connection memory low.
const HANDLER_STACK_BYTES: usize = 256 * 1024;

/// Back-off after a failed `accept()` (e.g. EMFILE) so the loop cannot spin.
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(100);

static ACTIVE_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

struct ConnectionSlot;

impl ConnectionSlot {
    fn acquire() -> Option<ConnectionSlot> {
        if ACTIVE_CONNECTIONS.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(ConnectionSlot)
    }
}

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Applied to every accepted connection. Without this, a client that opens
/// a socket and never sends data (or trickles it in) would block its
/// handler thread in `read()`/`write()` forever — accumulating threads,
/// stacks, and file descriptors indefinitely under a slow/idle-connection
/// flood. This bounds the worst case to one timeout period per stalled peer.
const IO_TIMEOUT: Duration = Duration::from_secs(5);

pub fn serve(cfg: Arc<Config>) -> std::io::Result<()> {
    let addr = format!("{}:{}", cfg.bind_address, cfg.port);
    let listener = TcpListener::bind(&addr)?;
    log(&cfg, LogLevel::Info, &format!("listening on {}", addr));
    log(
        &cfg,
        LogLevel::Info,
        &format!("allowed_ips={:?}", cfg.allowed_ips_raw),
    );

    for stream in listener.incoming() {
        let stream = match stream {
            Ok(s) => s,
            Err(e) => {
                log(&cfg, LogLevel::Error, &format!("accept_error: {}", e));
                thread::sleep(ACCEPT_ERROR_BACKOFF);
                continue;
            }
        };

        let peer_ip = stream.peer_addr().ok().map(|a| a.ip());

        if let Some(ip) = peer_ip {
            if !ip_allowlist::is_peer_allowed(&cfg, &ip) {
                log(
                    &cfg,
                    LogLevel::Info,
                    &format!("rejected connection from {} (not allowlisted)", ip),
                );
                // Drop the socket immediately without reading/writing anything —
                // cheaper than parsing the request just to send a 403.
                drop(stream);
                continue;
            }
        }

        let Some(slot) = ConnectionSlot::acquire() else {
            log(
                &cfg,
                LogLevel::Error,
                "connection limit reached, dropping connection",
            );
            continue;
        };

        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

        let handler_cfg = Arc::clone(&cfg);
        let spawned = thread::Builder::new()
            .stack_size(HANDLER_STACK_BYTES)
            .spawn(move || {
                let _slot = slot;
                if let Err(e) = handle_connection(stream, &handler_cfg) {
                    log(
                        &handler_cfg,
                        LogLevel::Error,
                        &format!("connection_error: {}", e),
                    );
                }
            });
        if let Err(e) = spawned {
            log(&cfg, LogLevel::Error, &format!("thread_spawn_error: {}", e));
        }
    }

    Ok(())
}

struct Request {
    method: String,
    path: String,
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<Option<Request>> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];

    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 64 * 1024 {
            break;
        }
    }

    if buf.is_empty() {
        return Ok(None);
    }

    let text = String::from_utf8_lossy(&buf);
    let Some(line) = text.lines().next() else {
        return Ok(None);
    };
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();

    Ok(Some(Request { method, path }))
}

fn write_response(stream: &mut TcpStream, status: &str, body: &str) -> std::io::Result<()> {
    let response = format!(
        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        body.len(),
        body
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn handle_connection(mut stream: TcpStream, cfg: &Config) -> std::io::Result<()> {
    let peer_ip: IpAddr = stream
        .peer_addr()
        .map(|a| a.ip())
        .unwrap_or_else(|_| "0.0.0.0".parse().unwrap());

    let req = match read_request(&mut stream)? {
        Some(r) => r,
        None => return Ok(()),
    };

    log(
        cfg,
        LogLevel::Debug,
        &format!("{} {} {}", peer_ip, req.method, req.path),
    );

    if req.method != "GET" {
        return write_response(
            &mut stream,
            "405 Method Not Allowed",
            "{\"error\":\"method_not_allowed\"}",
        );
    }

    match req.path.as_str() {
        "/health" => write_response(&mut stream, "200 OK", "{\"status\":\"ok\"}"),
        "/metrics" => {
            let body = full_metrics_json();
            write_response(&mut stream, "200 OK", &body.to_string())
        }
        "/metrics/cpu" => {
            let r = CpuCollector::default().collect();
            write_response(&mut stream, "200 OK", &r.value.to_string())
        }
        "/metrics/mem" => {
            let r = MemCollector.collect();
            write_response(&mut stream, "200 OK", &r.value.to_string())
        }
        "/metrics/disk" => {
            let r = DiskCollector.collect();
            write_response(&mut stream, "200 OK", &r.value.to_string())
        }
        "/metrics/load" => {
            let r = LoadCollector.collect();
            write_response(&mut stream, "200 OK", &r.value.to_string())
        }
        _ => write_response(&mut stream, "404 Not Found", "{\"error\":\"not_found\"}"),
    }
}

fn full_metrics_json() -> serde_json::Value {
    let mut unavailable = Vec::new();

    let cpu = CpuCollector::default().collect();
    unavailable.extend(cpu.unavailable);
    let mem = MemCollector.collect();
    unavailable.extend(mem.unavailable);
    let disk = DiskCollector.collect();
    unavailable.extend(disk.unavailable);
    let load = LoadCollector.collect();
    unavailable.extend(load.unavailable);

    json!({
        "version": 1,
        "timestamp": now_unix(),
        "cpu": cpu.value,
        "memory": mem.value,
        "disk": disk.value,
        "load": load.value,
        "unavailable": unavailable,
    })
}
