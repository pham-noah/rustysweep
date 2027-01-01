//! Deleting the contents of checked cache folders, and nothing else.
//!
//! The folders themselves stay. A link is never followed. A folder that fails the safety check
//! refuses its whole item before anything is deleted. A file that cannot be deleted is reported
//! and left alone. A program that looks running is asked about again right before the item is
//! deleted: the scan's answer may be minutes old, and a browser opened since must keep its cache.
//! A rule may also say that only files older than some days go (Temporary files: installers,
//! updates and unpacked archives still need the newer ones) and which folder names to leave
//! alone; a folder that still holds something left behind is kept as it is.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::discover::Item;
use crate::log::Log;
use crate::platform;
use crate::safety;
use crate::scan::{self, Found, OpenProbe};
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

/// What an item's rule leaves in place: files changed after `cutoff`, and folders named in `keep`.
struct Leave {
    cutoff: Option<u64>,
    keep: Vec<String>,
}

impl Leave {
    fn from_item(it: &Item, now: u64) -> Leave {
        let cutoff = it.min_age_days.map(|d| now.saturating_sub(u64::from(d) * 86_400));
        Leave { cutoff, keep: it.keep.clone() }
    }

    fn kept_dir(&self, name: &OsStr) -> bool {
        let name = name.to_string_lossy();
        self.keep.iter().any(|k| k.eq_ignore_ascii_case(&name))
    }

    /// A file nobody has touched for longer than the rule's days may go; a newer one stays.
    /// The later of creation and last write decides: a file unpacked from a zip or by an
    /// installer keeps the write date it had in the package and can be two minutes old in Temp
    /// while looking two years old.
    fn too_new(&self, md: &fs::Metadata) -> bool {
        let Some(cutoff) = self.cutoff else { return false };
        let secs = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs());
        let Some(modified) = secs(md.modified()) else {
            // Windows could not tell when it was last written: treat it as current, leave it
            return true;
        };
        let created = secs(md.created()).unwrap_or(0);
        modified.max(created) > cutoff
    }
}

/// Cleans one item: every cache folder of it should have been checked by the caller's scan. The
/// probe is asked again here, right before anything is deleted.
pub fn clean(found: &Found, roots: &Roots, probe: &dyn OpenProbe, log: Option<&mut Log>) -> Outcome {
    clean_with(found, roots, probe, log, &mut |_| {})
}

/// Same as `clean`, calling `step` with the running totals after every entry it removes or
/// leaves, so a window can show how far along the clean is.
pub fn clean_with(found: &Found, roots: &Roots, probe: &dyn OpenProbe, mut log: Option<&mut Log>, step: &mut dyn FnMut(&Outcome)) -> Outcome {
    let mut out = Outcome::default();
    // The scan's `running` answer is not trusted here: a program opened after the scan must keep
    // its cache, and one closed since the scan may be cleaned.
    if let Some(why) = scan::running_reason(&found.item, probe) {
        out.refused = Some(format!("{} is running ({why}); close it first", found.item.title));
        return out;
    }

    let is_rule = found.item.id.starts_with("rule:");
    let is_recycle = found.item.id.starts_with("recycle:");
    let is_leftover = found.item.id.starts_with("leftover:");
    // Check every folder before touching any of them: one bad folder refuses the whole item.
    for d in &found.item.dirs {
        let checked = if is_rule {
            safety::check_rule_target(d, roots)
        } else if is_recycle {
            safety::check_recycle_target(d, roots)
        } else if is_leftover {
            safety::check_leftover_target(d, roots)
        } else {
            safety::check_layout_target(d, roots)
        };
        if let Err(e) = checked {
            out.refused = Some(e);
            return out;
        }
    }

    let leave = Leave::from_item(&found.item, scan::now_unix());
    for d in &found.item.dirs {
        if !d.is_dir() {
            continue;
        }
        clear_dir(d, &mut out, &mut log, &leave, step);
    }
    step(&out);

    if let Some(l) = log {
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

/// Clears what may go inside `dir`, returns whether anything in it was left behind.
fn clear_dir(dir: &Path, out: &mut Outcome, log: &mut Option<&mut Log>, leave: &Leave, step: &mut dyn FnMut(&Outcome)) -> bool {
    let mut left = false;
    let Ok(rd) = fs::read_dir(dir) else {
        out.skipped.push(Skipped { path: dir.to_path_buf(), why: "cannot be read".into() });
        return true;
    };
    for e in rd.flatten() {
        let p = e.path();
        'entry: {
            if platform::is_reparse(&p) {
                out.skipped.push(Skipped { path: p, why: "a link, not followed".into() });
                left = true;
                break 'entry;
            }
            let Ok(md) = fs::symlink_metadata(&p) else {
                out.skipped.push(Skipped { path: p, why: "cannot be read".into() });
                left = true;
                break 'entry;
            };
            if md.is_dir() {
                if leave.kept_dir(&e.file_name()) {
                    left = true;
                    break 'entry;
                }
                // A folder goes only when nothing was left inside it (a newer file, a link, a file
                // that could not be deleted): its newest file decides it, not its own date.
                if clear_dir(&p, out, log, leave, step) {
                    left = true;
                    break 'entry;
                }
                match fs::remove_dir(&p) {
                    Ok(()) => out.removed_dirs += 1,
                    Err(e) => {
                        left = true;
                        out.skipped.push(Skipped { path: p, why: format!("could not be removed: {e}") });
                    }
                }
            } else {
                if leave.too_new(&md) {
                    left = true;
                    break 'entry;
                }
                let size = md.len();
                match fs::remove_file(&p) {
                    Ok(()) => {
                        out.freed += size;
                        out.removed_files += 1;
                        if let Some(l) = log.as_deref_mut() {
                            l.deleted(&p);
                        }
                    }
                    Err(e) => {
                        left = true;
                        out.skipped.push(Skipped { path: p, why: format!("could not be removed: {e}") });
                    }
                }
            }
        }
        step(out);
    }
    left
}
