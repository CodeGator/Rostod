//! A small diagnostic log, for the failures nobody is looking at: `%LOCALAPPDATA%\Rostod\rostod.log`.
//!
//! One line per failure, newest last. When the file passes [`LIMIT`] it becomes `rostod.log.old` (replacing the one
//! before), so it never grows without bound.

use std::fmt::Display;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// How big the log may get before it is set aside, in bytes.
const LIMIT: u64 = 64 * 1024;

static LOCK: Mutex<()> = Mutex::new(());

/// Record that `what` failed with `error`. Never fails itself: a log that cannot be written is silent.
pub fn note(what: &str, error: &dyn Display) {
    let line = format!("{} {what}: {error}\n", stamp(SystemTime::now()));
    if cfg!(debug_assertions) {
        eprint!("{line}");
    }
    // A test run must not write into anyone's profile, not even its own `dev` one.
    if cfg!(test) {
        return;
    }
    if let Some(dir) = crate::paths::local_dir() {
        let _ = append(&dir.join("rostod.log"), &line);
    }
}

fn append(path: &Path, line: &str) -> std::io::Result<()> {
    let _held = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() > LIMIT) {
        let mut old = path.as_os_str().to_owned();
        old.push(".old");
        std::fs::rename(path, old)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

/// `2026-12-23 14:03:07Z`: UTC, so a log from another machine reads the same.
fn stamp(at: SystemTime) -> String {
    let secs = at
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let (year, month, day) = civil(i64::try_from(days).unwrap_or(0));
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The calendar date `days` after 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_shifted + 2) / 5 + 1;
    let month = if month_shifted < 10 {
        month_shifted + 3
    } else {
        month_shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_time_reads_as_a_utc_date_and_clock() {
        assert_eq!(stamp(UNIX_EPOCH), "1970-01-01 00:00:00Z");
        let at = UNIX_EPOCH + Duration::from_secs(1_798_034_587);
        assert_eq!(stamp(at), "2026-12-23 14:03:07Z");
        // a leap day
        let leap = UNIX_EPOCH + Duration::from_secs(1_709_164_800);
        assert_eq!(stamp(leap), "2024-02-29 00:00:00Z");
    }

    #[test]
    fn a_log_past_its_limit_is_set_aside_and_started_again() {
        let dir = std::env::temp_dir().join(format!("rostod-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("rostod.log");

        let line = "x".repeat(1000) + "\n";
        for _ in 0..70 {
            append(&file, &line).unwrap();
        }
        assert!(
            dir.join("rostod.log.old").is_file(),
            "the full log was kept"
        );
        let now = std::fs::metadata(&file).unwrap().len();
        assert!(now > 0 && now <= LIMIT, "a fresh log was started: {now}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
