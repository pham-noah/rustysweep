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
//! A repeat scan can skip an item whole (`cache.rs`, `usn.rs`): the last walk saved the item's
//! numbers, the file reference numbers of every folder it listed, and the NTFS change journal's
//! position. If the journal has no record since then whose parent folder is one of those FRNs,
//! nothing inside the item changed and the numbers stand without a single folder being opened.
//! An item the journal mentions is walked again and its record replaced.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::cache::{self, DirNumbers, ItemRecord, SizeCache};
use crate::usage::{Progress, Reuse, Usage, UsageNode};
use crate::usn::Gate;
use crate::{discover::Item, platform, usage, usn};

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
    /// Items whose numbers came straight from the cache: the change journal named none of their
    /// folders since the last scan, so nothing inside them was opened this time.
    pub cached_items: usize,
    /// Cacheable items (no age or keep filter, on a volume whose journal answered) this scan
    /// walked anyway, because the journal named them or the cache had no record yet.
    pub walked_items: usize,
    /// Set by `sweep::sweep` when the item list came from the cache without a discovery walk.
    pub discovery_cached: bool,
    /// Items sized from the volume's file table (the administrator fast scan) without walking.
    pub mft_items: usize,
}

/// Folder totals already known from the volume's file table (the administrator fast scan):
/// `presize_key(folder)` -> (bytes under it, files under it).
pub type Presized = HashMap<String, (u64, u64)>;

/// How far the sizing half of a scan has come: how many items it was given and how many are
/// finished (their folders all listed, or their numbers taken whole from the cache or the file
/// table). The window reads this while the scan runs so the wait shows a count.
#[derive(Default)]
pub struct ScanProgress {
    pub total_items: AtomicUsize,
    pub done_items: AtomicUsize,
}

/// The key a folder gets in [`Presized`]: the same path however it was spelled, lower case with
/// backslashes, as NTFS compares names.
pub fn presize_key(dir: &Path) -> String {
    let mut s = dir.to_string_lossy().replace('/', "\\");
    while s.ends_with('\\') && s.len() > 3 {
        s.pop();
    }
    s.to_ascii_lowercase()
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
    /// Creation time, seconds since the Unix epoch (0 when the listing has none).
    created: u64,
}

#[cfg(not(windows))]
struct Entry {
    path: PathBuf,
    is_dir: bool,
    len: u64,
    modified: u64,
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

/// Sizes every item, serving an item whole from `cache` when the change journal names none of
/// its folders since the last scan (see `cache.rs`, `usn.rs`), and replacing the cache with what
/// this scan saw when it finishes whole.
pub fn scan_cached(items: Vec<Item>, budget: Duration, probe: Arc<dyn OpenProbe>, cache: Option<&mut SizeCache>) -> Report {
    scan_gated(items, budget, probe, cache, None)
}

/// The same, judged against journal answers `gate` already read for this sweep. Without one the
/// scan asks the volumes its items live on itself. `sweep::sweep` passes the gate it asked
/// before discovery, so both halves of a sweep trust the same answer and the checkpoints saved
/// are the earliest of the sweep, taken before anything was walked.
pub fn scan_gated(items: Vec<Item>, budget: Duration, probe: Arc<dyn OpenProbe>, cache: Option<&mut SizeCache>, gate: Option<&Gate>) -> Report {
    scan_gated_pre(items, budget, probe, cache, gate, None)
}

/// Like [`scan_gated`], with folder totals the volume's file table already gave (the
/// administrator fast scan): an item whose rule keeps no files behind and whose every folder
/// has a total there is counted from them instead of being walked.
pub fn scan_gated_pre(
    items: Vec<Item>,
    budget: Duration,
    probe: Arc<dyn OpenProbe>,
    cache: Option<&mut SizeCache>,
    gate: Option<&Gate>,
    presized: Option<&Presized>,
) -> Report {
    scan_gated_tracked(items, budget, probe, cache, gate, presized, None)
}

/// Like [`scan_gated_pre`], and keeps `progress` up to date while the folders are walked: the
/// items handed to it, and the items whose numbers are complete.
#[allow(clippy::too_many_arguments)] // the six inputs of the scan plus the counter it reports into
pub fn scan_gated_tracked(
    items: Vec<Item>,
    budget: Duration,
    probe: Arc<dyn OpenProbe>,
    cache: Option<&mut SizeCache>,
    gate: Option<&Gate>,
    presized: Option<&Presized>,
    progress: Option<&ScanProgress>,
) -> Report {
    let deadline = Instant::now() + budget;
    if let Some(p) = progress {
        p.total_items.store(items.len(), Ordering::Relaxed);
    }
    if items.is_empty() {
        return Report { found: Vec::new(), partial: false, cached_items: 0, walked_items: 0, discovery_cached: false, mft_items: 0 };
    }
    if Instant::now() >= deadline {
        return Report { found: Vec::new(), partial: true, cached_items: 0, walked_items: 0, discovery_cached: false, mft_items: 0 };
    }

    // A running program is known from its lock files, before any sizes are read.
    let running: Vec<Option<&'static str>> = items.iter().map(|it| running_reason(it, probe.as_ref())).collect();
    // Age and keep rules of the items (Temporary files leaves recent files and rustyfiles' own
    // archive folder out), taken once so the whole scan uses the same moment.
    let now = now_unix();
    let filters: Vec<Filter> = items.iter().map(|it| Filter::from_item(it, now)).collect();
    // An item whose totals do not depend on the clock or on kept names keeps the same number
    // between scans, so it may come from the cache; the others are always listed.
    let cacheable: Vec<bool> = filters.iter().map(|f| f.cutoff.is_none() && f.keep.is_empty()).collect();

    // The journal answers this scan judges against: the sweep's own when it passed one, else
    // asked here for the volumes the items live on.
    let own_gate;
    let gate: Option<&Gate> = match (cache.is_some(), gate) {
        (true, Some(g)) => Some(g),
        (true, None) => {
            let mut asked: Vec<String> = Vec::new();
            for it in &items {
                for d in &it.dirs {
                    let v = usn::volume_of(d);
                    if !v.is_empty() && !asked.contains(&v) {
                        asked.push(v);
                    }
                }
            }
            own_gate = Gate::capture(cache.as_deref(), &asked);
            Some(&own_gate)
        }
        _ => None,
    };
    let mut from_cache: Vec<Option<Vec<DirNumbers>>> = vec![None; items.len()];
    let frns: Vec<Mutex<Frns>> = (0..items.len()).map(|_| Mutex::new(Frns::new())).collect();
    let mut usn_ok: Vec<bool> = vec![false; items.len()];
    let mut volumes: Vec<Vec<String>> = vec![Vec::new(); items.len()];
    let mut tops_frn: Vec<Vec<u64>> = vec![Vec::new(); items.len()];
    if let Some(c) = cache.as_deref()
        && let Some(g) = gate
    {
        for (i, it) in items.iter().enumerate() {
            if !cacheable[i] {
                continue;
            }
            let mut vols: Vec<String> = Vec::new();
            let mut ok = true;
            for d in &it.dirs {
                let v = usn::volume_of(d);
                if v.is_empty() || !g.has_journal(&v) {
                    ok = false;
                    break;
                }
                if !vols.contains(&v) {
                    vols.push(v);
                }
            }
            if !ok {
                continue;
            }
            volumes[i] = vols;
            // The record stands when the journal could say what happened since the last scan on
            // every volume the item is on, the record was made for those volumes, and none of
            // the folders it watched is named as the parent of a journal record since then.
            let answered = volumes[i].iter().all(|v| g.answered(v));
            if answered
                && let Some(rec) = c.items.get(&it.id)
            {
                let quiet = rec.volumes == volumes[i]
                    && rec.numbers.len() == it.dirs.len()
                    && !rec.frns.is_empty()
                    && !rec.frns.contains(&0)
                    && !g.touched(&rec.frns);
                // the folders there today must be the very folders the walk counted: a folder
                // replaced by another at the same path has a different FRN, and changes in the
                // new one would be recorded under an FRN the record does not watch
                let same_folders = quiet
                    && rec.tops.len() == it.dirs.len()
                    && rec.tops.iter().zip(&it.dirs).all(|(t, d)| *t != 0 && dir_frn(d) == Some(*t));
                if same_folders {
                    from_cache[i] = Some(rec.numbers.clone());
                    continue;
                }
            }
            // about to be walked: name the folders themselves now, so the next scan can tell in
            // one open each whether they are still the same folders
            let mut w = Frns::new();
            let mut tops = Vec::with_capacity(it.dirs.len());
            for d in &it.dirs {
                let f = dir_frn(d);
                w.add(f);
                tops.push(f.unwrap_or(0));
            }
            if w.ok {
                *frns[i].lock().unwrap_or_else(|e| e.into_inner()) = w;
                tops_frn[i] = tops;
                usn_ok[i] = true;
            }
        }
    }
    // folder totals read from the file table count an item whole when every folder it counts is
    // there; items with an age or keep rule still have to see each file, so those are walked
    let mut from_mft = vec![false; items.len()];
    if let Some(pre) = presized {
        for (i, it) in items.iter().enumerate() {
            if from_cache[i].is_some() || !cacheable[i] {
                continue;
            }
            let numbers: Option<Vec<DirNumbers>> = it
                .dirs
                .iter()
                .map(|d| pre.get(&presize_key(d)).map(|&(bytes, files)| DirNumbers { bytes, files }))
                .collect();
            if let Some(numbers) = numbers {
                from_cache[i] = Some(numbers);
                from_mft[i] = true;
            }
        }
    }
    // items already whole from the cache or the file table count as finished before any folder
    // is walked, so the progress starts from what the scan actually has to do
    if let Some(p) = progress {
        let whole = from_cache.iter().filter(|c| c.is_some()).count();
        p.done_items.fetch_add(whole, Ordering::Relaxed);
    }
    let item_done: Vec<AtomicBool> = items.iter().map(|_| AtomicBool::new(false)).collect();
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
        if from_cache[i].is_some() {
            continue;
        }
        for (t, d) in it.dirs.iter().enumerate() {
            initial.push(Job { item: i, top: t, dir: d.clone(), up: None });
        }
    }

    let partial_flag = AtomicBool::new(false);
    if !initial.is_empty() {
        let wire = Wire { tops: &tops, filters: &filters, usn_ok: &usn_ok, frns: &frns, progress, item_done: &item_done };
        let n = worker_count(initial.len());
        let shared = SharedQueue { queue: Mutex::new(Queue { jobs: initial.into(), active: 0, stop: false }), ready: Condvar::new() };
        std::thread::scope(|scope| {
            for _ in 0..n {
                scope.spawn(|| {
                    below_normal();
                    walk(&shared, &wire, &partial_flag, deadline);
                });
            }
        });
    }

    let mut found = Vec::with_capacity(items.len());
    let mut any_unfinished = false;
    let mut cached_items = 0usize;
    let mut walked_items = 0usize;
    let mut mft_items = 0usize;
    let mut records: HashMap<String, ItemRecord> = HashMap::with_capacity(items.len());
    let old = cache.as_deref();
    for (i, item) in items.into_iter().enumerate() {
        if let Some(numbers) = &from_cache[i] {
            let dirs: Vec<DirStat> =
                item.dirs.iter().zip(numbers).map(|(d, n)| DirStat { dir: d.clone(), bytes: n.bytes, files: n.files }).collect();
            let bytes = numbers.iter().map(|n| n.bytes).sum();
            let files = numbers.iter().map(|n| n.files).sum();
            if from_mft[i] {
                // sized from the file table this time: no cache record is carried over for it,
                // so the next scan does not trust an older record for numbers that just changed
                mft_items += 1;
            } else {
                cached_items += 1;
                if let Some(rec) = old.and_then(|c| c.items.get(&item.id)) {
                    records.insert(item.id.clone(), rec.clone());
                }
            }
            found.push(Found { item, dirs, bytes, files, running: running[i] });
            continue;
        }
        if usn_ok[i] {
            walked_items += 1;
        }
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
        if usn_ok[i] {
            // the record is only written whole: every folder the walk needed was opened and
            // named, and at least the folders' own parents were
            let w = frns[i].lock().unwrap_or_else(|e| e.into_inner());
            let mut list: Vec<u64> = Vec::with_capacity(w.list.len() + item.dirs.len());
            list.extend_from_slice(&w.list);
            // the folders themselves were added as they were opened; nothing missing here
            if w.ok && !list.is_empty() {
                records.insert(
                    item.id.clone(),
                    ItemRecord {
                        volumes: volumes[i].clone(),
                        numbers: dirs.iter().map(|d| DirNumbers { bytes: d.bytes, files: d.files }).collect(),
                        tops: tops_frn[i].clone(),
                        frns: list,
                    },
                );
            }
        }
        found.push(Found { item, dirs, bytes, files, running: running[i] });
    }
    // leftover AppData folders are only listed when big enough to be worth a look (#13)
    found.retain(|f| !f.item.id.starts_with("leftover:") || f.bytes >= crate::leftover::MIN_BYTES);
    let partial = partial_flag.load(Ordering::Acquire) || any_unfinished;
    let had_cache = cache.is_some();
    if let Some(c) = cache
        && !partial
    {
        // a whole scan knows every item it covers, so the cache becomes exactly what it saw
        c.items = records;
        if let Some(g) = gate {
            c.journals = g.checkpoints();
        }
    }
    if had_cache && std::env::var_os("RUSTYSWEEP_TIMING").is_some() {
        eprintln!("cache: items from cache={} walked={} from file table={}", cached_items, walked_items, mft_items);
    }
    Report { found, partial, cached_items, walked_items, discovery_cached: false, mft_items }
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

/// A file the large-file walk found.
pub(crate) struct BigFile {
    pub path: PathBuf,
    pub bytes: u64,
}

/// What the large-file walk found, and whether it stopped before the end.
pub(crate) struct BigReport {
    pub files: Vec<BigFile>,
    pub partial: bool,
    pub folders: u64,
}

/// One folder for the large-file walk: where it is, and how it is opened off its parent's
/// handle on Windows (the same relative open the scan uses).
struct BigJob {
    dir: PathBuf,
    up: Option<Up>,
}

struct BigQueue {
    jobs: VecDeque<BigJob>,
    active: usize,
    stop: bool,
}

struct BigShared<'a> {
    queue: Mutex<BigQueue>,
    ready: Condvar,
    files: Mutex<Vec<BigFile>>,
    folders: AtomicU64,
    partial: AtomicBool,
    /// The same folder count written where a window can read it while the walk runs.
    live: Option<&'a AtomicU64>,
}

/// The largest files of at least `min_bytes` under `dirs`, largest first, at most `limit`.
/// The same work queue and the same bulk listing as the scan: a folder is listed once, sizes
/// come back with the listing, and the subfolders go to the back of the queue, so the walk is
/// breadth-first and a big file at the top of the folder is found before the deep trees.
/// Links are never followed. `budget` caps the whole walk; `partial` says it ran out. With
/// `live`, every folder the walk opens is added to it as it goes, so a page can show how far
/// the walk has come while it runs.
pub(crate) fn big_files(dirs: &[PathBuf], min_bytes: u64, budget: Duration, limit: usize, live: Option<&AtomicU64>) -> BigReport {
    let deadline = Instant::now() + budget;
    let initial: VecDeque<BigJob> = dirs.iter().map(|d| BigJob { dir: d.clone(), up: None }).collect();
    if initial.is_empty() {
        return BigReport { files: Vec::new(), partial: false, folders: 0 };
    }
    let shared = BigShared {
        queue: Mutex::new(BigQueue { jobs: initial, active: 0, stop: false }),
        ready: Condvar::new(),
        files: Mutex::new(Vec::new()),
        folders: AtomicU64::new(0),
        partial: AtomicBool::new(false),
        live,
    };
    let n = worker_count(usize::MAX);
    std::thread::scope(|scope| {
        for _ in 0..n {
            scope.spawn(|| {
                below_normal();
                big_walk(&shared, min_bytes, deadline);
            });
        }
    });
    let mut files = shared.files.into_inner().unwrap_or_else(|e| e.into_inner());
    files.sort_by_key(|f| std::cmp::Reverse(f.bytes));
    files.truncate(limit);
    BigReport { files, partial: shared.partial.load(Ordering::Acquire), folders: shared.folders.load(Ordering::Acquire) }
}

fn big_walk(shared: &BigShared<'_>, min_bytes: u64, deadline: Instant) {
    let mut entries: Vec<Entry> = Vec::with_capacity(512);
    let mut big: Vec<BigFile> = Vec::new();
    loop {
        let job = {
            let mut q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if q.stop {
                    return;
                }
                if let Some(j) = q.jobs.pop_front() {
                    q.active += 1;
                    break j;
                }
                if q.active == 0 {
                    shared.ready.notify_all();
                    return;
                }
                q = shared.ready.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        if Instant::now() >= deadline {
            shared.partial.store(true, Ordering::Release);
            let mut q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.stop = true;
            q.jobs.clear();
            q.active -= 1;
            shared.ready.notify_all();
            return;
        }
        shared.folders.fetch_add(1, Ordering::Relaxed);
        if let Some(live) = shared.live {
            live.fetch_add(1, Ordering::Relaxed);
        }
        entries.clear();
        big.clear();
        let mut kids: Vec<BigJob> = Vec::new();
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt as _;
            let held = open_job(&job.dir, job.up.as_ref());
            if let Some(h) = &held {
                list_handle(h.0, &mut entries);
            }
            for e in &entries {
                let path = job.dir.join(std::ffi::OsString::from_wide(&e.name));
                if e.is_dir {
                    kids.push(BigJob { dir: path, up: held.as_ref().map(|h| Up { parent: Arc::clone(h), name: e.name.clone() }) });
                } else if e.len >= min_bytes {
                    big.push(BigFile { path, bytes: e.len });
                }
            }
            // `held` drops here; the child jobs keep the handle alive through their `Arc`
        }
        #[cfg(not(windows))]
        {
            list_dir(&job.dir, &mut entries);
            for e in &entries {
                if e.is_dir {
                    kids.push(BigJob { dir: e.path.clone(), up: None });
                } else if e.len >= min_bytes {
                    big.push(BigFile { path: e.path.clone(), bytes: e.len });
                }
            }
        }
        if !big.is_empty() {
            shared.files.lock().unwrap_or_else(|e| e.into_inner()).extend(big.drain(..));
        }
        let mut q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.active -= 1;
        for kid in kids {
            q.jobs.push_back(kid);
        }
        shared.ready.notify_all();
    }
}

/// The extension of a listing entry's name, which the Windows listing gives as UTF-16: the
/// same rule as [`crate::usage::extension_of`].
#[cfg(windows)]
fn extension_of_wide(name: &[u16]) -> String {
    match name.iter().rposition(|&c| c == b'.' as u16) {
        Some(i) if i > 0 && i + 1 < name.len() => String::from_utf16_lossy(&name[i + 1..]).to_lowercase(),
        _ => crate::usage::NO_EXTENSION.to_string(),
    }
}

/// One folder waiting to be walked for the usage tree, and which node it fills.
struct UsageJob {
    node: usize,
    dir: PathBuf,
    up: Option<Up>,
}

struct UsageQueue {
    jobs: VecDeque<UsageJob>,
    active: usize,
    stop: bool,
}

/// A file for the drive's largest list: where it is, its bytes, and the FRN of the folder it
/// sits in (so a changed folder's old entries can be dropped when a saved tree is reused).
type BigEntry = (String, u64, u64);

struct UsageShared {
    queue: Mutex<UsageQueue>,
    ready: Condvar,
    stopped: AtomicBool,
    /// The largest files seen so far, merged at most once per worker.
    biggest: Mutex<Vec<BigEntry>>,
    /// The smallest size that can still make the largest list; 0 until it holds
    /// [`crate::usage::BIGGEST_MAX`] files.
    floor: AtomicU64,
}

/// Keeps the largest list sorted, trimmed to `BIGGEST_MAX`, and updates the floor.
fn trim_biggest(list: &mut Vec<BigEntry>) {
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list.truncate(crate::usage::BIGGEST_MAX);
}

fn biggest_floor(list: &[BigEntry]) -> u64 {
    if list.len() >= crate::usage::BIGGEST_MAX {
        list.last().map(|e| e.1).unwrap_or(0)
    } else {
        0
    }
}

/// Walks `root` and returns every folder's size for `usage::Usage`, largest subfolders first.
/// Same work queue, bulk listing and parent-handle opens as the scan; links are never followed
/// (the listing leaves them out). The queue is worked depth-first so the folders a person opens
/// first are finished first. With `reuse`, a folder whose FRN the change journal did not name
/// since the saved tree was written is filled from that tree whole, without listing it.
/// `budget` and `cancel` stop it early and the tree read so far is returned, marked not complete.
pub(crate) fn folder_usage(root: &Path, budget: Duration, progress: &Progress, cancel: &AtomicBool, reuse: Option<&Reuse>) -> Usage {
    let deadline = Instant::now() + budget;
    {
        let mut nodes = progress.nodes.lock().unwrap_or_else(|e| e.into_inner());
        nodes.clear();
        nodes.push(UsageNode { parent: usize::MAX, frn: 0, name: root.to_string_lossy().to_string(), bytes: 0, own: 0, files: 0, own_types: Vec::new() });
    }
    // the saved largest files stay unless their folder is read again this time (it offers its
    // files once more, so keeping the old entry would double it)
    let mut seeded: Vec<BigEntry> = match reuse {
        Some(r) => r.cache.biggest_with_folders().into_iter().filter(|(_, _, frn)| !r.dirty.contains(frn)).collect(),
        None => Vec::new(),
    };
    trim_biggest(&mut seeded);
    let floor = biggest_floor(&seeded);
    let shared = UsageShared {
        queue: Mutex::new(UsageQueue { jobs: VecDeque::from([UsageJob { node: 0, dir: root.to_path_buf(), up: None }]), active: 0, stop: false }),
        ready: Condvar::new(),
        stopped: AtomicBool::new(false),
        biggest: Mutex::new(seeded),
        floor: AtomicU64::new(floor),
    };
    let n = worker_count(usize::MAX);
    std::thread::scope(|scope| {
        for _ in 0..n {
            scope.spawn(|| {
                below_normal();
                usage_walk(&shared, progress, cancel, deadline, reuse);
            });
        }
    });
    let stopped = shared.stopped.load(Ordering::Acquire);
    let nodes = std::mem::take(&mut *progress.nodes.lock().unwrap_or_else(|e| e.into_inner()));
    let mut usage = Usage::settle(nodes, !stopped);
    let biggest = std::mem::take(&mut *shared.biggest.lock().unwrap_or_else(|e| e.into_inner()));
    usage.attach_biggest(biggest);
    usage
}

/// One worker: walk folders until the queue is empty, then merge its own largest-file list
/// into the shared one once.
fn usage_walk(shared: &UsageShared, progress: &Progress, cancel: &AtomicBool, deadline: Instant, reuse: Option<&Reuse>) {
    let mut big: Vec<BigEntry> = Vec::new();
    usage_walk_jobs(shared, progress, cancel, deadline, reuse, &mut big);
    if !big.is_empty() {
        let mut all = shared.biggest.lock().unwrap_or_else(|e| e.into_inner());
        all.append(&mut big);
        trim_biggest(&mut all);
        shared.floor.store(biggest_floor(&all), Ordering::Relaxed);
    }
}

fn usage_walk_jobs(shared: &UsageShared, progress: &Progress, cancel: &AtomicBool, deadline: Instant, reuse: Option<&Reuse>, big: &mut Vec<BigEntry>) {
    #[cfg(windows)]
    use std::os::windows::ffi::OsStringExt as _;
    let mut entries: Vec<Entry> = Vec::with_capacity(512);
    let mut kids: Vec<UsageJob> = Vec::new();
    loop {
        let job = {
            let mut q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if q.stop {
                    return;
                }
                // depth-first: the last folder found is worked next
                if let Some(j) = q.jobs.pop_back() {
                    q.active += 1;
                    break j;
                }
                if q.active == 0 {
                    shared.ready.notify_all();
                    return;
                }
                q = shared.ready.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
            shared.stopped.store(true, Ordering::Release);
            let mut q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.stop = true;
            q.jobs.clear();
            q.active -= 1;
            shared.ready.notify_all();
            return;
        }
        progress.folders.fetch_add(1, Ordering::Relaxed);
        entries.clear();
        kids.clear();
        #[cfg(windows)]
        let held = open_job(&job.dir, job.up.as_ref());
        #[cfg(windows)]
        let frn = held.as_ref().and_then(|h| handle_frn(h.0)).unwrap_or(0);
        #[cfg(not(windows))]
        let frn = 0u64;
        #[cfg(windows)]
        let reused = 'reuse: {
            let Some(r) = reuse else { break 'reuse false };
            if frn == 0 || r.dirty.contains(&frn) {
                break 'reuse false;
            }
            let Some(&ci) = r.by_frn.get(&frn) else { break 'reuse false };
            let src = r.cache.node(ci);
            let mut nodes = progress.nodes.lock().unwrap_or_else(|e| e.into_inner());
            {
                let n = &mut nodes[job.node];
                n.frn = frn;
                // bytes start at own on every node: the settle pass adds children up once, so a
                // copied subtree lands on exactly the totals it was saved with
                n.bytes = src.own;
                n.own = src.own;
                n.files = src.files;
                n.own_types = src.own_types.clone();
            }
            // the stored subtree under it, unchanged
            let mut stack: Vec<(usize, usize)> = r.cache.children(ci).iter().rev().map(|&c| (c, job.node)).collect();
            while let Some((c, parent)) = stack.pop() {
                let cn = r.cache.node(c);
                let idx = nodes.len();
                nodes.push(UsageNode { parent, frn: cn.frn, name: cn.name.clone(), bytes: cn.own, own: cn.own, files: cn.files, own_types: cn.own_types.clone() });
                for &k in r.cache.children(c).iter().rev() {
                    stack.push((k, idx));
                }
            }
            drop(nodes);
            progress.files.fetch_add(src.files, Ordering::Relaxed);
            progress.bytes.fetch_add(src.bytes, Ordering::Relaxed);
            true
        };
        #[cfg(not(windows))]
        let reused = {
            let _ = reuse;
            false
        };
        if !reused {
            #[cfg(windows)]
            if let Some(h) = &held {
                list_handle(h.0, &mut entries);
            }
            #[cfg(windows)]
            let mut own = 0u64;
            #[cfg(windows)]
            let mut own_files = 0u64;
            #[cfg(windows)]
            let mut types: Vec<(String, u64)> = Vec::new();
            #[cfg(windows)]
            {
                let floor = shared.floor.load(Ordering::Relaxed);
                let mut nodes = progress.nodes.lock().unwrap_or_else(|e| e.into_inner());
                for e in &entries {
                    if e.is_dir {
                        let name = String::from_utf16_lossy(&e.name);
                        let idx = nodes.len();
                        nodes.push(UsageNode { parent: job.node, frn: 0, name, bytes: 0, own: 0, files: 0, own_types: Vec::new() });
                        kids.push(UsageJob {
                            node: idx,
                            dir: job.dir.join(std::ffi::OsString::from_wide(&e.name)),
                            up: held.as_ref().map(|h| Up { parent: Arc::clone(h), name: e.name.clone() }),
                        });
                    } else {
                        own = own.saturating_add(e.len);
                        own_files += 1;
                        usage::add_type(&mut types, extension_of_wide(&e.name), e.len);
                        if e.len > floor {
                            let path = job.dir.join(std::ffi::OsString::from_wide(&e.name)).to_string_lossy().into_owned();
                            big.push((path, e.len, frn));
                        }
                    }
                }
                let n = &mut nodes[job.node];
                n.frn = frn;
                n.bytes = n.bytes.saturating_add(own);
                n.own = n.own.saturating_add(own);
                n.files += own_files;
                n.own_types = types;
            }
            #[cfg(not(windows))]
            {
                list_dir(&job.dir, &mut entries);
                let floor = shared.floor.load(Ordering::Relaxed);
                let mut own = 0u64;
                let mut own_files = 0u64;
                let mut types: Vec<(String, u64)> = Vec::new();
                let mut nodes = progress.nodes.lock().unwrap_or_else(|e| e.into_inner());
                for e in &entries {
                    if e.is_dir {
                        let name = e.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| e.path.display().to_string());
                        let idx = nodes.len();
                        nodes.push(UsageNode { parent: job.node, frn: 0, name, bytes: 0, own: 0, files: 0, own_types: Vec::new() });
                        kids.push(UsageJob { node: idx, dir: e.path.clone(), up: None });
                    } else {
                        own = own.saturating_add(e.len);
                        own_files += 1;
                        let name = e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        usage::add_type(&mut types, usage::extension_of(&name), e.len);
                        if e.len > floor {
                            big.push((e.path.to_string_lossy().into_owned(), e.len, 0));
                        }
                    }
                }
                let n = &mut nodes[job.node];
                n.bytes = n.bytes.saturating_add(own);
                n.own = n.own.saturating_add(own);
                n.files += own_files;
                n.own_types = types;
                progress.files.fetch_add(own_files, Ordering::Relaxed);
                progress.bytes.fetch_add(own, Ordering::Relaxed);
            }
            #[cfg(windows)]
            {
                progress.files.fetch_add(own_files, Ordering::Relaxed);
                progress.bytes.fetch_add(own, Ordering::Relaxed);
                // `held` drops here; the child jobs keep the handle alive through their `Arc`
            }
            // a worker's own list stays small: past two full lists it trims itself and the
            // smallest size that can still make it is raised for every worker
            if big.len() >= 2 * usage::BIGGEST_MAX {
                trim_biggest(big);
                shared.floor.fetch_max(big.last().map(|e| e.1).unwrap_or(0), Ordering::Relaxed);
            }
        }
        let mut q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.active -= 1;
        for kid in kids.drain(..) {
            q.jobs.push_back(kid);
        }
        shared.ready.notify_all();
    }
}

/// What one item's walk has collected for the cache: the file reference numbers of the folders
/// it opened, and whether every folder it had to name could be. An open that fails leaves a
/// hole in the watch set, and an item with a hole is never served from the cache.
struct Frns {
    list: Vec<u64>,
    ok: bool,
}

impl Frns {
    fn new() -> Frns {
        Frns { list: Vec::new(), ok: true }
    }

    fn add(&mut self, frn: Option<u64>) {
        match frn {
            Some(f) if f != 0 => self.list.push(f),
            _ => self.ok = false,
        }
    }
}

/// The file reference number of an open folder: the low 64 bits of its 128-bit file id, which on
/// NTFS is the FRN the change journal records name as a parent. `None` when the query fails.
#[cfg(windows)]
fn handle_frn(h: windows_sys::Win32::Foundation::HANDLE) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::{FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO};
    let mut info: FILE_ID_INFO = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        GetFileInformationByHandleEx(h, FileIdInfo, &mut info as *mut _ as *mut _, std::mem::size_of::<FILE_ID_INFO>() as u32)
    };
    if ok == 0 {
        return None;
    }
    let mut low = [0u8; 8];
    low.copy_from_slice(&info.FileId.Identifier[..8]);
    let frn = u64::from_le_bytes(low);
    (frn != 0).then_some(frn)
}

/// The FRN of a folder by its path: opened for the one query and closed straight away.
#[cfg(windows)]
pub(crate) fn dir_frn(dir: &Path) -> Option<u64> {
    let h = open_path(dir)?;
    let out = handle_frn(h);
    unsafe { windows_sys::Win32::Foundation::CloseHandle(h) };
    out
}

/// Everywhere else there is no FRN to ask for, and no journal to ask either.
#[cfg(not(windows))]
pub(crate) fn dir_frn(_dir: &Path) -> Option<u64> {
    None
}

/// One folder's entries as a walker reads them: the entry's name and whether it is a folder.
#[cfg(windows)]
pub(crate) type Kids = Vec<(String, bool)>;

/// Lists a folder by path the way discovery reads the tree: every entry as its name and whether
/// it is a folder, links and dot entries left out. With `with_frn` the folder's own file
/// reference number is asked for in the same open. `None` when the folder cannot be opened.
/// Windows only; discovery elsewhere keeps to `std::fs::read_dir`.
#[cfg(windows)]
pub(crate) fn list_kids(dir: &Path, with_frn: bool) -> Option<(Option<u64>, Kids)> {
    let h = DirHandle(open_path(dir)?);
    let id = if with_frn { handle_frn(h.0) } else { None };
    let mut entries = Vec::new();
    list_handle(h.0, &mut entries);
    Some((id, entries.into_iter().map(|e| (String::from_utf16_lossy(&e.name), e.is_dir)).collect()))
}

/// A folder discovery's walk keeps open: its handle, so a subfolder is opened by name from the
/// parent as the scan does instead of resolving a full path from the drive root again; its file
/// reference number when asked for; and its entries as (name, is a folder), links and dot
/// entries left out. Windows only.
#[cfg(windows)]
pub(crate) struct OpenDir {
    h: DirHandle,
    pub(crate) frn: Option<u64>,
    pub(crate) kids: Vec<(String, bool)>,
}

#[cfg(windows)]
impl OpenDir {
    /// Opens the first folder of a walk by its path.
    pub(crate) fn open(dir: &Path, want_frn: bool) -> Option<OpenDir> {
        let h = DirHandle(open_path(dir)?);
        OpenDir::from_handle(h, want_frn)
    }

    /// Opens and lists the subfolder `name` (UTF-16) of this folder.
    pub(crate) fn open_child(&self, name: &[u16], want_frn: bool) -> Option<OpenDir> {
        let h = DirHandle(open_child(self.h.0, name)?);
        OpenDir::from_handle(h, want_frn)
    }

    fn from_handle(h: DirHandle, want_frn: bool) -> Option<OpenDir> {
        let frn = if want_frn { handle_frn(h.0) } else { None };
        let mut entries = Vec::new();
        list_handle(h.0, &mut entries);
        let kids = entries.into_iter().map(|e| (String::from_utf16_lossy(&e.name), e.is_dir)).collect();
        Some(OpenDir { h, frn, kids })
    }
}

/// What the workers share besides the queue.
struct Wire<'a> {
    tops: &'a [Vec<Top>],
    filters: &'a [Filter],
    /// Items whose folders are being collected for the cache.
    usn_ok: &'a [bool],
    frns: &'a [Mutex<Frns>],
    /// Where finished items are counted, when the caller asked for progress.
    progress: Option<&'a ScanProgress>,
    /// Set once an item is counted, so two workers finishing the last folder of one item do not
    /// count it twice.
    item_done: &'a [AtomicBool],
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

/// One folder a worker takes: listed and added up, its subfolders pushed back on the queue, and
/// its FRN put in its item's watch set when that item is being collected for the cache.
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
        entries.clear();
        // an unreadable or vanished folder counts as empty, not as a failed scan
        let (mut bytes, mut files) = (0u64, 0u64);
        let mut kids: Vec<Job> = Vec::new();
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt as _;
            let held = open_job(&job.dir, job.up.as_ref());
            match &held {
                Some(h) => {
                    if wire.usn_ok[job.item] {
                        let frn = handle_frn(h.0);
                        wire.frns[job.item].lock().unwrap_or_else(|e| e.into_inner()).add(frn);
                    }
                    list_handle(h.0, &mut entries);
                }
                // a folder that cannot be opened has no name in the watch set, and a folder not
                // watched could change without the journal saying so: the item is not cached
                None => {
                    if wire.usn_ok[job.item] {
                        wire.frns[job.item].lock().unwrap_or_else(|e| e.into_inner()).ok = false;
                    }
                }
            }
            for e in &entries {
                if e.is_dir {
                    let name = String::from_utf16_lossy(&e.name);
                    if !filter.keep.is_empty() && filter.kept_dir(&name) {
                        continue;
                    }
                    if let Some(h) = &held {
                        kids.push(Job {
                            item: job.item,
                            top: job.top,
                            dir: job.dir.join(std::ffi::OsString::from_wide(&e.name)),
                            up: Some(Up { parent: Arc::clone(h), name: e.name.clone() }),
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
            for e in &entries {
                if e.is_dir {
                    let name = e.path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default().to_string();
                    if filter.kept_dir(&name) {
                        continue;
                    }
                    kids.push(Job { item: job.item, top: job.top, dir: e.path.clone(), up: None });
                } else if !filter.too_new(e.modified, e.created) {
                    bytes += e.len;
                    files += 1;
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
        // the item is fully sized once every top folder of it has no work left; the swap makes
        // sure two workers finishing the last folders of one item count it a single time
        if top.pending.fetch_sub(1, Ordering::AcqRel) == 1
            && let Some(p) = wire.progress
            && wire.tops[job.item].iter().all(|t| t.pending.load(Ordering::Acquire) == 0)
            && !wire.item_done[job.item].swap(true, Ordering::AcqRel)
        {
            p.done_items.fetch_add(1, Ordering::Relaxed);
        }
        shared.ready.notify_all();
    }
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
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    let wide = verbatim(dir);
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            // FILE_READ_ATTRIBUTES is what the FRN query (FileIdInfo) on the handle needs; a
            // directory access that includes listing grants it too
            FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES,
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
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, SYNCHRONIZE,
    };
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
            FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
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
    let full = if !absolute || s.starts_with(r"\\?\") {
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
        let modified = secs(md.modified());
        let created = secs(md.created());
        out.push(Entry { path: e.path(), is_dir: md.is_dir(), len: if md.is_dir() { 0 } else { md.len() }, modified, created });
    }
}

/// Why an item's program looks like it is running right now: a lock file it holds open, or one
/// of a few files in its cache. `clean()` asks again right before deleting, because a program
/// may have been opened after the scan.
pub fn running_reason(item: &Item, probe: &dyn OpenProbe) -> Option<&'static str> {
    // a rule (Temp, a package cache), a Recycle Bin or a leftover AppData folder is not one
    // program: a file open in it does not mean the rest is in use (#13)
    if item.id.starts_with("rule:") || item.id.starts_with("recycle:") || item.id.starts_with("leftover:") {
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
