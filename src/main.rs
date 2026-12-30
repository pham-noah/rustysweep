//! RustySweep, the disk cleaner add-on of rustyfiles: the window, and on the command line
//! `--scan`, `--clean`, `--version` and `--uninstall` (which rustyfiles runs when the add-on is
//! removed).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod glass;
mod i18n;
mod icons;
mod look;
mod palette;

use std::sync::Arc;
use std::time::Duration;

use rs_core::scan::{self, RealProbe};
use rs_core::{rules, Group, Roots};
use serde_json::json;

const SCAN_BUDGET: Duration = Duration::from_secs(30);


/// A minimal logger for the glass engine's statistics (`RUSTYFILES_GLASS_STATS=1`, written to
/// `ui.log` beside the clean log): the window is a windows-subsystem binary, so there is no
/// console to watch, and `RUSTYSWEEP_LOG=1` is what turns it on.
struct SweepLog;

impl log::Log for SweepLog {
    fn enabled(&self, meta: &log::Metadata) -> bool {
        meta.level() <= log::Level::Info
    }
    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        use std::io::Write as _;
        let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let path = base.join(rs_core::ID).join("ui.log");
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{}", record.args());
        }
    }
    fn flush(&self) {}
}

static SWEEP_LOG: SweepLog = SweepLog;

/// Installs [`SweepLog`] when the environment asks for it.
fn init_log() {
    let asked = std::env::var_os("RUSTYSWEEP_LOG").is_some() || std::env::var("RUSTYFILES_GLASS_STATS").is_ok_and(|v| v == "1");
    if asked && log::set_logger(&SWEEP_LOG).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

fn main() {
    init_log();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Unknown arguments are ignored on purpose: a later rustyfiles may hand an add-on more than it
    // knows today (`--theme`, `--lang`, `--parent` and others arrive this way).
    if args.iter().any(|a| a == "--version") {
        println!("{} {}", rs_core::ID, rs_core::VERSION);
        return;
    }
    if args.iter().any(|a| a == "--uninstall") {
        uninstall();
        return;
    }
    if args.iter().any(|a| a == "--scan") {
        let json_out = args.iter().any(|a| a == "--json");
        let budget = budget_from(&args);
        std::process::exit(run_scan(json_out, budget));
    }
    if args.iter().any(|a| a == "--clean") {
        let json_out = args.iter().any(|a| a == "--json");
        let budget = budget_from(&args);
        std::process::exit(run_clean(json_out, budget));
    }
    if args.iter().any(|a| a == "--usage-mft") {
        let root = flag_value(&args, "--usage-mft").unwrap_or_default();
        let out = args.iter().position(|a| a == "--usage-mft").and_then(|i| args.get(i + 2)).cloned().unwrap_or_default();
        std::process::exit(run_usage_mft(&root, &out, budget_from(&args)));
    }
    if args.iter().any(|a| a == "--usage") {
        let path = flag_value(&args, "--usage").unwrap_or_else(|| ".".into());
        let depth = args.iter().position(|a| a == "--depth").and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<usize>().ok()).unwrap_or(2);
        std::process::exit(run_usage(&path, depth, budget_from(&args), args.iter().any(|a| a == "--json")));
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return;
    }
    if let Some(what) = flag_value(&args, "--schedule") {
        std::process::exit(run_schedule(&what));
    }
    // no command line action: the window. rustyfiles starts add-ons with `--theme <mode> --lang <code>`.
    app::run(flag_value(&args, "--theme"), flag_value(&args, "--lang"));
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned().filter(|v| !v.is_empty())
}

/// The remembered exclusions: `%APPDATA%\rustysweep\settings.json`.
fn settings_path(roots: &Roots) -> std::path::PathBuf {
    roots.app_data.join(rs_core::ID).join("settings.json")
}

fn print_help() {
    println!(
        "RustySweep {} - a disk cleaner for Windows

  rustysweep                   open the window
  rustysweep --scan [--json]   show what can be freed, without deleting anything
                               (--budget <seconds> caps the scan; the default is 30)
  rustysweep --clean [--json]  free what --scan marks [x]: running programs and caches set
                               to never clean stay untouched, and every delete goes to clean.log
  rustysweep --schedule on     turn the weekly clean on (Sundays at noon); off turns it off
  rustysweep --usage <folder>  folder sizes under a folder, largest first, read-only
                               (--depth N limits the printed tree, default 2; --json for scripts)
                               and status prints whether it is on
  rustysweep --version         print the version
  rustysweep --uninstall       remove RustySweep's settings, log, weekly task and Start with
                               Windows entry (nothing else was changed)",
        rs_core::VERSION
    );
}

/// `--budget N` in seconds, else [`SCAN_BUDGET`].
/// `--usage-mft <folder> <out>`: the administrator fast scan. Reads the volume's Master File
/// Table (needs an administrator; Windows grants it through the UAC prompt the window raises)
/// and writes the folder tree to `out`, a file the window already created and keeps open. Exit 0
/// on success, 3 when the fast path is unavailable or `out` is not an ordinary file, so the
/// caller falls back to the ordinary walk. Read-only: nothing is written to the volume.
fn run_usage_mft(root: &str, out: &str, budget: Duration) -> i32 {
    let root = std::path::PathBuf::from(root);
    if out.is_empty() {
        return 3;
    }
    let progress = rs_core::usage::Progress::default();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let Some(tree) = rs_core::mft::usage_from_mft(&root, budget, &progress, &cancel) else {
        return 3;
    };
    match rs_core::usage::write_tree(std::path::Path::new(out), &root, &tree) {
        Ok(()) => 0,
        Err(_) => 3,
    }
}

/// `--usage <folder>`: every folder's size under the folder, largest first. Read-only; links
/// are never followed. `depth` limits how deep the printed tree goes (0 prints the total alone).
fn run_usage(root: &str, depth: usize, budget: Duration, json_out: bool) -> i32 {
    let root = std::path::PathBuf::from(root);
    if !root.is_dir() {
        eprintln!("rustysweep: --usage needs a folder, and {} is not one", root.display());
        return 2;
    }
    let progress = rs_core::usage::Progress::default();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let started = std::time::Instant::now();
    let cache_dir = rs_core::Roots::from_env().local_app_data.join(rs_core::ID);
    let u = rs_core::usage::usage(&root, budget, &progress, &cancel, Some(&cache_dir));
    let secs = started.elapsed().as_secs_f32();
    if json_out {
        let mut doc = usage_json(&u, 0, depth);
        doc["types"] = json!(u.types.iter().map(|(ext, bytes)| json!({ "extension": ext, "bytes": bytes })).collect::<Vec<_>>());
        doc["biggest"] = json!(u.biggest.iter().map(|(path, bytes)| json!({ "path": path, "bytes": bytes })).collect::<Vec<_>>());
        doc["scanned_at"] = json!(u.scanned_at);
        if let Some(last) = &u.last {
            doc["last_scan"] = json!({
                "at": last.at,
                "total": last.total,
                "top": last.top.iter().map(|(name, bytes)| json!({ "name": name, "bytes": bytes })).collect::<Vec<_>>(),
            });
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap_or_default());
    } else {
        usage_print(&u, 0, depth, 0);
        print_usage_extra(&u);
        let (folders, files, _) = progress.snapshot();
        let tail = if u.complete { "" } else { " (stopped early)" };
        println!("\n{} in {} folders, {} files, read in {:.1} s{}", human(u.root().bytes), folders, files, secs, tail);
    }
    0
}

/// Under the folder tree: bytes per file type, the biggest files, and how the drive changed
/// since the scan saved before this one.
fn print_usage_extra(u: &rs_core::usage::Usage) {
    if !u.types.is_empty() {
        println!("\nFile types:");
        for (ext, bytes) in u.types.iter().take(12) {
            println!("  {:<12} {}", ext, human(*bytes));
        }
    }
    if !u.biggest.is_empty() {
        println!("\nBiggest files:");
        for (path, bytes) in u.biggest.iter().take(12) {
            println!("  {:>10}  {}", human(*bytes), path);
        }
    }
    if let Some(last) = &u.last {
        let delta = u.root().bytes as i128 - last.total as i128;
        let change = if delta == 0 {
            "no change".to_string()
        } else {
            format!("{}{}", if delta > 0 { "+" } else { "-" }, human(delta.unsigned_abs() as u64))
        };
        println!("\nSince the last scan ({}): {change}", rs_core::log::date_of(last.at));
    }
}

fn usage_print(u: &rs_core::usage::Usage, node: usize, depth: usize, indent: usize) {
    let n = u.node(node);
    println!("{}{}\t{}", "  ".repeat(indent), n.name, human(n.bytes));
    if depth > 0 {
        for &child in u.children(node) {
            usage_print(u, child, depth - 1, indent + 1);
        }
    }
}

fn usage_json(u: &rs_core::usage::Usage, node: usize, depth: usize) -> serde_json::Value {
    let n = u.node(node);
    let mut obj = json!({ "name": n.name, "bytes": n.bytes, "own": n.own, "files": n.files });
    if depth > 0 {
        let kids: Vec<serde_json::Value> = u.children(node).iter().map(|&c| usage_json(u, c, depth - 1)).collect();
        obj["children"] = json!(kids);
    }
    obj
}

fn budget_from(args: &[String]) -> Duration {
    args.iter().position(|a| a == "--budget").and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<u64>().ok()).map(Duration::from_secs).unwrap_or(SCAN_BUDGET)
}

fn uninstall() {
    let env = |k: &str| std::env::var_os(k).map(std::path::PathBuf::from).filter(|p| !p.as_os_str().is_empty());
    // Settings live in %APPDATA%\rustysweep and the log in %LOCALAPPDATA%\rustysweep. Those are the
    // only places RustySweep writes besides the caches the user asked it to clean and, when they
    // were switched on, the weekly clean task and the Start with Windows entry.
    let _ = rs_core::schedule::disable();
    rs_core::autostart::disable();
    if let Some(d) = env("APPDATA") {
        let _ = std::fs::remove_dir_all(d.join(rs_core::ID));
    }
    if let Some(d) = env("LOCALAPPDATA") {
        let _ = std::fs::remove_dir_all(d.join(rs_core::ID));
    }
    println!("RustySweep settings and log removed.");
}

fn run_scan(json_out: bool, budget: Duration) -> i32 {
    let roots = Roots::from_env();
    let table = match rules::embedded(&roots) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("rustysweep: {e}");
            return 2;
        }
    };
    let timing = std::env::var_os("RUSTYSWEEP_TIMING").is_some();
    // a cache set to "never clean this" in the window is not shown here either: the sweep sizes
    // everything it finds and the excluded ones are dropped from the report
    let settings = rs_core::settings::Settings::load(&settings_path(&roots));
    let mut report = rs_core::sweep::sweep(&roots, &table, budget, Arc::new(RealProbe), &rs_core::cache::path_for(&roots));
    report.found.retain(|f| !settings.is_excluded(&f.item.id));
    if timing {
        eprintln!(
            "sweep: {} items, partial={}, discovery from cache={}, items from cache={}, walked={}",
            report.found.len(),
            report.partial,
            report.discovery_cached,
            report.cached_items,
            report.walked_items
        );
    }
    if json_out {
        print_json(&report);
    } else {
        print_table(&report);
    }
    0
}

/// `--schedule on|off|status`: the same Task Scheduler weekly clean the window's switch uses.
fn run_schedule(what: &str) -> i32 {
    match what {
        "on" => match std::env::current_exe().map_err(|_| "Could not find where RustySweep is installed.".to_string()).and_then(|exe| {
            let path = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(rs_core::ID).join("settings.json");
            let s = rs_core::settings::Settings::load(&path);
            rs_core::schedule::enable_at(&exe, s.schedule_day.unwrap_or(7).clamp(1, 7), s.schedule_hour.unwrap_or(12).min(23))
        }) {
            Ok(()) => {
                println!("The weekly clean is on: every Sunday at noon.");
                0
            }
            Err(e) => {
                eprintln!("rustysweep: {e}");
                1
            }
        },
        "off" => match rs_core::schedule::disable() {
            Ok(()) => {
                println!("The weekly clean is off.");
                0
            }
            Err(e) => {
                eprintln!("rustysweep: {e}");
                1
            }
        },
        "status" => {
            if rs_core::schedule::installed() {
                println!("The weekly clean is on.");
            } else {
                println!("The weekly clean is off.");
            }
            0
        }
        other => {
            eprintln!("rustysweep: --schedule takes on, off or status, not {other}");
            2
        }
    }
}

/// `--clean`: frees what `--scan` marks [x] (the rules' recommended caches), leaving running
/// programs and caches set to never clean alone, and writes the same clean log the window does.
fn run_clean(json_out: bool, budget: Duration) -> i32 {
    let roots = Roots::from_env();
    let table = match rules::embedded(&roots) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("rustysweep: {e}");
            return 2;
        }
    };
    let settings = rs_core::settings::Settings::load(&settings_path(&roots));
    let report = rs_core::sweep::sweep(&roots, &table, budget, Arc::new(RealProbe), &rs_core::cache::path_for(&roots));
    let ticked: std::collections::HashSet<String> = report.found.iter().filter(|f| f.item.checked).map(|f| f.item.id.clone()).collect();
    let founds = rs_core::settings::cleanable(&report.found, &ticked, &settings);
    let log_path = roots.local_app_data.join(rs_core::ID).join("clean.log");
    let mut file_log = rs_core::log::Log::open(&log_path).ok();
    let mut freed = 0u64;
    let mut removed_files = 0u64;
    let mut removed_dirs = 0u64;
    let mut skipped = 0usize;
    let mut refused: Vec<String> = Vec::new();
    let mut items = Vec::new();
    for f in &founds {
        let out = rs_core::clean::clean(f, &roots, &RealProbe, file_log.as_mut());
        freed += out.freed;
        removed_files += out.removed_files;
        removed_dirs += out.removed_dirs;
        skipped += out.skipped.len();
        if let Some(r) = &out.refused {
            refused.push(r.clone());
        }
        items.push(json!({
            "id": f.item.id,
            "title": f.item.title,
            "freed": out.freed,
            "removed_files": out.removed_files,
            "removed_dirs": out.removed_dirs,
            "skipped": out.skipped.len(),
            "refused": out.refused,
        }));
        if !json_out {
            println!("  {:<36} {:>10}  {:>8} files freed", f.item.title, human(out.freed), out.removed_files);
        }
    }
    if json_out {
        let doc = json!({
            "version": rs_core::VERSION,
            "freed": freed,
            "removed_files": removed_files,
            "removed_dirs": removed_dirs,
            "skipped": skipped,
            "refused": refused,
            "items": items,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap_or_default());
    } else if founds.is_empty() {
        println!("Nothing to clean.");
    } else {
        println!("\nFreed {} in {} files.", human(freed), removed_files);
    }
    drop(file_log);
    rs_core::log::add_receipt(&log_path, freed, &rs_core::log::timestamp());
    if settings.notify && !json_out {
        show_summary(freed, removed_files);
    }
    0
}

/// The weekly clean summary box, shown only when the window's Weekly clean summary switch is on.
fn show_summary(freed: u64, files: u64) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
        let text = format!("RustySweep freed {} in {} files.", human(freed), files);
        let title: Vec<u16> = "RustySweep".encode_utf16().chain(std::iter::once(0)).collect();
        let body: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            MessageBoxW(std::ptr::null_mut(), body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
        }
    }
    #[cfg(not(windows))]
    let _ = (freed, files);
}

fn print_table(report: &scan::Report) {
    let mut total_bytes = 0u64;
    let mut total_files = 0u64;
    for group in Group::ALL {
        let members: Vec<&scan::Found> = report.found.iter().filter(|f| f.item.group == group).collect();
        if members.is_empty() {
            continue;
        }
        println!("\n{}", group.title());
        for f in members {
            let mark = if f.item.checked { 'x' } else { ' ' };
            let mut line = format!("  [{mark}] {:<36} {:>10}  {:>8} files", f.item.title, human(f.bytes), f.files);
            if let Some(why) = f.running {
                line.push_str(&format!("  (in use: {why}; skipped)"));
            }
            println!("{line}");
            total_bytes += f.bytes;
            total_files += f.files;
        }
    }
    if report.found.is_empty() {
        println!("Nothing to clean was found.");
    } else {
        println!("\nTotal: {} in {} files{}", human(total_bytes), total_files, if report.partial { " (partial scan: the time budget ran out)" } else { "" });
    }
}

fn print_json(report: &scan::Report) {
    let mut total_bytes = 0u64;
    let mut total_files = 0u64;
    let mut groups = Vec::new();
    for group in Group::ALL {
        let members: Vec<_> = report
            .found
            .iter()
            .filter(|f| f.item.group == group)
            .map(|f| {
                total_bytes += f.bytes;
                total_files += f.files;
                json!({
                    "id": f.item.id,
                    "title": f.item.title,
                    "bytes": f.bytes,
                    "files": f.files,
                    "checked": f.item.checked,
                    "running": f.running,
                    "dirs": f.dirs.iter().map(|d| d.dir.display().to_string()).collect::<Vec<_>>(),
                })
            })
            .collect();
        if !members.is_empty() {
            groups.push(json!({ "group": group.id(), "title": group.title(), "items": members }));
        }
    }
    let doc = json!({
        "version": rs_core::VERSION,
        "partial": report.partial,
        "total_bytes": total_bytes,
        "total_files": total_files,
        "groups": groups,
    });
    println!("{}", serde_json::to_string_pretty(&doc).unwrap_or_default());
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["bytes", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 { format!("{bytes} bytes") } else { format!("{v:.1} {}", UNITS[i]) }
}
