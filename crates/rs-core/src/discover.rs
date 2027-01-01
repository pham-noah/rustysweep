//! Finding the cache folders by the way programs lay them out, not by a list of names.
//!
//! Chromium browsers and Electron apps both keep a `Local State` file beside the profile folders
//! that hold a `Preferences` file; Firefox keeps a `Profiles` folder whose children hold `cache2`;
//! WebView2 keeps an `EBWebView` folder. Shader caches, Temp and package caches come from the rule
//! table instead (see `rules.rs`).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cache::{DiscoveryRecord, SizeCache};
use crate::leftover;
use crate::rules::{self, Rule};
use crate::scan;
use crate::usn::{self, Gate};
use crate::{Group, Roots, platform, safety};

/// The cache folders inside a Chromium profile (a browser profile, an Electron app's user data or
/// the `Default` profile of a WebView2 folder).
pub const CHROMIUM_CACHE_DIRS: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnCache",
    "DawnGraphiteCache",
    "GrShaderCache",
    "ShaderCache",
    "GPUPersistentCache",
];

/// The cache folders inside a Firefox profile.
pub const FIREFOX_CACHE_DIRS: &[&str] = &["cache2", "startupCache"];

/// One thing the list shows: a program's caches, or one rule, or one Recycle Bin. Stored in the
/// cache as JSON when a sweep leaves discovery's result for the next one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// Stable id: `chromium:<path>`, `firefox:<profile>`, `webview2:<path>`, `rule:<id>`, `recycle:<drive>`.
    pub id: String,
    pub title: String,
    pub group: Group,
    /// The cache folders whose contents a clean deletes. The folders themselves stay.
    pub dirs: Vec<PathBuf>,
    pub checked: bool,
    /// Lock files whose being held open means the program is running.
    pub markers: Vec<PathBuf>,
    /// From the rule: files changed more recently than this many days are left alone.
    pub min_age_days: Option<u32>,
    /// From the rule: folder names inside the target that are never counted or cleaned.
    pub keep: Vec<String>,
}

/// Everything found under `roots`, in no particular order.
pub fn discover(roots: &Roots, table: &[Rule]) -> Vec<Item> {
    let (local, roaming) = walk_roots(roots, &mut Watch::off());
    derive_items(roots, table, &local, &roaming, &mut Watch::off())
}

/// What a cached discovery gave: the items, and whether the walk over the two trees was skipped.
pub struct Discovered {
    pub items: Vec<Item>,
    /// True when the skeleton came from the last sweep: no folder of the two trees was listed
    /// this time. The items are still derived from that skeleton on this sweep.
    pub from_cache: bool,
}

/// Finds the caches the way `discover` does. The walk over `LocalAppData` and `AppData` is the
/// slow half; its skeleton (which folders hold a browser, a Firefox `Profiles` folder or a
/// WebView2 folder) is kept from the last sweep and reused while no record read this sweep put a
/// folder into, or took one out of, a folder the walk listed. What is made of the skeleton, each
/// profile's cache folders and each rule's targets, costs a stat or a listing and is derived
/// again every sweep, so a browser writing into its own profile folder never costs a walk.
///
/// Two facts the walk settled are read again rather than watched: the `Local State` file in a
/// Chromium data folder, and folders the walk could not open (each is tried once per sweep, and
/// if it opens the walk runs, since something unreadable may hold a browser). A Chrome user data
/// folder that is created gets its `Default` folder in the same moment, which is a folder added
/// to a watched folder, so a new browser shows up on the next sweep.
pub fn discover_cached(roots: &Roots, table: &[Rule], gate: &Gate, cache: &mut SizeCache) -> Discovered {
    let timing = std::env::var_os("RUSTYSWEEP_TIMING").is_some();
    let t = std::time::Instant::now();
    let (roots_key, rules_key) = discovery_key(roots, table);
    let reused = cache
        .discovery
        .as_ref()
        .filter(|rec| {
            rec.roots_key == roots_key
                && rec.rules_key == rules_key
                && !rec.frns.is_empty()
                && rec.frns.iter().all(|f| *f != 0)
                && !rec.volumes.is_empty()
                && rec.volumes.iter().all(|v| gate.answered(v))
                && !gate.touched_dirs(&rec.frns)
                && !rec.unreadable.iter().any(|u| readable(Path::new(u)))
        })
        .and_then(|rec| serde_json::from_slice::<(Found, Found)>(&rec.found_json).ok());
    let (local, roaming, from_cache) = match reused {
        Some((l, r)) => (l, r, true),
        None => {
            let mut watch = Watch::on();
            let (l, r) = walk_roots(roots, &mut watch);
            // A Chromium user data folder is read again on every sweep (one folder and its
            // profile folders, each cheap), so a browser writing into it does not invalidate
            // the walk: the folders that held a candidate are what stays watched.
            for data in l.chromiums.iter().chain(r.chromiums.iter()) {
                watch.forget(data);
            }
            let frns = watch.frns();
            let volumes: Vec<String> = watch.volumes.iter().cloned().collect();
            let unreadable: Vec<String> = watch.skipped.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            let record = if watch.ok
                && !volumes.is_empty()
                && !frns.is_empty()
                && let Ok(json) = serde_json::to_vec(&(&l, &r))
            {
                Some(DiscoveryRecord { roots_key, rules_key, volumes, frns, unreadable, found_json: json })
            } else {
                None
            };
            cache.discovery = record;
            (l, r, false)
        }
    };
    let items = derive_items(roots, table, &local, &roaming, &mut Watch::off());
    if timing {
        eprintln!(
            "discover: {} ms, {} items, tree {}",
            t.elapsed().as_millis(),
            items.len(),
            if from_cache { "from cache" } else { "walked" }
        );
    }
    Discovered { items, from_cache }
}

/// Whether a folder the last walk could not open can be listed now.
#[cfg(windows)]
fn readable(dir: &Path) -> bool {
    scan::OpenDir::open(dir, false).is_some()
}

#[cfg(not(windows))]
fn readable(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok()
}

/// What a discovery result was found for: the roots it walked and the rules it read. A different
/// key means remembered items were found for something else and cannot be reused.
fn discovery_key(roots: &Roots, table: &[Rule]) -> (String, u64) {
    use std::hash::{Hash, Hasher};
    let mut roots_key = String::new();
    for p in [&roots.local_app_data, &roots.app_data, &roots.user_profile, &roots.system_drive] {
        roots_key.push_str(&p.to_string_lossy());
        roots_key.push('\n');
    }
    roots_key.push_str(&roots.one_drive.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default());
    for d in &roots.drives {
        roots_key.push('\n');
        roots_key.push_str(&d.to_string_lossy());
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    table.len().hash(&mut h);
    for r in table {
        r.id.hash(&mut h);
        r.group.hash(&mut h);
        r.title.hash(&mut h);
        r.path.hash(&mut h);
        r.checked.hash(&mut h);
        r.min_age_days.hash(&mut h);
        r.keep.hash(&mut h);
    }
    (roots_key, h.finish())
}

/// Walks both roots at once: one walk of each finds browsers, Firefox profiles and WebView2
/// folders together, they all live in the same two folders.
fn walk_roots(roots: &Roots, watch: &mut Watch) -> (Found, Found) {
    let timing = std::env::var_os("RUSTYSWEEP_TIMING").is_some();
    let t = std::time::Instant::now();
    let track = watch.track;
    let (local, roaming, lw, rw) = std::thread::scope(|s| {
        let l = s.spawn(|| {
            let mut w = Watch::new(track);
            let f = walk_all(&roots.local_app_data, &mut w);
            (f, w)
        });
        let r = s.spawn(|| {
            let mut w = Watch::new(track);
            let f = walk_all(&roots.app_data, &mut w);
            (f, w)
        });
        let (lf, lw) = l.join().unwrap_or_else(|_| (Found::default(), Watch::new(track)));
        let (rf, rw) = r.join().unwrap_or_else(|_| (Found::default(), Watch::new(track)));
        (lf, rf, lw, rw)
    });
    watch.merge(lw);
    watch.merge(rw);
    if timing {
        eprintln!("discover walk: {} ms ({} browsers, {} firefox, {} webview2)", t.elapsed().as_millis(), local.chromiums.len() + roaming.chromiums.len(), local.firefox_profiles.len(), local.webviews.len());
    }
    (local, roaming)
}

/// The items a walk's skeleton stands for: each browser's and app's cache folders, each Firefox
/// profile's, each WebView2 folder's, each rule's targets and the Recycle Bins. Every fact here
/// is one stat or one folder listing, not a tree, so it is read again on every sweep.
fn derive_items(roots: &Roots, table: &[Rule], local: &Found, roaming: &Found, watch: &mut Watch) -> Vec<Item> {
    let mut items = Vec::new();
    chromium_items(&roots.local_app_data, local, &mut items, watch);
    chromium_items(&roots.app_data, roaming, &mut items, watch);
    firefox_items(local, roaming, &mut items, watch);
    webview_items(&roots.local_app_data, local, &mut items, watch);
    launcher_items(roots, &mut items, watch);
    rule_items(roots, table, &mut items, watch);
    recycle_items(roots, &mut items, watch);
    leftover_items(roots, &mut items, watch);
    items
}

/// One entry of a listing as discovery needs it.
struct Kid {
    name: String,
    is_dir: bool,
}

/// The folders the walk read while a skeleton is being collected: each folder's FRN by path,
/// the volumes they sit on, and whether every one of them could be named. A folder that could
/// not be named leaves the skeleton uncacheable for the next sweep.
struct Watch {
    /// False when nothing is being noted (a plain discovery, or the derive step): no folder is
    /// opened for a name.
    track: bool,
    /// Folder path -> its FRN, for the folders noted so far. A path is noted once.
    names: HashMap<PathBuf, u64>,
    volumes: BTreeSet<String>,
    ok: bool,
    /// Folders the walk listed but could not open. Kept by path: each one is tried again on the
    /// next sweep, and the walk runs again if it opens.
    skipped: Vec<PathBuf>,
}

impl Watch {
    fn new(track: bool) -> Watch {
        Watch { track, names: HashMap::new(), volumes: BTreeSet::new(), ok: true, skipped: Vec::new() }
    }

    fn on() -> Watch {
        Watch::new(true)
    }

    fn off() -> Watch {
        let mut w = Watch::new(false);
        w.ok = false;
        w
    }

    fn merge(&mut self, other: Watch) {
        if !self.track || !other.track {
            return;
        }
        self.names.extend(other.names);
        self.volumes.extend(other.volumes);
        self.ok &= other.ok;
        self.skipped.extend(other.skipped);
    }

    /// The unique FRNs noted, sorted, for the cache record.
    fn frns(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.names.values().copied().collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Notes `dir`'s FRN, or with `None` that it could not be named.
    fn put(&mut self, dir: &Path, frn: Option<u64>) {
        if !self.track || self.names.contains_key(dir) {
            return;
        }
        match frn {
            Some(f) if f != 0 => {
                self.names.insert(dir.to_path_buf(), f);
                let v = usn::volume_of(dir);
                if v.is_empty() {
                    self.ok = false;
                } else {
                    self.volumes.insert(v);
                }
            }
            _ => self.ok = false,
        }
    }

    /// Drops `dir` from what is watched: it is read again on every sweep, so a change in its
    /// entries does not need to cost a walk.
    fn forget(&mut self, dir: &Path) {
        self.names.remove(dir);
    }

    /// Notes the FRN of `dir`, a folder about to be listed or asked about.
    fn note(&mut self, dir: &Path) {
        if !self.track || self.names.contains_key(dir) {
            return;
        }
        let frn = scan::dir_frn(dir);
        self.put(dir, frn);
    }

    /// Notes the folder whose listing answers a question about `path`: its deepest existing
    /// parent. Asking about `profile\Service Worker\ScriptCache` with Service Worker there is a
    /// question about Service Worker's entries; with it gone, about the profile's.
    fn ask(&mut self, path: &Path) {
        if !self.track {
            return;
        }
        for anc in path.ancestors().skip(1) {
            if anc.as_os_str().is_empty() {
                break;
            }
            if anc.is_dir() {
                self.note(anc);
                return;
            }
        }
        self.ok = false;
    }

    fn is_dir(&mut self, path: &Path) -> bool {
        self.ask(path);
        path.is_dir()
    }

    fn is_file(&mut self, path: &Path) -> bool {
        self.ask(path);
        path.is_file()
    }
}

/// Told each path a wildcard rule asks about, noted as the folder question it is.
impl rules::Asked for Watch {
    fn ask(&mut self, path: &Path) {
        Watch::ask(self, path);
    }
}

/// Lists `dir`: names and whether each entry is a folder, links and dot entries left out. When a
/// cache is being collected the folder's own FRN is noted in the same open. `None` when `dir`
/// cannot be opened.
fn list(dir: &Path, watch: &mut Watch) -> Option<Vec<Kid>> {
    #[cfg(windows)]
    {
        let (frn, entries) = scan::list_kids(dir, watch.track)?;
        if watch.track {
            watch.put(dir, frn);
        }
        Some(entries.into_iter().map(|(name, is_dir)| Kid { name, is_dir }).collect())
    }
    #[cfg(not(windows))]
    {
        let _ = watch;
        let rd = std::fs::read_dir(dir).ok()?;
        let mut out = Vec::new();
        for e in rd.flatten() {
            if platform::entry_is_reparse(&e) {
                continue;
            }
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            out.push(Kid { name: e.file_name().to_string_lossy().into_owned(), is_dir });
        }
        Some(out)
    }
}

/// Folders a discovery walk never goes into: big trees that hold no browser, Firefox profile or
/// WebView2 folder, and only cost time.
const NO_DESCEND: &[&str] = &["Temp", "uv", "pip", "go-build", "npm-cache", "pnpm", "Yarn", "NuGet", "Packages", "node_modules", "Cache", "Code Cache", "GPUCache"];

/// What one walk of `LocalAppData` or `AppData` found: the three kinds of folder the window looks
/// for, by depth — a Chromium user data folder up to the third level (`Local State` beside the
/// profiles), a Firefox `Profiles` folder up to the fourth, a WebView2 `EBWebView` folder up to the
/// fifth.
#[derive(Default, Serialize, Deserialize)]
struct Found {
    chromiums: Vec<PathBuf>,
    firefox_profiles: Vec<PathBuf>,
    webviews: Vec<PathBuf>,
}

const WALK_DEPTH: usize = 5;

/// Walks `root` once, up to [`WALK_DEPTH`] levels, collecting all three kinds. It never goes into a
/// matched folder, a reparse point, or [`NO_DESCEND`].
#[cfg(windows)]
fn walk_all(root: &Path, watch: &mut Watch) -> Found {
    let mut out = Found::default();
    if root.as_os_str().is_empty() {
        return out;
    }
    // a question about the root itself is answered by the folder that holds it
    watch.ask(root);
    let Some(top) = scan::OpenDir::open(root, watch.track) else {
        // missing is fine: its parent's listing said so; there but unreadable is not
        if watch.track && root.is_dir() {
            watch.ok = false;
        }
        return out;
    };
    let mut listed = 0usize;
    let mut seen = 0usize;
    let mut level = vec![(root.to_path_buf(), 0usize, top)];
    while !level.is_empty() {
        let mut next = Vec::new();
        for (d, depth, od) in level {
            watch.put(&d, od.frn);
            listed += 1;
            for (name, is_dir) in &od.kids {
                seen += 1;
                if !*is_dir {
                    continue;
                }
                let depth = depth + 1;
                // Our own folder under LocalAppData or AppData holds the cache file and the log,
                // never a browser. Walking it would make every sweep's own cache write show up
                // as a change under a folder discovery watches, so discovery would never trust
                // its own result.
                if depth == 1 && name.eq_ignore_ascii_case(crate::ID) {
                    continue;
                }
                let eb = name.eq_ignore_ascii_case("EBWebView");
                // Folders that never hold a browser are not read at all: Temp and the package
                // caches change all the time, and reading them would put each under watch for
                // nothing.
                let skip = NO_DESCEND.iter().any(|x| x.eq_ignore_ascii_case(name));
                if skip && !eb {
                    continue;
                }
                let wide: Vec<u16> = name.encode_utf16().collect();
                let Some(child) = od.open_child(&wide, watch.track) else {
                    // a folder that will not open is remembered by path and tried again next
                    // sweep; when it opens the walk runs
                    if watch.track {
                        watch.skipped.push(d.join(name));
                    }
                    continue;
                };
                let p = d.join(name);
                let has_state = child.kids.iter().any(|(k, f)| !*f && k.eq_ignore_ascii_case("Local State"));
                // A WebView2 user data folder holds `Local State` too: it is listed as WebView2, not again as an app
                let mut matched = false;
                if depth <= 3 && !eb && has_state {
                    out.chromiums.push(p.clone());
                    matched = true;
                }
                if depth <= 4 && name == "Profiles" {
                    out.firefox_profiles.push(p.clone());
                    matched = true;
                }
                if eb {
                    out.webviews.push(p.clone());
                    matched = true;
                }
                if !matched && depth < WALK_DEPTH {
                    next.push((p, depth, child));
                }
            }
        }
        level = next;
    }
    if std::env::var_os("RUSTYSWEEP_TIMING").is_some() {
        eprintln!("discover walk {}: {listed} folders listed, {seen} entries", root.display());
    }
    out
}

#[cfg(not(windows))]
fn walk_all(root: &Path, watch: &mut Watch) -> Found {
    let mut out = Found::default();
    if root.as_os_str().is_empty() || !watch.is_dir(root) {
        return out;
    }
    let mut listed = 0usize;
    let mut seen = 0usize;
    let mut level = vec![(root.to_path_buf(), 0usize)];
    while !level.is_empty() {
        let mut next = Vec::new();
        for (d, depth) in level {
            let Some(kids) = list(&d, watch) else {
                watch.ok = false;
                continue;
            };
            listed += 1;
            for k in kids {
                seen += 1;
                if !k.is_dir {
                    continue;
                }
                let name = k.name.as_str();
                let p = d.join(name);
                let depth = depth + 1;
                if depth == 1 && name.eq_ignore_ascii_case(crate::ID) {
                    continue;
                }
                let eb = name.eq_ignore_ascii_case("EBWebView");
                let skip = NO_DESCEND.iter().any(|x| x.eq_ignore_ascii_case(name));
                let mut matched = false;
                if depth <= 3 && !eb && !skip && watch.is_file(&p.join("Local State")) {
                    out.chromiums.push(p.clone());
                    matched = true;
                }
                if depth <= 4 && name == "Profiles" {
                    out.firefox_profiles.push(p.clone());
                    matched = true;
                }
                if eb {
                    out.webviews.push(p.clone());
                    matched = true;
                }
                if !matched && depth < WALK_DEPTH && !skip {
                    next.push((p, depth));
                }
            }
        }
        level = next;
    }
    if std::env::var_os("RUSTYSWEEP_TIMING").is_some() {
        eprintln!("discover walk {}: {listed} folders listed, {seen} entries", root.display());
    }
    out
}

fn child_dir(parent: &Path, name: &str, watch: &mut Watch) -> Option<PathBuf> {
    let p = parent.join(name);
    (watch.is_dir(&p) && !platform::is_reparse(&p)).then_some(p)
}

// ------------------------------------------------------------ Chromium family ----

fn chromium_items(root: &Path, found: &Found, items: &mut Vec<Item>, watch: &mut Watch) {
    if root.as_os_str().is_empty() {
        return;
    }
    for data in &found.chromiums {
        // the walk only takes a folder with `Local State` as a Chromium user data folder, and a
        // cached skeleton is not walked again: that fact is read again here
        if !watch.is_file(&data.join("Local State")) {
            continue;
        }
        let dirs = chromium_cache_dirs(data, watch);
        if dirs.is_empty() {
            continue;
        }
        let rel = data.strip_prefix(root).unwrap_or(data);
        let group = if rel.components().any(|c| c.as_os_str() == "User Data") { Group::Browsers } else { Group::Apps };
        items.push(Item {
            id: format!("chromium:{}", slug(&rel.to_string_lossy())),
            title: chromium_title(rel),
            group,
            dirs,
            checked: true,
            markers: vec![data.join("lockfile")],
            min_age_days: None,
            keep: Vec::new(),
        });
    }
}

/// The cache folders of every profile in a Chromium-style user data folder. A browser keeps its
/// profiles in folders under `User Data`; an Electron app keeps them in the user data folder
/// itself (`Preferences` beside `Cache`).
fn chromium_cache_dirs(data: &Path, watch: &mut Watch) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let has_prefs = |p: &Path, watch: &mut Watch| {
        watch.is_file(&p.join("Preferences")) || watch.is_file(&p.join("Secure Preferences"))
    };
    if has_prefs(data, watch) {
        dirs.extend(cache_dirs_in(data, watch));
    }
    let Some(kids) = list(data, watch) else {
        watch.ok = false;
        return dirs;
    };
    for k in kids {
        if !k.is_dir {
            continue;
        }
        let p = data.join(&k.name);
        if has_prefs(&p, watch) {
            dirs.extend(cache_dirs_in(&p, watch));
        }
    }
    dirs
}

/// The cache folders one Chromium profile holds.
fn cache_dirs_in(profile: &Path, watch: &mut Watch) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for name in CHROMIUM_CACHE_DIRS {
        if let Some(c) = child_dir(profile, name, watch) {
            dirs.push(c);
        }
    }
    if let Some(sw) = child_dir(&profile.join("Service Worker"), "ScriptCache", watch) {
        dirs.push(sw);
    }
    dirs
}

fn chromium_title(rel: &Path) -> String {
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let joined = parts.join("/");
    const KNOWN: &[(&str, &str)] = &[
        ("BraveSoftware/Brave-Browser/User Data", "Brave"),
        ("Microsoft/Edge/User Data", "Microsoft Edge"),
        ("Google/Chrome/User Data", "Google Chrome"),
        ("Google/Chrome Beta/User Data", "Google Chrome Beta"),
        ("Google/Chrome SxS/User Data", "Google Chrome Canary"),
        ("Vivaldi/User Data", "Vivaldi"),
        ("Yandex/YandexBrowser/User Data", "Yandex Browser"),
        ("Opera Software/Opera Stable", "Opera"),
        ("Opera Software/Opera GX Stable", "Opera GX"),
        ("discord", "Discord"),
        ("Discord", "Discord"),
        ("Code", "Visual Studio Code"),
        ("slack", "Slack"),
        ("Slack", "Slack"),
        ("Spotify", "Spotify"),
        ("Steam/htmlcache", "Steam"),
        ("NVIDIA Corporation/NVIDIA App/CefCache", "NVIDIA App"),
        ("NVIDIA Corporation/NVIDIA Overlay/CefCache", "NVIDIA Overlay"),
        ("BurpSuite/Pre-wired-browser", "Burp Suite"),
    ];
    for (k, v) in KNOWN {
        if joined.eq_ignore_ascii_case(k) {
            return (*v).to_string();
        }
    }
    let leaf = parts.last().cloned().unwrap_or_default();
    // `CefCache`, `Htmlcache`, `Webcache_6613` say nothing about the program; name it after the
    // app folder that holds them instead (skipping folders like `Saved` that say as little)
    if is_generic_cache(&leaf) {
        for parent in parts[..parts.len().saturating_sub(1)].iter().rev() {
            if !is_plain_parent(parent) {
                return name_words(parent);
            }
        }
        return capitalize(&leaf);
    }
    if leaf.eq_ignore_ascii_case("User Data") && parts.len() >= 2 {
        capitalize(&parts[parts.len() - 2])
    } else {
        capitalize(&leaf)
    }
}

fn is_generic_cache(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "cefcache" || n == "htmlcache" || n == "cache" || n.starts_with("webcache") || n.starts_with("cache_")
}

fn is_plain_parent(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(n.as_str(), "saved" | "data" | "user data" | "default" | "cache" | "profile" | "profiles" | "local storage")
}

/// `my-app` or `my_app` as `My App`.
fn name_words(s: &str) -> String {
    let mut out = String::new();
    let mut upper = true;
    for c in s.chars() {
        if c == '-' || c == '_' || c == ' ' || c == '.' {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

// ------------------------------------------------------------ Firefox family ----

fn firefox_items(local: &Found, roaming: &Found, items: &mut Vec<Item>, watch: &mut Watch) {
    for profs in &local.firefox_profiles {
        let vendor = profs.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Firefox".into());
        let Some(kids) = list(profs, watch) else {
            watch.ok = false;
            continue;
        };
        for k in kids {
            if !k.is_dir {
                continue;
            }
            let p = profs.join(&k.name);
            let dirs: Vec<PathBuf> = FIREFOX_CACHE_DIRS.iter().filter_map(|n| child_dir(&p, n, watch)).collect();
            if dirs.is_empty() {
                continue;
            }
            let leaf = k.name.clone();
            let mut markers = vec![p.join("parent.lock")];
            for rp in &roaming.firefox_profiles {
                markers.push(rp.join(&leaf).join("parent.lock"));
            }
            items.push(Item {
                id: format!("firefox:{}", slug(&leaf)),
                title: vendor.clone(),
                group: Group::Browsers,
                dirs,
                checked: true,
                markers,
                min_age_days: None,
            keep: Vec::new(),
        });
        }
    }
}

// ------------------------------------------------------------------ WebView2 ----

fn webview_items(local_root: &Path, found: &Found, items: &mut Vec<Item>, watch: &mut Watch) {
    if local_root.as_os_str().is_empty() {
        return;
    }
    for eb in &found.webviews {
        let mut dirs = Vec::new();
        // the shared GPU caches live at the WebView2 root
        for name in ["GPUPersistentCache", "GrShaderCache"] {
            if let Some(c) = child_dir(eb, name, watch) {
                dirs.push(c);
            }
        }
        let default = eb.join("Default");
        if watch.is_dir(&default) && !platform::is_reparse(&default) {
            for name in CHROMIUM_CACHE_DIRS {
                if let Some(c) = child_dir(&default, name, watch) {
                    dirs.push(c);
                }
            }
            if let Some(sw) = child_dir(&default.join("Service Worker"), "ScriptCache", watch) {
                dirs.push(sw);
            }
        }
        if dirs.is_empty() {
            continue;
        }
        let rel = eb.strip_prefix(local_root).unwrap_or(eb);
        let app = webview_app_name(rel);
        items.push(Item {
            id: format!("webview2:{}", slug(&rel.to_string_lossy())),
            title: webview_display(&app),
            group: Group::Apps,
            dirs,
            checked: true,
            markers: Vec::new(),
            min_age_days: None,
            keep: Vec::new(),
        });
    }
}

// ------------------------------------------------------------ Game launchers ----

/// Cache folders of game launchers that embed a Chromium browser. Their embedded browser has no
/// `Local State` file, so the Chromium finder misses it (#13); these folders are walked to a
/// shallow depth and their caches are recognized by their layout only.
fn launcher_items(roots: &Roots, items: &mut Vec<Item>, watch: &mut Watch) {
    if roots.local_app_data.as_os_str().is_empty() {
        return;
    }
    const LAUNCHERS: &[(&[&str], &str)] = &[
        (&["Battle.net"], "Battle.net"),
        (&["Electronic Arts", "EA Desktop"], "EA app"),
        (&["Ubisoft Game Launcher"], "Ubisoft Connect"),
        (&["Riot Games", "Riot Client"], "Riot Client"),
        (&["GOG.com", "Galaxy"], "GOG Galaxy"),
    ];
    for (parts, title) in LAUNCHERS {
        let mut base = roots.local_app_data.clone();
        let mut found = true;
        for part in *parts {
            let Some(next) = child_dir(&base, part, watch) else {
                found = false;
                break;
            };
            base = next;
        }
        if !found {
            continue;
        }
        let mut dirs = Vec::new();
        launcher_cache_dirs(&base, 0, &mut dirs, watch);
        if dirs.is_empty() {
            continue;
        }
        let rel = base.strip_prefix(&roots.local_app_data).unwrap_or(&base);
        items.push(Item {
            id: format!("launcher:{}", slug(&rel.to_string_lossy())),
            title: (*title).to_string(),
            group: Group::Apps,
            dirs,
            checked: true,
            markers: Vec::new(),
            min_age_days: None,
            keep: Vec::new(),
        });
    }
}

/// How far below a launcher folder its embedded browser caches are looked for (#13).
const LAUNCHER_DEPTH: usize = 6;

fn launcher_cache_dirs(dir: &Path, depth: usize, out: &mut Vec<PathBuf>, watch: &mut Watch) {
    if depth >= LAUNCHER_DEPTH {
        return;
    }
    let Some(kids) = list(dir, watch) else {
        watch.ok = false;
        return;
    };
    // `Code Cache` or `GPUCache` beside the cache is the Chromium layout's own signal; an
    // unrelated `Cache` folder does not have it and must not be offered (#13)
    let sibling = kids.iter().any(|k| {
        k.is_dir && (k.name.eq_ignore_ascii_case("Code Cache") || k.name.eq_ignore_ascii_case("GPUCache"))
    });
    let mut matched = Vec::new();
    let mut descend = Vec::new();
    for k in kids {
        if !k.is_dir {
            continue;
        }
        let p = dir.join(&k.name);
        if platform::is_reparse(&p) {
            continue;
        }
        let named_cache = k.name.eq_ignore_ascii_case("Cache")
            || k.name.eq_ignore_ascii_case("Code Cache")
            || k.name.eq_ignore_ascii_case("GPUCache");
        let cache_data = named_cache
            && k.name.eq_ignore_ascii_case("Cache")
            && list(&p, watch).is_some_and(|c| c.iter().any(|x| x.is_dir && x.name.eq_ignore_ascii_case("Cache_Data")));
        if named_cache && (sibling || cache_data) {
            matched.push(p);
        } else {
            descend.push(p);
        }
    }
    out.extend(matched);
    for p in descend {
        launcher_cache_dirs(&p, depth + 1, out, watch);
    }
}

// ---------------------------------------------------------- rules and Recycle ----

fn rule_items(roots: &Roots, table: &[Rule], items: &mut Vec<Item>, watch: &mut Watch) {
    for r in table {
        let dirs = rules::resolve_asked(r, roots, watch);
        if dirs.is_empty() {
            continue;
        }
        items.push(Item {
            id: format!("rule:{}", r.id),
            title: r.title.clone(),
            group: Group::from_id(&r.group).unwrap_or(Group::Windows),
            dirs,
            checked: r.checked,
            markers: Vec::new(),
            min_age_days: r.min_age_days,
            keep: r.keep.clone(),
        });
    }
}

/// The name a WebView2 folder is listed under: its top folder under `LocalAppData` (the app that
/// owns it), or the package name inside `Packages`.
fn webview_app_name(rel: &Path) -> String {
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    // the last part is `EBWebView` itself
    let dirs = &parts[..parts.len().saturating_sub(1)];
    match dirs {
        [] => "App".into(),
        [first, rest @ ..] if first.eq_ignore_ascii_case("Packages") => rest.first().cloned().unwrap_or_else(|| first.clone()),
        [first, ..] => first.clone(),
    }
}

/// A WebView2 folder's package name as a person would say it: `com.epicgames.eglv2` is Epic
/// Games, `com.example.app` is Example. The `WebView2` part is an implementation detail and is
/// not shown.
pub fn webview_display(raw: &str) -> String {
    const KNOWN: &[(&str, &str)] = &[
        ("com.epicgames.eglv2", "Epic Games"),
        ("epic-games-launcher", "Epic Games"),
        ("com.pais.handy", "Handy"),
        ("heyclicky", "HeyClicky"),
        ("com.clickyx", "Clickyx"),
        ("com.typeshit", "Typeshit"),
        ("com.lucy", "Lucy"),
        ("com.nousresearch.hermes", "Hermes"),
        ("com.noah.localllm", "LocalLLM"),
        ("com.noah.noctraz", "Noctraz"),
        ("com.noah.split", "Split"),
        ("microsoft", "Microsoft"),
        ("roblox", "Roblox"),
        ("discord", "Discord"),
        ("teamviewer", "TeamViewer"),
        ("google-drivefs", "Google Drive"),
        ("frame-rust", "Frame Rust"),
        ("rustywallpaper", "RustyWallpaper"),
        ("rscode", "RSCode"),
    ];
    let lower = raw.to_ascii_lowercase();
    for (k, v) in KNOWN {
        if lower.starts_with(k) {
            return (*v).to_string();
        }
    }
    let mut rest = lower.as_str();
    if let Some((head, tail)) = rest.split_once('.')
        && matches!(head, "com" | "org" | "io" | "net" | "app" | "dev" | "me" | "co")
    {
        rest = tail;
    }
    let first = rest.split('.').next().unwrap_or(rest);
    let name = name_words(first);
    if name.is_empty() { "App".into() } else { name }
}

/// Leftover folders in AppData from apps that are no longer installed (#13). They are offered
/// unticked and only seen by the scan when big enough (see `leftover::MIN_BYTES`).
fn leftover_items(roots: &Roots, items: &mut Vec<Item>, _watch: &mut Watch) {
    let installed = leftover::installed_names();
    let now = std::time::SystemTime::now();
    let dirs = leftover::candidates(roots, &installed, items, now);
    for dir in dirs {
        let name = dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let local = dir.parent().is_some_and(|p| safety::norm(p) == safety::norm(&roots.local_app_data));
        let root_tag = if local { "local" } else { "roaming" };
        items.push(Item {
            id: format!("leftover:{}", slug(&format!("{root_tag}-{name}"))),
            title: name,
            group: Group::Apps,
            dirs: vec![dir],
            checked: false,
            markers: Vec::new(),
            min_age_days: Some(leftover::MIN_AGE_DAYS),
            keep: Vec::new(),
        });
    }
}

fn recycle_items(roots: &Roots, items: &mut Vec<Item>, watch: &mut Watch) {
    for drive in &roots.drives {
        let rb = drive.join("$Recycle.Bin");
        if !watch.is_dir(&rb) {
            continue;
        }
        let mut dirs = Vec::new();
        match list(&rb, watch) {
            Some(kids) => {
                for k in kids {
                    if k.is_dir {
                        dirs.push(rb.join(&k.name));
                    }
                }
            }
            None => watch.ok = false,
        }
        if dirs.is_empty() {
            continue;
        }
        let label = drive.display().to_string();
        let label = label.trim_end_matches(['\\', '/']);
        items.push(Item {
            id: format!("recycle:{}", slug(label)),
            title: format!("Recycle Bin ({label})"),
            group: Group::Recycle,
            dirs,
            checked: false,
            markers: Vec::new(),
            min_age_days: None,
            keep: Vec::new(),
        });
    }
}

// -------------------------------------------------------------------- helpers ----

/// Lowercase, with every run of other characters turned into one `-`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
