//! rustyfiles' `look.json` (docs/addons.md, "the look"): the theme and its resolved colours, the
//! accent, the interface font and its size, the window material (HyperGlass with its five values)
//! and the language. Read when the window starts and followed while it is open.
//!
//! Where it is: `RUSTYFILES_LOOK` when rustyfiles started the program, otherwise `look.json` two
//! folders above the program's folder (`<add-ons folder>\<id>\<version>` -> `<add-ons folder>`).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use gpui_kit::{Hsla, WindowBackgroundAppearance, rgb};
use serde::Deserialize;

use crate::palette::{Palette, parse_css_hex, parse_hex};

/// Windows 11 22H2 is the first with DWM backdrops (`DWMWA_SYSTEMBACKDROP_TYPE`); before it the
/// material falls back to Solid, as in rustyfiles.
const MATERIALS_BUILD: u32 = 22621;

/// rustyfiles' own defaults for the HyperGlass numbers, for a file that omits them.
pub const DEFAULT_HG: [u8; 5] = [52, 50, 67, 62, 50];

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct GlassValues {
    pub frost: Option<u8>,
    pub tint: Option<u8>,
    pub refraction: Option<u8>,
    pub saturation: Option<u8>,
    pub surface: Option<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct LookColors {
    pub window: Option<String>,
    pub sidebar: Option<String>,
    pub content: Option<String>,
    pub card: Option<String>,
    pub text: Option<String>,
    pub text_secondary: Option<String>,
    pub text_tertiary: Option<String>,
    pub border: Option<String>,
    pub divider: Option<String>,
    pub accent: Option<String>,
    pub accent_text: Option<String>,
    pub hover: Option<String>,
    pub pressed: Option<String>,
    pub selection: Option<String>,
    pub danger: Option<String>,
}

/// The file's layout; a new field does not raise `version`, a changed meaning does. Read what is
/// known, ignore the rest.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct LookFile {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub theme_setting: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub accent: Option<String>,
    #[serde(default)]
    pub font: Option<String>,
    #[serde(default)]
    pub text_percent: Option<u16>,
    #[serde(default)]
    pub material: Option<String>,
    #[serde(default)]
    pub glass: Option<GlassValues>,
    #[serde(default)]
    pub colors: Option<LookColors>,
}

/// The resolved look the window draws with.
#[derive(Clone)]
pub struct Look {
    pub dark: bool,
    #[allow(dead_code)]
    pub accent_base: u32,
    pub hg: [u8; 5],
    /// Ask HyperGlass (`rf-glass`) for the window.
    pub glass: bool,
    /// What GPUI is asked for while the glass is not up, and for good when `glass` is false.
    pub material: WindowBackgroundAppearance,
    pub palette: Palette,
    pub font_family: Option<String>,
    pub text_px: f32,
    pub language: Option<String>,
    /// The HyperGlass surface wash strength (the fifth number).
    pub surface: u8,
}

/// The current Windows build, so Mica is asked for only where Windows has it. 0 if it cannot be read.
#[cfg(windows)]
pub fn windows_build() -> u32 {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

    let subkey: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0".encode_utf16().collect();
    let name: Vec<u16> = "CurrentBuildNumber\0".encode_utf16().collect();
    let mut buf = [0u16; 32];
    let mut size = (buf.len() * 2) as u32;
    let mut kind = 0u32;
    let r = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, &mut kind, buf.as_mut_ptr() as *mut _, &mut size)
    };
    if r == 0 {
        let len = (size as usize / 2).saturating_sub(1);
        String::from_utf16_lossy(&buf[..len]).trim().parse::<u32>().unwrap_or(0)
    } else {
        0
    }
}

#[cfg(not(windows))]
pub fn windows_build() -> u32 {
    0
}

/// Where the look file is: `RUSTYFILES_LOOK` when set, else `look.json` two folders above the
/// program's folder. Pure.
pub fn resolve_path(env: Option<&OsStr>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = env.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let dir = exe_dir?;
    Some(dir.parent()?.parent()?.join("look.json"))
}

/// Reads and parses `path`. `None` when the file is missing or is not a look file (a broken file
/// must not take the window down).
pub fn load(path: &Path) -> Option<LookFile> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<LookFile>(&text).ok()
}

pub fn material_for(name: &str, build: u32) -> (WindowBackgroundAppearance, bool) {
    let modern = build == 0 || build >= MATERIALS_BUILD;
    match name.trim().to_ascii_lowercase().as_str() {
        "glass" => (WindowBackgroundAppearance::Blurred, true),
        "acrylic" => (WindowBackgroundAppearance::Blurred, false),
        "mica_alt" if modern => (WindowBackgroundAppearance::MicaAltBackdrop, false),
        "mica" if modern => (WindowBackgroundAppearance::MicaBackdrop, false),
        _ => (WindowBackgroundAppearance::Opaque, false),
    }
}

fn over_ground(over: Hsla, ground: u32) -> Hsla {
    let c: gpui_kit::Rgba = rgb(ground);
    let o: gpui_kit::Rgba = over.into();
    let a = o.a.clamp(0.0, 1.0);
    let mix = |x: f32, y: f32| x * (1.0 - a) + y * a;
    let g = gpui_kit::Rgba { r: mix(c.r, o.r), g: mix(c.g, o.g), b: mix(c.b, o.b), a: 1.0 };
    let mut out: Hsla = g.into();
    out.a = 1.0;
    out
}

fn build_palette(theme: &str, accent_base: Option<u32>) -> (bool, Palette) {
    let dark = !theme.eq_ignore_ascii_case("light");
    let p = match (dark, accent_base) {
        (true, Some(b)) => Palette::dark_accent(b),
        (true, None) => Palette::dark(),
        (false, Some(b)) => Palette::light_accent(b),
        (false, None) => Palette::light(),
    };
    (dark, p)
}

/// The look for a parsed `look.json` on a Windows build. Pure.
pub fn resolve(f: &LookFile, build: u32) -> Look {
    let theme = f.theme.as_deref().unwrap_or("dark");
    let black = theme.eq_ignore_ascii_case("black");
    let accent_base = f
        .accent
        .as_deref()
        .and_then(parse_hex)
        .or_else(|| f.colors.as_ref().and_then(|c| c.accent.as_deref()).and_then(parse_hex));
    let (dark, mut p) = build_palette(theme, accent_base);
    let mat_name = f.material.as_deref().unwrap_or("solid");
    let (material, glass) = if black { (WindowBackgroundAppearance::Opaque, false) } else { material_for(mat_name, build) };
    let solid = material == WindowBackgroundAppearance::Opaque;
    let ground = if black {
        0x000000
    } else if dark {
        0x202020
    } else {
        0xF3F3F3
    };
    if black || solid {
        let mut w: Hsla = rgb(ground).into();
        w.a = 1.0;
        p.window_bg = w;
    }
    if let Some(c) = f.colors.as_ref() {
        let set = |field: &mut Hsla, value: &Option<String>| {
            if let Some(h) = value.as_deref().and_then(parse_css_hex) {
                *field = h;
            }
        };
        set(&mut p.content_bg, &c.content);
        set(&mut p.card_bg, &c.card);
        set(&mut p.text, &c.text);
        set(&mut p.text_secondary, &c.text_secondary);
        set(&mut p.text_tertiary, &c.text_tertiary);
        set(&mut p.border, &c.border);
        set(&mut p.divider, &c.divider);
        set(&mut p.accent, &c.accent);
        set(&mut p.accent_text, &c.accent_text);
        set(&mut p.hover, &c.hover);
        set(&mut p.pressed, &c.pressed);
        set(&mut p.selection, &c.selection);
        set(&mut p.danger, &c.danger);
        p.selection_border = Hsla { a: 0.55, ..p.accent };
        if let Some(w) = c.window.as_deref().and_then(parse_css_hex) {
            p.window_bg = if black || solid { over_ground(w, ground) } else { w };
        }
    }
    let accent_base = accent_base.unwrap_or(0x2DD4BF);
    let mut hg = DEFAULT_HG;
    if let Some(g) = f.glass.as_ref() {
        hg = [
            g.frost.unwrap_or(hg[0]),
            g.tint.unwrap_or(hg[1]),
            g.refraction.unwrap_or(hg[2]),
            g.saturation.unwrap_or(hg[3]),
            g.surface.unwrap_or(hg[4]),
        ];
    }
    let text_percent = f.text_percent.map(|v| v.clamp(75, 125)).unwrap_or(100);
    Look {
        dark,
        accent_base,
        hg,
        glass,
        material,
        palette: p,
        font_family: f.font.clone().filter(|s| !s.trim().is_empty()),
        text_px: 16.0 * f32::from(text_percent) / 100.0,
        language: f.language.clone().filter(|s| !s.trim().is_empty()),
        surface: hg[4],
    }
}

/// The look without a `look.json`: the `--theme` argument (`light`, `dark`, `black`, or
/// `system`/absent = Windows' own light or dark) and Mica where Windows has materials.
pub fn fallback(theme_arg: Option<&str>, system_dark: bool, build: u32) -> Look {
    let theme = match theme_arg.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("light") => "light",
        Some("dark") => "dark",
        Some("black") => "black",
        _ => {
            if system_dark {
                "dark"
            } else {
                "light"
            }
        }
    };
    let black = theme == "black";
    let (dark, mut p) = build_palette(theme, None);
    let (material, _) = if black { (WindowBackgroundAppearance::Opaque, false) } else { material_for("mica", build) };
    let ground = if black {
        0x000000
    } else if dark {
        0x202020
    } else {
        0xF3F3F3
    };
    if black || material == WindowBackgroundAppearance::Opaque {
        let mut w: Hsla = rgb(ground).into();
        w.a = 1.0;
        p.window_bg = w;
    }
    Look {
        dark,
        accent_base: if dark { 0x2DD4BF } else { 0x0F766E },
        hg: DEFAULT_HG,
        glass: false,
        material,
        palette: p,
        font_family: None,
        text_px: 16.0,
        language: None,
        surface: DEFAULT_HG[4],
    }
}

/// The fills of the window and content veils over HyperGlass, from the surface wash strength
/// (rustyfiles' `theme.rs`): 0 is clear, 50 the half value, 100 the full one.
pub fn glass_washes(dark: bool, surface: u8) -> (f32, f32) {
    let ((w50, c50), (w100, c100)) = if dark { ((0.18, 0.22), (0.40, 0.45)) } else { ((0.20, 0.35), (0.30, 0.50)) };
    let v = f32::from(surface.min(100));
    let lerp = |a: f32, b: f32, t: f32| a * (1.0 - t) + b * t;
    if v <= 50.0 {
        let t = v / 50.0;
        (lerp(0.0, w50, t), lerp(0.0, c50, t))
    } else {
        let t = (v - 50.0) / 50.0;
        (lerp(w50, w100, t), lerp(c50, c100, t))
    }
}

/// The opacity of the bar over the glass (rustyfiles' `bar_bg`), so labels on it stay readable.
pub fn glass_bar_wash(surface: u8) -> f32 {
    0.35 + 0.45 * f32::from(surface.min(100)) / 100.0
}

/// One look file watched while the window runs: its last text, so a rewrite (or a removal) is
/// noticed without re-applying the same look.
pub struct Watch {
    path: Option<PathBuf>,
    text: Option<String>,
}

impl Watch {
    pub fn new(path: Option<PathBuf>) -> Self {
        let text = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
        Self { path, text }
    }

    /// Reads the file again; returns the new text (`None` = gone or unreadable) only when it
    /// differs from what was last seen. `None` at the outer level means nothing changed.
    pub fn poll(&mut self) -> Option<Option<String>> {
        let path = self.path.as_ref()?;
        let text = std::fs::read_to_string(path).ok();
        if text == self.text {
            return None;
        }
        self.text = text.clone();
        Some(text)
    }
}


/// What the window shows when the person picks a theme in RustySweep's own Settings: `dark`,
/// `light`, `hyperglass`, or `None` to follow what rustyfiles handed over. Language, font,
/// text size and the glass numbers stay as the look file set them.
pub fn theme_override(base: Look, theme: Option<&str>, build: u32) -> Look {
    let mut out = match theme {
        None | Some("normal") => fallback(Some("dark"), false, build),
        Some("dark") => fallback(Some("dark"), false, build),
        Some("light") => fallback(Some("light"), false, build),
        Some("hyperglass") => {
            let mut l = fallback(Some("dark"), false, build);
            l.glass = true;
            l.material = WindowBackgroundAppearance::Transparent;
            l
        }
        _ => return base,
    };
    out.language = base.language;
    out.font_family = base.font_family;
    out.text_px = base.text_px;
    out.hg = base.hg;
    out.surface = base.surface;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"{
      "version": 1, "theme": "dark", "language": "tr", "accent": "#29F7FF",
      "font": "Segoe UI Variable Text", "text_percent": 112, "material": "glass",
      "glass": { "frost": 40, "tint": 60, "refraction": 70, "saturation": 80, "surface": 30 },
      "colors": { "window": "#20202066", "content": "#14141473", "text": "#FFFFFFF0",
        "accent": "#29F7FF", "accent_text": "#000000E6", "danger": "#FF99A4" }
    }"##;

    #[test]
    fn the_documented_file_parses_and_resolves() {
        let f: LookFile = serde_json::from_str(SAMPLE).unwrap();
        let r = resolve(&f, 26100);
        assert!(r.glass && r.dark);
        assert_eq!(r.material, WindowBackgroundAppearance::Blurred);
        assert_eq!(r.hg, [40, 60, 70, 80, 30]);
        assert_eq!(r.accent_base, 0x29F7FF);
        assert_eq!(r.font_family.as_deref(), Some("Segoe UI Variable Text"));
        assert_eq!(r.text_px, 16.0 * 1.12);
        assert!((r.palette.window_bg.a - 0x66 as f32 / 255.0).abs() < 0.01);
        assert!(r.palette.accent.a > 0.9);
    }

    #[test]
    fn black_is_opaque_and_never_glass() {
        let f: LookFile = serde_json::from_str(r##"{"theme":"black","material":"glass"}"##).unwrap();
        let r = resolve(&f, 26100);
        assert!(!r.glass);
        assert_eq!(r.material, WindowBackgroundAppearance::Opaque);
        assert_eq!(r.palette.window_bg.a, 1.0);
    }

    #[test]
    fn mica_needs_windows_11_22h2_and_falls_back_to_solid() {
        assert_eq!(material_for("mica", 19045), (WindowBackgroundAppearance::Opaque, false));
        assert_eq!(material_for("mica", 22621), (WindowBackgroundAppearance::MicaBackdrop, false));
        assert_eq!(material_for("acrylic", 19045), (WindowBackgroundAppearance::Blurred, false));
        assert_eq!(material_for("glass", 19045), (WindowBackgroundAppearance::Blurred, true));
    }

    #[test]
    fn fallback_follows_the_theme_flag_or_the_system() {
        let r = fallback(Some("light"), true, 22621);
        assert!(!r.dark);
        let r = fallback(None, true, 22621);
        assert!(r.dark);
        let r = fallback(Some("black"), false, 22621);
        assert_eq!(r.material, WindowBackgroundAppearance::Opaque);
    }

    #[test]
    fn a_rewritten_file_is_noticed_once_per_change() {
        let dir = std::env::temp_dir().join(format!("rustysweep-look-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("look.json");
        std::fs::write(&path, r#"{"theme":"dark"}"#).unwrap();
        let mut w = Watch::new(Some(path.clone()));
        assert!(w.poll().is_none());
        std::fs::write(&path, r#"{"theme":"light"}"#).unwrap();
        assert!(matches!(w.poll(), Some(Some(_))));
        assert!(w.poll().is_none());
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(w.poll(), Some(None)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
