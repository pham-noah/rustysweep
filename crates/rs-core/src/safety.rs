//! What may never be touched, as code rather than as a comment. Every folder the cleaner is about
//! to clear is checked here first, and a folder that fails one check refuses its whole item.

use std::path::{Path, PathBuf};

use crate::Roots;

/// The leaf names of the cache folders a layout may hand to the cleaner. Nothing else is a layout target.
pub const CACHE_LEAVES: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnCache",
    "DawnGraphiteCache",
    "GrShaderCache",
    "ShaderCache",
    "ScriptCache",
    "GPUPersistentCache",
    "cache2",
    "startupCache",
];

/// Names a rule may never clean, whatever path they sit at: the user's own folders, the system and
/// the folders that hold a program's settings rather than its caches.
const FORBIDDEN_LEAVES: &[&str] = &[
    "Documents",
    "Desktop",
    "Downloads",
    "Pictures",
    "Videos",
    "Music",
    "OneDrive",
    "Windows",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
    "System32",
    "AppData",
    "Local",
    "Roaming",
    "LocalLow",
    "Profiles",
    "User Data",
    "EBWebView",
    "Default",
    "Start Menu",
    "Startup",
];

/// A path's Windows spelling for comparison: lowercase, backslashes, no trailing separator.
pub fn norm(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// `path` is `root` or lies under it, by spelling.
pub fn under(path: &Path, root: &Path) -> bool {
    let (p, r) = (norm(path), norm(root));
    if r.is_empty() {
        return false;
    }
    p == r || p.starts_with(&format!("{r}\\"))
}

/// The folders that are never cleaned and that no target may lie under.
pub fn protected_roots(roots: &Roots) -> Vec<PathBuf> {
    let up = &roots.user_profile;
    let sd = &roots.system_drive;
    let mut v = vec![
        up.join("Documents"),
        up.join("Desktop"),
        up.join("Downloads"),
        up.join("Pictures"),
        up.join("Videos"),
        up.join("Music"),
        up.join("OneDrive"),
        up.join("OneDrive - Personal"),
        sd.join("Windows"),
        sd.join("Program Files"),
        sd.join("Program Files (x86)"),
        sd.join("ProgramData"),
    ];
    if let Some(od) = &roots.one_drive {
        v.push(od.clone());
    }
    v
}

/// Whether `path` is the profile root or an apps-data root itself, or lies under a protected root.
pub fn is_protected(path: &Path, roots: &Roots) -> bool {
    if path.as_os_str().is_empty() {
        return true;
    }
    let p = norm(path);
    if p == norm(&roots.user_profile) || p == norm(&roots.local_app_data) || p == norm(&roots.app_data) {
        return true;
    }
    protected_roots(roots).iter().any(|r| under(path, r))
}

/// Checks a folder a layout found (it has to be one of [`CACHE_LEAVES`]).
pub fn check_layout_target(dir: &Path, roots: &Roots) -> Result<(), String> {
    let leaf = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if !CACHE_LEAVES.contains(&leaf) {
        return Err(format!("{} is not a cache folder this program cleans", dir.display()));
    }
    common(dir, roots)
}

/// Checks a folder a rule names.
pub fn check_rule_target(dir: &Path, roots: &Roots) -> Result<(), String> {
    let leaf = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if leaf.is_empty() || FORBIDDEN_LEAVES.iter().any(|f| f.eq_ignore_ascii_case(leaf)) {
        return Err(format!("{} is a folder that is never cleaned", dir.display()));
    }
    common(dir, roots)
}

/// Checks a leftover folder directly under `LocalAppData` or `AppData` (#13).
pub fn check_leftover_target(dir: &Path, roots: &Roots) -> Result<(), String> {
    let direct = dir.parent().is_some_and(|p| {
        (!roots.local_app_data.as_os_str().is_empty() && norm(p) == norm(&roots.local_app_data))
            || (!roots.app_data.as_os_str().is_empty() && norm(p) == norm(&roots.app_data))
    });
    if !direct {
        return Err(format!("{} is not directly inside an AppData folder", dir.display()));
    }
    let leaf = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if leaf.is_empty() || FORBIDDEN_LEAVES.iter().any(|f| f.eq_ignore_ascii_case(leaf)) {
        return Err(format!("{} is a folder that is never cleaned", dir.display()));
    }
    common(dir, roots)
}

/// Checks a folder inside a Recycle Bin (`<drive>:\$Recycle.Bin\<sid>`).
pub fn check_recycle_target(dir: &Path, roots: &Roots) -> Result<(), String> {
    let is_bin_child = dir.parent().and_then(|p| p.file_name()).map(|n| n.to_str().map(|s| s.eq_ignore_ascii_case("$Recycle.Bin")).unwrap_or(false)).unwrap_or(false);
    if !is_bin_child {
        return Err(format!("{} is not a folder inside a Recycle Bin", dir.display()));
    }
    common(dir, roots)
}

fn common(dir: &Path, roots: &Roots) -> Result<(), String> {
    if !dir.is_absolute() || dir.parent().is_none() {
        return Err(format!("{} is not a folder below a drive", dir.display()));
    }
    if is_protected(dir, roots) {
        return Err(format!("{} is in a folder that is never cleaned", dir.display()));
    }
    if crate::platform::is_reparse(dir) {
        return Err(format!("{} is a link; links are not followed", dir.display()));
    }
    Ok(())
}
