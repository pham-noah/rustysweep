//! Fixture trees in temp folders: discovery, sizing, cleaning and the rules that keep the user's
//! own files out of it. Nothing here touches a real profile.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rs_core::clean;
use rs_core::discover::{self, Item};
use rs_core::large;
use rs_core::log::Log;
use rs_core::rules;
use rs_core::scan::{self, NeverOpen, OpenProbe};
use rs_core::{safety, Group, Roots};

const BUDGET: Duration = Duration::from_secs(30);

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let root = std::env::temp_dir().join(format!("rustysweep-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Fixture { root }
    }

    fn roots(&self) -> Roots {
        Roots {
            local_app_data: self.root.join("LocalAppData"),
            app_data: self.root.join("Roaming"),
            user_profile: self.root.join("Profile"),
            system_drive: self.root.join("C"),
            one_drive: None,
            drives: Vec::new(),
        }
    }

    fn put(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        p
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        make_writable(&self.root);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn make_writable(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = fs::symlink_metadata(&p) else { continue };
        if md.is_dir() {
            if !rs_core::platform::is_reparse(&p) {
                make_writable(&p);
            }
        } else {
            let mut perm = md.permissions();
            if perm.readonly() {
                #[allow(clippy::permissions_set_readonly_false)] // the plain, portable way to clear the bit in a test helper
                perm.set_readonly(false);
                let _ = fs::set_permissions(&p, perm);
            }
        }
    }
}

/// A probe that says a file is open when its path is in the list.
struct OpenList(Vec<PathBuf>);

impl OpenProbe for OpenList {
    fn is_open(&self, file: &Path) -> bool {
        self.0.iter().any(|p| safety::norm(p) == safety::norm(file))
    }
}

const BRAVE: &str = "LocalAppData/BraveSoftware/Brave-Browser/User Data";

fn brave_fixture(f: &Fixture) {
    f.put(&format!("{BRAVE}/Local State"), b"local-state");
    f.put(&format!("{BRAVE}/Default/Preferences"), b"prefs");
    f.put(&format!("{BRAVE}/Default/Cache/Cache_Data/a"), &[1u8; 100]);
    f.put(&format!("{BRAVE}/Default/Code Cache/js/b"), &[2u8; 200]);
    f.put(&format!("{BRAVE}/Default/Login Data"), b"secret-password-db");
    f.put(&format!("{BRAVE}/Default/Cookies"), b"cookie-jar");
    f.put(&format!("{BRAVE}/Default/History"), b"history-db");
    f.put(&format!("{BRAVE}/Profile 1/Preferences"), b"prefs-2");
    f.put(&format!("{BRAVE}/Profile 1/GPUCache/data_0"), &[3u8; 40]);
    f.put(&format!("{BRAVE}/Profile 1/IndexedDB/leveldb/1"), b"indexed");
    f.put(&format!("{BRAVE}/Profile 1/Local Storage/leveldb/2"), b"local-storage");
    f.put(&format!("{BRAVE}/Profile 1/Service Worker/CacheStorage/3"), b"cache-storage");
    f.put(&format!("{BRAVE}/Profile 1/Service Worker/ScriptCache/4"), &[4u8; 7]);
}

fn find<'a>(items: &'a [Item], prefix: &str) -> &'a Item {
    items.iter().find(|i| i.id.starts_with(prefix)).unwrap_or_else(|| panic!("no item starting with {prefix}; have {:?}", items.iter().map(|i| &i.id).collect::<Vec<_>>()))
}

#[test]
fn a_chromium_browser_is_found_by_its_layout_and_only_its_cache_folders_are_targets() {
    let f = Fixture::new("chromium");
    brave_fixture(&f);
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let brave = find(&items, "chromium:");
    assert_eq!(brave.title, "Brave");
    assert_eq!(brave.group, Group::Browsers);
    assert!(brave.checked);
    let dirs: Vec<String> = brave.dirs.iter().map(|d| d.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(dirs.len(), 4, "two cache folders in Default, GPUCache and ScriptCache in Profile 1: {dirs:?}");
    for d in &brave.dirs {
        let leaf = d.file_name().unwrap().to_string_lossy().into_owned();
        assert!(safety::CACHE_LEAVES.contains(&leaf.as_str()), "{leaf} is not a cache folder");
    }
    let report = scan::scan(items.clone(), BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == brave.id).unwrap();
    assert_eq!(found.bytes, 100 + 200 + 40 + 7);
    assert_eq!(found.files, 4);
    assert!(found.running.is_none());
}

#[test]
fn an_electron_app_keeps_its_caches_beside_preferences_and_is_found_too() {
    let f = Fixture::new("electron");
    f.put("Roaming/discord/Local State", b"ls");
    f.put("Roaming/discord/Preferences", b"p");
    f.put("Roaming/discord/Cache/data_0", &[1u8; 50]);
    f.put("Roaming/discord/Code Cache/js/x", &[2u8; 60]);
    f.put("Roaming/discord/GPUCache/x", &[3u8; 10]);
    f.put("Roaming/discord/settings.json", b"{}");
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let discord = find(&items, "chromium:").clone();
    assert_eq!(discord.title, "Discord");
    assert_eq!(discord.group, Group::Apps);
    assert_eq!(discord.dirs.len(), 3);
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == discord.id).unwrap();
    assert_eq!(found.bytes, 120);
}

#[test]
fn a_webview2_folder_is_found_and_only_its_caches_are_targets() {
    let f = Fixture::new("webview");
    let eb = "LocalAppData/com.example.app/EBWebView";
    f.put(&format!("{eb}/Local State"), b"ls");
    f.put(&format!("{eb}/Default/Cache/data_0"), &[1u8; 30]);
    f.put(&format!("{eb}/Default/Preferences"), b"p");
    f.put(&format!("{eb}/Default/Local Storage/x"), b"ls");
    f.put(&format!("{eb}/GPUPersistentCache/x"), &[2u8; 20]);
    f.put(&format!("{eb}/GrShaderCache/y"), &[3u8; 5]);
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    assert!(!items.iter().any(|i| i.id.starts_with("chromium:")), "an EBWebView folder is found once, by webview2: {:?}", items.iter().map(|i| &i.id).collect::<Vec<_>>());
    let wv = find(&items, "webview2:").clone();
    assert_eq!(wv.title, "Example");
    assert_eq!(wv.group, Group::Apps);
    assert!(wv.dirs.iter().all(|d| !d.ends_with("Local Storage")));
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == wv.id).unwrap();
    assert_eq!(found.bytes, 55);
}

#[test]
fn game_launcher_browser_caches_are_found_by_layout() {
    let f = Fixture::new("launcher");
    let bnet = "LocalAppData/Battle.net";
    f.put(&format!("{bnet}/Cache/Cache_Data/data"), &[1u8; 100]);
    f.put(&format!("{bnet}/Code Cache/js/x"), &[2u8; 50]);
    f.put(&format!("{bnet}/Weird/Cache/important.dat"), b"keep");
    // a launcher folder without browser caches produces no item
    f.put("LocalAppData/GOG.com/Galaxy/settings.dat", b"x");
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let launchers: Vec<&Item> = items.iter().filter(|i| i.id.starts_with("launcher:")).collect();
    assert_eq!(launchers.len(), 1, "{:?}", launchers.iter().map(|i| &i.id).collect::<Vec<_>>());
    let item = launchers[0];
    assert_eq!(item.id, "launcher:battle-net");
    assert_eq!(item.title, "Battle.net");
    assert_eq!(item.group, Group::Apps);
    assert!(item.checked);
    let mut dirs: Vec<String> = item.dirs.iter().map(|d| safety::norm(d)).collect();
    dirs.sort();
    let mut want = vec![safety::norm(&f.path(&format!("{bnet}/Cache"))), safety::norm(&f.path(&format!("{bnet}/Code Cache")))];
    want.sort();
    assert_eq!(dirs, want);
    assert!(!item.dirs.iter().any(|d| safety::norm(d).ends_with("weird\\cache")));
}

#[test]
fn leftover_folders_are_suggested_only_when_old_unused_and_not_installed() {
    let f = Fixture::new("leftover");
    f.put("LocalAppData/ObscureTool/old.dat", b"x");
    backdate(&f.path("LocalAppData/ObscureTool/old.dat"), 95);
    backdate(&f.path("LocalAppData/ObscureTool"), 95);
    f.put("LocalAppData/FreshTool/now.dat", b"x");
    f.put("LocalAppData/Packages/old.dat", b"x");
    backdate(&f.path("LocalAppData/Packages/old.dat"), 95);
    backdate(&f.path("LocalAppData/Packages"), 95);
    f.put("LocalAppData/Contoso Viewer/old.dat", b"x");
    backdate(&f.path("LocalAppData/Contoso Viewer/old.dat"), 95);
    backdate(&f.path("LocalAppData/Contoso Viewer"), 95);
    f.put("LocalAppData/CoveredApp/Sub/old.dat", b"x");
    backdate(&f.path("LocalAppData/CoveredApp/Sub/old.dat"), 95);
    backdate(&f.path("LocalAppData/CoveredApp/Sub"), 95);
    backdate(&f.path("LocalAppData/CoveredApp"), 95);
    let roots = f.roots();
    let installed: std::collections::HashSet<String> = ["contoso".to_string()].into_iter().collect();
    let covered = Item {
        id: "rule:covered".into(),
        title: "Covered".into(),
        group: Group::Apps,
        dirs: vec![f.path("LocalAppData/CoveredApp/Sub")],
        checked: true,
        markers: Vec::new(),
        min_age_days: None,
        keep: Vec::new(),
    };
    let now = std::time::SystemTime::now();
    let got = rs_core::leftover::candidates(&roots, &installed, &[covered], now);
    let names: Vec<String> = got.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert!(names.contains(&"ObscureTool".to_string()), "{names:?}");
    assert!(!names.contains(&"FreshTool".to_string()), "{names:?}");
    assert!(!names.contains(&"Packages".to_string()), "{names:?}");
    assert!(!names.contains(&"Contoso Viewer".to_string()), "{names:?}");
    assert!(!names.contains(&"CoveredApp".to_string()), "{names:?}");
}

#[test]
fn an_old_leftover_folder_in_local_appdata_is_listed_unticked() {
    let f = Fixture::new("leftover-discover");
    f.put("LocalAppData/ObscureTool/old.dat", b"x");
    backdate(&f.path("LocalAppData/ObscureTool/old.dat"), 95);
    backdate(&f.path("LocalAppData/ObscureTool"), 95);
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let item = find(&items, "leftover:local-");
    assert_eq!(item.id, "leftover:local-obscuretool");
    assert_eq!(item.title, "ObscureTool");
    assert_eq!(item.group, Group::Apps);
    assert!(!item.checked);
    assert_eq!(item.min_age_days, Some(90));
}

#[test]
fn leftover_targets_must_sit_directly_under_an_appdata_root_and_not_be_forbidden() {
    let f = Fixture::new("leftover-safety");
    let roots = f.roots();
    assert!(safety::check_leftover_target(&f.path("LocalAppData/ObscureTool"), &roots).is_ok());
    assert!(safety::check_leftover_target(&f.path("LocalAppData/ObscureTool/local"), &roots).is_err());
    assert!(safety::check_leftover_target(&f.path("LocalAppData/Microsoft/Something"), &roots).is_err());
    assert!(safety::check_leftover_target(&f.path("LocalAppData/Local"), &roots).is_err());
}

#[test]
fn scan_keeps_only_leftover_folders_of_at_least_fifty_megabytes() {
    let f = Fixture::new("leftover-scan");
    for (name, size) in [("OldSmallApp", 1024 * 1024u64), ("OldBigApp", 51 * 1024 * 1024)] {
        let dir = f.path(&format!("LocalAppData/{name}"));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("data.bin");
        fs::File::create(&file).unwrap().set_len(size).unwrap();
        backdate(&file, 95);
        backdate(&dir, 95);
    }
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    assert!(items.iter().any(|i| i.id == "leftover:local-oldsmallapp"), "{:?}", items.iter().map(|i| &i.id).collect::<Vec<_>>());
    assert!(items.iter().any(|i| i.id == "leftover:local-oldbigapp"));
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let ids: Vec<&str> = report.found.iter().map(|x| x.item.id.as_str()).collect();
    assert!(ids.contains(&"leftover:local-oldbigapp"), "{ids:?}");
    assert!(!ids.contains(&"leftover:local-oldsmallapp"), "{ids:?}");
}

#[test]
fn firefox_profiles_are_found_and_a_held_parent_lock_means_it_is_running() {
    let f = Fixture::new("firefox");
    let prof_local = "LocalAppData/Mozilla/Firefox/Profiles/abc123.default-release";
    f.put(&format!("{prof_local}/cache2/entries/1"), &[1u8; 70]);
    f.put(&format!("{prof_local}/startupCache/2"), &[2u8; 8]);
    f.put(&format!("{prof_local}/prefs.js"), b"user_pref()");
    let lock = f.put("Roaming/Mozilla/Firefox/Profiles/abc123.default-release/parent.lock", b"");
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let ff = find(&items, "firefox:");
    assert_eq!(ff.group, Group::Browsers);
    assert_eq!(ff.title, "Firefox");

    // a closed profile: the lock is there but nothing holds it
    let report = scan::scan(items.clone(), BUDGET, Arc::new(NeverOpen));
    assert!(report.found.iter().find(|x| x.item.id == ff.id).unwrap().running.is_none());

    // running: the lock is held
    let report = scan::scan(items.clone(), BUDGET, Arc::new(OpenList(vec![lock.clone()])));
    let running = report.found.iter().find(|x| x.item.id == ff.id).unwrap();
    assert_eq!(running.running, Some("its lock file is held open"));

    // cleaning refuses the running item whole and touches nothing
    let roots = f.roots();
    let out = clean::clean(running, &roots, &OpenList(vec![lock.clone()]), None);
    assert!(out.refused.is_some());
    assert_eq!(out.removed_files, 0);
    assert!(f.path(&format!("{prof_local}/cache2/entries/1")).is_file());
}

#[test]
fn the_rule_table_parses_and_refuses_a_protected_path_or_an_unknown_variable() {
    let f = Fixture::new("rules");
    let roots = f.roots();

    let good = r#"
[[rule]]
id = "example"
group = "dev"
title = "Example cache"
path = '%LOCALAPPDATA%\Example\Cache'
checked = false
"#;
    let parsed = rules::parse(good, &roots).unwrap();
    assert_eq!(parsed.len(), 1);
    assert!(!parsed[0].checked);

    let protected = r#"
[[rule]]
id = "documents"
group = "windows"
title = "Documents"
path = '%USERPROFILE%\Documents\Notes'
"#;
    let err = rules::parse(protected, &roots).unwrap_err();
    assert!(err.contains("protected"), "{err}");

    let unknown = r#"
[[rule]]
id = "x"
group = "dev"
title = "X"
path = '%WHAT%\Cache'
"#;
    assert!(rules::parse(unknown, &roots).is_err());

    let bad_group = r#"
[[rule]]
id = "x"
group = "recycle"
title = "X"
path = '%LOCALAPPDATA%\X\Cache'
"#;
    assert!(rules::parse(bad_group, &roots).is_err());

    // the embedded table is valid for a normal set of roots
    let table = rules::embedded(&roots).unwrap();
    assert!(table.len() >= 15);
    assert!(table.iter().any(|r| r.id == "temp" && r.checked));
    assert!(table.iter().any(|r| r.id == "uv-cache" && !r.checked));
}

#[test]
fn a_rule_path_is_found_only_when_it_exists_and_cleans_like_any_other_target() {
    let f = Fixture::new("rule");
    f.put("LocalAppData/Example/Cache/a", &[1u8; 25]);
    let roots = f.roots();
    let table = rules::parse(
        "[[rule]]\nid = \"example\"\ngroup = \"dev\"\ntitle = \"Example cache\"\npath = '%LOCALAPPDATA%\\Example\\Cache'\nchecked = false\n",
        &roots,
    )
    .unwrap();
    let items = discover::discover(&roots, &table);
    let rule = find(&items, "rule:example");
    assert_eq!(rule.group, Group::Dev);
    assert!(!rule.checked);
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == "rule:example").unwrap();
    assert_eq!(found.bytes, 25);
    let out = clean::clean(found, &roots, &NeverOpen, None);
    assert!(out.refused.is_none(), "{:?}", out.refused);
    assert_eq!(out.freed, 25);
    assert!(f.path("LocalAppData/Example/Cache").is_dir(), "the cache folder itself stays");
}

#[test]
fn a_full_clean_removes_every_cache_file_and_leaves_sensitive_files_byte_identical() {
    let f = Fixture::new("never-touch");
    brave_fixture(&f);
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let brave_item = find(&items, "chromium:").clone();
    let report = scan::scan(items.clone(), BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == brave_item.id).unwrap();

    let log_path = f.path("logs/clean.log");
    let mut log = Log::open(&log_path).unwrap();
    let out = clean::clean(found, &roots, &NeverOpen, Some(&mut log));
    drop(log);

    assert!(out.refused.is_none(), "{:?}", out.refused);
    assert_eq!(out.freed, 347);
    assert_eq!(out.removed_files, 4);

    // the cache folders exist and are empty
    for d in &brave_item.dirs {
        assert!(d.is_dir(), "{} should stay", d.display());
        assert_eq!(fs::read_dir(d).unwrap().count(), 0, "{} should be empty", d.display());
    }
    // the sensitive files are exactly as they were
    assert_eq!(fs::read(f.path(&format!("{BRAVE}/Default/Login Data"))).unwrap(), b"secret-password-db");
    assert_eq!(fs::read(f.path(&format!("{BRAVE}/Default/Cookies"))).unwrap(), b"cookie-jar");
    assert_eq!(fs::read(f.path(&format!("{BRAVE}/Default/History"))).unwrap(), b"history-db");
    assert_eq!(fs::read(f.path(&format!("{BRAVE}/Default/Preferences"))).unwrap(), b"prefs");
    assert_eq!(fs::read(f.path(&format!("{BRAVE}/Local State"))).unwrap(), b"local-state");
    assert_eq!(fs::read(f.path(&format!("{BRAVE}/Profile 1/IndexedDB/leveldb/1"))).unwrap(), b"indexed");
    assert_eq!(fs::read(f.path(&format!("{BRAVE}/Profile 1/Local Storage/leveldb/2"))).unwrap(), b"local-storage");
    assert_eq!(fs::read(f.path(&format!("{BRAVE}/Profile 1/Service Worker/CacheStorage/3"))).unwrap(), b"cache-storage");

    // the log names every deleted file
    let text = fs::read_to_string(&log_path).unwrap();
    assert_eq!(text.lines().filter(|l| l.contains("\tdeleted\t")).count(), 4);
    assert!(text.contains("a"));
}

#[test]
fn a_clean_reports_its_progress_as_it_goes_and_the_last_step_matches_the_outcome() {
    let f = Fixture::new("progress");
    brave_fixture(&f);
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let brave_item = find(&items, "chromium:").clone();
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == brave_item.id).unwrap();

    let mut steps: Vec<(u64, u64, u64)> = Vec::new();
    let out = clean::clean_with(found, &roots, &NeverOpen, None, &mut |o| {
        steps.push((o.freed, o.removed_files, o.removed_dirs));
    });

    assert_eq!(out.freed, 347);
    assert_eq!(out.removed_files, 4);
    assert!(steps.len() >= 4, "one step for every file at least: {steps:?}");
    assert!(steps.windows(2).all(|w| w[1].0 >= w[0].0 && w[1].1 >= w[0].1 && w[1].2 >= w[0].2), "progress only moves forward: {steps:?}");
    assert_eq!(steps.last(), Some(&(out.freed, out.removed_files, out.removed_dirs)), "the last step is the result");
}

#[test]
fn a_clean_that_is_refused_reports_no_steps() {
    let f = Fixture::new("progress-refused");
    brave_fixture(&f);
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let brave_item = find(&items, "chromium:").clone();
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    // a folder the safety check refuses: the roots folder is not a cache leaf
    let mut found = report.found.iter().find(|x| x.item.id == brave_item.id).unwrap().clone();
    found.item.dirs = vec![roots.local_app_data.clone()];
    let mut steps = 0usize;
    let out = clean::clean_with(&found, &roots, &NeverOpen, None, &mut |_| steps += 1);
    assert!(out.refused.is_some(), "the roots folder is refused");
    assert_eq!(steps, 0, "a refused item reports nothing");
}

#[test]
fn a_file_open_without_sharing_stops_only_itself_and_is_reported() {
    if !cfg!(windows) {
        return;
    }
    let f = Fixture::new("locked");
    let locked = f.put("LocalAppData/Example/Cache/locked.bin", &[9u8; 10]);
    f.put("LocalAppData/Example/Cache/free.bin", &[1u8; 5]);
    let roots = f.roots();
    let table = rules::parse(
        "[[rule]]\nid = \"example\"\ngroup = \"dev\"\ntitle = \"Example cache\"\npath = '%LOCALAPPDATA%\\Example\\Cache'\nchecked = true\n",
        &roots,
    )
    .unwrap();
    let items = discover::discover(&roots, &table);
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));

    let handle = hold_exclusive(&locked);
    let found = report.found.iter().find(|x| x.item.id == "rule:example").unwrap();
    let out = clean::clean(found, &roots, &NeverOpen, None);
    release(handle);

    assert_eq!(out.freed, 5, "only the free file counts as freed");
    assert!(locked.is_file(), "the held file stays");
    assert!(!f.path("LocalAppData/Example/Cache/free.bin").exists());
    assert!(out.skipped.iter().any(|s| safety::norm(&s.path) == safety::norm(&locked)), "{:?}", out.skipped);
}

/// Opens `path` with no sharing allowed, so a delete from this process fails while the handle lives.
#[cfg(windows)]
fn hold_exclusive(path: &Path) -> windows_sys::Win32::Foundation::HANDLE {
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, OPEN_EXISTING};
    let wide: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).chain(std::iter::once(0)).collect();
    let h = unsafe { CreateFileW(wide.as_ptr(), GENERIC_READ, 0, std::ptr::null(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut()) };
    assert_ne!(h, INVALID_HANDLE_VALUE, "could not open {} exclusively", path.display());
    h
}

#[cfg(windows)]
fn release(h: windows_sys::Win32::Foundation::HANDLE) {
    unsafe { windows_sys::Win32::Foundation::CloseHandle(h) };
}

#[test]
fn a_junction_inside_a_cache_folder_is_not_followed() {
    if !cfg!(windows) {
        return;
    }
    let f = Fixture::new("junction");
    f.put("LocalAppData/Example/Cache/gone.bin", &[1u8; 5]);
    let outside = f.path("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep.bin"), b"keep me").unwrap();
    let link = f.path("LocalAppData/Example/Cache/link");
    let ok = Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&outside).output();
    let made = ok.map(|o| o.status.success()).unwrap_or(false);
    if !made {
        eprintln!("mklink /J not available here; junction test skipped");
        return;
    }

    let roots = f.roots();
    let table = rules::parse(
        "[[rule]]\nid = \"example\"\ngroup = \"dev\"\ntitle = \"Example cache\"\npath = '%LOCALAPPDATA%\\Example\\Cache'\nchecked = true\n",
        &roots,
    )
    .unwrap();
    let items = discover::discover(&roots, &table);
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == "rule:example").unwrap();
    let out = clean::clean(found, &roots, &NeverOpen, None);

    assert!(outside.join("keep.bin").is_file(), "nothing behind the link is touched");
    assert!(link.exists(), "the link itself is left alone");
    assert!(out.skipped.iter().any(|s| s.why.contains("link")), "{:?}", out.skipped);
    assert!(!f.path("LocalAppData/Example/Cache/gone.bin").exists());
}

#[test]
fn protected_folders_are_refused_before_anything_is_deleted() {
    let f = Fixture::new("safety");
    let roots = f.roots();
    assert!(safety::is_protected(&roots.user_profile.join("Documents/notes.txt"), &roots));
    assert!(safety::is_protected(&roots.user_profile.join("Desktop"), &roots));
    assert!(safety::is_protected(&roots.user_profile.join("Downloads"), &roots));
    assert!(safety::is_protected(&roots.system_drive.join("Windows/System32"), &roots));
    assert!(safety::is_protected(&roots.system_drive.join("Program Files/App"), &roots));
    assert!(safety::is_protected(&roots.local_app_data, &roots));
    assert!(!safety::is_protected(&roots.local_app_data.join("BraveSoftware/Brave-Browser/User Data/Default/Cache"), &roots));

    // a layout target must be a cache leaf
    assert!(safety::check_layout_target(&roots.local_app_data.join("Brave/Default/Login Data"), &roots).is_err());
    // a rule target must not be a forbidden leaf
    assert!(safety::check_rule_target(&roots.user_profile.join("Documents"), &roots).is_err());
    assert!(safety::check_rule_target(&roots.local_app_data.join("Example/Cache"), &roots).is_ok());

    // a hand-built Found whose target is protected refuses, and the file stays
    let victim = f.put("Profile/Documents/note.txt", b"my notes");
    let item = Item {
        id: "rule:evil".into(),
        title: "Evil".into(),
        group: Group::Dev,
        dirs: vec![f.path("Profile/Documents")],
        checked: true,
        markers: Vec::new(),
        min_age_days: None,
        keep: Vec::new(),
    };
    let found = scan::Found { dirs: Vec::new(), bytes: 0, files: 0, running: None, item };
    let out = clean::clean(&found, &roots, &NeverOpen, None);
    assert!(out.refused.is_some());
    assert_eq!(out.removed_files, 0);
    assert_eq!(fs::read(&victim).unwrap(), b"my notes");
}

#[test]
fn a_rule_cache_is_not_marked_running_when_one_of_its_files_is_open() {
    let f = Fixture::new("rule-open");
    let held = f.put("LocalAppData/Example/Cache/busy.tmp", &[1u8; 10]);
    f.put("LocalAppData/Example/Cache/idle.tmp", &[2u8; 10]);
    let roots = f.roots();
    let table = rules::parse(
        "[[rule]]\nid = \"example\"\ngroup = \"windows\"\ntitle = \"Example temp\"\npath = '%LOCALAPPDATA%\\Example\\Cache'\nchecked = true\n",
        &roots,
    )
    .unwrap();
    let items = discover::discover(&roots, &table);
    let report = scan::scan(items, BUDGET, Arc::new(OpenList(vec![held])));
    let found = report.found.iter().find(|x| x.item.id == "rule:example").unwrap();
    assert!(found.running.is_none(), "a rule is not one program: {:?}", found.running);
}

#[test]
fn a_zero_budget_scan_stops_and_says_it_is_partial() {
    let f = Fixture::new("budget");
    brave_fixture(&f);
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    assert!(!items.is_empty());
    let report = scan::scan(items, Duration::ZERO, Arc::new(NeverOpen));
    assert!(report.partial);
    assert!(report.found.is_empty());
}

/// Sets a file's creation, access and write times to `days` days ago: an old file, the way
/// Windows leaves one after a month in Temp.
#[cfg(windows)]
fn backdate(path: &Path, days: u64) {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, SetFileTime};
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    let wide: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).chain(std::iter::once(0)).collect();
    // directories need FILE_FLAG_BACKUP_SEMANTICS to be opened for their times
    let flags: u32 = if path.is_dir() { 0x0200_0000 } else { 0 };
    let h = unsafe { CreateFileW(wide.as_ptr(), FILE_WRITE_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, std::ptr::null(), OPEN_EXISTING, flags, std::ptr::null_mut()) };
    assert_ne!(h, windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE, "could not open {} to backdate it", path.display());
    let ft = |unix: u64| FILETIME { dwLowDateTime: (unix * 10_000_000) as u32, dwHighDateTime: ((unix * 10_000_000) >> 32) as u32 };
    let now_unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 11_644_473_600;
    let when = ft(now_unix - days * 86_400);
    let ok = unsafe { SetFileTime(h, &when, &when, &when) };
    unsafe { windows_sys::Win32::Foundation::CloseHandle(h) };
    assert_ne!(ok, 0, "could not backdate {}", path.display());
}

#[cfg(not(windows))]
fn backdate(path: &Path, days: u64) {
    let f = if path.is_dir() { fs::File::open(path).unwrap() } else { fs::OpenOptions::new().write(true).open(path).unwrap() };
    let when = std::time::SystemTime::now() - Duration::from_secs(days * 86_400);
    f.set_modified(when).unwrap();
}

/// Sets only the write time to `days` days ago, leaving creation at now: the way a file unpacked
/// from a zip arrives, with the date it had inside the package.
fn backdate_write_only(path: &Path, days: u64) {
    let f = fs::OpenOptions::new().write(true).open(path).unwrap();
    let when = std::time::SystemTime::now() - Duration::from_secs(days * 86_400);
    f.set_modified(when).unwrap();
}

#[test]
fn the_settings_file_starts_empty_round_trips_and_keeps_an_excluded_cache_out_of_every_clean() {
    use rs_core::settings::{cleanable, Settings};
    let f = Fixture::new("settings");
    brave_fixture(&f);
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let brave = find(&items, "chromium:").clone();
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let ticked: std::collections::HashSet<String> = report.found.iter().map(|x| x.item.id.clone()).collect();

    // no file yet: nothing is excluded
    let path = f.path("Roaming/rustysweep/settings.json");
    let mut s = Settings::load(&path);
    assert!(s.excluded.is_empty());
    assert!(!s.is_excluded(&brave.id));
    assert_eq!(cleanable(&report.found, &ticked, &s).len(), report.found.len());

    // set it, save, read it back
    assert!(s.set_excluded(&brave.id, true));
    assert!(!s.set_excluded(&brave.id, true), "setting it twice changes nothing");
    s.save(&path).unwrap();
    let back = Settings::load(&path);
    assert!(back.is_excluded(&brave.id));
    assert_eq!(back.excluded.len(), 1);

    // ticked by the scan, yet the exclusion keeps it out of the selection and out of any clean
    let picked = cleanable(&report.found, &ticked, &back);
    assert!(picked.iter().all(|x| x.item.id != brave.id), "the excluded item is never handed to clean()");
    assert_eq!(picked.len(), report.found.len() - 1);
    for x in &picked {
        let out = clean::clean(x, &roots, &NeverOpen, None);
        assert!(out.refused.is_none(), "{:?}", out.refused);
    }
    assert_eq!(fs::read(f.path(&format!("{BRAVE}/Default/Cache/Cache_Data/a"))).unwrap().len(), 100, "the excluded cache is untouched");

    // turning it back on selects it again
    let mut on = back.clone();
    on.set_excluded(&brave.id, false);
    assert_eq!(cleanable(&report.found, &ticked, &on).len(), report.found.len());

    // a file that is not ours reads as no exclusions instead of failing
    fs::write(&path, "not json at all").unwrap();
    assert!(Settings::load(&path).excluded.is_empty());
}

#[test]
fn the_clean_log_adds_up_to_a_receipt_and_a_log_without_a_clean_has_none() {
    use rs_core::log::receipt;
    assert_eq!(receipt(""), None);
    assert_eq!(receipt("2026-12-26T10:00:00Z\tdeleted\tC:\\x\\a\n"), None, "deleted lines alone are not a clean");

    let text = "\
2026-12-20T09:15:00Z\tdeleted\tC:\\Temp\\a.bin
2026-12-20T09:15:01Z\tnote\tTemporary files: freed 1000 bytes in 2 files, removed 1 folders, skipped 0
2026-12-26T10:00:00Z\tdeleted\tC:\\Cache\\b
2026-12-26T10:00:02Z\tnote\tBrave: freed 500 bytes in 1 files, removed 0 folders, skipped 1
2026-12-26T10:00:03Z\tnote\tSomething else without a number
";
    let r = receipt(text).unwrap();
    assert_eq!(r.freed, 1500);
    assert_eq!(r.last, "2026-12-26T10:00:02Z");

    // a real clean's log reads back as its own receipt
    let f = Fixture::new("receipt");
    f.put("LocalAppData/Example/Cache/a", &[1u8; 25]);
    let roots = f.roots();
    let table = rules::parse(
        "[[rule]]\nid = \"example\"\ngroup = \"dev\"\ntitle = \"Example cache\"\npath = '%LOCALAPPDATA%\\Example\\Cache'\nchecked = true\n",
        &roots,
    )
    .unwrap();
    let items = discover::discover(&roots, &table);
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == "rule:example").unwrap();
    let log_path = f.path("logs/clean.log");
    let mut log = Log::open(&log_path).unwrap();
    let out = clean::clean(found, &roots, &NeverOpen, Some(&mut log));
    drop(log);
    let r = receipt(&fs::read_to_string(&log_path).unwrap()).unwrap();
    assert_eq!(r.freed, out.freed);
    assert_eq!(r.freed, 25);
    assert_eq!(r.last.len(), 20, "a timestamp like 2026-12-27T14:03:11Z: {}", r.last);
    assert!(r.last.ends_with('Z'));
}

#[test]
fn a_rule_path_with_a_star_covers_each_matching_product_folder() {
    let f = Fixture::new("rule-star");
    f.put("LocalAppData/JetBrains/PyCharm2026.1/caches/indexes/a", &[1u8; 300]);
    f.put("LocalAppData/JetBrains/PyCharm2026.1/log/idea.log", &[2u8; 50]);
    f.put("LocalAppData/JetBrains/WebStorm2025.3/caches/b", &[3u8; 120]);
    f.put("LocalAppData/JetBrains/WebStorm2025.3/options/other.xml", b"<x/>");
    let roots = f.roots();
    let table = rules::embedded(&roots).unwrap();
    let items = discover::discover(&roots, &table);
    let jb = find(&items, "rule:jetbrains-caches");
    assert_eq!(jb.dirs.len(), 2, "{:?}", jb.dirs);
    assert!(!jb.checked, "a wider target stays out of the default clean");
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == "rule:jetbrains-caches").unwrap();
    assert_eq!(found.files, 2);
    assert_eq!(found.bytes, 420);
    let out = clean::clean(found, &roots, &NeverOpen, None);
    assert!(out.refused.is_none(), "{:?}", out.refused);
    assert_eq!(out.freed, 420);
    assert!(f.path("LocalAppData/JetBrains/PyCharm2026.1/caches").is_dir(), "the caches folder itself stays");
    assert!(f.path("LocalAppData/JetBrains/PyCharm2026.1/log/idea.log").is_file(), "only caches go, never the log");
    assert!(f.path("LocalAppData/JetBrains/WebStorm2025.3/options/other.xml").is_file(), "never the IDE's settings");

    // a star that is not a whole folder name, or is the last segment, is refused when the table loads
    let partial = "[[rule]]\nid = \"x\"\ngroup = \"dev\"\ntitle = \"X\"\npath = '%LOCALAPPDATA%\\JetBrains\\*caches'\n";
    assert!(rules::parse(partial, &roots).is_err());
    let last = "[[rule]]\nid = \"x\"\ngroup = \"dev\"\ntitle = \"X\"\npath = '%LOCALAPPDATA%\\JetBrains\\*'\n";
    assert!(rules::parse(last, &roots).is_err());
    let two = "[[rule]]\nid = \"x\"\ngroup = \"dev\"\ntitle = \"X\"\npath = '%LOCALAPPDATA%\\*\\JetBrains\\*\\caches'\n";
    assert!(rules::parse(two, &roots).is_err());
}

#[test]
fn temporary_files_keeps_recent_files_the_archive_folder_and_folders_that_hold_them() {
    let f = Fixture::new("temp");
    let local = f.roots().local_app_data;
    let temp = local.join("Temp");
    let old_file = f.put("LocalAppData/Temp/old.bin", &[1u8; 1000]);
    let new_file = f.put("LocalAppData/Temp/new.bin", &[2u8; 500]);
    let old_dir_file = f.put("LocalAppData/Temp/olddir/a.bin", &[3u8; 200]);
    let old_dir_file2 = f.put("LocalAppData/Temp/olddir/b.bin", &[4u8; 100]);
    let mixed_old = f.put("LocalAppData/Temp/mixdir/old.bin", &[5u8; 50]);
    let mixed_new = f.put("LocalAppData/Temp/mixdir/new.bin", &[6u8; 70]);
    let arsiv = f.put("LocalAppData/Temp/rustyfiles-arsiv/doc.bin", &[7u8; 900]);
    for p in [&old_file, &old_dir_file, &old_dir_file2, &mixed_old, &arsiv] {
        backdate(p, 30);
    }

    let roots = f.roots();
    let table = rules::parse(rules::EMBEDDED, &roots).unwrap();
    let items = discover::discover(&roots, &table);
    let temp_item = find(&items, "rule:temp");
    assert_eq!(temp_item.min_age_days, Some(7));
    assert_eq!(temp_item.keep, vec!["rustyfiles-arsiv".to_string()]);
    assert!(temp_item.checked, "Temporary files stays ticked by default");

    // the scan counts only what a clean will free: the old files, not the new ones nor the archive folder
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == "rule:temp").unwrap();
    assert_eq!(found.files, 4);
    assert_eq!(found.bytes, 1000 + 200 + 100 + 50);

    let out = clean::clean(found, &roots, &NeverOpen, None);
    assert!(out.refused.is_none(), "{:?}", out.refused);
    assert_eq!(out.freed, 1350);
    assert_eq!(out.removed_files, 4);
    assert!(!old_file.exists(), "an old file goes");
    assert!(!temp.join("olddir").exists(), "a folder holding only old files goes");
    assert!(new_file.is_file(), "a fresh file stays");
    assert!(!mixed_old.exists(), "the old file beside a fresh one goes");
    assert!(mixed_new.is_file(), "the fresh file stays");
    assert!(temp.join("mixdir").is_dir(), "a folder holding a fresh file stays");
    assert!(arsiv.is_file(), "rustyfiles' archive folder is never touched");
    assert!(temp.is_dir(), "the Temp folder itself stays");
}

#[test]
fn clean_asks_again_whether_a_program_is_running_right_before_deleting() {
    let f = Fixture::new("running-now");
    brave_fixture(&f);
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let brave = find(&items, "chromium:").clone();
    // scanned while nothing held its files: the scan says not running
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == brave.id).unwrap();
    assert!(found.running.is_none());

    // opened between the scan and the click on Clean now: the lock is held
    let lock = f.put("LocalAppData/BraveSoftware/Brave-Browser/User Data/lockfile", b"");
    let out = clean::clean(found, &roots, &OpenList(vec![lock]), None);
    assert!(out.refused.is_some(), "the item must be refused when its program runs now");
    assert_eq!(out.removed_files, 0);
    assert!(f.path(&format!("{BRAVE}/Default/Cache/Cache_Data/a")).is_file(), "no cache file is deleted");

    // the same Found cleans fine with a probe that says the program is not running
    let out = clean::clean(found, &roots, &NeverOpen, None);
    assert!(out.refused.is_none(), "{:?}", out.refused);
    assert_eq!(out.freed, 347);
}

#[test]
fn a_fresh_file_whose_write_time_came_from_a_zip_stays() {
    // Unzipped a moment ago, but its write date is the one it had inside the package (a year
    // old): creation says fresh, so the age rule must keep it in both the scan and the clean.
    let f = Fixture::new("temp-zipdate");
    let temp = f.roots().local_app_data.join("Temp");
    let unpacked = f.put("LocalAppData/Temp/unpacked/app.bin", &[1u8; 400]);
    let old = f.put("LocalAppData/Temp/stale.bin", &[2u8; 60]);
    backdate_write_only(&unpacked, 365);
    backdate(&old, 30);

    let roots = f.roots();
    let table = rules::parse(rules::EMBEDDED, &roots).unwrap();
    let items = discover::discover(&roots, &table);
    let report = scan::scan(items, BUDGET, Arc::new(NeverOpen));
    let found = report.found.iter().find(|x| x.item.id == "rule:temp").unwrap();
    assert_eq!(found.files, 1, "only the stale file counts");
    assert_eq!(found.bytes, 60);

    let out = clean::clean(found, &roots, &NeverOpen, None);
    assert!(out.refused.is_none(), "{:?}", out.refused);
    assert_eq!(out.freed, 60);
    assert!(unpacked.is_file(), "an unpacked file created now stays, whatever its write date says");
    assert!(temp.join("unpacked").is_dir(), "its folder stays with it");
    assert!(!old.exists(), "the stale file goes");
}

#[test]
fn a_repeat_scan_serves_an_untouched_item_from_the_cache_and_walks_what_the_journal_names() {
    let f = Fixture::new("usn-cache");
    brave_fixture(&f);
    let roots = f.roots();
    if rs_core::usn::query(&rs_core::usn::volume_of(&roots.local_app_data)).is_none() {
        eprintln!("no readable change journal on this volume; the cache test has nothing to ask");
        return;
    }
    let table = rules::parse(
        "[[rule]]\nid = \"other\"\ngroup = \"dev\"\ntitle = \"Other\"\npath = '%LOCALAPPDATA%\\OtherCache'\n",
        &roots,
    )
    .unwrap();
    f.put("LocalAppData/OtherCache/x.bin", &[3u8; 500]);
    let all = discover::discover(&roots, &table);
    let brave = find(&all, "chromium:").clone();
    let items: Vec<Item> = vec![brave.clone(), find(&all, "rule:other").clone()];
    let cache_path = rs_core::cache::path_for(&roots);
    let bytes_of = |r: &scan::Report| r.found.iter().find(|x| x.item.id == brave.id).unwrap().bytes;
    let total = 100 + 200 + 40 + 7;

    // nothing remembered yet: both items are walked, and the cache file is left for the next scan
    let cold = scan::scan_with_cache(items.clone(), BUDGET, Arc::new(NeverOpen), &cache_path);
    assert_eq!(bytes_of(&cold), total);
    assert_eq!((cold.cached_items, cold.walked_items), (0, 2), "a cold scan walks every item");
    assert!(cache_path.is_file(), "the cache file is written after a whole scan");
    let saved = rs_core::cache::SizeCache::load(&cache_path);
    let rec = saved.items.get(&brave.id).expect("the item is remembered");
    assert!(!rec.frns.is_empty() && rec.frns.iter().all(|f| *f != 0), "the folders the walk opened are remembered by FRN");
    assert_eq!(rec.volumes, vec![rs_core::usn::volume_of(&roots.local_app_data)]);

    // nothing touched since: the journal names none of the item's folders, so nothing is opened
    let warm = scan::scan_with_cache(items.clone(), BUDGET, Arc::new(NeverOpen), &cache_path);
    assert_eq!(bytes_of(&warm), total);
    assert_eq!((warm.cached_items, warm.walked_items), (2, 0), "cached={} walked={}", warm.cached_items, warm.walked_items);

    // A file rewritten in place moves no folder's last-write time, which a time check would miss;
    // the journal records the write against the folder it happened in. Give the record a moment.
    let mut rewritten = warm;
    fs::write(f.path(&format!("{BRAVE}/Default/Cache/Cache_Data/a")), [1u8; 400]).unwrap();
    for _ in 0..30 {
        rewritten = scan::scan_with_cache(items.clone(), BUDGET, Arc::new(NeverOpen), &cache_path);
        if rewritten.cached_items < 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(bytes_of(&rewritten), 400 + 200 + 40 + 7, "an in-place rewrite is seen");
    assert_eq!((rewritten.cached_items, rewritten.walked_items), (1, 1), "only the item the journal names is walked again");

    // quiet again, then a file added deep inside is a change in the one folder it landed in
    let quiet = scan::scan_with_cache(items.clone(), BUDGET, Arc::new(NeverOpen), &cache_path);
    assert_eq!(quiet.cached_items, 2);
    f.put(&format!("{BRAVE}/Default/Cache/Cache_Data/c"), &[5u8; 25]);
    let fresh = scan::scan_with_cache(items.clone(), BUDGET, Arc::new(NeverOpen), &cache_path);
    assert_eq!(bytes_of(&fresh), 400 + 25 + 200 + 40 + 7);
    assert_eq!((fresh.cached_items, fresh.walked_items), (1, 1));

    // an item with an age filter is never served from the cache: its totals depend on the clock
    let aged_table = rules::parse(
        "[[rule]]\nid = \"aged\"\ngroup = \"dev\"\ntitle = \"Aged\"\npath = '%LOCALAPPDATA%\\Aged'\nmin_age_days = 7\n",
        &roots,
    )
    .unwrap();
    f.put("LocalAppData/Aged/old.bin", &[9u8; 80]);
    let aged: Vec<Item> = vec![find(&discover::discover(&roots, &aged_table), "rule:aged").clone()];
    let mut cache = rs_core::cache::SizeCache::load(&cache_path);
    let first = scan::scan_cached(aged.clone(), BUDGET, Arc::new(NeverOpen), Some(&mut cache));
    let second = scan::scan_cached(aged, BUDGET, Arc::new(NeverOpen), Some(&mut cache));
    assert_eq!((first.found.len(), first.cached_items, second.cached_items), (1, 0, 0), "the age-filtered item is walked both times");

    // a cache file whose journal position is older than the journal can answer for sends the
    // scan back to walking: nothing is served from a journal that wrapped or was recreated
    let mut c = rs_core::cache::SizeCache::load(&cache_path);
    for cp in c.journals.values_mut() {
        cp.journal_id ^= 0x5555;
    }
    let after_loss = scan::scan_cached(items.clone(), BUDGET, Arc::new(NeverOpen), Some(&mut c));
    assert_eq!((after_loss.cached_items, after_loss.walked_items), (0, 2), "a journal that cannot answer means a whole walk");
}

#[test]
fn a_repeat_sweep_reuses_the_discovered_items_and_walks_the_tree_when_the_journal_names_a_consulted_folder() {
    let f = Fixture::new("usn-discovery");
    brave_fixture(&f);
    let roots = f.roots();
    if rs_core::usn::query(&rs_core::usn::volume_of(&roots.local_app_data)).is_none() {
        eprintln!("no readable change journal on this volume; cached discovery has nothing to ask");
        return;
    }
    f.put("LocalAppData/OtherCache/x.bin", &[3u8; 500]);
    f.put("LocalAppData/IDEs/One/caches/1.bin", &[4u8; 30]);
    let table = rules::parse(
        "[[rule]]\nid = \"other\"\ngroup = \"dev\"\ntitle = \"Other\"\npath = '%LOCALAPPDATA%\\OtherCache'\n\n\
         [[rule]]\nid = \"ides\"\ngroup = \"dev\"\ntitle = \"IDE caches\"\npath = '%LOCALAPPDATA%\\IDEs\\*\\caches'\n",
        &roots,
    )
    .unwrap();
    let cache_path = rs_core::cache::path_for(&roots);
    let sweep = |t: &[rules::Rule]| rs_core::sweep::sweep(&roots, t, BUDGET, Arc::new(NeverOpen), &cache_path);
    let bytes_of = |r: &scan::Report, id: &str| r.found.iter().find(|x| x.item.id == id).map(|x| x.bytes);

    // cold: discovery walks, every item is sized, and the record names the folders it consulted
    let cold = sweep(&table);
    assert!(!cold.discovery_cached, "a cold sweep walks the tree");
    assert!(cold.found.iter().any(|x| x.item.id.starts_with("chromium:")), "the fixture's browser is found");
    let saved = rs_core::cache::SizeCache::load(&cache_path);
    let rec = saved.discovery.as_ref().expect("the discovery record is kept");
    assert!(rec.frns.len() > 5, "the folders it listed and asked about are noted: {}", rec.frns.len());
    assert!(rec.frns.iter().all(|f| *f != 0));
    assert_eq!(rec.volumes, vec![rs_core::usn::volume_of(&roots.local_app_data)]);
    assert!(!rec.found_json.is_empty());
    let fresh_ids: Vec<String> = discover::discover(&roots, &table).into_iter().map(|i| i.id).collect();
    let cold_ids: Vec<String> = cold.found.iter().map(|x| x.item.id.clone()).collect();
    assert_eq!(cold_ids, fresh_ids, "the sweep lists what a plain discovery lists");

    // The cold sweep wrote the cache folder under LocalAppData, which discovery watches, so the
    // next sweep may walk once more; once the sweep's own writes have settled, both halves come
    // straight from the cache.
    let mut warm = sweep(&table);
    for _ in 0..5 {
        if warm.discovery_cached && warm.walked_items == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        warm = sweep(&table);
    }
    assert!(warm.discovery_cached, "the item list is reused without walking the tree");
    assert_eq!(warm.found.len(), cold.found.len());
    assert_eq!(warm.cached_items, warm.found.len(), "every cacheable item comes from the cache");
    assert_eq!(warm.walked_items, 0);

    // A file written inside a cache folder changes no item: the scan walks that one item while
    // discovery stays on its cached list.
    f.put(&format!("{BRAVE}/Default/Cache/Cache_Data/c"), &[5u8; 25]);
    let mut touched = warm;
    for _ in 0..30 {
        touched = sweep(&table);
        if touched.walked_items > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(touched.discovery_cached, "a cache file changing does not make discovery walk");
    assert_eq!(touched.walked_items, 1, "only the item the journal names is walked");
    let brave_bytes = |r: &scan::Report| r.found.iter().find(|x| x.item.id.starts_with("chromium:")).unwrap().bytes;
    assert_eq!(brave_bytes(&touched), 100 + 25 + 200 + 40 + 7);

    // a new Chromium user data folder is a change in a folder discovery listed: the tree is
    // walked again and the new app shows up
    f.put("LocalAppData/NewApp/User Data/Local State", b"state");
    f.put("LocalAppData/NewApp/User Data/Default/Preferences", b"prefs");
    f.put("LocalAppData/NewApp/User Data/Default/Cache/Cache_Data/z", &[7u8; 70]);
    let mut added = touched;
    for _ in 0..30 {
        added = sweep(&table);
        if !added.discovery_cached {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!added.discovery_cached, "a new browser folder makes discovery walk again");
    assert!(added.found.iter().any(|x| x.item.id.starts_with("chromium:") && x.bytes == 70), "the new app is listed: {:?}", added.found.iter().map(|x| (&x.item.id, x.bytes)).collect::<Vec<_>>());

    // a directory a wildcard rule matched is a change under the folder it appeared in
    f.put("LocalAppData/IDEs/Two/caches/2.bin", &[8u8; 45]);
    let mut wild = added;
    for _ in 0..30 {
        wild = sweep(&table);
        if !wild.discovery_cached {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!wild.discovery_cached, "a new folder under a wildcard rule's parent is watched");
    assert_eq!(bytes_of(&wild, "rule:ides"), Some(30 + 45), "the rule now covers both IDE folders");

    // removing the folder drops its item the same way
    fs::remove_dir_all(f.path("LocalAppData/NewApp")).unwrap();
    let mut gone = wild;
    for _ in 0..30 {
        gone = sweep(&table);
        if !gone.discovery_cached {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!gone.discovery_cached, "a removed browser folder makes discovery walk again");
    assert!(!gone.found.iter().any(|x| x.bytes == 70), "the removed app is not listed any more");

    // quiet again, then a different rule table cannot reuse items found for the old one
    let quiet = sweep(&table);
    assert!(quiet.discovery_cached);
    let other = sweep(&[]);
    assert!(!other.discovery_cached, "items found for one rule table are not reused for another");
    assert!(other.found.iter().all(|x| !x.item.id.starts_with("rule:")), "the empty table leaves no rule items");
}

#[test]
fn the_large_file_view_lists_only_big_files_largest_first_and_within_the_limit() {
    let f = Fixture::new("large");
    f.put("Profile/Videos/movie.bin", &[1u8; 500]);
    f.put("Profile/Documents/notes.txt", &[2u8; 120]);
    f.put("Profile/Downloads/installer.exe", &[3u8; 300]);
    f.put("Profile/AppData/deep/cache.bin", &[4u8; 400]);
    let roots = f.roots();
    let report = large::large_files(&roots, 200, Duration::from_secs(30), 2);
    assert!(!report.partial);
    assert_eq!(report.files.len(), 2, "the limit caps the rows");
    assert_eq!(report.files[0].bytes, 500, "largest first");
    assert_eq!(report.files[0].path.file_name().unwrap(), "movie.bin");
    assert_eq!(report.files[1].bytes, 400);
    assert_eq!(report.files[1].path.file_name().unwrap(), "cache.bin");
    assert!(report.folders >= 4, "the walk counted the folders it opened: {}", report.folders);

    let all = large::large_files(&roots, 200, Duration::from_secs(30), 10);
    assert_eq!(all.files.len(), 3, "notes.txt is under the minimum and stays out");
    assert!(all.files.iter().all(|l| l.bytes >= 200));

    let capped = large::large_files(&roots, 200, Duration::from_millis(0), 10);
    assert!(capped.files.is_empty() || capped.partial, "a spent budget either stops or says it stopped early");
}

#[test]
fn the_clean_log_rolls_over_and_the_receipt_survives_the_roll() {
    let f = Fixture::new("log-roll");
    let path = f.path("logs/clean.log");
    fs::create_dir_all(path.parent().unwrap()).unwrap();

    // a log from before receipts existed, grown past the roll size, with one old clean in it
    let mut old = b"2026-12-01T09:00:00Z\tnote\tBrave: freed 111 bytes in 1 files, removed 0 folders, skipped 0\n".to_vec();
    old.resize(rs_core::log::MAX_LOG_BYTES as usize + 1, b'\n');
    fs::write(&path, &old).unwrap();
    assert_eq!(rs_core::log::load_receipt(&path).map(|r| r.freed), Some(111), "a pre-receipt log is added up first");

    // opening past the size rolls the old log aside and starts a fresh one; the total moves into a receipt
    let log = Log::open(&path).unwrap();
    drop(log);
    assert!(fs::metadata(&path).unwrap().len() < 1024, "the fresh log starts small");
    let roll = rs_core::log::rolled(&path);
    assert_eq!(roll, f.path("logs/clean.1.log"));
    assert_eq!(fs::metadata(&roll).unwrap().len(), rs_core::log::MAX_LOG_BYTES + 1, "the old log is kept beside the new one");
    let receipt_file = f.path("logs/clean.receipt");
    assert!(receipt_file.is_file(), "the running receipt has its own small file");
    assert!(fs::metadata(&receipt_file).unwrap().len() < 200);

    // the next clean adds to it and the total is read back from the small file, not the log
    let r = rs_core::log::add_receipt(&path, 89, "2026-12-29T12:00:00Z");
    assert_eq!(r.freed, 200);
    assert_eq!(r.last, "2026-12-29T12:00:00Z");
    let again = rs_core::log::load_receipt(&path).unwrap();
    assert_eq!(again, r);
}

#[test]
fn a_clean_is_not_counted_twice_in_the_receipt() {
    let f = Fixture::new("log-receipt-once");
    let path = f.path("logs/clean.log");
    let mut log = Log::open(&path).unwrap();
    log.note("Brave: freed 1234 bytes in 2 files, removed 0 folders, skipped 0");
    drop(log);
    let r = rs_core::log::add_receipt(&path, 1234, "2026-12-29T12:00:00Z");
    assert_eq!(r.freed, 1234, "the clean's own note in the log is not added a second time");
    assert_eq!(rs_core::log::load_receipt(&path).map(|r| r.freed), Some(1234));
}

#[test]
fn usage_totals_every_folder_orders_children_by_size_and_can_stop_early() {
    let f = Fixture::new("usage");
    f.put("big/deep/a", &[0u8; 1000]);
    f.put("big/deep/b", &[0u8; 500]);
    f.put("big/c", &[0u8; 200]);
    f.put("small/d", &[0u8; 50]);
    f.put("root.txt", &[0u8; 7]);

    let progress = rs_core::usage::Progress::default();
    let cancel = AtomicBool::new(false);
    let u = rs_core::usage::usage(&f.root, BUDGET, &progress, &cancel, None);
    assert!(u.complete);
    // the root holds what its folders and its own file add up to
    assert_eq!(u.root().bytes, 1757);
    assert_eq!((u.root().own, u.root().files), (7, 1));
    // children come back largest first
    let kids = u.children(0);
    let names: Vec<&str> = kids.iter().map(|&i| u.node(i).name.as_str()).collect();
    assert_eq!(names, vec!["big", "small"]);
    let big = &u.nodes[kids[0]];
    assert_eq!((big.bytes, big.own, big.files), (1700, 200, 1));
    let deep = u.children(kids[0])[0];
    assert_eq!((u.node(deep).name.as_str(), u.node(deep).bytes), ("deep", 1500));
    assert_eq!(u.chain(deep).len(), 3, "root, big, deep");
    let (folders, files, bytes) = progress.snapshot();
    assert_eq!((folders, files, bytes), (4, 5, 1757));

    // asking to stop before it starts returns the root alone, marked not complete
    let cancel = AtomicBool::new(true);
    let stopped = rs_core::usage::usage(&f.root, BUDGET, &progress, &cancel, None);
    assert!(!stopped.complete);
    assert_eq!(stopped.children(0).len(), 0);
}

#[test]
fn usage_reuses_the_saved_tree_and_lists_only_what_changed() {
    let f = Fixture::new("usage-cache");
    let tree = f.path("tree");
    fs::create_dir_all(tree.join("a/b")).unwrap();
    let cache = f.path("cache");
    fs::write(tree.join("a/b/one"), vec![0u8; 600]).unwrap();
    fs::write(tree.join("top"), vec![0u8; 40]).unwrap();
    let progress = rs_core::usage::Progress::default();
    let cancel = AtomicBool::new(false);
    let first = rs_core::usage::usage(&tree, BUDGET, &progress, &cancel, Some(&cache));
    assert!(first.complete);
    assert_eq!(first.root().bytes, 640);
    assert!(fs::read_dir(&cache).unwrap().count() >= 1, "the tree is saved");

    // add a file; the next walk must show it
    fs::write(tree.join("a/b/two"), vec![0u8; 360]).unwrap();
    let second = rs_core::usage::usage(&tree, BUDGET, &progress, &cancel, Some(&cache));
    assert!(second.complete);
    assert_eq!(second.root().bytes, 1000);
    let a = second.children(0).iter().copied().find(|&i| second.node(i).name == "a").unwrap();
    assert_eq!(second.node(a).bytes, 960);
    assert_eq!(second.chain(a).len(), 2);
    let b = second.children(a)[0];
    assert_eq!((second.node(b).name.as_str(), second.node(b).bytes), ("b", 960));

    // a corrupt saved tree is ignored; the walk is still right
    for e in fs::read_dir(&cache).unwrap().flatten() {
        fs::write(e.path(), b"junk").unwrap();
    }
    let third = rs_core::usage::usage(&tree, BUDGET, &progress, &cancel, Some(&cache));
    assert!(third.complete);
    assert_eq!(third.root().bytes, 1000);

    // preview while idle: root children in the shared nodes list are gone once settled
    assert!(progress.preview().is_empty());
}

#[test]
fn usage_keeps_the_biggest_files_types_and_what_changed_since_last_scan() {
    let f = Fixture::new("usage-biggest");
    let tree = f.path("tree");
    fs::create_dir_all(tree.join("sub")).unwrap();
    // 260 files of 1..=260 bytes, alternating an upper-case and a lower-case extension
    for i in 1..=260u64 {
        let ext = if i % 2 == 0 { "dat" } else { "LOG" };
        fs::write(tree.join("sub").join(format!("f{i:03}.{ext}")), vec![0u8; i as usize]).unwrap();
    }
    fs::write(tree.join("README"), vec![0u8; 3]).unwrap();
    let progress = rs_core::usage::Progress::default();
    let cancel = AtomicBool::new(false);
    let cache = f.path("cache");
    let u = rs_core::usage::usage(&tree, BUDGET, &progress, &cancel, Some(&cache));
    assert!(u.complete);

    // the largest 200 of the 260 are 260 down to 61 bytes, largest first
    assert_eq!(u.biggest.len(), 200);
    assert_eq!(u.biggest[0], (tree.join("sub").join("f260.dat").to_string_lossy().into_owned(), 260));
    assert_eq!(u.biggest[199].1, 61);
    assert!(u.biggest.windows(2).all(|w| w[0].1 >= w[1].1), "largest first");

    // the extension breakdown adds up to the drive: LOG and dat by parity, README without one
    let sum_odds: u64 = (1..=259u64).step_by(2).sum();
    let sum_evens: u64 = (2..=260u64).step_by(2).sum();
    let typ = |e: &str| u.types.iter().find(|(x, _)| x == e).map(|(_, b)| *b);
    assert_eq!(typ("log"), Some(sum_odds));
    assert_eq!(typ("dat"), Some(sum_evens));
    assert_eq!(typ("(none)"), Some(3));
    assert_eq!(u.types.iter().map(|(_, b)| *b).sum::<u64>(), u.root().bytes);
    assert_eq!(u.root().bytes, sum_odds + sum_evens + 3);

    // a second walk reuses the saved tree, keeps its types and biggest files, and compares
    let again = rs_core::usage::usage(&tree, BUDGET, &progress, &cancel, Some(&cache));
    let last = again.last.clone().expect("the second walk has the first to compare with");
    assert_eq!(last.at, u.scanned_at, "the saved scan carries when it ran");
    assert_eq!(last.total, u.root().bytes);
    assert_eq!(again.root().bytes, u.root().bytes);
    assert_eq!(last.bytes_of("sub"), Some(sum_odds + sum_evens));
    assert_eq!(again.biggest.len(), 200, "the reused tree keeps its largest files");
    assert_eq!(again.biggest[0], u.biggest[0]);
    assert_eq!(again.types, u.types);

    // add a big file: the next walk sees the growth in the total, the folder and the biggest list
    let added = tree.join("sub").join("new.bin");
    fs::write(&added, vec![0u8; 4000]).unwrap();
    let third = rs_core::usage::usage(&tree, BUDGET, &progress, &cancel, Some(&cache));
    let last = third.last.clone().expect("the third walk has the second to compare with");
    assert_eq!(last.total, again.root().bytes);
    assert_eq!(last.bytes_of("sub"), Some(sum_odds + sum_evens));
    let grew = third.root().bytes - last.total;
    assert!(grew >= 4000, "the new file shows as growth, got {grew}");
    assert_eq!(third.biggest[0], (added.to_string_lossy().into_owned(), 4000));
    assert_eq!(third.types.iter().find(|(e, _)| e == "bin").map(|(_, b)| *b), Some(4000));
    assert_eq!(third.types.iter().map(|(_, b)| *b).sum::<u64>(), third.root().bytes);
}

#[test]
fn folder_totals_from_the_file_table_size_a_cache_without_walking_it() {
    let f = Fixture::new("presized");
    brave_fixture(&f);
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let brave = find(&items, "chromium:").clone();
    // the numbers the file table would have given for the browser's folders: made up here, and
    // clearly not what is on disk, so the test tells the two apart
    let mut pre = scan::Presized::new();
    for (i, d) in brave.dirs.iter().enumerate() {
        pre.insert(scan::presize_key(d), (1000 + i as u64, 3));
    }
    let report = scan::scan_gated_pre(items, BUDGET, Arc::new(NeverOpen), None, None, Some(&pre));
    assert_eq!(report.mft_items, 1, "only the browser's folders were in the file table");
    let from_table = report.found.iter().find(|x| x.item.id == brave.id).unwrap();
    assert_eq!(from_table.bytes, (0..brave.dirs.len() as u64).map(|i| 1000 + i).sum::<u64>());
    assert_eq!(from_table.files, 3 * brave.dirs.len() as u64);
    // an item the file table said nothing about is walked and has its real numbers
    let walked = report.found.iter().find(|x| x.item.id != brave.id && x.bytes > 0);
    if let Some(w) = walked {
        assert!(w.bytes < 1000, "walked bytes, not table bytes: {}", w.bytes);
    }
}

#[test]
fn a_cache_with_an_age_rule_is_walked_even_when_the_file_table_covers_it() {
    let f = Fixture::new("presized-filter");
    let old = f.put("LocalAppData/Example/Cache/old.tmp", &[5u8; 60]);
    let _ = old;
    f.put("LocalAppData/Example/Cache/new.tmp", &[6u8; 40]);
    let roots = f.roots();
    let table = rules::parse(
        "[[rule]]\nid = \"example\"\ngroup = \"windows\"\ntitle = \"Example temp\"\npath = '%LOCALAPPDATA%\\Example\\Cache'\nchecked = true\nmin_age_days = 7\n",
        &roots,
    )
    .unwrap();
    let items = discover::discover(&roots, &table);
    let mut pre = scan::Presized::new();
    for it in &items {
        for d in &it.dirs {
            pre.insert(scan::presize_key(d), (999_999, 99));
        }
    }
    let report = scan::scan_gated_pre(items.clone(), BUDGET, Arc::new(NeverOpen), None, None, Some(&pre));
    assert_eq!(report.mft_items, 0, "the age rule needs each file, so the item must be walked");
    let found = report.found.iter().find(|x| x.item.id == "rule:example").unwrap();
    assert!(found.bytes <= 100 && found.files <= 2, "walked numbers: {} bytes, {} files", found.bytes, found.files);
    assert!(!items.is_empty());
}

#[test]
fn the_scan_counts_the_caches_it_was_given_and_every_finished_one_once() {
    let f = Fixture::new("progress");
    brave_fixture(&f);
    let roots = f.roots();
    let items = discover::discover(&roots, &[]);
    let n = items.len();
    let progress = scan::ScanProgress::default();
    let report = scan::scan_gated_tracked(items, BUDGET, Arc::new(NeverOpen), None, None, None, Some(&progress));
    assert_eq!(progress.total_items.load(Ordering::Relaxed), n);
    // the fixture is small enough for the whole scan to finish, so every item is counted, and
    // the count agrees with the items that came back
    assert!(!report.partial);
    assert_eq!(progress.done_items.load(Ordering::Relaxed), n);
    assert!(!report.found.is_empty());
}

#[test]
fn the_large_file_walk_counts_folders_while_it_runs_and_ends_on_its_own_total() {
    let f = Fixture::new("large-live");
    f.put("Profile/a/one.bin", &[1u8; 2048]);
    f.put("Profile/a/b/two.bin", &[2u8; 4096]);
    let roots = f.roots();
    let live = std::sync::atomic::AtomicU64::new(0);
    let report = large::large_files_tracked(&roots, 1000, BUDGET, 10, Some(&live));
    assert_eq!(live.load(std::sync::atomic::Ordering::Relaxed), report.folders);
    assert!(report.folders >= 3, "home and the two folders under it: {}", report.folders);
    assert_eq!(report.files.len(), 2);
}
