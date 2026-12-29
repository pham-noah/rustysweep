//! Reading a whole NTFS volume's folder sizes straight from its Master File Table.
//!
//! The ordinary walk opens and lists every folder, which on a drive with a million folders takes
//! minutes. An administrator can instead read the volume's MFT — one record per file or folder,
//! carrying its name, parent and size — and build the same tree in seconds. That needs a raw
//! read handle on the volume (`\\.\C:`), which Windows only grants to an administrator, so this
//! is opt-in: the window asks Windows for permission (a UAC prompt) and falls back to the
//! ordinary walk if it is refused or anything looks off. Only metadata is read; nothing is
//! written to the volume. Links (reparse points) are skipped, as in the ordinary walk.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::usage::{Progress, Usage, UsageNode};

/// Records 0..15 are NTFS metafiles ($MFT, $LogFile, ...); they have no folder to sit in.
const FIRST_USER_RECORD: u64 = 16;
/// The root directory's MFT record number.
const ROOT_RECORD: u64 = 5;
const ATTR_FILE_NAME: u32 = 0x30;
const ATTR_DATA: u32 = 0x80;
const ATTR_END: u32 = 0xFFFF_FFFF;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// Reads `root`'s volume through the MFT. `None` when there is no raw access (not an
/// administrator), the volume is not NTFS with 512-byte sectors, or anything unexpected.
/// On success the returned tree is complete; `progress` is updated at the end.
#[cfg(windows)]
pub fn usage_from_mft(root: &Path, budget: Duration, progress: &Progress, cancel: &AtomicBool) -> Option<Usage> {
    imp::read(root, budget, progress, cancel)
}

#[cfg(not(windows))]
pub fn usage_from_mft(_root: &Path, _budget: Duration, _progress: &Progress, _cancel: &AtomicBool) -> Option<Usage> {
    None
}

/// Every folder of a file-table tree with its whole-folder totals, keyed as
/// [`crate::scan::presize_key`] spells a path: bytes under it and files under it. The tree's
/// `files` counts only the files sitting directly in a folder, so those are summed up the
/// parent chain here.
pub fn folder_sizes(tree: &Usage, root: &Path) -> std::collections::HashMap<String, (u64, u64)> {
    let n = tree.nodes.len();
    let mut files: Vec<u64> = tree.nodes.iter().map(|node| node.files).collect();
    for i in (1..n).rev() {
        let p = tree.nodes[i].parent;
        if p < n {
            files[p] = files[p].saturating_add(files[i]);
        }
    }
    let base = root.to_string_lossy().replace('/', "\\");
    let base = base.trim_end_matches('\\').to_string();
    let mut out = std::collections::HashMap::with_capacity(n);
    let mut paths: Vec<String> = Vec::with_capacity(n);
    for (i, node) in tree.nodes.iter().enumerate() {
        let path = if i == 0 {
            base.clone()
        } else {
            let mut s = if node.parent < paths.len() { paths[node.parent].clone() } else { base.clone() };
            if !s.ends_with('\\') {
                s.push('\\');
            }
            s.push_str(&node.name);
            s
        };
        out.insert(crate::scan::presize_key(Path::new(&path)), (node.bytes, files[i]));
        paths.push(path);
    }
    out
}

#[cfg(windows)]
mod imp {
    use super::*;
        use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_BEGIN, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile, SetFilePointerEx,
    };

    struct Volume(HANDLE);

    impl Drop for Volume {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    impl Volume {
        fn open(volume: &str) -> Option<Volume> {
            let wide: Vec<u16> = volume.encode_utf16().chain(std::iter::once(0)).collect();
            let h = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                )
            };
            (h != INVALID_HANDLE_VALUE && !h.is_null()).then_some(Volume(h))
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> bool {
            let ok = unsafe { SetFilePointerEx(self.0, offset as i64, std::ptr::null_mut(), FILE_BEGIN) };
            if ok == 0 {
                return false;
            }
            let mut done = 0usize;
            while done < buf.len() {
                let mut got = 0u32;
                let r = unsafe {
                    ReadFile(self.0, buf[done..].as_mut_ptr(), (buf.len() - done) as u32, &mut got, std::ptr::null_mut())
                };
                if r == 0 || got == 0 {
                    return false;
                }
                done += got as usize;
            }
            true
        }
    }

    fn u16le(b: &[u8], off: usize) -> Option<u16> {
        Some(u16::from_le_bytes(b.get(off..off + 2)?.try_into().ok()?))
    }

    fn u32le(b: &[u8], off: usize) -> Option<u32> {
        Some(u32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
    }

    fn u64le(b: &[u8], off: usize) -> Option<u64> {
        Some(u64::from_le_bytes(b.get(off..off + 8)?.try_into().ok()?))
    }

    /// Applies the record's update-sequence fixup (the last two bytes of each 512-byte sector
    /// hold the sequence number; the real bytes sit just past the header).
    fn apply_fixup(rec: &mut [u8]) -> bool {
        if rec.len() < 48 || &rec[..4] != b"FILE" {
            return false;
        }
        let Some(usa_off) = u16le(rec, 4).map(usize::from) else { return false };
        let Some(usa_cnt) = u16le(rec, 6).map(usize::from) else { return false };
        if usa_cnt == 0 || usa_off + usa_cnt * 2 > rec.len() {
            return false;
        }
        let usn = [rec[usa_off], rec[usa_off + 1]];
        for k in 1..usa_cnt {
            let end = k * 512 - 2;
            if end + 2 > rec.len() || rec[end] != usn[0] || rec[end + 1] != usn[1] {
                return false;
            }
            rec[end] = rec[usa_off + 2 * k];
            rec[end + 1] = rec[usa_off + 2 * k + 1];
        }
        true
    }

    /// One folder or file as its MFT record describes it.
    pub(super) struct Rec {
        pub frn: u64,
        pub parent: u64,
        pub name: String,
        pub is_dir: bool,
        pub size: u64,
        pub reparse: bool,
    }

    /// Parses one MFT record at `index`. `None` when it is not an in-use base record or has no
    /// usable name.
    pub(super) fn parse_record(rec: &mut [u8], index: u64) -> Option<Rec> {
        if !apply_fixup(rec) {
            return None;
        }
        let flags = u16le(rec, 0x16)?;
        if flags & 1 == 0 {
            return None; // not in use
        }
        let base = u64le(rec, 0x20)? & 0x0000_FFFF_FFFF_FFFF;
        if base != 0 {
            return None; // extension record of another file
        }
        let seq = u64::from(u16le(rec, 0x10)?);
        let frn = (seq << 48) | index;
        let is_dir = flags & 2 != 0;
        let mut off = u16le(rec, 0x14)? as usize;
        let mut best: Option<(u8, String, u64, u32)> = None;
        let mut size = 0u64;
        let len = rec.len();
        while off + 8 <= len {
            let ty = u32le(rec, off)?;
            if ty == ATTR_END || ty == 0 {
                break;
            }
            let alen = u32le(rec, off + 4)? as usize;
            if alen < 16 || off + alen > len {
                break;
            }
            let nonres = rec[off + 8] & 1 != 0;
            let name_len = rec[off + 9];
            if ty == ATTR_FILE_NAME && !nonres && name_len == 0 {
                if let (Some(vlen), Some(voff)) = (u32le(rec, off + 0x10), u16le(rec, off + 0x14)) {
                    let (vlen, voff) = ((vlen as usize).min(alen.saturating_sub(voff as usize)), voff as usize);
                    let v = &rec[off + voff..off + voff + vlen];
                    if v.len() >= 66 {
                        let parent = u64le(v, 0).unwrap_or(0) & 0x0000_FFFF_FFFF_FFFF;
                        let fflags = u32le(v, 56).unwrap_or(0);
                        let nlen = v[64] as usize;
                        let ns = v[65];
                        if nlen > 0 && 66 + nlen * 2 <= v.len() {
                            let units: Vec<u16> = (0..nlen).map(|i| u16::from_le_bytes([v[66 + i * 2], v[67 + i * 2]])).collect();
                            let name = String::from_utf16_lossy(&units);
                            let rank = match ns {
                                1 => 3,
                                3 => 2,
                                0 => 1,
                                _ => 0, // an 8.3-only name
                            };
                            if best.as_ref().map(|(r, ..)| rank > *r).unwrap_or(true) {
                                best = Some((rank, name, parent, fflags));
                            }
                        }
                    }
                }
            } else if ty == ATTR_DATA && name_len == 0 {
                if !nonres {
                    size = u64::from(u32le(rec, off + 0x10)?);
                } else if off + 0x38 <= len {
                    size = u64le(rec, off + 0x30)?;
                }
            }
            off += alen;
        }
        let (_, name, parent, fflags) = best?;
        if name.is_empty() {
            return None;
        }
        Some(Rec { frn, parent, name, is_dir, size: if is_dir { 0 } else { size }, reparse: fflags & FILE_ATTRIBUTE_REPARSE_POINT != 0 })
    }

    /// Decodes an NTFS runlist into (starting LCN, cluster count) runs.
    pub(super) fn decode_runs(b: &[u8]) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        let mut i = 0usize;
        let mut lcn = 0i64;
        while i < b.len() {
            let h = b[i];
            if h == 0 {
                break;
            }
            let lbytes = usize::from(h & 0x0F);
            let obytes = usize::from(h >> 4);
            if lbytes == 0 || lbytes > 8 || obytes > 8 || i + 1 + lbytes + obytes > b.len() {
                return out;
            }
            let mut n = 0u64;
            for k in 0..lbytes {
                n |= u64::from(b[i + 1 + k]) << (8 * k);
            }
            let mut delta = 0i64;
            for k in 0..obytes {
                delta |= i64::from(b[i + 1 + lbytes + k]) << (8 * k);
            }
            if obytes > 0 && b[i + lbytes + obytes] & 0x80 != 0 && obytes < 8 {
                delta |= -1i64 << (8 * obytes);
            }
            i += 1 + lbytes + obytes;
            if obytes > 0 {
                lcn += delta;
                if lcn >= 0 {
                    out.push((lcn as u64, n));
                }
            }
        }
        out
    }

    /// Reads the whole volume's MFT and returns the tree rooted at `root`.
    pub(super) fn read(root: &Path, budget: Duration, progress: &Progress, cancel: &AtomicBool) -> Option<Usage> {
        let deadline = Instant::now() + budget;
        let volume = crate::usn::volume_of(root);
        if volume.is_empty() {
            return None;
        }
        let device = format!(r"\\.\{}", volume.trim_end_matches('\\'));
        let vol = Volume::open(&device)?;
        let mut boot = [0u8; 512];
        if !vol.read_at(0, &mut boot) || &boot[3..11] != b"NTFS    " {
            return None;
        }
        let bps = usize::from(u16le(&boot, 0x0B)?);
        let spc = usize::from(*boot.get(0x0D)?);
        if bps != 512 || spc == 0 || !spc.is_power_of_two() {
            return None;
        }
        let cluster = (bps * spc) as u64;
        let mft_lcn = u64le(&boot, 0x30)?;
        let code = *boot.get(0x40)? as i8;
        let rec_size = if code < 0 {
            1usize << ((-code) as u32)
        } else {
            (usize::from(code as u8)).checked_mul(cluster as usize)?
        };
        if !(512..=65536).contains(&rec_size) || !rec_size.is_power_of_two() || rec_size % 512 != 0 {
            return None;
        }
        // the MFT's own first record says where the rest of the MFT is
        let mut first = vec![0u8; rec_size];
        if !vol.read_at(mft_lcn * cluster, &mut first) {
            return None;
        }
        if !apply_fixup(&mut first) {
            return None;
        }
        let mut runs = Vec::new();
        {
            let mut off = u16le(&first, 0x14)? as usize;
            while off + 8 <= first.len() {
                let ty = u32le(&first, off)?;
                if ty == ATTR_END || ty == 0 {
                    break;
                }
                let alen = u32le(&first, off + 4)? as usize;
                if alen < 16 || off + alen > first.len() {
                    break;
                }
                if ty == ATTR_DATA && first[off + 8] & 1 != 0 && first[off + 9] == 0 {
                    let roff = u16le(&first, off + 0x20)? as usize;
                    if roff < alen {
                        runs = decode_runs(&first[off + roff..off + alen]);
                    }
                    break;
                }
                off += alen;
            }
        }
        if runs.is_empty() {
            return None;
        }

        let mut recs: Vec<Rec> = Vec::new();
        let mut root_frn = 0u64;
        let mut index = 0u64;
        let chunk_recs = (4 * 1024 * 1024 / rec_size).max(1);
        let mut buf = vec![0u8; chunk_recs * rec_size];
        'extents: for (lcn, clusters) in runs {
            let mut byte = lcn.checked_mul(cluster)?;
            let end = byte.checked_add(clusters.checked_mul(cluster)?)?;
            while byte < end {
                if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
                    return None; // a stopped MFT read falls back rather than save half a tree
                }
                let want = ((end - byte) as usize).min(buf.len());
                let want = want / rec_size * rec_size;
                if want == 0 {
                    break;
                }
                if !vol.read_at(byte, &mut buf[..want]) {
                    return None;
                }
                for i in 0..want / rec_size {
                    let rec = &mut buf[i * rec_size..(i + 1) * rec_size];
                    let idx = index;
                    index += 1;
                    if let Some(r) = parse_record(rec, idx) {
                        if idx == ROOT_RECORD {
                            root_frn = r.frn;
                        } else if idx >= FIRST_USER_RECORD {
                            recs.push(r);
                        }
                    }
                }
                byte += want as u64;
            }
            if byte < end {
                break 'extents;
            }
        }
        if root_frn == 0 {
            return None;
        }
        let mut kids: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, r) in recs.iter().enumerate() {
            if r.reparse {
                continue;
            }
            kids.entry(r.parent).or_default().push(i);
        }
        let mut nodes: Vec<UsageNode> = Vec::with_capacity(recs.len().min(1 << 20));
        nodes.push(UsageNode { parent: usize::MAX, frn: root_frn, name: root.to_string_lossy().to_string(), bytes: 0, own: 0, files: 0, own_types: Vec::new() });
        let mut queue: Vec<(u64, usize)> = vec![(root_frn, 0)];
        let mut seen: std::collections::HashSet<u64> = std::collections::HashSet::new();
        seen.insert(root_frn);
        let mut qi = 0usize;
        // candidates for the largest files: (folder node, file name, bytes); trimmed as it grows
        let mut big: Vec<(usize, String, u64)> = Vec::new();
        let mut big_floor = 0u64;
        while qi < queue.len() {
            let (dir_frn, node) = queue[qi];
            qi += 1;
            let Some(list) = kids.get(&dir_frn) else { continue };
            for &ri in list {
                let r = &recs[ri];
                if r.is_dir {
                    if seen.insert(r.frn) {
                        let idx = nodes.len();
                        nodes.push(UsageNode { parent: node, frn: r.frn, name: r.name.clone(), bytes: 0, own: 0, files: 0, own_types: Vec::new() });
                        queue.push((r.frn, idx));
                    }
                } else {
                    let n = &mut nodes[node];
                    n.own = n.own.saturating_add(r.size);
                    n.files += 1;
                    crate::usage::add_type(&mut n.own_types, crate::usage::extension_of(&r.name), r.size);
                    if r.size > big_floor {
                        big.push((node, r.name.clone(), r.size));
                        if big.len() >= 2 * crate::usage::BIGGEST_MAX {
                            big.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
                            big.truncate(crate::usage::BIGGEST_MAX);
                            big_floor = big.last().map(|e| e.2).unwrap_or(0);
                        }
                    }
                }
            }
        }
        if nodes.len() < 2 {
            return None;
        }
        let biggest: Vec<(String, u64, u64)> =
            big.into_iter().map(|(node, name, size)| (path_of_file(&nodes, node, &name), size, nodes[node].frn)).collect();
        progress.folders.store(nodes.len() as u64, Ordering::Relaxed);
        progress.files.store(nodes.iter().map(|n| n.files).sum(), Ordering::Relaxed);
        let mut usage = Usage::settle(nodes, true);
        usage.attach_biggest(biggest);
        progress.bytes.store(usage.root().bytes, Ordering::Relaxed);
        Some(usage)
    }

    /// The full path of a file named `file` sitting in folder `node`: the root node carries the
    /// drive root, every node below it its own name.
    fn path_of_file(nodes: &[UsageNode], node: usize, file: &str) -> String {
        let mut names: Vec<&str> = Vec::new();
        let mut i = node;
        while nodes[i].parent != usize::MAX {
            names.push(nodes[i].name.as_str());
            i = nodes[i].parent;
        }
        let mut path = String::from(nodes[i].name.as_str());
        for n in names.iter().rev() {
            if !path.ends_with('\\') {
                path.push('\\');
            }
            path.push_str(n);
        }
        if !path.ends_with('\\') {
            path.push('\\');
        }
        path.push_str(file);
        path
    }
}

#[cfg(test)]
mod tests {
    use super::imp::{decode_runs, parse_record};

    fn rec(dir: bool) -> Vec<u8> {
        let mut r = vec![0u8; 1024];
        r[0..4].copy_from_slice(b"FILE");
        r[4..6].copy_from_slice(&0x30u16.to_le_bytes());
        r[6..8].copy_from_slice(&3u16.to_le_bytes());
        r[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
        r[0x16..0x18].copy_from_slice(&(1u16 | if dir { 2u16 } else { 0u16 }).to_le_bytes());
        r[0x10..0x12].copy_from_slice(&7u16.to_le_bytes());
        // attribute: resident $FILE_NAME pointing at parent 5, name "hello"
        let off = 0x38;
        r[off..off + 4].copy_from_slice(&0x30u32.to_le_bytes());
        let name_units: Vec<u16> = "hello".encode_utf16().collect();
        let vlen = 66 + name_units.len() * 2;
        let alen = 24 + vlen;
        r[off + 4..off + 8].copy_from_slice(&(alen as u32).to_le_bytes());
        r[off + 8] = 0;
        r[off + 0x10..off + 0x14].copy_from_slice(&(vlen as u32).to_le_bytes());
        r[off + 0x14..off + 0x16].copy_from_slice(&0x18u16.to_le_bytes());
        let v = off + 0x18;
        r[v..v + 8].copy_from_slice(&5u64.to_le_bytes());
        r[v + 64] = name_units.len() as u8;
        r[v + 65] = 3;
        for (i, u) in name_units.iter().enumerate() {
            r[v + 66 + i * 2..v + 68 + i * 2].copy_from_slice(&u.to_le_bytes());
        }
        // resident $DATA, size 1234
        let doff = off + alen;
        r[doff..doff + 4].copy_from_slice(&0x80u32.to_le_bytes());
        r[doff + 4..doff + 8].copy_from_slice(&(24u32 + 600).to_le_bytes());
        r[doff + 8] = 0;
        r[doff + 0x10..doff + 0x14].copy_from_slice(&600u32.to_le_bytes());
        r[doff + 0x14..doff + 0x16].copy_from_slice(&0x18u16.to_le_bytes());
        let end = doff + 24 + 600;
        r[end..end + 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        // the fixup: each 512-byte sector ends with the USN, real bytes wait in the usa array
        let usn = [0xAA, 0xBB];
        r[0x30] = usn[0];
        r[0x31] = usn[1];
        r[0x32] = 0x11;
        r[0x33] = 0x22;
        r[0x34] = 0x33;
        r[0x35] = 0x44;
        for (k, end) in [(1usize, 510usize), (2, 1022)] {
            r[end] = usn[0];
            r[end + 1] = usn[1];
            r[0x30 + 2 * k] = (end as u8).wrapping_add(1);
            r[0x30 + 2 * k + 1] = 0x5A;
        }
        r
    }

    #[test]
    fn a_record_yields_its_parent_name_kind_and_size() {
        let mut f = rec(false);
        let p = parse_record(&mut f, 42).unwrap();
        assert_eq!(p.name, "hello");
        assert_eq!(p.parent, 5);
        assert!(!p.is_dir);
        assert_eq!(p.size, 600);
        assert_eq!(p.frn, (7u64 << 48) | 42);
        let mut d = rec(true);
        let p = parse_record(&mut d, 43).unwrap();
        assert!(p.is_dir && p.size == 0);
        // a sector whose last bytes are not the USN is not a usable record
        let mut bad = rec(false);
        bad[1022] = 0;
        bad[1023] = 0;
        assert!(parse_record(&mut bad, 1).is_none());
    }

    #[test]
    fn a_runlist_decodes_absolute_and_relative_runs() {
        // one run: length 4, LCN +0x1000
        let r = decode_runs(&[0x21, 0x04, 0x00, 0x10, 0x00]);
        assert_eq!(r, vec![(0x1000, 4)]);
        // second run is relative: -0x20 from 0x1000, length 0x105
        let r = decode_runs(&[0x21, 0x04, 0x00, 0x10, 0x22, 0x05, 0x01, 0xE0, 0xFF, 0x00]);
        assert_eq!(r, vec![(0x1000, 4), (0x0FE0, 0x105)]);
    }

    #[test]
    fn folder_sizes_carry_a_folders_whole_branch_and_keys_ignore_case_and_slashes() {
        use crate::usage::{Usage, UsageNode};
        use std::path::Path;
        let node = |parent: usize, name: &str, bytes: u64, files: u64| UsageNode {
            parent,
            frn: 0,
            name: name.to_string(),
            bytes,
            own: 0,
            files,
            own_types: Vec::new(),
        };
        let mut tree = Usage::default();
        tree.nodes = vec![
            node(usize::MAX, "C:", 1000, 1),
            node(0, "Users", 900, 2),
            node(1, "Noah", 800, 3),
            node(1, "Public", 50, 1),
            node(0, "Windows", 100, 4),
        ];
        let sizes = crate::mft::folder_sizes(&tree, Path::new("C:"));
        let key = |p: &str| crate::scan::presize_key(Path::new(p));
        // bytes are the folder's whole branch already; files are summed up from each folder's own
        assert_eq!(sizes[&key("C:")], (1000, 1 + 2 + 3 + 1 + 4));
        assert_eq!(sizes[&key(r"C:\Users")], (900, 2 + 3 + 1));
        assert_eq!(sizes[&key(r"c:/users/NOAH")], (800, 3));
        assert_eq!(sizes[&key(r"C:\Users\Public\")], (50, 1));
        assert_eq!(sizes[&key("c:/WINDOWS")], (100, 4));
        assert_eq!(crate::scan::presize_key(Path::new(r"C:\Users\")), crate::scan::presize_key(Path::new("c:/users")));
    }
}
