//! Persistent modification log (JSON lines) and the apply/restore path.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::tweaks::{Current, Tweak};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Status {
    Applied,
    DryRun,
    Failed(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub unix_secs: u64,
    pub tweak_id: String,
    pub tweak_name: String,
    pub before: String,
    pub requested: String,
    /// Value read back from the system after the attempt.
    pub after: String,
    pub status: Status,
}

impl Entry {
    /// Restorable only if the old value was a single, known value.
    pub fn restorable(&self) -> bool {
        self.status == Status::Applied && self.before != "mixed" && self.before != "unreadable"
    }
}

pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .map(|d| d.join("ferrum"))
}

fn history_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("history.jsonl"))
}

pub fn load() -> Vec<Entry> {
    let Some(text) = history_file().and_then(|p| fs::read_to_string(p).ok()) else {
        return Vec::new();
    };
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

pub fn append(e: &Entry) -> Result<(), String> {
    let path = history_file().ok_or("no HOME or XDG_DATA_HOME")?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let line = serde_json::to_string(e).map_err(|e| e.to_string())?;
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())
}

/// Applies `value` to `tweak`. Dry runs only validate and record. Real runs
/// elevate one validated write through pkexec and this same binary's helper
/// mode, then verify by reading the system state back. Blocking: call off the UI thread.
pub fn apply(tweak: &Tweak, value: &str, dry_run: bool) -> Entry {
    let before = tweak.current().as_str().to_string();
    let mut entry = Entry {
        unix_secs: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
        tweak_id: tweak.id.clone(),
        tweak_name: tweak.name.clone(),
        before: before.clone(),
        requested: value.to_string(),
        after: before,
        status: Status::DryRun,
    };
    if let Err(e) = tweak.validate(value) {
        entry.status = Status::Failed(e);
        return entry;
    }
    if dry_run {
        return entry;
    }
    entry.status = match elevate_write(&tweak.id, value) {
        Err(e) => Status::Failed(e),
        Ok(()) => match tweak.current() {
            Current::Value(v) if v == value => Status::Applied,
            other => Status::Failed(format!("verify failed: read back {:?}", other.as_str())),
        },
    };
    entry.after = tweak.current().as_str().to_string();
    entry
}

#[cfg(target_os = "linux")]
fn elevate_write(id: &str, value: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // No shell: argv only. The helper re-discovers the registry and re-validates.
    let out = std::process::Command::new("pkexec")
        .arg(exe)
        .args([crate::HELPER_FLAG, "write", id, value])
        .output()
        .map_err(|e| format!("pkexec: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(match out.status.code() {
            Some(126) => "authorization dismissed".into(),
            Some(127) => format!("not authorized: {err}"),
            _ => err,
        })
    }
}

#[cfg(not(target_os = "linux"))]
fn elevate_write(_id: &str, _value: &str) -> Result<(), String> {
    Err("elevation not implemented on this platform".into())
}
