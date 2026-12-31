//! The window's strings: English, Turkish, German, Spanish and Korean, chosen by look.json's
//! `language` or `--lang`. Item titles and group names from `rs-core` stay English unless the
//! table here names them; program names (Firefox, Brave, Discord) are never translated.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Tr,
    De,
    Es,
    Ko,
}

static LANG: AtomicU8 = AtomicU8::new(0);

/// `tr` (or `tr-TR`) switches the window to Turkish, `de` to German, `es` to Spanish, `ko` to
/// Korean; anything else is English.
pub fn set_language(lang: Option<&str>) {
    let l = match lang.map(|l| l.trim().to_ascii_lowercase()) {
        Some(s) if s.starts_with("tr") => Lang::Tr,
        Some(s) if s.starts_with("de") => Lang::De,
        Some(s) if s.starts_with("es") => Lang::Es,
        Some(s) if s.starts_with("ko") => Lang::Ko,
        _ => Lang::En,
    };
    LANG.store(l as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::Tr,
        2 => Lang::De,
        3 => Lang::Es,
        4 => Lang::Ko,
        _ => Lang::En,
    }
}

/// One string in the five languages the window speaks, in the order English, Turkish, German,
/// Spanish, Korean. Every call site names all five, so a label cannot be added in one language
/// only.
pub fn t(en: &'static str, tr_text: &'static str, de: &'static str, es: &'static str, ko: &'static str) -> &'static str {
    match lang() {
        Lang::En => en,
        Lang::Tr => tr_text,
        Lang::De => de,
        Lang::Es => es,
        Lang::Ko => ko,
    }
}

pub fn group_title(en: &'static str) -> &'static str {
    match en {
        "Browsers" => t("Browsers", "Tarayıcılar", "Browser", "Navegadores", "브라우저"),
        "Applications" => t("Applications", "Uygulamalar", "Anwendungen", "Aplicaciones", "앱"),
        "Graphics" => t("Graphics", "Grafik", "Grafik", "Gráficos", "그래픽"),
        "Windows" => t("Windows", "Windows", "Windows", "Windows", "Windows"),
        "Development tools" => t("Development tools", "Geliştirme araçları", "Entwicklungswerkzeuge", "Herramientas de desarrollo", "개발 도구"),
        "Recycle Bin" => t("Recycle Bin", "Geri Dönüşüm Kutusu", "Papierkorb", "Papelera de reciclaje", "휴지통"),
        other => other,
    }
}

/// `430,956` in English, Spanish and Korean, `430.956` in Turkish and German.
pub fn commas(n: u64) -> String {
    let sep = match lang() {
        Lang::Tr | Lang::De => '.',
        Lang::En | Lang::Es | Lang::Ko => ',',
    };
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// `in 430,956 files`, `430.956 dosyada`, `in 430.956 Dateien`, `en 430,956 archivos`, `파일 430,956개`.
pub fn in_files(n: u64) -> String {
    let c = commas(n);
    match lang() {
        Lang::Tr => format!("{c} dosyada"),
        Lang::De if n == 1 => "in 1 Datei".to_string(),
        Lang::De => format!("in {c} Dateien"),
        Lang::Es if n == 1 => "en 1 archivo".to_string(),
        Lang::Es => format!("en {c} archivos"),
        Lang::Ko => format!("파일 {c}개"),
        Lang::En if n == 1 => "in 1 file".to_string(),
        Lang::En => format!("in {c} files"),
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

/// `scanned in 3.6 s`, `3,6 s'de tarandı`, `in 3,6 s gescannt`, `analizado en 3,6 s`, `스캔 시간 3.6초`.
pub fn scanned_in(secs: f32) -> String {
    let s = seconds(secs);
    match lang() {
        Lang::Tr => format!("{s}'de tarandı"),
        Lang::De => format!("in {s} gescannt"),
        Lang::Es => format!("analizado en {s}"),
        Lang::Ko => format!("스캔 시간 {}초", s.strip_suffix(" s").unwrap_or(&s)),
        Lang::En => format!("scanned in {s}"),
    }
}

/// A title from `rs-core` in the window's language: the fixed ones the table names are
/// translated (Recycle Bin gets the drive back in the parenthesis), the rest stay as they are.
pub fn item_title(en: &str) -> String {
    if let Some(rest) = en.strip_prefix("Recycle Bin (") {
        return match lang() {
            Lang::En => en.to_string(),
            Lang::Tr => format!("Geri Dönüşüm Kutusu ({rest}"),
            Lang::De => format!("Papierkorb ({rest}"),
            Lang::Es => format!("Papelera de reciclaje ({rest}"),
            Lang::Ko => format!("휴지통 ({rest}"),
        };
    }
    match en {
        "Temporary files" => t("Temporary files", "Geçici dosyalar", "Temporäre Dateien", "Archivos temporales", "임시 파일").to_string(),
        "Crash dumps" => t("Crash dumps", "Çökme dökümleri", "Absturzabbilder", "Volcados de errores", "충돌 덤프").to_string(),
        "Windows internet cache" => t("Windows internet cache", "Windows internet önbelleği", "Windows-Internetcache", "Caché de Internet de Windows", "Windows 인터넷 캐시").to_string(),
        "DirectX shader cache" => t("DirectX shader cache", "DirectX gölgelendirici önbelleği", "DirectX-Shader-Cache", "Caché de sombreadores de DirectX", "DirectX 셰이더 캐시").to_string(),
        "Windows Error Reporting queue" => t("Windows Error Reporting queue", "Windows Hata Bildirimi kuyruğu", "Windows-Fehlerberichtswarteschlange", "Cola de informes de errores de Windows", "Windows 오류 보고 대기열").to_string(),
        "npm cache (roaming)" => t("npm cache (roaming)", "npm önbelleği (gezici)", "npm-Cache (Roaming)", "Caché de npm (itinerancia)", "npm 캐시(로밍)").to_string(),
        "Yarn cache" => t("Yarn cache", "Yarn önbelleği", "Yarn-Cache", "Caché de Yarn", "Yarn 캐시").to_string(),
        "pnpm store" => t("pnpm store", "pnpm deposu", "pnpm-Speicher", "Almacén de pnpm", "pnpm 저장소").to_string(),
        "uv cache" => t("uv cache", "uv önbelleği", "uv-Cache", "Caché de uv", "uv 캐시").to_string(),
        "npm cache" => t("npm cache", "npm önbelleği", "npm-Cache", "Caché de npm", "npm 캐시").to_string(),
        "pip cache" => t("pip cache", "pip önbelleği", "pip-Cache", "Caché de pip", "pip 캐시").to_string(),
        "cargo registry cache" => t("cargo registry cache", "cargo kayıt defteri önbelleği", "cargo-Registry-Cache", "Caché del registro de cargo", "cargo 레지스트리 캐시").to_string(),
        "Gradle caches" => t("Gradle caches", "Gradle önbellekleri", "Gradle-Caches", "Cachés de Gradle", "Gradle 캐시").to_string(),
        "Go build cache" => t("Go build cache", "Go derleme önbelleği", "Go-Build-Cache", "Caché de compilación de Go", "Go 빌드 캐시").to_string(),
        "NuGet HTTP cache" => t("NuGet HTTP cache", "NuGet HTTP önbelleği", "NuGet-HTTP-Cache", "Caché HTTP de NuGet", "NuGet HTTP 캐시").to_string(),
        "Electron download cache" => t("Electron download cache", "Electron indirme önbelleği", "Electron-Download-Cache", "Caché de descargas de Electron", "Electron 다운로드 캐시").to_string(),
        "electron-builder cache" => t("electron-builder cache", "electron-builder önbelleği", "electron-builder-Cache", "Caché de electron-builder", "electron-builder 캐시").to_string(),
        "Dart pub cache" => t("Dart pub cache", "Dart pub önbelleği", "Dart-pub-Cache", "Caché de pub de Dart", "Dart pub 캐시").to_string(),
        "VS Code C++ cache" => t("VS Code C++ cache", "VS Code C++ önbelleği", "VS-Code-C++-Cache", "Caché C++ de VS Code", "VS Code C++ 캐시").to_string(),
        "Playwright browsers" => t("Playwright browsers", "Playwright tarayıcıları", "Playwright-Browser", "Navegadores de Playwright", "Playwright 브라우저").to_string(),
        "JetBrains IDE caches" => t("JetBrains IDE caches", "JetBrains IDE önbellekleri", "JetBrains-IDE-Caches", "Cachés de JetBrains IDE", "JetBrains IDE 캐시").to_string(),
        other => other.to_string(),
    }
}

// ------------------------------------------------------------ sentences ---- //

/// The word a list of two names joins with: `Brave and Helium`.
pub fn and_word() -> &'static str {
    t("and", "ve", "und", "y", "및")
}

/// `Brave and 2 more` when more than three programs are open at once.
pub fn and_more(names: &str, more: usize) -> String {
    match lang() {
        Lang::En => format!("{names} and {more} more"),
        Lang::Tr => format!("{names} ve {more} diğerleri"),
        Lang::De => format!("{names} und {more} weitere"),
        Lang::Es => format!("{names} y {more} más"),
        Lang::Ko => format!("{names} 외 {more}개"),
    }
}

/// `Brave is open. Close it for 1.2 GB more.` (plural when several are named).
pub fn open_hint(who: &str, one: bool, extra: &str) -> String {
    match (lang(), one) {
        (Lang::En, true) => format!("{who} is open. Close it for {extra} more."),
        (Lang::En, false) => format!("{who} are open. Close them for {extra} more."),
        (Lang::Tr, _) => format!("{who} açık. Kapatırsan {extra} daha boşalır."),
        (Lang::De, true) => format!("{who} ist geöffnet. Schließe es für {extra} mehr."),
        (Lang::De, false) => format!("{who} sind geöffnet. Schließe sie für {extra} mehr."),
        (Lang::Es, true) => format!("{who} está abierto. Ciérralo para {extra} más."),
        (Lang::Es, false) => format!("{who} están abiertos. Ciérralos para {extra} más."),
        (Lang::Ko, _) => format!("{who} 실행 중이에요. 닫으면 {extra} 더 확보할 수 있어요."),
    }
}

/// The question behind the one button: how much, from how many folders.
pub fn confirm_ask(freed: &str, folders: usize) -> String {
    match lang() {
        Lang::En => format!("Free {freed} from {folders} cache folders? The folders stay. Files in use are left alone."),
        Lang::Tr => format!("{folders} önbellek klasöründen {freed} boşaltılsın mı? Klasörler kalır. Kullanımda olan dosyalara dokunulmaz."),
        Lang::De => format!("{freed} aus {folders} Cache-Ordnern freigeben? Die Ordner bleiben. Benutzte Dateien werden nicht angefasst."),
        Lang::Es => format!("¿Liberar {freed} de {folders} carpetas de caché? Las carpetas se quedan. Los archivos en uso no se tocan."),
        Lang::Ko => format!("캐시 폴더 {folders}개에서 {freed} 공간을 확보할까요? 폴더는 그대로 남고, 사용 중인 파일은 건드리지 않아요."),
    }
}

/// The result card's headline: `Freed 4.2 MB`.
pub fn freed(bytes: &str) -> String {
    match lang() {
        Lang::En => format!("Freed {bytes}"),
        Lang::Tr => format!("{bytes} boşaltıldı"),
        Lang::De => format!("{bytes} freigegeben"),
        Lang::Es => format!("{bytes} liberados"),
        Lang::Ko => format!("{bytes} 확보 완료"),
    }
}

/// `C: now has 142.4 GB free.`
pub fn drive_free(drive: &str, free: &str) -> String {
    match lang() {
        Lang::En => format!("{drive} now has {free} free."),
        Lang::Tr => format!("{drive} sürücüsünde artık {free} boş."),
        Lang::De => format!("{drive} hat jetzt {free} frei."),
        Lang::Es => format!("{drive} ahora tiene {free} libres."),
        Lang::Ko => format!("{drive} 드라이브에 이제 {free} 여유 공간이 있어요."),
    }
}

/// `Picked 4.2 MB of 336.1 MB` above the list.
pub fn picked(picked_bytes: &str, total: &str) -> String {
    match lang() {
        Lang::En => format!("Picked {picked_bytes} of {total}"),
        Lang::Tr => format!("Seçilen: {picked_bytes} / {total}"),
        Lang::De => format!("Gewählt: {picked_bytes} von {total}"),
        Lang::Es => format!("Marcado: {picked_bytes} de {total}"),
        Lang::Ko => format!("선택됨: {picked_bytes} / {total}"),
    }
}

/// The folded line for caches under 5 MB: `+ 3 small items (2.1 MB), included`.
pub fn small_items(count: usize, bytes: &str) -> String {
    match (lang(), count) {
        (Lang::En, 1) => format!("+ 1 small item ({bytes}), included"),
        (Lang::En, n) => format!("+ {n} small items ({bytes}), included"),
        (Lang::Tr, n) => format!("+ {n} küçük öğe ({bytes}), toplama dahil"),
        (Lang::De, 1) => format!("+ 1 kleiner Eintrag ({bytes}), einbezogen"),
        (Lang::De, n) => format!("+ {n} kleine Einträge ({bytes}), einbezogen"),
        (Lang::Es, 1) => format!("+ 1 elemento pequeño ({bytes}), incluido"),
        (Lang::Es, n) => format!("+ {n} elementos pequeños ({bytes}), incluidos"),
        (Lang::Ko, n) => format!("+ 작은 항목 {n}개 ({bytes}) 포함"),
    }
}

/// What the clean log adds up to: `Freed so far: 4.2 GB in all, last clean 2026-12-27.`
pub fn receipt(freed_total: &str, date: &str) -> String {
    match lang() {
        Lang::En => format!("Freed so far: {freed_total} in all, last clean {date}."),
        Lang::Tr => format!("Şimdiye kadar {freed_total} boşaltıldı, son temizlik {date}."),
        Lang::De => format!("Bisher freigegeben: {freed_total} insgesamt, letzte Bereinigung {date}."),
        Lang::Es => format!("Liberado hasta ahora: {freed_total} en total, última limpieza {date}."),
        Lang::Ko => format!("지금까지 총 {freed_total} 확보, 마지막 정리 {date}."),
    }
}

/// The memory page's headline tail: `in use of 17.1 GB`.
pub fn in_use_of(total: &str) -> String {
    match lang() {
        Lang::En => format!("in use of {total}"),
        Lang::Tr => format!("kullanımda, toplam {total}"),
        Lang::De => format!("in Benutzung von {total}"),
        Lang::Es => format!("en uso de {total}"),
        Lang::Ko => format!("사용 중 (전체 {total})"),
    }
}

/// `Committed 12.4 GB of 43.9 GB`.
pub fn committed(used: &str, limit: &str) -> String {
    match lang() {
        Lang::En => format!("Committed {used} of {limit}"),
        Lang::Tr => format!("Taahhüt edilen: {used} / {limit}"),
        Lang::De => format!("Zugesichert: {used} von {limit}"),
        Lang::Es => format!("Confirmado: {used} de {limit}"),
        Lang::Ko => format!("커밋됨: {used} / {limit}"),
    }
}

/// `Paged pool 921 MB, nonpaged pool 704 MB`: the two pools Windows kernel drivers allocate from.
pub fn pools(paged: &str, nonpaged: &str) -> String {
    match lang() {
        Lang::En => format!("Paged pool {paged}, nonpaged pool {nonpaged}"),
        Lang::Tr => format!("Disk belleği havuzu {paged}, disk dışı havuz {nonpaged}"),
        Lang::De => format!("Ausgelagerter Pool {paged}, nicht ausgelagerter Pool {nonpaged}"),
        Lang::Es => format!("Grupo paginado {paged}, grupo no paginado {nonpaged}"),
        Lang::Ko => format!("페이징 풀 {paged}, 비페이징 풀 {nonpaged}"),
    }
}

/// `1,234 of 56,789 files`: how far the clean that is running has come.
pub fn cleaning_files(done: u64, total: u64) -> String {
    let a = commas(done);
    let b = commas(total);
    match lang() {
        Lang::En => format!("{a} of {b} files"),
        Lang::Tr => format!("{b} dosyadan {a}"),
        Lang::De => format!("{a} von {b} Dateien"),
        Lang::Es => format!("{a} de {b} archivos"),
        Lang::Ko => format!("파일 {b}개 중 {a}개"),
    }
}

/// `13 of 79 caches counted so far`: how far the Disk scan that is running has come.
pub fn scanning_caches(done: usize, total: usize) -> String {
    let a = commas(done as u64);
    let b = commas(total as u64);
    match (lang(), total) {
        (Lang::En, 1) => format!("{a} of 1 cache counted so far"),
        (Lang::En, _) => format!("{a} of {b} caches counted so far"),
        (Lang::Tr, _) => format!("{b} önbellekten {a} tanesi sayıldı"),
        (Lang::De, 1) => format!("{a} von 1 Cache gezählt"),
        (Lang::De, _) => format!("{a} von {b} Caches gezählt"),
        (Lang::Es, 1) => format!("{a} de 1 caché contada"),
        (Lang::Es, _) => format!("{a} de {b} cachés contadas"),
        (Lang::Ko, _) => format!("캐시 {b}개 중 {a}개 셈"),
    }
}

/// `12,345 folders so far`: how far the Large files walk has come.
pub fn scanning_folders(folders: u64) -> String {
    let c = commas(folders);
    match (lang(), folders) {
        (Lang::En, 1) => "1 folder so far".to_string(),
        (Lang::En, _) => format!("{c} folders so far"),
        (Lang::Tr, _) => format!("şimdiye kadar {c} klasör"),
        (Lang::De, 1) => "bisher 1 Ordner".to_string(),
        (Lang::De, _) => format!("bisher {c} Ordner"),
        (Lang::Es, 1) => "1 carpeta hasta ahora".to_string(),
        (Lang::Es, _) => format!("{c} carpetas hasta ahora"),
        (Lang::Ko, _) => format!("지금까지 폴더 {c}개"),
    }
}

/// The mark on a program that has asked for `Up 1.2 GB` more since the page was opened.
pub fn growth_chip(delta: &str) -> String {
    match lang() {
        Lang::En => format!("Up {delta}"),
        Lang::Tr => format!("{delta} arttı"),
        Lang::De => format!("{delta} mehr"),
        Lang::Es => format!("{delta} más"),
        Lang::Ko => format!("{delta} 증가"),
    }
}

/// `13 of 19 start at sign-in`: how many of the listed startup entries are on.
pub fn startup_count(on: usize, total: usize) -> String {
    match (lang(), on) {
        (Lang::En, 1) => format!("1 of {total} starts at sign-in"),
        (Lang::En, _) => format!("{on} of {total} start at sign-in"),
        (Lang::Tr, _) => format!("{total} girdiden {on} tanesi oturum açılışında başlıyor"),
        (Lang::De, 1) => format!("1 von {total} startet bei der Anmeldung"),
        (Lang::De, _) => format!("{on} von {total} starten bei der Anmeldung"),
        (Lang::Es, 1) => format!("1 de {total} se inicia al iniciar sesión"),
        (Lang::Es, _) => format!("{on} de {total} se inician al iniciar sesión"),
        (Lang::Ko, _) => format!("{total}개 중 {on}개가 로그인 시 시작돼요"),
    }
}

/// `Reading the drive… 12,345 folders, 67,890 files so far.` while the Usage page walks a drive.
pub fn usage_reading(folders: u64, files: u64) -> String {
    let f = commas(folders);
    let g = commas(files);
    match lang() {
        Lang::En => format!("Reading the drive… {f} folders, {g} files so far."),
        Lang::Tr => format!("Sürücü okunuyor… şimdiye kadar {f} klasör, {g} dosya."),
        Lang::De => format!("Laufwerk wird gelesen… bisher {f} Ordner, {g} Dateien."),
        Lang::Es => format!("Leyendo la unidad… {f} carpetas y {g} archivos hasta ahora."),
        Lang::Ko => format!("드라이브를 읽는 중… 지금까지 폴더 {f}개, 파일 {g}개."),
    }
}

/// `5 folders, 2 files directly here` under a folder's total on the Usage page.
pub fn usage_here(folders: usize, files: u64) -> String {
    let f = commas(folders as u64);
    let g = commas(files);
    match (lang(), folders, files) {
        (Lang::En, 1, 1) => "1 folder, 1 file directly here".to_string(),
        (Lang::En, 1, _) => format!("1 folder, {g} files directly here"),
        (Lang::En, _, 1) => format!("{f} folders, 1 file directly here"),
        (Lang::En, _, _) => format!("{f} folders, {g} files directly here"),
        (Lang::Tr, _, _) => format!("{f} klasör, {g} dosya doğrudan burada"),
        (Lang::De, _, _) => format!("{f} Ordner, {g} Dateien direkt hier"),
        (Lang::Es, 1, 1) => "1 carpeta, 1 archivo directamente aquí".to_string(),
        (Lang::Es, 1, _) => format!("1 carpeta, {g} archivos directamente aquí"),
        (Lang::Es, _, 1) => format!("{f} carpetas, 1 archivo directamente aquí"),
        (Lang::Es, _, _) => format!("{f} carpetas, {g} archivos directamente aquí"),
        (Lang::Ko, _, _) => format!("폴더 {f}개, 파일 {g}개가 바로 여기에 있어요"),
    }
}

/// `and 1,204 more smaller folders` under a capped folder list.
pub fn usage_more(n: usize) -> String {
    let c = commas(n as u64);
    match lang() {
        Lang::En => format!("and {c} more smaller folders"),
        Lang::Tr => format!("ve {c} tane daha küçük klasör"),
        Lang::De => format!("und {c} weitere kleinere Ordner"),
        Lang::Es => format!("y {c} carpetas más pequeñas"),
        Lang::Ko => format!("그 밖에 더 작은 폴더 {c}개"),
    }
}

/// `Last scan: +1.2 GB since 2026-12-29`, or with `None`, `Last scan: no change since 2026-12-29`.
pub fn usage_since(delta: Option<&str>, date: &str) -> String {
    match (lang(), delta) {
        (Lang::En, Some(d)) => format!("Last scan: {d} since {date}"),
        (Lang::En, None) => format!("Last scan: no change since {date}"),
        (Lang::Tr, Some(d)) => format!("Son tarama: {date} tarihinden beri {d}"),
        (Lang::Tr, None) => format!("Son tarama: {date} tarihinden beri değişiklik yok"),
        (Lang::De, Some(d)) => format!("Letzter Scan: {d} seit {date}"),
        (Lang::De, None) => format!("Letzter Scan: keine Änderung seit {date}"),
        (Lang::Es, Some(d)) => format!("Último análisis: {d} desde el {date}"),
        (Lang::Es, None) => format!("Último análisis: sin cambios desde el {date}"),
        (Lang::Ko, Some(d)) => format!("지난 스캔: {date} 이후 {d}"),
        (Lang::Ko, None) => format!("지난 스캔: {date} 이후 변동 없음"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The language is process-wide, so the tests that change it take turns.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    #[test]
    fn the_language_tag_picks_one_of_the_five_and_anything_else_is_english() {
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        for (tag, want) in [
            (Some("tr"), Lang::Tr),
            (Some("tr-TR"), Lang::Tr),
            (Some("de"), Lang::De),
            (Some("de-DE"), Lang::De),
            (Some("es"), Lang::Es),
            (Some("es-419"), Lang::Es),
            (Some("ko"), Lang::Ko),
            (Some("ko-KR"), Lang::Ko),
            (Some("KO_kr"), Lang::Ko),
            (Some("en"), Lang::En),
            (Some("ja"), Lang::En),
            (None, Lang::En),
        ] {
            set_language(tag);
            assert_eq!(lang(), want, "{tag:?}");
        }
        set_language(None);
    }

    #[test]
    fn every_language_has_its_own_words_for_the_same_sentence() {
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let texts = |tag: &str| -> [String; 6] {
            set_language(Some(tag));
            [
                t("Free up space", "Yer aç", "Speicher freigeben", "Liberar espacio", "공간 확보").to_string(),
                freed("4.2 MB"),
                confirm_ask("4.2 MB", 2),
                receipt("4.2 GB", "2026-12-27"),
                item_title("Temporary files"),
                in_files(1234),
            ]
        };
        let en = texts("en");
        assert_eq!(en[0], "Free up space");
        // nothing fell back to English in the other four
        for tag in ["tr", "de", "es", "ko"] {
            let row = texts(tag);
            for (j, word) in row.iter().enumerate() {
                assert_ne!(word, &en[j], "text {j} of {tag} is still English");
            }
        }
        assert_eq!(texts("tr")[0], "Yer aç");
        assert_eq!(texts("de")[0], "Speicher freigeben");
        assert_eq!(texts("es")[0], "Liberar espacio");
        assert_eq!(texts("ko")[0], "공간 확보");
        assert_eq!(texts("tr")[5], "1.234 dosyada");
        assert_eq!(texts("de")[5], "in 1.234 Dateien");
        assert_eq!(texts("es")[5], "en 1,234 archivos");
        assert_eq!(texts("ko")[5], "파일 1,234개");
        set_language(Some("ko"));
        assert_eq!(group_title("Applications"), "앱");
        assert_eq!(item_title("Recycle Bin (C:)"), "휴지통 (C:)");
        assert_eq!(item_title("Windows Error Reporting queue"), "Windows 오류 보고 대기열");
        assert_eq!(item_title("npm cache (roaming)"), "npm 캐시(로밍)");
        assert_eq!(item_title("Yarn cache"), "Yarn 캐시");
        assert_eq!(item_title("pnpm store"), "pnpm 저장소");
        assert_eq!(scanned_in(3.6), "스캔 시간 3.6초");
        set_language(None);
    }

    #[test]
    fn the_memory_and_startup_sentences_are_translated_and_say_the_numbers() {
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        set_language(Some("en"));
        assert_eq!(in_use_of("17.1 GB"), "in use of 17.1 GB");
        assert_eq!(growth_chip("1.2 GB"), "Up 1.2 GB");
        assert_eq!(startup_count(13, 19), "13 of 19 start at sign-in");
        assert_eq!(startup_count(1, 1), "1 of 1 starts at sign-in");
        assert_eq!(committed("12.4 GB", "43.9 GB"), "Committed 12.4 GB of 43.9 GB");
        for tag in ["tr", "de", "es", "ko"] {
            set_language(Some(tag));
            for got in [in_use_of("17.1 GB"), growth_chip("1.2 GB"), startup_count(13, 19), committed("12.4 GB", "43.9 GB"), pools("921 MB", "704 MB")] {
                assert!(!got.is_empty());
                assert!(!got.starts_with("in use") && !got.starts_with("Up "), "{tag}: {got} is still English");
            }
            assert!(startup_count(13, 19).contains("13") && startup_count(13, 19).contains("19"), "{tag}: numbers kept");
            assert!(growth_chip("1.2 GB").contains("1.2 GB"), "{tag}: size kept");
        }
        set_language(None);
    }

    #[test]
    fn the_cleaning_progress_sentence_keeps_both_numbers_in_every_language() {
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        set_language(Some("en"));
        assert_eq!(cleaning_files(1234, 56789), "1,234 of 56,789 files");
        set_language(Some("tr"));
        assert_eq!(cleaning_files(1234, 56789), "56.789 dosyadan 1.234");
        set_language(Some("de"));
        assert_eq!(cleaning_files(1234, 56789), "1.234 von 56.789 Dateien");
        set_language(Some("es"));
        assert_eq!(cleaning_files(1234, 56789), "1,234 de 56,789 archivos");
        set_language(Some("ko"));
        assert_eq!(cleaning_files(1234, 56789), "파일 56,789개 중 1,234개");
        set_language(None);
    }

    #[test]
    fn the_scanning_progress_sentences_keep_their_numbers_in_every_language() {
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        set_language(Some("en"));
        assert_eq!(scanning_caches(13, 79), "13 of 79 caches counted so far");
        assert_eq!(scanning_caches(1, 1), "1 of 1 cache counted so far");
        assert_eq!(scanning_folders(1234), "1,234 folders so far");
        assert_eq!(scanning_folders(1), "1 folder so far");
        set_language(Some("tr"));
        assert_eq!(scanning_caches(13, 79), "79 önbellekten 13 tanesi sayıldı");
        assert_eq!(scanning_folders(1234), "şimdiye kadar 1.234 klasör");
        set_language(Some("de"));
        assert_eq!(scanning_caches(13, 79), "13 von 79 Caches gezählt");
        assert_eq!(scanning_folders(1234), "bisher 1.234 Ordner");
        set_language(Some("es"));
        assert_eq!(scanning_caches(13, 79), "13 de 79 cachés contadas");
        assert_eq!(scanning_folders(1234), "1,234 carpetas hasta ahora");
        set_language(Some("ko"));
        assert_eq!(scanning_caches(13, 79), "캐시 79개 중 13개 셈");
        assert_eq!(scanning_folders(1234), "지금까지 폴더 1,234개");
        for tag in ["tr", "de", "es", "ko"] {
            set_language(Some(tag));
            assert!(!scanning_caches(13, 79).starts_with("13 of"), "{tag}: still English");
            assert!(!scanning_folders(1234).starts_with("1,234 folders"), "{tag}: still English");
        }
        set_language(None);
    }

    #[test]
    fn the_usage_sentences_are_translated_and_keep_their_numbers() {
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        set_language(Some("en"));
        assert_eq!(usage_reading(12345, 67890), "Reading the drive… 12,345 folders, 67,890 files so far.");
        assert_eq!(usage_here(1, 1), "1 folder, 1 file directly here");
        assert_eq!(usage_here(5, 2), "5 folders, 2 files directly here");
        assert_eq!(usage_more(1204), "and 1,204 more smaller folders");
        assert_eq!(usage_since(Some("+1.2 GB"), "2026-12-29"), "Last scan: +1.2 GB since 2026-12-29");
        assert_eq!(usage_since(None, "2026-12-29"), "Last scan: no change since 2026-12-29");
        for tag in ["tr", "de", "es", "ko"] {
            set_language(Some(tag));
            for got in [usage_reading(12345, 67890), usage_here(5, 2), usage_more(1204), usage_since(Some("+1.2 GB"), "2026-12-29")] {
                assert!(!got.is_empty());
                assert!(
                    !got.starts_with("Reading") && !got.starts_with("214 GB free") && !got.starts_with("5 folders") && !got.starts_with("and ") && !got.starts_with("Last scan"),
                    "{tag}: {got} is still English"
                );
            }
            assert!(usage_reading(12345, 67890).contains("12") && usage_reading(12345, 67890).contains("67"), "{tag}: counts kept");
            assert!(usage_here(5, 2).contains('5') && usage_here(5, 2).contains('2'), "{tag}: counts kept in usage_here");
            assert!(usage_since(Some("+1.2 GB"), "2026-12-29").contains("1.2 GB") && usage_since(Some("+1.2 GB"), "2026-12-29").contains("2026-12-29"), "{tag}: size and date kept");
        }
        set_language(None);
    }
}
