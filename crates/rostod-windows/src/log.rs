//! A small diagnostic log, for the failures nobody is looking at: `%LOCALAPPDATA%\CodeGator\Rostod\rostod.log`.
//!
//! One line per failure, newest last. When the file passes [`LIMIT`] it is set aside as `rostod.log.1`, the one that
//! was there becomes `rostod.log.2`, and so on; at most [`LOGS`] files exist, and the oldest is deleted to make room,
//! so the log never grows without bound.

use std::fmt::Display;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// How big the log may get before it is set aside, in bytes.
const LIMIT: u64 = 64 * 1024;

/// How many log files there are at most: the current one and the ones set aside.
const LOGS: u32 = 4;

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
        roll(path)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

/// `rostod.log` with `.n` after it: the log set aside `n` times ago.
fn numbered(path: &Path, n: u32) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{n}"));
    name.into()
}

/// Make room for a new log: the oldest set-aside one goes, each of the others moves along one, and the current
/// one becomes the newest of the set-aside.
fn roll(path: &Path) -> std::io::Result<()> {
    let oldest = numbered(path, LOGS - 1);
    if oldest.exists() {
        std::fs::remove_file(&oldest)?;
    }
    for n in (1..LOGS - 1).rev() {
        let from = numbered(path, n);
        if from.exists() {
            std::fs::rename(&from, numbered(path, n + 1))?;
        }
    }
    std::fs::rename(path, numbered(path, 1))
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
    fn the_log_rolls_through_at_most_four_files() {
        let dir = std::env::temp_dir().join(format!("rostod-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("rostod.log");

        // enough to fill many logs over: each line is 1 000 bytes, so about 64 of them fill one
        for n in 0..640 {
            append(&file, &format!("{n:04} {}\n", "x".repeat(994))).unwrap();
        }
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["rostod.log", "rostod.log.1", "rostod.log.2", "rostod.log.3"],
            "four files, no more, and no gaps"
        );
        for name in &names {
            let size = std::fs::metadata(dir.join(name)).unwrap().len();
            assert!(size > 0 && size <= LIMIT + 1000, "{name} is {size} bytes");
        }
        // the newest lines are in the current log, older ones further along
        let first_of = |name: &str| {
            let text = std::fs::read_to_string(dir.join(name)).unwrap();
            text.lines().next().unwrap()[..4].parse::<u32>().unwrap()
        };
        assert!(first_of("rostod.log") > first_of("rostod.log.1"));
        assert!(first_of("rostod.log.1") > first_of("rostod.log.2"));
        assert!(first_of("rostod.log.2") > first_of("rostod.log.3"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
