//! The few Windows calls RustySweep needs, and quiet stand-ins elsewhere.

use std::path::{Path, PathBuf};

/// The fixed drives, for the Recycle Bin. Empty on other systems.
#[cfg(windows)]
pub fn fixed_drives() -> Vec<PathBuf> {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

    let mut out = Vec::new();
    for c in b'A'..=b'Z' {
        let root = format!("{}:\\", c as char);
        let wide = wide(&root);
        // DRIVE_FIXED is 3; a network or removable drive is not the Recycle Bin this program empties
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if kind == 3 && Path::new(&root).is_dir() {
            out.push(PathBuf::from(root));
        }
    }
    out
}

#[cfg(not(windows))]
pub fn fixed_drives() -> Vec<PathBuf> {
    Vec::new()
}

/// Whether another program holds this file open with no sharing allowed. A Chromium profile's
/// `lockfile`, Firefox's `parent.lock` and the index of a cache folder in use are held that way.
/// Only a sharing or lock violation counts as "in use"; a file we may not read is not.
#[cfg(windows)]
pub fn file_is_open(path: &Path) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, GetLastError, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, OPEN_EXISTING};

    const ERROR_SHARING_VIOLATION: u32 = 32;
    const ERROR_LOCK_VIOLATION: u32 = 33;

    let wide = wide(path);
    // access read, share mode 0, open existing
    let h = unsafe { CreateFileW(wide.as_ptr(), GENERIC_READ, 0, std::ptr::null(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut()) };
    if h == INVALID_HANDLE_VALUE {
        let err = unsafe { GetLastError() };
        err == ERROR_SHARING_VIOLATION || err == ERROR_LOCK_VIOLATION
    } else {
        unsafe { CloseHandle(h) };
        false
    }
}

#[cfg(not(windows))]
pub fn file_is_open(_path: &Path) -> bool {
    false
}

/// Whether a directory entry is a reparse point, from the entry's own metadata. On Windows the
/// listing already carries the attributes, so this is no extra lookup.
pub fn entry_is_reparse(e: &std::fs::DirEntry) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        e.metadata().map(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0).unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        e.file_type().map(|t| t.is_symlink()).unwrap_or(false)
    }
}

/// Whether a directory entry is a reparse point (a junction, a symbolic link, a cloud placeholder's
/// sibling kinds). Nothing under one is followed or deleted.
#[cfg(windows)]
pub fn is_reparse(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

    std::fs::symlink_metadata(path).map(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0).unwrap_or(false)
}

#[cfg(not(windows))]
pub fn is_reparse(path: &Path) -> bool {
    std::fs::symlink_metadata(path).map(|m| m.file_type().is_symlink()).unwrap_or(false)
}

#[cfg(windows)]
fn wide<S: AsRef<std::ffi::OsStr>>(s: S) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}
