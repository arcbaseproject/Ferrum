//! Declarative tweak registry. Each tweak maps to kernel files whose real
//! state is read on demand; nothing here assumes a write succeeded.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    Low,
    Medium,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Performance,
    Power,
    Storage,
    Memory,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Values {
    Choices(Vec<String>),
    Range(i64, i64),
}

/// How a kernel file encodes its value.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    /// `value`
    Plain,
    /// `a [b] c`: choices listed, active one bracketed.
    Bracketed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Current {
    Value(String),
    /// Files disagree (e.g. different governors per core).
    Mixed,
    Unreadable,
}

impl Current {
    pub fn as_str(&self) -> &str {
        match self {
            Current::Value(v) => v,
            Current::Mixed => "mixed",
            Current::Unreadable => "unreadable",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Tweak {
    pub id: String,
    pub name: String,
    pub description: &'static str,
    pub category: Category,
    pub risk: Risk,
    pub benefit: &'static str,
    pub side_effects: &'static str,
    pub needs_root: bool,
    pub needs_reboot: bool,
    /// All registry tweaks are runtime writes: the kernel resets them at boot.
    pub persists_reboot: bool,
    pub values: Values,
    paths: Vec<PathBuf>,
    format: Format,
}

impl Tweak {
    pub fn targets(&self) -> &[PathBuf] {
        &self.paths
    }

    pub fn current(&self) -> Current {
        let mut seen: Option<String> = None;
        for p in &self.paths {
            let Some(v) = read_value(p, self.format) else {
                return Current::Unreadable;
            };
            match &seen {
                Some(s) if *s != v => return Current::Mixed,
                Some(_) => {}
                None => seen = Some(v),
            }
        }
        seen.map_or(Current::Unreadable, Current::Value)
    }

    pub fn validate(&self, value: &str) -> Result<(), String> {
        let ok = match &self.values {
            Values::Choices(c) => c.iter().any(|x| x == value),
            Values::Range(lo, hi) => value.parse::<i64>().is_ok_and(|n| (*lo..=*hi).contains(&n)),
        };
        if ok {
            Ok(())
        } else {
            Err(format!("value {value:?} not allowed for {}", self.id))
        }
    }

    /// Writes `value` to every target and reads it back. Needs root on a real system.
    pub fn write(&self, value: &str) -> Result<(), String> {
        self.validate(value)?;
        for p in &self.paths {
            fs::write(p, value).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        match self.current() {
            Current::Value(v) if v == value => Ok(()),
            other => Err(format!("verify failed: read back {:?}", other.as_str())),
        }
    }
}

fn read_value(p: &Path, f: Format) -> Option<String> {
    let s = fs::read_to_string(p).ok()?;
    match f {
        Format::Plain => Some(s.trim().to_string()),
        Format::Bracketed => s
            .split_whitespace()
            .find(|w| w.starts_with('['))
            .map(|w| w.trim_matches(['[', ']']).to_string()),
    }
}

fn words(p: &Path) -> io::Result<Vec<String>> {
    Ok(fs::read_to_string(p)?
        .split_whitespace()
        .map(|w| w.trim_matches(['[', ']']).to_string())
        .collect())
}

/// Finds every tweak this machine supports. `root` is `/` in production and a
/// fake tree in tests. Unsupported tweaks are omitted, never shown as usable.
pub fn discover(root: &Path) -> Vec<Tweak> {
    let mut out = Vec::new();
    cpufreq(root, &mut out);
    memory(root, &mut out);
    io_schedulers(root, &mut out);
    out
}

fn cpufreq(root: &Path, out: &mut Vec<Tweak>) {
    let base = root.join("sys/devices/system/cpu");
    let mut cpus: Vec<PathBuf> = fs::read_dir(&base)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.strip_prefix("cpu")
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|e| e.path().join("cpufreq"))
        .filter(|p| p.is_dir())
        .collect();
    cpus.sort();
    let Some(first) = cpus.first().cloned() else { return };

    if let Ok(choices) = words(&first.join("scaling_available_governors"))
        && choices.len() > 1
    {
        out.push(Tweak {
            id: "cpu.governor".into(),
            name: "CPU frequency governor".into(),
            description: "Policy the kernel uses to pick CPU clock speed (scaling_governor on every core).",
            category: Category::Power,
            risk: Risk::Low,
            benefit: "'performance' holds high clocks for lower latency; 'powersave'/'schedutil' save power. Real gains are workload dependent and often small on modern CPUs.",
            side_effects: "'performance' raises idle power draw and heat. On intel_pstate/amd-pstate active mode only 'performance' and 'powersave' exist.",
            needs_root: true,
            needs_reboot: false,
            persists_reboot: false,
            values: Values::Choices(choices),
            paths: cpus.iter().map(|c| c.join("scaling_governor")).collect(),
            format: Format::Plain,
        });
    }

    if let Ok(choices) = words(&first.join("energy_performance_available_preferences"))
        && choices.len() > 1
    {
        out.push(Tweak {
            id: "cpu.epp".into(),
            name: "Energy performance preference".into(),
            description: "Hint to the CPU's hardware P-state logic (EPP) on how to trade power for speed.",
            category: Category::Power,
            risk: Risk::Low,
            benefit: "Lets laptops favour battery or responsiveness without changing the governor.",
            side_effects: "Rejected by the kernel while the governor is 'performance' on intel_pstate. Power daemons (power-profiles-daemon, TLP, tuned) may overwrite it.",
            needs_root: true,
            needs_reboot: false,
            persists_reboot: false,
            values: Values::Choices(choices),
            paths: cpus.iter().map(|c| c.join("energy_performance_preference")).collect(),
            format: Format::Plain,
        });
    }
}

fn memory(root: &Path, out: &mut Vec<Tweak>) {
    let swappiness = root.join("proc/sys/vm/swappiness");
    if swappiness.is_file() {
        out.push(Tweak {
            id: "vm.swappiness".into(),
            name: "Swappiness".into(),
            description: "Kernel preference for swapping anonymous memory versus dropping file cache (vm.swappiness, 0-200).",
            category: Category::Memory,
            risk: Risk::Low,
            benefit: "Lower values keep apps resident when RAM is plentiful; higher values (100+) suit fast swap such as zram.",
            side_effects: "Too low can cause OOM kills under pressure instead of swapping. No effect without swap.",
            needs_root: true,
            needs_reboot: false,
            persists_reboot: false,
            values: Values::Range(0, 200),
            paths: vec![swappiness],
            format: Format::Plain,
        });
    }

    let thp = root.join("sys/kernel/mm/transparent_hugepage/enabled");
    if let Ok(choices) = words(&thp) {
        out.push(Tweak {
            id: "mm.thp".into(),
            name: "Transparent huge pages".into(),
            description: "Whether the kernel backs memory with 2 MiB pages automatically, only on request (madvise), or never.",
            category: Category::Memory,
            risk: Risk::Medium,
            benefit: "'always' can speed up memory-heavy workloads by cutting TLB misses.",
            side_effects: "'always' can raise memory use and cause latency spikes from compaction; some databases recommend 'never' or 'madvise'.",
            needs_root: true,
            needs_reboot: false,
            persists_reboot: false,
            values: Values::Choices(choices),
            paths: vec![thp],
            format: Format::Bracketed,
        });
    }
}

fn io_schedulers(root: &Path, out: &mut Vec<Tweak>) {
    let mut devs: Vec<_> = fs::read_dir(root.join("sys/block"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !["loop", "ram", "zram"].iter().any(|p| n.starts_with(p)))
        .collect();
    devs.sort();
    for dev in devs {
        let path = root.join("sys/block").join(&dev).join("queue/scheduler");
        let Ok(choices) = words(&path) else { continue };
        if choices.len() < 2 {
            continue;
        }
        out.push(Tweak {
            id: format!("io.scheduler.{dev}"),
            name: format!("I/O scheduler: {dev}"),
            description: "Block layer scheduler ordering requests for this device.",
            category: Category::Storage,
            risk: Risk::Low,
            benefit: "'none' suits fast NVMe; 'mq-deadline'/'bfq' can improve responsiveness on SATA SSDs and HDDs under mixed load.",
            side_effects: "'bfq' adds CPU overhead on fast devices. udev rules may reset it when the device reappears.",
            needs_root: true,
            needs_reboot: false,
            persists_reboot: false,
            values: Values::Choices(choices),
            paths: vec![path],
            format: Format::Bracketed,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_root(name: &str) -> PathBuf {
        let r = std::env::temp_dir().join(format!("ferrum-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&r);
        let put = |rel: &str, s: &str| {
            let p = r.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, s).unwrap();
        };
        for c in ["cpu0", "cpu1"] {
            put(
                &format!("sys/devices/system/cpu/{c}/cpufreq/scaling_available_governors"),
                "performance powersave\n",
            );
            put(
                &format!("sys/devices/system/cpu/{c}/cpufreq/scaling_governor"),
                "powersave\n",
            );
        }
        put("sys/devices/system/cpu/cpufreq/policy0/x", ""); // must not be picked up as a core
        put("proc/sys/vm/swappiness", "60\n");
        put("sys/block/nvme0n1/queue/scheduler", "[none] mq-deadline kyber\n");
        put("sys/block/loop0/queue/scheduler", "[none] mq-deadline\n");
        r
    }

    fn get<'a>(t: &'a [Tweak], id: &str) -> &'a Tweak {
        t.iter().find(|t| t.id == id).unwrap()
    }

    #[test]
    fn discovers_and_reads() {
        let r = fake_root("discover");
        let t = discover(&r);
        let ids: Vec<_> = t.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["cpu.governor", "vm.swappiness", "io.scheduler.nvme0n1"]);
        assert_eq!(get(&t, "cpu.governor").targets().len(), 2);
        assert_eq!(get(&t, "cpu.governor").current(), Current::Value("powersave".into()));
        assert_eq!(get(&t, "io.scheduler.nvme0n1").current(), Current::Value("none".into()));
    }

    #[test]
    fn validates_and_writes() {
        let r = fake_root("write");
        let t = discover(&r);
        let sw = get(&t, "vm.swappiness");
        assert!(sw.validate("201").is_err());
        assert!(sw.validate("-1").is_err());
        assert!(sw.validate("10; rm -rf /").is_err());
        sw.write("10").unwrap();
        assert_eq!(sw.current(), Current::Value("10".into()));

        let gov = get(&t, "cpu.governor");
        assert!(gov.write("ondemand").is_err());
        fs::write(
            r.join("sys/devices/system/cpu/cpu1/cpufreq/scaling_governor"),
            "performance",
        )
        .unwrap();
        assert_eq!(gov.current(), Current::Mixed);
        gov.write("performance").unwrap();
        assert_eq!(gov.current(), Current::Value("performance".into()));
    }

    #[test]
    fn write_verifies_readback() {
        // Bracketed files don't echo back plain writes on a fake fs: verify must catch it.
        let r = fake_root("verify");
        let t = discover(&r);
        assert!(get(&t, "io.scheduler.nvme0n1").write("kyber").is_err());
    }
}
