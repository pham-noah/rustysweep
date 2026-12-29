//! The Memory page: one bar for where the RAM stands right now, then the programs using the
//! most. Read-only; sampled every two seconds while the page is open. One card.

use crate::app::*;

impl Sweep {
    pub(in crate::app) fn memory_page(&self, z: f32) -> AnyElement {
        let p = self.p;
        let Some(m) = self.mem else {
            return v_flex()
                .flex_1()
                .w_full()
                .rounded(px(12.0))
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border)
                .px(px(16.0 * z))
                .py(px(12.0 * z))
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
        let mut bar = h_flex().w_full().h(px(8.0 * z)).rounded(px(4.0)).overflow_hidden().bg(Hsla { a: 0.10, ..p.text });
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
                .gap(px(5.0 * z))
                .child(dot(c))
                .child(div().text_size(px(11.5 * z)).text_color(p.text_secondary).child(label))
                .child(div().text_size(px(12.0 * z)).text_color(p.text).child(value))
        };
        let card = v_flex()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .rounded(px(12.0))
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .overflow_hidden()
            .relative()
            .when(p.glass, |d| d.shadow_lg().child(Self::glass_edge(p)))
            .child(
                v_flex()
                    .w_full()
                    .px(px(16.0 * z))
                    .pt(px(12.0 * z))
                    .pb(px(10.0 * z))
                    .gap(px(7.0 * z))
                    .child(
                        h_flex()
                            .w_full()
                            .items_end()
                            .gap(px(8.0 * z))
                            .child(div().text_size(px(30.0 * z)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(human(m.in_use)))
                            .child(
                                div()
                                    .pb(px(4.0 * z))
                                    .text_size(px(13.0 * z))
                                    .text_color(p.text_secondary)
                                    .child(i18n::in_use_of(&human(m.total))),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .pb(px(4.0 * z))
                                    .text_size(px(11.0 * z))
                                    .text_color(p.text_tertiary)
                                    .child(
                                        t("Cached memory holds files that were already read. Windows frees it when something needs the room.",
                                            "Önbellekteki bellek daha önce okunmuş dosyaları tutar. Bir şey yer isteyince Windows bunu serbest bırakır.",
                                            "Zwischengespeicherter Speicher hält bereits gelesene Dateien. Windows gibt ihn frei, wenn etwas Platz braucht.",
                                            "La memoria en caché guarda archivos ya leídos. Windows la libera cuando algo necesita el espacio.",
                                            "캐시된 메모리에는 이미 읽은 파일이 보관돼요. 공간이 필요하면 Windows가 자동으로 비워요."),
                                    ),
                            ),
                    )
                    .child(bar)
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(14.0 * z))
                            .child(legend_item(p.accent, t("In use", "Kullanımda", "In Benutzung", "En uso", "사용 중"), human(m.in_use)))
                            .child(legend_item(cached_color, t("Cached", "Önbellekte", "Zwischengespeichert", "En caché", "캐시됨"), human(m.cached)))
                            .child(legend_item(Hsla { a: 0.22, ..p.text }, t("Free", "Boş", "Frei", "Libre", "여유"), human(m.free)))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_size(px(11.0 * z))
                                    .text_color(p.text_tertiary)
                                    .child(i18n::committed(&human(m.commit), &human(m.commit_limit))),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0 * z))
                                    .text_color(p.text_tertiary)
                                    .child(i18n::pools(&human(m.paged_pool), &human(m.nonpaged_pool))),
                            ),
                    ),
            )
            .child(div().w_full().h(px(1.0)).bg(p.border))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.0 * z))
                    .px(px(16.0 * z))
                    .pt(px(8.0 * z))
                    .pb(px(6.0 * z))
                    .child(
                        div()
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
                    ),
            );

        let list: Vec<&mem::Proc> = self.procs.iter().take(14).collect();
        let top_private = list.first().map(|p| p.private).unwrap_or(1).max(1) as f32;
        let mut rows: Vec<AnyElement> = Vec::new();
        for pr in list {
            let grown = self.growth.iter().find(|g| g.pid == pr.pid && g.name == pr.name).map(|g| g.to - g.from);
            let share = (pr.private as f32 / top_private).clamp(0.0, 1.0);
            let mut row = h_flex()
                .w_full()
                .items_center()
                .gap(px(8.0 * z))
                .px(px(8.0 * z))
                .py(px(4.0 * z))
                .min_h(px(32.0 * z))
                .rounded(px(6.0))
                .bg(p.tile_bg)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(3.0 * z))
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap(px(6.0 * z))
                                .child(div().text_size(px(12.5 * z)).text_color(p.text).whitespace_nowrap().child(pr.name.clone()))
                                .child(div().text_size(px(10.5 * z)).text_color(p.text_tertiary).whitespace_nowrap().child(format!("pid {}", pr.pid))),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .h(px(2.0 * z))
                                .rounded(px(1.0))
                                .bg(Hsla { a: 0.07, ..p.text })
                                .overflow_hidden()
                                .child(div().h_full().w(relative(share)).bg(Hsla { a: 0.55, ..p.accent })),
                        ),
                );
            if let Some(delta) = grown {
                row = row.child(
                    div()
                        .h(px(20.0 * z))
                        .px(px(6.0 * z))
                        .flex()
                        .items_center()
                        .rounded(px(5.0))
                        .bg(Hsla { a: 0.14, ..p.accent })
                        .text_color(p.accent)
                        .text_size(px(11.0 * z))
                        .whitespace_nowrap()
                        .child(i18n::growth_chip(&human(delta))),
                );
            }
            row = row.child(
                div()
                    .w(px(78.0 * z))
                    .flex()
                    .justify_end()
                    .text_size(px(12.0 * z))
                    .text_color(p.text_secondary)
                    .whitespace_nowrap()
                    .child(human(pr.private)),
            );
            rows.push(row.into_any_element());
        }
        card.child(
            div().id("rs-procs").flex_1().min_h(px(0.0)).overflow_y_scroll().child(
                v_flex().w_full().gap(px(4.0)).px(px(3.0)).pb(px(16.0 * z)).children(rows),
            ),
        )
        .child(Self::list_fade(p))
        .into_any_element()
    }
}
