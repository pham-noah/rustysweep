//! The Memory page: one bar for where the RAM stands right now, then the programs using the
//! most. Read-only; sampled every two seconds while the page is open. One card.

use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};

use crate::app::*;

impl Sweep {
    pub(in crate::app) fn memory_page(&self, z: f32) -> AnyElement {
        let p = self.p;
        let Some(m) = self.mem else {
            return v_flex()
                .flex_1()
                .w_full()
                .rounded(px(12.0))
                .bg(card_bg(p))
                .border_1()
                .border_color(p.border)
                .shadow(card_shadow(p, false, z))
                .px(px(16.0 * z))
                .py(px(12.0 * z))
                .gap(px(8.0 * z))
                .child(
                    div()
                        .text_size(px(13.0 * z))
                        .text_color(p.text_secondary)
                        .child(t("Reading memory…", "Bellek okunuyor…", "Arbeitsspeicher wird gelesen…", "Leyendo la memoria…", "메모리 정보 읽는 중…")),
                )
                .child(sweep_line(p))
                .into_any_element();
        };
        // cached is warm amber and free is a faint neutral, so the two never read alike
        let cached_color = Hsla { h: 0.085, s: 0.82, l: 0.58, a: 0.92 };
        let free_color = if p.dark { Hsla { a: 0.10, ..p.text } } else { Hsla { a: 0.08, ..p.text } };
        let total = m.total.max(1) as f32;
        let seg = |bytes: u64, color: Hsla, glow: f32| {
            div()
                .h_full()
                .w(relative((bytes as f32 / total).clamp(0.0, 1.0)))
                .bg(linear_gradient(90., linear_color_stop(Hsla { l: (color.l + 0.08).min(1.0), ..color }, 0.0), linear_color_stop(color, 1.0)))
                .when(glow > 0.0, |d| {
                    d.shadow(vec![BoxShadow::new(px(0.), px(0.), Hsla { a: glow, ..color }).blur_radius(px(8.0 * z))])
                })
        };
        let bar = h_flex()
            .w_full()
            .h(px(8.0 * z))
            .rounded(px(4.0))
            .overflow_hidden()
            .bg(Hsla { a: 0.10, ..p.text })
            .when(m.in_use > 0, |d| d.child(seg(m.in_use, p.accent, 0.55)))
            .when(m.cached > 0, |d| d.child(seg(m.cached, cached_color, 0.0)));
        let bar: AnyElement = if p.fx {
            bar.with_animation(ElementId::Name(format!("rs-memtop-{}-{}", m.in_use, m.cached).into()), Animation::new(Duration::from_millis(280)), |el, d| {
                el.opacity(d.clamp(0.0, 1.0))
            })
            .into_any_element()
        } else {
            bar.into_any_element()
        };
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
            .bg(card_bg(p))
            .border_1()
            .border_color(p.border)
            .overflow_hidden()
            .relative()
            .shadow(card_shadow(p, true, z))
            .when(p.glass, |d| d.child(Self::glass_edge(p)))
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
                            .child(div().text_size(px(32.0 * z)).font_weight(FontWeight::SEMIBOLD).font_features(tnum()).text_color(p.text).child(human(m.in_use)))
                            .child(
                                div()
                                    .pb(px(4.0 * z))
                                    .text_size(px(13.0 * z))
                                    .text_color(p.text_secondary)
                                    .child(i18n::in_use_of(&human(m.total))),
                            )
                            .child(div().flex_1()),
                    )
                    .child(bar)
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(14.0 * z))
                            .child(legend_item(p.accent, t("In use", "Kullanımda", "In Benutzung", "En uso", "사용 중"), human(m.in_use)))
                            .child(legend_item(cached_color, t("Cached", "Önbellekte", "Zwischengespeichert", "En caché", "캐시됨"), human(m.cached)))
                            .child(legend_item(free_color, t("Free", "Boş", "Frei", "Libre", "여유"), human(m.free)))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_size(px(11.0 * z))
                                    .font_features(tnum())
                                    .text_color(p.text_tertiary)
                                    .child(i18n::committed(&human(m.commit), &human(m.commit_limit))),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0 * z))
                                    .font_features(tnum())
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
                    .gap(px(6.0 * z))
                    .child({
                        let dot0 = div().size(px(6.0 * z)).rounded_full().bg(p.accent);
                        if p.fx {
                            dot0.with_animation("rs-live-dot", Animation::new(Duration::from_millis(1800)).repeat(), move |el, d| {
                                let t = (d * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                                el.opacity(0.25 + 0.75 * t).shadow(vec![
                                    BoxShadow::new(px(0.), px(0.), Hsla { a: 0.7 * t, ..p.accent }).blur_radius(px(8.0 * z)),
                                ])
                            })
                            .into_any_element()
                        } else {
                            dot0.into_any_element()
                        }
                    })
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
                .min_h(px(36.0 * z))
                .rounded(px(6.0))
                .bg(p.tile_bg)
                .hover(|s| s.bg(p.hover).shadow_xs())
                .child(app_tile(&pr.name, self.proc_icons.get(&pr.path).cloned(), None, 26.0 * z, p))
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
                                .child({
                                    let fill = div()
                                        .h_full()
                                        .rounded(px(1.0))
                                        .bg(linear_gradient(
                                            90.,
                                            linear_color_stop(Hsla { a: 0.35, ..p.accent }, 0.0),
                                            linear_color_stop(Hsla { a: 0.95, ..p.accent }, 1.0),
                                        ))
                                        .shadow(vec![BoxShadow::new(px(0.), px(0.), Hsla { a: 0.45, ..p.accent }).blur_radius(px(5.0 * z))]);
                                    if p.fx {
                                        fill.with_animation(("rs-membar", pr.pid), Animation::new(Duration::from_millis(420)), move |el, d| {
                                            el.w(relative(share * d.clamp(0.0, 1.0)))
                                        })
                                        .into_any_element()
                                    } else {
                                        fill.w(relative(share)).into_any_element()
                                    }
                                }),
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
                    .font_features(tnum())
                    .text_color(p.text_secondary)
                    .whitespace_nowrap()
                    .child(human(pr.private)),
            );
            rows.push(row.into_any_element());
        }
        card.child(
            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .child(
                    div()
                        .id("rs-procs")
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.procs_scroll)
                        .child(v_flex().w_full().gap(px(4.0)).px(px(3.0)).pr(px(12.0)).pb(px(16.0 * z)).children(rows)),
                )
                .child(Scrollbar::vertical(&self.procs_scroll).id("rs-procs-scrollbar").mode(ScrollbarMode::Always)),
        )
        .child(Self::list_fade(p))
        .into_any_element()
    }
}
