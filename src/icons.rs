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
    let program = program_of(command);
    if !program.is_file() {
        return None;
    }
    let (w, h, bgra) = icon_bitmap(&program)?;
    image_from_bgra(w, h, bgra)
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
    use super::program_of;
    use std::path::PathBuf;

    #[test]
    fn the_program_is_read_out_of_the_command_line() {
        assert_eq!(program_of("\"C:\\Program Files\\Steam\\steam.exe\" -silent"), PathBuf::from("C:\\Program Files\\Steam\\steam.exe"));
        assert_eq!(program_of("C:\\Program Files\\App\\app.exe --tray"), PathBuf::from("C:\\Program Files\\App\\app.exe"));
        assert_eq!(program_of("C:\\Tools\\run.exe"), PathBuf::from("C:\\Tools\\run.exe"));
        assert_eq!(program_of("rundll32.exe shell32.dll,StartupTask"), PathBuf::from("rundll32.exe"));
    }
}
