//! rustyfiles' palette (`crates/rf-app/src/theme.rs`, MIT), the subset RustySweep wears so its
//! window reads as a rustyfiles window: translucent washes over the system material, quiet
//! borders, calm secondary text.

#![allow(dead_code)]

use gpui_kit::*;

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub window_bg: Hsla,
    pub titlebar_bg: Hsla,
    pub content_bg: Hsla,
    pub card_bg: Hsla,
    pub border: Hsla,
    /// A hair stronger than [`Self::border`], for the edge of a secondary button.
    pub border_strong: Hsla,
    pub divider: Hsla,
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    pub accent: Hsla,
    pub accent_text: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub selection: Hsla,
    pub selection_border: Hsla,
    pub danger: Hsla,
    pub tile_bg: Hsla,
    /// The window is showing HyperGlass: cards thin out so the blur reads through them and they
    /// catch a light edge.
    pub glass: bool,
    /// Visual effects on (glows, shadows, motion); off when the person picks the plain look.
    pub fx: bool,
    /// Shadows and halos: on in Full, off in Balanced (motion stays) and Off.
    pub glow: bool,
}

fn hex(c: u32) -> Hsla {
    rgb(c).into()
}

fn hexa(c: u32, a: f32) -> Hsla {
    let mut h: Hsla = rgb(c).into();
    h.a = a;
    h
}

fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| -> u32 {
        let x = ((a >> shift) & 0xFF) as f32;
        let y = ((b >> shift) & 0xFF) as f32;
        ((x + (y - x) * t).round() as u32).min(255) << shift
    };
    ch(16) | ch(8) | ch(0)
}

/// light2 (+36% white), dark1 (-15% black), base.
pub fn accent_shades(base: u32) -> (u32, u32, u32) {
    let base = base & 0xFF_FFFF;
    (mix_rgb(base, 0xFF_FFFF, 0.36), mix_rgb(base, 0x000000, 0.15), base)
}

fn accent_on(base: u32) -> Hsla {
    let r = ((base >> 16) & 0xFF) as f32 / 255.0;
    let g = ((base >> 8) & 0xFF) as f32 / 255.0;
    let b = (base & 0xFF) as f32 / 255.0;
    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if lum > 0.62 { hexa(0x000000, 0.90) } else { hex(0xFFFFFF) }
}

/// `#RRGGBB` (3, 6 or 8 hex digits with alpha).
pub fn parse_css_hex(text: &str) -> Option<Hsla> {
    let t = text.trim().trim_start_matches('#');
    let part = |s: &str| u32::from_str_radix(s, 16).ok();
    match t.len() {
        6 => part(t).map(|c| rgb(c).into()),
        8 => {
            let c = part(&t[..6])?;
            let a = u8::from_str_radix(&t[6..], 16).ok()?;
            let mut h: Hsla = rgb(c).into();
            h.a = f32::from(a) / 255.0;
            Some(h)
        }
        3 => {
            let expand: String = t.chars().flat_map(|c| [c, c]).collect();
            part(&expand).map(|c| rgb(c).into())
        }
        _ => None,
    }
}

/// `0xRRGGBB` from `#RRGGBB`.
pub fn parse_hex(text: &str) -> Option<u32> {
    let t = text.trim().trim_start_matches('#');
    (t.len() == 6).then(|| u32::from_str_radix(t, 16).ok()).flatten()
}

impl Palette {
    pub fn light() -> Self {
        Self::light_accent(0x0F766E)
    }

    pub fn light_accent(base: u32) -> Self {
        // Deeper than rustyfiles' dark1 (-15%): the fill of the primary button carries white
        // text, and on a light ground dark1 landed at about 4.1:1. -28% gives 4.6:1.
        let accent = mix_rgb(base, 0x000000, 0.28);
        Self {
            dark: false,
            window_bg: hexa(0xF3F3F3, 0.30),
            titlebar_bg: hexa(0xEBEBEB, 0.0),
            content_bg: hexa(0xFFFFFF, 0.50),
            card_bg: hexa(0xF9F9F9, 0.85),
            tile_bg: hexa(0xFFFFFF, 0.70),
            border: hexa(0x000000, 0.07),
            border_strong: hexa(0x000000, 0.14),
            divider: hexa(0x000000, 0.07),
            text: hexa(0x000000, 0.90),
            text_secondary: hexa(0x000000, 0.72),
            text_tertiary: hexa(0x000000, 0.62),
            accent: hex(accent),
            accent_text: accent_on(accent),
            hover: hexa(0x000000, 0.04),
            pressed: hexa(0x000000, 0.07),
            selection: hexa(0x000000, 0.06),
            selection_border: hexa(accent, 0.55),
            danger: hex(0xC42B1C),
            glass: false,
            fx: true,
            glow: true,
        }
    }

    /// The same palette with another accent: fills, selection edge and text on the accent
    /// follow it, using the same light/dark shade rules as the two constructors.
    pub fn with_accent(mut self, base: u32) -> Palette {
        let accent = if self.dark { accent_shades(base).0 } else { mix_rgb(base, 0x000000, 0.28) };
        self.accent = hex(accent);
        self.accent_text = accent_on(accent);
        self.selection_border = hexa(accent, 0.55);
        self
    }

    pub fn dark() -> Self {
        Self::dark_accent(0x2DD4BF)
    }

    pub fn dark_accent(base: u32) -> Self {
        let accent = accent_shades(base).0;
        Self {
            dark: true,
            window_bg: hexa(0x202020, 0.40),
            titlebar_bg: hexa(0x1C1C1C, 0.0),
            content_bg: hexa(0x141414, 0.45),
            card_bg: hexa(0x2C2C2C, 0.85),
            tile_bg: hexa(0xFFFFFF, 0.0512),
            border: hexa(0xFFFFFF, 0.08),
            border_strong: hexa(0xFFFFFF, 0.15),
            divider: hexa(0xFFFFFF, 0.07),
            text: hexa(0xFFFFFF, 0.94),
            text_secondary: hexa(0xFFFFFF, 0.72),
            text_tertiary: hexa(0xFFFFFF, 0.62),
            accent: hex(accent),
            accent_text: accent_on(accent),
            hover: hexa(0xFFFFFF, 0.06),
            pressed: hexa(0xFFFFFF, 0.10),
            selection: hexa(0xFFFFFF, 0.085),
            selection_border: hexa(accent, 0.55),
            danger: hex(0xFF99A4),
            glass: false,
            fx: true,
            glow: true,
        }
    }

    /// The palette as it sits over HyperGlass (rustyfiles' layering): the window veil thins to
    /// the surface-wash strength, the title bar goes clear, and a card turns into a pane the
    /// frosted desktop shows through instead of an opaque slab. At surface 50 a dark card keeps
    /// about a third of its fill, so the blur reads but white text still holds contrast.
    pub fn over_glass(mut self, surface: u8) -> Self {
        let (w, c) = crate::look::glass_washes(self.dark, surface);
        let v = f32::from(surface.min(100)) / 100.0;
        self.glass = true;
        self.window_bg.a = w;
        self.content_bg.a = c;
        self.titlebar_bg.a = 0.0;
        if self.dark {
            self.card_bg.a = 0.10 + 0.24 * v;
        } else {
            // Light HyperGlass is a milky white frost whatever is behind it (the engine's light tint
            // is white at 70–92 percent), so the window's own ground is already near white. Separate
            // by shade instead of by translucency: white cards raised a step above the ground with
            // their border and shadow, rows a quiet grey inside them rather than white on white.
            self.card_bg = hexa(0xFFFFFF, 0.52 + 0.36 * v);
            self.tile_bg = hexa(0x000000, 0.045);
            self.border = hexa(0x000000, 0.10);
            self.text_secondary = hexa(0x000000, 0.86);
            self.text_tertiary = hexa(0x000000, 0.74);
        }
        self
    }
}
