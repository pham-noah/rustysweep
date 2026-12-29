//! What the machine is doing with its memory, read without asking for administrator rights: the
//! machine-wide totals Windows keeps, and what each running program has asked for.
//!
//! Nothing here changes anything. Trimming a working set or purging the standby list was
//! measured and left out on purpose: pages it "frees" move to the standby list or the pagefile
//! and are faulted straight back in, so the only lasting effect is slower programs.

use std::collections::{HashMap, HashSet};

/// The machine-wide picture, in bytes. `in_use + cached + free == total`, always.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub total: u64,
    /// Physical memory not available to anything else right now.
    pub in_use: u64,
    /// Standby and modified pages: files already read and kept in RAM, which Windows drops as
    /// soon as something asks for the room.
    pub cached: u64,
    /// Truly unused.
    pub free: u64,
    /// Committed memory over all programs, against the limit (RAM plus the page file).
    pub commit: u64,
    pub commit_limit: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
    pub processes: u32,
    pub threads: u32,
    pub handles: u32,
}

/// One running program. `private` is what it has asked for and keeps committed, including what
/// Windows has paged out; `working_set` is how much of that is in RAM at this moment. Private
/// bytes is the number to compare over time: a working set moves with every click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    /// The full path of the program's exe when Windows let us read it, so its icon can be shown.
    pub path: String,
    pub private: u64,
    pub working_set: u64,
}

/// A program up by enough to point at: at least [`GROW_BYTES`] and a quarter of where it started,
/// measured from when the page was opened, and still near its high so a program that grew during
/// a build and let go again is not named.
const GROW_BYTES: u64 = 64 * 1024 * 1024;
const GROW_SHARE: u64 = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Growth {
    pub pid: u32,
    pub name: String,
    pub from: u64,
    pub to: u64,
}

#[derive(Clone, Copy)]
struct Seen {
    from: u64,
    high: u64,
}

/// Watches programs from the moment a page opens: which ones keep asking for more memory while
/// the page stays open. A program first seen after the opening sample, or seen again under a new
/// name at the same pid (the pid was reused by something else), starts a fresh baseline instead
/// of counting its whole size as a jump.
#[derive(Default)]
pub struct Watch {
    seen: HashMap<(u32, String), Seen>,
}

impl Watch {
    /// Starts the watch from this sample. Every program in it is where it started.
    pub fn new(sample: &[Proc]) -> Watch {
        let mut w = Watch::default();
        w.observe(sample);
        w
    }

    /// Adds a sample and returns the programs that have grown since the opening one, biggest
    /// growth first.
    pub fn observe(&mut self, sample: &[Proc]) -> Vec<Growth> {
        let mut grown = Vec::new();
        for p in sample {
            let key = (p.pid, p.name.clone());
            match self.seen.get_mut(&key) {
                Some(s) => {
                    if p.private > s.high {
                        s.high = p.private;
                    }
                    let grew = p.private.saturating_sub(s.from);
                    let still_up = p.private * 10 >= s.high * 9;
                    if grew >= GROW_BYTES && grew >= s.from / GROW_SHARE && still_up {
                        grown.push(Growth { pid: p.pid, name: p.name.clone(), from: s.from, to: p.private });
                    }
                }
                None => {
                    self.seen.insert(key, Seen { from: p.private, high: p.private });
                }
            }
        }
        // forget programs that have ended so a long-open page does not keep them forever
        let live: HashSet<(u32, String)> = sample.iter().map(|p| (p.pid, p.name.clone())).collect();
        self.seen.retain(|k, _| live.contains(k));
        grown.sort_by_key(|g| std::cmp::Reverse(g.to - g.from));
        grown
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::mem::size_of;

    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::ProcessStatus::{
        GetPerformanceInfo, K32EnumProcesses, K32GetModuleBaseNameW, K32GetProcessMemoryInfo, PERFORMANCE_INFORMATION, PROCESS_MEMORY_COUNTERS,
        PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};

    pub fn memory() -> Memory {
        unsafe {
            let mut pi: PERFORMANCE_INFORMATION = std::mem::zeroed();
            pi.cb = size_of::<PERFORMANCE_INFORMATION>() as u32;
            if GetPerformanceInfo(&mut pi, pi.cb) == 0 {
                return Memory::default();
            }
            let page = pi.PageSize as u64;
            let total = pi.PhysicalTotal as u64 * page;
            let available = pi.PhysicalAvailable as u64 * page;
            let cached = (pi.SystemCache as u64 * page).min(available);
            Memory {
                total,
                in_use: total.saturating_sub(available),
                cached,
                free: available - cached,
                commit: pi.CommitTotal as u64 * page,
                commit_limit: pi.CommitLimit as u64 * page,
                paged_pool: pi.KernelPaged as u64 * page,
                nonpaged_pool: pi.KernelNonpaged as u64 * page,
                processes: pi.ProcessCount,
                threads: pi.ThreadCount,
                handles: pi.HandleCount,
            }
        }
    }

    pub fn processes() -> Vec<Proc> {
        // the buffer can be one process short when something starts mid-call: double it and ask again
        let mut cap = 2048usize;
        let pids: Vec<u32> = loop {
            let mut buf = vec![0u32; cap];
            let mut needed = 0u32;
            let ok = unsafe { K32EnumProcesses(buf.as_mut_ptr(), (cap * size_of::<u32>()) as u32, &mut needed) };
            if ok == 0 {
                return Vec::new();
            }
            let found = needed as usize / size_of::<u32>();
            if found < cap || cap >= 1 << 16 {
                break buf[..found.min(cap)].to_vec();
            }
            cap *= 2;
        };
        let mut out = Vec::with_capacity(pids.len());
        for pid in pids {
            if pid == 0 {
                continue;
            }
            let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if h.is_null() {
                continue;
            }
            let mut pmc: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
            pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let ok = unsafe {
                K32GetProcessMemoryInfo(h, &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS, size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32)
            };
            // the full image path only needs the limited query, so it names far more programs than
            // the module name does; the module name is the fallback when even that is refused
            let mut path = [0u16; 1024];
            let mut plen = path.len() as u32;
            let named = unsafe { QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut plen) };
            let mut full = String::new();
            let name = if named != 0 && plen > 0 {
                full = String::from_utf16_lossy(&path[..plen as usize]);
                full.rsplit('\\').next().unwrap_or(&full).to_string()
            } else {
                let mut buf = [0u16; 260];
                let n = unsafe { K32GetModuleBaseNameW(h, std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) };
                if n > 0 { String::from_utf16_lossy(&buf[..n as usize]) } else { format!("pid {pid}") }
            };
            unsafe { CloseHandle(h) };
            if ok == 0 {
                continue;
            }
            out.push(Proc { pid, name, path: full, private: pmc.PrivateUsage as u64, working_set: pmc.WorkingSetSize as u64 });
        }
        out
    }
}

/// The whole-machine picture. Zeroes where the platform keeps no such numbers.
pub fn memory() -> Memory {
    #[cfg(windows)]
    {
        win::memory()
    }
    #[cfg(not(windows))]
    {
        Memory::default()
    }
}

/// Every running program this account is allowed to ask about. Programs that belong to another
/// account or to Windows itself and refuse the query are simply left out.
pub fn processes() -> Vec<Proc> {
    #[cfg(windows)]
    {
        win::processes()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    fn p(pid: u32, name: &str, private: u64) -> Proc {
        Proc { pid, name: name.to_string(), path: String::new(), private, working_set: private / 2 }
    }

    #[test]
    fn a_program_that_keeps_growing_shows_up_and_one_that_lets_go_does_not() {
        let mut w = Watch::new(&[p(10, "browser.exe", 300 * MB), p(20, "build.exe", 600 * MB)]);
        assert!(w.observe(&[p(10, "browser.exe", 320 * MB), p(20, "build.exe", 660 * MB)]).is_empty(), "growth under the threshold is not named");
        let grown = w.observe(&[p(10, "browser.exe", 420 * MB), p(20, "build.exe", 900 * MB)]);
        assert_eq!(grown.len(), 2);
        assert_eq!(grown[0].name, "build.exe", "the biggest growth comes first");
        assert_eq!((grown[0].from, grown[0].to), (600 * MB, 900 * MB));
        assert_eq!(growth_of(&grown, "browser.exe"), Some((300 * MB, 420 * MB)));
        // build.exe has finished and let go: it is not pointed at any more
        let after = w.observe(&[p(10, "browser.exe", 420 * MB), p(20, "build.exe", 700 * MB)]);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].name, "browser.exe");
    }

    fn growth_of(g: &[Growth], name: &str) -> Option<(u64, u64)> {
        g.iter().find(|x| x.name == name).map(|x| (x.from, x.to))
    }

    #[test]
    fn a_small_program_has_to_grow_a_quarter_as_well_as_sixty_four_megabytes() {
        // 30 MB up to 80 MB is 2.7x but under 64 MB: not named yet; 30 up to 120 is
        let mut w = Watch::new(&[p(5, "small.exe", 30 * MB)]);
        assert!(w.observe(&[p(5, "small.exe", 80 * MB)]).is_empty());
        assert_eq!(w.observe(&[p(5, "small.exe", 120 * MB)]).len(), 1);
        // 80 MB up by 90 MB clears both bars
        let mut w = Watch::new(&[p(6, "mid.exe", 80 * MB)]);
        assert_eq!(w.observe(&[p(6, "mid.exe", 170 * MB)]).len(), 1);
        // 1 GB up by 100 MB is only a tenth: a cache filling up is not a leak
        let mut w = Watch::new(&[p(7, "cache.exe", 1000 * MB)]);
        assert!(w.observe(&[p(7, "cache.exe", 1100 * MB)]).is_empty());
    }

    #[test]
    fn a_program_started_later_or_under_a_reused_pid_starts_from_its_own_size() {
        let mut w = Watch::new(&[p(30, "far.exe", 100 * MB)]);
        // far.exe ended and something else got its pid, already large
        let fresh = w.observe(&[p(30, "other.exe", 900 * MB)]);
        assert!(fresh.is_empty(), "a reused pid is a new program, not a jump");
        let later = w.observe(&[p(30, "other.exe", 1200 * MB)]);
        assert_eq!(later.len(), 1, "grown from its own 900 MB, not from the old process");
        assert_eq!((later[0].from, later[0].to), (900 * MB, 1200 * MB));
    }

    #[cfg(windows)]
    #[test]
    fn the_machine_reports_its_memory_and_this_test_programs_own_process() {
        let m = memory();
        assert!(m.total > 0, "total physical memory");
        assert_eq!(m.in_use + m.cached + m.free, m.total);
        assert!(m.commit_limit >= m.commit);
        let procs = processes();
        let me = std::process::id();
        assert!(procs.iter().any(|p| p.pid == me), "this test process is in the list");
    }
}
