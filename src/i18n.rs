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
        other => other,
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

/// `in 430,956 files` / `430,956 dosyada` for the line under the big number.
pub fn in_files(n: u64) -> String {
    if tr() {
        format!("{} dosyada", commas(n))
    } else if n == 1 {
        "in 1 file".to_string()
    } else {
        format!("in {} files", commas(n))
    }
}

/// How long the scan took, as a person would say it: `3.6 s` (or `14 s` when it ran long).
pub fn seconds(secs: f32) -> String {
    if secs >= 10.0 {
        format!("{} s", secs.round() as u64)
    } else {
        format!("{:.1} s", (secs * 10.0).round() / 10.0)
    }
}

/// `scanned in 3.6 s` / `3,6 s'de tarandı`, for the line under the big number.
pub fn scanned_in(secs: f32) -> String {
    let s = seconds(secs);
    if tr() {
        format!("{s}'de tarandı")
    } else {
        format!("scanned in {s}")
    }
}

/// Item titles from `rs-core` are English; the fixed ones the app itself names are said in
/// Turkish too. Program names stay as they are (Firefox is Firefox).
pub fn item_title(en: &str) -> String {
    if !tr() {
        return en.to_string();
    }
    if let Some(rest) = en.strip_prefix("Recycle Bin (") {
        return format!("Geri Dönüşüm Kutusu ({rest}");
    }
    let tr_text = match en {
        "Temporary files" => "Geçici dosyalar",
        "Crash dumps" => "Çökme dökümleri",
        "Windows internet cache" => "Windows internet önbelleği",
        "DirectX shader cache" => "DirectX gölgelendirici önbelleği",
        "uv cache" => "uv önbelleği",
        "npm cache" => "npm önbelleği",
        "pip cache" => "pip önbelleği",
        "cargo registry cache" => "cargo kayıt defteri önbelleği",
        "Gradle caches" => "Gradle önbellekleri",
        "Go build cache" => "Go derleme önbelleği",
        "NuGet HTTP cache" => "NuGet HTTP önbelleği",
        "Electron download cache" => "Electron indirme önbelleği",
        "electron-builder cache" => "electron-builder önbelleği",
        "Dart pub cache" => "Dart pub önbelleği",
        "VS Code C++ cache" => "VS Code C++ önbelleği",
        "Playwright browsers" => "Playwright tarayıcıları",
        "JetBrains IDE caches" => "JetBrains IDE önbellekleri",
        other => other,
    };
    tr_text.to_string()
}
