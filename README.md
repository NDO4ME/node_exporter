# rmetrics

[![CI](https://github.com/NDO4ME/node_exporter/actions/workflows/ci.yml/badge.svg)](https://github.com/NDO4ME/node_exporter/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/NDO4ME/node_exporter)](https://github.com/NDO4ME/node_exporter/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A tiny, stateless alternative to `node_exporter`. `rmetrics` reads `/proc` and
`/sys` fresh on every HTTP request — no scrape loop, no cache, no history —
and returns CPU, memory, disk, and load metrics as JSON. It ships as a single
static binary with no runtime dependencies.

## Why

- **Stateless.** Every request re-reads `/proc`/`/sys` and computes the
  answer on the spot. CPU usage is derived from two quick reads taken a few
  milliseconds apart *within the same request* — nothing is cached or
  polled in the background.
- **Zero idle overhead.** No timers, no scrape interval, no background
  thread. Idle CPU usage is effectively zero; RSS sits around half a
  megabyte.
- **Single static binary.** Built for `x86_64-unknown-linux-musl`, no libc,
  no dynamic linking, no runtime dependency to install.
- **Root optional.** Runs as root or as an unprivileged user. Metrics that
  need elevated access degrade gracefully — `{"available": false, "reason":
  "permission_denied"}` — instead of crashing the process.
- **IPv4-only, allowlist-gated.** No auth tokens, no TLS termination baked
  in: access control is a plain IP/CIDR allowlist, checked immediately after
  `accept()` before a single byte of the HTTP request is parsed.

## Install

Download the latest static binary from the
[releases page](https://github.com/NDO4ME/node_exporter/releases/latest) and
verify it against `SHA256SUMS`:

```bash
VERSION=v1.0.1
BASE=https://github.com/NDO4ME/node_exporter/releases/download/$VERSION
curl -fsSLO $BASE/rmetrics-$VERSION-x86_64-unknown-linux-musl
curl -fsSLO $BASE/SHA256SUMS
sha256sum --ignore-missing -c SHA256SUMS
chmod +x rmetrics-$VERSION-x86_64-unknown-linux-musl
```

Running the binary as root, when it isn't installed yet, bootstraps itself:

```bash
sudo ./rmetrics
```

This will:

1. Copy the binary to `/opt/rmetrics/rmetrics`.
2. Write a default `/opt/rmetrics/config.toml` if one doesn't already exist.
3. Create an unprivileged, dedicated system user (`rmetrics`) — the service
   itself never runs as root, only the installer does.
4. Write and enable a systemd unit (`/etc/systemd/system/rmetrics.service`).
5. Start the service.

If it's already installed (unit file + `/opt/rmetrics` present), the install
steps are skipped and the binary just runs the service — this is what
systemd does on every `ExecStart`.

Running without root and without an existing install just runs the server in
the foreground, using `./config.toml` if present or built-in defaults
otherwise. Nothing system-wide is touched — useful for local development.

### CLI flags

```
--install        Install as a systemd service (requires root).
--install-only   Same as --install, but does not enable/start the service.
--no-start       Modifier for --install: skip enabling/starting the service.
--update         Upgrade an existing installation in place (requires root):
                  replaces the binary, refreshes the unit file, restarts the
                  service. config.toml is left untouched.
--uninstall      Stop, disable, and remove the service, its files, and the
                  dedicated user (requires root).
--config <path>  Run against an explicit config file, bypassing install
                  detection. Useful for testing alongside an already
                  installed instance.
-h, --help       Show help.
```

### Updating

```bash
sudo ./rmetrics --update
```

### Uninstalling

```bash
sudo ./rmetrics --uninstall
```

## Configuration (`config.toml`)

```toml
port = 9100
bind_address = "0.0.0.0"
log_level = "info"
allowed_ips = ["127.0.0.1"]
```

- `allowed_ips` accepts single IPv4 addresses (`"10.0.0.5"`) or CIDR ranges
  (`"192.168.1.0/24"`). Connections from anywhere else are dropped at the
  socket level before the HTTP request is even read.
- The service is IPv4-only by design — a dual-stack listener would report
  IPv4 peers as IPv4-mapped IPv6 addresses (`::ffff:127.0.0.1`), which would
  silently fail to match an IPv4 allowlist. `bind_address` values that
  aren't valid IPv4 are rejected at startup with a clear error instead.
- No rate limiting: the allowlist is assumed to cover a small, trusted set
  of clients, so that layer is intentionally left out.
- `LOG_LEVEL` (env var: `debug`/`info`/`error`) overrides `log_level` from
  the config file.

When installed, the config is always read from `/opt/rmetrics/config.toml`.

## Endpoints

| Endpoint            | Description                            |
|---------------------|------------------------------------------|
| `GET /health`        | Liveness check                          |
| `GET /metrics`       | All metrics in one JSON document        |
| `GET /metrics/cpu`   | Total + per-core CPU usage               |
| `GET /metrics/mem`   | RAM / swap usage                         |
| `GET /metrics/disk`  | Per-mount disk usage + disk I/O counters |
| `GET /metrics/load`  | 1 / 5 / 15 minute load average            |

### `/metrics` response shape

```json
{
  "version": 1,
  "timestamp": 1788887754,
  "cpu": { "available": true, "total_usage_percent": 6.33, "core_count": 8, "per_core": [...] },
  "memory": { "available": true, "total_kb": 6901852, "used_kb": 4097860, ... },
  "disk": { "available": true, "usage": [...], "io": { "available": true, "devices": [...] } },
  "load": { "available": true, "load1": 2.67, "load5": 1.38, "load15": 0.87, ... },
  "unavailable": []
}
```

A field that can't be read (missing permissions, missing file, parse
failure) is reported as `{"available": false, "reason": "..."}` and its name
is added to the top-level `unavailable` list. The service never crashes
because one metric is inaccessible.

### Example

```bash
$ curl -s http://127.0.0.1:9100/metrics/load
{"available":true,"load1":2.46,"load15":0.93,"load5":1.48,"runnable_tasks":4,"total_tasks":1306}

$ curl -s http://127.0.0.1:9100/health
{"status":"ok"}
```

## Building from source

```bash
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
```

Output: `target/x86_64-unknown-linux-musl/release/rmetrics` — a static,
stripped, ~600KB binary with no dynamic dependencies (`ldd` reports
"statically linked").

## Logging

Single-line, grep-friendly log format to stdout:

```
1788887754 [INFO] listening on 0.0.0.0:9100
```

Follow it under systemd with `journalctl -u rmetrics`. The service never
sends logs anywhere else.

## License

MIT — see [LICENSE](LICENSE).
