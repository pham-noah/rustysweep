//! Sizing the caches from NTFS's own table of files — the x100 path.
//!
//! Listing a cache means opening every folder in it and reading its entries: 430,000 files in
//! here live in 50,000 folders, so the scan is 50,000 folder opens (about 3 s on this machine).
//! A volume's Master File Table holds the same names, parents and sizes in one file NTFS reads
//! sequentially; a whole C: of a million records is read in a couple of seconds, and the caches
//! are then just a walk over that in memory (a few milliseconds).
//!
//! Reading the table needs administrator rights, and the app never asks for them itself. Two
//! ways in, tried in this order:
//!
//! 1. rustyfiles' own administrator helper (`rf-elevate`). When the user has turned on the
//!    administrator switch in rustyfiles, its helper answers an `mft <letter>` request over a
//!    pipe — no prompt, nothing to install. That is the same door rustyfiles' Disk usage uses.
//! 2. One Windows prompt (`runas`), only when the user asks for a fast scan in the window: the
//!    program is started again, elevated, in `--mft-size` mode, which reads the table, sizes the
//!    folders the plain scan found and writes them to a small answer file. The window then sizes
//!    only what is missing the usual way.
//!
//! Anything that does not work — the switch is off, `--mft-size` is not elevated, the volume is
//! not NTFS, an old helper, a damaged answer — falls back to walking. A table is a snapshot and
//! may hold files just deleted or miss files just made; the difference is seconds, and the clean
//! only deletes what is really there.

use rs_core::scan::PreSized;

/// Sizes every cache folder that can be had from the file table. `allow_elevate` lets it show
/// Windows' administrator prompt when rustyfiles' helper is not set up (the "Fast scan" button
/// passes true; the automatic scan passes false and only uses the helper).
pub fn pre_sized(items: &[rs_core::discover::Item], allow_elevate: bool) -> PreSized {
    #[cfg(windows)]
    {
        win::pre_sized(items, allow_elevate)
    }
    #[cfg(not(windows))]
    {
        let _ = allow_elevate;
        items.iter().map(|it| vec![None; it.dirs.len()]).collect()
    }
}

/// The elevated child (`--mft-size <request.json> <answer.json>`): reads each volume's table,
/// sizes the folders named in the request, writes the answer. Exits 0 whatever happens; a failed
/// volume is simply not in the answer and the window walks it.
pub fn mft_size(req: &std::path::Path, ans: &std::path::Path) -> i32 {
    #[cfg(windows)]
    {
        win::mft_size(req, ans)
    }
    #[cfg(not(windows))]
    {
        let _ = (req, ans);
        1
    }
}

#[cfg(windows)]
mod win {
    use std::collections::{BTreeMap, HashSet};
    use std::path::{Component, Path, PathBuf};
    use std::sync::atomic::AtomicBool;

    use rf_elevate::mft::{Link, Record, Table};
    use rs_core::discover::Item;
    use rs_core::scan::PreSized;

    /// FILE_ATTRIBUTE_REPARSE_POINT: links and cloud placeholders are neither counted nor followed.
    const REPARSE: u32 = 0x400;
    /// Records below this are NTFS's own files and the root folder (5).
    const FIRST_USER_RECORD: u32 = 24;
    const ROOT_RECORD: u32 = 5;
    /// A table of a bigger record number is not a volume (same cap rustyfiles uses).
    const MAX_RECORD: u32 = 100_000_000;
    /// An entry longer than this is not a name from a table, it is a damaged answer.
    const MAX_NAME: usize = 1020;

    /// Which volume a folder is on (`C:` in `C:\Users\...`).
    fn volume_of(p: &Path) -> Option<char> {
        match p.components().next()? {
            Component::Prefix(pre) => match pre.kind() {
                std::path::Prefix::Disk(l) | std::path::Prefix::VerbatimDisk(l) => Some((l as char).to_ascii_uppercase()),
                _ => None,
            },
            _ => None,
        }
    }

    /// The entries under folder `rec`, as link indexes into `table.links`.
    fn kids<'a>(starts: &'a [u32], order: &'a [u32], rec: u32) -> &'a [u32] {
        match (starts.get(rec as usize), starts.get(rec as usize + 1)) {
            (Some(&a), Some(&b)) if a <= b && b as usize <= order.len() => &order[a as usize..b as usize],
            _ => &[],
        }
    }

    /// The entry a link names, when the walk would count it: in use, not NTFS's own, not a
    /// reparse point, not nameless.
    fn counted<'a>(table: &'a Table, l: &Link) -> Option<&'a rf_elevate::mft::Entry> {
        let e = table.entries.get(l.record as usize)?;
        (e.used() && l.record >= FIRST_USER_RECORD && e.attrs & REPARSE == 0 && !table.name(l).is_empty()).then_some(e)
    }

    /// Bytes and file count of the folder `root` and everything under it.
    fn subtree(table: &Table, starts: &[u32], order: &[u32], root: u32) -> (u64, u64) {
        let mut stack = vec![root];
        let mut seen: HashSet<u32> = HashSet::from([root]);
        let (mut bytes, mut files) = (0u64, 0u64);
        while let Some(rec) = stack.pop() {
            for &k in kids(starts, order, rec) {
                let Some(l) = table.links.get(k as usize) else { continue };
                let Some(e) = counted(table, l) else { continue };
                if e.dir() {
                    // (a folder that is two folders' child is a damaged table: counted once)
                    if seen.insert(l.record) {
                        stack.push(l.record);
                    }
                } else {
                    bytes += e.size;
                    files += 1;
                }
            }
        }
        (bytes, files)
    }

    /// Sizes for each folder path on this volume, `None` when the table does not hold it (the
    /// walk then does it the usual way).
    fn size_dirs(table: &Table, dirs: &[String]) -> Vec<Option<(u64, u64)>> {
        let n = table.entries.len();
        if n <= ROOT_RECORD as usize {
            return vec![None; dirs.len()];
        }
        let (starts, order) = table.children();
        dirs.iter()
            .map(|dir| {
                let mut cur = ROOT_RECORD;
                for comp in Path::new(dir).components() {
                    let Component::Normal(want) = comp else { continue };
                    let want = want.to_string_lossy();
                    cur = kids(&starts, &order, cur).iter().find_map(|&k| {
                        let l = table.links.get(k as usize)?;
                        let e = counted(table, l)?;
                        (e.dir() && table.name(l).eq_ignore_ascii_case(&want)).then_some(l.record)
                    })?;
                }
                Some(subtree(table, &starts, &order, cur))
            })
            .collect()
    }

    /// rustyfiles' helper's answer for one volume, as a `Table` (the wire carries names, parents,
    /// folders and sizes only; the helper already leaves out reparse points and NTFS's own files
    /// and only sends what the user may list). `None` when there is no helper, it is old, or it
    /// refused.
    fn helper_table(letter: char) -> Option<Table> {
        let cancel = AtomicBool::new(false);
        let mut table = Table::default();
        let r = rf_elevate::win::call_mft(
            letter,
            &cancel,
            |l| {
                if l.record > MAX_RECORD || l.parent > MAX_RECORD || l.name.is_empty() || l.name.len() > MAX_NAME {
                    return;
                }
                table.add(Record {
                    number: u64::from(l.record),
                    dir: l.dir,
                    names: vec![rf_elevate::mft::Name { parent: u64::from(l.parent), name: l.name.to_owned() }],
                    size: l.size,
                    has_size: !l.dir,
                    attrs: if l.dir { 0x10 } else { 0x20 },
                    ..Default::default()
                });
            },
            |_| {},
        );
        r.ok().map(|_| table)
    }

    /// One `--mft-size` run for all the folders at once (one Windows prompt, not one per drive):
    /// the folders go to a request file in our own folder, the program is started elevated, and
    /// the answer file is read back. `None` when the user said no or anything went wrong.
    fn elevated_sizes(dirs: &[String]) -> Option<BTreeMap<String, Option<(u64, u64)>>> {
        let dir = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).map(|b| b.join(rs_core::ID))?;
        let _ = std::fs::create_dir_all(&dir);
        let req = dir.join("fast-request.json");
        let ans = dir.join("fast-answer.json");
        let _ = std::fs::remove_file(&ans);
        let body = serde_json::json!({ "dirs": dirs });
        std::fs::write(&req, body.to_string()).ok()?;
        let exe = std::env::current_exe().ok()?;
        let args = format!("--mft-size \"{}\" \"{}\"", req.display(), ans.display());
        match rf_elevate::win::run_elevated(&exe, &args) {
            rf_elevate::win::PromptResult::Ran(0) => {}
            _ => {
                let _ = std::fs::remove_file(&req);
                return None;
            }
        }
        let _ = std::fs::remove_file(&req);
        let text = std::fs::read_to_string(&ans).ok()?;
        let _ = std::fs::remove_file(&ans);
        let v: serde_json::Value = serde_json::from_str(&text).ok()?;
        let map = v.get("sizes")?.as_object()?;
        let mut out = BTreeMap::new();
        for (path, size) in map {
            let pair = size.as_array().and_then(|a| match (a.first()?.as_u64(), a.get(1)?.as_u64()) {
                (Some(b), Some(f)) => Some((b, f)),
                _ => None,
            });
            out.insert(path.clone(), pair);
        }
        Some(out)
    }

    pub fn pre_sized(items: &[Item], allow_elevate: bool) -> PreSized {
        let mut pre: PreSized = items.iter().map(|it| vec![None; it.dirs.len()]).collect();
        if items.is_empty() || std::env::var_os("RUSTYSWEEP_NO_MFT").is_some() {
            return pre;
        }
        // the folders to size, by volume, remembering where each one goes in `pre`
        let mut by_vol: BTreeMap<char, Vec<(usize, usize, String)>> = BTreeMap::new();
        for (i, it) in items.iter().enumerate() {
            for (t, d) in it.dirs.iter().enumerate() {
                if let Some(letter) = volume_of(d) {
                    by_vol.entry(letter).or_default().push((i, t, d.to_string_lossy().into_owned()));
                }
            }
        }
        let mut leftover: Vec<(usize, usize, String)> = Vec::new();
        for (&letter, slots) in &by_vol {
            let paths: Vec<String> = slots.iter().map(|s| s.2.clone()).collect();
            match helper_table(letter) {
                Some(table) => {
                    for (slot, size) in slots.iter().zip(size_dirs(&table, &paths)) {
                        match size {
                            Some((b, f)) => pre[slot.0][slot.1] = Some((b, f)),
                            None => leftover.push(slot.clone()),
                        }
                    }
                }
                None => leftover.extend(slots.iter().cloned()),
            }
        }
        if allow_elevate && !leftover.is_empty() {
            let want: Vec<String> = leftover.iter().map(|s| s.2.clone()).collect();
            if let Some(sizes) = elevated_sizes(&want) {
                for (i, t, path) in &leftover {
                    if let Some(Some((b, f))) = sizes.get(path) {
                        pre[*i][*t] = Some((*b, *f));
                    }
                }
            }
        }
        pre
    }

    /// The elevated child: sizes every folder the request names and writes the answer.
    pub fn mft_size(req: &Path, ans: &Path) -> i32 {
        let Ok(text) = std::fs::read_to_string(req) else { return 1 };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return 1 };
        let dirs: Vec<String> = v.get("dirs").and_then(|d| d.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        let mut by_vol: BTreeMap<char, Vec<String>> = BTreeMap::new();
        for d in dirs {
            if let Some(letter) = volume_of(Path::new(&d)) {
                by_vol.entry(letter).or_default().push(d);
            }
        }
        let mut sizes = serde_json::Map::new();
        for (letter, list) in by_vol {
            let cancel = AtomicBool::new(false);
            match rf_elevate::mft::read_volume(&format!("{letter}:"), &cancel) {
                Ok(table) => {
                    let sized = size_dirs(&table, &list);
                    for (path, size) in list.into_iter().zip(sized) {
                        sizes.insert(path, size.map(|(b, f)| serde_json::json!([b, f])).unwrap_or(serde_json::Value::Null));
                    }
                }
                Err(_) => {
                    for path in list {
                        sizes.insert(path, serde_json::Value::Null);
                    }
                }
            }
        }
        let out = serde_json::json!({ "sizes": sizes });
        let _ = std::fs::write(ans, out.to_string());
        0
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use rf_elevate::mft::{Entry, Name};

        fn rec(t: &mut Table, number: u64, dir: bool, parent: u64, name: &str, size: u64, attrs: u32) {
            t.add(Record {
                number,
                dir,
                names: if name.is_empty() { vec![] } else { vec![Name { parent, name: name.to_owned() }] },
                size,
                has_size: !dir,
                attrs,
                ..Default::default()
            });
        }

        #[test]
        fn a_folder_adds_up_from_the_table_and_leaves_links_and_ntfs_out() {
            let mut t = Table::default();
            rec(&mut t, 30, true, 5, "Users", 0, 0x10);
            rec(&mut t, 31, true, 30, "Noah", 0, 0x10);
            rec(&mut t, 32, true, 31, "cache", 0, 0x10);
            rec(&mut t, 33, false, 32, "a.bin", 100, 0x20);
            rec(&mut t, 34, false, 32, "b.bin", 200, 0x20);
            rec(&mut t, 35, true, 32, "sub", 0, 0x10);
            rec(&mut t, 36, false, 35, "c.bin", 50, 0x20);
            // a junction inside: never followed
            rec(&mut t, 37, true, 32, "junction", 0, 0x10 | REPARSE);
            rec(&mut t, 38, false, 37, "far.bin", 999, 0x20);
            // one file with two names in this folder: both listed, like the walk sees them
            let mut hard = Record {
                number: 39,
                dir: false,
                names: vec![Name { parent: 32, name: "one.bin".into() }, Name { parent: 32, name: "two.bin".into() }],
                size: 7,
                has_size: true,
                attrs: 0x20,
                ..Default::default()
            };
            hard.seq = 0;
            t.add(hard);
            // nameless and metadata-linked things are not counted
            rec(&mut t, 40, false, 32, "", 1000, 0x20);
            let mut meta = Record { number: 10, dir: false, names: vec![Name { parent: 32, name: "$Help".into() }], size: 500, has_size: true, attrs: 0x20, ..Default::default() };
            meta.seq = 0;
            t.add(meta);
            assert!(t.entries.len() > 39);

            let got = size_dirs(&t, &[r"C:\Users\Noah\cache".into(), r"C:\Users\Noah".into(), r"C:\Users\Noah\nope".into(), r"d:\elsewhere".into()]);
            // 100 + 200 + 50 + 7 + 7
            assert_eq!(got[0], Some((364, 5)));
            assert_eq!(got[1], Some((364, 5)));
            assert_eq!(got[2], None);
            assert_eq!(got[3], None);
        }

        #[test]
        fn names_match_whatever_the_case() {
            let mut t = Table::default();
            rec(&mut t, 30, true, 5, "Users", 0, 0x10);
            rec(&mut t, 31, true, 30, "Cache", 0, 0x10);
            rec(&mut t, 32, false, 31, "x", 10, 0x20);
            assert_eq!(size_dirs(&t, &[r"c:\users\cache".into()]), vec![Some((10, 1))]);
        }

        #[test]
        fn a_table_without_a_root_gives_nothing() {
            let t = Table::default();
            assert_eq!(size_dirs(&t, &[r"C:\x".into()]), vec![None]);
            let _ = Entry::default();
        }
    }
}
