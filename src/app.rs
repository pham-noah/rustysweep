//! The window. It answers one question — how much can go — and then does it behind one button,
//! with the list kept as the detail view behind "Choose what to clean". Copy stays plain: no
//! folder names nobody knows, no lock files, no jargon.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, Theme, ThemeMode, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use rs_core::log::Receipt;
use rs_core::scan::{self, RealProbe};
use rs_core::settings::{self, Settings};
use rs_core::{Group, Roots, clean, large, mem, rules, schedule, startup};

use crate::glass::{self, Glass, Poll};
use crate::i18n::{self, t};
use crate::look::{self, Look, Watch};
use crate::palette::Palette;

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

/// Which page the window shows: the disk cleaner, the big files in the user's folder, what
/// memory is doing, or what starts at sign-in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Disk,
    Large,
    Memory,
    Startup,
}

pub struct Sweep {
    focus: FocusHandle,
    look: Look,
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
    /// Whether the weekly clean is registered in Task Scheduler.
    scheduled: bool,
    schedule_error: Option<String>,
    /// The Large files page: what the read-only walk of the user's folder found.
    large: Option<large::Report>,
    large_busy: bool,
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
            let resolved = match look_path.as_deref().and_then(look::load) {
                Some(f) => look::resolve(&f, build),
                None => {
                    let system_dark = matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
                    look::fallback(theme_arg.as_deref(), system_dark, build)
                }
            };
            i18n::set_language(resolved.language.as_deref().or(lang_arg.as_deref()));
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
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Sweep::new(initial.clone(), look_watch, theme_for_view.clone(), lang_for_view.clone(), window, cx))
            })
            .detach_and_log_err(cx);
        });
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
                .bg(p.accent)
                .border_color(p.accent)
                .text_color(p.accent_text)
                .font_weight(FontWeight::SEMIBOLD)
                .hover(|s| s.opacity(0.9))
                .active(|s| s.opacity(0.82)),
        ),
        Btn::Quiet => (
            p.text,
            div()
                .id(ElementId::Name(id.into()))
                .bg(p.hover)
                .border_color(p.border_strong)
                .text_color(p.text)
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
        .rounded(px(8.0))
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

// ------------------------------------------------------------------------ the view ----

impl Sweep {
    fn new(look: Look, look_watch: Watch, theme_arg: Option<String>, lang_arg: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let p = look.palette;
        let settings_path = settings_path();
        let settings = Settings::load(&settings_path);
        let mut this = Sweep {
            focus: cx.focus_handle(),
            look,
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
            scheduled: schedule::installed(),
            schedule_error: None,
            large: None,
            large_busy: false,
        };
        this.begin_scan(cx);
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
        // an add-on update unpacks each version in its own folder, so a weekly clean left on
        // before the update still names the old copy: point it at this one, off the window thread
        if this.scheduled {
            let exe = std::env::current_exe().ok();
            cx.spawn(async move |this, cx| {
                let Some(exe) = exe else { return };
                let (result, now) = cx
                    .background_executor()
                    .spawn(async move {
                        let result = schedule::refresh(&exe);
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
        cx.notify();
        let log = log_path();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    // the reported time is the whole wait: reading the rules, finding the caches, sizing them
                    let started = Instant::now();
                    let roots = Roots::from_env();
                    let table = rules::embedded(&roots)?;
                    let report = rs_core::sweep::sweep(&roots, &table, SCAN_BUDGET, Arc::new(RealProbe), &rs_core::cache::path_for(&roots));
                    let receipt = rs_core::log::load_receipt(&log);
                    Ok::<(scan::Report, f32, Option<Receipt>), String>((report, started.elapsed().as_secs_f32(), receipt))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.scanning = false;
                this.scan_done = Some(Instant::now());
                match result {
                    Ok((report, secs, receipt)) => {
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
            loop {
                let (m, procs) = cx.background_executor().spawn(async { (mem::memory(), mem::processes()) }).await;
                let Ok(keep) = this.update(cx, |this, cx| {
                    if this.page != Page::Memory {
                        this.mem_polling = false;
                        return false;
                    }
                    let mut procs = procs;
                    procs.sort_by_key(|p| std::cmp::Reverse(p.private));
                    this.mem = Some(m);
                    match this.mem_watch.as_mut() {
                        Some(w) => this.growth = w.observe(&procs),
                        None => {
                            this.growth.clear();
                            this.mem_watch = Some(mem::Watch::new(&procs));
                        }
                    }
                    this.procs = procs;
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
        cx.notify();
        cx.spawn(async move |this, cx| {
            let report = cx
                .background_executor()
                .spawn(async move {
                    let roots = Roots::from_env();
                    large::large_files(&roots, large::MIN_BYTES, large::BUDGET, large::MAX_ROWS)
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

    /// Switches the weekly clean in Task Scheduler on or off, then reads back what is registered.
    fn toggle_schedule(&mut self, cx: &mut Context<Self>) {
        self.schedule_error = None;
        if self.scheduled {
            if let Err(e) = schedule::disable() {
                self.schedule_error = Some(e);
            }
        } else {
            match std::env::current_exe() {
                Ok(exe) => {
                    if let Err(e) = schedule::enable(&exe) {
                        self.schedule_error = Some(e);
                    }
                }
                Err(_) => {
                    self.schedule_error = Some(
                        t(
                            "Could not find where RustySweep is installed.",
                            "RustySweep'in nereye kurulu olduğu bulunamadı.",
                            "RustySweep wurde nicht gefunden.",
                            "No se encontró dónde está instalado RustySweep.",
                            "RustySweep이 어디에 설치됐는지 찾지 못했어요.",
                        )
                        .to_string(),
                    )
                }
            }
        }
        self.scheduled = schedule::installed();
        cx.notify();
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
        self.startup = Some(startup::list());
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
        i18n::set_language(new_look.language.as_deref().or(self.lang_arg.as_deref()));
        Theme::change(if new_look.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
        let shown = self.glass_shown;
        let palette = if shown { new_look.palette.over_glass(new_look.surface) } else { new_look.palette };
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
        if glass_shown { self.look.palette.over_glass(self.look.surface) } else { self.look.palette }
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
        let soft = Hsla { a: 0.16, ..a };
        let none = Hsla { a: 0.0, ..a };
        const SEG: f32 = 0.26;
        div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .with_animation("rs-scan-frame", Animation::new(Duration::from_millis(1500)).repeat(), move |el, delta| {
                let pos = delta * 4.0;
                // how bright edge `i` is, and where along it the piece sits (0..1, a little off either end)
                let shade = |i: f32| -> (f32, f32) {
                    let local = pos - i;
                    let alpha = if local < -0.15 || local > 1.15 {
                        0.0
                    } else if local < 0.0 {
                        1.0 + local / 0.15
                    } else if local > 1.0 {
                        1.0 - (local - 1.0) / 0.15
                    } else {
                        1.0
                    };
                    (local.clamp(-SEG, 1.0), alpha.clamp(0.0, 1.0) * 0.92)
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
                    .h(px(2.0))
                    .bg(soft)
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .top(px(0.))
                            .h_full()
                            .w(relative(SEG))
                            .left(relative(t))
                            .bg(linear_gradient(90., linear_color_stop(none, 0.), linear_color_stop(Hsla { a: ta, ..a }, 1.))),
                    );
                let right = div()
                    .absolute()
                    .top(px(0.))
                    .right(px(0.))
                    .bottom(px(0.))
                    .w(px(2.0))
                    .bg(soft)
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .right(px(0.))
                            .w_full()
                            .h(relative(SEG))
                            .top(relative(r))
                            .bg(linear_gradient(180., linear_color_stop(none, 0.), linear_color_stop(Hsla { a: ra, ..a }, 1.))),
                    );
                let bottom = div()
                    .absolute()
                    .bottom(px(0.))
                    .left(px(0.))
                    .right(px(0.))
                    .h(px(2.0))
                    .bg(soft)
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .bottom(px(0.))
                            .h_full()
                            .w(relative(SEG))
                            .right(relative(b))
                            .bg(linear_gradient(270., linear_color_stop(none, 0.), linear_color_stop(Hsla { a: ba, ..a }, 1.))),
                    );
                let left = div()
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .bottom(px(0.))
                    .w(px(2.0))
                    .bg(soft)
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .left(px(0.))
                            .w_full()
                            .h(relative(SEG))
                            .bottom(relative(l))
                            .bg(linear_gradient(0., linear_color_stop(none, 0.), linear_color_stop(Hsla { a: la, ..a }, 1.))),
                    );
                el.child(top).child(right).child(bottom).child(left)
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
        let label = if self.scheduled {
            t("Stop the weekly clean", "Haftalık temizliği durdur", "Wöchentliche Bereinigung beenden", "Detener la limpieza semanal", "매주 정리 끄기")
        } else {
            t("Clean every Sunday", "Her pazar temizle", "Jeden Sonntag bereinigen", "Limpiar todos los domingos", "매주 일요일 정리")
        };
        let note = if self.scheduled {
            t(
                "Windows runs RustySweep every Sunday at noon.",
                "Windows her pazar öğlen RustySweep'i çalıştırır.",
                "Windows startet RustySweep jeden Sonntag um 12 Uhr.",
                "Windows ejecuta RustySweep todos los domingos al mediodía.",
                "Windows가 매주 일요일 정오에 RustySweep을 실행해요.",
            )
        } else {
            t(
                "Let Windows clean the recommended caches every Sunday at noon.",
                "Windows her pazar öğlen önerilen önbellekleri temizlesin.",
                "Windows soll jeden Sonntag um 12 Uhr die empfohlenen Caches bereinigen.",
                "Deja que Windows limpie las cachés recomendadas cada domingo al mediodía.",
                "매주 일요일 정오에 Windows가 추천 캐시를 정리하게 해요.",
            )
        };
        let on_schedule = cx.listener(|this, _: &ClickEvent, _w, cx| this.toggle_schedule(cx));
        let mut row = h_flex()
            .items_center()
            .gap(px(6.0 * z))
            .child(button("rs-schedule", label, Btn::Ghost, None, true, z, p, on_schedule))
            .child(div().text_size(px(11.5 * z)).text_color(p.text_tertiary).child(note));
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
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .px(px(18.0 * z))
            .py(px(14.0 * z))
            .gap(px(10.0 * z))
            .when(p.glass, |d| d.relative().shadow_lg().child(Self::glass_edge(p)));

        let on_scan = cx.listener(|this, _: &ClickEvent, _w, cx| this.begin_scan(cx));
        let on_free = cx.listener(|this, _: &ClickEvent, _w, cx| {
            if this.can_clean() {
                this.confirming = true;
                cx.notify();
            }
        });

        if self.scanning {
            return card
                .child(
                    div()
                        .text_size(px(22.0 * z))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(t("Scanning…", "Taranıyor…", "Wird gescannt…", "Analizando…", "스캔 중…")),
                )
                .child(
                    div()
                        .text_size(px(12.5 * z))
                        .text_color(p.text_secondary)
                        .child(t("Looking for caches that come back by themselves.", "Kendiliğinden geri gelen önbellekler aranıyor.", "Gesucht werden Caches, die von selbst wiederkommen.", "Buscando cachés que vuelven por sí solas.", "자동으로 다시 생성되는 캐시를 찾고 있어요.")),
                )
                .into_any_element();
        }

        if let Some(err) = &self.error {
            return card
                .child(
                    div()
                        .text_size(px(20.0 * z))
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
                        .child(icon(ICON_SPARKLES, 22.0 * z, p.accent))
                        .child(
                            div()
                                .text_size(px(20.0 * z))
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
                                            .text_size(px(34.0 * z))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child(human(headline_bytes)),
                                    )
                                    .child(
                                        div()
                                            .pb(px(4.0 * z))
                                            .text_size(px(14.0 * z))
                                            .text_color(p.text_secondary)
                                            .child(headline_tail),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0 * z))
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
                track = track.child(div().h_full().w(relative(fraction)).bg(p.accent));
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
                    .gap(px(6.0 * z))
                    .child(icon(ICON_PAUSE, 14.0 * z, p.text_secondary))
                    .child(div().text_size(px(12.0 * z)).text_color(p.text_secondary).child(hint)),
            );
        }

        // the promise, in one quiet line
        body = body.child(
            h_flex()
                .items_center()
                .gap(px(6.0 * z))
                .child(icon(ICON_SHIELD, 14.0 * z, p.text_tertiary))
                .child(
                    div()
                        .text_size(px(12.0 * z))
                        .text_color(p.text_secondary)
                        .child(t(
                            "Only cache files. Bookmarks, passwords, history and your files stay.",
                            "Yalnızca önbellek dosyaları. Yer imleri, parolalar, geçmiş ve dosyaların kalır.",
                            "Nur Cache-Dateien. Lesezeichen, Passwörter, Verlauf und deine Dateien bleiben.",
                            "Solo archivos de caché. Marcadores, contraseñas, historial y tus archivos se quedan.",
                            "캐시 파일만 정리해요. 북마크, 비밀번호, 방문 기록과 내 파일은 그대로 남아요.",
                        )),
                ),
        );

        // in the simple view, say what is being left out; the tab just below is the way to see it
        let left_out = visible.iter().any(|f| !self.checked.contains(&f.item.id) && f.running.is_none());
        if !self.advanced && left_out {
            body = body.child(
                div()
                    .pl(px(20.0 * z))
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
        // what earlier cleans freed, added up from the clean log
        if let Some(r) = &self.receipt {
            body = body.child(
                div()
                    .pl(px(20.0 * z))
                    .text_size(px(11.5 * z))
                    .text_color(p.text_tertiary)
                    .child(receipt_line(r)),
            );
        }
        body = body.child(self.schedule_row(z, cx));
        body.into_any_element()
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
            .bg(p.card_bg)
            .border_1()
            .border_color(Hsla { a: 0.55, ..p.accent })
            .when(p.glass, |d| d.relative().shadow_lg().child(Self::glass_edge(p)))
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
        Some(
            h_flex()
                .w_full()
                .items_start()
                .gap(px(10.0 * z))
                .px(px(18.0 * z))
                .py(px(12.0 * z))
                .rounded(px(12.0))
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border)
                .when(p.glass, |d| d.relative().shadow_lg().child(Self::glass_edge(p)))
                .child(div().pt(px(2.0)).child(icon(ICON_CHECK, 22.0 * z, p.accent)))
                .child(col)
                .into_any_element(),
        )
    }

    fn page_nav(&self, z: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let on_disk = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.page = Page::Disk;
            cx.notify();
        });
        let on_memory = cx.listener(|this, _: &ClickEvent, _w, cx| this.open_memory(cx));
        let on_large = cx.listener(|this, _: &ClickEvent, _w, cx| this.open_large(cx));
        let on_startup = cx.listener(|this, _: &ClickEvent, _w, cx| this.open_startup(cx));
        let tab = |id: &'static str, label: &'static str, active: bool, click: ClickHandler| -> AnyElement {
            let base = div()
                .id(ElementId::Name(id.into()))
                .h(px(28.0 * z))
                .px(px(12.0 * z))
                .flex()
                .items_center()
                .rounded(px(6.0))
                .text_size(px(12.5 * z))
                .cursor_pointer()
                .tab_index(0)
                .on_click(click)
                .child(label);
            if active {
                base.bg(Hsla { a: if p.dark { 0.16 } else { 0.14 }, ..p.text }).text_color(p.text).font_weight(FontWeight::SEMIBOLD).into_any_element()
            } else {
                base.text_color(p.text_secondary).hover(|s| s.text_color(p.text).bg(p.hover)).into_any_element()
            }
        };
        let seg = h_flex()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(8.0))
            .bg(p.hover)
            .border_1()
            .border_color(p.border)
            .child(tab("rs-page-disk", t("Disk", "Disk", "Datenträger", "Disco", "디스크"), self.page == Page::Disk, Box::new(on_disk)))
            .child(tab("rs-page-large", t("Large files", "Büyük dosyalar", "Große Dateien", "Archivos grandes", "큰 파일"), self.page == Page::Large, Box::new(on_large)))
            .child(tab("rs-page-memory", t("Memory", "Bellek", "Arbeitsspeicher", "Memoria", "메모리"), self.page == Page::Memory, Box::new(on_memory)))
            .child(tab("rs-page-startup", t("Startup", "Başlangıç", "Autostart", "Inicio", "시작 프로그램"), self.page == Page::Startup, Box::new(on_startup)));
        h_flex().w_full().items_center().child(seg).child(div().flex_1()).into_any_element()
    }

    /// The Memory page: one bar for where the RAM stands right now, then the programs that have
    /// asked for the most. Read-only, sampled every two seconds while the page is open.
    fn memory_page(&self, z: f32) -> AnyElement {
        let p = self.p;
        let Some(m) = self.mem else {
            return v_flex()
                .flex_1()
                .w_full()
                .rounded(px(12.0))
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border)
                .px(px(18.0 * z))
                .py(px(14.0 * z))
                .child(
                    div()
                        .text_size(px(13.0 * z))
                        .text_color(p.text_secondary)
                        .child(t("Reading memory…", "Bellek okunuyor…", "Arbeitsspeicher wird gelesen…", "Leyendo la memoria…", "메모리 정보 읽는 중…")),
                )
                .into_any_element();
        };
        let cached_color = Hsla { a: 0.38, ..p.text };
        let total = m.total.max(1) as f32;
        let seg = |bytes: u64, color: Hsla| div().h_full().w(relative((bytes as f32 / total).clamp(0.0, 1.0))).bg(color);
        let mut bar = h_flex().w_full().h(px(10.0 * z)).rounded(px(5.0)).overflow_hidden().bg(Hsla { a: 0.10, ..p.text });
        if m.in_use > 0 {
            bar = bar.child(seg(m.in_use, p.accent));
        }
        if m.cached > 0 {
            bar = bar.child(seg(m.cached, cached_color));
        }
        let dot = |c: Hsla| div().w(px(8.0 * z)).h(px(8.0 * z)).rounded(px(4.0)).bg(c);
        let legend_item = |c: Hsla, label: &'static str, value: String| {
            h_flex()
                .items_center()
                .gap(px(6.0 * z))
                .child(dot(c))
                .child(div().text_size(px(12.0 * z)).text_color(p.text_secondary).child(label))
                .child(div().text_size(px(12.5 * z)).text_color(p.text).child(value))
        };
        let top = v_flex()
            .w_full()
            .rounded(px(12.0))
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .px(px(18.0 * z))
            .py(px(14.0 * z))
            .gap(px(10.0 * z))
            .when(p.glass, |d| d.relative().shadow_lg().child(Self::glass_edge(p)))
            .child(
                h_flex()
                    .w_full()
                    .items_end()
                    .gap(px(8.0 * z))
                    .child(div().text_size(px(34.0 * z)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(human(m.in_use)))
                    .child(
                        div()
                            .pb(px(5.0 * z))
                            .text_size(px(14.0 * z))
                            .text_color(p.text_secondary)
                            .child(i18n::in_use_of(&human(m.total))),
                    ),
            )
            .child(bar)
            .child(
                h_flex()
                    .w_full()
                    .gap(px(16.0 * z))
                    .child(legend_item(p.accent, t("In use", "Kullanımda", "In Benutzung", "En uso", "사용 중"), human(m.in_use)))
                    .child(legend_item(cached_color, t("Cached", "Önbellekte", "Zwischengespeichert", "En caché", "캐시됨"), human(m.cached)))
                    .child(legend_item(Hsla { a: 0.22, ..p.text }, t("Free", "Boş", "Frei", "Libre", "여유"), human(m.free))),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap(px(16.0 * z))
                    .child(
                        div()
                            .text_size(px(11.5 * z))
                            .text_color(p.text_tertiary)
                            .child(i18n::committed(&human(m.commit), &human(m.commit_limit))),
                    )
                    .child(
                        div()
                            .text_size(px(11.5 * z))
                            .text_color(p.text_tertiary)
                            .child(i18n::pools(&human(m.paged_pool), &human(m.nonpaged_pool))),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5 * z))
                    .text_color(p.text_tertiary)
                    .child(t(
                        "Cached memory holds files that were already read. Windows frees it when something needs the room.",
                        "Önbellekteki bellek daha önce okunmuş dosyaları tutar. Bir şey yer isteyince Windows bunu serbest bırakır.",
                        "Zwischengespeicherter Speicher hält bereits gelesene Dateien. Windows gibt ihn frei, wenn etwas Platz braucht.",
                        "La memoria en caché guarda archivos ya leídos. Windows la libera cuando algo necesita el espacio.",
                        "캐시된 메모리에는 이미 읽은 파일이 보관돼요. 공간이 필요하면 Windows가 자동으로 비워요.",
                    )),
            );

        let mut rows: Vec<AnyElement> = Vec::new();
        for pr in self.procs.iter().take(14) {
            let grown = self.growth.iter().find(|g| g.pid == pr.pid && g.name == pr.name).map(|g| g.to - g.from);
            let mut row = h_flex()
                .w_full()
                .items_center()
                .gap(px(10.0 * z))
                .px(px(10.0 * z))
                .py(px(6.0 * z))
                .min_h(px(38.0 * z))
                .rounded(px(8.0))
                .bg(p.tile_bg)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(1.0))
                        .child(div().text_size(px(13.0 * z)).text_color(p.text).whitespace_nowrap().child(pr.name.clone()))
                        .child(div().text_size(px(11.0 * z)).text_color(p.text_tertiary).child(format!("pid {}", pr.pid))),
                );
            if let Some(delta) = grown {
                row = row.child(
                    div()
                        .h(px(22.0 * z))
                        .px(px(7.0 * z))
                        .flex()
                        .items_center()
                        .rounded(px(6.0))
                        .bg(Hsla { a: 0.14, ..p.accent })
                        .text_color(p.accent)
                        .text_size(px(11.5 * z))
                        .whitespace_nowrap()
                        .child(i18n::growth_chip(&human(delta))),
                );
            }
            row = row.child(
                div()
                    .w(px(84.0 * z))
                    .flex()
                    .justify_end()
                    .text_size(px(12.5 * z))
                    .text_color(p.text_secondary)
                    .child(human(pr.private)),
            );
            rows.push(row.into_any_element());
        }
        let list_card = v_flex()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .rounded(px(12.0))
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .when(p.glass, |d| d.shadow_lg().child(Self::glass_edge(p)))
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .px(px(14.0 * z))
                    .pt(px(12.0 * z))
                    .pb(px(2.0 * z))
                    .text_size(px(11.5 * z))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .child(t(
                        "Biggest programs right now",
                        "Şu an en çok bellek kullananlar",
                        "Größte Programme gerade jetzt",
                        "Programas más grandes ahora mismo",
                        "지금 메모리를 가장 많이 쓰는 프로그램",
                    )),
            )
            .child(
                div().id("rs-procs").flex_1().min_h(px(0.0)).overflow_y_scroll().child(
                    v_flex().w_full().gap(px(6.0)).px(px(10.0)).pt(px(8.0)).pb(px(20.0)).children(rows),
                ),
            )
            .child(Self::list_fade(p));

        v_flex().flex_1().min_h(px(0.0)).gap(px(10.0)).child(top).child(list_card).into_any_element()
    }

    /// The Large files page: the biggest files in the user's own folder, read-only.
    fn large_page(&self, z: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let on_again = cx.listener(|this, _: &ClickEvent, _w, cx| this.scan_large(cx));
        let top = v_flex()
            .w_full()
            .rounded(px(12.0))
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .px(px(18.0 * z))
            .py(px(14.0 * z))
            .gap(px(6.0 * z))
            .when(p.glass, |d| d.relative().shadow_lg().child(Self::glass_edge(p)))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.0 * z))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(2.0 * z))
                            .child(
                                div()
                                    .text_size(px(20.0 * z))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(t("Large files", "Büyük dosyalar", "Große Dateien", "Archivos grandes", "큰 파일")),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0 * z))
                                    .text_color(p.text_secondary)
                                    .child(t(
                                        "Over 50 MB in your folder, largest first. Nothing here is deleted.",
                                        "Klasöründe 50 MB üzeri dosyalar, en büyükten başlayarak. Burada hiçbir şey silinmez.",
                                        "Über 50 MB in deinem Ordner, größte zuerst. Hier wird nichts gelöscht.",
                                        "Más de 50 MB en tu carpeta, los más grandes primero. Aquí no se borra nada.",
                                        "내 폴더에서 50MB 넘는 파일을 큰 순서로 보여줘요. 여기서는 아무것도 삭제하지 않아요.",
                                    )),
                            ),
                    )
                    .child(button(
                        "rs-large-again",
                        t("Scan again", "Yeniden tara", "Erneut scannen", "Analizar de nuevo", "다시 스캔"),
                        Btn::Quiet,
                        Some(ICON_REFRESH),
                        !self.large_busy,
                        z,
                        p,
                        on_again,
                    )),
            );
        let card = |child: AnyElement| {
            v_flex()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .rounded(px(12.0))
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border)
                .child(child)
                .into_any_element()
        };
        let body: AnyElement = match &self.large {
            None => card(
                v_flex()
                    .px(px(18.0 * z))
                    .py(px(14.0 * z))
                    .child(
                        div()
                            .text_size(px(13.0 * z))
                            .text_color(p.text_secondary)
                            .child(t("Looking for large files…", "Büyük dosyalar aranıyor…", "Große Dateien werden gesucht…", "Buscando archivos grandes…", "큰 파일을 찾고 있어요…")),
                    )
                    .into_any_element(),
            ),
            Some(r) if r.files.is_empty() => {
                let msg = if r.partial {
                    t(
                        "The scan stopped early, so some folders weren't checked.",
                        "Tarama erken durdu; bazı klasörlere bakılmadı.",
                        "Der Scan hat zu früh gestoppt, manche Ordner wurden nicht geprüft.",
                        "El análisis se detuvo antes de tiempo, así que no se revisaron algunas carpetas.",
                        "스캔이 일찍 멈춰서 일부 폴더는 확인하지 못했어요.",
                    )
                } else {
                    t(
                        "No files over 50 MB in your folder.",
                        "Klasöründe 50 MB üzeri dosya yok.",
                        "Keine Dateien über 50 MB in deinem Ordner.",
                        "No hay archivos de más de 50 MB en tu carpeta.",
                        "내 폴더에 50MB 넘는 파일이 없어요.",
                    )
                };
                card(
                    v_flex()
                        .px(px(18.0 * z))
                        .py(px(14.0 * z))
                        .child(div().text_size(px(13.0 * z)).text_color(p.text_secondary).child(msg))
                        .into_any_element(),
                )
            }
            Some(r) => {
                let mut rows: Vec<AnyElement> = Vec::new();
                for lf in &r.files {
                    let name = lf.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let folder = lf.path.parent().map(|d| d.display().to_string()).unwrap_or_default();
                    rows.push(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap(px(10.0 * z))
                            .px(px(10.0 * z))
                            .py(px(6.0 * z))
                            .min_h(px(38.0 * z))
                            .rounded(px(8.0))
                            .bg(p.tile_bg)
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(1.0))
                                    .child(div().text_size(px(13.0 * z)).text_color(p.text).whitespace_nowrap().overflow_hidden().child(name))
                                    .child(div().text_size(px(11.0 * z)).text_color(p.text_tertiary).whitespace_nowrap().overflow_hidden().child(folder)),
                            )
                            .child(div().text_size(px(12.5 * z)).text_color(p.text_secondary).child(human(lf.bytes)))
                            .into_any_element(),
                    );
                }
                let mut list = v_flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .child(
                        div()
                            .px(px(14.0 * z))
                            .pt(px(12.0 * z))
                            .pb(px(2.0 * z))
                            .text_size(px(11.5 * z))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_secondary)
                            .child(t("Biggest files", "En büyük dosyalar", "Größte Dateien", "Archivos más grandes", "가장 큰 파일")),
                    );
                if r.partial {
                    list = list.child(
                        div()
                            .px(px(14.0 * z))
                            .pb(px(4.0 * z))
                            .text_size(px(11.0 * z))
                            .text_color(p.text_tertiary)
                            .child(t(
                                "The scan stopped early, so some folders weren't checked.",
                                "Tarama erken durdu; bazı klasörlere bakılmadı.",
                                "Der Scan hat zu früh gestoppt, manche Ordner wurden nicht geprüft.",
                                "El análisis se detuvo antes de tiempo, así que no se revisaron algunas carpetas.",
                                "스캔이 일찍 멈춰서 일부 폴더는 확인하지 못했어요.",
                            )),
                    );
                }
                card(
                    list.child(
                        div().id("rs-large").flex_1().min_h(px(0.0)).overflow_y_scroll().child(
                            v_flex().w_full().gap(px(6.0)).px(px(10.0)).pt(px(8.0)).pb(px(20.0)).children(rows),
                        ),
                    )
                    .into_any_element(),
                )
            }
        };
        v_flex().flex_1().min_h(px(0.0)).gap(px(10.0)).child(top).child(body).into_any_element()
    }

    /// The Startup page: what Windows starts at sign-in, with a switch for your own entries that
    /// writes exactly what Task Manager writes.
    fn startup_page(&self, z: f32, view: Entity<Self>) -> AnyElement {
        let p = self.p;
        let entries: Vec<startup::Entry> = self.startup.clone().unwrap_or_default();
        let on = entries.iter().filter(|e| e.enabled).count();
        let head = if entries.is_empty() {
            t(
                "Nothing starts on its own",
                "Kendiliğinden başlayan bir şey yok",
                "Nichts startet von selbst",
                "Nada se inicia solo",
                "자동으로 시작되는 프로그램이 없어요",
            )
            .to_string()
        } else {
            i18n::startup_count(on, entries.len())
        };
        let mut card = v_flex()
            .w_full()
            .rounded(px(12.0))
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .px(px(18.0 * z))
            .py(px(14.0 * z))
            .gap(px(6.0 * z))
            .when(p.glass, |d| d.relative().shadow_lg().child(Self::glass_edge(p)))
            .child(div().text_size(px(20.0 * z)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(head))
            .child(
                div()
                    .text_size(px(11.5 * z))
                    .text_color(p.text_tertiary)
                    .child(t(
                        "Your own entries switch off here and stay in the list. Entries for all users need an administrator.",
                        "Kendi girdilerini buradan kapatabilirsin; listede kalırlar. Tüm kullanıcılar için olanlar yönetici ister.",
                        "Deine eigenen Einträge lassen sich hier aus- und wieder einschalten. Einträge für alle Benutzer brauchen einen Administrator.",
                        "Tus propias entradas se apagan aquí y siguen en la lista. Las de todos los usuarios necesitan un administrador.",
                        "내 계정 항목은 여기서 끌 수 있고 목록에는 그대로 남아요. 모든 사용자 항목은 관리자 권한이 필요해요.",
                    )),
            );
        if let Some(err) = &self.startup_error {
            card = card.child(
                h_flex()
                    .items_center()
                    .gap(px(6.0 * z))
                    .child(icon(ICON_ALERT, 14.0 * z, p.accent))
                    .child(div().text_size(px(12.0 * z)).text_color(p.text_secondary).child(err.clone())),
            );
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        for e in entries {
            let id = startup::id_of(&e);
            let editable = e.source.editable();
            let mut row = h_flex()
                .w_full()
                .items_center()
                .gap(px(10.0 * z))
                .px(px(10.0 * z))
                .py(px(7.0 * z))
                .min_h(px(42.0 * z))
                .rounded(px(8.0))
                .bg(p.tile_bg)
                .hover(|s| s.bg(p.hover));
            if editable {
                let id2 = id.clone();
                let view2 = view.clone();
                row = row.child(
                    Checkbox::new(ElementId::Name(format!("startup-chk-{id}").into()))
                        .checked(e.enabled)
                        .on_click(move |&val, _window, cx| {
                            view2.update(cx, |this, cx| this.toggle_startup(&id2, val, cx));
                        }),
                );
            } else {
                row = row.child(icon(ICON_LOCK, 16.0 * z, p.text_tertiary));
            }
            row = row.child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(1.0))
                    .child(
                        div()
                            .text_size(px(13.0 * z))
                            .text_color(if e.enabled { p.text } else { p.text_secondary })
                            .whitespace_nowrap()
                            .child(e.name.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(11.5 * z))
                            .text_color(p.text_tertiary)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(e.command.clone()),
                    ),
            );
            if !editable {
                row = row.child(
                    div()
                        .text_size(px(11.5 * z))
                        .text_color(p.text_tertiary)
                        .whitespace_nowrap()
                        .child(t("Needs an administrator", "Yönetici gerekir", "Braucht Administratorrechte", "Necesita un administrador", "관리자 권한 필요")),
                );
            } else if !e.enabled {
                row = row.child(
                    div()
                        .text_size(px(11.5 * z))
                        .text_color(p.text_tertiary)
                        .whitespace_nowrap()
                        .child(t("Off", "Kapalı", "Aus", "Apagado", "꺼짐")),
                );
            }
            rows.push(row.into_any_element());
        }
        let list_card = v_flex()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .rounded(px(12.0))
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .when(p.glass, |d| d.shadow_lg().child(Self::glass_edge(p)))
            .relative()
            .overflow_hidden()
            .child(
                div().id("rs-startup").flex_1().min_h(px(0.0)).overflow_y_scroll().child(
                    v_flex().w_full().gap(px(6.0)).px(px(10.0)).pt(px(10.0)).pb(px(20.0)).children(rows),
                ),
            )
            .child(Self::list_fade(p));
        v_flex().flex_1().min_h(px(0.0)).gap(px(10.0)).child(card).child(list_card).into_any_element()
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
                .rounded(px(6.0))
                .text_size(px(12.5 * z))
                .cursor_pointer()
                .tab_index(0)
                .on_click(click)
                .child(label);
            if active {
                base.bg(Hsla { a: if p.dark { 0.16 } else { 0.14 }, ..p.text }).text_color(p.text).font_weight(FontWeight::SEMIBOLD).into_any_element()
            } else {
                base.text_color(p.text_secondary).hover(|s| s.text_color(p.text).bg(p.hover)).into_any_element()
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
        if self.scan.is_none() {
            return div().flex_1().into_any_element();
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
                    .hover(|s| s.bg(p.hover));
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
                } else if r.running {
                    row = row.child(icon(ICON_PAUSE, 16.0 * z, p.text_secondary));
                } else {
                    row = row.child(icon(ICON_CHECK, 16.0 * z, p.accent));
                }
                let title_color = if excl { p.text_tertiary } else if r.running { p.text_secondary } else { p.text };
                let mut name = v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(1.0))
                    .child(div().text_size(px(13.0 * z)).text_color(title_color).child(r.title.clone()));
                if excl {
                    name = name.child(
                        div()
                            .text_size(px(11.5 * z))
                            .text_color(p.text_tertiary)
                            .child(t("Never cleaned, as you asked", "İstediğin gibi hiç temizlenmez", "Wird nie bereinigt, wie gewünscht", "Nunca se limpia, como pediste", "요청하신 대로 정리하지 않아요")),
                    );
                } else if r.running {
                    name = name.child(
                        div()
                            .text_size(px(11.5 * z))
                            .text_color(p.text_tertiary)
                            .child(t("Open right now, skipped", "Şu an açık, atlanır", "Gerade geöffnet, übersprungen", "Abierto ahora mismo, se omite", "현재 실행 중이라 건너뜀")),
                    );
                }
                row = row
                    .child(name)
                    .child(
                        div()
                            .w(px(88.0 * z))
                            .flex()
                            .justify_end()
                            .text_size(px(12.5 * z))
                            .text_color(if excl { p.text_tertiary } else { p.text_secondary })
                            .child(human(r.bytes)),
                    );
                // "Never clean this" at the end of every row: the cache is left out of the number,
                // out of Recommended and never cleaned, and the choice is kept for next time.
                let toggle_ids = r.ids.clone();
                let view3 = view.clone();
                let toggle_label = if excl {
                    t("Clean it again", "Yeniden temizle", "Wieder bereinigen", "Limpiar de nuevo", "다시 포함")
                } else {
                    t("Never clean this", "Bunu hiç temizleme", "Nie bereinigen", "No limpiar esto nunca", "정리에서 제외")
                };
                row = row.child(
                    div()
                        .id(ElementId::Name(format!("never-{}", r.ids.join("|")).into()))
                        .h(px(26.0 * z))
                        .px(px(8.0 * z))
                        .flex()
                        .items_center()
                        .rounded(px(6.0))
                        .text_size(px(11.5 * z))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .text_color(if excl { p.accent } else { p.text_tertiary })
                        .hover(|s| s.bg(p.hover).text_color(p.text))
                        .child(toggle_label)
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

        v_flex()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .rounded(px(12.0))
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .when(p.glass, |d| d.shadow_lg().child(Self::glass_edge(p)))
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .id("rs-list")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(v_flex().w_full().gap(px(6.0)).px(px(10.0)).pt(px(10.0)).pb(px(20.0)).children(rows)),
            )
            .child(Self::list_fade(p))
            .into_any_element()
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
            Page::Large => self.large_page(z, cx),
            Page::Memory => self.memory_page(z),
            Page::Startup => self.startup_page(z, view.clone()),
        };
        let titlebar_bg = self.titlebar_bg();
        let bar_fg = p.text_secondary;

        let frame: Option<AnyElement> = self.scanning.then(|| Self::scan_frame(p));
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
            .children(frame)
    }
}
