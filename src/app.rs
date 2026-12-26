//! The window: one list of what can be freed, grouped, with Scan, Clean behind a confirmation,
//! and a summary of what was freed and skipped.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{Disableable as _, Theme, ThemeMode, TitleBar, h_flex, v_flex};
use gpui_kit::*;

use rs_core::scan::{self, RealProbe};
use rs_core::{Group, Roots, clean, discover, rules};

use crate::glass::{self, Glass, Poll};
use crate::i18n::{self, t};
use crate::look::{self, Look, Watch};
use crate::palette::Palette;

/// The scan stops looking after this long and says so, so a very large drive cannot hold the
/// window in "Scanning" for minutes; on this machine a full pass takes 10 to 30 seconds.
const SCAN_BUDGET: Duration = Duration::from_secs(60);

/// What one clean did, for the summary card.
struct Summary {
    freed: u64,
    removed_files: u64,
    skipped: usize,
    refused: Vec<String>,
    log: PathBuf,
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
    checked: HashSet<String>,
    confirming: bool,
    cleaning: bool,
    outcome: Option<Summary>,
    error: Option<String>,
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
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(940.), px(700.)), cx))),
                window_min_size: Some(size(px(720.), px(520.))),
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
    t.tokens = t.colors.clone().into();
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

fn with_commas(n: u64) -> String {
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

impl Sweep {
    fn new(look: Look, look_watch: Watch, theme_arg: Option<String>, lang_arg: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let p = look.palette;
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
            checked: HashSet::new(),
            confirming: false,
            cleaning: false,
            outcome: None,
            error: None,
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
        this
    }

    fn begin_scan(&mut self, cx: &mut Context<Self>) {
        self.scanning = true;
        self.scan = None;
        self.confirming = false;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async {
                    let roots = Roots::from_env();
                    let table = rules::embedded(&roots)?;
                    let items = discover::discover(&roots, &table);
                    Ok::<scan::Report, String>(scan::scan(items, SCAN_BUDGET, Arc::new(RealProbe)))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.scanning = false;
                match result {
                    Ok(report) => {
                        this.checked = report.found.iter().filter(|f| f.item.checked && f.running.is_none()).map(|f| f.item.id.clone()).collect();
                        this.scan = Some(report);
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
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
        let ids: Vec<String> = if on { self.visible().into_iter().filter(|f| f.running.is_none()).map(|f| f.item.id.clone()).collect() } else { Vec::new() };
        self.checked = ids.into_iter().collect();
    }

    fn can_clean(&self) -> bool {
        !self.scanning && !self.cleaning && !self.selected_founds().is_empty()
    }

    fn selected_founds(&self) -> Vec<scan::Found> {
        self.visible().into_iter().filter(|f| self.checked.contains(&f.item.id) && f.running.is_none()).cloned().collect()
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
        cx.notify();
        cx.spawn(async move |this, cx| {
            let summary = cx
                .background_executor()
                .spawn(async move {
                    let roots = Roots::from_env();
                    let mut file_log = rs_core::log::Log::open(&log).ok();
                    let mut s = Summary { freed: 0, removed_files: 0, skipped: 0, refused: Vec::new(), log: log.clone() };
                    for f in &founds {
                        let out = clean::clean(f, &roots, file_log.as_mut());
                        if let Some(r) = out.refused {
                            s.refused.push(r);
                        }
                        s.freed += out.freed;
                        s.removed_files += out.removed_files;
                        s.skipped += out.skipped.len();
                    }
                    s
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.cleaning = false;
                this.outcome = Some(summary);
                this.checked.clear();
                this.begin_scan(cx);
            });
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
        self.p = new_look.palette;
        if self.glass_shown {
            self.wash_over_glass();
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

    fn wash_over_glass(&mut self) {
        let (w, c) = look::glass_washes(self.p.dark, self.look.surface);
        self.p.window_bg.a = w;
        self.p.content_bg.a = c;
        self.p.titlebar_bg.a = 0.0;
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
        self.p = self.look.palette;
        if shown {
            self.wash_over_glass();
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

    fn confirm_banner(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let founds = self.selected_founds();
        let folders: usize = founds.iter().map(|f| f.item.dirs.len()).sum();
        let bytes: u64 = founds.iter().map(|f| f.bytes).sum();
        let text = if i18n::tr() {
            format!("{folders} önbellek klasörünün içeriği silinsin mi? Klasörler kalır. Kullanımda olan dosyalar atlanır ve günlüğe yazılır. Yaklaşık {} boşalır.", human(bytes))
        } else {
            format!("Delete the contents of {folders} cache folders? The folders stay. Files in use are skipped and written to the log. About {} freed.", human(bytes))
        };
        let on_cancel = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.confirming = false;
            cx.notify();
        });
        let on_confirm = cx.listener(|this, _: &ClickEvent, _w, cx| this.clean_selected(cx));
        v_flex()
            .w_full()
            .gap_2()
            .p(px(12.))
            .rounded(px(8.))
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .text_color(p.text)
            .child(div().text_size(px(13.)).child(text))
            .child(
                h_flex().gap_2().justify_end().child(Button::new("confirm-cancel").label(t("Cancel", "Vazgeç")).on_click(on_cancel)).child(
                    Button::new("confirm-clean").label(t("Clean now", "Temizle")).danger().on_click(on_confirm),
                ),
            )
            .into_any_element()
    }

    fn outcome_card(&self) -> Option<AnyElement> {
        let s = self.outcome.as_ref()?;
        let p = self.p;
        let headline = if i18n::tr() {
            format!("{} boşaltıldı, {} dosya silindi. {} atlandı.", human(s.freed), with_commas(s.removed_files), with_commas(s.skipped as u64))
        } else {
            format!("Freed {} in {} files. {} skipped.", human(s.freed), with_commas(s.removed_files), with_commas(s.skipped as u64))
        };
        let mut col = v_flex().w_full().gap_1().p(px(12.)).rounded(px(8.)).bg(p.card_bg).border_1().border_color(p.border).child(div().text_color(p.text).text_size(px(13.)).child(headline));
        for r in &s.refused {
            col = col.child(div().text_color(p.text_secondary).text_size(px(12.)).child(format!("{}: {r}", t("Not cleaned", "Temizlenmedi"))));
        }
        col = col.child(
            div().text_color(p.text_tertiary).text_size(px(11.)).child(format!("{}: {}", t("Clean log", "Temizlik günlüğü"), s.log.display())),
        );
        Some(col.into_any_element())
    }

    fn list(&self, view: Entity<Self>, _cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        if self.scan.is_none() {
            let text = if self.scanning {
                t("Scanning for caches that come back by themselves…", "Kendiliğinden geri gelen önbellekler taranıyor…").to_string()
            } else {
                String::new()
            };
            return v_flex().flex_1().items_center().justify_center().child(div().text_color(p.text_secondary).child(text)).into_any_element();
        }
        let visible = self.visible();
        let mut rows: Vec<AnyElement> = Vec::new();
        for group in Group::ALL {
            let members: Vec<&scan::Found> = visible.iter().copied().filter(|f| f.item.group == group).collect();
            if members.is_empty() {
                continue;
            }
            let group_bytes: u64 = members.iter().map(|f| f.bytes).sum();
            rows.push(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .mt(px(12.))
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(p.divider)
                    .child(div().text_color(p.text).font_weight(FontWeight::SEMIBOLD).text_size(px(12.)).child(i18n::group_title(group.title())))
                    .child(div().text_color(p.text_tertiary).text_size(px(11.)).child(human(group_bytes)))
                    .into_any_element(),
            );
            for f in members {
                let id = f.item.id.clone();
                let title = f.item.title.clone();
                let is_checked = self.checked.contains(&id);
                let disabled = self.scanning || self.cleaning || f.running.is_some();
                let running_note = f.running.map(|why| {
                    if i18n::tr() {
                        format!("{}: {why}", t("in use, skipped", "kullanımda, atlandı"))
                    } else {
                        format!("{}: {why}", t("in use, skipped", "kullanımda, atlandı"))
                    }
                });
                let view2 = view.clone();
                let id2 = id.clone();
                let mut name = div().flex_1().min_w(px(0.)).text_color(if disabled { p.text_secondary } else { p.text }).text_size(px(13.)).child(title);
                if let Some(note) = running_note {
                    name = name.child(div().text_color(p.text_tertiary).text_size(px(11.)).child(note));
                }
                let row = h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .bg(p.tile_bg)
                    .child(
                        Checkbox::new(ElementId::Name(format!("chk-{id}").into()))
                            .checked(is_checked && !disabled)
                            .disabled(disabled)
                            .on_click(move |&val, _window, cx| {
                                view2.update(cx, |this, cx| {
                                    this.set_checked(&id2, val);
                                    cx.notify();
                                });
                            }),
                    )
                    .child(name)
                    .child(div().w(px(88.)).text_right().text_color(if disabled { p.text_secondary } else { p.text }).text_size(px(12.)).child(human(f.bytes)))
                    .child(div().w(px(100.)).text_right().text_color(p.text_tertiary).text_size(px(11.)).child(i18n::files_word(f.files)));
                rows.push(row.into_any_element());
            }
        }
        if rows.is_empty() {
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .child(div().text_color(p.text_secondary).child(t("Nothing to clean was found.", "Temizlenecek bir şey bulunamadı.")))
                .into_any_element();
        }
        div().id("list").flex_1().min_h(px(0.)).overflow_y_scroll().child(v_flex().w_full().gap_1().pb(px(8.)).children(rows)).into_any_element()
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
        let view = cx.entity();

        let visible = self.visible();
        let total_bytes: u64 = visible.iter().map(|f| f.bytes).sum();
        let total_files: u64 = visible.iter().map(|f| f.files).sum();
        let partial = self.scan.as_ref().is_some_and(|r| r.partial);
        let item_count = visible.len();
        let selected_count = visible.iter().filter(|f| self.checked.contains(&f.item.id) && f.running.is_none()).count();
        let selected_bytes: u64 = visible.iter().filter(|f| self.checked.contains(&f.item.id) && f.running.is_none()).map(|f| f.bytes).sum();

        let headline = if self.scanning {
            t("Scanning…", "Taranıyor…").to_string()
        } else if let Some(err) = &self.error {
            format!("{}: {err}", t("Could not scan", "Taranamadı"))
        } else if item_count == 0 && self.scan.is_some() {
            t("Nothing to clean was found.", "Temizlenecek bir şey bulunamadı.").to_string()
        } else if self.scan.is_some() {
            if i18n::tr() {
                format!("{} boşaltılabilir ({} dosya). Seçilen: {} ({}).", human(total_bytes), i18n::commas(total_files), selected_count, human(selected_bytes))
            } else {
                format!("{} can be freed in {} files. Selected: {} ({}).", human(total_bytes), i18n::commas(total_files), selected_count, human(selected_bytes))
            }
        } else {
            String::new()
        };

        let scan_label = if self.scanning { t("Scanning…", "Taranıyor…") } else { t("Scan", "Tara") };
        let clean_label = if self.cleaning {
            t("Cleaning…", "Temizleniyor…").to_string()
        } else if selected_count > 0 {
            format!("{} ({selected_count})", t("Clean selected", "Seçilenleri temizle"))
        } else {
            t("Clean selected", "Seçilenleri temizle").to_string()
        };
        let can_clean = self.can_clean();
        let busy = self.scanning || self.cleaning;
        let on_scan = cx.listener(|this, _: &ClickEvent, _w, cx| {
            if !this.scanning && !this.cleaning {
                this.begin_scan(cx);
            }
        });
        let on_clean = cx.listener(|this, _: &ClickEvent, _w, cx| {
            if this.can_clean() {
                this.confirming = true;
                cx.notify();
            }
        });
        let on_all = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.check_all(true);
            cx.notify();
        });
        let on_none = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.check_all(false);
            cx.notify();
        });

        let partial_note: Option<AnyElement> = (partial && !self.scanning && self.scan.is_some()).then(|| {
            div()
                .text_color(p.accent)
                .text_size(px(11.))
                .child(t("The scan hit its time limit: some items were left out.", "Tarama süre sınırına takıldı: bazı öğeler atlandı."))
                .into_any_element()
        });
        let banner: Option<AnyElement> = if self.confirming { Some(self.confirm_banner(cx)) } else { None };
        let outcome = self.outcome_card();
        let list = self.list(view, cx);
        let titlebar_bg = self.titlebar_bg();
        let bar_fg = p.text_secondary;

        v_flex().size_full().bg(p.window_bg).text_color(p.text).track_focus(&self.focus).child(
            TitleBar::new().bg(titlebar_bg).child(
                h_flex()
                    .w_full()
                    .h(px(38.))
                    .items_center()
                    .gap_2()
                    .px(px(12.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(13.)).child("RustySweep"))
                    .child(div().text_color(bar_fg).text_size(px(11.)).child(rs_core::VERSION))
                    .child(div().flex_1()),
            ),
        ).child(
            v_flex()
                .flex_1()
                .min_h(px(0.))
                .px(px(16.))
                .pt(px(2.))
                .pb(px(12.))
                .gap_2()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().text_color(p.text_secondary).text_size(px(12.)).child(headline))
                        .child(Button::new("check-all").label(t("Check all", "Tümünü seç")).ghost().disabled(busy || self.scan.is_none()).on_click(on_all))
                        .child(Button::new("check-none").label(t("Check none", "Seçimi kaldır")).ghost().disabled(busy || self.scan.is_none()).on_click(on_none))
                        .child(Button::new("scan").label(scan_label).disabled(busy).on_click(on_scan))
                        .child(Button::new("clean").label(clean_label).primary().disabled(!can_clean).on_click(on_clean)),
                )
                .children(partial_note)
                .children(banner)
                .children(outcome)
                .child(list),
        )
    }
}
