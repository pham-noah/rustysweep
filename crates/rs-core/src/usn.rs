//! Reading the NTFS change journal without administrator rights.
//!
//! A repeat scan has to answer one question per cache folder: did anything change inside it since
//! last time? Windows keeps that answer in the volume's USN change journal: every file or folder
//! that is created, written, renamed or removed leaves a record naming the file reference number
//! (FRN) of the folder it happened in. Since Windows 8 an ordinary process can read those records
//! with `FSCTL_READ_UNPRIVILEGED_USN_JOURNAL` (0x903AB, undocumented; measured working unelevated
//! on Windows 11 NTFS) on a handle to the volume's directory. Records read that way carry no
//! names, which is all this use needs: the scan remembers the FRNs of the folders it counted, so
//! a record whose parent FRN is one of them is a change in that item and nowhere else.
//!
//! Anything unusual, the journal missing (a volume formatted without one), deleted and recreated,
//! wrapped past the point the last scan reached, a record layout this code does not read, or an
//! error, gives `None` and the caller walks that volume the slow way, exactly as before.

use std::collections::HashSet;
use std::path::Path;

/// What the volume's change journal says at one moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Journal {
    /// The journal instance; a different number means the records since the last scan are gone.
    pub id: u64,
    /// The oldest record still in the journal.
    pub first: i64,
    /// The record number the next change will get.
    pub next: i64,
}

/// The state of the journal now, and the parent folders (by FRN) of every record written since
/// the journal position the last scan saved.
pub struct Changed {
    pub now: Journal,
    pub parents: HashSet<u64>,
}

/// How many records one check may walk before giving up and letting the caller list folders. A
/// scan that has been idle for days on a busy volume can see tens of thousands; anything past
/// this is cheaper to re-walk than to pin in memory.
const MAX_RECORDS: usize = 1_000_000;

/// The volume a path is on, as the root Windows names it: `C:\` for `C:\Users\...`. Empty when the
/// path has no drive letter.
pub fn volume_of(path: &Path) -> String {
    let s = path.to_string_lossy();
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        format!("{}:\\", (b[0] as char).to_ascii_uppercase())
    } else {
        String::new()
    }
}

/// The journal's state on `volume` right now, or `None` when the volume has no journal this
/// process may read.
pub fn query(volume: &str) -> Option<Journal> {
    imp::query(volume)
}

/// The journal's state on `volume` now and the parent FRNs of every record written since
/// `after_usn`. `None` when the journal cannot give a complete answer, for whatever reason.
pub fn changed_since(volume: &str, journal_id: u64, after_usn: i64) -> Option<Changed> {
    imp::changed_since(volume, journal_id, after_usn)
}

// ------------------------------------------------------------------ pure part ---- //

/// A `READ_USN_JOURNAL_DATA_V1` asking for every reason, no waiting, files and folders alike,
/// record versions 2 to 3, from `start`. Built by hand: the structure is 44 bytes in C (it pads
/// to 48), and 44 is what the control is given.
fn read_input(start: i64, journal_id: u64) -> [u8; 44] {
    let mut b = [0u8; 44];
    b[0..8].copy_from_slice(&start.to_le_bytes());
    b[8..12].copy_from_slice(&u32::MAX.to_le_bytes()); // every reason
    // ReturnOnlyOnClose (12..16), Timeout (16..24) and BytesToWaitFor (24..32) stay zero: return
    // what is there and do not wait
    b[32..40].copy_from_slice(&journal_id.to_le_bytes());
    b[40..42].copy_from_slice(&2u16.to_le_bytes());
    b[42..44].copy_from_slice(&3u16.to_le_bytes());
    b
}

/// Walks the records of one answer from the journal (the 8-byte next position, then the records)
/// and adds each record's parent FRN to `parents`. Returns how many records were read, or `None`
/// for a record this code does not read (a 128-bit-id version 3 on ReFS, a version 4 range) or a
/// malformed buffer.
fn parse_records(buffer: &[u8], parents: &mut HashSet<u64>) -> Option<usize> {
    let mut off = 0usize;
    let mut n = 0usize;
    while off + 4 <= buffer.len() {
        let len = u32::from_le_bytes(buffer[off..off + 4].try_into().ok()?) as usize;
        if len == 0 {
            break;
        }
        if len < 60 || off + len > buffer.len() {
            return None;
        }
        let major = u16::from_le_bytes(buffer[off + 4..off + 6].try_into().ok()?);
        if major != 2 {
            return None;
        }
        // USN_RECORD_V2: ParentFileReferenceNumber is the 8 bytes at offset 16, the folder the
        // change happened in
        let parent = u64::from_le_bytes(buffer[off + 16..off + 24].try_into().ok()?);
        parents.insert(parent);
        n += 1;
        off += len;
    }
    Some(n)
}

// --------------------------------------------------------------- Windows part ---- //

#[cfg(windows)]
mod imp {
    use super::*;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetVolumeNameForVolumeMountPointW, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const FSCTL_QUERY_USN_JOURNAL: u32 = 0x0009_00F4;
    const FSCTL_READ_UNPRIVILEGED_USN_JOURNAL: u32 = 0x0009_03AB;

    /// One answer buffer: 256 KiB holds roughly 4,000 records, so a quiet volume is one call.
    const BUFFER: usize = 256 * 1024;

    /// An open handle to the volume's directory, closed when it goes.
    struct Vol(HANDLE);

    impl Drop for Vol {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    /// Opens `volume` (`C:\`) through its volume GUID path, which is what the journal controls
    /// take unelevated: read access, as a directory, sharing everything.
    fn open(volume: &str) -> Option<Vol> {
        let mount: Vec<u16> = volume.encode_utf16().chain(std::iter::once(0)).collect();
        let mut guid = [0u16; 128];
        let ok = unsafe { GetVolumeNameForVolumeMountPointW(mount.as_ptr(), guid.as_mut_ptr(), guid.len() as u32) };
        if ok == 0 {
            return None;
        }
        let h = unsafe {
            windows_sys::Win32::Storage::FileSystem::CreateFileW(
                guid.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        (h != INVALID_HANDLE_VALUE).then_some(Vol(h))
    }

    /// `FSCTL_QUERY_USN_JOURNAL` into a 56-byte USN_JOURNAL_DATA_V0.
    fn ask(v: &Vol) -> Option<Journal> {
        let mut out = [0u8; 64];
        let mut got = 0u32;
        let ok = unsafe {
            DeviceIoControl(v.0, FSCTL_QUERY_USN_JOURNAL, std::ptr::null(), 0, out.as_mut_ptr() as *mut _, out.len() as u32, &mut got, std::ptr::null_mut())
        };
        if ok == 0 || got < 56 {
            return None;
        }
        let u = |at: usize| i64::from_le_bytes(out[at..at + 8].try_into().unwrap_or([0; 8]));
        Some(Journal { id: u(0) as u64, first: u(8), next: u(16) })
    }

    pub fn query(volume: &str) -> Option<Journal> {
        let v = open(volume)?;
        ask(&v)
    }

    pub fn changed_since(volume: &str, journal_id: u64, after_usn: i64) -> Option<Changed> {
        let v = open(volume)?;
        let now = ask(&v)?;
        // a different journal, or a position the journal no longer holds records from: the
        // changes since the last scan cannot be known
        if now.id != journal_id || after_usn < now.first || after_usn > now.next {
            return None;
        }
        let mut parents = HashSet::new();
        let mut start = after_usn;
        let mut buf = vec![0u8; BUFFER];
        let mut records = 0usize;
        loop {
            let input = read_input(start, now.id);
            let mut got = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    v.0,
                    FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                    input.as_ptr() as *const _,
                    input.len() as u32,
                    buf.as_mut_ptr() as *mut _,
                    buf.len() as u32,
                    &mut got,
                    std::ptr::null_mut(),
                )
            };
            // the first 8 bytes of an answer are always the position to continue from
            if ok == 0 || got < 8 {
                return None;
            }
            let got = got as usize;
            let next = i64::from_le_bytes(buf[..8].try_into().ok()?);
            records += parse_records(&buf[8..got], &mut parents)?;
            if records > MAX_RECORDS || next == start {
                // too many records to be worth pinning, or the journal has nothing more to give
                return if records > MAX_RECORDS {
                    None
                } else {
                    Some(Changed { now, parents })
                };
            }
            if next >= now.next {
                return Some(Changed { now, parents });
            }
            start = next;
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn query(_volume: &str) -> Option<Journal> {
        None
    }

    pub fn changed_since(_volume: &str, _journal_id: u64, _after_usn: i64) -> Option<Changed> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v2_record(parent: u64, len: usize) -> Vec<u8> {
        let mut r = vec![0u8; len];
        r[0..4].copy_from_slice(&(len as u32).to_le_bytes());
        r[4..6].copy_from_slice(&2u16.to_le_bytes());
        r[8..16].copy_from_slice(&0x1400_0000_0530_2aau64.to_le_bytes());
        r[16..24].copy_from_slice(&parent.to_le_bytes());
        r[24..32].copy_from_slice(&(54_609_838_080i64).to_le_bytes());
        r[40..44].copy_from_slice(&0x8000_0100u32.to_le_bytes());
        r
    }

    #[test]
    fn the_journal_records_name_the_folder_each_change_happened_in() {
        // an answer buffer is the 8-byte next position first, then the records; the caller
        // strips that prefix (see `changed_since`) and this walks what is left
        let mut buf = Vec::new();
        buf.extend(v2_record(0x11, 64));
        buf.extend(v2_record(0x22, 72));
        buf.extend(v2_record(0x11, 64));
        let mut parents = HashSet::new();
        assert_eq!(parse_records(&buf, &mut parents), Some(3));
        assert_eq!(parents, HashSet::from([0x11, 0x22]));
    }

    #[test]
    fn a_record_version_this_code_does_not_read_or_a_cut_off_buffer_is_refused_not_guessed() {
        // version 3 (128-bit ids, ReFS)
        let mut v3 = vec![0u8; 72];
        v3[0..4].copy_from_slice(&72u32.to_le_bytes());
        v3[4..6].copy_from_slice(&3u16.to_le_bytes());
        let mut p = HashSet::new();
        assert_eq!(parse_records(&v3, &mut p), None);
        // a record whose length runs past the buffer
        let mut long = v2_record(0x33, 64);
        long[0..4].copy_from_slice(&9999u32.to_le_bytes());
        assert_eq!(parse_records(&long, &mut p), None);
        // a record shorter than its own header
        let mut short = vec![0u8; 16];
        short[0..4].copy_from_slice(&16u32.to_le_bytes());
        short[4..6].copy_from_slice(&2u16.to_le_bytes());
        assert_eq!(parse_records(&short, &mut p), None);
        assert!(p.is_empty());
        // trailing zero length ends the walk cleanly rather than reading past it
        let mut tail = v2_record(0x44, 64);
        tail.extend_from_slice(&[0u8; 8]);
        assert_eq!(parse_records(&tail, &mut p), Some(1));
        assert_eq!(p, HashSet::from([0x44]));
    }

    #[test]
    fn the_unprivileged_read_asks_for_every_reason_both_record_versions_and_no_waiting() {
        let b = read_input(54_650_324_784, 0x1da8_4086_714a_d26);
        assert_eq!(i64::from_le_bytes(b[0..8].try_into().unwrap()), 54_650_324_784);
        assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()), u32::MAX);
        assert_eq!(&b[12..32], &[0u8; 20]);
        assert_eq!(u64::from_le_bytes(b[32..40].try_into().unwrap()), 0x1da8_4086_714a_d26);
        assert_eq!(u16::from_le_bytes(b[40..42].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(b[42..44].try_into().unwrap()), 3);
    }

    #[test]
    fn a_path_names_the_volume_it_is_on() {
        assert_eq!(volume_of(Path::new(r"C:\Users\Noah\AppData\Local\uv")), r"C:\");
        assert_eq!(volume_of(Path::new("f:/Repos/rustysweep")), r"F:\");
        assert_eq!(volume_of(Path::new("/home/user")), "");
    }
}
