//! The Startup page: what Windows starts at sign-in, with a switch that writes exactly what
//! Task Manager writes. One card: count, note, then the list, each row led by the program's own
//! icon so nobody has to guess what a name like "SecurityHealth" or "RtkAudUService" is.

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
                    .gap(px(3.0 * z))
                    .px(px(16.0 * z))
                    .pt(px(12.0 * z))
                    .pb(px(10.0 * z))
                    .child(div().text_size(px(18.0 * z)).font_weight(FontWeight::SEMIBOLD).font_features(tnum()).text_color(p.text).child(head)),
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
        for (idx, e) in entries.into_iter().enumerate() {
            let id = startup::id_of(&e);
            let editable = e.source.editable();
            let preview = preview_tile(&e.name, self.startup_icons.get(&e.command).cloned(), z, p);
            let mut row = h_flex()
                .w_full()
                .items_center()
                .gap(px(10.0 * z))
                .px(px(9.0 * z))
                .py(px(4.0 * z))
                .min_h(px(46.0 * z))
                .rounded(px(9.0))
                .bg(p.tile_bg)
                .when(p.fx, |d| {
                    d.shadow(vec![BoxShadow::new(px(0.), px(1.0 * z), hsla(0., 0., 0., if p.dark { 0.18 } else { 0.05 }))])
                        .hover(|s| s.bg(p.hover).shadow_xs())
                })
                .when(!p.fx, |d| d.hover(|s| s.bg(p.hover)))
                .child(preview)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(1.0 * z))
                        .child(
                            div()
                                .text_size(px(13.0 * z))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if e.enabled { p.text } else { p.text_secondary })
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(e.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(10.5 * z))
                                .text_color(p.text_tertiary)
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(e.command.clone()),
                        ),
                );
            if editable {
                if !e.enabled {
                    row = row.child(
                        div()
                            .text_size(px(11.0 * z))
                            .text_color(p.text_tertiary)
                            .whitespace_nowrap()
                            .child(t("Off", "Kapalı", "Aus", "Apagado", "꺼짐")),
                    );
                }
                let id2 = id.clone();
                let view2 = view.clone();
                let val = !e.enabled;
                // a sliding pill rather than a tick box: the same control as Settings, readable at
                // a glance, and the knob eases over to the other end when it is flipped
                let kn_on = e.enabled;
                let knob = div()
                    .absolute()
                    .top(px(2.0 * z))
                    .size(px(16.0 * z))
                    .rounded_full()
                    .bg(if kn_on { p.accent_text } else { p.text_secondary })
                    .when(kn_on && p.glow, |d| {
                        d.shadow(vec![BoxShadow::new(px(0.), px(1.0 * z), hsla(0., 0., 0., 0.30)).blur_radius(px(3.0 * z))])
                    });
                let knob: AnyElement = if p.fx {
                    knob
                        .with_animation(
                            ElementId::Name(format!("rs-sw-{id}-{kn_on}").into()),
                            Animation::new(Duration::from_millis(190)).with_easing(ease_out_quint()),
                            move |el, d| {
                                let x = if kn_on { 2.0 + d * 16.0 } else { 18.0 - d * 16.0 };
                                el.left(px(x * z))
                            },
                        )
                        .into_any_element()
                } else {
                    knob.left(px((if kn_on { 18.0 } else { 2.0 }) * z)).into_any_element()
                };
                row = row.child(
                    h_flex()
                        .id(ElementId::Name(format!("startup-chk-{id}").into()))
                        .relative()
                        .cursor_pointer()
                        .w(px(36.0 * z))
                        .h(px(20.0 * z))
                        .rounded_full()
                        .bg(if e.enabled {
                            linear_gradient(
                                180.,
                                linear_color_stop(Hsla { l: (p.accent.l + 0.08).min(1.0), ..p.accent }, 0.0),
                                linear_color_stop(p.accent, 1.0),
                            )
                        } else {
                            linear_gradient(180., linear_color_stop(p.tile_bg, 0.), linear_color_stop(p.tile_bg, 1.))
                        })
                        .border_1()
                        .border_color(if e.enabled { Hsla { a: 0.55, ..p.accent } } else { p.border_strong })
                        .when(e.enabled && p.glow, |d| {
                            d.shadow(vec![BoxShadow::new(px(0.), px(1.0 * z), Hsla { a: 0.38, ..p.accent }).blur_radius(px(7.0 * z))])
                        })
                        .hover(|s| s.opacity(0.92))
                        .active(|s| s.opacity(0.82))
                        .on_click(move |_: &ClickEvent, _w, cx| {
                            view2.update(cx, |this, cx| this.toggle_startup(&id2, val, cx));
                        })
                        .child(knob),
                );
            } else {
                row = row.child(
                    h_flex()
                        .items_center()
                        .gap(px(5.0 * z))
                        .child(icon(ICON_LOCK, 13.0 * z, p.text_tertiary))
                        .child(
                            div()
                                .text_size(px(11.0 * z))
                                .text_color(p.text_tertiary)
                                .whitespace_nowrap()
                                .child(t("Needs an administrator", "Yönetici gerekir", "Braucht Administratorrechte", "Necesita un administrador", "관리자 권한 필요")),
                        ),
                );
            }
            rows.push(stagger(p, idx, row));
        }
        card.child(
            div().id("rs-startup").flex_1().min_h(px(0.0)).overflow_y_scroll().child(
                v_flex().w_full().gap(px(4.0)).px(px(3.0)).py(px(8.0 * z)).children(rows),
            ),
        )
        .child(Self::list_fade(p))
        .into_any_element()
    }
}

/// The app's own face beside its row: its icon in a soft tile, or — when Windows gives no icon
/// (a bare command like `rundll32`) — the first letter of its name on a tinted tile, so every
/// row still has something of its own to be recognised by.
fn preview_tile(name: &str, icon: Option<Arc<RenderImage>>, z: f32, p: Palette) -> AnyElement {
    let side = 34.0 * z;
    let tile = div()
        .flex_shrink_0()
        .w(px(side))
        .h(px(side))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(9.0))
        .overflow_hidden()
        .border_1();
    match icon {
        Some(image) => tile
            .bg(p.tile_bg)
            .border_color(p.border)
            .child(img(image).size(px(26.0 * z)).object_fit(ObjectFit::Contain))
            .into_any_element(),
        None => {
            let letter = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".to_string());
            tile.bg(Hsla { a: 0.15, ..p.accent })
                .border_color(Hsla { a: 0.30, ..p.accent })
                .child(div().text_size(px(14.0 * z)).font_weight(FontWeight::BOLD).text_color(p.accent).child(letter))
                .into_any_element()
        }
    }
}
