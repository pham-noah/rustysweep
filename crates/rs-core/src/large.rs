//! The largest files in the user's own folder: the read-only answer to "what is using the
//! space" for the files no cache rule explains. It never deletes anything.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::{platform, Roots};

/// Files below this are not listed.
pub const MIN_BYTES: u64 = 50_000_000;
/// Rows the page shows at most.
pub const MAX_ROWS: usize = 50;
/// How long the walk may take before it stops and says it stopped early.
pub const BUDGET: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LargeFile {
    pub path: PathBuf,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    /// The biggest files, largest first, at most `limit` of them.
    pub files: Vec<LargeFile>,
    /// Set when the time budget ran out before the whole folder was walked.
    pub partial: bool,
    /// Folders the walk opened, for the "looked in" line.
    pub folders: u64,
}

/// Walks `roots.user_profile` and returns the files of at least `min_bytes`, largest first.
pub fn large_files(roots: &Roots, min_bytes: u64, budget: Duration, limit: usize) -> Report {
    let start = Instant::now();
    let mut report = Report::default();
    let mut found: Vec<LargeFile> = Vec::new();
    walk(&roots.user_profile, min_bytes, budget, start, &mut report, &mut found);
    found.sort_by_key(|f| std::cmp::Reverse(f.bytes));
    found.truncate(limit);
    report.files = found;
    report
}

fn walk(dir: &Path, min_bytes: u64, budget: Duration, start: Instant, report: &mut Report, found: &mut Vec<LargeFile>) {
    if report.partial {
        return;
    }
    if start.elapsed() > budget {
        report.partial = true;
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    report.folders += 1;
    for e in rd.flatten() {
        if start.elapsed() > budget {
            report.partial = true;
            return;
        }
        // A link is not followed: a junction could lead out of the user's folder or loop.
        if platform::entry_is_reparse(&e) {
            continue;
        }
        let Ok(md) = e.metadata() else {
            continue;
        };
        let p = e.path();
        if md.is_dir() {
            walk(&p, min_bytes, budget, start, report, found);
            if report.partial {
                return;
            }
        } else if md.is_file() && md.len() >= min_bytes {
            found.push(LargeFile { path: p, bytes: md.len() });
        }
    }
}
