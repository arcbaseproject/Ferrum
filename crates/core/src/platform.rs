//! Static facts about the host, detected once at startup.

use std::{env, path::Path};

use sysinfo::System;

#[derive(Clone, Debug, Default)]
pub struct SystemInfo {
    pub os: String,
    pub kernel: String,
    pub host: String,
    pub cpu_brand: String,
    pub logical_cores: usize,
    pub physical_cores: Option<usize>,
    pub distro_id: Option<String>,
    pub init: Option<&'static str>,
    pub package_managers: Vec<&'static str>,
    pub display: Option<&'static str>,
}

impl SystemInfo {
    pub fn detect(sys: &System) -> Self {
        let cpu_brand = sys
            .cpus()
            .first()
            .map(|c| c.brand().trim().to_string())
            .unwrap_or_default();
        Self {
            os: System::long_os_version().unwrap_or_else(|| env::consts::OS.into()),
            kernel: System::kernel_version().unwrap_or_default(),
            host: System::host_name().unwrap_or_default(),
            cpu_brand,
            logical_cores: sys.cpus().len(),
            physical_cores: System::physical_core_count(),
            distro_id: Some(System::distribution_id()).filter(|s| !s.is_empty()),
            init: detect_init(Path::new("/")),
            package_managers: detect_package_managers(),
            display: detect_display(),
        }
    }
}

/// Never assumes systemd.
pub fn detect_init(root: &Path) -> Option<&'static str> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    [
        ("run/systemd/system", "systemd"),
        ("run/openrc", "OpenRC"),
        ("run/runit", "runit"),
        ("etc/runit/runsvdir", "runit"),
        ("sbin/openrc-run", "OpenRC"),
    ]
    .into_iter()
    .find(|(p, _)| root.join(p).exists())
    .map(|(_, n)| n)
}

fn detect_package_managers() -> Vec<&'static str> {
    let path = env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<_> = env::split_paths(&path).collect();
    [
        ("pacman", "pacman"),
        ("apt", "apt"),
        ("dnf", "dnf"),
        ("zypper", "zypper"),
        ("xbps-install", "xbps"),
        ("emerge", "portage"),
        ("nix-env", "nix"),
        ("apk", "apk"),
        ("flatpak", "flatpak"),
        ("snap", "snap"),
        ("brew", "brew"),
        ("winget", "winget"),
    ]
    .into_iter()
    .filter(|(bin, _)| dirs.iter().any(|d| d.join(bin).is_file()))
    .map(|(_, n)| n)
    .collect()
}

fn detect_display() -> Option<&'static str> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        Some("Wayland")
    } else if env::var_os("DISPLAY").is_some() {
        Some("X11")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_detection() {
        let r = env::temp_dir().join(format!("ferrum-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        std::fs::create_dir_all(r.join("run/runit")).unwrap();
        if cfg!(target_os = "linux") {
            assert_eq!(detect_init(&r), Some("runit"));
            std::fs::create_dir_all(r.join("run/systemd/system")).unwrap();
            assert_eq!(detect_init(&r), Some("systemd"));
        }
    }
}
