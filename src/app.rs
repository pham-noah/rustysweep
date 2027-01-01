//! The window. It answers one question — how much can go — and then does it behind one button,
//! with the list kept as the detail view behind "Choose what to clean". Copy stays plain: no
//! folder names nobody knows, no lock files, no jargon.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, Theme, ThemeMode, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use rs_core::log::Receipt;
use rs_core::scan::{self, RealProbe};
use rs_core::settings::{self, Settings};
use rs_core::{Group, Roots, clean, large, mem, rules, schedule, startup, usage};

use crate::glass::{self, Glass, Poll};
use crate::i18n::{self, t};
use crate::look::{self, Look, Watch};
use crate::palette::{self, Palette};

mod pages;

/// The scan stops looking after this long and says so, so a very large drive cannot hold the
/// window in "Scanning" for minutes; on this machine a full pass takes 10 to 30 seconds.
const SCAN_BUDGET: Duration = Duration::from_secs(60);

/// Items smaller than this fold into one line in the simple view; they are still cleaned.
const SMALL: u64 = 5_000_000;

/// A close must have happened before returning to the window counts as a reason to look again.
const FOCUS_RESCAN_AFTER: Duration = Duration::from_secs(15);

const ICON_BROOM: &str = "icons/broom.svg";
const ICON_REFRESH: &str = "icons/refresh-cw.svg";
const ICON_SHIELD: &str = "icons/shield-check.svg";
const ICON_CHECK: &str = "icons/circle-check.svg";
const ICON_ALERT: &str = "icons/circle-alert.svg";
const ICON_PAUSE: &str = "icons/circle-pause.svg";
const ICON_SPARKLES: &str = "icons/sparkles.svg";
const ICON_LOCK: &str = "icons/lock.svg";
const ICON_SETTINGS: &str = "icons/settings.svg";
const ICON_DISK: &str = "icons/hard-drive.svg";
const ICON_USAGE: &str = "icons/chart-pie.svg";
const ICON_LARGE: &str = "icons/files.svg";
const ICON_MEMORY: &str = "icons/cpu.svg";
const ICON_STARTUP: &str = "icons/rocket.svg";
const ICON_MOON: &str = "icons/moon.svg";
const ICON_SUN: &str = "icons/sun.svg";
const ICON_DROPLETS: &str = "icons/droplets.svg";

/// What one clean did, for the summary card.
struct Summary {
    freed: u64,
    removed_files: u64,
    skipped: usize,
    refused: Vec<String>,
    log: PathBuf,
    free_now: Option<u64>,
}

/// Live numbers while a clean runs. The background thread writes them for every file it
/// removes; the window reads them on each redraw to draw the progress bar.
#[derive(Default)]
struct CleanProgress {
    /// Bytes freed since the clean started, and files removed.
    freed: AtomicU64,
    files: AtomicU64,
    /// Bytes the scan expects from every item that is finished, and from the one being cleaned.
    done_est: AtomicU64,
    item_est: AtomicU64,
    /// Bytes actually freed from the item being cleaned.
    item_freed: AtomicU64,
    /// Bytes the scan expected from all of them.
    total_est: AtomicU64,
    /// Index of the item being cleaned.
    item: AtomicUsize,
}

/// One line of the list: a program's caches (in the simple view several cache folders of one
/// program are one line) or one advanced row.
struct Row {
    title: String,
    bytes: u64,
    running: bool,
    /// Every item this line stands for: one in the advanced view (the item whose box it ticks), or
    /// the items folded into this line in the simple view (which "Never clean this" covers).
    ids: Vec<String>,
}

/// Which page the window shows: the disk cleaner, the folder sizes on each drive, the big files
/// in the user's folder, what memory is doing, what starts at sign-in, or the settings.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Disk,
    Usage,
    Large,
    Memory,
    Startup,
    Settings,
}

/// The Usage page's state: the drive being looked at, the walk running or finished, and which
/// folder of the tree is open. `id` keeps an older (stopped or replaced) walk from writing into
/// a newer one.
/// The update log for a version, cut from the bundled CHANGELOG.md: the `## <version>` section,
/// or the `## Unreleased` one while the version is still unreleased.
pub fn release_notes(version: &str) -> String {
    let text = include_str!("../CHANGELOG.md");
    let wanted = [format!("## {version}"), "## Unreleased".to_string()];
    for head in &wanted {
        if let Some(start) = text.find(head.as_str()) {
            let body = &text[start + head.len()..];
            let end = body.find("\n## ").unwrap_or(body.len());
            let section = body[..end].trim();
            if !section.is_empty() {
                return section.to_string();
            }
        }
    }
    String::new()
}

struct UsageView {
    id: u64,
    drive: usage::Drive,
    progress: Arc<usage::Progress>,
    cancel: Arc<AtomicBool>,
    report: Option<usage::Usage>,
    scanning: bool,
    current: usize,
    /// Usage view options: rows sorted by name instead of size, and the treemap in place of the list.
    sort_alpha: bool,
    treemap: bool,
    /// What was typed in the filter box: only folders whose name contains it are listed.
    filter: String,
    /// The folder whose treemap tile the pointer is over, for the tooltip.
    hover: Option<usize>,
}

pub struct Sweep {
    focus: FocusHandle,
    look: Look,
    /// The look as rustyfiles handed it over, before this window's own theme pick.
    raw_look: Look,
    p: Palette,
    look_watch: Watch,
    theme_arg: Option<String>,
    lang_arg: Option<String>,
    glass: Glass,
    glass_shown: bool,
    glass_started: bool,
    scan: Option<scan::Report>,
    scanning: bool,
    /// How long the last finished scan took, for the "scanned in 3.6 s" note.
    scan_secs: Option<f32>,
    scan_done: Option<Instant>,
    /// Live counts while a Disk scan runs: the caches the sizing half was handed and how many
    /// of them are finished, written by the scan thread and read on each redraw.
    scan_progress: Arc<scan::ScanProgress>,
    /// Folders the Large files walk has opened so far, read while it runs.
    large_folders: Arc<AtomicU64>,
    /// The weekly clean switch is being written to Task Scheduler.
    schedule_busy: bool,
    checked: HashSet<String>,
    /// false: the simple view (one button, no boxes). true: every item with its box.
    advanced: bool,
    confirming: bool,
    cleaning: bool,
    /// Where the clean that is running adds up its progress; read by the hero's progress bar.
    progress: Arc<CleanProgress>,
    /// Titles of the items being cleaned, in the order the clean goes through them.
    cleaning_titles: Vec<String>,
    /// Files the scan counted in the items being cleaned, for `1,234 of 56,789 files`.
    cleaning_files_total: u64,
    outcome: Option<Summary>,
    error: Option<String>,
    /// The caches the person asked never to clean, remembered in `%APPDATA%\rustysweep\settings.json`.
    settings: Settings,
    settings_path: PathBuf,
    /// What earlier cleans freed, added up from `clean.log`.
    receipt: Option<Receipt>,
    /// The page on screen. Disk is the one the window opens on.
    page: Page,
    /// The machine's memory totals, sampled while the Memory page is open.
    mem: Option<mem::Memory>,
    /// Running programs by private bytes, largest first, from the latest sample.
    procs: Vec<mem::Proc>,
    /// Programs that have asked for more memory since the Memory page was opened.
    growth: Vec<mem::Growth>,
    /// Where each program stood when the Memory page opened; None until the first sample lands.
    mem_watch: Option<mem::Watch>,
    mem_polling: bool,
    /// What starts at sign-in, read when the Startup page opens and after every switch.
    startup: Option<Vec<startup::Entry>>,
    startup_error: Option<String>,
    /// Each startup program's own icon, by command line, read once from the exe it runs.
    startup_icons: HashMap<String, Arc<RenderImage>>,
    /// Icons of the biggest programs the Memory page lists, keyed by their exe path; each path is
    /// read once, off the UI thread.
    proc_icons: HashMap<String, Arc<RenderImage>>,
    /// The app icon each Disk item belongs to, keyed by item id, read when the scan lands.
    disk_icons: HashMap<String, Arc<RenderImage>>,
    /// Whether the weekly clean is registered in Task Scheduler.
    scheduled: bool,
    schedule_error: Option<String>,
    /// The Large files page: what the read-only walk of the user's folder found.
    large: Option<large::Report>,
    large_busy: bool,
    /// The fixed drives the Usage page offers, read once when the window opens.
    drives: Vec<usage::Drive>,
    /// The Usage page: the drive being walked or already walked, and the open folder.
    usage: Option<UsageView>,
    usage_id: u64,
    /// Keyboard focus for the Usage folder filter box; typing lands there while it is focused.
    usage_filter_focus: FocusHandle,
    /// Latest GitHub release tag when it is newer than this build.
    update_found: Option<String>,
    /// Where the last Usage CSV export went.
    export_note: Option<String>,
    /// What the last feedback or bug-report button did, shown under the buttons.
    feedback_note: Option<String>,
    /// The update log shown once after the app is updated, or from Settings.
    whats_new: Option<String>,
    list_scroll: ScrollHandle,
    whats_new_scroll: ScrollHandle,
    large_scroll: ScrollHandle,
    procs_scroll: ScrollHandle,
    settings_scroll: ScrollHandle,
    startup_scroll: ScrollHandle,
    usage_live_scroll: ScrollHandle,
    usage_scroll: ScrollHandle,
    usage_biggest_scroll: ScrollHandle,
    usage_types_scroll: ScrollHandle,
}

pub fn run(theme_arg: Option<String>, lang_arg: Option<String>) {
    i18n::set_language(lang_arg.as_deref());
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let build = look::windows_build();
            let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
            let look_path = look::resolve_path(std::env::var_os("RUSTYFILES_LOOK").as_deref(), exe_dir.as_deref());
            let from_file = look_path.as_deref().and_then(look::load).map(|f| look::resolve(&f, build));
            let resolved = match &from_file {
                Some(l) => l.clone(),
                None => {
                    let system_dark = matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
                    look::fallback(theme_arg.as_deref(), system_dark, build)
                }
            };
            let own_path = settings_path();
            let first_run = !own_path.exists();
            let mut own_settings = Settings::load(&own_path);
            // first start under rustyfiles: its look picks the theme once, then Settings owns it
            if first_run && let Some(raw) = &from_file {
                own_settings.theme = Some(
                    if raw.glass {
                        "hyperglass"
                    } else if raw.dark {
                        "dark"
                    } else {
                        "light"
                    }
                    .to_string(),
                );
                let _ = own_settings.save(&own_path);
            }
            let raw_resolved = resolved;
            let resolved = look::theme_override(raw_resolved.clone(), own_settings.theme.as_deref(), build);
            i18n::set_language(own_settings.language.as_deref().or(resolved.language.as_deref()).or(lang_arg.as_deref()));
            let p = resolved.palette;
            Theme::change(if p.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
            sync_kit_theme(cx, &p);
            apply_font(cx, resolved.font_family.as_deref(), resolved.text_px);
            let look_watch = Watch::new(look_path);
            cx.on_window_closed(|cx, _| {
                glass::detach_attached();
                cx.quit();
            })
            .detach();

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(960.), px(720.)), cx))),
                window_min_size: Some(size(px(780.), px(560.))),
                window_background: resolved.material,
                ..TitleBar::window_options()
            };
            let mut options = options;
            let mut titlebar = options.titlebar.take().unwrap_or_default();
            titlebar.title = Some("RustySweep".into());
            options.titlebar = Some(titlebar);
            let theme_for_view = theme_arg.clone();
            let lang_for_view = lang_arg.clone();
            let initial = resolved.clone();
            let initial_raw = raw_resolved.clone();
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Sweep::new(initial.clone(), initial_raw.clone(), look_watch, theme_for_view.clone(), lang_for_view.clone(), window, cx))
            })
            .detach_and_log_err(cx);
        });
}


/// Writes or removes the HKCU Run value that starts RustySweep when Noah signs in.
pub fn set_autostart(on: bool) {
    if on {
        if let Ok(exe) = std::env::current_exe() {
            rs_core::autostart::enable(&exe);
        }
    } else {
        rs_core::autostart::disable();
    }
}


/// The diagnostics block for a bug report or feedback post: version, Windows build, settings and
/// the ends of the two logs, with the account folder replaced by `%USERPROFILE%`.
pub fn feedback_report(settings: &Settings, scheduled: bool) -> String {
    let log = log_path();
    let home = std::env::var("USERPROFILE").ok();
    let clean = rs_core::feedback::log_tail(&log, 30, home.as_deref());
    let ui = rs_core::feedback::log_tail(&log.with_file_name("ui.log"), 20, home.as_deref());
    rs_core::feedback::diagnostics(rs_core::VERSION, look::windows_build(), settings, scheduled, &clean, &ui, home.as_deref())
}

impl Sweep {
    /// Copies the diagnostics block and opens the GitHub new-issue page (bug report or feedback)
    /// with the block pre-filled. Nothing is posted by the program: the person edits and submits
    /// the page in their own browser.
    pub(in crate::app) fn open_feedback(&mut self, bug: bool, cx: &mut Context<Self>) {
        let report = feedback_report(&self.settings, self.scheduled);
        cx.write_to_clipboard(ClipboardItem::new_string(report.clone()));
        let (label, title, body) = if bug {
            (
                rs_core::feedback::BUG_LABEL,
                "RustySweep bug report",
                format!("What happened:\n\n\nWhat I was doing:\n\n\n---\n{report}"),
            )
        } else {
            (
                rs_core::feedback::FEEDBACK_LABEL,
                "RustySweep feedback",
                format!("My feedback:\n\n\n---\n{report}"),
            )
        };
        cx.open_url(&rs_core::feedback::issue_url(label, title, &body));
        self.feedback_note = Some(
            t(
                "The diagnostics are on your clipboard and the GitHub issue page is open in your browser.",
                "Teşhis bilgileri panoya kopyalandı ve GitHub sorun sayfası tarayıcınızda açıldı.",
                "Die Diagnosedaten liegen in der Zwischenablage und die GitHub-Seite ist im Browser offen.",
                "Los datos de diagnóstico están en el portapapeles y la página de GitHub se abrió en tu navegador.",
                "진단 정보가 클립보드에 복사되었고 GitHub 문제 페이지가 브라우저에서 열렸어요.",
            )
            .to_string(),
        );
        cx.notify();
    }
}

/// Chosen day (1 Mon .. 7 Sun) and hour for the weekly clean, defaults Sunday noon.
pub fn schedule_time(s: &rs_core::settings::Settings) -> (u8, u8) {
    (s.schedule_day.unwrap_or(7).clamp(1, 7), s.schedule_hour.unwrap_or(12).min(23))
}

fn sync_kit_theme(cx: &mut App, p: &Palette) {
    let t = Theme::global_mut(cx);
    t.colors.background = p.window_bg;
    t.tokens.background = p.window_bg.into();
    t.colors.accent = p.accent;
    t.colors.accent_foreground = p.accent_text;
    t.colors.foreground = p.text;
    t.colors.border = p.border;
    t.colors.muted = p.hover;
    t.colors.muted_foreground = p.text_secondary;
    t.colors.list_active = p.selection;
    t.colors.list_active_border = p.selection_border;
    t.colors.button_primary = p.accent;
    t.colors.button_primary_foreground = p.accent_text;
    t.colors.primary = p.accent;
    t.colors.primary_foreground = p.accent_text;
    t.colors.ring = p.accent;
    t.tokens = t.colors.into();
    t.tokens.background = p.window_bg.into();
}

/// The family the look names when it is installed, else rustyfiles' default story: Segoe UI
/// Variable Text where the variable font exists, else the system UI font.
fn resolve_family(cx: &App, want: Option<&str>) -> SharedString {
    if let Some(w) = want.map(str::trim).filter(|w| !w.is_empty()) {
        if cx.text_system().all_font_names().iter().any(|n| n == w) {
            return w.into();
        }
    }
    if std::path::Path::new(r"C:\Windows\Fonts\SegUIVar.ttf").exists() {
        "Segoe UI Variable Text".into()
    } else {
        ".SystemUIFont".into()
    }
}

fn apply_font(cx: &mut App, want: Option<&str>, text_px: f32) {
    let family = resolve_family(cx, want);
    let theme = Theme::global_mut(cx);
    theme.font_family = family;
    theme.font_size = px(text_px);
}

fn log_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join(rs_core::ID).join("clean.log")
}

/// Where the remembered choices live: `%APPDATA%\rustysweep\settings.json`, the folder the add-on
/// contract gives for settings (`--uninstall` removes it with everything else there).
fn settings_path() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| log_path().parent().map(|p| p.to_path_buf()).unwrap_or_default());
    base.join(rs_core::ID).join("settings.json")
}

/// `Freed so far: 12.4 GB in all, last clean 2026-12-27.` from the clean log's own notes.
fn receipt_line(r: &Receipt) -> String {
    let date = r.last.get(..10).unwrap_or(&r.last);
    i18n::receipt(&human(r.freed), date)
}

/// A line in `ui.log` next to the clean log: what the glass engine did, for when a window looks
/// wrong and there is no console to ask.
fn ui_log(line: &str) {
    use std::io::Write;
    let path = log_path().with_file_name("ui.log");
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["bytes", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 { format!("{bytes} bytes") } else { format!("{v:.1} {}", UNITS[i]) }
}

/// A program's own face beside its row: its icon in a soft tile, or — when Windows gives no icon
/// (a bare command like `rundll32`, or a program that refuses the query) — the first letter of its
/// name on a tinted tile, so every row still has something of its own to be recognised by.
/// `side` is the tile's edge in already-scaled pixels.
pub(in crate::app) fn app_tile(name: &str, image: Option<Arc<RenderImage>>, glyph: Option<&'static str>, side: f32, p: Palette) -> AnyElement {
    let tile = div()
        .flex_shrink_0()
        .w(px(side))
        .h(px(side))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(side * 0.26))
        .overflow_hidden()
        .border_1();
    match image {
        Some(image) => tile
            .bg(p.tile_bg)
            .border_color(p.border)
            .child(img(image).size(px(side * 0.76)).object_fit(ObjectFit::Contain))
            .into_any_element(),
        // a cache that is no program gets the glyph of its kind (globe, monitor, trash ...), so
        // the tile says what it stands for instead of looking like an app whose icon went missing
        None if glyph.is_some() => tile
            .bg(p.tile_bg)
            .border_color(p.border)
            .child(icon(glyph.unwrap_or("icons/package.svg"), side * 0.54, p.text_secondary))
            .into_any_element(),
        None => {
            let letter = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".to_string());
            tile.bg(Hsla { a: 0.15, ..p.accent })
                .border_color(Hsla { a: 0.30, ..p.accent })
                .child(div().text_size(px(side * 0.42)).font_weight(FontWeight::BOLD).text_color(p.accent).child(letter))
                .into_any_element()
        }
    }
}

/// The glyph a Disk row that is not a program gets, by the kind of cache it holds.
fn group_glyph(g: Group) -> &'static str {
    match g {
        Group::Browsers => "icons/globe.svg",
        Group::Apps => "icons/app-window.svg",
        Group::Graphics => "icons/monitor.svg",
        Group::Windows => "icons/hard-drive.svg",
        Group::Dev => "icons/code.svg",
        Group::Recycle => "icons/trash.svg",
    }
}

/// Free space on the system drive right now, for the "C: now has X free" line.
#[cfg(windows)]
fn free_now() -> Option<(String, u64)> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let root = format!("{sys}\\");
    let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let mut avail = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some((sys, avail))
}

#[cfg(not(windows))]
fn free_now() -> Option<(String, u64)> {
    None
}

/// `Brave`, `Brave and Helium`, `Brave, Helium and Firefox` / Turkish with `ve` / Korean comma-separated.
fn join_names(names: &[String]) -> String {
    if i18n::lang() == i18n::Lang::Ko {
        return names.join(", ");
    }
    let and = i18n::and_word();
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} {and} {b}"),
        many => format!("{}, {and} {}", many[..many.len() - 1].join(", "), many[many.len() - 1]),
    }
}

/// `in 45,027 files · scanned in 3.6 s` (the time is left off a scan that has not reported one).
fn taken_line(files: u64, secs: Option<f32>) -> String {
    let files = i18n::in_files(files);
    match secs {
        Some(s) => format!("{files} · {}", i18n::scanned_in(s)),
        None => files,
    }
}

// ------------------------------------------------------------------------ buttons ----

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    Primary,
    Quiet,
    Ghost,
}

/// What one of the tab or row buttons hands to the window on a click.
type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// rustyfiles' button: a small rounded box, accent-filled for the one main action, quiet for the
/// rest, with a focus ring and a pressed state. Every size is multiplied by `z` so the look's
/// text size scales the whole window.
#[allow(clippy::too_many_arguments)] // every argument is an independent visual input of the button
fn button(
    id: &'static str,
    label: impl Into<SharedString>,
    kind: Btn,
    icon: Option<&'static str>,
    enabled: bool,
    z: f32,
    p: Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (height, pad, font) = match kind {
        Btn::Primary => (38.0, 18.0, 13.5),
        Btn::Quiet => (32.0, 12.0, 12.5),
        Btn::Ghost => (28.0, 8.0, 12.0),
    };
    let (fg, base) = match kind {
        Btn::Primary => (
            p.accent_text,
            div()
                .id(ElementId::Name(id.into()))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(Hsla { l: (p.accent.l + 0.09).min(1.0), ..p.accent }, 0.0),
                    linear_color_stop(Hsla { l: (p.accent.l - 0.045).max(0.0), ..p.accent }, 1.0),
                ))
                .border_color(Hsla { l: 1.0, a: 0.35, ..p.accent })
                .text_color(p.accent_text)
                .font_weight(FontWeight::SEMIBOLD)
                .when(p.glow, |d| {
                    d.shadow(vec![
                        BoxShadow::new(px(0.), px(1.0), hsla(0., 0., 0., 0.20)),
                        BoxShadow::new(px(0.), px(4.0 * z), Hsla { a: if p.dark { 0.40 } else { 0.30 }, ..p.accent })
                            .blur_radius(px(12.0 * z)),
                    ])
                })
                .hover(|s| s.opacity(0.94))
                .active(|s| s.opacity(0.84)),
        ),
        Btn::Quiet => (
            p.text,
            div()
                .id(ElementId::Name(id.into()))
                .bg(p.hover)
                .border_color(p.border_strong)
                .text_color(p.text)
                .when(p.glow, |d| d.shadow(vec![BoxShadow::new(px(0.), px(1.0), hsla(0., 0., 0., if p.dark { 0.28 } else { 0.08 }))]))
                .hover(|s| s.bg(p.pressed))
                .active(|s| s.opacity(0.85)),
        ),
        Btn::Ghost => (
            p.text_secondary,
            div()
                .id(ElementId::Name(id.into()))
                .border_color(Hsla { a: 0.0, ..p.border })
                .text_color(p.text_secondary)
                .hover(|s| s.bg(p.hover).text_color(p.text)),
        ),
    };
    let base = base
        .h(px(height * z))
        .px(px(pad * z))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(7.0 * z))
        .rounded(px(9.0))
        .border_1()
        .text_size(px(font * z))
        .whitespace_nowrap()
        .cursor_pointer();
    let base = if enabled {
        base.tab_index(0).focus_visible(move |s| s.border_color(p.accent)).on_click(on_click)
    } else {
        base.opacity(0.45)
    };
    base.children(icon.map(|path| Icon::default().path(path).with_size(px((font + 3.0) * z)).text_color(fg)))
        .child(label.into())
        .into_any_element()
}

fn icon(path: &'static str, size_px: f32, color: Hsla) -> Icon {
    Icon::default().path(path).with_size(px(size_px)).text_color(color)
}

/// Tabular figures, so the numbers line up column to column and do not jitter while they count.
fn tnum() -> FontFeatures {
    FontFeatures::new([(FontFeatureTag::expect_valid(*b"tnum"), 1)])
}

fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (x, y): (Rgba, Rgba) = (a.into(), b.into());
    let w = |u: f32, v: f32| u + (v - u) * t;
    Rgba { r: w(x.r, y.r), g: w(x.g, y.g), b: w(x.b, y.b), a: w(x.a, y.a) }.into()
}

/// The card ground: card_bg with a wash of the accent at the top that fades out over the top
/// half. It is painted into the background itself, so it fits any card height on any tab.
fn card_bg(p: Palette) -> Background {
    if !p.glow {
        return p.card_bg.into();
    }
    let t = if p.dark { 0.15 } else { 0.065 };
    let top = mix(p.card_bg, p.accent, t);
    linear_gradient(172., linear_color_stop(top, 0.0), linear_color_stop(p.card_bg, 0.55))
}

/// A layered shadow for the cards: tight contact line, wide soft lift, and for the hero card a
/// faint wash of the accent. HyperGlass still draws its own rim on top; this just gives every
/// surface weight. Light looks take a lighter hand.
fn card_shadow(p: Palette, glow: bool, z: f32) -> Vec<BoxShadow> {
    if !p.glow {
        return Vec::new();
    }
    let dark = p.dark;
    let mut v = vec![
        BoxShadow::new(px(0.), px(1.0 * z), hsla(0., 0., 0., if dark { 0.35 } else { 0.08 })),
        BoxShadow::new(px(0.), px(10.0 * z), hsla(0., 0., 0., if dark { 0.26 } else { 0.07 })).blur_radius(px(24.0 * z)),
    ];
    if glow {
        v.push(
            BoxShadow::new(px(0.), px(2.0 * z), Hsla { a: if dark { 0.20 } else { 0.14 }, ..p.accent })
                .blur_radius(px(22.0 * z))
                .spread_radius(px(-4.0 * z)),
        );
    }
    v
}

/// A list row that cascades in a beat behind the one above it.
fn stagger(p: Palette, idx: usize, row: Div) -> AnyElement {
    if p.fx {
        let ms = 190 + (idx as u64).min(14) * 26;
        row.with_animation(("rs-stagger", idx), Animation::new(Duration::from_millis(ms)), |el, d| el.opacity(d.clamp(0.0, 1.0)))
            .into_any_element()
    } else {
        row.into_any_element()
    }
}

/// Fades a freshly mounted page in over a quarter of a second.
/// One page coming in (rustyfiles navigation): 220 ms, the fade leads through the first 45% and
/// the body then rises the last 24 px on the decelerate curve, so a tab switch lands softly.
fn fade_page(p: Palette, id: &'static str, el: AnyElement) -> AnyElement {
    let base = v_flex().flex_1().min_h(px(0.0)).w_full();
    if p.fx {
        base.with_animation(
            id,
            Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()),
            |e, d| {
                let t = d.clamp(0.0, 1.0);
                let fade = (t / 0.45).clamp(0.0, 1.0);
                let slide = ((t - 0.45) / 0.55).clamp(0.0, 1.0);
                let rest = (1.0 - slide).powi(3);
                e.opacity(1.0 - (1.0 - fade) * (1.0 - fade)).mt(px(24.0 * rest))
            },
        )
        .child(el)
        .into_any_element()
    } else {
        base.child(el).into_any_element()
    }
}

/// A placeholder row shaped like a list row (tile, name bar, size bar) that breathes while the
/// real rows are not there yet, so a list that is still being read never shows a blank pane.
fn skeleton_rows(p: Palette, z: f32, n: usize) -> Vec<AnyElement> {
    (0..n)
        .map(|i| {
            let width = (190.0 - i as f32 * 22.0).max(70.0) * z;
            let row = h_flex()
                .w_full()
                .items_center()
                .gap(px(10.0 * z))
                .px(px(10.0 * z))
                .py(px(7.0 * z))
                .min_h(px(44.0 * z))
                .rounded(px(8.0))
                .bg(p.tile_bg)
                .child(div().flex_none().size(px(26.0 * z)).rounded(px(7.0)).bg(Hsla { a: 0.11, ..p.text }))
                .child(div().w(px(width)).h(px(9.0 * z)).rounded(px(4.0)).bg(Hsla { a: 0.14, ..p.text }))
                .child(div().flex_1())
                .child(div().w(px(58.0 * z)).h(px(9.0 * z)).rounded(px(4.0)).bg(Hsla { a: 0.11, ..p.text }));
            if p.fx {
                row.with_animation(("rs-skeleton", i), Animation::new(Duration::from_millis(900)).repeat(), move |el, d| {
                    let breath = (d * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                    el.opacity(0.55 + 0.35 * breath)
                })
                .into_any_element()
            } else {
                row.opacity(0.7).into_any_element()
            }
        })
        .collect()
}

/// A bar of accent light that sweeps left to right forever, for work in progress.
fn sweep_line(p: Palette) -> AnyElement {
    if !p.fx {
        return h_flex()
            .w_full()
            .h(px(2.0))
            .rounded(px(1.0))
            .bg(Hsla { a: 0.22, ..p.accent })
            .into_any_element();
    }
    let a = p.accent;
    let soft = Hsla { a: 0.0, ..a };
    h_flex()
        .w_full()
        .h(px(2.0))
        .rounded(px(1.0))
        .overflow_hidden()
        .bg(Hsla { a: 0.10, ..a })
        .with_animation("rs-sweep", Animation::new(Duration::from_millis(1300)).repeat(), move |el, d| {
            el.child(
                div()
                    .h_full()
                    .w(relative(0.34))
                    .ml(relative(d * 1.34 - 0.34))
                    .bg(linear_gradient(90., linear_color_stop(soft, 0.), linear_color_stop(Hsla { a: 0.95, ..a }, 0.6))),
            )
        })
        .into_any_element()
}

// ------------------------------------------------------------------------ the view ----

impl Sweep {
    fn new(look: Look, raw_look: Look, look_watch: Watch, theme_arg: Option<String>, lang_arg: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings_path = settings_path();
        let settings = Settings::load(&settings_path);
        let p = match settings.accent.as_deref().and_then(palette::parse_hex) {
            Some(base) => look.palette.with_accent(base),
            None => look.palette,
        };
        let mut this = Sweep {
            focus: cx.focus_handle(),
            look,
            raw_look,
            p,
            look_watch,
            theme_arg,
            lang_arg,
            glass: Glass::default(),
            glass_shown: false,
            glass_started: false,
            scan: None,
            scanning: false,
            scan_secs: None,
            scan_done: None,
            scan_progress: Arc::new(scan::ScanProgress::default()),
            large_folders: Arc::new(AtomicU64::new(0)),
            schedule_busy: false,
            checked: HashSet::new(),
            advanced: false,
            confirming: false,
            cleaning: false,
            progress: Arc::new(CleanProgress::default()),
            cleaning_titles: Vec::new(),
            cleaning_files_total: 0,
            outcome: None,
            error: None,
            settings,
            settings_path,
            receipt: None,
            page: Page::Disk,
            mem: None,
            procs: Vec::new(),
            growth: Vec::new(),
            mem_watch: None,
            mem_polling: false,
            startup: None,
            startup_error: None,
            startup_icons: HashMap::new(),
            proc_icons: HashMap::new(),
            disk_icons: HashMap::new(),
            scheduled: schedule::installed(),
            schedule_error: None,
            large: None,
            large_busy: false,
            drives: usage::fixed_drives(),
            usage: None,
            usage_id: 0,
            usage_filter_focus: cx.focus_handle(),
            update_found: None,
            export_note: None,
            feedback_note: None,
            whats_new: None,
            list_scroll: ScrollHandle::new(),
            whats_new_scroll: ScrollHandle::new(),
            large_scroll: ScrollHandle::new(),
            procs_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            startup_scroll: ScrollHandle::new(),
            usage_live_scroll: ScrollHandle::new(),
            usage_scroll: ScrollHandle::new(),
            usage_biggest_scroll: ScrollHandle::new(),
            usage_types_scroll: ScrollHandle::new(),
        };
        let prev = this.settings.last_version.clone();
        if let Some(prev) = prev
            && prev != rs_core::VERSION
        {
            this.whats_new = Some(release_notes(rs_core::VERSION));
        }
        if this.settings.last_version.as_deref() != Some(rs_core::VERSION) {
            this.settings.last_version = Some(rs_core::VERSION.to_string());
            let _ = this.settings.save(&this.settings_path);
        }
        this.begin_scan(cx);
        if this.settings.update_check {
            this.check_updates(cx);
        }
        // look.json is followed while the window is open; the file is small and this costs nothing
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(1200)).await;
                if this.update_in(cx, |this, window, cx| this.poll_look(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        // coming back to the window after closing a browser is the moment to look again
        cx.observe_window_activation(window, |this, _window, cx| this.rescan_if_something_closed(cx)).detach();
        // an add-on update unpacks each version in its own folder, so a weekly clean or
        // "Start with Windows" left on before the update still names the old copy: point both at
        // this one, off the window thread
        if this.scheduled || this.settings.autostart {
            let exe = std::env::current_exe().ok();
            let (sd, sh) = schedule_time(&this.settings);
            let scheduled = this.scheduled;
            let autostart = this.settings.autostart;
            cx.spawn(async move |this, cx| {
                let Some(exe) = exe else { return };
                let (result, now) = cx
                    .background_executor()
                    .spawn(async move {
                        if autostart {
                            rs_core::autostart::refresh(&exe);
                        }
                        if !scheduled {
                            return (Ok(false), false);
                        }
                        let result = schedule::refresh_at(&exe, sd, sh);
                        (result, schedule::installed())
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.scheduled = now;
                    if let Err(e) = result {
                        this.schedule_error = Some(e);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        this
    }

    fn begin_scan(&mut self, cx: &mut Context<Self>) {
        if self.scanning || self.cleaning {
            return;
        }
        self.scanning = true;
        self.confirming = false;
        self.error = None;
        let progress = Arc::new(scan::ScanProgress::default());
        self.scan_progress = progress.clone();
        cx.notify();
        // repaint while the scan runs so the cache count moves as the caches finish
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let Ok(still) = this.update(cx, |this, cx| {
                    if this.scanning {
                        cx.notify();
                    }
                    this.scanning
                }) else {
                    break;
                };
                if !still {
                    break;
                }
            }
        })
        .detach();
        let admin_disk = self.settings.disk_admin;
        let log = log_path();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    // the reported time is the whole wait: reading the rules, finding the caches, sizing them
                    let started = Instant::now();
                    let roots = Roots::from_env();
                    let table = rules::embedded(&roots)?;
                    // the administrator fast scan: one read of the system drive's file table sizes
                    // the caches on it instead of walking their files; caches with an age or keep
                    // rule, and caches on other drives, still walk as usual
                    let pre = if admin_disk {
                        let sys = roots.system_drive.clone();
                        pages::usage::elevated_usage(&sys, SCAN_BUDGET).map(|tree| rs_core::mft::folder_sizes(&tree, &sys))
                    } else {
                        None
                    };
                    let report = rs_core::sweep::sweep_tracked(&roots, &table, SCAN_BUDGET, Arc::new(RealProbe), &rs_core::cache::path_for(&roots), pre.as_ref(), Some(progress.as_ref()));
                    let icons = crate::icons::for_found(&report.found);
                    let receipt = rs_core::log::load_receipt(&log);
                    Ok::<(scan::Report, f32, Option<Receipt>, HashMap<String, Arc<RenderImage>>), String>((report, started.elapsed().as_secs_f32(), receipt, icons))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.scanning = false;
                this.scan_done = Some(Instant::now());
                match result {
                    Ok((report, secs, receipt, icons)) => {
                        this.disk_icons = icons;
                        this.checked = report
                            .found
                            .iter()
                            .filter(|f| f.item.checked && f.running.is_none() && !this.settings.is_excluded(&f.item.id))
                            .map(|f| f.item.id.clone())
                            .collect();
                        this.scan_secs = Some(secs);
                        this.scan = Some(report);
                        this.receipt = receipt;
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Sets or clears "Never clean this" for every item a line stands for, and remembers it. An
    /// excluded cache is never ticked, never counted and never handed to a clean.
    fn toggle_excluded(&mut self, ids: &[String], cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let all_excluded = ids.iter().all(|id| self.settings.is_excluded(id));
        for id in ids {
            self.settings.set_excluded(id, !all_excluded);
            if !all_excluded {
                self.checked.remove(id);
            } else if let Some(f) = self.scan.as_ref().and_then(|r| r.found.iter().find(|f| &f.item.id == id))
                && f.item.checked
                && f.running.is_none()
            {
                // turning the exclusion back off puts a cache that is normally recommended back in the selection
                self.checked.insert(id.clone());
            }
        }
        let _ = self.settings.save(&self.settings_path);
        cx.notify();
    }

    /// After closing a browser and coming back, look again on its own so its space shows up
    /// without the person having to press anything.
    fn rescan_if_something_closed(&mut self, cx: &mut Context<Self>) {
        if self.scanning || self.cleaning || self.confirming {
            return;
        }
        let Some(scan) = &self.scan else { return };
        let busy_programs = scan.found.iter().any(|f| f.bytes > 0 && f.running.is_some());
        let cooled = self.scan_done.is_none_or(|at| at.elapsed() >= FOCUS_RESCAN_AFTER);
        if busy_programs && cooled {
            self.begin_scan(cx);
        }
    }

    // ------------------------------------------------------------------ pages ---- //

    /// Switches to the Memory page and starts sampling right away. The watch starts from the
    /// first sample after the page opens, so a program is only called growing if it grew while
    /// the page was there to see it.
    fn open_memory(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Memory {
            return;
        }
        self.page = Page::Memory;
        self.mem_watch = None;
        self.growth.clear();
        cx.notify();
        self.poll_memory(cx);
    }

    fn poll_memory(&mut self, cx: &mut Context<Self>) {
        if self.mem_polling {
            return;
        }
        self.mem_polling = true;
        cx.spawn(async move |this, cx| {
            // icons read once per exe path for this run of the page; a path with no icon is kept
            // as None so it is not asked for again every two seconds
            let mut icons: HashMap<String, Option<Arc<RenderImage>>> = HashMap::new();
            loop {
                let (m, procs) = cx.background_executor().spawn(async { (mem::memory(), mem::processes()) }).await;
                let mut sorted = procs;
                sorted.sort_by_key(|p| std::cmp::Reverse(p.private));
                // the icons of the biggest few programs, read off the UI thread before the sample
                // is drawn; only the paths not asked for yet
                let need: Vec<String> = sorted
                    .iter()
                    .take(14)
                    .map(|p| p.path.clone())
                    .filter(|path| !path.is_empty() && !icons.contains_key(path))
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect();
                if !need.is_empty() {
                    let loaded: Vec<(String, Option<Arc<RenderImage>>)> = cx
                        .background_executor()
                        .spawn(async move {
                            need.into_iter()
                                .map(|path| {
                                    let icon = crate::icons::for_path(std::path::Path::new(&path));
                                    (path, icon)
                                })
                                .collect()
                        })
                        .await;
                    icons.extend(loaded);
                }
                let shown: Vec<(String, Arc<RenderImage>)> = sorted
                    .iter()
                    .take(14)
                    .filter_map(|p| icons.get(&p.path).and_then(|o| o.as_ref()).map(|icon| (p.path.clone(), icon.clone())))
                    .collect();
                let Ok(keep) = this.update(cx, |this, cx| {
                    if this.page != Page::Memory {
                        this.mem_polling = false;
                        return false;
                    }
                    this.mem = Some(m);
                    match this.mem_watch.as_mut() {
                        Some(w) => this.growth = w.observe(&sorted),
                        None => {
                            this.growth.clear();
                            this.mem_watch = Some(mem::Watch::new(&sorted));
                        }
                    }
                    for (path, icon) in shown {
                        this.proc_icons.entry(path).or_insert(icon);
                    }
                    this.procs = sorted;
                    cx.notify();
                    true
                }) else {
                    break;
                };
                if !keep {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(2000)).await;
            }
        })
        .detach();
    }

    /// Opens the Large files page and walks the user's folder for the biggest files.
    fn open_large(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Large {
            return;
        }
        self.page = Page::Large;
        cx.notify();
        if self.large.is_none() && !self.large_busy {
            self.scan_large(cx);
        }
    }

    /// Walks the user's folder for the biggest files, off the window thread.
    fn scan_large(&mut self, cx: &mut Context<Self>) {
        if self.large_busy {
            return;
        }
        self.large_busy = true;
        self.large = None;
        let folders = Arc::new(AtomicU64::new(0));
        self.large_folders = folders.clone();
        cx.notify();
        // repaint while the walk runs so the folder count moves and the placeholder rows keep time
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let Ok(still) = this.update(cx, |this, cx| {
                    if this.large_busy {
                        cx.notify();
                    }
                    this.large_busy
                }) else {
                    break;
                };
                if !still {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let report = cx
                .background_executor()
                .spawn(async move {
                    let roots = Roots::from_env();
                    large::large_files_tracked(&roots, large::MIN_BYTES, large::BUDGET, large::MAX_ROWS, Some(folders.as_ref()))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.large = Some(report);
                this.large_busy = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// Flips the weekly clean switch on screen at once, then writes the change to Task Scheduler
    /// off the window thread and settles on what Windows actually holds.
    fn toggle_schedule(&mut self, cx: &mut Context<Self>) {
        if self.schedule_busy {
            return;
        }
        let turn_on = !self.scheduled;
        self.scheduled = turn_on;
        self.write_schedule(turn_on, cx);
    }

    /// Registers or removes the weekly clean in Task Scheduler off the window thread. A refusal
    /// puts the switch back to what Windows still has and says why.
    fn write_schedule(&mut self, on: bool, cx: &mut Context<Self>) {
        self.schedule_error = None;
        let exe = if on {
            match std::env::current_exe() {
                Ok(e) => Some(e),
                Err(_) => {
                    self.scheduled = !on;
                    self.schedule_error = Some(
                        t(
                            "Could not find where RustySweep is installed.",
                            "RustySweep'in nereye kurulu olduğu bulunamadı.",
                            "RustySweep wurde nicht gefunden.",
                            "No se encontró dónde está instalado RustySweep.",
                            "RustySweep이 어디에 설치됐는지 찾지 못했어요.",
                        )
                        .to_string(),
                    );
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let (day, hour) = schedule_time(&self.settings);
        self.schedule_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (result, now) = cx
                .background_executor()
                .spawn(async move {
                    let result = match &exe {
                        Some(path) => schedule::enable_at(path, day, hour),
                        None => schedule::disable(),
                    };
                    (result, schedule::installed())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.schedule_busy = false;
                this.scheduled = now;
                this.schedule_error = result.err();
                cx.notify();
            });
        })
        .detach();
    }

    fn open_startup(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Startup {
            return;
        }
        self.page = Page::Startup;
        self.startup_error = None;
        self.reload_startup();
        cx.notify();
    }

    fn reload_startup(&mut self) {
        let entries = startup::list();
        for e in &entries {
            if !self.startup_icons.contains_key(&e.command)
                && let Some(icon) = crate::icons::for_command(&e.command)
            {
                self.startup_icons.insert(e.command.clone(), icon);
            }
        }
        self.startup = Some(entries);
    }

    /// Switches one of your own entries the way Task Manager does. The list is read again from
    /// disk afterwards, so what shows is what Windows now has, whatever the write returned.
    fn toggle_startup(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        let Some(entry) = self.startup.as_ref().and_then(|l| l.iter().find(|e| startup::id_of(e) == id)).cloned() else { return };
        self.startup_error = startup::set_enabled(&entry, on).err();
        self.reload_startup();
        cx.notify();
    }

    fn set_checked(&mut self, id: &str, on: bool) {
        if on {
            self.checked.insert(id.to_string());
        } else {
            self.checked.remove(id);
        }
    }

    /// The items worth showing: one whose caches are already empty (0 bytes) is left out, so a
    /// clean list does not keep listing what it just freed.
    fn visible(&self) -> Vec<&scan::Found> {
        self.scan.as_ref().map(|r| r.found.iter().filter(|f| f.bytes > 0).collect()).unwrap_or_default()
    }

    fn check_all(&mut self, on: bool) {
        let ids: Vec<String> = if on {
            self.visible().into_iter().filter(|f| f.running.is_none() && !self.settings.is_excluded(&f.item.id)).map(|f| f.item.id.clone()).collect()
        } else {
            Vec::new()
        };
        self.checked = ids.into_iter().collect();
    }

    fn can_clean(&self) -> bool {
        !self.scanning && !self.cleaning && !self.selected_founds().is_empty()
    }

    fn selected_founds(&self) -> Vec<scan::Found> {
        let all: Vec<scan::Found> = self.visible().into_iter().cloned().collect();
        settings::cleanable(&all, &self.checked, &self.settings)
    }

    fn clean_selected(&mut self, cx: &mut Context<Self>) {
        let founds = self.selected_founds();
        if founds.is_empty() {
            return;
        }
        let log = log_path();
        self.confirming = false;
        self.cleaning = true;
        self.outcome = None;
        let progress = Arc::new(CleanProgress::default());
        progress.total_est.store(founds.iter().map(|f| f.bytes).sum(), Ordering::Relaxed);
        self.progress = progress.clone();
        self.cleaning_titles = founds.iter().map(|f| i18n::item_title(&f.item.title)).collect();
        self.cleaning_files_total = founds.iter().map(|f| f.files).sum();
        cx.notify();
        self.poll_clean(cx);
        cx.spawn(async move |this, cx| {
            let (summary, receipt) = cx
                .background_executor()
                .spawn(async move {
                    let roots = Roots::from_env();
                    let mut file_log = rs_core::log::Log::open(&log).ok();
                    let mut s = Summary { freed: 0, removed_files: 0, skipped: 0, refused: Vec::new(), log: log.clone(), free_now: None };
                    let mut done_est = 0u64;
                    for (i, f) in founds.iter().enumerate() {
                        progress.item.store(i, Ordering::Relaxed);
                        progress.done_est.store(done_est, Ordering::Relaxed);
                        progress.item_est.store(f.bytes, Ordering::Relaxed);
                        progress.item_freed.store(0, Ordering::Relaxed);
                        let before_freed = s.freed;
                        let before_files = s.removed_files;
                        let live = progress.clone();
                        let out = clean::clean_with(f, &roots, &rs_core::scan::RealProbe, file_log.as_mut(), &mut |o: &clean::Outcome| {
                            live.item_freed.store(o.freed, Ordering::Relaxed);
                            live.freed.store(before_freed + o.freed, Ordering::Relaxed);
                            live.files.store(before_files + o.removed_files, Ordering::Relaxed);
                        });
                        done_est += f.bytes;
                        if let Some(r) = out.refused {
                            s.refused.push(r);
                        }
                        s.freed += out.freed;
                        s.removed_files += out.removed_files;
                        s.skipped += out.skipped.len();
                    }
                    s.free_now = free_now().map(|(_, free)| free);
                    drop(file_log);
                    let receipt = rs_core::log::add_receipt(&log, s.freed, &rs_core::log::timestamp());
                    (s, receipt)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.cleaning = false;
                this.receipt = Some(receipt);
                this.outcome = Some(summary);
                this.checked.clear();
                this.begin_scan(cx);
            });
        })
        .detach();
    }

    /// Redraws the window while a clean runs, so the progress bar moves with the background
    /// thread's numbers. The loop ends when the clean sets `cleaning` back to false.
    fn poll_clean(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let Ok(still) = this.update(cx, |this, cx| {
                    if this.cleaning {
                        cx.notify();
                    }
                    this.cleaning
                }) else {
                    break;
                };
                if !still {
                    break;
                }
            }
        })
        .detach();
    }

    // ------------------------------------------------------------------ the look ----

    fn poll_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.look_watch.poll() else { return };
        let build = look::windows_build();
        let parsed = text.as_deref().and_then(|t| serde_json::from_str::<look::LookFile>(t).ok());
        let new_look = match parsed {
            Some(f) => look::resolve(&f, build),
            None => {
                let system_dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
                look::fallback(self.theme_arg.as_deref(), system_dark, build)
            }
        };
        self.raw_look = new_look.clone();
        let new_look = look::theme_override(new_look, self.settings.theme.as_deref(), build);
        i18n::set_language(self.settings.language.as_deref().or(new_look.language.as_deref()).or(self.lang_arg.as_deref()));
        Theme::change(if new_look.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
        let shown = self.glass_shown;
        let mut base = new_look.palette;
        if let Some(hex) = self.settings.accent.as_deref().and_then(palette::parse_hex) {
            base = base.with_accent(hex);
        }
        let palette = if shown { base.over_glass(new_look.surface) } else { base };
        self.p = palette;
        if shown {
            window.set_background_appearance(WindowBackgroundAppearance::Transparent);
        } else {
            window.set_background_appearance(new_look.material);
        }
        sync_kit_theme(cx, &self.p);
        apply_font(cx, new_look.font_family.as_deref(), new_look.text_px);
        let want_glass = new_look.glass;
        self.look = new_look;
        if want_glass && !self.glass_started {
            self.glass_started = true;
            self.start_glass(window, cx);
        } else if !want_glass {
            self.glass.stop();
            self.glass_shown = false;
            self.glass_started = false;
        }
        cx.notify();
    }

    /// Over the glass the palette thins (see `Palette::over_glass`); over Mica it is the plain one.
    fn palette_for(&self, glass_shown: bool) -> Palette {
        let mut base = self.look.palette;
        if let Some(hex) = self.settings.accent.as_deref().and_then(palette::parse_hex) {
            base = base.with_accent(hex);
        }
        let mut out = if glass_shown { base.over_glass(self.look.surface) } else { base };
        let anim = self.settings.anim.as_deref().unwrap_or(if self.settings.reduced { "off" } else { "full" });
        out.fx = anim != "off";
        out.glow = anim == "full";
        out
    }

    /// The light catching the top edge of a pane over the glass (rustyfiles' glass look); over
    /// Mica a card stays flat.
    fn glass_edge(p: Palette) -> AnyElement {
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(1.5))
            .rounded_t(px(12.0))
            .bg(linear_gradient(
                90.,
                linear_color_stop(Hsla { a: 0.20, ..p.text }, 0.),
                linear_color_stop(Hsla { a: 0.0, ..p.text }, 1.),
            ))
            .into_any_element()
    }

    /// While a scan runs, a light runs round the rim of the window itself — clockwise, top edge
    /// first — drawn over everything, so the whole window is what says it is busy. Each edge is a
    /// faint line of its own colour with the travelling piece on top of it.
    fn scan_frame(p: Palette) -> AnyElement {
        let a = p.accent;
        let head = Hsla { l: (a.l + 0.10).min(1.0), a: 1.0, ..a };
        let soft = Hsla { a: 0.13, ..a };
        let none = Hsla { a: 0.0, ..a };
        // the comet is a little longer and the lap a little slower than before, so the light
        // reads as a search rather than a blink; a corner flares as the head turns it
        const SEG: f32 = 0.36;
        fn dot(c: f32, a: Hsla, head: Hsla) -> Div {
            div()
                .absolute()
                .w(px(6.0))
                .h(px(6.0))
                .rounded_full()
                .bg(Hsla { a: c * 0.9, ..head })
                .shadow(vec![BoxShadow::new(px(0.), px(0.), Hsla { a: c * 0.85, ..a }).blur_radius(px(11.0))])
        }
        div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .with_animation("rs-scan-frame", Animation::new(Duration::from_millis(2000)).repeat(), move |el, delta| {
                let pos = delta * 4.0;
                // how bright edge `i` is, and where along it the piece sits (0..1, a little off either end)
                let shade = |i: f32| -> (f32, f32) {
                    let local = pos - i;
                    let alpha = if local < -0.16 || local > 1.16 {
                        0.0
                    } else if local < 0.0 {
                        1.0 + local / 0.16
                    } else if local > 1.0 {
                        1.0 - (local - 1.0) / 0.16
                    } else {
                        1.0
                    };
                    (local.clamp(-SEG, 1.0), alpha.clamp(0.0, 1.0))
                };
                let (t, ta) = shade(0.0);
                let (r, ra) = shade(1.0);
                let (b, ba) = shade(2.0);
                let (l, la) = shade(3.0);
                let top = div()
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .right(px(0.))
                    .h(px(2.4))
                    .bg(soft)
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .top(px(0.))
                            .h_full()
                            .w(relative(SEG))
                            .left(relative(t))
                            .bg(linear_gradient(90., linear_color_stop(none, 0.), linear_color_stop(Hsla { a: ta, ..head }, 1.))),
                    );
                let right = div()
                    .absolute()
                    .top(px(0.))
                    .right(px(0.))
                    .bottom(px(0.))
                    .w(px(2.4))
                    .bg(soft)
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .right(px(0.))
                            .w_full()
                            .h(relative(SEG))
                            .top(relative(r))
                            .bg(linear_gradient(180., linear_color_stop(none, 0.), linear_color_stop(Hsla { a: ra, ..head }, 1.))),
                    );
                let bottom = div()
                    .absolute()
                    .bottom(px(0.))
                    .left(px(0.))
                    .right(px(0.))
                    .h(px(2.4))
                    .bg(soft)
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .bottom(px(0.))
                            .h_full()
                            .w(relative(SEG))
                            .right(relative(b))
                            .bg(linear_gradient(270., linear_color_stop(none, 0.), linear_color_stop(Hsla { a: ba, ..head }, 1.))),
                    );
                let left = div()
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .bottom(px(0.))
                    .w(px(2.4))
                    .bg(soft)
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .left(px(0.))
                            .w_full()
                            .h(relative(SEG))
                            .bottom(relative(l))
                            .bg(linear_gradient(0., linear_color_stop(none, 0.), linear_color_stop(Hsla { a: la, ..head }, 1.))),
                    );
                // the corner nearest the head catches the light
                let turn = (1.0 - (pos - pos.round()).abs() / 0.42).clamp(0.0, 1.0);
                let corner = |top_amt: Option<f32>, left_amt: Option<f32>| {
                    let mut d = dot(turn, a, head);
                    d = match top_amt {
                        Some(v) => d.top(px(v)),
                        None => d.bottom(px(-1.0)),
                    };
                    d = match left_amt {
                        Some(v) => d.left(px(v)),
                        None => d.right(px(-1.0)),
                    };
                    d.bg(Hsla { a: turn * 0.9, ..head })
                };
                el.child(top)
                    .child(right)
                    .child(bottom)
                    .child(left)
                    .child(corner(Some(-1.0), Some(-1.0)))
                    .child(corner(Some(-1.0), None))
                    .child(corner(None, None))
                    .child(corner(None, Some(-1.0)))
            })
            .into_any_element()
    }

    /// A soft fade at the foot of the list so the last row scrolls under it instead of being
    /// sliced in half by the card edge.
    fn list_fade(p: Palette) -> AnyElement {
        let under = if p.glass { Hsla { a: 0.85, ..p.card_bg } } else { p.card_bg };
        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(26.0))
            .rounded_b(px(12.0))
            .bg(linear_gradient(
                180.,
                linear_color_stop(Hsla { a: 0.0, ..under }, 0.),
                linear_color_stop(under, 1.),
            ))
            .into_any_element()
    }

    fn start_glass(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Glass::set_look(self.look.hg);
        let hwnd = glass::window_hwnd(window);
        let ok = self.glass.start(hwnd, self.p.dark);
        ui_log(&format!("glass start hwnd={hwnd} ok={ok} failure={:?}", self.glass.failure()));
        if !ok {
            return;
        }
        let generation = self.glass.generation();
        cx.spawn_in(window, async move |this, cx| {
            let mut last_state = "";
            loop {
                let Ok(shown) = this.update(cx, |this, _| this.glass.shown()) else { break };
                let Ok(cur) = this.update(cx, |this, _| this.glass.state_name()) else { break };
                if cur != last_state {
                    ui_log(&format!("glass state -> {cur}"));
                    last_state = cur;
                }
                let ms = if shown { 500 } else { 50 };
                cx.background_executor().timer(Duration::from_millis(ms)).await;
                let Ok(go_on) = this.update_in(cx, |this, window, cx| match this.glass.poll(generation) {
                    Poll::Stop => {
                        ui_log("glass stopped");
                        false
                    }
                    Poll::Starting => true,
                    Poll::Running { first } => {
                        if first {
                            ui_log("glass running");
                            this.set_glass_shown(true, window, cx);
                        }
                        true
                    }
                    Poll::Failed => {
                        ui_log(&format!("glass failed: {:?}", this.glass.failure()));
                        this.set_glass_shown(false, window, cx);
                        false
                    }
                }) else {
                    break;
                };
                if !go_on {
                    break;
                }
            }
        })
        .detach();
    }

    fn set_glass_shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.glass_shown == shown {
            return;
        }
        self.glass_shown = shown;
        self.p = self.palette_for(shown);
        if shown {
            window.set_background_appearance(WindowBackgroundAppearance::Transparent);
        } else {
            window.set_background_appearance(self.look.material);
        }
        sync_kit_theme(cx, &self.p);
        cx.notify();
    }

    // ---------------------------------------------------------------- the elements ----

    fn titlebar_bg(&self) -> Hsla {
        if self.glass_shown { Hsla { a: look::glass_bar_wash(self.look.surface), ..self.p.card_bg } } else { self.p.window_bg }
    }

    /// The weekly clean switch at the foot of the Disk card.
    fn schedule_row(&self, z: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let on = self.scheduled;
        let label = if on {
            t("Every Sunday at noon", "Her pazar öğlen", "Jeden Sonntag um 12 Uhr", "Domingos al mediodía", "매주 일요일 정오")
        } else {
            t("Clean every Sunday", "Her pazar temizle", "Jeden Sonntag bereinigen", "Limpiar los domingos", "매주 일요일 정리")
        };
        let on_schedule = cx.listener(|this, _: &ClickEvent, _w, cx| this.toggle_schedule(cx));
        // sliding pill, same control as Startup and Settings; the knob glides, the track glows when on
        let knob = div()
            .absolute()
            .top(px(2.0 * z))
            .size(px(14.0 * z))
            .rounded_full()
            .bg(if on { p.accent_text } else { p.text_secondary });
        let knob: AnyElement = if p.fx {
            knob.with_animation(ElementId::Name(format!("rs-sw-sched-{on}").into()), Animation::new(Duration::from_millis(180)), move |el, d| {
                let x = if on { 3.0 + d * 18.0 } else { 21.0 - d * 18.0 };
                el.left(px(x * z))
            })
            .into_any_element()
        } else {
            knob.left(px((if on { 21.0 } else { 3.0 }) * z)).into_any_element()
        };
        let track = h_flex()
            .id(ElementId::Name("rs-schedule".into()))
            .relative()
            .cursor_pointer()
            .w(px(38.0 * z))
            .h(px(18.0 * z))
            .rounded_full()
            .bg(if on {
                linear_gradient(
                    180.,
                    linear_color_stop(Hsla { l: (p.accent.l + 0.08).min(1.0), ..p.accent }, 0.0),
                    linear_color_stop(p.accent, 1.0),
                )
            } else {
                linear_gradient(180., linear_color_stop(p.tile_bg, 0.), linear_color_stop(p.tile_bg, 1.))
            })
            .border_1()
            .border_color(if on { Hsla { a: 0.55, ..p.accent } } else { p.border_strong })
            .when(on && p.glow, |d| {
                d.shadow(vec![BoxShadow::new(px(0.), px(1.0 * z), Hsla { a: 0.45, ..p.accent }).blur_radius(px(8.0 * z))])
            })
            .hover(|s| s.border_color(Hsla { a: 0.6, ..p.accent }))
            .on_click(on_schedule)
            .child(knob);
        let mut row = h_flex().items_center().gap(px(7.0 * z)).child(track).child(
            div()
                .text_size(px(11.5 * z))
                .text_color(if on { p.text } else { p.text_secondary })
                .child(label),
        );
        if on {
            // a quiet sparkle breathes beside the label while the weekly clean is armed
            let sp = icon(ICON_SPARKLES, 13.0 * z, p.accent);
            row = row.child(if p.fx {
                sp.with_animation("rs-sched-spark", Animation::new(Duration::from_millis(2200)).repeat(), move |el, d| {
                    let t = (d * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                    el.opacity(0.35 + 0.65 * t)
                })
                .into_any_element()
            } else {
                sp.into_any_element()
            });
        }
        if self.schedule_busy {
            row = row.child(
                div()
                    .text_size(px(11.5 * z))
                    .text_color(p.text_tertiary)
                    .child(t("Saving…", "Kaydediliyor…", "Speichern…", "Guardando…", "저장 중…")),
            );
        }
        if let Some(err) = &self.schedule_error {
            row = row.child(div().text_size(px(11.5 * z)).text_color(p.text_secondary).child(err.clone()));
        }
        row.into_any_element()
    }

    /// The card at the top: the number, the one button, and the sentence that answers "will it
    /// touch my stuff?".
    fn hero(&self, z: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let card = v_flex()
            .w_full()
            .rounded(px(12.0))
            .bg(card_bg(p))
            .border_1()
            .border_color(p.border)
            .px(px(16.0 * z))
            .py(px(12.0 * z))
            .gap(px(8.0 * z))
            .relative()
            .overflow_hidden()
            .shadow(card_shadow(p, true, z))
            .when(p.glass, |d| d.child(Self::glass_edge(p)));

        let on_scan = cx.listener(|this, _: &ClickEvent, _w, cx| this.begin_scan(cx));
        let on_free = cx.listener(|this, _: &ClickEvent, _w, cx| {
            if this.can_clean() {
                this.confirming = true;
                cx.notify();
            }
        });

        if self.scanning {
            // name the wait and how many caches are done: the count starts once the search has
            // found them and the sizes are being read
            let total = self.scan_progress.total_items.load(Ordering::Relaxed);
            let done = self.scan_progress.done_items.load(Ordering::Relaxed).min(total);
            let line = if total > 0 {
                i18n::scanning_caches(done, total)
            } else {
                t("Looking for caches that come back by themselves.", "Kendiliğinden geri gelen önbellekler aranıyor.", "Gesucht werden Caches, die von selbst wiederkommen.", "Buscando cachés que vuelven por sí solas.", "자동으로 다시 생성되는 캐시를 찾고 있어요.").to_string()
            };
            return card
                .child(
                    div()
                        .text_size(px(18.0 * z))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(t("Scanning…", "Taranıyor…", "Wird gescannt…", "Analizando…", "스캔 중…")),
                )
                .child(div().text_size(px(12.5 * z)).font_features(tnum()).text_color(p.text_secondary).child(line))
                .into_any_element();
        }

        if let Some(err) = &self.error {
            return card
                .child(
                    div()
                        .text_size(px(18.0 * z))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(t("Could not scan", "Taranamadı", "Scan fehlgeschlagen", "No se pudo analizar", "스캔할 수 없어요")),
                )
                .child(div().text_size(px(12.5 * z)).text_color(p.text_secondary).child(err.clone()))
                .child(
                    h_flex().gap(px(8.0)).child(button(
                        "rs-scan-error",
                        t("Scan again", "Yeniden tara", "Erneut scannen", "Analizar de nuevo", "다시 스캔"),
                        Btn::Quiet,
                        Some(ICON_REFRESH),
                        true,
                        z,
                        p,
                        on_scan,
                    )),
                )
                .into_any_element();
        }

        let visible = self.visible();
        let picked = self.selected_founds();
        let picked_bytes: u64 = picked.iter().map(|f| f.bytes).sum();
        let picked_files: u64 = picked.iter().map(|f| f.files).sum();
        // while a clean runs, the big number counts what has been freed so far
        let headline_bytes = if self.cleaning { self.progress.freed.load(Ordering::Relaxed) } else { picked_bytes };
        let headline_tail = if self.cleaning {
            t("freed so far", "şimdiye kadar boşaltıldı", "bisher freigegeben", "liberados hasta ahora", "지금까지 확보")
        } else {
            t("can be freed", "boşaltılabilir", "können freigegeben werden", "se pueden liberar", "확보 가능")
        };

        // nothing to clean right now: a short, kind answer, not an empty table. In the simple view
        // "nothing" also covers "only the caches that are left out are non-empty".
        let nothing_more = visible.is_empty() || (!self.advanced && picked.is_empty());
        if self.scan.is_some() && nothing_more {
            let mut card = card
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(10.0 * z))
                        .child(icon(ICON_SPARKLES, 18.0 * z, p.accent))
                        .child(
                            div()
                                .text_size(px(18.0 * z))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(t("Nothing to clean right now", "Şu an temizlenecek bir şey yok", "Gerade nichts zu bereinigen", "No hay nada que limpiar ahora mismo", "지금은 정리할 항목이 없어요")),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.5 * z))
                        .text_color(p.text_secondary)
                        .child(t("You're good. Caches refill as you browse.", "Her şey yolunda. Gezdikçe önbellekler yeniden dolar.", "Alles gut. Caches füllen sich beim Surfen wieder.", "Todo bien. Las cachés se vuelven a llenar mientras navegas.", "깨끗한 상태예요. 웹을 둘러보면 캐시가 다시 쌓여요.")),
                );
            if !visible.is_empty() {
                card = card.child(
                    div()
                        .text_size(px(12.0 * z))
                        .text_color(p.text_tertiary)
                        .child(t(
                            "Development caches and the Recycle Bin are left out.",
                            "Geliştirme önbellekleri ve Geri Dönüşüm Kutusu dışarıda.",
                            "Entwicklungswerkzeuge und der Papierkorb bleiben außen vor.",
                            "Las cachés de desarrollo y la Papelera de reciclaje quedan fuera.",
                            "개발 캐시와 휴지통은 제외되어 있어요.",
                        )),
                );
            }
            return card
                .child(
                    h_flex().gap(px(8.0)).child(button(
                        "rs-scan-empty",
                        t("Scan again", "Yeniden tara", "Erneut scannen", "Analizar de nuevo", "다시 스캔"),
                        Btn::Quiet,
                        Some(ICON_REFRESH),
                        !self.cleaning,
                        z,
                        p,
                        on_scan,
                    )),
                )
                .child(self.schedule_row(z, cx))
                .into_any_element();
        }

        // ---- the result: one big number, one main button
        let free_label = if self.cleaning {
            t("Cleaning…", "Temizleniyor…", "Wird gereinigt…", "Limpiando…", "정리 중…")
        } else {
            t("Free up space", "Yer aç", "Speicher freigeben", "Liberar espacio", "공간 확보")
        };
        let mut body = card
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(16.0 * z))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.0 * z))
                            .child(
                                h_flex()
                                    .items_end()
                                    .gap(px(8.0 * z))
                                    .child(
                                        div()
                                            .text_size(px(32.0 * z))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .font_features(tnum())
                                            .text_color(p.text)
                                            .child(human(headline_bytes)),
                                    )
                                    .child(
                                        div()
                                            .pb(px(4.0 * z))
                                            .text_size(px(13.0 * z))
                                            .font_features(tnum())
                                            .text_color(p.text_secondary)
                                            .child(headline_tail),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0 * z))
                                    .font_features(tnum())
                                    .text_color(p.text_tertiary)
                                    .child(taken_line(picked_files, self.scan_secs)),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0 * z))
                            .child(button(
                                "rs-scan",
                                t("Scan again", "Yeniden tara", "Erneut scannen", "Analizar de nuevo", "다시 스캔"),
                                Btn::Quiet,
                                Some(ICON_REFRESH),
                                !self.cleaning,
                                z,
                                p,
                                on_scan,
                            ))
                            .child(button(
                                "rs-free",
                                free_label,
                                Btn::Primary,
                                Some(ICON_BROOM),
                                self.can_clean(),
                                z,
                                p,
                                on_free,
                            )),
                    ),
            );

        // the clean that is running: which item it is on, how many files it has removed and a
        // bar that fills as the scan's estimate is worked off
        if self.cleaning {
            let pr = &self.progress;
            let total_est = pr.total_est.load(Ordering::Relaxed).max(1);
            let done_est = pr.done_est.load(Ordering::Relaxed);
            let item_est = pr.item_est.load(Ordering::Relaxed);
            let item_freed = pr.item_freed.load(Ordering::Relaxed);
            let fraction = ((done_est + item_freed.min(item_est)) as f32 / total_est as f32).clamp(0.0, 1.0);
            let title = self.cleaning_titles.get(pr.item.load(Ordering::Relaxed)).cloned().unwrap_or_default();
            let files_done = pr.files.load(Ordering::Relaxed).min(self.cleaning_files_total);
            let mut track = h_flex().w_full().h(px(8.0 * z)).rounded(px(4.0)).overflow_hidden().bg(Hsla { a: 0.10, ..p.text });
            if fraction > 0.0 {
                track = track.child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded(px(4.0))
                        .bg(linear_gradient(
                            90.,
                            linear_color_stop(Hsla { l: (p.accent.l + 0.08).min(1.0), ..p.accent }, 0.0),
                            linear_color_stop(p.accent, 1.0),
                        ))
                        .shadow(vec![BoxShadow::new(px(0.), px(0.), Hsla { a: 0.55, ..p.accent }).blur_radius(px(8.0 * z))]),
                );
            }
            body = body
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(8.0 * z))
                        .child(div().text_size(px(12.5 * z)).text_color(p.text_secondary).child(title))
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_size(px(11.5 * z))
                                .text_color(p.text_tertiary)
                                .child(i18n::cleaning_files(files_done, self.cleaning_files_total)),
                        ),
                )
                .child(track);
        }

        // the scan ran out of time: say so plainly
        let partial = self.scan.as_ref().is_some_and(|r| r.partial);
        if partial {
            body = body.child(
                h_flex()
                    .items_center()
                    .gap(px(6.0 * z))
                    .child(icon(ICON_ALERT, 14.0 * z, p.accent))
                    .child(
                        div()
                            .text_size(px(12.0 * z))
                            .text_color(p.text_secondary)
                            .child(t(
                                "The scan stopped early, so some places weren't checked.",
                                "Tarama erken durdu; bazı yerlere bakılmadı.",
                                "Der Scan hat zu früh gestoppt, manche Orte wurden nicht geprüft.",
                                "El análisis se detuvo antes de tiempo, así que no se revisaron algunos sitios.",
                                "스캔이 일찍 멈춰서 일부 위치는 확인하지 못했어요.",
                            )),
                    ),
            );
        }

        // something is open: say which and what closing it is worth
        let busy: Vec<&scan::Found> = visible.iter().copied().filter(|f| f.running.is_some()).collect();
        if !busy.is_empty() && !self.cleaning {
            let mut names: Vec<String> = Vec::new();
            for f in &busy {
                let name = i18n::item_title(&f.item.title);
                if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                    names.push(name);
                }
            }
            let extra: u64 = busy.iter().map(|f| f.bytes).sum();
            let more = names.len().saturating_sub(3);
            if more > 0 {
                names.truncate(3);
            }
            let who = if more > 0 { i18n::and_more(&names.join(", "), more) } else { join_names(&names) };
            let hint = i18n::open_hint(&who, names.len() <= 1 && more == 0, &human(extra));
            body = body.child(
                h_flex()
                    .items_center()
                    .gap(px(7.0 * z))
                    .px(px(10.0 * z))
                    .py(px(5.0 * z))
                    .rounded_full()
                    .bg(Hsla { a: if p.dark { 0.09 } else { 0.07 }, ..p.accent })
                    .border_1()
                    .border_color(Hsla { a: 0.22, ..p.accent })
                    .child(icon(ICON_PAUSE, 13.0 * z, p.accent))
                    .child(div().text_size(px(11.5 * z)).text_color(p.text_secondary).child(hint)),
            );
        }

        // the promise and, in the simple view, what is left out: one quiet line
        let promise = t(
            "Cache files only. Your files stay.",
            "Yalnızca önbellek dosyaları. Dosyaların kalır.",
            "Nur Cache-Dateien. Deine Dateien bleiben.",
            "Solo caché. Tus archivos se quedan.",
            "캐시 파일만. 내 파일은 그대로.",
        );
        let left_out = visible.iter().any(|f| !self.checked.contains(&f.item.id) && f.running.is_none());
        let safety = if !self.advanced && left_out {
            let left = t(
                "Dev caches and the Recycle Bin left out",
                "Geliştirme önbellekleri ve Geri Dönüşüm Kutusu dışarıda",
                "Entwicklungscaches und Papierkorb außen vor",
                "Cachés de desarrollo y Papelera fuera",
                "개발 캐시와 휴지통은 제외",
            );
            format!("{promise}  ·  {left}")
        } else {
            promise.to_string()
        };
        body = body.child(
            h_flex()
                .items_center()
                .gap(px(6.0 * z))
                .child(icon(ICON_SHIELD, 14.0 * z, p.text_tertiary))
                .child(div().text_size(px(11.5 * z)).text_color(p.text_secondary).child(safety)),
        );

        // footer: what earlier cleans freed on the left, the weekly switch on the right
        let mut foot = h_flex().w_full().items_center().gap(px(10.0 * z));
        if let Some(r) = &self.receipt {
            foot = foot.child(
                div()
                    .text_size(px(11.5 * z))
                    .font_features(tnum())
                    .text_color(p.text_tertiary)
                    .child(receipt_line(r)),
            );
        }
        foot = foot.child(div().flex_1()).child(self.schedule_row(z, cx));
        body = body.child(foot);
        if p.fx {
            body.with_animation(("rs-hero", headline_bytes), Animation::new(Duration::from_millis(260)), |el, d| {
                el.opacity(d.clamp(0.0, 1.0))
            })
            .into_any_element()
        } else {
            body.into_any_element()
        }
    }

    fn confirm_card(&self, z: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let founds = self.selected_founds();
        let folders: usize = founds.iter().map(|f| f.item.dirs.len()).sum();
        let bytes: u64 = founds.iter().map(|f| f.bytes).sum();
        let text = i18n::confirm_ask(&human(bytes), folders);
        let on_cancel = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.confirming = false;
            cx.notify();
        });
        let on_confirm = cx.listener(|this, _: &ClickEvent, _w, cx| this.clean_selected(cx));
        v_flex()
            .w_full()
            .gap(px(10.0 * z))
            .px(px(18.0 * z))
            .py(px(12.0 * z))
            .rounded(px(12.0))
            .bg(card_bg(p))
            .border_1()
            .border_color(Hsla { a: 0.55, ..p.accent })
            .relative()
            .shadow(card_shadow(p, true, z))
            .when(p.glass, |d| d.child(Self::glass_edge(p)))
            .child(div().text_size(px(13.0 * z)).text_color(p.text).child(text))
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(px(8.0 * z))
                    .child(button("rs-cancel", t("Cancel", "Vazgeç", "Abbrechen", "Cancelar", "취소"), Btn::Quiet, None, true, z, p, on_cancel))
                    .child(button("rs-confirm", t("Clean now", "Temizle", "Jetzt bereinigen", "Limpiar ahora", "지금 정리"), Btn::Primary, None, true, z, p, on_confirm)),
            )
            .into_any_element()
    }

    fn outcome_card(&self, z: f32) -> Option<AnyElement> {
        let s = self.outcome.as_ref()?;
        let p = self.p;
        let mut col = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.0 * z))
            .child(
                div()
                    .text_size(px(20.0 * z))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(i18n::freed(&human(s.freed))),
            );
        if let Some(free) = s.free_now
            && let Some((drive, _)) = free_now()
        {
            col = col.child(div().text_size(px(13.0 * z)).text_color(p.text_secondary).child(i18n::drive_free(&drive, &human(free))));
        }
        if s.skipped > 0 {
            col = col.child(
                div()
                    .text_size(px(12.5 * z))
                    .text_color(p.text_secondary)
                    .child(t("Some files were in use and left alone.", "Kullanımda olan bazı dosyalara dokunulmadı.", "Einige Dateien waren in Benutzung und wurden nicht angefasst.", "Algunos archivos estaban en uso y no se tocaron.", "일부 파일은 사용 중이라 건드리지 않았어요.")),
            );
        }
        for r in &s.refused {
            col = col.child(
                div()
                    .text_size(px(12.0 * z))
                    .text_color(p.text_secondary)
                    .child(format!("{}: {r}", t("Not cleaned", "Temizlenmedi", "Nicht bereinigt", "No se limpió", "정리되지 않음"))),
            );
        }
        col = col.child(
            div()
                .pt(px(2.0 * z))
                .text_size(px(11.0 * z))
                .text_color(p.text_tertiary)
                .child(format!("{}: {}", t("Clean log", "Temizlik günlüğü", "Bereinigungsprotokoll", "Registro de limpieza", "정리 로그"), s.log.display())),
        );
        let done = h_flex()
            .w_full()
            .items_start()
            .gap(px(10.0 * z))
            .px(px(18.0 * z))
            .py(px(12.0 * z))
            .rounded(px(12.0))
            .bg(card_bg(p))
            .border_1()
            .border_color(p.border)
            .relative()
            .shadow(card_shadow(p, false, z))
            .when(p.glass, |d| d.child(Self::glass_edge(p)))
            .child(div().pt(px(2.0)).child(icon(ICON_CHECK, 22.0 * z, p.accent)))
            .child(col);
        Some(if p.fx {
            done.with_animation("rs-outcome", Animation::new(Duration::from_millis(340)), |el, d| el.opacity(d.clamp(0.0, 1.0)))
                .into_any_element()
        } else {
            done.into_any_element()
        })
    }

    fn page_nav(&self, z: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let on_disk = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.page = Page::Disk;
            cx.notify();
        });
        let on_usage = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.page = Page::Usage;
            cx.notify();
        });
        let on_memory = cx.listener(|this, _: &ClickEvent, _w, cx| this.open_memory(cx));
        let on_large = cx.listener(|this, _: &ClickEvent, _w, cx| this.open_large(cx));
        let on_startup = cx.listener(|this, _: &ClickEvent, _w, cx| this.open_startup(cx));
        let on_settings = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.page = Page::Settings;
            cx.notify();
        });
        let tab = |id: &'static str, glyph: &'static str, label: &'static str, active: bool, click: ClickHandler| -> AnyElement {
            let base = div()
                .id(ElementId::Name(id.into()))
                .h(px(28.0 * z))
                .px(px(12.0 * z))
                .flex()
                .items_center()
                .rounded(px(7.0))
                .gap(px(5.0 * z))
                .border_1()
                .text_size(px(12.5 * z))
                .cursor_pointer()
                .tab_index(0)
                .on_click(click)
                .child(icon(glyph, 13.5 * z, p.text_secondary))
                .child(label);
            if active {
                base.bg(Hsla { a: if p.dark { 0.17 } else { 0.13 }, ..p.accent })
                    .border_color(Hsla { a: if p.dark { 0.32 } else { 0.28 }, ..p.accent })
                    .when(p.glow, |d| {
                        d.shadow(vec![
                            BoxShadow::new(px(0.), px(1.0), hsla(0., 0., 0., if p.dark { 0.30 } else { 0.08 })),
                            BoxShadow::new(px(0.), px(2.0), Hsla { a: if p.dark { 0.22 } else { 0.14 }, ..p.accent }).blur_radius(px(8.0)),
                        ])
                    })
                    .text_color(p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .into_any_element()
            } else {
                base.border_color(Hsla { a: 0.0, ..p.border })
                    .text_color(p.text_secondary)
                    .hover(|s| s.text_color(p.text).bg(p.hover))
                    .into_any_element()
            }
        };
        let seg = h_flex()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(9.0))
            .bg(p.hover)
            .border_1()
            .border_color(p.border)
            .child(tab("rs-page-disk", ICON_DISK, t("Disk", "Disk", "Datenträger", "Disco", "디스크"), self.page == Page::Disk, Box::new(on_disk)))
            .child(tab("rs-page-usage", ICON_USAGE, t("Usage", "Kullanım", "Speicherbelegung", "Uso", "사용량"), self.page == Page::Usage, Box::new(on_usage)))
            .child(tab("rs-page-large", ICON_LARGE, t("Large files", "Büyük dosyalar", "Große Dateien", "Archivos grandes", "큰 파일"), self.page == Page::Large, Box::new(on_large)))
            .child(tab("rs-page-memory", ICON_MEMORY, t("Memory", "Bellek", "Arbeitsspeicher", "Memoria", "메모리"), self.page == Page::Memory, Box::new(on_memory)))
            .child(tab("rs-page-startup", ICON_STARTUP, t("Startup", "Başlangıç", "Autostart", "Inicio", "시작 프로그램"), self.page == Page::Startup, Box::new(on_startup)));
        // Settings sits apart at the right end, behind a gear, rather than as a sixth tab in the row
        let settings_on = self.page == Page::Settings;
        let gear = h_flex()
            .id(ElementId::Name("rs-page-settings".into()))
            .h(px(28.0 * z))
            .px(px(10.0 * z))
            .gap(px(5.0 * z))
            .items_center()
            .rounded(px(8.0))
            .border_1()
            .border_color(if settings_on { p.accent } else { p.border })
            .bg(if settings_on { Hsla { a: 0.16, ..p.text } } else { p.hover })
            .cursor_pointer()
            .tab_index(0)
            .on_click(on_settings)
            .child(icon(ICON_SETTINGS, 14.0 * z, if settings_on { p.accent } else { p.text_secondary }))
            .child(
                div()
                    .text_size(px(12.5 * z))
                    .font_weight(if settings_on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                    .text_color(if settings_on { p.text } else { p.text_secondary })
                    .child(t("Settings", "Ayarlar", "Einstellungen", "Ajustes", "설정")),
            );
        h_flex().w_full().items_center().child(seg).child(div().flex_1()).child(gear).into_any_element()
    }

    fn tabs_row(&self, z: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let on_simple = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.advanced = false;
            cx.notify();
        });
        let on_adv = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.advanced = true;
            cx.notify();
        });
        let on_all = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.check_all(true);
            cx.notify();
        });
        let on_none = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.check_all(false);
            cx.notify();
        });
        let tab = |id: &'static str, label: &'static str, active: bool, click: ClickHandler| -> AnyElement {
            let base = div()
                .id(ElementId::Name(id.into()))
                .h(px(28.0 * z))
                .px(px(12.0 * z))
                .flex()
                .items_center()
                .rounded(px(7.0))
                .border_1()
                .text_size(px(12.5 * z))
                .cursor_pointer()
                .tab_index(0)
                .on_click(click)
                .child(label);
            if active {
                base.bg(Hsla { a: if p.dark { 0.17 } else { 0.13 }, ..p.accent })
                    .border_color(Hsla { a: if p.dark { 0.32 } else { 0.28 }, ..p.accent })
                    .text_color(p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .into_any_element()
            } else {
                base.border_color(Hsla { a: 0.0, ..p.border })
                    .text_color(p.text_secondary)
                    .hover(|s| s.text_color(p.text).bg(p.hover))
                    .into_any_element()
            }
        };
        // the active tab still needs its label; the branch above only shapes it
        let seg = h_flex()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(8.0))
            .bg(p.hover)
            .border_1()
            .border_color(p.border)
            .child(tab("rs-tab-simple", t("Recommended", "Önerilen", "Empfohlen", "Recomendado", "권장"), !self.advanced, Box::new(on_simple)))
            .child(tab("rs-tab-adv", t("All items", "Tüm öğeler", "Alle Einträge", "Todos los elementos", "모든 항목"), self.advanced, Box::new(on_adv)));
        let mut row = h_flex().w_full().items_center().gap(px(8.0 * z)).child(seg).child(div().flex_1());
        if self.advanced {
            let picked: u64 = self.selected_founds().iter().map(|f| f.bytes).sum();
            let total: u64 = self.visible().iter().filter(|f| !self.settings.is_excluded(&f.item.id)).map(|f| f.bytes).sum();
            row = row
                .child(
                    div()
                        .text_size(px(12.0 * z))
                        .text_color(p.text_secondary)
                        .child(i18n::picked(&human(picked), &human(total))),
                )
                .child(button("rs-all", t("Check all", "Tümünü seç", "Alle auswählen", "Marcar todo", "모두 선택"), Btn::Ghost, None, !self.cleaning, z, p, on_all))
                .child(button("rs-none", t("Check none", "Seçimi kaldır", "Keine auswählen", "Desmarcar todo", "선택 해제"), Btn::Ghost, None, !self.cleaning, z, p, on_none));
        }
        row.into_any_element()
    }

    fn list(&self, z: f32, view: Entity<Self>) -> AnyElement {
        let p = self.p;
        if self.scan.is_none() && !self.scanning {
            return div().flex_1().into_any_element();
        }
        // first look at a machine: shaped placeholder rows in the card the list will take
        if self.scan.is_none() {
            let rows = skeleton_rows(p, z, 6);
            return Self::list_card(p, z, rows, &self.list_scroll);
        }
        let visible = self.visible();
        if visible.is_empty() {
            return div().flex_1().into_any_element();
        }
        let busy = self.scanning || self.cleaning;
        // fold the tiny items away only when there is something substantial to list beside them
        let fold = !self.advanced
            && visible.iter().any(|f| f.bytes >= SMALL && (self.checked.contains(&f.item.id) || f.running.is_some()));
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut small_count = 0usize;
        let mut small_bytes = 0u64;
        let mut shown_any = false;

        for group in Group::ALL {
            let members: Vec<&scan::Found> = visible.iter().copied().filter(|f| f.item.group == group).collect();
            if members.is_empty() {
                continue;
            }
            let mut out: Vec<Row> = Vec::new();
            if self.advanced {
                for f in &members {
                    out.push(Row {
                        title: i18n::item_title(&f.item.title),
                        bytes: f.bytes,
                        running: f.running.is_some(),
                        ids: vec![f.item.id.clone()],
                    });
                }
            } else {
                for f in &members {
                    let picked = self.checked.contains(&f.item.id);
                    if !picked && f.running.is_none() {
                        continue;
                    }
                    if fold && f.bytes < SMALL {
                        small_count += 1;
                        small_bytes += f.bytes;
                        continue;
                    }
                    let title = i18n::item_title(&f.item.title);
                    if let Some(r) = out.iter_mut().find(|r| r.title.eq_ignore_ascii_case(&title)) {
                        r.bytes += f.bytes;
                        r.running |= f.running.is_some();
                        r.ids.push(f.item.id.clone());
                    } else {
                        out.push(Row {
                            title,
                            bytes: f.bytes,
                            running: f.running.is_some(),
                            ids: vec![f.item.id.clone()],
                        });
                    }
                }
            }
            if out.is_empty() {
                continue;
            }
            shown_any = true;
            let group_bytes: u64 = out.iter().filter(|r| !r.ids.iter().all(|id| self.settings.is_excluded(id))).map(|r| r.bytes).sum();
            rows.push(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.0))
                    .pl(px(36.0 * z))
                    .pr(px(10.0 * z))
                    .pt(px(12.0))
                    .pb(px(2.0))
                    .child(
                        div()
                            .text_size(px(11.5 * z))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_secondary)
                            .child(i18n::group_title(group.title())),
                    )
                    .child(div().flex_1())
                    .child(div().text_size(px(11.5 * z)).text_color(p.text_secondary).child(human(group_bytes)))
                    .into_any_element(),
            );
            for r in out {
                let excl = !r.ids.is_empty() && r.ids.iter().all(|id| self.settings.is_excluded(id));
                let mut row = h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.0 * z))
                    .px(px(10.0 * z))
                    .py(px(7.0 * z))
                    .min_h(px(40.0 * z))
                    .rounded(px(8.0))
                    .bg(p.tile_bg)
                    .hover(move |s| {
                        let s = s.bg(p.hover);
                        if p.glow { s.shadow_xs() } else { s }
                    });
                // the app's own face beside the row, like the Startup and Memory lists
                let first_id = r.ids.first();
                let row_icon = first_id.and_then(|id| self.disk_icons.get(id)).cloned();
                let row_group = first_id
                    .and_then(|id| self.scan.as_ref()?.found.iter().find(|f| &f.item.id == id))
                    .map(|f| f.item.group);
                row = row.child(app_tile(&r.title, row_icon, row_group.map(group_glyph), 26.0 * z, p));
                if self.advanced {
                    let id = r.ids.first().cloned().unwrap_or_default();
                    let id2 = id.clone();
                    let view2 = view.clone();
                    let is_checked = self.checked.contains(&id) && !r.running && !excl;
                    row = row.child(
                        Checkbox::new(ElementId::Name(format!("chk-{id}").into()))
                            .checked(is_checked)
                            .disabled(busy || r.running || excl)
                            .on_click(move |&val, _window, cx| {
                                view2.update(cx, |this, cx| {
                                    this.set_checked(&id2, val);
                                    cx.notify();
                                });
                            }),
                    );
                }
                // in the simple view the badge beside the name is the one state mark -- a tick when
                // ready, an amber pause when open, a lock when never cleaned -- so a row reads as
                // tile, name, state, size, lock with nothing twice
                let title_color = if excl { p.text_tertiary } else if r.running { p.text_secondary } else { p.text };
                // status by symbol, not sentence: amber pause badge when open, accent tick when ready
                let badge = |ic: &'static str, c: Hsla| -> AnyElement {
                    h_flex()
                        .size(px(28.0 * z))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(8.0))
                        .bg(Hsla { a: 0.13, ..c })
                        .border_1()
                        .border_color(Hsla { a: 0.30, ..c })
                        .child(icon(ic, 15.0 * z, c))
                        .into_any_element()
                };
                let name = h_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .items_center()
                    .gap(px(9.0 * z))
                    .child(div().text_size(px(13.0 * z)).text_color(title_color).whitespace_nowrap().overflow_hidden().child(r.title.clone()))
                    .child(if excl {
                        badge(ICON_LOCK, Hsla { l: (p.accent.l + 0.05).min(1.0), ..p.accent })
                    } else if r.running {
                        badge(ICON_PAUSE, Hsla { h: 0.10, s: 0.78, l: 0.66, a: 1.0 })
                    } else {
                        badge(ICON_CHECK, p.accent)
                    });
                row = row
                    .child(name)
                    .child(
                        div()
                            .w(px(80.0 * z))
                            .flex()
                            .justify_end()
                            .text_size(px(12.5 * z))
                            .font_features(tnum())
                            .text_color(if excl { p.text_tertiary } else { p.text_secondary })
                            .whitespace_nowrap()
                            .child(human(r.bytes)),
                    );
                // lock toggle at the end of every row: locked and glowing means never cleaned, and
                // the choice is kept for next time. No sentence needed.
                let toggle_ids = r.ids.clone();
                let view3 = view.clone();
                let excl_now = excl;
                let lock_px = px(28.0 * z);
                let lock_icon = icon(ICON_LOCK, 14.0 * z, if excl_now { p.accent } else { p.text_tertiary });
                let lock_icon: AnyElement = if p.fx {
                    lock_icon
                        .with_animation(
                            ElementId::Name(format!("rs-never-{}-{excl_now}", r.ids.join("|")).into()),
                            Animation::new(Duration::from_millis(190)),
                            |el, d| el.opacity(0.45 + 0.55 * d.clamp(0.0, 1.0)),
                        )
                        .into_any_element()
                } else {
                    lock_icon.into_any_element()
                };
                row = row.child(
                    h_flex()
                        .id(ElementId::Name(format!("never-{}", r.ids.join("|")).into()))
                        .size(lock_px)
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(if excl_now { Hsla { a: 0.45, ..p.accent } } else { Hsla { a: 0.0, ..p.border } })
                        .bg(if excl_now { Hsla { a: 0.14, ..p.accent } } else { Hsla { a: 0.0, ..p.hover } })
                        .when(excl_now && p.glow, |d| {
                            d.shadow(vec![BoxShadow::new(px(0.), px(1.0 * z), Hsla { a: 0.35, ..p.accent }).blur_radius(px(8.0 * z))])
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(Hsla { a: 0.10, ..p.hover }).border_color(Hsla { a: 0.35, ..p.border_strong }))
                        .child(lock_icon)
                        .on_click(move |_, _, cx| {
                            view3.update(cx, |this, cx| this.toggle_excluded(&toggle_ids, cx));
                        }),
                );
                rows.push(row.into_any_element());
            }
        }

        if !shown_any && small_count == 0 {
            return div().flex_1().into_any_element();
        }
        if fold && small_count > 0 {
            let line = i18n::small_items(small_count, &human(small_bytes));
            rows.push(
                div()
                    .px(px(12.0))
                    .py(px(10.0 * z))
                    .text_size(px(12.0 * z))
                    .text_color(p.text_tertiary)
                    .child(line)
                    .into_any_element(),
            );
        }

        Self::list_card(p, z, rows, &self.list_scroll)
    }

    /// The card the rows sit in, shared by the real list and the placeholder rows.
    fn list_card(p: Palette, z: f32, rows: Vec<AnyElement>, scroll: &ScrollHandle) -> AnyElement {
        v_flex()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .rounded(px(12.0))
            .bg(card_bg(p))
            .border_1()
            .border_color(p.border)
            .shadow(card_shadow(p, false, z))
            .when(p.glass, |d| d.child(Self::glass_edge(p)))
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .id("rs-list")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .child(v_flex().w_full().gap(px(6.0)).px(px(10.0)).pr(px(12.0)).pt(px(10.0)).pb(px(20.0)).children(rows)),
            )
            .child(Scrollbar::vertical(scroll).id("rs-list-scrollbar").mode(ScrollbarMode::Always))
            .child(Self::list_fade(p))
            .into_any_element()
    }
}


impl Sweep {
    /// Drops the clean history and the saved Usage trees; the next scan starts a fresh receipt.
    pub(in crate::app) fn clear_history(&mut self) {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join(rs_core::ID);
        for name in ["clean.log", "clean.1.log", "clean.receipt"] {
            let _ = std::fs::remove_file(base.join(name));
        }
        if let Ok(dir) = std::fs::read_dir(&base) {
            for e in dir.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("usage-") && n.ends_with(".bin") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        self.receipt = None;
        self.outcome = None;
    }
}


impl Sweep {
    /// Rewrites the weekly task at the chosen day and hour when it is on.
    pub(in crate::app) fn reschedule(&mut self, cx: &mut Context<Self>) {
        let _ = self.settings.save(&self.settings_path);
        if self.scheduled {
            self.write_schedule(true, cx);
        } else {
            cx.notify();
        }
    }

    /// Asks GitHub for the latest release tag, only when the switch is on, and never blocks the UI.
    pub(in crate::app) fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.update_found = None;
        if !self.settings.update_check {
            return;
        }
        cx.spawn(async move |this, cx| {
            let out = cx
                .background_executor()
                .spawn(async move {
                    std::process::Command::new("curl.exe")
                        .args(["-s", "--max-time", "8", "https://api.github.com/repos/pham-noah/rustysweep/releases/latest"])
                        .output()
                        .ok()
                        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
                        .and_then(|v| v.get("tag_name").and_then(|t| t.as_str()).map(str::to_string))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(tag) = out
                    && tag.trim_start_matches('v') != rs_core::VERSION
                {
                    this.update_found = Some(tag);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Sweep {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(px(self.look.text_px));
        if self.look.glass && !self.glass_started {
            self.glass_started = true;
            self.start_glass(window, cx);
        }
        let p = self.p;
        let z = self.look.text_px / 16.0;
        let view = cx.entity();

        let page_nav = self.page_nav(z, cx);
        let content: AnyElement = match self.page {
            Page::Disk => {
                let hero = self.hero(z, cx);
                let banner: Option<AnyElement> = self.confirming.then(|| self.confirm_card(z, cx));
                let outcome = self.outcome_card(z);
                // a cache set to "never clean this" keeps the tabs on screen: All items is the way back to it
                let visible = self.visible();
                let any_excluded = visible.iter().any(|f| self.settings.is_excluded(&f.item.id));
                let has_rows = self.scan.is_some() && !visible.is_empty() && (self.advanced || !self.selected_founds().is_empty() || any_excluded);
                let tabs: Option<AnyElement> = (has_rows && !self.scanning).then(|| self.tabs_row(z, cx));
                let list = self.list(z, view.clone());
                v_flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .gap(px(10.0))
                    .child(hero)
                    .children(outcome)
                    .children(banner)
                    .children(tabs)
                    .child(list)
                    .into_any_element()
            }
            Page::Usage => fade_page(p, "rs-fade-usage", self.usage_page(z, cx, window)),
            Page::Large => fade_page(p, "rs-fade-large", self.large_page(z, cx)),
            Page::Memory => fade_page(p, "rs-fade-memory", self.memory_page(z)),
            Page::Startup => fade_page(p, "rs-fade-startup", self.startup_page(z, view.clone())),
            Page::Settings => fade_page(p, "rs-fade-settings", self.settings_page(z, cx)),
        };
        let titlebar_bg = self.titlebar_bg();
        let bar_fg = p.text_secondary;

        // the rim light runs for whatever is busy: a scan, a clean, a Usage walk, a large-file walk
        let usage_busy = self.usage.as_ref().is_some_and(|u| u.scanning);
        let busy = self.scanning || self.cleaning || usage_busy || self.large_busy;
        let frame: Option<AnyElement> = (busy && p.glow).then(|| Self::scan_frame(p));
        div()
            .relative()
            .size_full()
            .child(
                v_flex()
            .size_full()
            .bg(p.window_bg)
            .text_color(p.text)
            .track_focus(&self.focus)
            .child(
                TitleBar::new().bg(titlebar_bg).child(
                    h_flex()
                        .w_full()
                        .h(px(38.0))
                        .items_center()
                        .gap(px(8.0))
                        .px(px(14.0))
                        .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(13.0)).child("RustySweep"))
                        .child(div().text_color(bar_fg).text_size(px(11.0)).child(rs_core::VERSION))
                        .child(div().flex_1()),
                ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h(px(0.))
                    .bg(p.content_bg)
                    .px(px(20.0))
                    .pt(px(2.0))
                    .pb(px(14.0))
                    .gap(px(10.0))
                    .child(page_nav)
                    .child(content),
            ),
            )
            .children(self.whats_new.as_ref().map(|notes| {
                let text = notes.replace("### ", "").replace("- ", "• ");
                let close = cx.listener(|this, _: &ClickEvent, _w, cx| {
                    this.whats_new = None;
                    cx.notify();
                });
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hsla(0.0, 0.0, 0.02, 0.62))
                    .child(
                        v_flex()
                            .w(px(520.0))
                            .max_h(px(480.0))
                            .gap(px(10.0))
                            .p(px(18.0))
                            .rounded(px(14.0))
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(p.border)
                            .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child(format!("{} {}", t("What's new in", "Yenilikler", "Neu in", "Novedades de", "새 소식"), rs_core::VERSION)))
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .w_full()
                                    .child(
                                        div()
                                            .id("rs-whats-new")
                                            .flex_1()
                                            .min_h(px(0.0))
                                            .w_full()
                                            .overflow_y_scroll()
                                            .track_scroll(&self.whats_new_scroll)
                                            .text_size(px(12.0))
                                            .text_color(p.text_secondary)
                                            .pr(px(12.0))
                                            .child(text),
                                    )
                                    .child(Scrollbar::vertical(&self.whats_new_scroll).id("rs-whats-new-scrollbar").mode(ScrollbarMode::Always)),
                            )
                            .child(button("rs-whats-new-close", t("Close", "Kapat", "Schließen", "Cerrar", "닫기"), Btn::Primary, None, true, 1.0, p, close)),
                    )
                    .into_any_element()
            }))
            .children(frame)
    }
}
