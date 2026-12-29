//! The Startup page: what Windows starts at sign-in, with a switch that writes exactly what
//! Task Manager writes.

use crate::app::*;

impl Sweep {
/// The Startup page: what Windows starts at sign-in, with a switch for your own entries that
/// writes exactly what Task Manager writes.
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
}
