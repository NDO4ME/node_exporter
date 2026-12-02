use crate::config::DEFAULT_CONFIG_TEMPLATE;
use crate::logging::{log_raw, LogLevel};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

pub const INSTALL_DIR: &str = "/opt/rmetrics";
pub const CONFIG_PATH: &str = "/opt/rmetrics/config.toml";
pub const BINARY_PATH: &str = "/opt/rmetrics/rmetrics";
pub const UNIT_PATH: &str = "/etc/systemd/system/rmetrics.service";
pub const SERVICE_NAME: &str = "rmetrics";
pub const SERVICE_USER: &str = "rmetrics";

pub fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

/// Installed == the systemd unit and the install directory both exist.
/// Used to decide whether a bare invocation should bootstrap the
/// service or just run it in place.
pub fn is_installed() -> bool {
    Path::new(UNIT_PATH).exists() && Path::new(INSTALL_DIR).exists()
}

fn run(cmd: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(cmd)
        .args(args)
        .status()
        .map_err(|e| format!("failed to spawn {}: {}", cmd, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} {:?} exited with {}", cmd, args, status))
    }
}

fn user_exists(user: &str) -> bool {
    Command::new("id")
        .arg(user)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn create_dedicated_user() -> Result<(), String> {
    if user_exists(SERVICE_USER) {
        log_raw(
            LogLevel::Info,
            &format!("system user '{}' already exists", SERVICE_USER),
        );
        return Ok(());
    }
    log_raw(
        LogLevel::Info,
        &format!("creating dedicated system user '{}'", SERVICE_USER),
    );
    run(
        "useradd",
        &[
            "--system",
            "--no-create-home",
            "--shell",
            "/usr/sbin/nologin",
            "--home-dir",
            INSTALL_DIR,
            SERVICE_USER,
        ],
    )
}

fn remove_dedicated_user() -> Result<(), String> {
    if !user_exists(SERVICE_USER) {
        return Ok(());
    }
    log_raw(
        LogLevel::Info,
        &format!("removing dedicated system user '{}'", SERVICE_USER),
    );
    run("userdel", &[SERVICE_USER])
}

fn systemd_unit_contents() -> String {
    format!(
        r#"[Unit]
Description=rmetrics - lightweight stateless system metrics service
After=network.target
Documentation=https://localhost/README.md

[Service]
Type=simple
ExecStart={bin}
WorkingDirectory={dir}
Restart=on-failure
RestartSec=2

# Principle of least privilege: the process itself never runs as root.
# Installation (this unit file, the dedicated user, /opt layout) is the
# only part of the lifecycle that needs root.
User={user}
Group={user}

# Minimal capability instead of root: lets the service read files that
# are only group/other-restricted (e.g. some /sys or diskstats paths)
# without any broader privilege. Drop entirely if not needed on your system.
AmbientCapabilities=CAP_DAC_READ_SEARCH
CapabilityBoundingSet=CAP_DAC_READ_SEARCH

# Hardening: no writes needed outside of nothing at all (stateless).
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true
ReadOnlyPaths=/proc /sys

[Install]
WantedBy=multi-user.target
"#,
        bin = BINARY_PATH,
        dir = INSTALL_DIR,
        user = SERVICE_USER,
    )
}

fn copy_self_to_install_dir() -> Result<(), String> {
    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    fs::create_dir_all(INSTALL_DIR).map_err(|e| e.to_string())?;
    fs::copy(&current_exe, BINARY_PATH).map_err(|e| e.to_string())?;
    let mut perms = fs::metadata(BINARY_PATH)
        .map_err(|e| e.to_string())?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(BINARY_PATH, perms).map_err(|e| e.to_string())?;
    Ok(())
}

fn write_default_config_if_missing() -> Result<(), String> {
    if Path::new(CONFIG_PATH).exists() {
        return Ok(());
    }
    fs::write(CONFIG_PATH, DEFAULT_CONFIG_TEMPLATE).map_err(|e| e.to_string())
}

fn chown_install_dir() -> Result<(), String> {
    run(
        "chown",
        &[
            "-R",
            &format!("{}:{}", SERVICE_USER, SERVICE_USER),
            INSTALL_DIR,
        ],
    )
}

pub fn install(start_after_install: bool) -> Result<(), String> {
    if !is_root() {
        return Err("--install requires root (dir/user/systemd unit creation)".to_string());
    }

    if is_installed() {
        log_raw(LogLevel::Info, "already installed, skipping install steps");
        return Ok(());
    }

    log_raw(LogLevel::Info, &format!("installing into {}", INSTALL_DIR));
    copy_self_to_install_dir()?;
    write_default_config_if_missing()?;
    create_dedicated_user()?;
    chown_install_dir()?;

    log_raw(
        LogLevel::Info,
        &format!("writing systemd unit to {}", UNIT_PATH),
    );
    fs::write(UNIT_PATH, systemd_unit_contents()).map_err(|e| e.to_string())?;

    run("systemctl", &["daemon-reload"])?;

    if start_after_install {
        run("systemctl", &["enable", "--now", SERVICE_NAME])?;
        log_raw(
            LogLevel::Info,
            &format!("service '{}' enabled and started", SERVICE_NAME),
        );
    } else {
        log_raw(
            LogLevel::Info,
            &format!(
                "install complete; service not started (--no-start). Start with: systemctl enable --now {}",
                SERVICE_NAME
            ),
        );
    }

    Ok(())
}

/// In-place binary upgrade for an already-installed service. Deliberately
/// separate from `install()`, which no-ops when the service is present:
/// this replaces only the binary, leaves config.toml untouched, and
/// restarts the unit.
pub fn update() -> Result<(), String> {
    if !is_root() {
        return Err(
            "--update requires root (writes /opt/rmetrics and restarts the unit)".to_string(),
        );
    }
    if !is_installed() {
        return Err("not installed yet; run --install first".to_string());
    }

    // systemd holds the running binary's inode; stopping first avoids
    // "Text file busy" on the copy.
    log_raw(LogLevel::Info, "stopping service for binary replacement");
    let _ = run("systemctl", &["stop", SERVICE_NAME]);

    log_raw(LogLevel::Info, &format!("replacing {}", BINARY_PATH));
    copy_self_to_install_dir()?;
    chown_install_dir()?;

    // Pick up any unit-file changes shipped alongside the new binary.
    fs::write(UNIT_PATH, systemd_unit_contents()).map_err(|e| e.to_string())?;
    run("systemctl", &["daemon-reload"])?;
    run("systemctl", &["start", SERVICE_NAME])?;

    log_raw(
        LogLevel::Info,
        "update complete; config.toml left untouched",
    );
    Ok(())
}

pub fn uninstall() -> Result<(), String> {
    if !is_root() {
        return Err("--uninstall requires root".to_string());
    }

    log_raw(
        LogLevel::Info,
        "stopping and disabling service (if running)",
    );
    let _ = run("systemctl", &["stop", SERVICE_NAME]);
    let _ = run("systemctl", &["disable", SERVICE_NAME]);

    if Path::new(UNIT_PATH).exists() {
        fs::remove_file(UNIT_PATH).map_err(|e| e.to_string())?;
        let _ = run("systemctl", &["daemon-reload"]);
    }

    if Path::new(INSTALL_DIR).exists() {
        log_raw(LogLevel::Info, &format!("removing {}", INSTALL_DIR));
        fs::remove_dir_all(INSTALL_DIR).map_err(|e| e.to_string())?;
    }

    remove_dedicated_user()?;

    log_raw(LogLevel::Info, "uninstall complete");
    Ok(())
}
