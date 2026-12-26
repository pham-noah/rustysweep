//! Sizing what was found, without changing anything.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{discover::Item, platform};

/// Whether another program holds a file open. Tests hand in their own.
pub trait OpenProbe: Send + Sync {
    fn is_open(&self, file: &Path) -> bool;
}

/// The real probe: tries the file with no sharing allowed.
pub struct RealProbe;

impl OpenProbe for RealProbe {
    fn is_open(&self, file: &Path) -> bool {
        platform::file_is_open(file)
    }
}

/// Never says open.
pub struct NeverOpen;

impl OpenProbe for NeverOpen {
    fn is_open(&self, _file: &Path) -> bool {
        false
    }
}

#[derive(Clone)]
pub struct DirStat {
    pub dir: PathBuf,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Clone)]
pub struct Found {
    pub item: Item,
    pub dirs: Vec<DirStat>,
    pub bytes: u64,
    pub files: u64,
    /// Why this item must be skipped whole, when a program of it is running.
    pub running: Option<&'static str>,
}

pub struct Report {
    pub found: Vec<Found>,
    /// Set when the time budget ran out before everything was sized.
    pub partial: bool,
}

/// How many files of a cache folder are tried for an open handle before calling the program idle.
const SAMPLE: usize = 8;

/// Sizes every item. `budget` caps the whole scan; when it runs out, what was not finished is left
/// out and `partial` says so.
pub fn scan(items: Vec<Item>, budget: Duration, probe: Arc<dyn OpenProbe>) -> Report {
    let deadline = Instant::now() + budget;
    let mut found = Vec::new();
    let mut partial = false;

    for item in items {
        if Instant::now() >= deadline {
            partial = true;
            break;
        }
        let running = running_reason(&item, probe.as_ref());
        let mut dirs = Vec::new();
        let (mut bytes, mut files) = (0u64, 0u64);
        let mut complete = true;
        for d in &item.dirs {
            let s = size_dir(d, deadline);
            if !s.complete {
                complete = false;
                break;
            }
            dirs.push(DirStat { dir: d.clone(), bytes: s.bytes, files: s.files });
            bytes += s.bytes;
            files += s.files;
        }
        if !complete {
            partial = true;
            break;
        }
        found.push(Found { item, dirs, bytes, files, running });
    }

    Report { found, partial }
}

struct Size {
    bytes: u64,
    files: u64,
    complete: bool,
}

fn size_dir(dir: &Path, deadline: Instant) -> Size {
    let mut s = Size { bytes: 0, files: 0, complete: true };
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if Instant::now() >= deadline {
            s.complete = false;
            return s;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if platform::entry_is_reparse(&e) {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                stack.push(e.path());
            } else {
                s.bytes += md.len();
                s.files += 1;
            }
        }
    }
    s
}

fn running_reason(item: &Item, probe: &dyn OpenProbe) -> Option<&'static str> {
    // a rule (Temp, a package cache) or a Recycle Bin is not one program: a file open in it does
    // not mean the rest is in use
    if item.id.starts_with("rule:") || item.id.starts_with("recycle:") {
        return None;
    }
    for m in &item.markers {
        if m.is_file() && probe.is_open(m) {
            return Some("its lock file is held open");
        }
    }
    for d in &item.dirs {
        for f in sample_files(d) {
            if probe.is_open(&f) {
                return Some("a file in its cache is open");
            }
        }
    }
    None
}

/// A few files of a cache folder, top level first, for the open check.
fn sample_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    let mut looked_into = 0usize;
    while let Some(d) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if out.len() >= SAMPLE {
                return out;
            }
            if platform::entry_is_reparse(&e) {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => {
                    looked_into += 1;
                    if looked_into <= 4 {
                        dirs.push(e.path());
                    }
                }
                Ok(_) => out.push(e.path()),
                Err(_) => {}
            }
        }
    }
    out
}
