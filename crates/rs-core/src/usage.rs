//! Where the space on a fixed drive went: the size of every folder from one read-only walk, so
//! the window can show the tree largest-first and open a folder without walking again. Nothing
//! here is ever deleted, and links are never followed (the walk honours that, not this file).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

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

    /// Puts `nodes` in their final shape: the parents already hold the sum of their children
    /// only after this runs, so it adds every folder's total to its parent deepest-first
    /// (parents are always created before their children) and sorts each child list by size.
    pub(crate) fn settle(mut nodes: Vec<UsageNode>, complete: bool) -> Usage {
        for i in (1..nodes.len()).rev() {
            let parent = nodes[i].parent;
            let bytes = nodes[i].bytes;
            if parent < i {
                nodes[parent].bytes = nodes[parent].bytes.saturating_add(bytes);
            }
        }
        let n = nodes.len();
        let mut order: Vec<usize> = (1..n).collect();
        order.sort_by_key(|&i| (nodes[i].parent, std::cmp::Reverse(nodes[i].bytes), nodes[i].name.clone()));
        let mut first = vec![0u32; n];
        let mut count = vec![0u32; n];
        let mut children = Vec::with_capacity(n.saturating_sub(1));
        for i in order {
            let p = nodes[i].parent;
            if count[p] == 0 {
                first[p] = children.len() as u32;
            }
            count[p] += 1;
            children.push(i);
        }
        Usage { nodes, children, first, count, complete }
    }
}

/// What the walk reports while it runs, read by the page's timer.
#[derive(Default)]
pub struct Progress {
    pub folders: AtomicU64,
    pub files: AtomicU64,
    pub bytes: AtomicU64,
}

impl Progress {
    /// Folders opened, files counted and bytes counted so far.
    pub fn snapshot(&self) -> (u64, u64, u64) {
        (self.folders.load(Ordering::Relaxed), self.files.load(Ordering::Relaxed), self.bytes.load(Ordering::Relaxed))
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
pub fn usage(root: &Path, budget: Duration, progress: &Progress, cancel: &AtomicBool) -> Usage {
    crate::scan::folder_usage(root, budget, progress, cancel)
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
