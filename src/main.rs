//! RustySweep, the disk cleaner add-on of rustyfiles: the window, and on the command line
//! `--scan`, `--version` and `--uninstall` (which rustyfiles runs when the add-on is removed).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod glass;
mod i18n;
mod look;
mod palette;

use std::sync::Arc;
use std::time::Duration;

use rs_core::scan::{self, RealProbe};
use rs_core::{discover, rules, Group, Roots};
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
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return;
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
        "RustySweep {} - the disk cleaner add-on of rustyfiles

  rustysweep                   open the window
  rustysweep --scan [--json]   show what can be freed, without deleting anything
                               (--budget <seconds> caps the scan; the default is 30)
  rustysweep --version         print the version
  rustysweep --uninstall       remove RustySweep's settings and log (nothing else was changed)",
        rs_core::VERSION
    );
}

/// `--budget N` in seconds, else [`SCAN_BUDGET`].
fn budget_from(args: &[String]) -> Duration {
    args.iter().position(|a| a == "--budget").and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<u64>().ok()).map(Duration::from_secs).unwrap_or(SCAN_BUDGET)
}

fn uninstall() {
    let env = |k: &str| std::env::var_os(k).map(std::path::PathBuf::from).filter(|p| !p.as_os_str().is_empty());
    // Settings live in %APPDATA%\rustysweep and the log in %LOCALAPPDATA%\rustysweep. Those are the
    // only places RustySweep writes besides the caches the user asked it to clean.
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
    let t0 = std::time::Instant::now();
    // a cache set to "never clean this" in the window is not counted here either
    let settings = rs_core::settings::Settings::load(&settings_path(&roots));
    let items: Vec<_> = discover::discover(&roots, &table).into_iter().filter(|it| !settings.is_excluded(&it.id)).collect();
    if timing {
        eprintln!("discover: {} ms, {} items", t0.elapsed().as_millis(), items.len());
    }
    let t1 = std::time::Instant::now();
    let report = scan::scan_with_cache(items, budget, Arc::new(RealProbe), &rs_core::cache::path_for(&roots));
    if timing {
        eprintln!(
            "scan: {} ms, {} items, partial={}, folders from cache={}, listed={}",
            t1.elapsed().as_millis(),
            report.found.len(),
            report.partial,
            report.cached_dirs,
            report.listed_dirs
        );
    }
    if json_out {
        print_json(&report);
    } else {
        print_table(&report);
    }
    0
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
