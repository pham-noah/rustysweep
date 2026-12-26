//! The window's strings: English, and Turkish when look.json or `--lang` asks for it. Item titles
//! and group names from `rs-core` stay English.

use std::sync::atomic::{AtomicBool, Ordering};

static TURKISH: AtomicBool = AtomicBool::new(false);

/// `tr`, `tr-TR` and anything starting with those switch the window to Turkish.
pub fn set_language(lang: Option<&str>) {
    let tr = lang.map(|l| l.trim().to_ascii_lowercase().starts_with("tr")).unwrap_or(false);
    TURKISH.store(tr, Ordering::Relaxed);
}

pub fn tr() -> bool {
    TURKISH.load(Ordering::Relaxed)
}

/// English, or the Turkish text when the window speaks Turkish.
pub fn t<'a>(en: &'a str, tr_text: &'a str) -> &'a str {
    if tr() { tr_text } else { en }
}

pub fn group_title(en: &'static str) -> &'static str {
    match en {
        "Browsers" => t("Browsers", "Tarayıcılar"),
        "Applications" => t("Applications", "Uygulamalar"),
        "Graphics" => t("Graphics", "Grafik"),
        "Windows" => t("Windows", "Windows"),
        "Development tools" => t("Development tools", "Geliştirme araçları"),
        "Recycle Bin" => t("Recycle Bin", "Geri Dönüşüm Kutusu"),
        other => match other {
            "Browsers" => "Browsers",
            _ => other,
        },
    }
}

pub fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn files_word(n: u64) -> String {
    if n == 1 {
        if tr() { "1 dosya".to_string() } else { "1 file".to_string() }
    } else if tr() {
        format!("{} dosya", commas(n))
    } else {
        format!("{} files", commas(n))
    }
}
