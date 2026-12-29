//! The Large files page: the biggest files in the user's own folder, read-only.

use crate::app::*;

impl Sweep {
/// The Large files page: the biggest files in the user's own folder, read-only.
pub(in crate::app) fn large_page(&self, z: f32, cx: &mut Context<Self>) -> AnyElement {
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
}
