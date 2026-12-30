//! Where the space on a fixed drive went: the size of every folder from one read-only walk, so
//! the window can show the tree largest-first and open a folder without walking again. Nothing
//! here is ever deleted, and links are never followed (the walk honours that, not this file).
//!
//! The tree is kept between runs (`usage-<drive>.bin` in `%LOCALAPPDATA%\rustysweep`). On the
//! next walk of the same drive the NTFS change journal says which folders had any change since;
//! only those are listed again, every other folder's stored numbers are reused whole. A volume
//! without a readable journal (or a missing, old or corrupt cache) just walks everything.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use crate::cache::Checkpoint;

/// A fixed drive the Usage page can walk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    /// Root path, e.g. `C:\`.
    pub root: PathBuf,
    /// Short name for the chip, e.g. `C:`.
    pub name: String,
    /// Bytes in the whole drive, and free right now.
    pub total: u64,
    pub free: u64,
}

/// One folder in the tree. Node 0 is the drive root the walk started at.
#[derive(Clone, Debug, Default)]
pub struct UsageNode {
    /// Index of the parent folder; `usize::MAX` for the root.
    pub parent: usize,
    /// The NTFS file reference number of this folder (0 when the system gave none).
    pub frn: u64,
    pub name: String,
    /// Bytes in this folder and everything under it.
    pub bytes: u64,
    /// Bytes of the files sitting directly in this folder.
    pub own: u64,
    /// Files sitting directly in this folder.
    pub files: u64,
    /// Bytes of the files directly in this folder per extension (lowercase, no dot;
    /// [`NO_EXTENSION`] for files without one). Small: one entry per kind seen there.
    pub own_types: Vec<(String, u64)>,
}

/// A finished or stopped walk of one drive.
#[derive(Debug, Default)]
pub struct Usage {
    pub nodes: Vec<UsageNode>,
    /// Children of each node, largest first, as node indices into `nodes`.
    children: Vec<usize>,
    /// Where a node's children start in `children`, and how many there are.
    first: Vec<u32>,
    count: Vec<u32>,
    /// true when the whole drive was walked; false when it was stopped early.
    pub complete: bool,
    /// Bytes per file extension over the whole drive, largest first.
    pub types: Vec<(String, u64)>,
    /// The largest files in the drive: path and bytes, largest first, at most [`BIGGEST_MAX`].
    pub biggest: Vec<(String, u64)>,
    /// The folder each `biggest` entry sits in (its FRN), so a saved tree can drop the ones a
    /// changed folder has to be read again for.
    biggest_frn: Vec<u64>,
    /// Unix seconds when this tree was read; 0 when the fast scan handed it over before it was
    /// saved.
    pub scanned_at: u64,
    /// The scan saved before this one, when there was a saved tree to compare with.
    pub last: Option<LastScan>,
}

/// What the scan before this one said on a drive: when it ran, how big the drive was then, and
/// the size of each folder directly under the drive root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LastScan {
    /// Unix seconds when that scan ran.
    pub at: u64,
    /// Bytes in the whole drive then.
    pub total: u64,
    /// The folders directly under the drive then: name and bytes, largest first.
    pub top: Vec<(String, u64)>,
}

impl LastScan {
    /// Bytes `folder` held in that scan, if it was there then (names compare without case, as
    /// on NTFS).
    pub fn bytes_of(&self, folder: &str) -> Option<u64> {
        let want = folder.to_lowercase();
        self.top.iter().find(|(n, _)| n.to_lowercase() == want).map(|(_, b)| *b)
    }
}

impl Usage {
    pub fn root(&self) -> &UsageNode {
        &self.nodes[0]
    }

    pub fn node(&self, i: usize) -> &UsageNode {
        &self.nodes[i]
    }

    /// The child folders of `i`, largest total first.
    pub fn children(&self, i: usize) -> &[usize] {
        if i >= self.first.len() {
            return &[];
        }
        let start = self.first[i] as usize;
        let end = start + self.count[i] as usize;
        &self.children[start..end]
    }

    /// The folders from the root down to `i`, for a breadcrumb.
    pub fn chain(&self, mut i: usize) -> Vec<usize> {
        let mut out = Vec::new();
        while i < self.nodes.len() {
            out.push(i);
            let p = self.nodes[i].parent;
            if p == usize::MAX {
                break;
            }
            i = p;
        }
        out.reverse();
        out
    }

    /// Puts `nodes` in their final shape: the parents hold the sum of their children only after
    /// this runs, so every folder's total is added to its parent deepest-first (parents are
    /// always created before their children) and each child list is sorted by size.
    pub(crate) fn settle(mut nodes: Vec<UsageNode>, complete: bool) -> Usage {
        for i in (1..nodes.len()).rev() {
            let parent = nodes[i].parent;
            let bytes = nodes[i].bytes;
            if parent < i {
                nodes[parent].bytes = nodes[parent].bytes.saturating_add(bytes);
            }
        }
        Usage::index(nodes, complete)
    }

    fn index(nodes: Vec<UsageNode>, complete: bool) -> Usage {
        let n = nodes.len();
        let mut order: Vec<usize> = (1..n).collect();
        order.sort_by_key(|&i| (nodes[i].parent, std::cmp::Reverse(nodes[i].bytes), nodes[i].name.clone()));
        let mut first = vec![0u32; n];
        let mut count = vec![0u32; n];
        let mut children = Vec::with_capacity(n.saturating_sub(1));
        for i in order {
            let p = nodes[i].parent;
            if p >= n {
                continue;
            }
            if count[p] == 0 {
                first[p] = children.len() as u32;
            }
            count[p] += 1;
            children.push(i);
        }
        let types = type_totals(&nodes);
        Usage {
            nodes,
            children,
            first,
            count,
            complete,
            types,
            biggest: Vec::new(),
            biggest_frn: Vec::new(),
            scanned_at: 0,
            last: None,
        }
    }

    /// Attaches the largest files the walk found: path, bytes and the FRN of the folder each
    /// sits in. Kept largest-first, at most [`BIGGEST_MAX`].
    pub(crate) fn attach_biggest(&mut self, mut files: Vec<(String, u64, u64)>) {
        files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        files.truncate(BIGGEST_MAX);
        self.biggest = files.iter().map(|(p, b, _)| (p.clone(), *b)).collect();
        self.biggest_frn = files.iter().map(|(_, _, f)| *f).collect();
    }

    /// The saved largest files with their folder FRNs, for seeding the next walk's list.
    pub(crate) fn biggest_with_folders(&self) -> Vec<(String, u64, u64)> {
        self.biggest.iter().zip(self.biggest_frn.iter().copied().chain(std::iter::repeat(0))).map(|((p, b), f)| (p.clone(), *b, f)).collect()
    }

    /// What this tree says, for the next scan to compare against.
    pub(crate) fn summary(&self) -> LastScan {
        LastScan {
            at: self.scanned_at,
            total: self.root().bytes,
            top: self.children(0).iter().map(|&c| (self.nodes[c].name.clone(), self.nodes[c].bytes)).collect(),
        }
    }

    fn encode(&self, volume: &str, journal: Option<Checkpoint>) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.nodes.len() * 52);
        out.extend_from_slice(MAGIC);
        put_str(&mut out, volume);
        match journal {
            Some(cp) => {
                out.push(1);
                out.extend_from_slice(&cp.journal_id.to_le_bytes());
                out.extend_from_slice(&cp.next_usn.to_le_bytes());
            }
            None => out.push(0),
        }
        out.extend_from_slice(&self.scanned_at.to_le_bytes());
        out.extend_from_slice(&(self.nodes.len() as u32).to_le_bytes());
        for n in &self.nodes {
            let parent = if n.parent == usize::MAX { u32::MAX } else { n.parent as u32 };
            out.extend_from_slice(&parent.to_le_bytes());
            out.extend_from_slice(&n.frn.to_le_bytes());
            out.extend_from_slice(&n.bytes.to_le_bytes());
            out.extend_from_slice(&n.own.to_le_bytes());
            out.extend_from_slice(&n.files.to_le_bytes());
            put_str(&mut out, &n.name);
            out.extend_from_slice(&(n.own_types.len().min(u16::MAX as usize) as u16).to_le_bytes());
            for (ext, bytes) in n.own_types.iter().take(u16::MAX as usize) {
                put_str(&mut out, ext);
                out.extend_from_slice(&bytes.to_le_bytes());
            }
        }
        out.extend_from_slice(&(self.biggest.len() as u32).to_le_bytes());
        for (i, (path, bytes)) in self.biggest.iter().enumerate() {
            put_str(&mut out, path);
            out.extend_from_slice(&bytes.to_le_bytes());
            out.extend_from_slice(&self.biggest_frn.get(i).copied().unwrap_or(0).to_le_bytes());
        }
        out
    }

    fn decode(bytes: &[u8]) -> Option<(String, Option<Checkpoint>, Usage)> {
        let mut r = bytes;
        if r.len() < MAGIC.len() || &r[..MAGIC.len()] != MAGIC {
            return None;
        }
        r = &r[MAGIC.len()..];
        let volume = get_str(&mut r)?;
        let has = *r.first()?;
        r = &r[1..];
        let journal = if has != 0 {
            let id = get_u64(&mut r)?;
            let next = get_i64(&mut r)?;
            Some(Checkpoint { journal_id: id, next_usn: next })
        } else {
            None
        };
        let scanned_at = get_u64(&mut r)?;
        let count = get_u32(&mut r)? as usize;
        if count == 0 || count > 50_000_000 {
            return None;
        }
        let mut nodes = Vec::with_capacity(count.min(1 << 20));
        for i in 0..count {
            let parent = get_u32(&mut r)?;
            let frn = get_u64(&mut r)?;
            let bytes = get_u64(&mut r)?;
            let own = get_u64(&mut r)?;
            let files = get_u64(&mut r)?;
            let name = get_str(&mut r)?;
            let kinds = get_u16(&mut r)? as usize;
            let mut own_types = Vec::with_capacity(kinds.min(64));
            for _ in 0..kinds {
                let ext = get_str(&mut r)?;
                let total = get_u64(&mut r)?;
                own_types.push((ext, total));
            }
            let parent = if parent == u32::MAX {
                if i == 0 {
                    usize::MAX
                } else {
                    return None;
                }
            } else if (parent as usize) < i {
                parent as usize
            } else {
                return None;
            };
            nodes.push(UsageNode { parent, frn, name, bytes, own, files, own_types });
        }
        let mut usage = Usage::index(nodes, true);
        usage.scanned_at = scanned_at;
        let kinds = get_u32(&mut r)? as usize;
        if kinds > BIGGEST_MAX {
            return None;
        }
        let mut biggest = Vec::with_capacity(kinds);
        let mut biggest_frn = Vec::with_capacity(kinds);
        for _ in 0..kinds {
            let path = get_str(&mut r)?;
            let bytes = get_u64(&mut r)?;
            let frn = get_u64(&mut r)?;
            biggest.push((path, bytes));
            biggest_frn.push(frn);
        }
        usage.biggest = biggest;
        usage.biggest_frn = biggest_frn;
        Some((volume, journal, usage))
    }
}

/// The most files [`Usage::biggest`] remembers.
pub const BIGGEST_MAX: usize = 200;

/// The extension a file without one is filed under.
pub const NO_EXTENSION: &str = "(none)";

const MAGIC: &[u8] = b"RSUSE2";

/// The extension of a file name, lowercase and without the dot: `photo.JPG` is `jpg`,
/// `a.tar.gz` is `gz`. A name with no dot, a dot only in front (`.gitignore`) or only at the end
/// (`notes.`) has no extension: [`NO_EXTENSION`].
pub fn extension_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => name[i + 1..].to_lowercase(),
        _ => NO_EXTENSION.to_string(),
    }
}

/// Adds `bytes` to `list`'s entry for `ext`, making one when there is none yet. `list` is one
/// folder's own files, so it is a handful of entries and a linear look is cheapest.
pub(crate) fn add_type(list: &mut Vec<(String, u64)>, ext: String, bytes: u64) {
    if bytes == 0 || ext.is_empty() {
        return;
    }
    match list.iter_mut().find(|(e, _)| *e == ext) {
        Some((_, total)) => *total = total.saturating_add(bytes),
        None => list.push((ext, bytes)),
    }
}

/// The whole tree's bytes per extension, largest first, from every folder's own files.
fn type_totals(nodes: &[UsageNode]) -> Vec<(String, u64)> {
    let mut sums: HashMap<&str, u64> = HashMap::new();
    for n in nodes {
        for (ext, bytes) in &n.own_types {
            *sums.entry(ext.as_str()).or_insert(0) += *bytes;
        }
    }
    let mut out: Vec<(String, u64)> = sums.into_iter().map(|(e, b)| (e.to_string(), b)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

fn get_u16(r: &mut &[u8]) -> Option<u16> {
    let v = u16::from_le_bytes(r.get(..2)?.try_into().ok()?);
    *r = &r[2..];
    Some(v)
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
}

fn get_u32(r: &mut &[u8]) -> Option<u32> {
    let v = u32::from_le_bytes(r.get(..4)?.try_into().ok()?);
    *r = &r[4..];
    Some(v)
}

fn get_u64(r: &mut &[u8]) -> Option<u64> {
    let v = u64::from_le_bytes(r.get(..8)?.try_into().ok()?);
    *r = &r[8..];
    Some(v)
}

fn get_i64(r: &mut &[u8]) -> Option<i64> {
    let v = i64::from_le_bytes(r.get(..8)?.try_into().ok()?);
    *r = &r[8..];
    Some(v)
}

fn get_str(r: &mut &[u8]) -> Option<String> {
    let n = get_u32(r)? as usize;
    if n > 4096 {
        return None;
    }
    let s = std::str::from_utf8(r.get(..n)?).ok()?.to_string();
    *r = &r[n..];
    Some(s)
}

/// The saved tree of one drive and the journal position it matches.
struct Store {
    journal: Option<Checkpoint>,
    usage: Usage,
}

/// Where a drive's saved tree lives under `dir`: `usage-<drive>.bin`.
fn cache_file(dir: &Path, volume: &str) -> PathBuf {
    let tag = volume.chars().next().unwrap_or('_').to_ascii_uppercase();
    dir.join(format!("usage-{tag}.bin"))
}

impl Store {
    fn load(dir: &Path, volume: &str) -> Option<Store> {
        if volume.is_empty() {
            return None;
        }
        let bytes = std::fs::read(cache_file(dir, volume)).ok()?;
        let (saved_volume, journal, usage) = Usage::decode(&bytes)?;
        if !saved_volume.eq_ignore_ascii_case(volume) || journal.is_none() {
            return None;
        }
        Some(Store { journal, usage })
    }

    fn write(dir: &Path, volume: &str, journal: Option<Checkpoint>, usage: &Usage) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let path = cache_file(dir, volume);
        let tmp = path.with_extension("bin.tmp");
        std::fs::write(&tmp, usage.encode(volume, journal))?;
        std::fs::rename(&tmp, &path)
    }
}

/// What the walker may reuse from the saved tree: the tree itself, an index of its folders by
/// FRN, and the FRNs the change journal says had any change since.
pub(crate) struct Reuse<'a> {
    pub cache: &'a Usage,
    pub by_frn: &'a HashMap<u64, usize>,
    pub dirty: &'a HashSet<u64>,
}

/// What the walk reports while it runs, read by the page's timer. Also carries the folders read
/// so far, so the page can show the top-level folders while the drive is still being read.
#[derive(Default)]
pub struct Progress {
    pub folders: AtomicU64,
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub(crate) nodes: Mutex<Vec<UsageNode>>,
}

impl Progress {
    /// Folders opened, files counted and bytes counted so far.
    pub fn snapshot(&self) -> (u64, u64, u64) {
        (self.folders.load(Ordering::Relaxed), self.files.load(Ordering::Relaxed), self.bytes.load(Ordering::Relaxed))
    }

    /// The folders directly under the root read so far, largest first, with their bytes so far.
    /// A snapshot of a walk still running; empty before the root is in.
    pub fn preview(&self) -> Vec<(String, u64)> {
        let nodes = self.nodes.lock().unwrap_or_else(|e| e.into_inner());
        if nodes.is_empty() {
            return Vec::new();
        }
        let mut sums: Vec<u64> = nodes.iter().map(|n| n.own).collect();
        for i in (1..nodes.len()).rev() {
            let p = nodes[i].parent;
            if p < i {
                sums[p] = sums[p].saturating_add(sums[i]);
            }
        }
        let mut out: Vec<(String, u64)> = nodes
            .iter()
            .skip(1)
            .zip(sums.iter().skip(1))
            .filter(|(n, b)| n.parent == 0 && **b > 0)
            .map(|(n, b)| (n.name.clone(), *b))
            .collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }
}

/// The fixed drives of this machine, in letter order. Empty off Windows.
pub fn fixed_drives() -> Vec<Drive> {
    crate::platform::fixed_drives()
        .into_iter()
        .map(|root| {
            let (total, free) = free_space(&root);
            Drive { name: root.to_string_lossy().trim_end_matches('\\').to_string(), total, free, root }
        })
        .collect()
}

/// Walks `root` and returns every folder's size. Read-only. `budget` caps the walk; `cancel`
/// stops it early; either way what was already read is a valid tree, marked not complete.
/// With `cache_dir`, the tree is saved there and the next walk of the same drive on a journaled
/// volume lists only the folders the change journal says changed since.
pub fn usage(root: &Path, budget: Duration, progress: &Progress, cancel: &AtomicBool, cache_dir: Option<&Path>) -> Usage {
    let volume = crate::usn::volume_of(root);
    let enabled = cache_dir.is_some() && crate::cache::enabled() && !volume.is_empty();
    let store = if enabled { Store::load(cache_dir.unwrap(), &volume) } else { None };
    // journal state before the walk starts: anything changed while it runs is read next time
    let before = if enabled { crate::usn::query(&volume) } else { None };
    let mut checkpoint: Option<Checkpoint> = before.map(|j| Checkpoint { journal_id: j.id, next_usn: j.next });
    let mut plan: Option<(HashMap<u64, usize>, HashSet<u64>)> = None;
    if let Some(st) = &store
        && let Some(j) = before
        && let Some(cp) = st.journal
        && cp.journal_id == j.id
        && st.usage.nodes.first().map(|n| n.frn) == crate::scan::dir_frn(root)
        && let Some(changed) = crate::usn::changed_since(&volume, cp.journal_id, cp.next_usn)
    {
        let mut by_frn = HashMap::with_capacity(st.usage.nodes.len());
        for (i, n) in st.usage.nodes.iter().enumerate() {
            if n.frn != 0 {
                by_frn.entry(n.frn).or_insert(i);
            }
        }
        // a folder's stored subtree is only safe to reuse whole when nothing inside it changed:
        // mark every ancestor of a changed folder dirty as well, so the walk descends to it
        let mut dirty = changed.parents;
        let seeds: Vec<u64> = dirty.iter().copied().collect();
        for seed in seeds {
            if let Some(&i) = by_frn.get(&seed) {
                let mut j = i;
                loop {
                    let n = st.usage.node(j);
                    if n.frn != 0 {
                        dirty.insert(n.frn);
                    }
                    if n.parent == usize::MAX {
                        break;
                    }
                    j = n.parent;
                }
            }
        }
        checkpoint = Some(Checkpoint { journal_id: changed.now.id, next_usn: changed.now.next });
        plan = Some((by_frn, dirty));
    }
    let reuse = match (&store, &plan) {
        (Some(st), Some((by_frn, dirty))) => Some(Reuse { cache: &st.usage, by_frn, dirty }),
        _ => None,
    };
    // what the saved tree said a moment ago, so the page can show what grew since
    let previous: Option<LastScan> = store.as_ref().map(|st| st.usage.summary()).filter(|s| s.at > 0);
    let mut result = crate::scan::folder_usage(root, budget, progress, cancel, reuse.as_ref());
    result.last = previous;
    result.scanned_at = unix_now();
    if !result.complete || !enabled {
        return result;
    }
    if let (Some(cp), Some(dir)) = (checkpoint, cache_dir) {
        let _ = Store::write(dir, &volume, Some(cp), &result);
    }
    result
}

/// Seconds since the Unix epoch, 0 when the clock is before it.
pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}


/// The drive's change-journal position right now, to pair with a tree read by another process
/// (the elevated fast scan): a checkpoint taken before the read never misses a change.
pub fn checkpoint(root: &Path) -> Option<Checkpoint> {
    let volume = crate::usn::volume_of(root);
    if volume.is_empty() {
        return None;
    }
    crate::usn::query(&volume).map(|j| Checkpoint { journal_id: j.id, next_usn: j.next })
}

/// Writes the tree to a file the window already created, for the elevated fast scan to hand back
/// to the window. The file must exist and be an ordinary file (not a folder, not a link or other
/// reparse point): the scan only writes where the window made the file, so a link planted in the
/// temp folder is never followed.
pub fn write_tree(path: &Path, root: &Path, usage: &Usage) -> std::io::Result<()> {
    use std::io::Write as _;
    if !is_ordinary_file(path) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the output file is not an ordinary file"));
    }
    let volume = crate::usn::volume_of(root);
    let bytes = usage.encode(&volume, None);
    let mut file = std::fs::OpenOptions::new().write(true).truncate(true).open(path)?;
    file.write_all(&bytes)
}

/// True for a plain file already on disk: not a folder, not a link or another reparse point.
fn is_ordinary_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
    if !meta.file_type().is_file() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        // FILE_ATTRIBUTE_REPARSE_POINT: a symlink, junction or cloud placeholder is refused
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}

/// Reads a tree written by `write_tree`.
pub fn read_tree(path: &Path) -> Option<Usage> {
    let bytes = std::fs::read(path).ok()?;
    decode_tree(&bytes)
}

/// Reads a tree from the bytes already read back (the window keeps the output file open itself).
pub fn decode_tree(bytes: &[u8]) -> Option<Usage> {
    let (_, _, usage) = Usage::decode(bytes)?;
    Some(usage)
}

/// Saves a finished tree as the drive's remembered tree, matching `journal` (from `checkpoint`
/// taken before the tree was read). Nothing is saved without a journal position to check it by.
/// The tree is stamped with now and given the saved scan it is about to replace, so the page
/// can show what grew since.
pub fn remember(root: &Path, usage: &mut Usage, cache_dir: &Path, journal: Option<Checkpoint>) {
    let volume = crate::usn::volume_of(root);
    if volume.is_empty() || !usage.complete {
        return;
    }
    if let Some(cp) = journal {
        let previous = Store::load(cache_dir, &volume).map(|st| st.usage.summary()).filter(|s| s.at > 0);
        usage.last = previous;
        usage.scanned_at = unix_now();
        let _ = Store::write(cache_dir, &volume, Some(cp), usage);
    }
}

#[cfg(windows)]
fn free_space(root: &Path) -> (u64, u64) {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = root.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    if ok != 0 {
        (total, free)
    } else {
        (0, 0)
    }
}

#[cfg(not(windows))]
fn free_space(_root: &Path) -> (u64, u64) {
    (0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(parent: usize, name: &str, own_types: &[(&str, u64)]) -> UsageNode {
        let types: Vec<(String, u64)> = own_types.iter().map(|(e, b)| (e.to_string(), *b)).collect();
        let own: u64 = types.iter().map(|(_, b)| *b).sum();
        UsageNode { parent, frn: 0, name: name.to_string(), bytes: own, own, files: if own > 0 { 1 } else { 0 }, own_types: types }
    }

    #[test]
    fn an_extension_is_lowercase_after_the_last_dot_or_none() {
        assert_eq!(extension_of("photo.JPG"), "jpg");
        assert_eq!(extension_of("a.tar.gz"), "gz");
        assert_eq!(extension_of("x.Mp4"), "mp4");
        assert_eq!(extension_of("README"), NO_EXTENSION);
        assert_eq!(extension_of(".gitignore"), NO_EXTENSION);
        assert_eq!(extension_of("notes."), NO_EXTENSION);
        assert_eq!(extension_of(""), NO_EXTENSION);
        assert_eq!(NO_EXTENSION, "(none)");
    }

    #[test]
    fn the_types_of_every_folder_add_up_to_the_drives_breakdown() {
        let nodes = vec![
            node(usize::MAX, "C:\\", &[]),
            node(0, "Users", &[]),
            node(1, "a.SQLITE", &[("sqlite", 300), ("txt", 20)]),
            node(1, "b", &[("txt", 10), ("(none)", 5)]),
        ];
        let u = Usage::settle(nodes, true);
        assert_eq!(u.types, vec![("sqlite".to_string(), 300), ("txt".to_string(), 30), ("(none)".to_string(), 5)]);
        assert_eq!(u.types.iter().map(|(_, b)| *b).sum::<u64>(), u.root().bytes);
        assert!(u.biggest.is_empty(), "a settled tree has no largest files until the walk attaches them");
    }

    #[test]
    fn a_tree_survives_a_write_and_a_read_with_its_types_biggest_and_time() {
        let nodes = vec![
            node(usize::MAX, "C:\\", &[]),
            node(0, "Users", &[]),
            node(1, "a", &[("sqlite", 300), ("txt", 20)]),
            node(1, "b", &[("txt", 10), ("(none)", 5)]),
        ];
        let mut u = Usage::settle(nodes, true);
        u.scanned_at = 1_767_225_600;
        u.attach_biggest(vec![
            ("C:\\Users\\b\\copy.bin".into(), 400, 7),
            ("C:\\Users\\b\\blob.bin".into(), 900, 7),
            ("C:\\Users\\a\\x.txt".into(), 20, 8),
        ]);
        assert_eq!(u.biggest[0], ("C:\\Users\\b\\blob.bin".to_string(), 900), "attached largest first");
        assert_eq!(u.biggest.len(), 3);
        let bytes = u.encode("C:\\", Some(Checkpoint { journal_id: 5, next_usn: 99 }));
        assert!(bytes.starts_with(b"RSUSE2"));
        let (volume, cp, back) = Usage::decode(&bytes).expect("decodes");
        assert_eq!(volume, "C:\\");
        assert_eq!(cp.map(|c| (c.journal_id, c.next_usn)), Some((5, 99)));
        assert_eq!(back.scanned_at, 1_767_225_600);
        assert_eq!(back.types, u.types);
        assert_eq!(back.biggest, u.biggest);
        assert_eq!(back.biggest_with_folders(), u.biggest_with_folders());
        assert_eq!(back.nodes[3].own_types, vec![("txt".to_string(), 10), ("(none)".to_string(), 5)]);
        assert_eq!((back.root().bytes, back.complete), (u.root().bytes, true));
        // the summary for the next scan names the folders under the root
        let s = back.summary();
        assert_eq!((s.total, s.top.len()), (back.root().bytes, 1), "only Users sits under the root");
        assert_eq!(s.top[0], ("Users".to_string(), back.root().bytes));
        assert_eq!(back.last, None, "the compared scan is not part of the saved tree");

        // a tree saved under the old magic is not read as this format
        let mut old = bytes.clone();
        old[..6].copy_from_slice(b"RSUSE1");
        assert!(Usage::decode(&old).is_none());
        // a cut-off file is rejected whole
        assert!(Usage::decode(&bytes[..bytes.len() / 2]).is_none());
    }

    #[test]
    fn the_largest_list_is_capped_at_the_kept_number() {
        let nodes = vec![node(usize::MAX, "C:\\", &[]), node(0, "a", &[("bin", 1)])];
        let mut u = Usage::settle(nodes, true);
        let many: Vec<(String, u64, u64)> = (0..(BIGGEST_MAX + 50)).map(|i| (format!("C:\\a\\f{i}.bin"), i as u64 + 1, 9)).collect();
        u.attach_biggest(many);
        assert_eq!(u.biggest.len(), BIGGEST_MAX);
        assert_eq!(u.biggest[0].1, (BIGGEST_MAX + 50) as u64);
                assert_eq!(u.biggest[BIGGEST_MAX - 1].1, 51);
        assert_eq!(u.biggest_with_folders()[0].2, 9, "each entry keeps its folder FRN");
    }

    #[test]
    fn a_saved_scan_compares_folder_names_without_case() {
        let last = LastScan { at: 100, total: 500, top: vec![("Users".into(), 300), ("Windows".into(), 200)] };
        assert_eq!(last.bytes_of("users"), Some(300));
        assert_eq!(last.bytes_of("WINDOWS"), Some(200));
        assert_eq!(last.bytes_of("Program Files"), None);
    }

    #[test]
    fn the_tree_writer_accepts_only_an_ordinary_file_the_caller_made() {
        let dir = std::env::temp_dir().join(format!("rustysweep-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let u = Usage::settle(vec![node(usize::MAX, "C:\\", &[]), node(0, "Users", &[("txt", 10)])], true);

        let missing = dir.join("not-created.bin");
        assert!(write_tree(&missing, &dir, &u).is_err());
        assert!(!missing.exists(), "the writer must never create the file itself");

        assert!(write_tree(&dir, &dir, &u).is_err(), "a folder is refused");

        let out = dir.join("tree.bin");
        std::fs::write(&out, b"old contents").unwrap();
        write_tree(&out, &dir, &u).expect("an ordinary file the caller made is accepted");
        let back = decode_tree(&std::fs::read(&out).unwrap()).expect("reads back");
        assert_eq!(back.nodes.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
