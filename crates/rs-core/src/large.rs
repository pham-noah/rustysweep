//! The largest files in the user's own folder: the read-only answer to "what is using the
//! space" for the files no cache rule explains. It never deletes anything.
//!
//! The walk itself is the scan's: `scan::big_files` lists each folder once with the bulk
//! directory call, takes the sizes from that listing, and spreads the folders over a small
//! pool of workers. On a real profile that is seconds, where a folder-by-folder walk ran out of
//! its budget after twelve thousand folders.

use std::path::PathBuf;
use std::time::Duration;

use crate::{Roots, scan};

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
    large_files_tracked(roots, min_bytes, budget, limit, None)
}

/// Like [`large_files`], and adds every folder the walk opens to `live` as it goes, so the page
/// can say how far it has come while it runs.
pub fn large_files_tracked(roots: &Roots, min_bytes: u64, budget: Duration, limit: usize, live: Option<&std::sync::atomic::AtomicU64>) -> Report {
    let r = scan::big_files(std::slice::from_ref(&roots.user_profile), min_bytes, budget, limit, live);
    Report {
        files: r.files.into_iter().map(|f| LargeFile { path: f.path, bytes: f.bytes }).collect(),
        partial: r.partial,
        folders: r.folders,
    }
}
