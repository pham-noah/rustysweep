//! The append-only record of what a clean deleted.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Log {
    /// Buffered: one deleted file is one line, and a clean of a big cache writes tens of
    /// thousands of them. The buffer flushes on drop (or when full).
    file: BufWriter<File>,
    path: PathBuf,
}

impl Log {
    /// Opens (or makes) the log at `path`, appending to what is there.
    pub fn open(path: &Path) -> std::io::Result<Log> {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p)?;
        }
        let file = BufWriter::new(OpenOptions::new().create(true).append(true).open(path)?);
        Ok(Log { file, path: path.to_path_buf() })
    }

    /// Writes out everything still buffered; a clean calls it when it is done.
    pub fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub freed: u64,
    /// The timestamp of the last clean, as the log wrote it (`2026-12-27T14:03:11Z`).
    pub last: String,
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
