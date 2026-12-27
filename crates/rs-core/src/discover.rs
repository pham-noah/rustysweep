//! Finding the cache folders by the way programs lay them out, not by a list of names.
//!
//! Chromium browsers and Electron apps both keep a `Local State` file beside the profile folders
//! that hold a `Preferences` file; Firefox keeps a `Profiles` folder whose children hold `cache2`;
//! WebView2 keeps an `EBWebView` folder. Shader caches, Temp and package caches come from the rule
//! table instead (see `rules.rs`).

use std::path::{Path, PathBuf};

use crate::rules::{self, Rule};
use crate::{Group, Roots, platform};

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

/// One thing the list shows: a program's caches, or one rule, or one Recycle Bin.
#[derive(Clone, Debug, PartialEq, Eq)]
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
    let timing = std::env::var_os("RUSTYSWEEP_TIMING").is_some();
    let t = std::time::Instant::now();
    // One walk of each root finds browsers, Firefox profiles and WebView2 folders together: they
    // all live in the same two folders, and walking them three times over (one tree each, one
    // after the other) cost more than sizing the caches did on a warm disk.
    let (local, roaming) = std::thread::scope(|s| {
        let l = s.spawn(|| walk_all(&roots.local_app_data));
        let r = s.spawn(|| walk_all(&roots.app_data));
        (l.join().unwrap_or_default(), r.join().unwrap_or_default())
    });
    if timing {
        eprintln!("discover walk: {} ms ({} browsers, {} firefox, {} webview2)", t.elapsed().as_millis(), local.chromiums.len() + roaming.chromiums.len(), local.firefox_profiles.len(), local.webviews.len());
    }
    let mut items = Vec::new();
    chromium_items(&roots.local_app_data, &local, &mut items);
    chromium_items(&roots.app_data, &roaming, &mut items);
    firefox_items(&local, &roaming, &mut items);
    webview_items(&roots.local_app_data, &local, &mut items);
    rule_items(roots, table, &mut items);
    recycle_items(roots, &mut items);
    items
}

/// Folders a discovery walk never goes into: big trees that hold no browser, Firefox profile or
/// WebView2 folder, and only cost time.
const NO_DESCEND: &[&str] = &["Temp", "uv", "pip", "go-build", "npm-cache", "pnpm", "Yarn", "NuGet", "Packages", "node_modules", "Cache", "Code Cache", "GPUCache"];

/// What one walk of `LocalAppData` or `AppData` found: the three kinds of folder the window looks
/// for, by depth — a Chromium user data folder up to the third level (`Local State` beside the
/// profiles), a Firefox `Profiles` folder up to the fourth, a WebView2 `EBWebView` folder up to the
/// fifth.
#[derive(Default)]
struct Found {
    chromiums: Vec<PathBuf>,
    firefox_profiles: Vec<PathBuf>,
    webviews: Vec<PathBuf>,
}

const WALK_DEPTH: usize = 5;

/// Walks `root` once, up to [`WALK_DEPTH`] levels, collecting all three kinds. It never goes into a
/// matched folder, a reparse point, or [`NO_DESCEND`].
fn walk_all(root: &Path) -> Found {
    let mut out = Found::default();
    if root.as_os_str().is_empty() || !root.is_dir() {
        return out;
    }
    let mut listed = 0usize;
    let mut seen = 0usize;
    let mut level = vec![(root.to_path_buf(), 0usize)];
    while !level.is_empty() {
        let mut next = Vec::new();
        for (d, depth) in level {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            listed += 1;
            for e in rd.flatten() {
                seen += 1;
                let p = e.path();
                if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) || platform::entry_is_reparse(&e) {
                    continue;
                }
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let depth = depth + 1;
                let eb = name.eq_ignore_ascii_case("EBWebView");
                // A WebView2 user data folder holds `Local State` too: it is listed as WebView2, not again as an app
                let mut matched = false;
                if depth <= 3 && !eb && p.join("Local State").is_file() {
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
                if !matched && depth < WALK_DEPTH && !NO_DESCEND.iter().any(|x| x.eq_ignore_ascii_case(name)) {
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

fn child_dir(parent: &Path, name: &str) -> Option<PathBuf> {
    let p = parent.join(name);
    (p.is_dir() && !platform::is_reparse(&p)).then_some(p)
}

// ------------------------------------------------------------ Chromium family ----

fn chromium_items(root: &Path, found: &Found, items: &mut Vec<Item>) {
    if root.as_os_str().is_empty() {
        return;
    }
    for data in &found.chromiums {
        let dirs = chromium_cache_dirs(data);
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
fn chromium_cache_dirs(data: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let has_prefs = |p: &Path| p.join("Preferences").is_file() || p.join("Secure Preferences").is_file();
    if has_prefs(data) {
        dirs.extend(cache_dirs_in(data));
    }
    let Ok(rd) = std::fs::read_dir(data) else { return dirs };
    for e in rd.flatten() {
        let p = e.path();
        if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) || platform::is_reparse(&p) {
            continue;
        }
        if has_prefs(&p) {
            dirs.extend(cache_dirs_in(&p));
        }
    }
    dirs
}

/// The cache folders one Chromium profile holds.
fn cache_dirs_in(profile: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for name in CHROMIUM_CACHE_DIRS {
        if let Some(c) = child_dir(profile, name) {
            dirs.push(c);
        }
    }
    if let Some(sw) = child_dir(&profile.join("Service Worker"), "ScriptCache") {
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

fn firefox_items(local: &Found, roaming: &Found, items: &mut Vec<Item>) {
    for profs in &local.firefox_profiles {
        let vendor = profs.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Firefox".into());
        let Ok(rd) = std::fs::read_dir(profs) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) || platform::is_reparse(&p) {
                continue;
            }
            let dirs: Vec<PathBuf> = FIREFOX_CACHE_DIRS.iter().filter_map(|n| child_dir(&p, n)).collect();
            if dirs.is_empty() {
                continue;
            }
            let leaf = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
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

fn webview_items(local_root: &Path, found: &Found, items: &mut Vec<Item>) {
    if local_root.as_os_str().is_empty() {
        return;
    }
    for eb in &found.webviews {
        let mut dirs = Vec::new();
        // the shared GPU caches live at the WebView2 root
        for name in ["GPUPersistentCache", "GrShaderCache"] {
            if let Some(c) = child_dir(&eb, name) {
                dirs.push(c);
            }
        }
        let default = eb.join("Default");
        if default.is_dir() && !platform::is_reparse(&default) {
            for name in CHROMIUM_CACHE_DIRS {
                if let Some(c) = child_dir(&default, name) {
                    dirs.push(c);
                }
            }
            if let Some(sw) = child_dir(&default.join("Service Worker"), "ScriptCache") {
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

// ---------------------------------------------------------- rules and Recycle ----

fn rule_items(roots: &Roots, table: &[Rule], items: &mut Vec<Item>) {
    for r in table {
        let dirs = rules::resolve(r, roots);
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

fn recycle_items(roots: &Roots, items: &mut Vec<Item>) {
    for drive in &roots.drives {
        let rb = drive.join("$Recycle.Bin");
        if !rb.is_dir() {
            continue;
        }
        let mut dirs = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&rb) {
            for e in rd.flatten() {
                let p = e.path();
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) && !platform::is_reparse(&p) {
                    dirs.push(p);
                }
            }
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
