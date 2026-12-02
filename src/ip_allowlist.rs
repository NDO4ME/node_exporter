use crate::config::Config;
use std::net::IpAddr;

/// Returns true if the peer is allowed to talk to us at all.
/// This is checked immediately after `accept()`, before a single byte
/// of the HTTP request is read — a rejected peer just gets its socket
/// dropped, which is as cheap as this server can make a rejection.
pub fn is_peer_allowed(cfg: &Config, peer_ip: &IpAddr) -> bool {
    cfg.is_allowed(peer_ip)
}

/// Optional hook for a future auth header check (e.g. a bearer token).
/// Not required today per spec (IP allowlist is sufficient), but kept
/// as an explicit extension point rather than bolted on later.
#[allow(dead_code)]
pub fn check_auth_header(_header_value: Option<&str>) -> bool {
    true
}
