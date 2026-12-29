//! The Usage page: folder sizes on each fixed drive from one read-only walk, largest first. A
//! folder opens on click because the whole tree is already in memory; nothing here deletes.

use std::f32::consts::{PI, TAU};

use crate::app::*;

/// How long one drive walk may run before it stops and says so.
const USAGE_BUDGET: Duration = Duration::from_secs(600);
/// Rows shown for one folder; anything smaller is folded into one line.
const USAGE_ROWS: usize = 200;

impl Sweep {
    /// Starts a read-only walk of `drive`, replacing whatever the Usage page showed before. An
    /// older walk that is still finishing can no longer write its result into the new view.
    pub(in crate::app) fn scan_usage(&mut self, drive: usage::Drive, cx: &mut Context<Self>) {
        self.usage_id += 1;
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
    /// whose name contains it. Click it to type; Esc or the × clears it.
    fn usage_filter_box(&self, z: f32, cx: &mut Context<Self>, window: &Window) -> AnyElement {
        let p = self.p;
        let text = self.usage.as_ref().map(|v| v.filter.clone()).unwrap_or_default();
        let focused = self.usage_filter_focus.is_focused(window);
        let on_focus = cx.listener(|this, _: &ClickEvent, window, cx| {
            window.focus(&this.usage_filter_focus, cx);
            cx.notify();
        });
        let on_key = cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
            let Some(v) = this.usage.as_mut() else { return };
            let key = ev.keystroke.key.as_str();
            if key == "backspace" {
                v.filter.pop();
            } else if key == "escape" {
                v.filter.clear();
            } else if let Some(ch) = ev.keystroke.key_char.as_deref() {
                let m = &ev.keystroke.modifiers;
                if ch.is_empty() || m.control || m.platform || m.function {
                    return;
                }
                v.filter.push_str(ch);
            } else {
                return;
            }
            cx.notify();
        });
        let clear = cx.listener(|this, _: &ClickEvent, _w, cx| {
            if let Some(v) = this.usage.as_mut() {
                v.filter.clear();
            }
            cx.notify();
        });
        let placeholder = t("Filter folders", "Klasör süz", "Ordner filtern", "Filtrar carpetas", "폴더 필터");
        h_flex()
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
            })
            .into_any_element()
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
                                .id("rs-usage-live")
                                .flex_1()
                                .min_h(px(0.0))
                                .overflow_y_scroll()
                                .child(v_flex().w_full().gap(px(4.0)).px(px(3.0)).pb(px(16.0 * z)).children(rows)),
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
                let mut rows: Vec<AnyElement> = Vec::new();
                if v.treemap {
                    let boxes: Vec<usize> = ordered.iter().copied().take(40).collect();
                    rows.push(treemap(u, &boxes, 0, z, p, cx));
                }
                for &c in &ordered[..shown] {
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
                        if let Some(v) = this.usage.as_mut() {
                            v.current = c;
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
                    let none = if needle.is_empty() {
                        t("This folder has no subfolders.", "Bu klasörde alt klasör yok.", "Dieser Ordner hat keine Unterordner.", "Esta carpeta no tiene subcarpetas.", "이 폴더에는 하위 폴더가 없어요.")
                    } else {
                        t("No folders here match the filter.", "Burada süzgece uyan klasör yok.", "Kein Ordner hier passt zum Filter.", "Ninguna carpeta de aquí coincide con el filtro.", "여기에 필터와 맞는 폴더가 없어요.")
                    };
                    left = left.child(
                        div()
                            .py(px(4.0 * z))
                            .text_size(px(13.0 * z))
                            .text_color(p.text_secondary)
                            .child(none),
                    );
                } else {
                    left = left.child(
                        div()
                            .id("rs-usage")
                            .flex_1()
                            .min_h(px(0.0))
                            .overflow_y_scroll()
                            .child(v_flex().w_full().gap(px(4.0)).px(px(3.0)).pb(px(12.0 * z)).children(rows)),
                    );
                }
                // the folder list keeps the left side; the drive's biggest files and file types
                // sit beside it so neither is squeezed by the window's height
                let mut area = h_flex().flex_1().min_h(px(0.0)).w_full().items_stretch().gap(px(10.0 * z)).child(left);
                if !u.biggest.is_empty() || !u.types.is_empty() {
                    area = area.child(drive_panels(u, z, p, cx));
                }
                col = col.child(area);
                col.into_any_element()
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
fn drive_panels(u: &usage::Usage, z: f32, p: Palette, cx: &mut Context<Sweep>) -> AnyElement {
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
                        .id("rs-usage-biggest")
                        .flex_1()
                        .min_h(px(0.0))
                        .overflow_y_scroll()
                        .child(v_flex().w_full().gap(px(4.0)).px(px(3.0)).children(files)),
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
                        .id("rs-usage-types")
                        .flex_1()
                        .min_h(px(0.0))
                        .overflow_y_scroll()
                        .child(v_flex().w_full().gap(px(4.0)).px(px(3.0)).children(kinds)),
                ),
        )
        .into_any_element()
}

/// A slice-and-dice treemap of folders: each tile's area follows its bytes, two levels deep,
/// alternating rows and columns; clicking a tile opens that folder in the list.
fn treemap(u: &usage::Usage, list: &[usize], depth: u8, z: f32, p: Palette, cx: &mut Context<Sweep>) -> AnyElement {
    let total: u64 = list.iter().map(|&c| u.node(c).bytes.max(1)).sum::<u64>().max(1);
    let horizontal = depth % 2 == 0;
    let mut cont = if horizontal { h_flex() } else { v_flex() };
    cont = cont.w_full().h_full();
    if depth >= 2 || list.len() <= 1 || total == 0 {
        if let Some(&c) = list.first() {
            let n = u.node(c);
            let share = (n.bytes as f32 / total as f32).clamp(0.0, 1.0);
            let alpha = 0.16 + 0.45 * (n.bytes as f32 / u.node(list[0]).bytes.max(1) as f32).min(1.0);
            let _ = share;
            let on = cx.listener(move |this, _: &ClickEvent, _w, cx| {
                if let Some(v) = this.usage.as_mut() {
                    v.current = c;
                    v.treemap = false;
                }
                cx.notify();
            });
            let label = if n.name.is_empty() { n.name.clone() } else { n.name.chars().take(18).collect::<String>() };
            return h_flex()
                .id(ElementId::Name(format!("rs-tm-{c}").into()))
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .p(px(4.0 * z))
                .items_end()
                .cursor_pointer()
                .bg(Hsla { a: alpha, ..p.accent })
                .border_1()
                .border_color(Hsla { a: 0.25, ..p.border_strong })
                .hover(|s| s.border_color(p.accent))
                .on_click(on)
                .child(div().text_size(px(10.0 * z)).text_color(p.text).overflow_hidden().whitespace_nowrap().child(label))
                .into_any_element();
        }
        return div().into_any_element();
    }
    // split into two halves around half the weight so tiles keep close to proportional area
    let mut acc = 0u64;
    let mut cut = 1usize;
    for (i, &c) in list.iter().enumerate() {
        acc += u.node(c).bytes.max(1);
        if acc >= total / 2 && i + 1 < list.len() {
            cut = i + 1;
            break;
        }
    }
    for part in [&list[..cut], &list[cut..]] {
        if part.is_empty() {
            continue;
        }
        let w: u64 = part.iter().map(|&c| u.node(c).bytes.max(1)).sum();
        let share = (w as f32 / total as f32).clamp(0.02, 1.0);
        let child = treemap(u, part, depth + 1, z, p, cx);
        cont = if horizontal {
            cont.child(div().h_full().w(relative(share)).min_w(px(0.0)).min_h(px(0.0)).child(child))
        } else {
            cont.child(div().w_full().h(relative(share)).min_w(px(0.0)).min_h(px(0.0)).child(child))
        };
    }
    div().w_full().h(px(220.0 * z)).rounded(px(8.0)).overflow_hidden().border_1().border_color(p.border).child(cont).into_any_element()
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
/// raised, which reads the volume's file table and writes the tree to a temp file this reads
/// back. `None` when the person says no, the helper fails, or it is not Windows; the caller
/// then walks normally. Nothing but reading happens to the drive; the one file written is ours.
#[cfg(windows)]
fn elevated_usage(root: &std::path::Path, budget: std::time::Duration) -> Option<usage::Usage> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let exe = std::env::current_exe().ok()?;
    let out = std::env::temp_dir()
        .join(format!("rustysweep-mft-{}-{}.bin", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_file(&out);
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let file: Vec<u16> = exe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let params: Vec<u16> = format!("--usage-mft \"{}\" \"{}\" --budget {}", root.display(), out.display(), budget.as_secs())
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_HIDE;
    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok == 0 || info.hProcess.is_null() {
        let _ = std::fs::remove_file(&out);
        return None;
    }
    unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        if code != 0 {
            let _ = std::fs::remove_file(&out);
            return None;
        }
    }
    let tree = usage::read_tree(&out);
    let _ = std::fs::remove_file(&out);
    tree
}

#[cfg(not(windows))]
fn elevated_usage(_root: &std::path::Path, _budget: std::time::Duration) -> Option<usage::Usage> {
    None
}
