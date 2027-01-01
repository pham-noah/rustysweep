//! The Large files page: the biggest files in the user's own folder, read-only.

use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};

use crate::app::*;

impl Sweep {
    /// The Large files page: the biggest files in the user's own folder, read-only. One card:
    /// header, then the list filling the rest of the window.
    pub(in crate::app) fn large_page(&self, z: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let on_again = cx.listener(|this, _: &ClickEvent, _w, cx| this.scan_large(cx));
        let mut card = v_flex()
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
        card = card.child(
            h_flex()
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
                        .child(
                            div()
                                .text_size(px(18.0 * z))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(t("Large files", "Büyük dosyalar", "Große Dateien", "Archivos grandes", "큰 파일")),
                        )
                        .child(
                            div()
                                .text_size(px(11.5 * z))
                                .text_color(p.text_secondary)
                                .child(t(
                                    "Files over 50 MB. Nothing here is deleted.",
                                    "50 MB üzeri dosyalar. Burada hiçbir şey silinmez.",
                                    "Dateien über 50 MB. Hier wird nichts gelöscht.",
                                    "Archivos de más de 50 MB. Aquí no se borra nada.",
                                    "50MB 넘는 파일. 여기서는 아무것도 삭제하지 않아요.",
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
        let msg_box = |msg: String| -> AnyElement {
            v_flex()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .px(px(16.0 * z))
                .py(px(12.0 * z))
                .gap(px(8.0 * z))
                .child(div().text_size(px(13.0 * z)).text_color(p.text_secondary).child(msg))
                .into_any_element()
        };
        let body: AnyElement = match &self.large {
            None => {
                // the step, the folders read so far, and rows shaped like the list to come
                let folders = self.large_folders.load(Ordering::Relaxed);
                let mut box_ = v_flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .px(px(16.0 * z))
                    .py(px(12.0 * z))
                    .gap(px(8.0 * z))
                    .child(
                        div()
                            .text_size(px(13.0 * z))
                            .text_color(p.text_secondary)
                            .child(t("Looking for large files…", "Büyük dosyalar aranıyor…", "Große Dateien werden gesucht…", "Buscando archivos grandes…", "큰 파일을 찾고 있어요…")),
                    );
                if folders > 0 {
                    box_ = box_.child(
                        div()
                            .text_size(px(11.5 * z))
                            .font_features(tnum())
                            .text_color(p.text_tertiary)
                            .child(i18n::scanning_folders(folders)),
                    );
                }
                box_.child(v_flex().w_full().gap(px(4.0)).children(skeleton_rows(p, z, 6))).into_any_element()
            }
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
                msg_box(msg.to_string())
            }
            Some(r) => {
                let mut head = h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.0 * z))
                    .px(px(16.0 * z))
                    .pb(px(6.0 * z))
                    .child(
                        div()
                            .text_size(px(11.5 * z))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_secondary)
                            .child(t("Biggest files", "En büyük dosyalar", "Größte Dateien", "Archivos más grandes", "가장 큰 파일")),
                    )
                    .child(div().flex_1());
                if r.partial {
                    head = head.child(
                        div()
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
                let mut rows: Vec<AnyElement> = Vec::new();
                for (idx, lf) in r.files.iter().enumerate() {
                    let name = lf.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let folder = lf.path.parent().map(|d| d.display().to_string()).unwrap_or_default();
                    rows.push(stagger(p, idx, 
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap(px(8.0 * z))
                            .px(px(8.0 * z))
                            .py(px(4.0 * z))
                            .min_h(px(32.0 * z))
                            .rounded(px(6.0))
                            .bg(p.tile_bg)
                            .hover(|s| s.bg(p.hover).shadow_xs())
                            .child(
                                div()
                                    .w(px(20.0 * z))
                                    .font_features(tnum())
                                    .text_size(px(10.5 * z))
                                    .text_color(Hsla { a: 0.65, ..p.accent })
                                    .child(format!("{:02}", idx + 1)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(1.0))
                                    .child(div().text_size(px(12.5 * z)).text_color(p.text).whitespace_nowrap().overflow_hidden().child(name))
                                    .child(div().text_size(px(10.5 * z)).text_color(p.text_tertiary).whitespace_nowrap().overflow_hidden().child(folder)),
                            )
                            .child(
                                div()
                                    .w(px(78.0 * z))
                                    .flex()
                                    .justify_end()
                                    .text_size(px(12.0 * z))
                                    .font_features(tnum())
                                    .text_color(p.text_secondary)
                                    .whitespace_nowrap()
                                    .child(human(lf.bytes)),
                            )
                            ));
                }
                v_flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .child(head)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h(px(0.0))
                            .w_full()
                            .child(
                                div()
                                    .id("rs-large")
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .w_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.large_scroll)
                                    .child(v_flex().w_full().gap(px(4.0)).px(px(3.0)).pr(px(12.0)).pb(px(16.0 * z)).children(rows)),
                            )
                            .child(Scrollbar::vertical(&self.large_scroll).id("rs-large-scrollbar").mode(ScrollbarMode::Always)),
                    )
                    .child(Self::list_fade(p))
                    .into_any_element()
            }
        };
        card.child(body).into_any_element()
    }
}
