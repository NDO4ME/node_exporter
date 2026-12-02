mod collectors;
mod config;
mod http;
mod install;
mod ip_allowlist;
mod logging;

use config::Config;
use logging::{log_raw, LogLevel};
use std::sync::Arc;

const HELP: &str = r#"rmetrics - stateless, zero-overhead system metrics service

USAGE:
    rmetrics [FLAGS]

FLAGS:
    --install        Install as a systemd service (requires root). Creates
                      /opt/rmetrics, a dedicated 'rmetrics' system user, and
                      a systemd unit, then enables and starts the service.
    --install-only   Same as --install, but does not enable/start the service.
    --no-start       Modifier for --install: skip enabling/starting the service.
    --update         Upgrade an existing installation in place (requires root):
                      replaces /opt/rmetrics/rmetrics with this binary, refreshes
                      the unit file, and restarts the service. config.toml is
                      left untouched.
    --uninstall      Stop, disable, and remove the service, its files, and
                      the dedicated user (requires root).
    --config <path>  Run the server against an explicit config file, bypassing
                      the install/not-installed detection entirely. Useful for
                      local testing alongside an already-installed instance.
    -h, --help       Show this help text.

With no flags:
    - If already installed (systemd unit + /opt/rmetrics present), runs the
      metrics server in the foreground using /opt/rmetrics/config.toml.
    - If not installed and running as root, performs the install steps above.
    - If not installed and not running as root, runs the metrics server in
      the foreground using ./config.toml (or built-in defaults) without
      installing anything system-wide.

ENV:
    LOG_LEVEL=debug|info|error   Overrides the log_level from config.toml.
"#;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{}", HELP);
        return;
    }

    if args.iter().any(|a| a == "--update") {
        if let Err(e) = install::update() {
            log_raw(LogLevel::Error, &format!("update failed: {}", e));
            std::process::exit(1);
        }
        return;
    }

    if args.iter().any(|a| a == "--uninstall") {
        if let Err(e) = install::uninstall() {
            log_raw(LogLevel::Error, &format!("uninstall failed: {}", e));
            std::process::exit(1);
        }
        return;
    }

    if let Some(idx) = args.iter().position(|a| a == "--config") {
        let Some(path) = args.get(idx + 1) else {
            log_raw(LogLevel::Error, "--config requires a path argument");
            std::process::exit(1);
        };
        run_server(Config::load(path));
        return;
    }

    let wants_install = args
        .iter()
        .any(|a| a == "--install" || a == "--install-only");
    let no_start = args
        .iter()
        .any(|a| a == "--no-start" || a == "--install-only");

    if wants_install {
        if let Err(e) = install::install(!no_start) {
            log_raw(LogLevel::Error, &format!("install failed: {}", e));
            std::process::exit(1);
        }
        return;
    }

    // No explicit flags: decide between bootstrap-install and run-in-place.
    if !install::is_installed() {
        if install::is_root() {
            log_raw(
                LogLevel::Info,
                "not installed yet, running as root -> installing",
            );
            if let Err(e) = install::install(true) {
                log_raw(LogLevel::Error, &format!("install failed: {}", e));
                std::process::exit(1);
            }
            return;
        } else {
            log_raw(
                LogLevel::Info,
                "not installed and not root -> running in foreground without installing",
            );
            run_server(load_config_for_uninstalled_mode());
            return;
        }
    }

    // Already installed: this is systemd (or a user) invoking the binary
    // directly to run the service itself.
    run_server(Config::load(install::CONFIG_PATH));
}

fn load_config_for_uninstalled_mode() -> Config {
    if std::path::Path::new("./config.toml").exists() {
        Config::load("./config.toml")
    } else {
        Config::default()
    }
}

fn run_server(mut cfg: Config) {
    if let Ok(level) = std::env::var("LOG_LEVEL") {
        cfg.log_level = level;
    }

    if let Err(e) = cfg.validated_bind_address() {
        log_raw(LogLevel::Error, &format!("config error: {}", e));
        std::process::exit(1);
    }

    let euid_note = if install::is_root() {
        "running as root: full /proc and /sys access"
    } else {
        "running as non-root: privileged metrics will be marked unavailable"
    };
    log_raw(LogLevel::Info, euid_note);

    let cfg = Arc::new(cfg);
    if let Err(e) = http::serve(cfg) {
        log_raw(LogLevel::Error, &format!("server error: {}", e));
        std::process::exit(1);
    }
}
