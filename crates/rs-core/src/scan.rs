//! Sizing what was found, without changing anything.
//!
//! Counting hundreds of thousands of files is the slow half of a sweep — the uv cache alone is
//! 300,000 of them — so the walk is a small work queue. Workers take a directory, list it in
//! one large buffer (Windows `GetFileInformationByHandleEx(FileFullDirectoryInfo)`, which hands
//! back many entries per call instead of one syscall per file), sum what they saw, and push the
//! subdirectories back on the queue. Every item's numbers are added up in atomics, so items
//! finish in whatever order the disk allows and are still reported in their original order.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::{discover::Item, platform};

/// Whether another program holds a file open. Tests hand in their own.
pub trait OpenProbe: Send + Sync {
    fn is_open(&self, file: &Path) -> bool;
}

/// The real probe: tries the file with no sharing allowed.
pub struct RealProbe;

impl OpenProbe for RealProbe {
    fn is_open(&self, file: &Path) -> bool {
        platform::file_is_open(file)
    }
}

/// Never says open.
pub struct NeverOpen;

impl OpenProbe for NeverOpen {
    fn is_open(&self, _file: &Path) -> bool {
        false
    }
}

#[derive(Clone)]
pub struct DirStat {
    pub dir: PathBuf,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Clone)]
pub struct Found {
    pub item: Item,
    pub dirs: Vec<DirStat>,
    pub bytes: u64,
    pub files: u64,
    /// Why this item must be skipped whole, when a program of it is running.
    pub running: Option<&'static str>,
}

pub struct Report {
    pub found: Vec<Found>,
    /// Set when the time budget ran out before everything was sized.
    pub partial: bool,
}

/// How many files of a cache folder are tried for an open handle before calling the program idle.
const SAMPLE: usize = 8;

/// How many threads walk the tree at most: enough to keep an NVMe or a busy disk fed without
/// burying a spinning disk or an antivirus filter in parallel opens.
const MAX_WORKERS: usize = 8;

/// One directory to list.
struct Job {
    item: usize,
    top: usize,
    dir: PathBuf,
}

/// One directory listing: what it holds, from the listing itself (no second lookup per file).
struct Entry {
    path: PathBuf,
    is_dir: bool,
    len: u64,
}

/// The queue and the count of directories being worked on right now, so "no jobs and nobody
/// working" can be told from "no jobs yet".
struct Queue {
    jobs: VecDeque<Job>,
    active: usize,
    stop: bool,
}

/// What one of an item's top-level cache folders has added up so far. `pending` starts at 1 for
/// the folder itself, grows by one per subdirectory pushed and falls by one per directory done,
/// so it reaches zero exactly when that folder's whole tree has been walked.
struct Top {
    bytes: AtomicU64,
    files: AtomicU64,
    pending: AtomicUsize,
}

/// Workers run a step below normal priority, as rustyfiles' folder sizers do: the window keeps the
/// CPU and the disk for its animation and hover effects while the sweep runs.
#[cfg(windows)]
fn below_normal() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[cfg(not(windows))]
fn below_normal() {}

fn worker_count(jobs: usize) -> usize {
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let cap = std::env::var("RUSTYSWEEP_WORKERS").ok().and_then(|v| v.parse().ok()).unwrap_or(MAX_WORKERS);
    cpus.min(cap.max(1)).min(jobs.max(1))
}

/// Sizes already known for some cache folders, by item and by the index of the folder in
/// `item.dirs`, from a faster source than listing them (NTFS's file table). `None` and missing
/// entries are listed as usual. See `scan_pre`.
pub type PreSized = Vec<Vec<Option<(u64, u64)>>>;

/// Sizes every item. `budget` caps the whole scan; when it runs out, what was not finished is left
/// out and `partial` says so.
pub fn scan(items: Vec<Item>, budget: Duration, probe: Arc<dyn OpenProbe>) -> Report {
    scan_pre(items, budget, probe, &[])
}

/// [`scan`], with folders whose size is already known (`pre`) taken as they are instead of being
/// listed: only the rest of the tree is walked.
pub fn scan_pre(items: Vec<Item>, budget: Duration, probe: Arc<dyn OpenProbe>, pre: &[Vec<Option<(u64, u64)>>]) -> Report {
    let deadline = Instant::now() + budget;
    if items.is_empty() {
        return Report { found: Vec::new(), partial: false };
    }
    if Instant::now() >= deadline {
        return Report { found: Vec::new(), partial: true };
    }

    // A running program is known from its lock files, before any sizes are read.
    let running: Vec<Option<&'static str>> = items.iter().map(|it| running_reason(it, probe.as_ref())).collect();

    let tops: Vec<Vec<Top>> = items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            it.dirs
                .iter()
                .enumerate()
                .map(|(t, _)| match pre.get(i).and_then(|v| v.get(t)).copied().flatten() {
                    Some((bytes, files)) => Top { bytes: AtomicU64::new(bytes), files: AtomicU64::new(files), pending: AtomicUsize::new(0) },
                    None => Top { bytes: AtomicU64::new(0), files: AtomicU64::new(0), pending: AtomicUsize::new(1) },
                })
                .collect()
        })
        .collect();

    let mut initial = Vec::new();
    for (i, it) in items.iter().enumerate() {
        for (t, d) in it.dirs.iter().enumerate() {
            if tops[i][t].pending.load(Ordering::Relaxed) == 1 {
                initial.push(Job { item: i, top: t, dir: d.clone() });
            }
        }
    }

    let partial = AtomicBool::new(false);
    if !initial.is_empty() {
        let n = worker_count(initial.len());
        let shared = SharedQueue {
            queue: Mutex::new(Queue { jobs: initial.into(), active: 0, stop: false }),
            ready: Condvar::new(),
        };
        std::thread::scope(|scope| {
            for _ in 0..n {
                scope.spawn(|| {
                    below_normal();
                    walk(&shared, &tops, &partial, deadline);
                });
            }
        });
    }

    let mut found = Vec::with_capacity(items.len());
    let mut any_unfinished = false;
    let mut items = items.into_iter();
    for (i, item) in items.by_ref().enumerate() {
        let done = tops[i].iter().all(|t| t.pending.load(Ordering::Acquire) == 0);
        if !done {
            any_unfinished = true;
            continue;
        }
        let dirs: Vec<DirStat> = item
            .dirs
            .iter()
            .zip(&tops[i])
            .map(|(d, t)| DirStat { dir: d.clone(), bytes: t.bytes.load(Ordering::Acquire), files: t.files.load(Ordering::Acquire) })
            .collect();
        let bytes = dirs.iter().map(|d| d.bytes).sum();
        let files = dirs.iter().map(|d| d.files).sum();
        found.push(Found { item, dirs, bytes, files, running: running[i] });
    }
    Report { found, partial: partial.load(Ordering::Acquire) || any_unfinished }
}

struct SharedQueue {
    queue: Mutex<Queue>,
    ready: Condvar,
}

impl SharedQueue {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A worker: take a directory, list it, add it up, push what is under it, repeat.
fn walk(shared: &SharedQueue, tops: &[Vec<Top>], partial: &AtomicBool, deadline: Instant) {
    let mut entries: Vec<Entry> = Vec::with_capacity(512);
    loop {
        let job = {
            let mut q = shared.lock();
            loop {
                if q.stop {
                    return;
                }
                if let Some(j) = q.jobs.pop_front() {
                    q.active += 1;
                    break j;
                }
                if q.active == 0 {
                    // nothing queued and nobody working: the whole tree is done
                    shared.ready.notify_all();
                    return;
                }
                q = shared.ready.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };

        if Instant::now() >= deadline {
            partial.store(true, Ordering::Release);
            let mut q = shared.lock();
            q.stop = true;
            q.jobs.clear();
            q.active -= 1;
            shared.ready.notify_all();
            return;
        }

        entries.clear();
        // an unreadable or vanished folder counts as empty, not as a failed scan
        list_dir(&job.dir, &mut entries);
        let (mut bytes, mut files) = (0u64, 0u64);
        let mut kids: Vec<PathBuf> = Vec::new();
        for e in &entries {
            if e.is_dir {
                kids.push(e.path.clone());
            } else {
                bytes += e.len;
                files += 1;
            }
        }

        let top = &tops[job.item][job.top];
        top.bytes.fetch_add(bytes, Ordering::AcqRel);
        top.files.fetch_add(files, Ordering::AcqRel);

        let mut q = shared.lock();
        q.active -= 1;
        let k = kids.len();
        if k > 0 {
            top.pending.fetch_add(k, Ordering::AcqRel);
            for dir in kids {
                q.jobs.push_back(Job { item: job.item, top: job.top, dir });
            }
        }
        top.pending.fetch_sub(1, Ordering::AcqRel);
        shared.ready.notify_all();
    }
}

/// Lists one directory into `out`. Entries that are links (reparse points, symlinks) are left
/// out: the sweep never follows them, so it neither counts nor enters what they point at.
#[cfg(windows)]
fn list_dir(dir: &Path, out: &mut Vec<Entry>) {
    use std::os::windows::ffi::OsStringExt as _;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_FULL_DIR_INFO, FileFullDirectoryInfo, GetFileInformationByHandleEx, OPEN_EXISTING,
    };

    let wide = verbatim(dir);
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return;
    }

    // 64 KiB is the buffer size Microsoft's own samples use: thousands of short names, or a few
    // hundred long ones, come back per call instead of one name per call.
    let mut buf: Vec<u64> = vec![0; 8192];
    let buf_bytes = (buf.len() * std::mem::size_of::<u64>()) as u32;
    loop {
        let got = unsafe { GetFileInformationByHandleEx(h, FileFullDirectoryInfo, buf.as_mut_ptr() as *mut _, buf_bytes) };
        if got == 0 {
            // ERROR_NO_MORE_FILES, or a failure: either way the listing is over
            break;
        }
        let mut off = 0usize;
        loop {
            let info = unsafe { &*((buf.as_ptr() as *const u8).add(off) as *const FILE_FULL_DIR_INFO) };
            let name_len = info.FileNameLength as usize / 2;
            let name = unsafe { std::slice::from_raw_parts(std::ptr::addr_of!(info.FileName) as *const u16, name_len) };
            // `.` and `..` come back in the listing and are not files
            let dotish = (name.len() == 1 && name[0] == 46) || (name.len() == 2 && name[0] == 46 && name[1] == 46);
            if !dotish && info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                let is_dir = info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
                out.push(Entry {
                    path: dir.join(std::ffi::OsString::from_wide(name)),
                    is_dir,
                    len: if is_dir { 0 } else { info.EndOfFile.max(0) as u64 },
                });
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            off += info.NextEntryOffset as usize;
        }
    }
    unsafe { CloseHandle(h) };
}

/// A path with the `\\?\` prefix Windows needs for paths past the old 260-character limit.
#[cfg(windows)]
fn verbatim(path: &Path) -> Vec<u16> {
    // Under the `\\?\` prefix Windows takes a forward slash as part of a name, not a separator,
    // so a path built from a `/`-separated root has to be normalised first.
    let s = path.to_string_lossy().replace('/', "\\");
    let absolute = s.starts_with(r"\\") || (s.len() >= 2 && s.as_bytes()[1] == b':');
    let full = if !absolute {
        s
    } else if s.starts_with(r"\\?\") {
        s
    } else if let Some(rest) = s.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{rest}")
    } else {
        format!(r"\\?\{s}")
    };
    full.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Everywhere else: the standard walker, one entry at a time.
#[cfg(not(windows))]
fn list_dir(dir: &Path, out: &mut Vec<Entry>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if platform::entry_is_reparse(&e) {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        out.push(Entry { path: e.path(), is_dir: md.is_dir(), len: if md.is_dir() { 0 } else { md.len() } });
    }
}

fn running_reason(item: &Item, probe: &dyn OpenProbe) -> Option<&'static str> {
    // a rule (Temp, a package cache) or a Recycle Bin is not one program: a file open in it does
    // not mean the rest is in use
    if item.id.starts_with("rule:") || item.id.starts_with("recycle:") {
        return None;
    }
    for m in &item.markers {
        if m.is_file() && probe.is_open(m) {
            return Some("its lock file is held open");
        }
    }
    for d in &item.dirs {
        for f in sample_files(d) {
            if probe.is_open(&f) {
                return Some("a file in its cache is open");
            }
        }
    }
    None
}

/// A few files of a cache folder, top level first, for the open check.
fn sample_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    let mut looked_into = 0usize;
    while let Some(d) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if out.len() >= SAMPLE {
                return out;
            }
            if platform::entry_is_reparse(&e) {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => {
                    looked_into += 1;
                    if looked_into <= 4 {
                        dirs.push(e.path());
                    }
                }
                Ok(_) => out.push(e.path()),
                Err(_) => {}
            }
        }
    }
    out
}
