//! The Startup page: what Windows starts at sign-in, with a switch that writes exactly what
//! Task Manager writes. One card: count, note, then the compact list.

use crate::app::*;

impl Sweep {
    pub(in crate::app) fn startup_page(&self, z: f32, view: Entity<Self>) -> AnyElement {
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
                    .gap(px(3.0 * z))
                    .px(px(16.0 * z))
                    .pt(px(12.0 * z))
                    .pb(px(10.0 * z))
                    .child(div().text_size(px(18.0 * z)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(head))
                    .child(
                        div()
                            .text_size(px(11.0 * z))
                            .text_color(p.text_tertiary)
                            .child(t(
                                "Your own entries switch off here and stay in the list. Entries for all users need an administrator.",
                                "Kendi girdilerini buradan kapatabilirsin; listede kalırlar. Tüm kullanıcılar için olanlar yönetici ister.",
                                "Deine eigenen Einträge lassen sich hier aus- und wieder einschalten. Einträge für alle Benutzer brauchen einen Administrator.",
                                "Tus propias entradas se apagan aquí y siguen en la lista. Las de todos los usuarios necesitan un administrador.",
                                "내 계정 항목은 여기서 끌 수 있고 목록에는 그대로 남아요. 모든 사용자 항목은 관리자 권한이 필요해요.",
                            )),
                    ),
            );
        if let Some(err) = &self.startup_error {
            card = card.child(
                h_flex()
                    .px(px(16.0 * z))
                    .pb(px(6.0 * z))
                    .items_center()
                    .gap(px(6.0 * z))
                    .child(icon(ICON_ALERT, 14.0 * z, p.accent))
                    .child(div().text_size(px(12.0 * z)).text_color(p.text_secondary).child(err.clone())),
            );
        }
        card = card.child(div().w_full().h(px(1.0)).bg(p.border));
        let mut rows: Vec<AnyElement> = Vec::new();
        for e in entries {
            let id = startup::id_of(&e);
            let editable = e.source.editable();
            let mut row = h_flex()
                .w_full()
                .items_center()
                .gap(px(8.0 * z))
                .px(px(8.0 * z))
                .py(px(3.0 * z))
                .min_h(px(34.0 * z))
                .rounded(px(6.0))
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
                row = row.child(icon(ICON_LOCK, 14.0 * z, p.text_tertiary));
            }
            row = row.child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .items_baseline()
                    .gap(px(8.0 * z))
                    .child(
                        div()
                            .text_size(px(12.5 * z))
                            .text_color(if e.enabled { p.text } else { p.text_secondary })
                            .whitespace_nowrap()
                            .child(e.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(10.5 * z))
                            .text_color(p.text_tertiary)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(e.command.clone()),
                    ),
            );
            if !editable {
                row = row.child(
                    div()
                        .text_size(px(11.0 * z))
                        .text_color(p.text_tertiary)
                        .whitespace_nowrap()
                        .child(t("Needs an administrator", "Yönetici gerekir", "Braucht Administratorrechte", "Necesita un administrador", "관리자 권한 필요")),
                );
            } else if !e.enabled {
                row = row.child(
                    div()
                        .text_size(px(11.0 * z))
                        .text_color(p.text_tertiary)
                        .whitespace_nowrap()
                        .child(t("Off", "Kapalı", "Aus", "Apagado", "꺼짐")),
                );
            }
            rows.push(row.into_any_element());
        }
        card.child(
            div().id("rs-startup").flex_1().min_h(px(0.0)).overflow_y_scroll().child(
                v_flex().w_full().gap(px(3.0)).px(px(3.0)).py(px(8.0 * z)).children(rows),
            ),
        )
        .child(Self::list_fade(p))
        .into_any_element()
    }
}
