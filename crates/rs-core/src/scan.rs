//! Sizing what was found, without changing anything.
//!
//! Counting hundreds of thousands of files is the slow half of a sweep — the uv cache alone is
//! 300,000 of them — so the walk is a small work queue. Workers take a directory, list it in
//! one large buffer (Windows `GetFileInformationByHandleEx(FileFullDirectoryInfo)`, which hands
//! back many entries per call instead of one syscall per file), sum what they saw, and push the
//! subdirectories back on the queue. Every item's numbers are added up in atomics, so items
//! finish in whatever order the disk allows and are still reported in their original order.
//!
//! On Windows a subdirectory is opened from its parent's handle (`NtCreateFile` with
//! `RootDirectory`, the name straight from the parent's listing), not from its full path:
//! resolving `C:\Users\...\cache\packages\...\x\y\z` from the drive root again for each of
//! the 50,000 folders was most of the scan's cost. The parent's handle is kept open by the
//! children still queued (shared, `Arc`), and the flags refuse links, so an open can only land
//! on a real folder in the listing that produced the name. `RUSTYSWEEP_RELATIVE=0` forces the
//! old full-path opens, for an A/B in the same build.
//!
//! A repeat scan can skip the listing of every folder whose own last-write time is the one the
//! last scan recorded (`cache.rs`): one stat in place of an open and a full listing, and the
//! numbers, file count and subfolder names come from the cache instead. Folders with a changed
//! time, a missing entry, or an item with an age or keep filter are listed as before.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::cache::{self, DirEntry, SizeCache};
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
    /// Folders served from the size cache instead of being listed.
    pub cached_dirs: usize,
    /// Folders this scan listed and summed itself (only counted for items the cache covers).
    pub listed_dirs: usize,
}

/// How many files of a cache folder are tried for an open handle before calling the program idle.
const SAMPLE: usize = 8;

/// How many threads walk the tree at most: enough to keep an NVMe or a busy disk fed without
/// burying a spinning disk or an antivirus filter in parallel opens.
const MAX_WORKERS: usize = 8;

/// One directory to list. `up` is how it is reached on Windows: the open handle of the folder it
/// sits in and its own name there (see `open_child`).
struct Job {
    item: usize,
    top: usize,
    dir: PathBuf,
    up: Option<Up>,
    /// The folder's last-write time when the parent's listing already gave it (nanoseconds since
    /// the Unix epoch, 0 when that listing had none). `None` means a stat is needed to know it.
    mtime_ns: Option<u64>,
}

/// The open handle of a folder, closed when the last job holding it is done.
#[cfg(windows)]
struct DirHandle(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
unsafe impl Send for DirHandle {}
#[cfg(windows)]
unsafe impl Sync for DirHandle {}

#[cfg(windows)]
impl Drop for DirHandle {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(windows)]
struct Up {
    parent: Arc<DirHandle>,
    name: Vec<u16>,
}

#[cfg(not(windows))]
struct Up;

/// One directory listing: what it holds, from the listing itself (no second lookup per file).
#[cfg(windows)]
struct Entry {
    name: Vec<u16>,
    is_dir: bool,
    len: u64,
    /// Last write time, seconds since the Unix epoch (0 when the listing has none).
    modified: u64,
    /// The same time in nanoseconds, for telling one write from another between scans.
    modified_ns: u64,
    /// Creation time, seconds since the Unix epoch (0 when the listing has none).
    created: u64,
}

#[cfg(not(windows))]
struct Entry {
    path: PathBuf,
    is_dir: bool,
    len: u64,
    modified: u64,
    modified_ns: u64,
    created: u64,
}

/// What one item's scan leaves out, from its rule: files changed in the last `min_age_days`
/// days (a running installer still needs them), and the folders named in `keep`.
struct Filter {
    /// Files modified after this unix time are not counted (None: count everything).
    cutoff: Option<u64>,
    keep: Vec<String>,
}

impl Filter {
    fn from_item(it: &Item, now_unix: u64) -> Filter {
        let cutoff = it.min_age_days.map(|d| now_unix.saturating_sub(u64::from(d) * 86_400));
        Filter { cutoff, keep: it.keep.clone() }
    }

    fn kept_dir(&self, name: &str) -> bool {
        self.keep.iter().any(|k| k.eq_ignore_ascii_case(name))
    }

    /// A file is recent when either its creation or its last write time is inside the days.
    /// A file unpacked from a zip or by an installer keeps the date it had in the package, so
    /// its write time can be years old while it appeared in Temp a minute ago.
    fn too_new(&self, modified: u64, created: u64) -> bool {
        matches!(self.cutoff, Some(c) if modified.max(created) > c)
    }
}

/// Seconds since the Unix epoch now, for the age filter.
pub(crate) fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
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

/// Sizes every item without the size cache. `budget` caps the whole scan; when it runs out, what
/// was not finished is left out and `partial` says so.
pub fn scan(items: Vec<Item>, budget: Duration, probe: Arc<dyn OpenProbe>) -> Report {
    scan_cached(items, budget, probe, None)
}

/// Sizes every item, serving folders from `cache` while their own last-write time has not moved
/// since they were listed (see `cache.rs`), and replacing the cache with what this scan saw when
/// the scan finishes whole.
pub fn scan_cached(items: Vec<Item>, budget: Duration, probe: Arc<dyn OpenProbe>, cache: Option<&mut SizeCache>) -> Report {
    let deadline = Instant::now() + budget;
    if items.is_empty() {
        return Report { found: Vec::new(), partial: false, cached_dirs: 0, listed_dirs: 0 };
    }
    if Instant::now() >= deadline {
        return Report { found: Vec::new(), partial: true, cached_dirs: 0, listed_dirs: 0 };
    }

    // A running program is known from its lock files, before any sizes are read.
    let running: Vec<Option<&'static str>> = items.iter().map(|it| running_reason(it, probe.as_ref())).collect();
    // Age and keep rules of the items (Temporary files leaves recent files and rustyfiles' own
    // archive folder out), taken once so the whole scan uses the same moment.
    let now = now_unix();
    let filters: Vec<Filter> = items.iter().map(|it| Filter::from_item(it, now)).collect();
    // An item whose totals do not depend on the clock or on kept names keeps the same number
    // between scans, so its folders may come from the cache; the others are always listed.
    let cacheable: Vec<bool> = filters.iter().map(|f| f.cutoff.is_none() && f.keep.is_empty()).collect();

    let tops: Vec<Vec<Top>> = items
        .iter()
        .map(|it| {
            it.dirs
                .iter()
                .map(|_| Top { bytes: AtomicU64::new(0), files: AtomicU64::new(0), pending: AtomicUsize::new(1) })
                .collect()
        })
        .collect();

    let mut initial = Vec::new();
    for (i, it) in items.iter().enumerate() {
        for (t, d) in it.dirs.iter().enumerate() {
            initial.push(Job { item: i, top: t, dir: d.clone(), up: None, mtime_ns: None });
        }
    }

    let partial_flag = AtomicBool::new(false);
    let (cached_dirs, listed_dirs, fresh, stat_ns): (usize, usize, Vec<(String, DirEntry)>, u64) = {
        let wire = Wire {
            tops: &tops,
            filters: &filters,
            cacheable: &cacheable,
            cache: cache.as_deref(),
            fresh: Mutex::new(Vec::new()),
            cached_dirs: AtomicUsize::new(0),
            listed_dirs: AtomicUsize::new(0),
            stat_ns: AtomicU64::new(0),
        };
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
                        walk(&shared, &wire, &partial_flag, deadline);
                    });
                }
            });
        }
        (
            wire.cached_dirs.load(Ordering::Acquire),
            wire.listed_dirs.load(Ordering::Acquire),
            std::mem::take(&mut *wire.fresh.lock().unwrap_or_else(|e| e.into_inner())),
            wire.stat_ns.load(Ordering::Relaxed),
        )
    };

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
    if cache.is_some() && std::env::var_os("RUSTYSWEEP_TIMING").is_some() {
        eprintln!(
            "cache: folders from cache={} listed={} stat time={} ms (summed over workers)",
            cached_dirs,
            listed_dirs,
            stat_ns / 1_000_000
        );
    }
    let partial = partial_flag.load(Ordering::Acquire) || any_unfinished;
    if let Some(c) = cache
        && !partial
    {
        // a whole scan knows every folder it covers, so the cache becomes exactly what it saw
        let mut entries = std::collections::HashMap::with_capacity(fresh.len());
        entries.extend(fresh);
        c.replace(entries);
    }
    Report { found, partial, cached_dirs, listed_dirs }
}

/// Sizes every item, keeping the folder numbers in the cache file at `cache_path` for the next
/// scan. `RUSTYSWEEP_NO_CACHE=1` skips the file and lists everything, for an A/B in one build.
pub fn scan_with_cache(items: Vec<Item>, budget: Duration, probe: Arc<dyn OpenProbe>, cache_path: &Path) -> Report {
    if !cache::enabled() {
        return scan(items, budget, probe);
    }
    let mut c = SizeCache::load(cache_path);
    let report = scan_cached(items, budget, probe, Some(&mut c));
    if !report.partial {
        // a cache file that cannot be written is not a scan failure
        let _ = c.save(cache_path);
    }
    report
}

/// What the workers share besides the queue.
struct Wire<'a> {
    tops: &'a [Vec<Top>],
    filters: &'a [Filter],
    cacheable: &'a [bool],
    cache: Option<&'a SizeCache>,
    /// Folders this scan confirmed or listed, to become the cache file when it finishes whole.
    fresh: Mutex<Vec<(String, DirEntry)>>,
    cached_dirs: AtomicUsize,
    listed_dirs: AtomicUsize,
    stat_ns: AtomicU64,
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

/// One folder a worker takes: served from the size cache when its own last-write time has not
/// moved, listed and added up otherwise. Either way its subfolders are pushed back on the queue.
fn walk(shared: &SharedQueue, wire: &Wire<'_>, partial: &AtomicBool, deadline: Instant) {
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

        let filter = &wire.filters[job.item];
        let can_cache = wire.cacheable[job.item];
        // The folder's own last-write time: the parent's listing gave it when the folder was just
        // read, otherwise one stat. 0 means unknown, and a folder without a time is always listed.
        let mtime_ns = match job.mtime_ns {
            Some(m) => m,
            None if can_cache => {
                let t0 = Instant::now();
                let m = stat_dir_mtime_ns(&job.dir);
                wire.stat_ns.fetch_add(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
                m
            }
            None => 0,
        };
        let remembered = if can_cache && mtime_ns != 0 {
            wire.cache.and_then(|c| c.get(&job.dir)).filter(|e| e.mtime == mtime_ns)
        } else {
            None
        };

        entries.clear();
        // an unreadable or vanished folder counts as empty, not as a failed scan
        let (mut bytes, mut files) = (0u64, 0u64);
        let mut kids: Vec<Job> = Vec::new();
        if let Some(e) = remembered {
            wire.cached_dirs.fetch_add(1, Ordering::AcqRel);
            bytes = e.bytes;
            files = e.files;
            for name in &e.subdirs {
                kids.push(Job { item: job.item, top: job.top, dir: job.dir.join(name), up: None, mtime_ns: None });
            }
            if can_cache {
                wire.fresh.lock().unwrap_or_else(|e| e.into_inner()).push((cache::key(&job.dir), e.clone()));
            }
        } else {
            let mut subdirs: Vec<String> = Vec::new();
            let mut listed = false;
            #[cfg(windows)]
            {
                use std::os::windows::ffi::OsStringExt as _;
                let held = open_job(&job.dir, job.up.as_ref());
                if let Some(h) = &held {
                    list_handle(h.0, &mut entries);
                    listed = true;
                }
                for e in &entries {
                    if e.is_dir {
                        let name = String::from_utf16_lossy(&e.name);
                        if !filter.keep.is_empty() && filter.kept_dir(&name) {
                            continue;
                        }
                        subdirs.push(name);
                        if let Some(h) = &held {
                            kids.push(Job {
                                item: job.item,
                                top: job.top,
                                dir: job.dir.join(std::ffi::OsString::from_wide(&e.name)),
                                up: Some(Up { parent: Arc::clone(h), name: e.name.clone() }),
                                mtime_ns: Some(e.modified_ns),
                            });
                        }
                    } else if !filter.too_new(e.modified, e.created) {
                        bytes += e.len;
                        files += 1;
                    }
                }
                // `held` drops here; the child jobs keep the handle alive through their `Arc`
            }
            #[cfg(not(windows))]
            {
                list_dir(&job.dir, &mut entries);
                listed = true;
                for e in &entries {
                    if e.is_dir {
                        let name = e.path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default().to_string();
                        if filter.kept_dir(&name) {
                            continue;
                        }
                        subdirs.push(name);
                        kids.push(Job { item: job.item, top: job.top, dir: e.path.clone(), up: None, mtime_ns: Some(e.modified_ns) });
                    } else if !filter.too_new(e.modified, e.created) {
                        bytes += e.len;
                        files += 1;
                    }
                }
            }
            if can_cache {
                wire.listed_dirs.fetch_add(1, Ordering::AcqRel);
                if listed && mtime_ns != 0 {
                    wire.fresh.lock().unwrap_or_else(|e| e.into_inner()).push((
                        cache::key(&job.dir),
                        DirEntry { mtime: mtime_ns, bytes, files, subdirs },
                    ));
                }
            }
        }

        let top = &wire.tops[job.item][job.top];
        top.bytes.fetch_add(bytes, Ordering::AcqRel);
        top.files.fetch_add(files, Ordering::AcqRel);

        let mut q = shared.lock();
        q.active -= 1;
        let k = kids.len();
        if k > 0 {
            top.pending.fetch_add(k, Ordering::AcqRel);
            for kid in kids {
                q.jobs.push_back(kid);
            }
        }
        top.pending.fetch_sub(1, Ordering::AcqRel);
        shared.ready.notify_all();
    }
}

/// A folder's own last-write time in nanoseconds since the Unix epoch, from one stat: 0 when it
/// is gone, is not a plain folder (a link is never followed), or has no usable time.
#[cfg(windows)]
fn stat_dir_mtime_ns(dir: &Path) -> u64 {
    use windows_sys::Win32::Storage::FileSystem::{GetFileAttributesExW, GetFileExInfoStandard, WIN32_FILE_ATTRIBUTE_DATA};

    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

    // GetFileAttributesExW is one query with no open handle: the same attributes a listing gives,
    // at a fraction of an open's cost, which is what makes reading 100,000 folder times affordable.
    let wide = verbatim(dir);
    let mut data: WIN32_FILE_ATTRIBUTE_DATA = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetFileAttributesExW(wide.as_ptr(), GetFileExInfoStandard, &mut data as *mut _ as *mut _) };
    if ok == 0 {
        return 0;
    }
    if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 || data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return 0;
    }
    let ft = (i64::from(data.ftLastWriteTime.dwHighDateTime) << 32) | i64::from(data.ftLastWriteTime.dwLowDateTime);
    filetime_to_unix_ns(ft)
}

/// Everywhere else, the standard stat.
#[cfg(not(windows))]
fn stat_dir_mtime_ns(dir: &Path) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(dir) else { return 0 };
    if m.file_type().is_symlink() || !m.is_dir() {
        return 0;
    }
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

/// Whether subdirectories are opened from their parent's handle (the default; see the module
/// docs). `RUSTYSWEEP_RELATIVE=0` turns it off for an A/B in the same build.
#[cfg(windows)]
fn relative_opens() -> bool {
    use std::sync::OnceLock;
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("RUSTYSWEEP_RELATIVE").map(|v| v != "0").unwrap_or(true))
}

/// The open folder to list for `dir`: through the parent's handle when there is one, falling
/// back to the full path when that fails (or when the A/B switch is off).
#[cfg(windows)]
fn open_job(dir: &Path, up: Option<&Up>) -> Option<Arc<DirHandle>> {
    if relative_opens() {
        if let Some(up) = up {
            if let Some(h) = open_child(up.parent.0, &up.name) {
                return Some(Arc::new(DirHandle(h)));
            }
        }
    }
    open_path(dir).map(|h| Arc::new(DirHandle(h)))
}

/// Opens a folder by its full path.
#[cfg(windows)]
fn open_path(dir: &Path) -> Option<windows_sys::Win32::Foundation::HANDLE> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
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
    (h != INVALID_HANDLE_VALUE).then_some(h)
}

/// Opens one folder by name inside an already-open folder (`NtCreateFile` with `RootDirectory`):
/// one lookup, no path resolved from the drive root. The name is the one the parent's listing
/// gave, and the flags refuse links (`FILE_OPEN_REPARSE_POINT`) and ask for a directory only, so
/// it cannot land on anything but a real folder; `OBJ_CASE_INSENSITIVE` matches the NTFS rule.
#[cfg(windows)]
fn open_child(parent: windows_sys::Win32::Foundation::HANDLE, name: &[u16]) -> Option<windows_sys::Win32::Foundation::HANDLE> {
    use windows_sys::Win32::Foundation::{HANDLE, UNICODE_STRING};
    use windows_sys::Win32::Storage::FileSystem::{FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, SYNCHRONIZE};
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
    use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows_sys::Wdk::Storage::FileSystem::{
        NtCreateFile, FILE_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_FOR_BACKUP_INTENT, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
    };
    // NTFS names stop at 255 units; a longer one did not come from a listing
    if name.is_empty() || name.len() > 255 || name.len() * 2 > u16::MAX as usize {
        return None;
    }
    let string = UNICODE_STRING {
        Length: (name.len() * 2) as u16,
        MaximumLength: (name.len() * 2) as u16,
        Buffer: name.as_ptr() as *mut u16,
    };
    let attrs = OBJECT_ATTRIBUTES {
        Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent,
        ObjectName: &string,
        Attributes: 0x40, // OBJ_CASE_INSENSITIVE
        SecurityDescriptor: std::ptr::null(),
        SecurityQualityOfService: std::ptr::null(),
    };
    let mut h: HANDLE = std::ptr::null_mut();
    let mut iosb: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
    let options = FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT | FILE_OPEN_FOR_BACKUP_INTENT;
    let status = unsafe {
        NtCreateFile(
            &mut h,
            FILE_LIST_DIRECTORY | SYNCHRONIZE,
            &attrs,
            &mut iosb,
            std::ptr::null(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            options,
            std::ptr::null(),
            0,
        )
    };
    (status >= 0 && !h.is_null()).then_some(h)
}

/// A `FILETIME` (100 ns units since 1601) as seconds since the Unix epoch; 0 for a value before
/// the epoch (a folder Windows stamped with nothing useful).
pub(crate) fn filetime_to_unix(ft: i64) -> u64 {
    const EPOCH_DIFF: i64 = 116_444_736_000_000_000;
    if ft <= EPOCH_DIFF {
        return 0;
    }
    ((ft - EPOCH_DIFF) / 10_000_000) as u64
}

/// The same `FILETIME` in nanoseconds since the Unix epoch, which keeps the 100 ns steps: the
/// size cache tells one write from the next by this, and two writes in one second are common.
pub(crate) fn filetime_to_unix_ns(ft: i64) -> u64 {
    const EPOCH_DIFF: i64 = 116_444_736_000_000_000;
    if ft <= EPOCH_DIFF {
        return 0;
    }
    ((ft - EPOCH_DIFF) as u64).saturating_mul(100)
}

/// Lists one open directory into `out`. Entries that are links (reparse points, symlinks) are
/// left out: the sweep never follows them, so it neither counts nor enters what they point at.
#[cfg(windows)]
fn list_handle(h: windows_sys::Win32::Foundation::HANDLE, out: &mut Vec<Entry>) {
    use windows_sys::Win32::Storage::FileSystem::{
        FileFullDirectoryInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FULL_DIR_INFO,
    };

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
                    name: name.to_vec(),
                    is_dir,
                    len: if is_dir { 0 } else { info.EndOfFile.max(0) as u64 },
                    modified: filetime_to_unix(info.LastWriteTime),
                    modified_ns: filetime_to_unix_ns(info.LastWriteTime),
                    created: filetime_to_unix(info.CreationTime),
                });
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            off += info.NextEntryOffset as usize;
        }
    }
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
        let secs = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        let nanos = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos().min(u128::from(u64::MAX)) as u64).unwrap_or(0);
        let modified = secs(md.modified());
        let modified_ns = nanos(md.modified());
        let created = secs(md.created());
        out.push(Entry { path: e.path(), is_dir: md.is_dir(), len: if md.is_dir() { 0 } else { md.len() }, modified, modified_ns, created });
    }
}

/// Why an item's program looks like it is running right now: a lock file it holds open, or one
/// of a few files in its cache. `clean()` asks again right before deleting, because a program
/// may have been opened after the scan.
pub fn running_reason(item: &Item, probe: &dyn OpenProbe) -> Option<&'static str> {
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
