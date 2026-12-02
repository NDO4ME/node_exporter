use crate::logging::{log_raw, LogLevel};
use std::fs;
use std::net::{IpAddr, Ipv4Addr};

/// This service is deliberately IPv4-only: the listener binds an IPv4
/// address and every allowlist rule is an IPv4 address or CIDR. Keeping
/// a single address family removes the classic footgun where a dual-stack
/// listener reports IPv4 peers as IPv4-mapped IPv6 (`::ffff:127.0.0.1`)
/// and an `allowed_ips = ["127.0.0.1"]` rule then silently matches nothing.
///
/// A single allowlist entry: either an exact IPv4 address or a CIDR range.
#[derive(Debug, Clone)]
pub enum IpRule {
    Exact(Ipv4Addr),
    Cidr { network: Ipv4Addr, prefix: u8 },
}

impl IpRule {
    pub fn matches(&self, addr: &Ipv4Addr) -> bool {
        match self {
            IpRule::Exact(ip) => ip == addr,
            IpRule::Cidr { network, prefix } => cidr_contains(network, *prefix, addr),
        }
    }
}

fn cidr_contains(network: &Ipv4Addr, prefix: u8, addr: &Ipv4Addr) -> bool {
    if prefix > 32 {
        return false;
    }
    let mask: u32 = if prefix == 0 {
        0
    } else {
        !0u32 << (32 - prefix)
    };
    let net_bits = u32::from_be_bytes(network.octets()) & mask;
    let addr_bits = u32::from_be_bytes(addr.octets()) & mask;
    net_bits == addr_bits
}

fn parse_ip_rule(raw: &str) -> Option<IpRule> {
    let raw = raw.trim();
    if let Some((ip_part, prefix_part)) = raw.split_once('/') {
        let network: Ipv4Addr = ip_part.trim().parse().ok()?;
        let prefix: u8 = prefix_part.trim().parse().ok()?;
        if prefix > 32 {
            return None;
        }
        Some(IpRule::Cidr { network, prefix })
    } else {
        let ip: Ipv4Addr = raw.parse().ok()?;
        Some(IpRule::Exact(ip))
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub bind_address: String,
    pub log_level: String,
    pub allowed_ips: Vec<IpRule>,
    pub allowed_ips_raw: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            port: 9100,
            bind_address: "0.0.0.0".to_string(),
            log_level: "info".to_string(),
            allowed_ips: vec![IpRule::Exact(Ipv4Addr::LOCALHOST)],
            allowed_ips_raw: vec!["127.0.0.1".to_string()],
        }
    }
}

/// Very small line-oriented TOML subset parser: supports
///   key = "string"
///   key = 1234
///   key = ["a", "b", "c"]
/// and `#` comments. Sufficient for our flat config schema; we
/// deliberately avoid pulling in a full TOML crate to keep the
/// dependency tree (and binary) minimal.
fn parse_simple_toml(contents: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut pending_key: Option<String> = None;
    let mut pending_value = String::new();

    for raw_line in contents.lines() {
        let line = strip_comment(raw_line).trim().to_string();
        if line.is_empty() && pending_key.is_none() {
            continue;
        }

        if let Some(key) = pending_key.clone() {
            pending_value.push(' ');
            pending_value.push_str(&line);
            if pending_value.trim_end().ends_with(']') {
                out.push((key, pending_value.trim().to_string()));
                pending_key = None;
                pending_value.clear();
            }
            continue;
        }

        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_string();
        let value = value.trim().to_string();

        if value.starts_with('[') && !value.trim_end().ends_with(']') {
            pending_key = Some(key);
            pending_value = value;
            continue;
        }

        out.push((key, value));
    }

    out
}

fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    for (i, ch) in line.char_indices() {
        match ch {
            '"' => in_string = !in_string,
            '#' if !in_string => return &line[..i],
            _ => {}
        }
    }
    line
}

fn parse_string_value(raw: &str) -> String {
    let raw = raw.trim();
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        raw[1..raw.len() - 1].to_string()
    } else {
        raw.to_string()
    }
}

fn parse_array_value(raw: &str) -> Vec<String> {
    let raw = raw.trim();
    let inner = raw
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or("");
    inner
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(parse_string_value)
        .collect()
}

impl Config {
    pub fn load(path: &str) -> Config {
        let mut cfg = Config::default();
        let contents = match fs::read_to_string(path) {
            Ok(c) => c,
            Err(_) => return cfg,
        };

        for (key, raw_value) in parse_simple_toml(&contents) {
            match key.as_str() {
                "port" => {
                    if let Ok(p) = raw_value.trim().parse::<u16>() {
                        cfg.port = p;
                    }
                }
                "bind_address" => cfg.bind_address = parse_string_value(&raw_value),
                "log_level" => cfg.log_level = parse_string_value(&raw_value),
                "allowed_ips" => {
                    let entries = parse_array_value(&raw_value);
                    let mut rules = Vec::new();
                    let mut accepted = Vec::new();
                    for e in &entries {
                        match parse_ip_rule(e) {
                            Some(rule) => {
                                rules.push(rule);
                                accepted.push(e.clone());
                            }
                            None => log_raw(
                                LogLevel::Error,
                                &format!(
                                    "ignoring invalid allowed_ips entry {:?} (IPv4 address or CIDR expected)",
                                    e
                                ),
                            ),
                        }
                    }
                    if !rules.is_empty() {
                        cfg.allowed_ips = rules;
                        cfg.allowed_ips_raw = accepted;
                    }
                }
                _ => {}
            }
        }

        cfg
    }

    /// IPv4-only by design. A peer address can only be IPv6 here if the
    /// listener were dual-stack, which `validated_bind_address` prevents;
    /// such a peer is rejected rather than silently half-matched.
    pub fn is_allowed(&self, addr: &IpAddr) -> bool {
        let IpAddr::V4(v4) = addr else {
            return false;
        };
        self.allowed_ips.iter().any(|rule| rule.matches(v4))
    }

    /// The service binds IPv4 only; a non-IPv4 `bind_address` is a config
    /// error we surface loudly at startup instead of booting into a listener
    /// whose peers can never match an IPv4 allowlist.
    pub fn validated_bind_address(&self) -> Result<Ipv4Addr, String> {
        self.bind_address.parse::<Ipv4Addr>().map_err(|_| {
            format!(
                "bind_address {:?} is not a valid IPv4 address (this service is IPv4-only; use e.g. \"0.0.0.0\" or \"127.0.0.1\")",
                self.bind_address
            )
        })
    }
}

pub const DEFAULT_CONFIG_TEMPLATE: &str = r#"# rmetrics config
# Port the HTTP server listens on.
port = 9100

# Address to bind the listener to.
bind_address = "0.0.0.0"

# Log verbosity: debug, info, error
log_level = "info"

# Allowlisted clients. Supports single IPs and CIDR ranges.
# Connections from any other address are dropped before the HTTP
# request is even parsed.
allowed_ips = ["127.0.0.1"]
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_config() {
        let toml = r#"
            port = 9200
            log_level = "debug"
            allowed_ips = ["127.0.0.1", "10.0.0.0/24"]
        "#;
        let entries = parse_simple_toml(toml);
        assert!(entries.iter().any(|(k, v)| k == "port" && v == "9200"));
        assert!(entries.iter().any(|(k, _)| k == "allowed_ips"));
        let _ = entries;
    }

    #[test]
    fn cidr_v4_matches() {
        let net: Ipv4Addr = "192.168.1.0".parse().unwrap();
        let addr: Ipv4Addr = "192.168.1.42".parse().unwrap();
        assert!(cidr_contains(&net, 24, &addr));
        let outside: Ipv4Addr = "192.168.2.1".parse().unwrap();
        assert!(!cidr_contains(&net, 24, &outside));
    }

    #[test]
    fn rejects_non_ipv4_rules_and_bind() {
        assert!(parse_ip_rule("::1").is_none());
        assert!(parse_ip_rule("2001:db8::/32").is_none());
        assert!(parse_ip_rule("10.0.0.0/33").is_none());
        assert!(parse_ip_rule("10.0.0.0/24").is_some());

        let v6 = Config {
            bind_address: "::".to_string(),
            ..Config::default()
        };
        assert!(v6.validated_bind_address().is_err());
        let v4 = Config {
            bind_address: "0.0.0.0".to_string(),
            ..Config::default()
        };
        assert!(v4.validated_bind_address().is_ok());
    }

    #[test]
    fn ipv6_peer_is_never_allowed() {
        let cfg = Config::default(); // allows 127.0.0.1
        assert!(cfg.is_allowed(&"127.0.0.1".parse().unwrap()));
        // The IPv4-mapped form of an allowed address must not sneak through.
        assert!(!cfg.is_allowed(&"::ffff:127.0.0.1".parse().unwrap()));
        assert!(!cfg.is_allowed(&"::1".parse().unwrap()));
    }
}
