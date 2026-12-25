//! Deleting the contents of checked cache folders, and nothing else.
//!
//! The folders themselves stay. A link is never followed. A folder that fails the safety check
//! refuses its whole item before anything is deleted. A file that cannot be deleted is reported
//! and left alone.

use std::fs;
use std::path::{Path, PathBuf};

use crate::log::Log;
use crate::platform;
use crate::safety;
use crate::scan::Found;
use crate::Roots;

#[derive(Debug, Default)]
pub struct Outcome {
    pub freed: u64,
    pub removed_files: u64,
    pub removed_dirs: u64,
    pub skipped: Vec<Skipped>,
    /// Set when the whole item was refused before any delete: a program is running, or a folder
    /// failed the safety check.
    pub refused: Option<String>,
}

#[derive(Debug)]
pub struct Skipped {
    pub path: PathBuf,
    pub why: String,
}

/// Cleans one item: every cache folder of it should have been checked by the caller's scan.
pub fn clean(found: &Found, roots: &Roots, mut log: Option<&mut Log>) -> Outcome {
    let mut out = Outcome::default();
    if let Some(why) = found.running {
        out.refused = Some(format!("{} is running ({why}); close it first", found.item.title));
        return out;
    }

    let is_rule = found.item.id.starts_with("rule:");
    let is_recycle = found.item.id.starts_with("recycle:");
    // Check every folder before touching any of them: one bad folder refuses the whole item.
    for d in &found.item.dirs {
        let checked = if is_rule {
            safety::check_rule_target(d, roots)
        } else if is_recycle {
            safety::check_recycle_target(d, roots)
        } else {
            safety::check_layout_target(d, roots)
        };
        if let Err(e) = checked {
            out.refused = Some(e);
            return out;
        }
    }

    for d in &found.item.dirs {
        if !d.is_dir() {
            continue;
        }
        clear_dir(d, &mut out, &mut log);
    }

    if let Some(l) = log.as_deref_mut() {
        l.note(&format!(
            "{}: freed {} bytes in {} files, removed {} folders, skipped {}",
            found.item.title,
            out.freed,
            out.removed_files,
            out.removed_dirs,
            out.skipped.len()
        ));
    }
    out
}

fn clear_dir(dir: &Path, out: &mut Outcome, log: &mut Option<&mut Log>) {
    let Ok(rd) = fs::read_dir(dir) else {
        out.skipped.push(Skipped { path: dir.to_path_buf(), why: "cannot be read".into() });
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if platform::is_reparse(&p) {
            out.skipped.push(Skipped { path: p, why: "a link, not followed".into() });
            continue;
        }
        let Ok(md) = fs::symlink_metadata(&p) else {
            out.skipped.push(Skipped { path: p, why: "cannot be read".into() });
            continue;
        };
        if md.is_dir() {
            clear_dir(&p, out, log);
            match fs::remove_dir(&p) {
                Ok(()) => out.removed_dirs += 1,
                Err(e) => {
                    // 145 on Windows: the folder still holds a file that was skipped
                    let why = if e.raw_os_error() == Some(145) {
                        "kept: it still holds files that were skipped".into()
                    } else {
                        format!("could not be removed: {e}")
                    };
                    out.skipped.push(Skipped { path: p, why });
                }
            }
        } else {
            let size = md.len();
            match fs::remove_file(&p) {
                Ok(()) => {
                    out.freed += size;
                    out.removed_files += 1;
                    if let Some(l) = log.as_deref_mut() {
                        l.deleted(&p);
                    }
                }
                Err(e) => out.skipped.push(Skipped { path: p, why: format!("could not be removed: {e}") }),
            }
        }
    }
}
