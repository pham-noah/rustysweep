//! What starts on its own when you sign in, as Task Manager sees it: the Run keys and the Startup
//! folders, with the on/off state Explorer keeps beside them under `StartupApproved`. Windows owns
//! that switch, so a switched-off entry stays where it is, Task Manager shows the same state, and
//! nothing is ever deleted. Only the current account's own entries can be switched without an
//! administrator; the rest are listed as they are.

use std::path::{Path, PathBuf};

/// Where an entry lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
    User,
    /// `HKLM\Software\Microsoft\Windows\CurrentVersion\Run`
    Machine,
    /// `HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run`
    Machine32,
    /// The current account's Startup folder.
    UserFolder,
    /// The Startup folder shared by every account.
    CommonFolder,
}

impl Source {
    pub const ALL: [Source; 5] = [Source::User, Source::Machine, Source::Machine32, Source::UserFolder, Source::CommonFolder];

    pub fn id(self) -> &'static str {
        match self {
            Source::User => "user",
            Source::Machine => "machine",
            Source::Machine32 => "machine32",
            Source::UserFolder => "user-folder",
            Source::CommonFolder => "common-folder",
        }
    }

    /// Whether an ordinary account, with no administrator, can switch this entry.
    pub fn editable(self) -> bool {
        matches!(self, Source::User | Source::UserFolder)
    }
}

/// One line of the page: a Run value or a file in a Startup folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The Run value's name, or the file's name in a Startup folder.
    pub name: String,
    /// The command line, or the file's full path for a folder entry.
    pub command: String,
    pub source: Source,
    pub enabled: bool,
}

/// Task Manager's 12-byte stamp: byte 0 is 2 when on and 3 when off, bytes 1 to 3 are padding, and
/// the 8 bytes after them are the FILETIME of the moment it was switched off (zero when on).
pub fn approval(enabled: bool, filetime: u64) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0] = if enabled { 2 } else { 3 };
    if !enabled {
        out[4..12].copy_from_slice(&filetime.to_le_bytes());
    }
    out
}

/// Whether a stamp, or the lack of one, means the entry runs at sign-in. Explorer runs what has
/// no stamp at all, which is why a missing value is "on".
pub fn approved(blob: &[u8]) -> bool {
    blob.first().is_none_or(|b| b & 1 == 0)
}

/// Now as a FILETIME: 100 ns ticks since 1601-01-01 UTC.
pub fn filetime_now() -> u64 {
    const EPOCH: u64 = 11_644_473_600;
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (d.as_secs() + EPOCH) * 10_000_000 + u64::from(d.subsec_nanos()) / 100
}

/// A stable id for one entry, for the window's element ids: `user:OneDrive`.
pub fn id_of(entry: &Entry) -> String {
    format!("{}:{}", entry.source.id(), entry.name)
}

/// Every entry, yours first, then the ones an administrator would have to switch; inside each
/// half the ones that run at sign-in come before the ones already off, then by name.
pub fn sorted(mut entries: Vec<Entry>) -> Vec<Entry> {
    entries.sort_by(|a, b| {
        b.source
            .editable()
            .cmp(&a.source.editable())
            .then(b.enabled.cmp(&a.enabled))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.source.id().cmp(b.source.id()))
    });
    entries
}

#[cfg(windows)]
mod win {
    use super::*;

    use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_READ, KEY_SET_VALUE, REG_BINARY, REG_EXPAND_SZ, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };

    const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const RUN32_KEY: &str = "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run";
    pub(super) const APPROVED_RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
    const APPROVED_RUN32: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run32";
    const APPROVED_FOLDER: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder";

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

    /// Every string value under a Run key, in the order Windows keeps them.
    fn run_values(hive: HKEY, path: &str) -> Vec<(String, String)> {
        let Some(key) = open(hive, path, KEY_READ) else { return Vec::new() };
        let mut out = Vec::new();
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 1024];
            let mut name_len = name.len() as u32;
            let mut kind = 0u32;
            let mut size = 2048u32;
            let mut bytes = vec![0u8; size as usize];
            let mut rc = unsafe {
                RegEnumValueW(key.0, index, name.as_mut_ptr(), &mut name_len, std::ptr::null(), &mut kind, bytes.as_mut_ptr(), &mut size)
            };
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc == ERROR_MORE_DATA {
                // the value is longer than the first guess: ask for the size it reported and try once more
                name_len = name.len() as u32;
                bytes = vec![0u8; size as usize];
                rc = unsafe {
                    RegEnumValueW(key.0, index, name.as_mut_ptr(), &mut name_len, std::ptr::null(), &mut kind, bytes.as_mut_ptr(), &mut size)
                };
            }
            if rc != ERROR_SUCCESS {
                index += 1;
                continue;
            }
            index += 1;
            if kind != REG_SZ && kind != REG_EXPAND_SZ {
                continue;
            }
            let value = String::from_utf16_lossy(&name[..(name_len as usize).min(name.len())]);
            let units: Vec<u16> = bytes[..(size as usize).min(bytes.len())].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let command = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
            if !value.is_empty() && !command.is_empty() {
                out.push((value, command));
            }
        }
        out
    }

    fn raw_value(hive: HKEY, path: &str, name: &str) -> Option<Vec<u8>> {
        let key = open(hive, path, KEY_QUERY_VALUE)?;
        let wname = wide(name);
        let mut kind = 0u32;
        let mut size = 0u32;
        let rc = unsafe { RegQueryValueExW(key.0, wname.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut size) };
        if rc != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut bytes = vec![0u8; size as usize];
        let rc = unsafe { RegQueryValueExW(key.0, wname.as_ptr(), std::ptr::null(), &mut kind, bytes.as_mut_ptr(), &mut size) };
        if rc != ERROR_SUCCESS {
            return None;
        }
        bytes.truncate(size as usize);
        Some(bytes)
    }

    /// The stamped state, or on when the key, the value or Explorer's stamp is missing.
    pub(super) fn approved_state(hive: HKEY, path: &str, name: &str) -> bool {
        raw_value(hive, path, name).as_deref().is_none_or(approved)
    }

    fn files_in(dir: &Path) -> Vec<(String, String)> {
        let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
        let mut out = Vec::new();
        for e in rd.flatten() {
            if e.file_type().map(|t| !t.is_file()).unwrap_or(true) {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            out.push((name, e.path().display().to_string()));
        }
        out
    }

    fn user_startup() -> PathBuf {
        std::env::var_os("APPDATA")
            .map(|a| PathBuf::from(a).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup"))
            .unwrap_or_default()
    }

    fn common_startup() -> PathBuf {
        std::env::var_os("ProgramData")
            .map(|p| PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs\\StartUp"))
            .unwrap_or_default()
    }

    fn approved_key(source: Source) -> &'static str {
        match source {
            Source::User | Source::Machine => APPROVED_RUN,
            Source::Machine32 => APPROVED_RUN32,
            Source::UserFolder | Source::CommonFolder => APPROVED_FOLDER,
        }
    }

    pub fn list() -> Vec<Entry> {
        let mut out = Vec::new();
        let regs: [(HKEY, &str, Source, HKEY); 3] = [
            (HKEY_CURRENT_USER, RUN_KEY, Source::User, HKEY_CURRENT_USER),
            (HKEY_LOCAL_MACHINE, RUN_KEY, Source::Machine, HKEY_LOCAL_MACHINE),
            (HKEY_LOCAL_MACHINE, RUN32_KEY, Source::Machine32, HKEY_LOCAL_MACHINE),
        ];
        for (hive, path, source, stamp_hive) in regs {
            for (name, command) in run_values(hive, path) {
                let enabled = approved_state(stamp_hive, approved_key(source), &name);
                out.push(Entry { name, command, source, enabled });
            }
        }
        let folders: [(PathBuf, Source, HKEY); 2] = [
            (user_startup(), Source::UserFolder, HKEY_CURRENT_USER),
            (common_startup(), Source::CommonFolder, HKEY_LOCAL_MACHINE),
        ];
        for (dir, source, stamp_hive) in folders {
            for (name, command) in files_in(&dir) {
                let enabled = approved_state(stamp_hive, approved_key(source), &name);
                out.push(Entry { name, command, source, enabled });
            }
        }
        super::sorted(out)
    }

    pub fn set_enabled(entry: &Entry, enabled: bool) -> Result<(), String> {
        if !entry.source.editable() {
            return Err("This entry starts for every account and needs an administrator.".into());
        }
        let path = wide(approved_key(entry.source));
        let mut h: HKEY = std::ptr::null_mut();
        let mut disposition = 0u32;
        let rc = unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, std::ptr::null(), 0, KEY_SET_VALUE, std::ptr::null(), &mut h, &mut disposition) };
        if rc != ERROR_SUCCESS {
            return Err(format!("Windows refused the change ({rc})."));
        }
        let key = Key(h);
        let wname = wide(&entry.name);
        let blob = approval(enabled, filetime_now());
        let rc = unsafe { RegSetValueExW(key.0, wname.as_ptr(), 0, REG_BINARY, blob.as_ptr(), blob.len() as u32) };
        if rc != ERROR_SUCCESS {
            return Err(format!("Windows refused the change ({rc})."));
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn delete_stamp(name: &str) {
        use windows_sys::Win32::System::Registry::RegDeleteValueW;
        if let Some(k) = open(HKEY_CURRENT_USER, APPROVED_RUN, KEY_SET_VALUE) {
            let wname = wide(name);
            unsafe { RegDeleteValueW(k.0, wname.as_ptr()) };
        }
    }

    #[cfg(test)]
    pub(super) fn stamp(state_path: &str, name: &str) -> Option<Vec<u8>> {
        raw_value(HKEY_CURRENT_USER, state_path, name)
    }
}

/// Every entry, yours first, then the ones an administrator would have to switch.
pub fn list() -> Vec<Entry> {
    #[cfg(windows)]
    {
        win::list()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Switches one of your own entries on or off the way Task Manager does. Fails for entries that
/// start for every account, which need an administrator.
pub fn set_enabled(entry: &Entry, enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::set_enabled(entry, enabled)
    }
    #[cfg(not(windows))]
    {
        let _ = (entry, enabled);
        Err("Startup entries can only be switched on Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;

    #[test]
    fn a_stamp_is_twelve_bytes_with_the_state_first_and_the_time_when_off() {
        let on = approval(true, 123);
        assert_eq!(on[0], 2);
        assert_eq!(&on[1..], &[0u8; 11]);
        assert!(approved(&on));
        let off = approval(false, 0x0102_0304_0506_0708);
        assert_eq!(off[0], 3);
        assert_eq!(&off[1..4], &[0, 0, 0]);
        assert_eq!(&off[4..], &0x0102_0304_0506_0708u64.to_le_bytes());
        assert!(!approved(&off));
        // no stamp at all, or a short one: Explorer runs it
        assert!(approved(&[]));
        assert!(approved(&[0]));
        // a four-byte stub written by some installers still only looks at the first byte
        assert!(!approved(&[3, 0, 0, 0]));
        assert!(approved(&[2, 0, 0, 0]));
    }

    #[test]
    fn now_is_a_sane_filetime() {
        let t = filetime_now();
        // 2024-01-01 in FILETIME is about 133.5 quadrillion ticks; anything near 1.7e18 is wrong
        assert!(t > 133_000_000_000_000_000, "{t}");
        assert!(t < 200_000_000_000_000_000, "{t}");
    }

    #[test]
    fn your_own_entries_come_before_the_ones_needing_an_administrator_and_off_ones_sink() {
        let e = |name: &str, source: Source, enabled: bool| Entry { name: name.into(), command: "x.exe".into(), source, enabled };
        let got = sorted(vec![
            e("Beta", Source::Machine, true),
            e("Alpha", Source::User, false),
            e("Gamma", Source::Machine, false),
            e("delta", Source::User, true),
            e("start.bat", Source::UserFolder, true),
        ]);
        let names: Vec<&str> = got.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["delta", "start.bat", "Alpha", "Beta", "Gamma"]);
        assert_eq!(id_of(&got[0]), "user:delta");
        assert_eq!(id_of(&got[1]), "user-folder:start.bat");
        assert!(Source::User.editable() && Source::UserFolder.editable());
        assert!(!Source::Machine.editable() && !Source::Machine32.editable() && !Source::CommonFolder.editable());
    }

    #[cfg(windows)]
    #[test]
    fn listing_the_real_machine_gives_entries_that_can_be_switched_or_locked() {
        let entries = list();
        assert!(entries.iter().all(|e| !e.name.is_empty() && !e.command.is_empty()));
        // anything editable is one of the two places this account owns
        assert!(entries.iter().filter(|e| e.source.editable()).all(|e| matches!(e.source, Source::User | Source::UserFolder)));
    }

    #[cfg(windows)]
    #[test]
    fn the_switch_round_trips_through_the_registry_and_is_removed_again() {
        let name = format!("rustysweep-test-{}", std::process::id());
        win::delete_stamp(&name);
        let entry = Entry { name: name.clone(), command: "test.exe".into(), source: Source::User, enabled: true };
        assert!(win::approved_state(HKEY_CURRENT_USER, win::APPROVED_RUN, &name), "no stamp means on");
        set_enabled(&entry, false).unwrap();
        assert!(!win::approved_state(HKEY_CURRENT_USER, win::APPROVED_RUN, &name));
        let blob = win::stamp(win::APPROVED_RUN, &name).expect("a stamp was written");
        assert_eq!(blob.len(), 12);
        assert_eq!(blob[0], 3);
        assert!(u64::from_le_bytes(blob[4..12].try_into().unwrap()) > 133_000_000_000_000_000);
        set_enabled(&entry, true).unwrap();
        assert!(win::approved_state(HKEY_CURRENT_USER, win::APPROVED_RUN, &name));
        win::delete_stamp(&name);
        assert!(win::stamp(win::APPROVED_RUN, &name).is_none(), "the test stamp is gone");
        // an all-users entry is refused rather than written without rights
        let locked = Entry { name, command: "x.exe".into(), source: Source::Machine, enabled: true };
        assert!(set_enabled(&locked, false).is_err());
    }
}

