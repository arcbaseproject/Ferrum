//! Platform-facing logic for Ferrum. No UI code lives here.

pub mod history;
pub mod monitor;
pub mod platform;
pub mod tweaks;

/// argv[1] that switches the binary into its privileged helper mode.
pub const HELPER_FLAG: &str = "--ferrum-helper";

/// Entry point for the pkexec-launched helper. Accepts only
/// `write <tweak-id> <value>`, where the id must exist in the live registry
/// and the value must pass that tweak's validation. Returns a process exit code.
pub fn run_helper(args: &[String]) -> i32 {
    let [cmd, id, value] = args else {
        eprintln!("usage: {HELPER_FLAG} write <tweak-id> <value>");
        return 2;
    };
    if cmd != "write" {
        eprintln!("unknown helper command {cmd:?}");
        return 2;
    }
    let tweaks = tweaks::discover(std::path::Path::new("/"));
    let Some(t) = tweaks.iter().find(|t| t.id == *id) else {
        eprintln!("unknown or unsupported tweak {id:?}");
        return 2;
    };
    match t.write(value) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// `YYYY-MM-DD HH:MM` UTC, without a date crate.
pub fn format_utc(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, rem % 3600 / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_format() {
        assert_eq!(format_utc(0), "1970-01-01 00:00");
        assert_eq!(format_utc(951_782_400), "2000-02-29 00:00");
        assert_eq!(format_utc(1_796_342_400 + 3_660), "2026-12-04 01:01");
    }

    #[test]
    fn helper_rejects_bad_requests() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(run_helper(&s(&["exec", "a", "b"])), 2);
        assert_eq!(run_helper(&s(&["write", "no.such.tweak", "1"])), 2);
        assert_eq!(run_helper(&s(&["write"])), 2);
    }
}
