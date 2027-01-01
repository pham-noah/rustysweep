//! Leftover folders in AppData from apps that are no longer installed (#13). The list is a
//! suggestion only: the items are unticked, and only old, big folders are kept by the scan.
//!
//! Roomy's thresholds and never-list are used here (#13): a leftover is a folder untouched for
//! at least 90 days and at least 50 MB.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::discover::Item;
use crate::{platform, safety, Roots};

/// A leftover folder must not have changed for this many days (Roomy's 3 months, #13).
pub const MIN_AGE_DAYS: u32 = 90;

/// The scan only lists leftover folders at least this big (Roomy's 50 MB, #13).
pub const MIN_BYTES: u64 = 50 * 1024 * 1024;

/// Folder names in AppData that are never offered as leftovers, sorted lowercase (Roomy's list
/// plus our own folder, #13).
const NEVER: &[&str] = &[
    "adobe",
    "amd",
    "application data",
    "ati",
    "battle.net",
    "bravesoftware",
    "chromium",
    "code",
    "comms",
    "connecteddevicesplatform",
    "crashdumps",
    "d3dscache",
    "discord",
    "downloaded installations",
    "electronic arts",
    "elevateddiagnostics",
    "epicgameslauncher",
    "gog.com",
    "google",
    "history",
    "intel",
    "isolatedstorage",
    "java",
    "microsoft",
    "microsoft help",
    "microsoft_corporation",
    "microsoftedge",
    "mozilla",
    "node-gyp",
    "npm",
    "npm-cache",
    "nuget",
    "nvidia",
    "nvidia corporation",
    "opera software",
    "oracle",
    "package cache",
    "packages",
    "pip",
    "placeholdertilelogofolder",
    "pnpm",
    "pnpm-cache",
    "programs",
    "publishers",
    "python",
    "realtek",
    "riot games",
    "rustysweep",
    "slack",
    "spotify",
    "squirreltemp",
    "steam",
    "sun",
    "temp",
    "ubisoft game launcher",
    "virtualstore",
    "vivaldi",
    "windows",
    "yarn",
];

/// Lowercase letters and digits only, the form installed names and folder names are compared in.
fn normalize(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

fn add_name(out: &mut HashSet<String>, raw: &str) {
    let n = normalize(raw);
    if n.chars().count() >= 3 {
        out.insert(n);
    }
}

/// Names Windows knows as installed: Uninstall registry entries, program folders and package
/// folders, normalized for the contains check. Empty off Windows.
#[cfg(windows)]
pub fn installed_names() -> HashSet<String> {
    win::installed()
}

#[cfg(not(windows))]
pub fn installed_names() -> HashSet<String> {
    HashSet::new()
}

#[cfg(windows)]
mod win {
    use super::*;

    use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_READ, REG_EXPAND_SZ, REG_SZ, RegCloseKey,
        RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
    };

    const UNINSTALL: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            unsafe { RegCloseKey(self.0) };
        }
    }

    fn open(hive: HKEY, path: &str, access: u32) -> Option<Key> {
        let w = wide(path);
        let mut h: HKEY = std::ptr::null_mut();
        let rc = unsafe { RegOpenKeyExW(hive, w.as_ptr(), 0, access, &mut h) };
        (rc == ERROR_SUCCESS).then_some(Key(h))
    }

    /// One string value of a key, or None when it is missing or another kind.
    fn string_value(key: &Key, name: &str) -> Option<String> {
        let wname = wide(name);
        let mut kind = 0u32;
        let mut size = 0u32;
        let rc = unsafe { RegQueryValueExW(key.0, wname.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut size) };
        if rc != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut bytes = vec![0u8; size as usize];
        let rc = unsafe { RegQueryValueExW(key.0, wname.as_ptr(), std::ptr::null(), &mut kind, bytes.as_mut_ptr(), &mut size) };
        if rc != ERROR_SUCCESS || (kind != REG_SZ && kind != REG_EXPAND_SZ) {
            return None;
        }
        let units: Vec<u16> = bytes[..(size as usize).min(bytes.len())]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string())
    }

    fn subkey_names(key: &Key) -> Vec<String> {
        let mut out = Vec::new();
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 512];
            let mut len = name.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(
                    key.0,
                    index,
                    name.as_mut_ptr(),
                    &mut len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            index += 1;
            if rc != ERROR_SUCCESS {
                continue;
            }
            out.push(String::from_utf16_lossy(&name[..(len as usize).min(name.len())]));
        }
        out
    }

    /// Subkey names and the string values of each entry under one hive's Uninstall key.
    fn uninstall(hive: HKEY, out: &mut HashSet<String>) {
        let Some(key) = open(hive, UNINSTALL, KEY_READ) else { return };
        for sub in subkey_names(&key) {
            add_name(out, &sub);
            let path = format!("{UNINSTALL}\\{sub}");
            let w = wide(&path);
            let mut h: HKEY = std::ptr::null_mut();
            if unsafe { RegOpenKeyExW(hive, w.as_ptr(), 0, KEY_QUERY_VALUE, &mut h) } != ERROR_SUCCESS {
                continue;
            }
            let child = Key(h);
            for value in ["DisplayName", "Publisher"] {
                if let Some(s) = string_value(&child, value) {
                    add_name(out, &s);
                }
            }
            if let Some(loc) = string_value(&child, "InstallLocation") {
                let trimmed = loc.trim_end_matches(['\\', '/']);
                if let Some(leaf) = Path::new(trimmed).file_name() {
                    add_name(out, &leaf.to_string_lossy());
                }
            }
        }
    }

    /// Direct child folder names of the program roots and of UWP package folders.
    fn folders(out: &mut HashSet<String>) {
        let mut dirs: Vec<(PathBuf, bool)> = Vec::new();
        if let Some(p) = std::env::var_os("ProgramFiles") {
            dirs.push((PathBuf::from(p), false));
        }
        if let Some(p) = std::env::var_os("ProgramFiles(x86)") {
            dirs.push((PathBuf::from(p), false));
        }
        if let Some(p) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(p);
            dirs.push((local.join("Programs"), false));
            dirs.push((local.join("Packages"), true));
        }
        for (dir, packages) in dirs {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                let kept = if packages { name.split('_').next().unwrap_or(&name) } else { &name };
                add_name(out, kept);
            }
        }
    }

    pub(super) fn installed() -> HashSet<String> {
        let mut out = HashSet::new();
        uninstall(HKEY_CURRENT_USER, &mut out);
        uninstall(HKEY_LOCAL_MACHINE, &mut out);
        folders(&mut out);
        out
    }
}

/// Direct child folders of the two AppData roots that look like leftovers of uninstalled apps
/// (#13): not a system or known-app folder, not matching an installed name, old enough, and not
/// overlapping any folder an item already covers.
pub fn candidates(roots: &Roots, installed: &HashSet<String>, items: &[Item], now: SystemTime) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let min_age = Duration::from_secs(u64::from(MIN_AGE_DAYS) * 86_400);
    for root in [&roots.local_app_data, &roots.app_data] {
        if root.as_os_str().is_empty() {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(root) else { continue };
        for e in rd.flatten() {
            if platform::entry_is_reparse(&e) {
                continue;
            }
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.starts_with('{') {
                continue;
            }
            if NEVER.contains(&name.to_ascii_lowercase().as_str()) {
                continue;
            }
            let norm = normalize(&name);
            if norm.chars().count() < 4 {
                continue;
            }
            if installed
                .iter()
                .any(|i| i.chars().count() >= 4 && (norm.contains(i.as_str()) || i.contains(&norm)))
            {
                continue;
            }
            let dir = e.path();
            let Ok(modified) = std::fs::metadata(&dir).and_then(|m| m.modified()) else { continue };
            // a folder that changed less than 90 days ago (or has a time in the future) is in use
            if now.duration_since(modified).map(|age| age < min_age).unwrap_or(true) {
                continue;
            }
            if items
                .iter()
                .any(|it| it.dirs.iter().any(|d| safety::under(&dir, d) || safety::under(d, &dir)))
            {
                continue;
            }
            out.push(dir);
        }
    }
    out.sort();
    out
}
