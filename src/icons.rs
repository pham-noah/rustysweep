//! The preview of a program on the Startup page: its own icon, read once from the exe (or the
//! shortcut) a startup entry runs, so a row can never be mistaken for another program.
//!
//! Windows owns the icons; this asks the shell for the file's icon at 48 px, turns the bitmap into
//! a GPUI image (BGRA, straight alpha), and hands back `None` whenever the entry names no file we
//! can read — the page then shows a plain letter tile. Icons are cached per path by the caller.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::*;

/// The size asked of the shell: crisp at a 30 px tile on 100% and 150% displays.
const ICON_PX: i32 = 48;

/// The program a startup command runs: the quoted path, the path up to `.exe`, a whole line that
/// is itself a file (a shortcut in the Startup folder), or the first word otherwise. `%VAR%`
/// placeholders in registry commands are filled in first.
pub fn program_of(command: &str) -> PathBuf {
    let expanded = expand_env(command.trim());
    let t = expanded.trim();
    let first = if let Some(rest) = t.strip_prefix('"') {
        rest.split('"').next().unwrap_or("").to_string()
    } else if Path::new(t).is_file() {
        t.to_string()
    } else if let Some(idx) = t.to_ascii_lowercase().find(".exe") {
        t[..idx + 4].to_string()
    } else if let Some(idx) = t.to_ascii_lowercase().find(".lnk") {
        t[..idx + 4].to_string()
    } else {
        t.split_whitespace().next().unwrap_or("").to_string()
    };
    PathBuf::from(first)
}

fn expand_env(text: &str) -> String {
    if !text.contains('%') {
        return text.to_string();
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let mut out = vec![0u16; 1024];
        let n = unsafe { ExpandEnvironmentStringsW(wide.as_ptr(), out.as_mut_ptr(), out.len() as u32) };
        if n > 0 && (n as usize) <= out.len() {
            return String::from_utf16_lossy(&out[..n as usize - 1]);
        }
    }
    text.to_string()
}

/// The icon of the program a startup command runs, as a GPUI image.
pub fn for_command(command: &str) -> Option<Arc<RenderImage>> {
    for_path(&program_of(command))
}

/// The icon of one file (a running program's exe, a shortcut, a script), as a GPUI image.
pub fn for_path(path: &Path) -> Option<Arc<RenderImage>> {
    if !path.is_file() {
        return None;
    }
    let (w, h, bgra) = icon_bitmap(path)?;
    image_from_bgra(w, h, bgra)
}

/// The icon of every item a scan found, keyed by item id: the program each cache belongs to,
/// looked for beside the cache folders and, where a profile lives apart from its program (a
/// Firefox profile), in the usual install spots. Items with no program to pin get no entry and
/// the Disk list falls back to a letter tile.
pub fn for_found(found: &[rs_core::scan::Found]) -> std::collections::HashMap<String, Arc<RenderImage>> {
    // the running programs once for the whole list: asking Windows per item is what makes this slow
    let mut running: std::collections::HashMap<String, PathBuf> = std::collections::HashMap::new();
    if found.iter().any(|f| for_item(&f.item.title, &f.item.dirs, &running).is_none()) {
        for p in rs_core::mem::processes() {
            if p.path.is_empty() {
                continue;
            }
            let path = PathBuf::from(&p.path);
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                running.entry(norm(stem)).or_insert(path);
            }
        }
    }
    let mut out = std::collections::HashMap::new();
    for f in found {
        if let Some(icon) = for_item(&f.item.title, &f.item.dirs, &running) {
            out.insert(f.item.id.clone(), icon);
        }
    }
    out
}

/// The icon of the program a cache belongs to, by its title and where its caches sit.
pub fn for_item(title: &str, dirs: &[PathBuf], running: &std::collections::HashMap<String, PathBuf>) -> Option<Arc<RenderImage>> {
    let want = stems_for(title);
    // the install folder is usually a parent of the cache folder: a browser's `Application`
    // beside its `User Data`, an Electron app's `app-1.0.x` folder beside its `Cache`
    for dir in dirs {
        let mut cur = dir.parent();
        for _ in 0..5 {
            let Some(around) = cur else { break };
            if let Some(exe) = exe_named(around, &want)
                && let Some(icon) = for_path(&exe)
            {
                return Some(icon);
            }
            cur = around.parent();
        }
    }
    for p in known_places(title) {
        if let Some(icon) = for_path(&p) {
            return Some(icon);
        }
    }
    // Electron apps keep their user data in Roaming while the program sits in LocalAppData
    // (`%LOCALAPPDATA%\Discord\app-1.0.x\Discord.exe`): look in the usual install roots for a
    // folder named after the app and take the exe inside it
    if let Some(icon) = in_install_roots(&want) {
        return Some(icon);
    }
    // and as a last resort the program running right now under that name
    if let Some(path) = want.iter().find_map(|w| running.get(w))
        && let Some(icon) = for_path(path)
    {
        return Some(icon);
    }
    None
}

/// A folder named after the app under `%LOCALAPPDATA%`, `%LOCALAPPDATA%\Programs` or Program
/// Files, with the exe inside it (or in its `Application`/`bin`/`app-*` subfolder).
fn in_install_roots(want: &[String]) -> Option<Arc<RenderImage>> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(&local));
        roots.push(PathBuf::from(&local).join("Programs"));
    }
    for k in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(p) = std::env::var_os(k) {
            roots.push(PathBuf::from(p));
        }
    }
    for root in roots {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for ent in rd.flatten() {
            let p = ent.path();
            if !p.is_dir() {
                continue;
            }
            let name = norm(&ent.file_name().to_string_lossy());
            let named = want.iter().any(|w| {
                w.len() >= 3 && (name == *w || name.starts_with(w.as_str()) || (w.len() >= 5 && name.contains(w.as_str())))
            });
            if !named {
                continue;
            }
            if let Some(exe) = exe_named_deep(&p, want, 2)
                && let Some(icon) = for_path(&exe)
            {
                return Some(icon);
            }
        }
    }
    None
}


/// Letters and digits only, lower case, so `Microsoft Edge` and `msedge` can be compared as
/// folder and exe names spell them.
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

/// The exe name stems an app's title can go by: its own words, and the ones its vendor chose.
fn stems_for(title: &str) -> Vec<String> {
    let t = norm(title);
    let mut v = vec![t.clone()];
    const ALIASES: &[(&str, &[&str])] = &[
        ("microsoftedge", &["msedge"]),
        ("googlechrome", &["chrome"]),
        ("googlechromebeta", &["chrome"]),
        ("googlechromecanary", &["chrome"]),
        ("visualstudiocode", &["code"]),
        ("mozillafirefox", &["firefox"]),
        ("yandexbrowser", &["browser", "yandex"]),
        ("operagx", &["opera"]),
        ("google", &["googledrivefs", "chrome"]),
    ];
    for (k, al) in ALIASES {
        if t == *k {
            for a in *al {
                v.push((*a).to_string());
            }
        }
    }
    v
}

fn exes_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")))
        .collect()
}

/// An exe named like the app in `around` itself, in its `Application`/`bin`/`current` subfolder,
/// or in an Electron `app-<version>` subfolder.
fn exe_named(around: &Path, want: &[String]) -> Option<PathBuf> {
    let pick = |files: Vec<PathBuf>| -> Option<PathBuf> {
        files.into_iter().find(|p| {
            p.file_stem()
                .map(|s| want.iter().any(|w| norm(&s.to_string_lossy()) == *w))
                .unwrap_or(false)
        })
    };
    if let Some(e) = pick(exes_in(around)) {
        return Some(e);
    }
    for sub in ["Application", "bin", "current"] {
        if let Some(e) = pick(exes_in(&around.join(sub))) {
            return Some(e);
        }
    }
    if let Ok(rd) = std::fs::read_dir(around) {
        for ent in rd.flatten() {
            let p = ent.path();
            if !p.is_dir() {
                continue;
            }
            let name = ent.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with("app-") || name.starts_with("app_") {
                if let Some(e) = pick(exes_in(&p)) {
                    return Some(e);
                }
            }
        }
    }
    None
}

/// An exe named like the app inside `around`, looking `depth` folder levels down as well: Google's
/// programs sit in `Program Files\\Google\\Drive File Stream\\<version>\\GoogleDriveFS.exe`.
fn exe_named_deep(around: &Path, want: &[String], depth: usize) -> Option<PathBuf> {
    if let Some(e) = exe_named(around, want) {
        return Some(e);
    }
    if depth == 0 {
        return None;
    }
    let Ok(rd) = std::fs::read_dir(around) else { return None };
    let mut subs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    if subs.len() > 16 {
        return None; // too many to be a program folder, and slow on a big tree
    }
    subs.sort();
    subs.reverse();
    for p in subs {
        if let Some(e) = exe_named_deep(&p, want, depth - 1) {
            return Some(e);
        }
    }
    None
}

/// Install spots for programs whose caches do not sit under them: a Firefox profile lives in
/// Roaming, its program in Program Files; Steam keeps its html cache in LocalAppData.
fn known_places(title: &str) -> Vec<PathBuf> {
    let t = norm(title);
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let bases = [env("ProgramFiles"), env("ProgramFiles(x86)"), env("LOCALAPPDATA")];
    let mut out = Vec::new();
    let rels: &[&str] = match t.as_str() {
        "firefox" | "mozillafirefox" => &["Mozilla Firefox\\firefox.exe"],
        "steam" => &["Steam\\steam.exe"],
        _ => &[],
    };
    for rel in rels {
        for b in bases.iter().flatten() {
            out.push(b.join(rel));
        }
    }
    out
}

fn image_from_bgra(w: u32, h: u32, bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    if w == 0 || h == 0 {
        return None;
    }
    // GPUI reads the frames as BGRA byte order; that is what GetDIBits just wrote.
    let buf = image::RgbaImage::from_raw(w, h, bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

#[cfg(windows)]
fn icon_bitmap(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, PrivateExtractIconsW};

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut hicon: windows_sys::Win32::UI::WindowsAndMessaging::HICON = std::ptr::null_mut();
    let mut id = 0u32;
    // a real .exe or .ico: the shell's own icon at exactly ICON_PX
    let got = unsafe { PrivateExtractIconsW(wide.as_ptr(), 0, ICON_PX, ICON_PX, &mut hicon, &mut id, 1, 0) };
    if got > 0 && !hicon.is_null() {
        let out = hicon_to_bgra(hicon);
        unsafe { DestroyIcon(hicon) };
        if out.is_some() {
            return out;
        }
    }
    // a shortcut, script or anything else in a Startup folder: the 32 px shell icon
    use windows_sys::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW};
    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut info,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if ok == 0 || info.hIcon.is_null() {
        return None;
    }
    let out = hicon_to_bgra(info.hIcon);
    unsafe { DestroyIcon(info.hIcon) };
    out
}

/// An HICON's colour bitmap as top-down BGRA pixels.
#[cfg(windows)]
fn hicon_to_bgra(hicon: windows_sys::Win32::UI::WindowsAndMessaging::HICON) -> Option<(u32, u32, Vec<u8>)> {
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    let mut info: ICONINFO = unsafe { std::mem::zeroed() };
    if unsafe { GetIconInfo(hicon, &mut info) } == 0 {
        return None;
    }
    let mask = info.hbmMask;
    let color = info.hbmColor;
    if color.is_null() {
        if !mask.is_null() {
            unsafe { DeleteObject(mask) };
        }
        return None;
    }
    let mut bm: BITMAP = unsafe { std::mem::zeroed() };
    let got = unsafe { GetObjectW(color, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut _) };
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    let out = if got == 0 || w <= 0 || h <= 0 || w > 512 || h > 512 {
        None
    } else {
        let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        let hdc = unsafe { GetDC(std::ptr::null_mut()) };
        let lines = unsafe { GetDIBits(hdc, color, 0, h as u32, buf.as_mut_ptr() as *mut _, &mut bmi, DIB_RGB_COLORS) };
        unsafe { ReleaseDC(std::ptr::null_mut(), hdc) };
        // a 32-bit icon carries its own alpha; one without any is an old style icon that has a
        // mask instead, and cutting the mask out is a different job than this needs
        let any_alpha = buf.chunks_exact(4).any(|px| px[3] != 0);
        if lines == 0 || !any_alpha { None } else { Some((w as u32, h as u32, buf)) }
    };
    unsafe {
        DeleteObject(color);
        if !mask.is_null() {
            DeleteObject(mask);
        }
    }
    out
}

#[cfg(not(windows))]
fn icon_bitmap(_path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    None
}

#[cfg(test)]
mod tests {
    use super::{exe_named_deep, norm, program_of, stems_for};
    use std::path::PathBuf;

    #[test]
    fn the_program_is_read_out_of_the_command_line() {
        assert_eq!(program_of("\"C:\\Program Files\\Steam\\steam.exe\" -silent"), PathBuf::from("C:\\Program Files\\Steam\\steam.exe"));
        assert_eq!(program_of("C:\\Program Files\\App\\app.exe --tray"), PathBuf::from("C:\\Program Files\\App\\app.exe"));
        assert_eq!(program_of("C:\\Tools\\run.exe"), PathBuf::from("C:\\Tools\\run.exe"));
        assert_eq!(program_of("rundll32.exe shell32.dll,StartupTask"), PathBuf::from("rundll32.exe"));
    }

    #[test]
    fn google_answers_to_chrome_and_drive_file_streams_exe() {
        // the DriveFS webview cache is titled "Google": its exe is GoogleDriveFS.exe, two folders
        // and a version down from the Google program folder
        let want = stems_for("Google");
        assert!(want.contains(&"google".to_string()));
        assert!(want.contains(&"googledrivefs".to_string()));
        assert!(want.contains(&"chrome".to_string()));
        // Microsoft Edge's exe is msedge.exe, Visual Studio Code's is Code.exe
        assert!(stems_for("Microsoft Edge").contains(&norm("msedge")));
        assert!(stems_for("Visual Studio Code").contains(&norm("Code")));

        let root = std::env::temp_dir().join(format!("rustysweep-icons-{}", std::process::id()));
        let deep = root.join("Google").join("Drive File Stream").join("135.0.1.0");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("GoogleDriveFS.exe"), b"not a real exe").unwrap();
        std::fs::write(root.join("Google").join("uninstall.exe"), b"x").unwrap();
        let found = exe_named_deep(&root.join("Google"), &want, 2).expect("the DriveFS exe two folders down");
        assert_eq!(found.file_stem().unwrap().to_string_lossy(), "GoogleDriveFS");
        let _ = std::fs::remove_dir_all(&root);
    }
}

