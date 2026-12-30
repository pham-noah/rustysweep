//! The HKCU Run value behind "Start with Windows": one string naming the program to open when
//! the account signs in. `--uninstall` removes it, and the window points it at the current copy
//! after an update, because rustyfiles unpacks every add-on version in its own folder.

use std::path::Path;

/// The value's name under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub const NAME: &str = "RustySweep";

/// The Run key the current account's own startup entries live under.
pub const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

/// The command line written to the Run value: the quoted path, so a space in it does not split it.
pub fn command_for(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Writes the Run value for `exe`. `false` when the registry could not be written.
pub fn enable(exe: &Path) -> bool {
    #[cfg(windows)]
    {
        win::set(NAME, &command_for(exe))
    }
    #[cfg(not(windows))]
    {
        let _ = exe;
        false
    }
}

/// Removes the Run value; a value that is not there counts as removed.
pub fn disable() -> bool {
    #[cfg(windows)]
    {
        win::delete(NAME)
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// The command the Run value holds now, if it holds one.
pub fn command() -> Option<String> {
    #[cfg(windows)]
    {
        win::get(NAME)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Points the Run value at `exe` again when it exists and names another path. Does nothing when
/// the value is absent, so it never turns startup on by itself. `true` when it was rewritten.
pub fn refresh(exe: &Path) -> bool {
    refresh_value(NAME, exe)
}

fn refresh_value(name: &str, exe: &Path) -> bool {
    let want = command_for(exe);
    match value_of(name) {
        Some(have) if have != want => write_value(name, &want),
        _ => false,
    }
}

#[cfg(windows)]
fn value_of(name: &str) -> Option<String> {
    win::get(name)
}

#[cfg(not(windows))]
fn value_of(_name: &str) -> Option<String> {
    None
}

#[cfg(windows)]
fn write_value(name: &str, command: &str) -> bool {
    win::set(name, command)
}

#[cfg(not(windows))]
fn write_value(_name: &str, _command: &str) -> bool {
    false
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };

    use super::RUN_KEY;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open(access: u32) -> Option<HKEY> {
        let sub = wide(RUN_KEY);
        let mut key: HKEY = std::ptr::null_mut();
        let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, access, &mut key) };
        (rc == ERROR_SUCCESS).then_some(key)
    }

    pub(super) fn set(name: &str, command: &str) -> bool {
        let Some(key) = open(KEY_SET_VALUE) else { return false };
        let wname = wide(name);
        let data = wide(command);
        let rc = unsafe { RegSetValueExW(key, wname.as_ptr(), 0, REG_SZ, data.as_ptr() as *const u8, (data.len() * 2) as u32) };
        unsafe { RegCloseKey(key) };
        rc == ERROR_SUCCESS
    }

    pub(super) fn get(name: &str) -> Option<String> {
        let key = open(KEY_QUERY_VALUE)?;
        let wname = wide(name);
        let mut kind = 0u32;
        let mut size = 0u32;
        let rc = unsafe { RegQueryValueExW(key, wname.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut size) };
        if rc != ERROR_SUCCESS || size == 0 || kind != REG_SZ {
            unsafe { RegCloseKey(key) };
            return None;
        }
        let mut bytes = vec![0u8; size as usize];
        let rc = unsafe { RegQueryValueExW(key, wname.as_ptr(), std::ptr::null(), &mut kind, bytes.as_mut_ptr(), &mut size) };
        unsafe { RegCloseKey(key) };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        Some(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string())
    }

    pub(super) fn delete(name: &str) -> bool {
        let Some(key) = open(KEY_SET_VALUE) else { return true };
        let wname = wide(name);
        let rc = unsafe { RegDeleteValueW(key, wname.as_ptr()) };
        unsafe { RegCloseKey(key) };
        rc == ERROR_SUCCESS || rc == ERROR_FILE_NOT_FOUND
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_quotes_the_whole_path() {
        assert_eq!(command_for(Path::new(r"C:\Program Files\RustySweep\rustysweep.exe")), r#""C:\Program Files\RustySweep\rustysweep.exe""#);
    }

    #[cfg(windows)]
    #[test]
    fn refresh_rewrites_a_value_that_names_another_copy_and_delete_removes_it() {
        let name = format!("rustysweep-test-{}", std::process::id());
        let _ = win::delete(&name);
        let old = Path::new(r"C:\Old\Version\rustysweep.exe");
        let new = Path::new(r"C:\New\Version\rustysweep.exe");
        assert!(win::set(&name, &command_for(old)));
        assert_eq!(win::get(&name).as_deref(), Some(command_for(old).as_str()));
        // the same rule refresh() uses, on a test value: a value naming another copy moves to `new`
        assert!(refresh_value(&name, new));
        assert_eq!(win::get(&name).as_deref(), Some(command_for(new).as_str()));
        // already naming this copy: nothing to do
        assert!(!refresh_value(&name, new));
        assert!(win::delete(&name));
        assert_eq!(win::get(&name), None);
        // no value: refresh never creates one
        assert!(!refresh_value(&name, new));
        assert_eq!(win::get(&name), None);
        // deleting a value that is not there counts as removed
        assert!(win::delete(&name));
    }
}
