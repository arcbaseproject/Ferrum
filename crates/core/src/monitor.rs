//! Live metrics. One `Sampler` owns all sysinfo state and is refreshed on demand.

use std::time::Instant;

use sysinfo::{Components, Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Clone, Debug)]
pub struct ProcRow {
    pub pid: u32,
    pub parent: Option<u32>,
    pub name: String,
    /// Percent of one core, like `top` (can exceed 100).
    pub cpu: f32,
    pub mem: u64,
}

#[derive(Clone, Debug)]
pub struct DiskRow {
    pub mount: String,
    pub fs: String,
    pub total: u64,
    pub available: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub cpu_total: f32,
    pub per_core: Vec<f32>,
    pub freq_mhz: u64,
    pub cpu_temp_c: Option<f32>,
    pub mem_used: u64,
    pub mem_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub net_rx_bps: f64,
    pub net_tx_bps: f64,
    pub uptime_secs: u64,
    pub disks: Vec<DiskRow>,
    /// Empty unless requested: process scans are the costliest refresh.
    pub procs: Vec<ProcRow>,
}

pub struct Sampler {
    pub sys: System,
    nets: Networks,
    comps: Components,
    disks: Disks,
    last_net: Instant,
    ticks: u64,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_all();
        Self {
            sys,
            nets: Networks::new_with_refreshed_list(),
            comps: Components::new_with_refreshed_list(),
            disks: Disks::new_with_refreshed_list(),
            last_net: Instant::now(),
            ticks: 0,
        }
    }

    pub fn sample(&mut self, with_procs: bool) -> Snapshot {
        self.ticks += 1;
        self.sys.refresh_cpu_all();
        self.sys.refresh_memory();
        self.nets.refresh(true);
        self.comps.refresh(false);
        // Disk space barely moves: refresh every 10th tick.
        if self.ticks % 10 == 1 {
            self.disks.refresh(true);
        }

        let secs = self.last_net.elapsed().as_secs_f64().max(0.001);
        self.last_net = Instant::now();
        let (rx, tx) = self
            .nets
            .iter()
            .filter(|(name, _)| *name != "lo")
            .fold((0u64, 0u64), |(r, t), (_, d)| (r + d.received(), t + d.transmitted()));

        let procs = if with_procs {
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing().with_cpu().with_memory(),
            );
            self.sys
                .processes()
                .values()
                .map(|p| ProcRow {
                    pid: p.pid().as_u32(),
                    parent: p.parent().map(|x| x.as_u32()),
                    name: p.name().to_string_lossy().into_owned(),
                    cpu: p.cpu_usage(),
                    mem: p.memory(),
                })
                .collect()
        } else {
            Vec::new()
        };

        let cpus = self.sys.cpus();
        Snapshot {
            cpu_total: self.sys.global_cpu_usage(),
            per_core: cpus.iter().map(|c| c.cpu_usage()).collect(),
            freq_mhz: cpus.iter().map(|c| c.frequency()).max().unwrap_or(0),
            cpu_temp_c: cpu_temp(&self.comps),
            mem_used: self.sys.used_memory(),
            mem_total: self.sys.total_memory(),
            swap_used: self.sys.used_swap(),
            swap_total: self.sys.total_swap(),
            net_rx_bps: rx as f64 / secs,
            net_tx_bps: tx as f64 / secs,
            uptime_secs: System::uptime(),
            disks: self
                .disks
                .iter()
                .map(|d| DiskRow {
                    mount: d.mount_point().to_string_lossy().into_owned(),
                    fs: d.file_system().to_string_lossy().into_owned(),
                    total: d.total_space(),
                    available: d.available_space(),
                })
                .collect(),
            procs,
        }
    }
}

/// Prefers the package sensor (Intel coretemp, AMD k10temp Tctl); else hottest CPU-ish sensor.
fn cpu_temp(comps: &Components) -> Option<f32> {
    let temp = |pred: &dyn Fn(&str) -> bool| {
        comps
            .iter()
            .filter(|c| pred(&c.label().to_lowercase()))
            .filter_map(|c| c.temperature())
            .filter(|t| t.is_finite() && *t > 0.0)
            .reduce(f32::max)
    };
    temp(&|l| l.contains("package id 0") || l.contains("tctl") || l.contains("tdie"))
        .or_else(|| temp(&|l| l.contains("coretemp") || l.contains("k10temp") || l.contains("cpu")))
}

/// Sends SIGTERM. Refuses init and this process.
#[cfg(unix)]
pub fn terminate(pid: u32) -> Result<(), String> {
    if pid <= 1 || pid == std::process::id() {
        return Err(format!("refusing to terminate PID {pid}"));
    }
    let pid = i32::try_from(pid).map_err(|_| "PID out of range".to_string())?;
    // SAFETY: kill(2) has no memory-safety preconditions; pid is a positive value.
    let rc = unsafe { libc::kill(pid, libc::SIGTERM) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

#[cfg(not(unix))]
pub fn terminate(_pid: u32) -> Result<(), String> {
    Err("process termination not implemented on this platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_real_system() {
        let mut s = Sampler::new();
        let snap = s.sample(true);
        assert!(snap.mem_total > 0);
        assert!(!snap.per_core.is_empty());
        assert!(snap.procs.iter().any(|p| p.pid == std::process::id()));
    }

    #[test]
    fn refuses_protected_pids() {
        assert!(terminate(1).is_err());
        assert!(terminate(std::process::id()).is_err());
    }
}
