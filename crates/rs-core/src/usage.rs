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
        Usage { nodes, children, first, count, complete }
    }

    fn encode(&self, volume: &str, journal: Option<Checkpoint>) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.nodes.len() * 48);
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
        out.extend_from_slice(&(self.nodes.len() as u32).to_le_bytes());
        for n in &self.nodes {
            let parent = if n.parent == usize::MAX { u32::MAX } else { n.parent as u32 };
            out.extend_from_slice(&parent.to_le_bytes());
            out.extend_from_slice(&n.frn.to_le_bytes());
            out.extend_from_slice(&n.bytes.to_le_bytes());
            out.extend_from_slice(&n.own.to_le_bytes());
            out.extend_from_slice(&n.files.to_le_bytes());
            put_str(&mut out, &n.name);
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
            nodes.push(UsageNode { parent, frn, name, bytes, own, files });
        }
        Some((volume, journal, Usage::index(nodes, true)))
    }
}

const MAGIC: &[u8] = b"RSUSE1";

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
    let result = crate::scan::folder_usage(root, budget, progress, cancel, reuse.as_ref());
    if !result.complete || !enabled {
        return result;
    }
    if let (Some(cp), Some(dir)) = (checkpoint, cache_dir) {
        let _ = Store::write(dir, &volume, Some(cp), &result);
    }
    result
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

/// Writes a finished tree to `path`, for the elevated fast scan to hand back to the window.
pub fn write_tree(path: &Path, root: &Path, usage: &Usage) -> std::io::Result<()> {
    let volume = crate::usn::volume_of(root);
    std::fs::write(path, usage.encode(&volume, None))
}

/// Reads a tree written by `write_tree`.
pub fn read_tree(path: &Path) -> Option<Usage> {
    let bytes = std::fs::read(path).ok()?;
    let (_, _, usage) = Usage::decode(&bytes)?;
    Some(usage)
}

/// Saves a finished tree as the drive's remembered tree, matching `journal` (from `checkpoint`
/// taken before the tree was read). Nothing is saved without a journal position to check it by.
pub fn remember(root: &Path, usage: &Usage, cache_dir: &Path, journal: Option<Checkpoint>) {
    let volume = crate::usn::volume_of(root);
    if volume.is_empty() || !usage.complete {
        return;
    }
    if let Some(cp) = journal {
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
