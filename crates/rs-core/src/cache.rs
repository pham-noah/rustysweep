//! The size cache: what the last scan saw inside each folder, so a repeat scan does not have to
//! list folders nothing has touched since.
//!
//! A folder is trusted only while its own last-write time is the one recorded when it was last
//! listed. Windows moves that time when an entry is added, removed or renamed in the folder, so a
//! new, gone or renamed file or subfolder is always noticed, and the folder is listed again.
//! What it does not move for is a file written in place that grew or shrank: that folder's
//! remembered number stays for one scan too long, until something in the folder changes. `clean()`
//! deletes what is really there and reports what was really freed, so the cache never changes
//! what is cleaned, only how long the numbers take to show up.
//!
//! Only items with no age filter and no kept names are cached: their totals do not depend on the
//! clock, and the same folder always means the same number. `RUSTYSWEEP_NO_CACHE=1` turns the
//! whole thing off for an A/B in the same build.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::safety;

/// The on-disk version. A file with any other first bytes is ignored, as if there were none.
const MAGIC: &[u8] = b"RSSIZE1";

/// What one folder added up to when it was last listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    /// The folder's own last-write time then, in nanoseconds since the Unix epoch. 0 never matches.
    pub mtime: u64,
    /// Bytes of the files directly inside the folder.
    pub bytes: u64,
    /// How many files those were.
    pub files: u64,
    /// Names of the subfolders that were walked (links and kept names were left out then).
    pub subdirs: Vec<String>,
}

/// The remembered numbers, keyed by the folder's normalised path (`safety::norm`).
#[derive(Clone, Debug, Default)]
pub struct SizeCache {
    entries: HashMap<String, DirEntry>,
}

impl SizeCache {
    pub fn new() -> SizeCache {
        SizeCache::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, dir: &Path) -> Option<&DirEntry> {
        self.entries.get(&key(dir))
    }

    /// Swaps in what a finished scan saw, dropping folders it did not visit.
    pub fn replace(&mut self, entries: HashMap<String, DirEntry>) {
        self.entries = entries;
    }

    /// The cache as bytes: magic, count, then per folder its key, time, bytes, files and subfolder
    /// names, all little-endian with u16 lengths.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.entries.len() * 64);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        let put_str = |out: &mut Vec<u8>, s: &str| {
            let b = s.as_bytes();
            let n = b.len().min(u16::MAX as usize);
            out.extend_from_slice(&(n as u16).to_le_bytes());
            out.extend_from_slice(&b[..n]);
        };
        for (k, e) in &self.entries {
            put_str(&mut out, k);
            out.extend_from_slice(&e.mtime.to_le_bytes());
            out.extend_from_slice(&e.bytes.to_le_bytes());
            out.extend_from_slice(&e.files.to_le_bytes());
            let n = e.subdirs.len().min(u16::MAX as usize);
            out.extend_from_slice(&(n as u16).to_le_bytes());
            for s in &e.subdirs[..n] {
                put_str(&mut out, s);
            }
        }
        out
    }

    /// Reads what `encode` wrote. `None` for anything else: a cut-off file, a foreign format.
    pub fn decode(bytes: &[u8]) -> Option<SizeCache> {
        if bytes.len() < MAGIC.len() + 4 || &bytes[..MAGIC.len()] != MAGIC {
            return None;
        }
        let mut r = Rd { b: bytes, at: MAGIC.len() };
        let count = u32::from_le_bytes(r.take(4)?.try_into().ok()?) as usize;
        let mut entries = HashMap::with_capacity(count.min(1 << 20));
        for _ in 0..count {
            let k = r.text()?;
            let mtime = r.u64()?;
            let nbytes = r.u64()?;
            let nfiles = r.u64()?;
            let nsub = r.u16()? as usize;
            let mut subdirs = Vec::with_capacity(nsub.min(64));
            for _ in 0..nsub {
                subdirs.push(r.text()?);
            }
            entries.insert(k, DirEntry { mtime, bytes: nbytes, files: nfiles, subdirs });
        }
        Some(SizeCache { entries })
    }

    /// Reads the cache file; a missing, unreadable or foreign file is simply an empty cache.
    pub fn load(path: &Path) -> SizeCache {
        fs::read(path).ok().and_then(|b| SizeCache::decode(&b)).unwrap_or_default()
    }

    /// Writes the cache through a temporary file and a rename, so a scan that ends mid-write
    /// leaves the old one in one piece.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, self.encode())?;
        fs::rename(&tmp, path)
    }
}

/// A cursor over the cache file's bytes.
struct Rd<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.b.get(self.at..end)?;
        self.at = end;
        Some(s)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn text(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

/// Where a folder sits in the cache: its path with `/` as `\` and in lower case, so a folder
/// always lands on the same key.
pub fn key(dir: &Path) -> String {
    safety::norm(dir)
}

/// Where the cache file lives: `%LOCALAPPDATA%\rustysweep\sizecache.bin`.
pub fn path_for(roots: &crate::Roots) -> PathBuf {
    roots.local_app_data.join(crate::ID).join("sizecache.bin")
}

/// Whether the cache is used at all. `RUSTYSWEEP_NO_CACHE=1` says no, for an A/B in one build.
pub fn enabled() -> bool {
    enabled_from(std::env::var("RUSTYSWEEP_NO_CACHE").ok().as_deref())
}

fn enabled_from(v: Option<&str>) -> bool {
    !matches!(v.map(str::trim), Some("1") | Some("true") | Some("on"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cache_survives_a_write_and_a_read_with_its_folders_subfolders_and_numbers() {
        let mut c = SizeCache::new();
        let mut entries = HashMap::new();
        entries.insert(
            r"c:\users\noah\appdata\local\example\cache".to_string(),
            DirEntry { mtime: 1_700_000_000_123_456_700, bytes: 3_000_000, files: 2, subdirs: vec!["data".into(), "js".into()] },
        );
        entries.insert(r"c:\windows\temp".to_string(), DirEntry { mtime: 9_999, bytes: 0, files: 0, subdirs: Vec::new() });
        c.replace(entries.clone());
        let back = SizeCache::decode(&c.encode()).expect("its own encoding reads back");
        assert_eq!(back.len(), 2);
        assert_eq!(back.get(Path::new("C:/Users/Noah/AppData/Local/Example/Cache")), entries.get(&key(Path::new("C:/Users/Noah/AppData/Local/Example/Cache"))));
        assert_eq!(back.get(Path::new(r"C:\Windows\Temp")).map(|e| e.bytes), Some(0));
        assert_eq!(SizeCache::decode(b"not a cache").map(|c| c.len()), None);
        assert_eq!(SizeCache::decode(&c.encode()[..20]).map(|c| c.len()), None);
    }

    #[test]
    fn the_cache_is_on_unless_the_switch_turns_it_off() {
        assert!(enabled_from(None));
        assert!(!enabled_from(Some("1")));
        assert!(enabled_from(Some("0")));
    }
}
