//! The sweep cache: what the last scan found and counted, and what would make it wrong now.
//!
//! Each item that can be remembered (no age filter, no kept names: its number does not depend on
//! the clock) is stored with the per-folder numbers the scan showed, the folders' file reference
//! numbers (FRNs) as the walk saw them, and the journal position on each volume it lives on. A
//! repeat scan asks the NTFS change journal what happened since that position (`usn.rs`): an
//! item whose folders are not named as the parent of any record is answering the same today as
//! it did then, so its numbers come straight from the cache with nothing read from disk. An item
//! the journal mentions is walked again and its record replaced; every volume whose journal
//! cannot answer (none, wrapped, recreated, an error) is walked whole, as before.
//!
//! On a volume with no journal this gives nothing and the scan lists every folder. That is the
//! honest limit of checking changes from a position in time with no extra privileges.
//!
//! `RUSTYSWEEP_NO_CACHE=1` turns the cache off for an A/B in the same build.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The on-disk version. A file with any other first bytes is ignored, as if there were none.
const MAGIC: &[u8] = b"RSSIZE4";

/// What one of an item's cache folders added up to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirNumbers {
    pub bytes: u64,
    pub files: u64,
}

/// What one item added up to when it was last walked, and what would make those numbers wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemRecord {
    /// The volumes its folders sit on (`C:\`). The record only stands while these are the
    /// volumes it still sits on.
    pub volumes: Vec<String>,
    /// One entry per folder of the item, in the order the item lists them.
    pub numbers: Vec<DirNumbers>,
    /// The FRN of each of the item's folders, so a repeat scan can tell in one open whether the
    /// folder there today is the same folder it counted (a folder replaced by another at the
    /// same path has a different FRN, and its changes would not be under any FRN watched below).
    pub tops: Vec<u64>,
    /// The FRNs the walk saw: every folder it opened. A journal record whose parent FRN is one
    /// of these is a change inside the item; a record anywhere else is not.
    pub frns: Vec<u64>,
}

/// The journal position on one volume at the moment a scan started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    pub journal_id: u64,
    pub next_usn: i64,
}

/// What discovery's walk found and what would make it wrong: the roots and rule table it was
/// found for, the folders (by FRN) the walk listed or asked about, the volumes they sit on, and
/// the skeleton it found (which folders hold a candidate) as JSON. The items themselves are
/// derived from the skeleton again on every sweep, cheaply, so they are not kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveryRecord {
    /// The roots it was found in, joined; a different value means the skeleton is for another
    /// set of folders.
    pub roots_key: String,
    /// A fingerprint of the rule table it was found with.
    pub rules_key: u64,
    /// The volumes its watched folders sit on.
    pub volumes: Vec<String>,
    /// The folders the walk listed, where only a folder created, deleted or renamed in one of
    /// them changes what the walk decides. A folder it could not read is not here: see
    /// `unreadable`.
    pub frns: Vec<u64>,
    /// Folders the walk could not open at all. Each of these is tried again on every sweep, and
    /// if one opens the walk runs: something that could not be read may hold a browser.
    pub unreadable: Vec<String>,
    /// The walk's result (the candidate folders by kind) as JSON.
    pub found_json: Vec<u8>,
}

/// Everything a repeat scan may reuse, keyed by item id and by volume root, plus the discovery
/// result of the last sweep.
#[derive(Clone, Debug, Default)]
pub struct SizeCache {
    pub items: HashMap<String, ItemRecord>,
    pub journals: HashMap<String, Checkpoint>,
    pub discovery: Option<DiscoveryRecord>,
}

impl SizeCache {
    pub fn new() -> SizeCache {
        SizeCache::default()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The cache as bytes: magic, the checkpoints, then the item records, little-endian with
    /// u32 lengths.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.items.len() * 96);
        out.extend_from_slice(MAGIC);
        let put_str = |out: &mut Vec<u8>, s: &str| {
            let b = s.as_bytes();
            out.extend_from_slice(&(b.len() as u32).to_le_bytes());
            out.extend_from_slice(b);
        };
        out.extend_from_slice(&(self.journals.len() as u32).to_le_bytes());
        for (vol, cp) in &self.journals {
            put_str(&mut out, vol);
            out.extend_from_slice(&cp.journal_id.to_le_bytes());
            out.extend_from_slice(&cp.next_usn.to_le_bytes());
        }
        out.extend_from_slice(&(self.items.len() as u32).to_le_bytes());
        for (id, r) in &self.items {
            put_str(&mut out, id);
            out.extend_from_slice(&(r.volumes.len() as u32).to_le_bytes());
            for v in &r.volumes {
                put_str(&mut out, v);
            }
            out.extend_from_slice(&(r.numbers.len() as u32).to_le_bytes());
            for n in &r.numbers {
                out.extend_from_slice(&n.bytes.to_le_bytes());
                out.extend_from_slice(&n.files.to_le_bytes());
            }
            out.extend_from_slice(&(r.tops.len() as u32).to_le_bytes());
            for t in &r.tops {
                out.extend_from_slice(&t.to_le_bytes());
            }
            out.extend_from_slice(&(r.frns.len() as u32).to_le_bytes());
            for f in &r.frns {
                out.extend_from_slice(&f.to_le_bytes());
            }
        }
        match &self.discovery {
            None => out.push(0),
            Some(d) => {
                out.push(1);
                put_str(&mut out, &d.roots_key);
                out.extend_from_slice(&d.rules_key.to_le_bytes());
                out.extend_from_slice(&(d.volumes.len() as u32).to_le_bytes());
                for v in &d.volumes {
                    put_str(&mut out, v);
                }
                out.extend_from_slice(&(d.frns.len() as u32).to_le_bytes());
                for f in &d.frns {
                    out.extend_from_slice(&f.to_le_bytes());
                }
                out.extend_from_slice(&(d.unreadable.len() as u32).to_le_bytes());
                for u in &d.unreadable {
                    put_str(&mut out, u);
                }
                out.extend_from_slice(&(d.found_json.len() as u32).to_le_bytes());
                out.extend_from_slice(&d.found_json);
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
        let njournals = r.u32()? as usize;
        let mut journals = HashMap::with_capacity(njournals.min(256));
        for _ in 0..njournals {
            let vol = r.text()?;
            let journal_id = r.u64()?;
            let next_usn = r.i64()?;
            journals.insert(vol, Checkpoint { journal_id, next_usn });
        }
        let nitems = r.u32()? as usize;
        let mut items = HashMap::with_capacity(nitems.min(1 << 16));
        for _ in 0..nitems {
            let id = r.text()?;
            let nvol = r.u32()? as usize;
            let mut volumes = Vec::with_capacity(nvol.min(8));
            for _ in 0..nvol {
                volumes.push(r.text()?);
            }
            let ndirs = r.u32()? as usize;
            let mut numbers = Vec::with_capacity(ndirs.min(4096));
            for _ in 0..ndirs {
                numbers.push(DirNumbers { bytes: r.u64()?, files: r.u64()? });
            }
            let ntops = r.u32()? as usize;
            let mut tops = Vec::with_capacity(ntops.min(4096));
            for _ in 0..ntops {
                tops.push(r.u64()?);
            }
            let nfrn = r.u32()? as usize;
            let mut frns = Vec::with_capacity(nfrn.min(1 << 20));
            for _ in 0..nfrn {
                frns.push(r.u64()?);
            }
            items.insert(id, ItemRecord { volumes, numbers, tops, frns });
        }
        let discovery = match *r.take(1)?.first()? {
            0 => None,
            1 => {
                let roots_key = r.text()?;
                let rules_key = r.u64()?;
                let nvol = r.u32()? as usize;
                let mut volumes = Vec::with_capacity(nvol.min(8));
                for _ in 0..nvol {
                    volumes.push(r.text()?);
                }
                let nfrn = r.u32()? as usize;
                let mut frns = Vec::with_capacity(nfrn.min(1 << 20));
                for _ in 0..nfrn {
                    frns.push(r.u64()?);
                }
                let nun = r.u32()? as usize;
                let mut unreadable = Vec::with_capacity(nun.min(1 << 12));
                for _ in 0..nun {
                    unreadable.push(r.text()?);
                }
                let found_json = r.bytes()?.to_vec();
                Some(DiscoveryRecord { roots_key, rules_key, volumes, frns, unreadable, found_json })
            }
            _ => return None,
        };
        Some(SizeCache { items, journals, discovery })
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

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn text(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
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
    fn a_cache_survives_a_write_and_a_read_with_its_journals_items_folders_and_frns() {
        let mut c = SizeCache::new();
        c.journals.insert(r"C:\".to_string(), Checkpoint { journal_id: 0x01da_8408_6714_ad26, next_usn: 54_650_324_784 });
        c.items.insert(
            "rule:uv-cache".to_string(),
            ItemRecord {
                volumes: vec![r"C:\".to_string()],
                numbers: vec![DirNumbers { bytes: 15_700_000_000, files: 420_876 }, DirNumbers { bytes: 0, files: 0 }],
                tops: vec![0x0140_0000_0053_02aa, 0x0014_0000_0005_31b6],
                frns: vec![0x0140_0000_0053_02aa, 0x0014_0000_0005_31b6, 0x000b_0000_0028_0ea3],
            },
        );
        c.items.insert(
            "rule:temp".to_string(),
            ItemRecord {
                volumes: vec![r"C:\".to_string(), r"F:\".to_string()],
                numbers: vec![DirNumbers { bytes: 7, files: 1 }],
                tops: vec![42],
                frns: vec![42],
            },
        );
        let back = SizeCache::decode(&c.encode()).expect("its own encoding reads back");
        assert_eq!(back.items.len(), 2);
        assert_eq!(back.journals.get(r"C:\"), c.journals.get(r"C:\"));
        assert_eq!(back.items.get("rule:uv-cache"), c.items.get("rule:uv-cache"));
        assert_eq!(back.items.get("rule:temp").unwrap().volumes, vec![r"C:\".to_string(), r"F:\".to_string()]);
        assert_eq!(back.discovery, None, "a cache with no discovery record reads back with none");

        c.discovery = Some(DiscoveryRecord {
            roots_key: "C:\\Users\\Noah\\AppData\\Local\nC:\\Users\\Noah\\AppData\\Roaming".to_string(),
            rules_key: 0x9e37_79b9_7f4a_7c15,
            volumes: vec![r"C:\".to_string()],
            frns: vec![0x0140_0000_0053_02aa, 0x0014_0000_0005_31b6],
            unreadable: vec![r"C:\Users\Noah\AppData\Local\hermes\telemetry\shared_metrics".to_string()],
            found_json: br#"[{"id":"rule:temp"}]"#.to_vec(),
        });
        let back = SizeCache::decode(&c.encode()).expect("a cache with a discovery record reads back too");
        assert_eq!(back.discovery, c.discovery);
        assert_eq!(back.items.len(), 2);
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
