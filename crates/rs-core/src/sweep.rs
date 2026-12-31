//! One sweep of the program or the window: finding the caches, then sizing them, on one cache
//! file.
//!
//! A repeat sweep reads the NTFS change journals once, before anything is walked, and hands the
//! same answer to both halves. Discovery's walk is skipped while no record since the saved
//! checkpoint put a folder into, or took one out of, a folder it listed, and its items are then
//! derived from the kept skeleton again; each cache's numbers are reused when the journal names
//! none of its folders. The checkpoint saved at the end is the one read at the start, so a change
//! made while a sweep runs is read again by the next one instead of being missed.
//!
//! `RUSTYSWEEP_NO_CACHE=1` turns the cache off for an A/B in one build.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::cache::{self, SizeCache};
use crate::discover;
use crate::rules::Rule;
use crate::scan::{self, OpenProbe, Report};
use crate::usn::{self, Gate};
use crate::Roots;

/// Finds the caches and sizes them, reusing what the last sweep found and counted while the
/// change journals say nothing changed.
pub fn sweep(roots: &Roots, table: &[Rule], budget: Duration, probe: Arc<dyn OpenProbe>, cache_path: &Path) -> Report {
    sweep_with(roots, table, budget, probe, cache_path, None)
}

/// The same sweep, with folder totals the volume's file table already gave (the administrator
/// fast scan) handed to the sizing half; items they do not cover are walked as in [`sweep`].
pub fn sweep_with(
    roots: &Roots,
    table: &[Rule],
    budget: Duration,
    probe: Arc<dyn OpenProbe>,
    cache_path: &Path,
    presized: Option<&scan::Presized>,
) -> Report {
    sweep_tracked(roots, table, budget, probe, cache_path, presized, None)
}

/// Like [`sweep_with`], and keeps `progress` up to date while the caches are sized (see
/// [`scan::ScanProgress`]): the items the sizing half was given and how many are finished.
pub fn sweep_tracked(
    roots: &Roots,
    table: &[Rule],
    budget: Duration,
    probe: Arc<dyn OpenProbe>,
    cache_path: &Path,
    presized: Option<&scan::Presized>,
    progress: Option<&scan::ScanProgress>,
) -> Report {
    let timing = std::env::var_os("RUSTYSWEEP_TIMING").is_some();
    if !cache::enabled() {
        let t0 = Instant::now();
        let items = discover::discover(roots, table);
        if timing {
            eprintln!("discover: {} ms, {} items", t0.elapsed().as_millis(), items.len());
        }
        return scan::scan_gated_tracked(items, budget, probe, None, None, presized, progress);
    }
    let mut cache = SizeCache::load(cache_path);
    // every volume the roots name: whatever discovery or a rule may find lives on one of them
    let mut volumes: Vec<String> = roots.drives.iter().map(|d| usn::volume_of(d)).collect();
    for p in [&roots.local_app_data, &roots.app_data, &roots.user_profile, &roots.system_drive] {
        volumes.push(usn::volume_of(p));
    }
    if let Some(d) = &roots.one_drive {
        volumes.push(usn::volume_of(d));
    }
    volumes.retain(|v| !v.is_empty());
    let gate = Gate::capture(Some(&cache), &volumes);
    let found = discover::discover_cached(roots, table, &gate, &mut cache);
    let t1 = Instant::now();
    let mut report = scan::scan_gated_tracked(found.items, budget, probe, Some(&mut cache), Some(&gate), presized, progress);
    if timing {
        eprintln!(
            "scan: {} ms, {} items, partial={}, items from cache={}, walked={}, from file table={}",
            t1.elapsed().as_millis(),
            report.found.len(),
            report.partial,
            report.cached_items,
            report.walked_items,
            report.mft_items
        );
    }
    report.discovery_cached = found.from_cache;
    if !report.partial {
        // a cache file that cannot be written is not a sweep failure
        let _ = cache.save(cache_path);
    }
    report
}
