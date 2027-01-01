//! The Usage page: folder sizes on each fixed drive from one read-only walk, largest first. A
//! folder opens on click because the whole tree is already in memory; nothing here deletes.

use std::f32::consts::{PI, TAU};

use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};

use crate::app::*;

/// How long one drive walk may run before it stops and says so.
const USAGE_BUDGET: Duration = Duration::from_secs(600);
/// Rows shown for one folder; anything smaller is folded into one line.
const USAGE_ROWS: usize = 200;

impl Sweep {
    /// Starts a read-only walk of `drive`, replacing whatever the Usage page showed before. An
    /// older walk that is still finishing can no longer write its result into the new view.
    pub(in crate::app) fn scan_usage(&mut self, drive: usage::Drive, cx: &mut Context<Self>) {
        // the filter a walk replaces still counted as used, so keep it beside the box
        if let Some(text) = self.usage.as_ref().map(|v| v.filter.trim().to_string()) {
            self.remember_usage_filter(&text);
        }
        self.usage_id += 1;
        self.usage_scroll.set_offset(point(px(0.0), px(0.0)));
        let id = self.usage_id;
        let progress = Arc::new(usage::Progress::default());
        let cancel = Arc::new(AtomicBool::new(false));
        self.usage = Some(UsageView {
            id,
            drive: drive.clone(),
            progress: progress.clone(),
            cancel: cancel.clone(),
            report: None,
            scanning: true,
            current: 0,
            sort_alpha: false,
            treemap: false,
            filter: String::new(),
            hover: None,
        });
        cx.notify();
        let admin = self.settings.admin_scan;
        cx.spawn(async move |this, cx| {
            let report = cx
                .background_executor()
                .spawn(async move {
                    let cache_dir = Roots::from_env().local_app_data.join(rs_core::ID);
                    if admin && drive.total > 0 {
                        let cp = usage::checkpoint(&drive.root);
                        if let Some(mut tree) = elevated_usage(&drive.root, USAGE_BUDGET)
                            && plausible(&drive, &tree)
                        {
                            usage::remember(&drive.root, &mut tree, &cache_dir, cp);
                            return tree;
                        }
                    }
                    usage::usage(&drive.root, USAGE_BUDGET, &progress, &cancel, Some(&cache_dir))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(v) = this.usage.as_mut()
                    && v.id == id
                {
                    v.report = Some(report);
                    v.scanning = false;
                    v.current = 0;
                    cx.notify();
                }
            });
        })
        .detach();
        // redraw while the walk runs so the folder and file counters move
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let Ok(still) = this.update(cx, |this, cx| {
                    let still = this.usage.as_ref().map(|v| v.id == id && v.scanning).unwrap_or(false);
                    if still {
                        cx.notify();
                    }
                    still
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

    /// Stops the running walk; what was read so far stays as a tree marked stopped early.
    pub(in crate::app) fn stop_usage(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = self.usage.as_ref() {
            v.cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    /// The filter box in the Usage header: typing narrows the open folder's rows to the folders
    /// whose name contains it. Click it to type; Esc or the × clears it. Filters that were used
    /// before sit beside the box, so a search does not have to be typed again from memory.
    fn usage_filter_box(&self, z: f32, cx: &mut Context<Self>, window: &Window) -> AnyElement {
        let p = self.p;
        let text = self.usage.as_ref().map(|v| v.filter.clone()).unwrap_or_default();
        let focused = self.usage_filter_focus.is_focused(window);
        let on_focus = cx.listener(|this, _: &ClickEvent, window, cx| {
            window.focus(&this.usage_filter_focus, cx);
            cx.notify();
        });
        let on_key = cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
            let key = ev.keystroke.key.as_str();
            let mut used: Option<String> = None;
            let changed = {
                let Some(v) = this.usage.as_mut() else { return };
                if key == "backspace" {
                    v.filter.pop();
                    true
                } else if key == "escape" {
                    used = Some(v.filter.trim().to_string());
                    v.filter.clear();
                    true
                } else if let Some(ch) = ev.keystroke.key_char.as_deref() {
                    let m = &ev.keystroke.modifiers;
                    if ch.is_empty() || m.control || m.platform || m.function {
                        false
                    } else {
                        v.filter.push_str(ch);
                        true
                    }
                } else {
                    false
                }
            };
            if !changed {
                return;
            }
            if let Some(t) = used {
                this.remember_usage_filter(&t);
            }
            cx.notify();
        });
        let clear = cx.listener(|this, _: &ClickEvent, _w, cx| {
            let text = this.usage.as_ref().map(|v| v.filter.trim().to_string()).unwrap_or_default();
            this.remember_usage_filter(&text);
            if let Some(v) = this.usage.as_mut() {
                v.filter.clear();
            }
            cx.notify();
        });
        let placeholder = t("Filter folders", "Klasör süz", "Ordner filtern", "Filtrar carpetas", "폴더 필터");
        let box_ = h_flex()
            .id("rs-usage-filter")
            .track_focus(&self.usage_filter_focus)
            .w(px(168.0 * z))
            .h(px(30.0 * z))
            .px(px(9.0 * z))
            .items_center()
            .gap(px(6.0 * z))
            .rounded(px(8.0))
            .bg(p.tile_bg)
            .border_1()
            .border_color(if focused { Hsla { a: 0.7, ..p.accent } } else { p.border })
            .when(focused && p.glow, |d| d.shadow(vec![BoxShadow::new(px(0.), px(0.), Hsla { a: 0.35, ..p.accent }).blur_radius(px(8.0 * z))]))
            .cursor_pointer()
            .on_click(on_focus)
            .on_key_down(on_key)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_size(px(12.0 * z))
                    .text_color(if text.is_empty() { p.text_tertiary } else { p.text })
                    .child(if text.is_empty() { placeholder.to_string() } else { text.clone() }),
            )
            .when(!text.is_empty(), |d| {
                d.child(
                    div()
                        .id("rs-usage-filter-clear")
                        .cursor_pointer()
                        .px(px(4.0 * z))
                        .text_size(px(14.0 * z))
                        .text_color(p.text_tertiary)
                        .hover(|s| s.text_color(p.text))
                        .on_click(clear)
                        .child("×"),
                )
            });
        // previous searches sit right under the box while it is empty or focused, at the point of
        // typing; a click puts the word back in the box
        let recents: Vec<String> = if (text.is_empty() || focused) && !self.settings.recent_filters.is_empty() {
            self.settings.recent_filters.clone()
        } else {
            Vec::new()
        };
        let mut col = v_flex().items_end().gap(px(4.0 * z)).child(box_);
        if !recents.is_empty() {
            let mut chips = h_flex().items_center().gap(px(4.0 * z)).child(
                div()
                    .text_size(px(10.5 * z))
                    .text_color(p.text_tertiary)
                    .child(t("Recent", "Son", "Zuletzt", "Recientes", "최근")),
            );
            for (i, word) in recents.iter().enumerate() {
                let word2 = word.clone();
                let pick = cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    if let Some(v) = this.usage.as_mut() {
                        v.filter = word2.clone();
                    }
                    cx.notify();
                });
                chips = chips.child(
                    div()
                        .id(ElementId::Name(format!("rs-usage-recent-{i}").into()))
                        .cursor_pointer()
                        .px(px(6.0 * z))
                        .py(px(2.0 * z))
                        .rounded(px(6.0))
                        .bg(p.tile_bg)
                        .border_1()
                        .border_color(p.border)
                        .text_size(px(10.5 * z))
                        .text_color(p.text_secondary)
                        .hover(|s| s.border_color(Hsla { a: 0.55, ..p.accent }).text_color(p.text))
                        .on_click(pick)
                        .child(word.clone()),
                );
            }
            col = col.child(chips);
        }
        col.into_any_element()
    }

    /// Remembers a filter that was typed, so the next visit offers it beside the box.
    fn remember_usage_filter(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if self.settings.remember_filter(text) {
            let _ = self.settings.save(&self.settings_path);
        }
    }

    /// The Usage page: pick a fixed drive, watch the counters while it is read, then open the
    /// biggest folders by clicking into them.
    pub(in crate::app) fn usage_page(&self, z: f32, cx: &mut Context<Self>, window: &Window) -> AnyElement {
        let p = self.p;
        let title = t("Usage", "Kullanım", "Speicherbelegung", "Uso", "사용량");
        let subtitle = t(
            "Where the space on a drive went.",
            "Bir sürücüdeki alanın nereye gittiği.",
            "Wohin der Platz auf einem Laufwerk ging.",
            "Adónde fue el espacio de una unidad.",
            "드라이브 공간이 어디로 갔는지.",
        );
        // one card for the whole page: header, drive tiles, then whatever the drive is doing
        let mut top = v_flex()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .rounded(px(12.0))
            .bg(card_bg(p))
            .border_1()
            .border_color(p.border)
            .overflow_hidden()
            .relative()
            .shadow(card_shadow(p, true, z))
            .when(p.glass, |d| d.child(Self::glass_edge(p)));
        let mut head = h_flex()
            .w_full()
            .items_center()
            .gap(px(10.0 * z))
            .px(px(16.0 * z))
            .pt(px(12.0 * z))
            .pb(px(10.0 * z))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(2.0 * z))
                    .child(div().text_size(px(18.0 * z)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(title))
                    .child(div().text_size(px(11.5 * z)).text_color(p.text_secondary).child(subtitle)),
            );
        // the filter only means something once there are folders to filter
        if self.usage.as_ref().is_some_and(|v| v.report.is_some()) {
            head = head.child(self.usage_filter_box(z, cx, window));
        }
        if let Some(v) = &self.usage {
            if v.scanning {
                let on_stop = cx.listener(|this, _: &ClickEvent, _w, cx| this.stop_usage(cx));
                head = head.child(button(
                    "rs-usage-stop",
                    t("Stop", "Durdur", "Stoppen", "Detener", "중지"),
                    Btn::Quiet,
                    None,
                    true,
                    z,
                    p,
                    on_stop,
                ));
            } else {
                let drive = v.drive.clone();
                let on_again = cx.listener(move |this, _: &ClickEvent, _w, cx| this.scan_usage(drive.clone(), cx));
                head = head.child(button(
                    "rs-usage-again",
                    t("Scan again", "Yeniden tara", "Erneut scannen", "Analizar de nuevo", "다시 스캔"),
                    Btn::Quiet,
                    Some(ICON_REFRESH),
                    true,
                    z,
                    p,
                    on_again,
                ));
            }
        }
        top = top.child(head);
        if self.drives.is_empty() {
            top = top.child(
                div()
                    .px(px(16.0 * z))
                    .pb(px(10.0 * z))
                    .text_size(px(12.5 * z))
                    .text_color(p.text_secondary)
                    .child(t("No fixed drives were found.", "Sabit sürücü bulunamadı.", "Keine festen Laufwerke gefunden.", "No se encontraron unidades fijas.", "고정 드라이브를 찾지 못했어요.")),
            );
        } else {
            // one ring instrument per drive: the letter in the middle of a ring filled to the
            // share of the drive in use, and used / total under it
            let mut row = h_flex().w_full().items_stretch().gap(px(10.0 * z)).px(px(16.0 * z)).pb(px(12.0 * z));
            for d in &self.drives {
                let selected = self.usage.as_ref().map(|v| v.drive.root == d.root).unwrap_or(false);
                let scanning = selected && self.usage.as_ref().is_some_and(|v| v.scanning);
                let drive = d.clone();
                let on = cx.listener(move |this, _: &ClickEvent, _w, cx| this.scan_usage(drive.clone(), cx));
                row = row.child(drive_tile(d, selected, scanning, z, p, on));
            }
            top = top.child(row);
        }
        top = top.child(div().w_full().h(px(1.0)).bg(p.border));
        let quiet = |msg: String| {
            v_flex()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(8.0 * z))
                .px(px(16.0 * z))
                .py(px(24.0 * z))
                .child(icon(ICON_SPARKLES, 22.0 * z, Hsla { a: 0.55, ..p.accent }))
                .child(div().text_size(px(13.0 * z)).text_color(p.text_secondary).child(msg))
                .into_any_element()
        };
        let stopped_early = t(
            "The scan stopped early, so some folders weren't checked.",
            "Tarama erken durdu; bazı klasörlere bakılmadı.",
            "Der Scan hat zu früh gestoppt, manche Ordner wurden nicht geprüft.",
            "El análisis se detuvo antes de tiempo, así que no se revisaron algunas carpetas.",
            "스캔이 일찍 멈춰서 일부 폴더는 확인하지 못했어요.",
        );
        let body: AnyElement = match &self.usage {
            None => quiet(
                t(
                    "Pick a drive above to see where its space went.",
                    "Alanın nereye gittiğini görmek için yukarıdan bir sürücü seç.",
                    "Wähle oben ein Laufwerk, um zu sehen, wohin der Platz gegangen ist.",
                    "Elige una unidad arriba para ver adónde fue su espacio.",
                    "위에서 드라이브를 고르면 공간이 어디로 갔는지 볼 수 있어요.",
                )
                .to_string(),
            ),
            Some(v) => match &v.report {
                None => {
                    let (folders, files, _) = v.progress.snapshot();
                    let mut col = v_flex()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .px(px(16.0 * z))
                        .pt(px(10.0 * z))
                        .gap(px(6.0 * z))
                        .child(
                            div()
                                .text_size(px(12.5 * z))
                                .font_features(tnum())
                                .text_color(p.text_secondary)
                                .child(i18n::usage_reading(folders, files)),
                        )
                        .child(sweep_line(p));
                    let preview = v.progress.preview();
                    if preview.is_empty() {
                        col = col.child(div().flex_1());
                    } else {
                        let total: u64 = preview.iter().map(|(_, b)| *b).sum::<u64>().max(1);
                        col = col.child(
                            div()
                                .text_size(px(11.5 * z))
                                .text_color(p.text_tertiary)
                                .child(t("Biggest folders so far", "Şimdiye kadarki en büyük klasörler", "Größte Ordner bisher", "Carpetas más grandes hasta ahora", "지금까지 가장 큰 폴더")),
                        );
                        let mut rows: Vec<AnyElement> = Vec::new();
                        for (name, bytes) in preview.iter().take(12) {
                            let share = (*bytes as f32 / total as f32).clamp(0.0, 1.0);
                            rows.push(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .gap(px(8.0 * z))
                                    .px(px(8.0 * z))
                                    .py(px(4.0 * z))
                                    .rounded(px(6.0))
                                    .bg(p.tile_bg)
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .gap(px(3.0 * z))
                                            .child(div().text_size(px(12.5 * z)).text_color(p.text).whitespace_nowrap().overflow_hidden().child(name.clone()))
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .h(px(3.0 * z))
                                                    .rounded(px(2.0))
                                                    .bg(Hsla { a: 0.08, ..p.text })
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(relative(share))
                                                            .rounded(px(2.0))
                                                            .bg(linear_gradient(
                                                                90.,
                                                                linear_color_stop(Hsla { l: (p.accent.l + 0.08).min(1.0), ..p.accent }, 0.0),
                                                                linear_color_stop(p.accent, 1.0),
                                                            ))
                                                            .shadow(vec![BoxShadow::new(px(0.), px(0.), Hsla { a: 0.45, ..p.accent }).blur_radius(px(6.0 * z))]),
                                                    ),
                                            ),
                                    )
                                    .child(div().text_size(px(12.0 * z)).text_color(p.text_secondary).whitespace_nowrap().child(human(*bytes)))
                                    .into_any_element(),
                            );
                        }
                        col = col.child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h(px(0.0))
                                .w_full()
                                .child(
                                    div()
                                        .id("rs-usage-live")
                                        .flex_1()
                                        .min_h(px(0.0))
                                        .w_full()
                                        .overflow_y_scroll()
                                        .track_scroll(&self.usage_live_scroll)
                                        .child(v_flex().w_full().gap(px(4.0)).px(px(3.0)).pr(px(12.0)).pb(px(16.0 * z)).children(rows)),
                                )
                                .child(Scrollbar::vertical(&self.usage_live_scroll).id("rs-usage-live-scrollbar").mode(ScrollbarMode::Always)),
                        );
                    }
                    col.into_any_element()
                }
                Some(u) => {
                let cur = v.current.min(u.nodes.len().saturating_sub(1));
                let node = u.node(cur);
                let parent_bytes = node.bytes.max(1) as f32;
                // breadcrumb: the folder chain from the drive down, each one clickable
                let chain = u.chain(cur);
                let mut crumbs = h_flex().w_full().items_center().gap(px(6.0 * z));
                for (i, &idx) in chain.iter().enumerate() {
                    if i > 0 {
                        crumbs = crumbs.child(div().text_size(px(12.5 * z)).text_color(p.text_tertiary).child("›"));
                    }
                    let label = if idx == 0 { v.drive.name.clone() } else { u.node(idx).name.clone() };
                    if i + 1 == chain.len() {
                        crumbs = crumbs.child(div().text_size(px(12.5 * z)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).whitespace_nowrap().overflow_hidden().child(label));
                    } else {
                        let on = cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            if let Some(v) = this.usage.as_mut() {
                                v.current = idx;
                                v.hover = None;
                            }
                            cx.notify();
                        });
                        crumbs = crumbs.child(
                            div()
                                .id(ElementId::Name(format!("rs-crumb-{idx}").into()))
                                .cursor_pointer()
                                .px(px(4.0 * z))
                                .py(px(2.0 * z))
                                .rounded(px(4.0))
                                .hover(|s| s.bg(p.tile_bg).text_color(p.text))
                                .text_size(px(12.5 * z))
                                .text_color(p.text_secondary)
                                .whitespace_nowrap()
                                .on_click(on)
                                .child(label),
                        );
                    }
                }
                // how the drive changed since the scan saved before this one
                let since: Option<(String, bool)> = u.last.as_ref().filter(|l| l.at > 0).map(|last| {
                    let delta = u.root().bytes as i128 - last.total as i128;
                    let date = rs_core::log::date_of(last.at);
                    let text = if delta == 0 {
                        i18n::usage_since(None, &date)
                    } else {
                        let signed = format!("{}{}", if delta > 0 { "+" } else { "-" }, human(delta.unsigned_abs() as u64));
                        i18n::usage_since(Some(&signed), &date)
                    };
                    (text, delta > 0)
                });
                let mut header = v_flex()
                    .w_full()
                    .gap(px(4.0 * z))
                    .child(crumbs)
                    .child(
                        h_flex()
                            .w_full()
                            .items_end()
                            .gap(px(8.0 * z))
                            .child(div().text_size(px(26.0 * z)).font_weight(FontWeight::SEMIBOLD).font_features(tnum()).text_color(p.text).child(human(node.bytes)))
                            .child(
                                div()
                                    .pb(px(4.0 * z))
                                    .text_size(px(12.5 * z))
                                    .text_color(p.text_secondary)
                                    .child(t("in this folder", "bu klasörde", "in diesem Ordner", "en esta carpeta", "이 폴더에서")),
                            ),
                    )
                    .child(div().text_size(px(11.5 * z)).text_color(p.text_tertiary).child(i18n::usage_here(u.children(cur).len(), node.files)));
                if let Some((text, up)) = &since {
                    header = header.child(
                        div()
                            .text_size(px(11.5 * z))
                            .font_features(tnum())
                            .text_color(if *up { p.accent } else { p.text_tertiary })
                            .child(text.clone()),
                    );
                }
                header = header.child({
                        let mut folder = std::path::PathBuf::from(u.node(0).name.clone());
                        for &idx in chain.iter().skip(1) {
                            folder.push(&u.node(idx).name);
                        }
                        let folder_open = folder.clone();
                        let open_f = cx.listener(move |_this, _: &ClickEvent, _w, _cx| {
                            let _ = std::process::Command::new("explorer.exe").arg(&folder_open).spawn();
                        });
                        let csv_path = folder.clone();
                        let csv_drive = v.drive.name.clone();
                        let export = cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            let docs = Roots::from_env().user_profile.join("Documents");
                            let out = docs.join(format!("rustysweep-usage-{csv_drive}.csv"));
                            if let Some(v) = this.usage.as_ref()
                                && let Some(u) = &v.report
                            {
                                let cur = v.current.min(u.nodes.len().saturating_sub(1));
                                let mut text = String::from("name,bytes\n");
                                for &c in u.children(cur) {
                                    let n = u.node(c);
                                    text.push_str(&format!("\"{}\",{}\n", n.name.replace('"', "\"\""), n.bytes));
                                }
                                let _ = std::fs::write(&out, text);
                                this.export_note = Some(out.display().to_string());
                            }
                            cx.notify();
                        });
                        let sort_toggle = cx.listener(|this, _: &ClickEvent, _w, cx| {
                            if let Some(v) = this.usage.as_mut() {
                                v.sort_alpha = !v.sort_alpha;
                            }
                            cx.notify();
                        });
                        let view_toggle = cx.listener(|this, _: &ClickEvent, _w, cx| {
                            if let Some(v) = this.usage.as_mut() {
                                v.treemap = !v.treemap;
                            }
                            cx.notify();
                        });
                        let _ = &csv_path;
                        let sort_label = if v.sort_alpha { t("Sort: name", "Sırala: ad", "Sortierung: Name", "Orden: nombre", "정렬: 이름") } else { t("Sort: size", "Sırala: boyut", "Sortierung: Größe", "Orden: tamaño", "정렬: 크기") };
                        let view_label = if v.treemap { t("List", "Liste", "Liste", "Lista", "목록") } else { t("Treemap", "Alan haritası", "Treemap", "Mapa", "트리맵") };
                        h_flex().w_full().items_center().gap(px(6.0 * z)).flex_wrap()
                            .child(button("rs-usage-open", t("Open in Explorer", "Gezginde aç", "Im Explorer öffnen", "Abrir en Explorador", "탐색기에서 열기"), Btn::Quiet, None, true, z, p, open_f))
                            .child(button("rs-usage-sort", sort_label, Btn::Quiet, None, true, z, p, sort_toggle))
                            .child(button("rs-usage-view", view_label, Btn::Quiet, None, true, z, p, view_toggle))
                            .child(button("rs-usage-csv", t("Export CSV", "CSV aktar", "CSV exportieren", "Exportar CSV", "CSV 내보내기"), Btn::Quiet, None, true, z, p, export))
                            .children(self.export_note.as_ref().map(|n| div().text_size(px(10.5 * z)).text_color(p.text_tertiary).child(n.clone())))
                    });
                if !u.complete {
                    header = header.child(div().text_size(px(11.5 * z)).text_color(p.text_tertiary).child(stopped_early));
                }
                let all = u.children(cur);
                // the filter narrows the rows to folders whose name contains what was typed
                let needle = v.filter.trim().to_lowercase();
                let matching: Vec<usize> = all
                    .iter()
                    .copied()
                    .filter(|&c| needle.is_empty() || u.node(c).name.to_lowercase().contains(&needle))
                    .collect();
                let ordered: Vec<usize> = if v.sort_alpha {
                    let mut o = matching;
                    o.sort_by_key(|&c| u.node(c).name.to_lowercase());
                    o
                } else {
                    matching
                };
                let shown = ordered.len().min(USAGE_ROWS);
                let row_ids: &[usize] = if v.treemap { &[] } else { &ordered[..shown] };
                let mut rows: Vec<AnyElement> = Vec::new();
                for &c in row_ids {
                    let n = u.node(c);
                    let share = (n.bytes as f32 / parent_bytes).clamp(0.0, 1.0);
                    let pct = (share * 100.0).round() as u32;
                    // a top folder that grew since the saved scan says so
                    let grew: Option<AnyElement> = if cur == 0 {
                        u.last.as_ref().and_then(|last| growth_since(last, &n.name, n.bytes)).map(|diff| {
                            div()
                                .text_size(px(10.5 * z))
                                .font_features(tnum())
                                .text_color(p.accent)
                                .px(px(6.0 * z))
                                .py(px(2.0 * z))
                                .rounded(px(5.0))
                                .bg(Hsla { a: 0.13, ..p.accent })
                                .whitespace_nowrap()
                                .child(i18n::growth_chip(&human(diff)))
                                .into_any_element()
                        })
                    } else {
                        None
                    };
                    let on = cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        let used = this.usage.as_ref().map(|v| v.filter.trim().to_string()).unwrap_or_default();
                        this.remember_usage_filter(&used);
                        if let Some(v) = this.usage.as_mut() {
                            v.current = c;
                            v.hover = None;
                        }
                        cx.notify();
                    });
                    rows.push(
                        h_flex()
                            .id(ElementId::Name(format!("rs-usage-row-{c}").into()))
                            .w_full()
                            .items_center()
                            .gap(px(8.0 * z))
                            .px(px(8.0 * z))
                            .py(px(5.0 * z))
                            .min_h(px(38.0 * z))
                            .rounded(px(6.0))
                            .bg(p.tile_bg)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover).shadow_xs())
                            .on_click(on)
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(4.0 * z))
                                    .child(div().text_size(px(13.0 * z)).text_color(p.text).whitespace_nowrap().overflow_hidden().child(n.name.clone()))
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .h(px(3.0 * z))
                                            .rounded(px(2.0))
                                            .bg(Hsla { a: 0.08, ..p.text })
                                            .overflow_hidden()
                                            .child({
                                                let fill = div()
                                                    .h_full()
                                                    .rounded(px(2.0))
                                                    .bg(linear_gradient(
                                                        90.,
                                                        linear_color_stop(Hsla { l: (p.accent.l + 0.08).min(1.0), ..p.accent }, 0.0),
                                                        linear_color_stop(p.accent, 1.0),
                                                    ))
                                                    .shadow(vec![BoxShadow::new(px(0.), px(0.), Hsla { a: 0.45, ..p.accent }).blur_radius(px(6.0 * z))]);
                                                if p.fx {
                                                    fill.with_animation(("rs-ubar", n.frn), Animation::new(Duration::from_millis(380)), move |el, d| {
                                                        el.w(relative(share * d.clamp(0.0, 1.0)))
                                                    })
                                                    .into_any_element()
                                                } else {
                                                    fill.w(relative(share)).into_any_element()
                                                }
                                            }),
                                    ),
                            )
                            .children(grew)
                            .child(
                                div()
                                    .text_size(px(12.5 * z))
                                    .font_features(tnum())
                                    .text_color(p.text_secondary)
                                    .whitespace_nowrap()
                                    .child(format!("{}  {pct}%", human(n.bytes))),
                            )
                            .child(div().text_size(px(14.0 * z)).text_color(p.text_tertiary).child("›"))
                            .into_any_element(),
                    );
                }
                let mut col = v_flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .gap(px(6.0 * z))
                    .px(px(16.0 * z))
                    .pt(px(10.0 * z))
                    .child(header);
                let none_msg = || {
                    if needle.is_empty() {
                        t("This folder has no subfolders.", "Bu klasörde alt klasör yok.", "Dieser Ordner hat keine Unterordner.", "Esta carpeta no tiene subcarpetas.", "이 폴더에는 하위 폴더가 없어요.")
                    } else {
                        t("No folders here match the filter.", "Burada süzgece uyan klasör yok.", "Kein Ordner hier passt zum Filter.", "Ninguna carpeta de aquí coincide con el filtro.", "여기에 필터와 맞는 폴더가 없어요.")
                    }
                };
                if v.treemap {
                    // the map takes the whole result area under the header; the list stays in the
                    // toggle beside it and the breadcrumb above walks back out
                    if ordered.is_empty() {
                        col = col.child(
                            div()
                                .py(px(4.0 * z))
                                .text_size(px(13.0 * z))
                                .text_color(p.text_secondary)
                                .child(none_msg()),
                        );
                    } else {
                        let vp = window.viewport_size();
                        let map_w = (f32::from(vp.width) - 64.0).max(320.0);
                        let map_h = (f32::from(vp.height) - 430.0).max(200.0);
                        col = col.child(
                            div()
                                .flex_1()
                                .min_h(px(0.0))
                                .w_full()
                                .pb(px(12.0 * z))
                                .child(treemap(u, &ordered, z, p, cx, map_w, map_h, &v.drive.root, v.hover, v.current)),
                        );
                    }
                    col.into_any_element()
                } else {
                    let mut left = v_flex().flex_1().min_w(px(0.0)).min_h(px(0.0)).gap(px(4.0 * z));
                    if ordered.len() > shown {
                        left = left.child(
                            div()
                                .text_size(px(11.5 * z))
                                .text_color(p.text_tertiary)
                                .child(i18n::usage_more(ordered.len() - shown)),
                        );
                    }
                    if rows.is_empty() {
                        left = left.child(
                            div()
                                .py(px(4.0 * z))
                                .text_size(px(13.0 * z))
                                .text_color(p.text_secondary)
                                .child(none_msg()),
                        );
                    } else {
                        left = left.child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h(px(0.0))
                                .w_full()
                                .child(
                                    div()
                                        .id("rs-usage")
                                        .flex_1()
                                        .min_h(px(0.0))
                                        .w_full()
                                        .overflow_y_scroll()
                                        .track_scroll(&self.usage_scroll)
                                        .child(v_flex().w_full().gap(px(4.0)).px(px(3.0)).pr(px(12.0)).pb(px(12.0 * z)).children(rows)),
                                )
                                .child(Scrollbar::vertical(&self.usage_scroll).id("rs-usage-scrollbar").mode(ScrollbarMode::Always)),
                        );
                    }
                    // the folder list keeps the left side; the drive's biggest files and file types
                    // sit beside it so neither is squeezed by the window's height
                    let mut area = h_flex().flex_1().min_h(px(0.0)).w_full().items_stretch().gap(px(10.0 * z)).child(left);
                    if !u.biggest.is_empty() || !u.types.is_empty() {
                        area = area.child(drive_panels(u, z, p, cx, &self.usage_biggest_scroll, &self.usage_types_scroll));
                    }
                    col = col.child(area);
                    col.into_any_element()
                }
                }
            },
        };
        top.child(body).into_any_element()
    }
}

/// A top folder counts as grown when it gained at least this much since the saved scan, so the
/// churn of a log file does not light up every row.
const GROW_MIN: u64 = 1_000_000;

/// Bytes `name` gained since `last` was saved, when it was there then and grew by at least
/// [`GROW_MIN`].
fn growth_since(last: &usage::LastScan, name: &str, now: u64) -> Option<u64> {
    if last.at == 0 {
        return None;
    }
    let before = last.bytes_of(name)?;
    let diff = now.saturating_sub(before);
    (diff >= GROW_MIN).then_some(diff)
}

/// The drive at a glance, under the folder list: the largest files (a click shows one in
/// Explorer) beside the file types taking the most room.
fn drive_panels(u: &usage::Usage, z: f32, p: Palette, cx: &mut Context<Sweep>, biggest_scroll: &ScrollHandle, types_scroll: &ScrollHandle) -> AnyElement {
    let mut files: Vec<AnyElement> = Vec::new();
    for (i, (path, bytes)) in u.biggest.iter().enumerate() {
        let target = path.clone();
        let on = cx.listener(move |_this, _: &ClickEvent, _w, _cx| {
            let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{target}")).spawn();
        });
        files.push(
            h_flex()
                .id(ElementId::Name(format!("rs-biggest-{i}").into()))
                .w_full()
                .items_center()
                .gap(px(8.0 * z))
                .px(px(8.0 * z))
                .py(px(4.0 * z))
                .rounded(px(6.0))
                .bg(p.tile_bg)
                .cursor_pointer()
                .hover(|s| s.bg(p.hover).shadow_xs())
                .on_click(on)
                .child(div().flex_1().min_w(px(0.0)).text_size(px(12.0 * z)).text_color(p.text).whitespace_nowrap().overflow_hidden().child(path.clone()))
                .child(div().text_size(px(12.0 * z)).font_features(tnum()).text_color(p.text_secondary).whitespace_nowrap().child(human(*bytes)))
                .into_any_element(),
        );
    }
    let type_total: u64 = u.types.iter().map(|(_, b)| *b).max().unwrap_or(1).max(1);
    let mut kinds: Vec<AnyElement> = Vec::new();
    for (ext, bytes) in u.types.iter().take(30) {
        let share = (*bytes as f32 / type_total as f32).clamp(0.0, 1.0);
        let label = if ext == usage::NO_EXTENSION {
            t("no extension", "uzantısız", "ohne Endung", "sin extensión", "확장자 없음").to_string()
        } else {
            ext.clone()
        };
        kinds.push(
            v_flex()
                .w_full()
                .gap(px(3.0 * z))
                .px(px(6.0 * z))
                .py(px(4.0 * z))
                .rounded(px(6.0))
                .bg(p.tile_bg)
                .child(
                    h_flex()
                        .w_full()
                        .items_baseline()
                        .gap(px(6.0 * z))
                        .child(div().flex_1().min_w(px(0.0)).text_size(px(12.0 * z)).font_weight(FontWeight::MEDIUM).text_color(p.text).whitespace_nowrap().overflow_hidden().child(label))
                        .child(div().text_size(px(11.5 * z)).font_features(tnum()).text_color(p.text_secondary).whitespace_nowrap().child(human(*bytes))),
                )
                .child(
                    h_flex()
                        .w_full()
                        .h(px(3.0 * z))
                        .rounded(px(2.0))
                        .bg(Hsla { a: 0.08, ..p.text })
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(share))
                                .rounded(px(2.0))
                                .bg(linear_gradient(
                                    90.,
                                    linear_color_stop(Hsla { l: (p.accent.l + 0.08).min(1.0), ..p.accent }, 0.0),
                                    linear_color_stop(p.accent, 1.0),
                                )),
                        ),
                )
                .into_any_element(),
        );
    }
    v_flex()
        .w(relative(0.40))
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .gap(px(8.0 * z))
        .pr(px(3.0 * z))
        .child(
            v_flex()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .gap(px(4.0 * z))
                .child(div().text_size(px(11.5 * z)).text_color(p.text_tertiary).child(t(
                    "Biggest files on the drive",
                    "Sürücüdeki en büyük dosyalar",
                    "Größte Dateien auf dem Laufwerk",
                    "Archivos más grandes de la unidad",
                    "드라이브에서 가장 큰 파일",
                )))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .child(
                            div()
                                .id("rs-usage-biggest")
                                .flex_1()
                                .min_h(px(0.0))
                                .w_full()
                                .overflow_y_scroll()
                                .track_scroll(biggest_scroll)
                                .child(v_flex().w_full().gap(px(4.0)).px(px(3.0)).pr(px(12.0)).children(files)),
                        )
                        .child(Scrollbar::vertical(biggest_scroll).id("rs-usage-biggest-scrollbar").mode(ScrollbarMode::Always)),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .gap(px(4.0 * z))
                .child(div().text_size(px(11.5 * z)).text_color(p.text_tertiary).child(t(
                    "File types",
                    "Dosya türleri",
                    "Dateitypen",
                    "Tipos de archivo",
                    "파일 유형",
                )))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .child(
                            div()
                                .id("rs-usage-types")
                                .flex_1()
                                .min_h(px(0.0))
                                .w_full()
                                .overflow_y_scroll()
                                .track_scroll(types_scroll)
                                .child(v_flex().w_full().gap(px(4.0)).px(px(3.0)).pr(px(12.0)).children(kinds)),
                        )
                        .child(Scrollbar::vertical(types_scroll).id("rs-usage-types-scrollbar").mode(ScrollbarMode::Always)),
                ),
        )
        .into_any_element()
}

// ------------------------------------------------------------------ the treemap ---- //

/// Top-level folders shown in the map; the rest is left to the list.
const TM_TOP: usize = 30;
/// Subfolders nested inside one top-level tile.
const TM_KIDS: usize = 10;

/// A rectangle in the treemap's unit space: the canvas is `aspect` wide and one unit high, so a
/// tile's pixel size is its unit size times the canvas height in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TmRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// The worst aspect ratio of a row of tiles whose areas are given by `sum`, `largest` and
/// `smallest`, if the row is laid along `side`.
fn worst_aspect(sum: f64, largest: f64, smallest: f64, side: f64) -> f64 {
    let s2 = sum * sum;
    let c2 = side * side;
    (c2 * largest / s2).max(s2 / (c2 * smallest))
}

/// Squarified treemap layout (Bruls, Huizing and van Wijk): a row is filled along the shorter
/// side of the free space, taking the next tile while the row's worst aspect ratio improves, so
/// tiles stay as close to square as the weights allow. `weights` must be descending and above
/// zero; the rectangles cover `area` in the input order.
fn squarify(weights: &[f64], area: TmRect) -> Vec<TmRect> {
    let total: f64 = weights.iter().sum();
    if weights.is_empty() || total <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
        return Vec::new();
    }
    let areas: Vec<f64> = weights.iter().map(|w| w.max(1e-9) * area.w * area.h / total).collect();
    let mut out = Vec::with_capacity(weights.len());
    let mut free = area;
    let mut i = 0;
    while i < areas.len() && free.w > 1e-12 && free.h > 1e-12 {
        let side = free.w.min(free.h);
        let (mut sum, mut largest, mut smallest) = (areas[i], areas[i], areas[i]);
        let mut best = worst_aspect(sum, largest, smallest, side);
        let mut end = i + 1;
        while end < areas.len() {
            let a = areas[end];
            let (s2, l2, m2) = (sum + a, largest.max(a), smallest.min(a));
            let aspect = worst_aspect(s2, l2, m2, side);
            if aspect > best {
                break;
            }
            best = aspect;
            sum = s2;
            largest = l2;
            smallest = m2;
            end += 1;
        }
        if free.w >= free.h {
            // a column on the left at full height, split into tiles top to bottom
            let thick = (sum / free.h).min(free.w);
            let mut y = free.y;
            for (n, k) in (i..end).enumerate() {
                let last = n + 1 == end - i;
                let left = free.y + free.h - y;
                let h = if last { left } else { (areas[k] / thick).min(left) };
                out.push(TmRect { x: free.x, y, w: thick, h });
                y += h;
            }
            free.x += thick;
            free.w -= thick;
        } else {
            // a row along the top at full width, split into tiles left to right
            let thick = (sum / free.w).min(free.h);
            let mut x = free.x;
            for (n, k) in (i..end).enumerate() {
                let last = n + 1 == end - i;
                let left = free.x + free.w - x;
                let w = if last { left } else { (areas[k] / thick).min(left) };
                out.push(TmRect { x, y: free.y, w, h: thick });
                x += w;
            }
            free.y += thick;
            free.h -= thick;
        }
        i = end;
    }
    out
}

/// The hue of the i-th largest folder: the accent first, then spread round the wheel a step at a
/// time so neighbouring tiles never read alike.
fn tile_hue(accent: f32, i: usize) -> f32 {
    const STEPS: [f32; 8] = [0.0, 0.13, 0.27, 0.39, 0.52, 0.64, 0.77, 0.89];
    let wheel = (i / STEPS.len()) as f32 * 0.05;
    (accent + STEPS[i % STEPS.len()] + wheel).rem_euclid(1.0)
}

/// The two ends of a tile's gradient: top-left lighter, bottom-right the base tone. Each nesting
/// level steps a little lighter (darker on the light theme) and siblings vary a touch, so a
/// parent still reads as the frame around its children and no two neighbours look alike.
fn tile_fill(hue: f32, dark: bool, depth: usize, variant: usize) -> (Hsla, Hsla) {
    let lift = (variant % 3) as f32 * 0.022;
    let d = depth.min(2) as f32;
    if dark {
        let s = (0.42 + d * 0.03).min(0.60);
        let l = 0.33 + d * 0.075 + lift;
        (
            Hsla { h: hue, s, l: (l + 0.08).min(0.78), a: 1.0 },
            Hsla { h: hue, s: (s * 1.05).min(1.0), l, a: 1.0 },
        )
    } else {
        let s = (0.48 + d * 0.03).min(0.65);
        let l = 0.75 - d * 0.065 - lift;
        (
            Hsla { h: hue, s, l: (l + 0.05).min(0.92), a: 1.0 },
            Hsla { h: hue, s: (s * 1.05).min(1.0), l, a: 1.0 },
        )
    }
}

/// Text on a tile: near white on the dark theme, near black on the light one, whatever the tile's
/// own hue.
fn tile_ink(dark: bool) -> Hsla {
    if dark {
        Hsla { h: 0.0, s: 0.0, l: 1.0, a: 0.95 }
    } else {
        Hsla { h: 0.0, s: 0.0, l: 0.10, a: 0.92 }
    }
}

/// `name` cut to the characters that fit `room_px` at `font_px`, with an ellipsis when it had to
/// be shortened; empty when there is no room for even one letter.
fn fit_name(name: &str, room_px: f32, font_px: f32) -> String {
    if room_px <= 0.0 || font_px <= 0.0 {
        return String::new();
    }
    let max = (room_px / (font_px * 0.52)).floor() as usize;
    let count = name.chars().count();
    if count <= max {
        name.to_string()
    } else if max <= 1 {
        String::new()
    } else {
        let mut s: String = name.chars().take(max - 1).collect();
        s.push('…');
        s
    }
}

/// One tile of the map and, when it has the room, the subfolders inside it: depth 0 is a folder
/// of the open one, deeper levels nest below it until the tiles get too small to read. `hue`
/// stays the family colour of the top-level folder, so a whole branch reads as one.
#[allow(clippy::too_many_arguments)]
fn tm_tile(
    u: &usage::Usage,
    id: usize,
    r: TmRect,
    depth: usize,
    hue: f32,
    variant: usize,
    aspect: f64,
    ppu: f64,
    z: f32,
    p: Palette,
    out: &mut Vec<AnyElement>,
    drawn: &mut Vec<(usize, TmRect)>,
    cx: &mut Context<Sweep>,
) {
    let n = u.node(id);
    let w_t = (r.w * ppu) as f32;
    let h_t = (r.h * ppu) as f32;
    let (min_w, min_h) = if depth == 0 { (8.0, 8.0) } else { (16.0, 14.0) };
    if w_t < min_w * z || h_t < min_h * z {
        return;
    }
    let ink = tile_ink(p.dark);
    let on = cx.listener(move |this, _: &ClickEvent, _w, cx| {
        if let Some(v) = this.usage.as_mut() {
            v.current = id;
            v.hover = None;
        }
        cx.notify();
    });
    let on_hover = cx.listener(move |this, hovered: &bool, _w, cx| {
        if let Some(v) = this.usage.as_mut() {
            let next = if *hovered {
                Some(id)
            } else if v.hover == Some(id) {
                None
            } else {
                v.hover
            };
            if v.hover != next {
                v.hover = next;
                cx.notify();
            }
        }
    });
    // subfolders worth drawing inside: at least half a percent of this folder, the biggest few
    const NEST: [(f32, f32); 2] = [(120.0, 84.0), (96.0, 64.0)];
    let mut kids: Vec<usize> = Vec::new();
    if depth < NEST.len() && w_t >= NEST[depth].0 * z && h_t >= NEST[depth].1 * z {
        kids = u.children(id).to_vec();
        kids.sort_by_key(|&x| std::cmp::Reverse(u.node(x).bytes));
        kids.retain(|&k| u.node(k).bytes * 200 >= n.bytes.max(1));
        kids.truncate(TM_KIDS);
    }
    let nesting = !kids.is_empty();
    // small tiles get a small radius, so they stay rectangles instead of turning into pills
    let radius = (if depth == 0 { 7.0 } else { 5.0 } * z).min(w_t.min(h_t) * 0.22).max(1.5);
    let (top, bottom) = tile_fill(hue, p.dark, depth, variant);
    let font = if depth == 0 { 12.5 } else { 11.0 } * z;
    let show_name = w_t >= (if depth == 0 { 44.0 } else { 54.0 }) * z && h_t >= 20.0 * z;
    // a tile with children drawn inside gives the header room only for its name; the size
    // would sit under the children's own first row
    let show_size = !nesting && w_t >= 76.0 * z && h_t >= 42.0 * z && show_name;
    let name = if show_name { fit_name(&n.name, w_t - 14.0 * z, font) } else { String::new() };
    let mut body = v_flex()
        .size_full()
        .rounded(px(radius))
        .overflow_hidden()
        .bg(linear_gradient(140., linear_color_stop(top, 0.0), linear_color_stop(bottom, 1.0)))
        .border_1()
        .border_color(Hsla { a: 0.12, ..p.text })
        .hover(|s| s.border_color(Hsla { a: 0.9, ..p.accent }));
    if !name.is_empty() {
        body = body.child(
            v_flex()
                .px(px(7.0 * z))
                .pt(px(5.0 * z))
                .gap(px(1.0 * z))
                .child(
                    div()
                        .text_size(px(font))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(name),
                )
                .when(show_size, |d| {
                    d.child(
                        div()
                            .text_size(px(10.5 * z))
                            .font_features(tnum())
                            .text_color(Hsla { a: 0.80, ..ink })
                            .whitespace_nowrap()
                            .child(human(n.bytes)),
                    )
                }),
        );
    }
    out.push(
        div()
            .id(ElementId::Name(format!("rs-tm-{id}").into()))
            .absolute()
            .left(relative((r.x / aspect) as f32))
            .top(relative(r.y as f32))
            .w(relative((r.w / aspect) as f32))
            .h(relative(r.h as f32))
            .p(px((if depth == 0 { 1.5 } else { 1.0 }) * z))
            .cursor_pointer()
            .on_click(on)
            .on_hover(on_hover)
            .child(body)
            .into_any_element(),
    );
    drawn.push((id, r));
    if !nesting {
        return;
    }
    // the header keeps the tile's own name clear of the children drawn over it: padding above,
    // one line of text at the font's line height, and air below
    let gap = (1.5 * z) as f64 / ppu;
    let head_px = if show_name { 5.0 * z + font * 1.65 + 4.0 * z } else { 4.0 * z };
    let head = head_px as f64 / ppu;
    let inner = TmRect {
        x: r.x + gap,
        y: r.y + gap + head,
        w: (r.w - 2.0 * gap).max(0.0),
        h: (r.h - 2.0 * gap - head).max(0.0),
    };
    if inner.w <= 0.0 || inner.h <= 0.0 {
        return;
    }
    let kw: Vec<f64> = kids.iter().map(|&k| u.node(k).bytes.max(1) as f64).collect();
    let krects = squarify(&kw, inner);
    for (j, (&k, &kr)) in kids.iter().zip(krects.iter()).enumerate() {
        tm_tile(u, k, kr, depth + 1, hue, variant + 1 + j, aspect, ppu, z, p, out, drawn, cx);
    }
}

/// The treemap of the folders under the open one: squarified tiles sized by bytes and coloured
/// by rank, with subfolders nested inside their parent as deep as they stay readable; a click
/// walks into a folder and the breadcrumb walks back out. `w_px` and `h_px` are the map's size on
/// screen, used both for the layout's proportions and to decide what fits inside a tile.
#[allow(clippy::too_many_arguments)]
fn treemap(
    u: &usage::Usage,
    list: &[usize],
    z: f32,
    p: Palette,
    cx: &mut Context<Sweep>,
    w_px: f32,
    h_px: f32,
    root: &std::path::Path,
    hover: Option<usize>,
    cur: usize,
) -> AnyElement {
    let mut ids: Vec<usize> = list.to_vec();
    ids.sort_by(|a, b| u.node(*b).bytes.cmp(&u.node(*a).bytes).then_with(|| u.node(*a).name.cmp(&u.node(*b).name)));
    ids.truncate(TM_TOP);
    let aspect = (w_px / h_px.max(1.0)).clamp(1.2, 6.0) as f64;
    let ppu = h_px.max(1.0) as f64; // pixels per unit: the canvas is one unit high
    let canvas = TmRect { x: 0.0, y: 0.0, w: aspect, h: 1.0 };
    let weights: Vec<f64> = ids.iter().map(|&c| u.node(c).bytes.max(1) as f64).collect();
    let rects = squarify(&weights, canvas);
    let mut tiles: Vec<AnyElement> = Vec::new();
    let mut drawn: Vec<(usize, TmRect)> = Vec::new();
    for (i, (&c, &r)) in ids.iter().zip(rects.iter()).enumerate() {
        tm_tile(u, c, r, 0, tile_hue(p.accent.h, i), 0, aspect, ppu, z, p, &mut tiles, &mut drawn, cx);
    }
    // the tooltip for the tile under the pointer: its full path and its share of its parent,
    // kept inside the map's box so the clipped corners never cut it
    let tip = hover.and_then(|h| drawn.iter().find(|(id, _)| *id == h).map(|&(_, r)| (h, r))).map(|(h, r)| {
        let n = u.node(h);
        let parent = if n.parent == usize::MAX { h } else { n.parent };
        let share = n.bytes as f64 * 100.0 / u.node(parent).bytes.max(1) as f64;
        let path = folder_path(u, h, root);
        let (bg, fg, sub) = if p.dark {
            (Hsla { h: 0.0, s: 0.0, l: 0.09, a: 0.97 }, Hsla { h: 0.0, s: 0.0, l: 1.0, a: 0.96 }, Hsla { a: 0.70, ..p.text })
        } else {
            (Hsla { h: 0.0, s: 0.0, l: 0.99, a: 0.98 }, Hsla { h: 0.0, s: 0.0, l: 0.10, a: 0.95 }, p.text_secondary)
        };
        let max_left = ((w_px - 356.0) / w_px.max(1.0)).max(0.0);
        let max_top = ((h_px - 66.0) / h_px.max(1.0)).max(0.0);
        let left = ((r.x / aspect) as f32).clamp(0.0, max_left);
        let top = ((r.y + 0.012) as f32).clamp(0.0, max_top);
        div()
            .absolute()
            .left(relative(left))
            .top(relative(top))
            .max_w(px(340.0 * z))
            .px(px(8.0 * z))
            .py(px(6.0 * z))
            .rounded(px(7.0 * z))
            .bg(bg)
            .border_1()
            .border_color(Hsla { a: 0.45, ..p.accent })
            .when(p.glow, |d| {
                d.shadow(vec![BoxShadow::new(px(0.0), px(4.0 * z), Hsla { a: 0.45, ..p.text }).blur_radius(px(12.0 * z))])
            })
            .child(
                v_flex()
                    .gap(px(2.0 * z))
                    .child(div().text_size(px(11.5 * z)).text_color(fg).whitespace_normal().child(path))
                    .child(
                        div()
                            .text_size(px(10.5 * z))
                            .font_features(tnum())
                            .text_color(sub)
                            .child(format!("{} · {:.1}%", human(n.bytes), share)),
                    ),
            )
            .into_any_element()
    });
    let mut map = div()
        .id("rs-treemap")
        .relative()
        .size_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .rounded(px(10.0 * z))
        .overflow_hidden()
        .bg(Hsla { a: if p.dark { 0.30 } else { 0.06 }, ..p.text })
        .children(tiles);
    if let Some(t) = tip {
        map = map.child(t);
    }
    // a tile click walks into its folder and the new map grows out from a slightly smaller box
    // into place, so the step reads as a zoom into what was clicked
    if p.fx {
        div()
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .with_animation(
                ElementId::Name(format!("rs-tm-zoom-{cur}").into()),
                Animation::new(Duration::from_millis(190)).with_easing(ease_out_quint()),
                move |el, d| {
                    let t = d.clamp(0.0, 1.0);
                    let inset = (1.0 - t) * 22.0 * z;
                    el.px(px(inset)).py(px(inset)).opacity(t)
                },
            )
            .child(map)
            .into_any_element()
    } else {
        div().size_full().min_w(px(0.0)).min_h(px(0.0)).child(map).into_any_element()
    }
}

/// The full path of a folder in the tree: the drive root, then each name down to it.
fn folder_path(u: &usage::Usage, id: usize, root: &std::path::Path) -> String {
    let mut out = root.to_string_lossy().replace('/', "\\");
    while out.ends_with('\\') {
        out.pop();
    }
    for &k in u.chain(id).iter().skip(1) {
        out.push('\\');
        out.push_str(&u.node(k).name);
    }
    out
}

// ------------------------------------------------------------------ the drive ring ----

/// The ring's diameter and band width at 100% text, and how long it takes to fill when the page
/// opens.
const RING_PX: f32 = 88.0;
const RING_STROKE: f32 = 9.0;
const RING_MS: u64 = 700;

/// A drive as a ring instrument: its letter in the middle of the ring, the ring filled to the
/// share of the drive in use, and `used / total` under it. Clicking it reads the drive.
fn drive_tile(
    drive: &usage::Drive,
    selected: bool,
    scanning: bool,
    z: f32,
    p: Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let used = drive.total.saturating_sub(drive.free);
    let share = if drive.total > 0 { (used as f32 / drive.total as f32).clamp(0.0, 1.0) } else { 0.0 };
    let pct = (share * 100.0).round() as u32;
    let size = RING_PX * z;
    let accent = p.accent;
    let track = Hsla { a: if p.dark { 0.12 } else { 0.10 }, ..p.text };
    let halo = Hsla { a: if selected { 0.22 } else { 0.11 }, ..p.accent };
    // the ring sweeps up to where the drive stands when the page opens; with effects off it is
    // simply there
    let disc: AnyElement = if p.fx {
        div()
            .absolute()
            .inset_0()
            .with_animation(
                ElementId::Name(format!("rs-ring-{}", drive.name).into()),
                Animation::new(Duration::from_millis(RING_MS)).with_easing(ease_out_quint()),
                move |el, d| {
                    let done = d.clamp(0.0, 1.0);
                    el.child(
                        canvas(|_, _, _| {}, move |bounds, _, window, _| paint_ring(bounds, window, share * done, z, accent, track, halo))
                            .size_full(),
                    )
                },
            )
            .into_any_element()
    } else {
        div()
            .absolute()
            .inset_0()
            .child(
                canvas(|_, _, _| {}, move |bounds, _, window, _| paint_ring(bounds, window, share, z, accent, track, halo))
                    .size_full(),
            )
            .into_any_element()
    };
    let ring = div()
        .relative()
        .w(px(size))
        .h(px(size))
        .flex()
        .items_center()
        .justify_center()
        .child(disc)
        .child(
            v_flex()
                .items_center()
                .child(
                    div()
                        .text_size(px(20.0 * z))
                        .font_weight(FontWeight::BOLD)
                        .font_features(tnum())
                        .text_color(p.text)
                        .child(drive.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(9.5 * z))
                        .font_features(tnum())
                        .text_color(if scanning { p.accent } else { p.text_secondary })
                        .child(format!("{pct}%")),
                ),
        );
    v_flex()
        .id(ElementId::Name(format!("rs-drive-{}", drive.name).into()))
        .flex_1()
        .min_w(px(0.0))
        .items_center()
        .gap(px(5.0 * z))
        .px(px(8.0 * z))
        .py(px(10.0 * z))
        .rounded(px(11.0))
        .bg(if selected { Hsla { a: 0.13, ..p.accent } } else { p.tile_bg })
        .border_1()
        .border_color(if selected { Hsla { a: 0.62, ..p.accent } } else { p.border })
        .when(selected && p.glow, |d| {
            d.shadow(vec![
                BoxShadow::new(px(0.), px(1.0), hsla(0., 0., 0., 0.25)),
                BoxShadow::new(px(0.), px(3.0 * z), Hsla { a: 0.32, ..p.accent }).blur_radius(px(14.0 * z)),
            ])
        })
        .cursor_pointer()
        .hover(|s| s.border_color(Hsla { a: 0.55, ..p.accent }).shadow_xs())
        .active(|s| s.opacity(0.9))
        .on_click(on_click)
        .child(ring)
        .child(
            h_flex()
                .items_baseline()
                .text_size(px(12.0 * z))
                .font_features(tnum())
                .whitespace_nowrap()
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(human(used)))
                .child(div().text_color(p.text_tertiary).child("\u{a0}/\u{a0}"))
                .child(div().text_color(p.text_secondary).child(human(drive.total))),
        )
        .into_any_element()
}

/// Paints drive ring `share` of the way round: the whole circle in the quiet track colour, then
/// the lit part in the accent from the top, round ends and a soft halo around it.
fn paint_ring(bounds: Bounds<Pixels>, window: &mut Window, share: f32, z: f32, accent: Hsla, track: Hsla, halo: Hsla) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let c = (f32::from(bounds.origin.x) + w / 2.0, f32::from(bounds.origin.y) + h / 2.0);
    let stroke = RING_STROKE * z;
    let r = ((w.min(h) - stroke) / 2.0).max(1.0);
    if let Some(path) = ring_fill(&ring_band(c, r + stroke / 2.0, r - stroke / 2.0, 0.0, TAU)) {
        window.paint_path(path, track);
    }
    let share = share.clamp(0.0, 1.0);
    if share <= 0.0 {
        return;
    }
    let a0 = -PI / 2.0;
    let a1 = a0 + share * TAU;
    if let Some(path) = ring_fill(&ring_band(c, r + stroke / 2.0 + 3.5 * z, r - stroke / 2.0 - 1.5 * z, a0, a1)) {
        window.paint_path(path, halo);
    }
    if let Some(path) = ring_fill(&ring_band(c, r + stroke / 2.0, r - stroke / 2.0, a0, a1)) {
        window.paint_path(path, accent);
    }
    for a in [a0, a1] {
        if let Some(path) = ring_fill(&ring_disc((c.0 + a.cos() * r, c.1 + a.sin() * r), stroke / 2.0)) {
            window.paint_path(path, accent);
        }
    }
}

fn ring_fill(pts: &[Point<Pixels>]) -> Option<Path> {
    let mut b = PathBuilder::fill();
    b.add_polygon(pts, true);
    b.build().ok()
}

/// Points along the circle of radius `r` around `c` from angle `a0` to `a1`.
fn ring_arc(c: (f32, f32), r: f32, a0: f32, a1: f32, out: &mut Vec<Point<Pixels>>) {
    let steps = (((a1 - a0).abs() * r) / 3.0).ceil().max(2.0) as usize;
    for k in 0..=steps {
        let a = a0 + (a1 - a0) * k as f32 / steps as f32;
        out.push(point(px(c.0 + a.cos() * r), px(c.1 + a.sin() * r)));
    }
}

/// A band of a ring between two radii, from angle `a0` to `a1`.
fn ring_band(c: (f32, f32), r_out: f32, r_in: f32, a0: f32, a1: f32) -> Vec<Point<Pixels>> {
    let mut pts = Vec::new();
    ring_arc(c, r_out, a0, a1, &mut pts);
    ring_arc(c, r_in, a1, a0, &mut pts);
    pts
}

fn ring_disc(c: (f32, f32), r: f32) -> Vec<Point<Pixels>> {
    let mut pts = Vec::new();
    ring_arc(c, r, 0.0, TAU, &mut pts);
    pts
}

/// A fast-scan tree is only trusted when it looks like the drive: a real tree whose total is in
/// the right order against the drive's used space.
fn plausible(drive: &usage::Drive, tree: &usage::Usage) -> bool {
    if tree.nodes.len() < 2 || !tree.complete {
        return false;
    }
    let used = drive.total.saturating_sub(drive.free);
    if used == 0 {
        return true;
    }
    let bytes = tree.root().bytes;
    bytes <= used.saturating_add(used / 5) && bytes >= used / 2
}

/// Asks Windows for administrator permission (a UAC prompt) and runs `rustysweep --usage-mft`
/// raised, which reads the volume's file table and writes the tree to a file the window made
/// and reads back. The window creates that file itself and holds it open without delete sharing,
/// so no other program of the account can put a link in its place; the raised helper refuses
/// anything that is not an ordinary file. `None` when the person says no, the helper fails, or
/// it is not Windows; the caller then walks normally. Nothing but reading happens to the drive;
/// the one file written is ours.
#[cfg(windows)]
pub(in crate::app) fn elevated_usage(root: &std::path::Path, budget: std::time::Duration) -> Option<usage::Usage> {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher as _, Hasher as _};
    use std::io::{Read as _, Seek as _};
    use std::os::windows::ffi::OsStrExt as _;
    use std::os::windows::fs::OpenOptionsExt as _;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let exe = std::env::current_exe().ok()?;
    let tag = RandomState::new().build_hasher().finish();
    let out = std::env::temp_dir().join(format!("rustysweep-mft-{}-{}-{tag:016x}.bin", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&out)
        .ok()?;
    let tree = (|| -> Option<usage::Usage> {
        let verb: Vec<u16> = "runas\0".encode_utf16().collect();
        let exe_w: Vec<u16> = exe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let params: Vec<u16> = format!("--usage-mft \"{}\" \"{}\" --budget {}", root.display(), out.display(), budget.as_secs())
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = exe_w.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_HIDE;
        let ok = unsafe { ShellExecuteExW(&mut info) };
        if ok == 0 || info.hProcess.is_null() {
            return None;
        }
        unsafe {
            WaitForSingleObject(info.hProcess, INFINITE);
            let mut code = 1u32;
            GetExitCodeProcess(info.hProcess, &mut code);
            CloseHandle(info.hProcess);
            if code != 0 {
                return None;
            }
        }
        let mut bytes = Vec::new();
        let mut reader = &file;
        reader.seek(std::io::SeekFrom::Start(0)).ok()?;
        reader.read_to_end(&mut bytes).ok()?;
        usage::decode_tree(&bytes)
    })();
    drop(file);
    let _ = std::fs::remove_file(&out);
    tree
}

#[cfg(not(windows))]
pub(in crate::app) fn elevated_usage(_root: &std::path::Path, _budget: std::time::Duration) -> Option<usage::Usage> {
    None
}

#[cfg(test)]
mod tests {
    // explicitly, not `super::*`: the page imports gpui's own `test` macro, which would shadow
    // the built-in attribute and recurse while expanding it
    use super::{TmRect, fit_name, squarify, tile_hue};

    const EPS: f64 = 1e-4;

    fn area(r: &TmRect) -> f64 {
        r.w * r.h
    }

    #[test]
    fn squarify_covers_the_map_in_order_with_proportional_areas() {
        let weights = [0.42, 0.21, 0.13, 0.08, 0.06, 0.05, 0.03, 0.02];
        let canvas = TmRect { x: 0.0, y: 0.0, w: 4.0, h: 1.0 };
        let rects = squarify(&weights, canvas);
        assert_eq!(rects.len(), weights.len());
        let total: f64 = weights.iter().sum();
        for (w, r) in weights.iter().zip(&rects) {
            let want = w / total * canvas.w * canvas.h;
            assert!((area(r) - want).abs() < 1e-3, "tile area {} vs {want}", area(r));
            assert!(r.x >= -EPS && r.y >= -EPS, "inside the canvas: {r:?}");
            assert!(r.x + r.w <= canvas.w + EPS && r.y + r.h <= canvas.h + EPS, "inside the canvas: {r:?}");
        }
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                let ox = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                let oy = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
                assert!(ox <= EPS || oy <= EPS, "two tiles overlap: {a:?} and {b:?}");
            }
        }
        // the map is filled to its far corner
        let far_x = rects.iter().map(|r| r.x + r.w).fold(0.0f64, f64::max);
        let far_y = rects.iter().map(|r| r.y + r.h).fold(0.0f64, f64::max);
        assert!((far_x - canvas.w).abs() < EPS && (far_y - canvas.h).abs() < EPS);
    }

    #[test]
    fn squarify_keeps_tiles_from_turning_into_slivers() {
        let weights = [0.5, 0.25, 0.12, 0.07, 0.04, 0.02];
        let canvas = TmRect { x: 0.0, y: 0.0, w: 3.0, h: 1.0 };
        for (w, r) in weights.iter().zip(&squarify(&weights, canvas)) {
            let aspect = r.w.max(r.h) / r.w.min(r.h);
            assert!(aspect <= 12.0, "tile of {w} is a sliver: {r:?}");
        }
    }

    #[test]
    fn one_folder_fills_the_whole_map_and_nothing_fills_an_empty_one() {
        let canvas = TmRect { x: 1.0, y: 2.0, w: 3.0, h: 1.0 };
        let one = squarify(&[7.0], canvas);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0], canvas);
        assert!(squarify(&[], canvas).is_empty());
        assert!(squarify(&[0.0, 0.0], canvas).is_empty());
    }

    #[test]
    fn tiles_get_their_own_hues_and_long_names_are_cut_to_the_room() {
        let a = tile_hue(0.48, 0);
        assert!((a - 0.48).abs() < 1e-6, "the biggest folder wears the accent");
        let hues: Vec<f32> = (0..8).map(|i| tile_hue(0.48, i)).collect();
        for (i, h) in hues.iter().enumerate() {
            for g in &hues[i + 1..] {
                assert!((h - g).abs() > 0.05, "two of the first eight hues sit too close: {hues:?}");
            }
        }
        assert!((0.0..1.0).contains(&tile_hue(0.48, 25)));

        assert_eq!(fit_name("Users", 200.0, 12.5), "Users");
        assert_eq!(fit_name("Program Files (x86)", 60.0, 12.5), "Program …");
        assert_eq!(fit_name("Windows", 0.0, 12.5), "");
    }
}