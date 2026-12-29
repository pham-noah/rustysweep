//! The Settings page: the accent colour, and the opt-in administrator fast scan for Usage.
//! Every change saves to `%APPDATA%\rustysweep\settings.json` the moment it is made.

use crate::app::*;

/// Accent colours offered: (name, hex). `None` follows the look file rustyfiles hands over.
const ACCENTS: [(&str, Option<&str>); 7] = [
    ("Default", None),
    ("Teal", Some("#2DD4BF")),
    ("Blue", Some("#5CA9E3")),
    ("Purple", Some("#A78BFA")),
    ("Amber", Some("#F59E0B")),
    ("Rose", Some("#FB7185")),
    ("Green", Some("#22C55E")),
];

impl Sweep {
    /// Saves the settings, rebuilds the palette (an accent change shows at once) and redraws.
    pub(in crate::app) fn settings_changed(&mut self, cx: &mut Context<Self>) {
        let _ = self.settings.save(&self.settings_path);
        self.look = look::theme_override(self.raw_look.clone(), self.settings.theme.as_deref(), look::windows_build());
        self.p = self.palette_for(self.glass_shown);
        Theme::change(if self.look.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
        sync_kit_theme(cx, &self.p);
        cx.notify();
    }

    pub(in crate::app) fn settings_page(&self, z: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let mut card = v_flex()
            .w_full()
            .rounded(px(12.0))
            .bg(card_bg(p))
            .border_1()
            .border_color(p.border)
            .px(px(18.0 * z))
            .py(px(14.0 * z))
            .gap(px(12.0 * z))
            .relative()
            .overflow_hidden()
            .shadow(card_shadow(p, true, z))
            .when(p.glass, |d| d.child(Self::glass_edge(p)));
        card = card
            .child(
                v_flex()
                    .gap(px(2.0 * z))
                    .child(
                        div()
                            .text_size(px(20.0 * z))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(t("Settings", "Ayarlar", "Einstellungen", "Ajustes", "설정")),
                    ),
            )
            .child(div().w_full().h(px(1.0)).bg(p.border));

        // accent colour swatches
        let current = self.settings.accent.clone();
        let mut swatches = h_flex().w_full().gap(px(14.0 * z)).flex_wrap();
        for (en, hex) in ACCENTS {
            let label = match en {
                "Default" => t("Default", "Varsayılan", "Standard", "Predeterminado", "기본값"),
                "Teal" => t("Teal", "Turkuaz", "Türkis", "Turquesa", "청록"),
                "Blue" => t("Blue", "Mavi", "Blau", "Azul", "파랑"),
                "Purple" => t("Purple", "Mor", "Violett", "Morado", "보라"),
                "Amber" => t("Amber", "Kehribar", "Bernstein", "Ámbar", "호박"),
                "Rose" => t("Rose", "Gül", "Rosé", "Rosa", "장미"),
                "Green" => t("Green", "Yeşil", "Grün", "Verde", "초록"),
                _ => en,
            };
            let selected = current.as_deref() == hex;
            let swatch_color: Hsla = match hex.and_then(palette::parse_hex) {
                Some(v) => rgb(v).into(),
                None => p.accent,
            };
            let choice = hex.map(|s| s.to_string());
            let on = cx.listener(move |this, _: &ClickEvent, _w, cx| {
                this.settings.accent = choice.clone();
                this.settings_changed(cx);
            });
            swatches = swatches.child(
                v_flex()
                    .id(ElementId::Name(format!("rs-accent-{en}").into()))
                    .items_center()
                    .gap(px(5.0 * z))
                    .cursor_pointer()
                    .hover(|s| s.shadow_xs())
                    .on_click(on)
                    .child(
                        div()
                            .size(px(30.0 * z))
                            .rounded_full()
                            .border_2()
                            .border_color(if selected { p.accent } else { Hsla { a: 0.0, ..p.border } })
                            .when(selected && p.fx, |d| {
                                d.shadow(vec![
                                    BoxShadow::new(px(0.), px(0.), Hsla { a: 0.55, ..swatch_color }).blur_radius(px(10.0 * z)),
                                ])
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .size(px(20.0 * z))
                                    .rounded_full()
                                    .bg(swatch_color)
                                    .border_1()
                                    .border_color(Hsla { l: 1.0, a: 0.35, ..swatch_color }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.0 * z))
                            .text_color(if selected { p.text } else { p.text_secondary })
                            .child(label),
                    ),
            );
        }
        card = card
            .child(
                v_flex()
                    .gap(px(8.0 * z))
                    .child(
                        div()
                            .text_size(px(14.0 * z))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(t("Accent colour", "Vurgu rengi", "Akzentfarbe", "Color de acento", "강조 색")),
                    )
                    .child(swatches),
            )
            .child(div().w_full().h(px(1.0)).bg(p.border));

        // window look: follow rustyfiles, or pick one here (HyperGlass included)
        {
            let current_theme = self.settings.theme.clone();
            let choices: [(&str, Option<&str>, &str, &str); 4] = [
                ("auto", None, ICON_MONITOR, t("Follow rustyfiles", "rustyfiles'ı izle", "Wie rustyfiles", "Seguir a rustyfiles", "rustyfiles 따르기")),
                ("dark", Some("dark"), ICON_MOON, t("Dark", "Koyu", "Dunkel", "Oscuro", "어둡게")),
                ("light", Some("light"), ICON_SUN, t("Light", "Açık", "Hell", "Claro", "밝게")),
                ("hyperglass", Some("hyperglass"), ICON_DROPLETS, "HyperGlass"),
            ];
            let mut row = h_flex().w_full().items_center().gap(px(8.0 * z)).flex_wrap();
            for (id, val, glyph, label) in choices {
                let selected = current_theme == val.map(|v| v.to_string());
                let val = val.map(|v| v.to_string());
                let on_pick = cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.settings.theme = val.clone();
                    this.settings_changed(cx);
                });
                row = row.child(
                    h_flex()
                        .id(ElementId::Name(format!("rs-theme-{id}").into()))
                        .cursor_pointer()
                        .items_center()
                        .gap(px(6.0 * z))
                        .h(px(30.0 * z))
                        .px(px(11.0 * z))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(if selected { Hsla { a: 0.72, ..p.accent } } else { p.border })
                        .bg(if selected { Hsla { a: if p.dark { 0.18 } else { 0.12 }, ..p.accent } } else { p.tile_bg })
                        .when(selected && p.fx, |d| {
                            d.shadow(vec![BoxShadow::new(px(0.), px(1.0), Hsla { a: 0.30, ..p.accent }).blur_radius(px(9.0 * z))])
                        })
                        .hover(|s| s.border_color(Hsla { a: 0.55, ..p.accent }))
                        .on_click(on_pick)
                        .child(icon(glyph, 13.5 * z, if selected { p.accent } else { p.text_secondary }))
                        .child(div().text_size(px(12.0 * z)).text_color(if selected { p.text } else { p.text_secondary }).child(label)),
                );
            }
            card = card
                .child(div().text_size(px(10.5 * z)).text_color(p.text_tertiary).child(t("Look", "Görünüm", "Erscheinungsbild", "Aspecto", "테마")))
                .child(row);
        }
        card = card.child(div().w_full().h(px(1.0)).bg(p.border));

        // visual effects: the one switch for machines short on memory
        let fx_on = !self.settings.reduced;
        let on_fx = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.settings.reduced = !this.settings.reduced;
            this.settings_changed(cx);
        });
        let fx_track = h_flex()
            .id(ElementId::Name("rs-fx-toggle".into()))
            .relative()
            .cursor_pointer()
            .w(px(44.0 * z))
            .h(px(24.0 * z))
            .rounded_full()
            .bg(if fx_on {
                linear_gradient(
                    180.,
                    linear_color_stop(Hsla { l: (p.accent.l + 0.08).min(1.0), ..p.accent }, 0.0),
                    linear_color_stop(p.accent, 1.0),
                )
            } else {
                linear_gradient(180., linear_color_stop(p.tile_bg, 0.), linear_color_stop(p.tile_bg, 1.))
            })
            .border_1()
            .border_color(if fx_on { Hsla { a: 0.55, ..p.accent } } else { p.border })
            .when(fx_on && p.fx, |d| {
                d.shadow(vec![BoxShadow::new(px(0.), px(1.0 * z), Hsla { a: 0.40, ..p.accent }).blur_radius(px(8.0 * z))])
            })
            .on_click(on_fx);
        let fx_knob = div()
            .absolute()
            .top(px(3.0 * z))
            .size(px(16.0 * z))
            .rounded_full()
            .bg(if fx_on { p.accent_text } else { p.text_secondary });
        let fx_knob: AnyElement = if p.fx {
            fx_knob.with_animation(ElementId::Name(format!("rs-sw-fx-{fx_on}").into()), Animation::new(Duration::from_millis(170)), move |el, d| {
                let x = if fx_on { 4.0 + d * 20.0 } else { 24.0 - d * 20.0 };
                el.left(px(x * z))
            })
            .into_any_element()
        } else {
            fx_knob.left(px((if fx_on { 24.0 } else { 4.0 }) * z)).into_any_element()
        };
        let fx_state = if fx_on {
            t("On", "Açık", "Ein", "Activado", "켜짐")
        } else {
            t("Off", "Kapalı", "Aus", "Desactivado", "꺼짐")
        };
        card = card
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.0 * z))
                    .child(
                        v_flex()
                            .flex_1()
                            .gap(px(1.0 * z))
                            .child(
                                div()
                                    .text_size(px(14.0 * z))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(t("Visual effects", "Görsel efektler", "Visuelle Effekte", "Efectos visuales", "시각 효과")),
                            )
                            .child(div().text_size(px(11.5 * z)).text_color(p.text_secondary).child(t(
                                "Glows, shadows and motion. Turn off on PCs short on memory.",
                                "Parlamalar, gölgeler ve hareket. Belleği düşük PC'lerde kapat.",
                                "Glühen, Schatten und Bewegung. Auf PCs mit wenig Speicher ausschalten.",
                                "Brillos, sombras y movimiento. Desactívalo en PCs con poca memoria.",
                                "빛, 그림자, 움직임. 메모리가 부족한 PC에서는 꺼 두세요.",
                            ))),
                    )
                    .child(div().text_size(px(12.0 * z)).text_color(p.text_secondary).child(fx_state))
                    .child(fx_track.child(fx_knob)),
            )
            .child(div().w_full().h(px(1.0)).bg(p.border));

        // administrator fast scan
        let admin = self.settings.admin_scan;
        let on_toggle = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.settings.admin_scan = !this.settings.admin_scan;
            this.settings_changed(cx);
        });
        let switch_track = h_flex()
            .id(ElementId::Name("rs-admin-scan".into()))
            .relative()
            .cursor_pointer()
            .w(px(44.0 * z))
            .h(px(24.0 * z))
            .rounded_full()
            .bg(if admin {
                linear_gradient(
                    180.,
                    linear_color_stop(Hsla { l: (p.accent.l + 0.08).min(1.0), ..p.accent }, 0.0),
                    linear_color_stop(p.accent, 1.0),
                )
            } else {
                linear_gradient(180., linear_color_stop(p.tile_bg, 0.), linear_color_stop(p.tile_bg, 1.))
            })
            .border_1()
            .border_color(if admin { Hsla { a: 0.55, ..p.accent } } else { p.border })
            .when(admin && p.fx, |d| {
                d.shadow(vec![BoxShadow::new(px(0.), px(1.0 * z), Hsla { a: 0.40, ..p.accent }).blur_radius(px(8.0 * z))])
            })
            .on_click(on_toggle);
        let admin_knob = div()
            .absolute()
            .top(px(3.0 * z))
            .size(px(16.0 * z))
            .rounded_full()
            .bg(if admin { p.accent_text } else { p.text_secondary });
        let admin_knob: AnyElement = if p.fx {
            admin_knob.with_animation(ElementId::Name(format!("rs-sw-admin-{admin}").into()), Animation::new(Duration::from_millis(170)), move |el, d| {
                let x = if admin { 4.0 + d * 20.0 } else { 24.0 - d * 20.0 };
                el.left(px(x * z))
            })
            .into_any_element()
        } else {
            admin_knob.left(px((if admin { 24.0 } else { 4.0 }) * z)).into_any_element()
        };
        let switch = switch_track.child(admin_knob);
        let state = if admin {
            t("On", "Açık", "Ein", "Activado", "켜짐")
        } else {
            t("Off", "Kapalı", "Aus", "Desactivado", "꺼짐")
        };
        let para = |msg: &'static str| div().text_size(px(12.0 * z)).text_color(p.text_secondary).child(msg);
        card = card.child(
            v_flex()
                .gap(px(6.0 * z))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(10.0 * z))
                        .child(div().flex_1().text_size(px(14.0 * z)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(t(
                            "Faster Usage scans (administrator)",
                            "Daha hızlı Kullanım taraması (yönetici)",
                            "Schnellere Speicherbelegungs-Scans (Administrator)",
                            "Análisis de Uso más rápidos (administrador)",
                            "더 빠른 사용량 스캔(관리자)",
                        )))
                        .child(div().text_size(px(12.0 * z)).text_color(p.text_secondary).child(state))
                        .child(switch),
                )
                .child(para(t(
                    "Reads file names and sizes only. Changes nothing and deletes nothing.",
                    "Yalnızca dosya adlarını ve boyutlarını okur. Hiçbir şeyi değiştirmez, silmez.",
                    "Liest nur Datei- und Ordnernamen sowie Größen. Ändert nichts und löscht nichts.",
                    "Solo lee nombres y tamaños. No cambia nada ni borra nada.",
                    "파일 이름과 크기만 읽어요. 아무것도 바꾸거나 삭제하지 않아요.",
                )))
                .child(para(t(
                    "Windows asks for permission on each scan. Off by default.",
                    "Her taramada Windows izin ister. Varsayılan olarak kapalı.",
                    "Windows fragt bei jedem Scan nach der Berechtigung. Standardmäßig aus.",
                    "Windows pide permiso en cada análisis. Desactivado por defecto.",
                    "스캔할 때마다 Windows가 권한을 물어봐요. 기본값은 꺼짐.",
                ))),
        );

        v_flex()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .child(div().id("rs-settings").flex_1().min_h(px(0.0)).overflow_y_scroll().child(card))
            .into_any_element()
    }
}
