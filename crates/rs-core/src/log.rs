//! The append-only record of what a clean deleted.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Past this the next clean rolls `clean.log` to `clean.1.log` and starts a fresh one, so the
/// log a scan reads for the running total stays small however many cleaners run.
pub const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;

pub struct Log {
    file: File,
    path: PathBuf,
}

/// Where `path` is rolled to when it grows past `MAX_LOG_BYTES`.
pub fn rolled(path: &Path) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "clean".into());
    path.with_file_name(format!("{stem}.1.log"))
}

/// The file the running receipt lives in, beside the log: it outlives the log rolling over.
fn receipt_path(log_path: &Path) -> PathBuf {
    log_path.with_file_name("clean.receipt")
}

impl Log {
    /// Opens (or makes) the log at `path`, appending to what is there. A log past `MAX_LOG_BYTES`
    /// is rolled to `clean.1.log` first (the older roll is replaced), so the file never grows
    /// without bound.
    pub fn open(path: &Path) -> std::io::Result<Log> {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p)?;
        }
        if fs::metadata(path).map(|m| m.len() >= MAX_LOG_BYTES).unwrap_or(false) {
            // the first roll after an upgrade: keep the totals the log already held in a receipt
            let rp = receipt_path(path);
            if !rp.exists()
                && let Ok(text) = fs::read_to_string(path)
                && let Some(r) = receipt(&text)
                && let Ok(json) = serde_json::to_string_pretty(&r)
            {
                let _ = fs::write(&rp, format!("{json}\n"));
            }
            let roll = rolled(path);
            let _ = fs::remove_file(&roll);
            // a roll that cannot happen (a lock on the file) leaves the log whole, never blocks the clean
            let _ = fs::rename(path, &roll);
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Log { file, path: path.to_path_buf() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn line(&mut self, kind: &str, what: &str) {
        let _ = writeln!(self.file, "{}\t{}\t{}", timestamp(), kind, what);
    }

    pub fn deleted(&mut self, path: &Path) {
        self.line("deleted", &path.display().to_string());
    }

    pub fn note(&mut self, what: &str) {
        self.line("note", what);
    }
}

/// What the clean log adds up to: every byte `clean()` has logged as freed, and when it last did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub freed: u64,
    /// The timestamp of the last clean, as the log wrote it (`2026-12-27T14:03:11Z`).
    pub last: String,
}

/// Reads the running receipt that sits beside `log_path`. A log from before receipts were kept
/// in their own file is added up from its notes once, so an upgrade loses no total.
pub fn load_receipt(log_path: &Path) -> Option<Receipt> {
    if let Ok(text) = fs::read_to_string(receipt_path(log_path))
        && let Ok(r) = serde_json::from_str::<Receipt>(&text)
    {
        return Some(r);
    }
    fs::read_to_string(log_path).ok().and_then(|t| receipt(&t))
}

/// Adds one finished clean to the running receipt beside `log_path` and saves it. The file is
/// written through a temp file beside it, the way settings are, so a crash cannot halve it.
pub fn add_receipt(log_path: &Path, freed: u64, at: &str) -> Receipt {
    let mut r = load_receipt(log_path).unwrap_or(Receipt { freed: 0, last: String::new() });
    r.freed = r.freed.saturating_add(freed);
    if !at.is_empty() {
        r.last = at.to_string();
    }
    let path = receipt_path(log_path);
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(&r) {
        let tmp = path.with_extension("receipt.tmp");
        if fs::write(&tmp, format!("{text}\n")).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
    r
}

/// Reads the `freed N bytes` note lines `clean()` writes; deleted lines and other notes are
/// skipped. `None` when the log holds no clean yet.
pub fn receipt(text: &str) -> Option<Receipt> {
    let mut freed = 0u64;
    let mut last = String::new();
    let mut any = false;
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(stamp), Some("note"), Some(what)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let Some((_, rest)) = what.split_once(": freed ") else { continue };
        let Some(n) = rest.split_whitespace().next().and_then(|n| n.parse::<u64>().ok()) else { continue };
        freed += n;
        last = stamp.to_string();
        any = true;
    }
    any.then_some(Receipt { freed, last })
}

/// Now, as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn timestamp() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    let (y, m, d) = civil_from_days(days as i64);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
}

/// Days since 1970-01-01 to a calendar date (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}
