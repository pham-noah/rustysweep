//! The Settings page: the accent colour, and the opt-in administrator fast scan for Usage.
//! Every change saves to `%APPDATA%\rustysweep\settings.json` the moment it is made.

use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};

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
        i18n::set_language(self.settings.language.as_deref().or(self.look.language.as_deref()).or(self.lang_arg.as_deref()));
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
                            .when(selected && p.glow, |d| {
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
            let choices: [(&str, Option<&str>, &str, &str); 3] = [
                ("dark", Some("dark"), ICON_MOON, t("Dark", "Koyu", "Dunkel", "Oscuro", "어둡게")),
                ("light", Some("light"), ICON_SUN, t("Light", "Açık", "Hell", "Claro", "밝게")),
                ("hyperglass", Some("hyperglass"), ICON_DROPLETS, "HyperGlass"),
            ];
            let mut row = h_flex().w_full().items_center().gap(px(8.0 * z)).flex_wrap();
            for (id, val, glyph, label) in choices {
                let selected = current_theme == val.map(|v| v.to_string()) || (current_theme.is_none() && val == Some("dark"));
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
                        .when(selected && p.glow, |d| {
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

        // animations and effects: Full, Balanced (motion, no shadows) or Off
        let anim_cur = self.settings.anim.clone().unwrap_or_else(|| if self.settings.reduced { "off".into() } else { "full".into() });
        let fx_on = anim_cur != "off";
        let on_fx = cx.listener(|this, _: &ClickEvent, _w, cx| {
            let next = match this.settings.anim.as_deref().unwrap_or(if this.settings.reduced { "off" } else { "full" }) {
                "full" => "balanced",
                "balanced" => "off",
                _ => "full",
            };
            this.settings.anim = Some(next.to_string());
            this.settings.reduced = next == "off";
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
            .when(fx_on && p.glow, |d| {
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
        let fx_state = match anim_cur.as_str() {
            "off" => t("Off", "Kapalı", "Aus", "Desactivado", "꺼짐"),
            "balanced" => t("Balanced", "Dengeli", "Ausgewogen", "Equilibrado", "균형"),
            _ => t("Full", "Tam", "Voll", "Completo", "전체"),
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
                                "Full: glows, shadows and motion. Balanced: motion only. Off: plain, for machines short on memory.",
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
            .when(admin && p.glow, |d| {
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

        // administrator fast scan for the Disk page's caches too
        let disk_admin = self.settings.disk_admin;
        let on_toggle = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.settings.disk_admin = !this.settings.disk_admin;
            this.settings_changed(cx);
        });
        let switch_track = h_flex()
            .id(ElementId::Name("rs-admin-disk".into()))
            .relative()
            .cursor_pointer()
            .w(px(44.0 * z))
            .h(px(24.0 * z))
            .rounded_full()
            .bg(if disk_admin {
                linear_gradient(
                    180.,
                    linear_color_stop(Hsla { l: (p.accent.l + 0.08).min(1.0), ..p.accent }, 0.0),
                    linear_color_stop(p.accent, 1.0),
                )
            } else {
                linear_gradient(180., linear_color_stop(p.tile_bg, 0.), linear_color_stop(p.tile_bg, 1.))
            })
            .border_1()
            .border_color(if disk_admin { Hsla { a: 0.55, ..p.accent } } else { p.border })
            .when(disk_admin && p.glow, |d| {
                d.shadow(vec![BoxShadow::new(px(0.), px(1.0 * z), Hsla { a: 0.40, ..p.accent }).blur_radius(px(8.0 * z))])
            })
            .on_click(on_toggle);
        let disk_knob = div()
            .absolute()
            .top(px(3.0 * z))
            .size(px(16.0 * z))
            .rounded_full()
            .bg(if disk_admin { p.accent_text } else { p.text_secondary });
        let disk_knob: AnyElement = if p.fx {
            disk_knob.with_animation(ElementId::Name(format!("rs-sw-disk-{disk_admin}").into()), Animation::new(Duration::from_millis(170)), move |el, d| {
                let x = if disk_admin { 4.0 + d * 20.0 } else { 24.0 - d * 20.0 };
                el.left(px(x * z))
            })
            .into_any_element()
        } else {
            disk_knob.left(px((if disk_admin { 24.0 } else { 4.0 }) * z)).into_any_element()
        };
        let switch = switch_track.child(disk_knob);
        let state = if disk_admin {
            t("On", "Açık", "Ein", "Activado", "켜짐")
        } else {
            t("Off", "Kapalı", "Aus", "Desactivado", "꺼짐")
        };
        card = card.child(
            v_flex()
                .gap(px(6.0 * z))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(10.0 * z))
                        .child(div().flex_1().text_size(px(14.0 * z)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(t(
                            "Faster Disk scans (administrator)",
                            "Daha hızlı Disk taraması (yönetici)",
                            "Schnellere Disk-Scans (Administrator)",
                            "Análisis de Disco más rápidos (administrador)",
                            "더 빠른 디스크 스캔(관리자)",
                        )))
                        .child(div().text_size(px(12.0 * z)).text_color(p.text_secondary).child(state))
                        .child(switch),
                )
                .child(para(t(
                    "Sizes the caches on the system drive from its file table in one read instead of walking every folder. Caches with an age rule and caches on other drives are still walked.",
                    "Sistem sürücüsündeki önbellekleri her klasörü gezmek yerine dosya tablosundan tek okumada ölçer. Yaş kuralı olan önbellekler ve diğer sürücüler yine gezilir.",
                    "Bemisst die Caches auf dem Systemlaufwerk in einem Lesezugriff aus seiner Dateitabelle, statt jeden Ordner zu durchlaufen. Caches mit Altersregel und auf anderen Laufwerken werden weiter durchlaufen.",
                    "Mide las cachés del disco del sistema desde su tabla de archivos en una sola lectura en vez de recorrer cada carpeta. Las cachés con regla de antigüedad y las de otros discos se siguen recorriendo.",
                    "시스템 드라이브의 캐시를 모든 폴더를 도는 대신 파일 테이블에서 한 번에 읽어 크기를 잽니다. 기간 규칙이 있는 캐시와 다른 드라이브의 캐시는 계속 도는 방식이에요.",
                )))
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

        // language override
        card = card.child(div().w_full().h(px(1.0)).bg(p.border));
        {
            let cur = self.settings.language.clone();
            let choices: [(&str, Option<&str>, &str); 6] = [
                ("auto", None, t("Automatic", "Otomatik", "Automatisch", "Automático", "자동")),
                ("en", Some("en"), "English"),
                ("tr", Some("tr"), "Türkçe"),
                ("de", Some("de"), "Deutsch"),
                ("es", Some("es"), "Español"),
                ("ko", Some("ko"), "한국어"),
            ];
            let mut row = h_flex().w_full().items_center().gap(px(8.0 * z)).flex_wrap();
            for (id, val, label) in choices {
                let selected = cur == val.map(|v| v.to_string());
                let val = val.map(|v| v.to_string());
                let on_pick = cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.settings.language = val.clone();
                    this.settings_changed(cx);
                });
                row = row.child(
                    h_flex()
                        .id(ElementId::Name(format!("rs-lang-{id}").into()))
                        .cursor_pointer()
                        .items_center()
                        .h(px(26.0 * z))
                        .px(px(9.0 * z))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(if selected { Hsla { a: 0.7, ..p.accent } } else { p.border })
                        .bg(if selected { Hsla { a: 0.14, ..p.accent } } else { p.tile_bg })
                        .on_click(on_pick)
                        .child(div().text_size(px(11.0 * z)).text_color(if selected { p.text } else { p.text_secondary }).child(label)),
                );
            }
            card = card
                .child(div().text_size(px(10.5 * z)).text_color(p.text_tertiary).child(t("Language", "Dil", "Sprache", "Idioma", "언어")))
                .child(row);
        }

        // start with Windows and the weekly summary box
        card = card.child(div().w_full().h(px(1.0)).bg(p.border));
        {
            let auto_on = self.settings.autostart;
            let notify_on = self.settings.notify;
            let sw = |id: &'static str, on: bool| -> AnyElement {
                div()
                    .id(ElementId::Name(id.into()))
                    .relative()
                    .w(px(38.0 * z))
                    .h(px(20.0 * z))
                    .rounded_full()
                    .bg(if on { p.accent } else { p.tile_bg })
                    .border_1()
                    .border_color(if on { Hsla { a: 0.6, ..p.accent } } else { p.border })
                    .child(div().absolute().top(px(3.0 * z)).left(px((if on { 20.0 } else { 3.0 }) * z)).size(px(14.0 * z)).rounded_full().bg(if on { p.accent_text } else { p.text_secondary }))
                    .into_any_element()
            };
            card = card
                .child(
                    h_flex().w_full().items_center().gap(px(10.0 * z))
                        .child(icon(ICON_STARTUP, 15.0 * z, if auto_on { p.accent } else { p.text_secondary }))
                        .child(
                            v_flex().flex_1().gap(px(1.0 * z))
                                .child(div().text_size(px(12.5 * z)).text_color(p.text).child(t("Start with Windows", "Windows ile başlat", "Mit Windows starten", "Iniciar con Windows", "Windows 시작 시 실행")))
                                .child(div().text_size(px(11.0 * z)).text_color(p.text_secondary).child(t("Opens RustySweep when you sign in.", "Oturum açtığında RustySweep açılır.", "Öffnet RustySweep bei der Anmeldung.", "Abre RustySweep al iniciar sesión.", "로그인하면 RustySweep이 열려요."))),
                        )
                        .child(
                            h_flex().id(ElementId::Name("rs-autostart-hit".into())).cursor_pointer().on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.settings.autostart = !this.settings.autostart;
                                set_autostart(this.settings.autostart);
                                this.settings_changed(cx);
                            })).child(sw("rs-autostart", auto_on)),
                        ),
                )
                .child(
                    h_flex().w_full().items_center().gap(px(10.0 * z))
                        .child(icon(ICON_ALERT, 15.0 * z, if notify_on { p.accent } else { p.text_secondary }))
                        .child(
                            v_flex().flex_1().gap(px(1.0 * z))
                                .child(div().text_size(px(12.5 * z)).text_color(p.text).child(t("Weekly clean summary", "Haftalık temizlik özeti", "Wöchentliche Zusammenfassung", "Resumen semanal", "주간 정리 요약")))
                                .child(div().text_size(px(11.0 * z)).text_color(p.text_secondary).child(t("Shows what the weekly clean freed when it finishes.", "Haftalık temizlik bitince neyin boşaltıldığını gösterir.", "Zeigt nach dem wöchentlichen Lauf, was frei wurde.", "Muestra lo que liberó la limpieza semanal.", "주간 정리가 끝나면 얼마나 비웠는지 보여줘요."))),
                        )
                        .child(
                            h_flex().id(ElementId::Name("rs-notify-hit".into())).cursor_pointer().on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.settings.notify = !this.settings.notify;
                                this.settings_changed(cx);
                            })).child(sw("rs-notify", notify_on)),
                        ),
                );
        }

        // help and feedback: the report is copied to the clipboard and the issue page opens in
        // the browser, where the person can read and edit it before posting
        card = card.child(div().w_full().h(px(1.0)).bg(p.border));
        {
            let bug = cx.listener(|this, _: &ClickEvent, _w, cx| this.open_feedback(true, cx));
            let idea = cx.listener(|this, _: &ClickEvent, _w, cx| this.open_feedback(false, cx));
            let mut row = v_flex().w_full().gap(px(6.0 * z)).child(
                div().text_size(px(10.5 * z)).text_color(p.text_tertiary).child(t("Help and feedback", "Yardım ve geri bildirim", "Hilfe und Feedback", "Ayuda y sugerencias", "도움말 및 의견")),
            );
            row = row.child(
                v_flex().gap(px(1.0 * z))
                    .child(div().text_size(px(12.5 * z)).text_color(p.text).child(t("Found a bug or have an idea?", "Bir hata mı buldunuz ya da bir fikriniz mi var?", "Fehler gefunden oder eine Idee?", "¿Encontraste un error o tienes una idea?", "버그를 찾았거나 아이디어가 있나요?")))
                    .child(div().text_size(px(11.0 * z)).text_color(p.text_secondary).child(t(
                        "A bug report carries the version, Windows build, settings and the last log lines, with your folder name taken out. The block is copied to your clipboard and the GitHub issue page opens in your browser.",
                        "Hata bildirimi sürümü, Windows derlemesini, ayarları ve son günlük satırlarını taşır; klasör adınız çıkarılır. Bilgiler panonuza kopyalanır ve GitHub sorun sayfası tarayıcınızda açılır.",
                        "Ein Fehlerbericht enthält Version, Windows-Build, Einstellungen und die letzten Logzeilen, ohne Ihren Ordnernamen. Der Block kommt in die Zwischenablage und die GitHub-Seite öffnet sich im Browser.",
                        "Un informe incluye la versión, la compilación de Windows, los ajustes y las últimas líneas del registro, sin el nombre de tu carpeta. El bloque se copia al portapapeles y la página de GitHub se abre en tu navegador.",
                        "문제 신고에는 버전, Windows 빌드, 설정, 최근 로그 줄이 담기며 폴더 이름은 빠져요. 내용은 클립보드에 복사되고 GitHub 문제 페이지가 브라우저에서 열려요.",
                    ))),
            );
            row = row.child(
                h_flex().items_center().gap(px(8.0 * z)).flex_wrap()
                    .child(button("rs-report-bug", t("Report a bug", "Hata bildir", "Fehler melden", "Informar de un error", "버그 신고"), Btn::Quiet, None, true, z, p, bug))
                    .child(button("rs-send-feedback", t("Send feedback", "Geri bildirim gönder", "Feedback senden", "Enviar sugerencia", "의견 보내기"), Btn::Quiet, None, true, z, p, idea)),
            );
            if let Some(note) = &self.feedback_note {
                row = row.child(div().text_size(px(11.0 * z)).text_color(p.accent).child(note.clone()));
            }
            card = card.child(row);
        }

        // data: never-clean list, history, defaults
        card = card.child(div().w_full().h(px(1.0)).bg(p.border));
        {
            let excluded = self.settings.excluded.len();
            let excluded_txt = if excluded == 0 {
                t("Nothing is set to never clean.", "Hiçbir şey 'asla temizleme' olarak ayarlanmadı.", "Nichts ist auf 'nie bereinigen' gesetzt.", "Nada está marcado como 'no limpiar nunca'.", "정리 안 함으로 설정된 항목이 없어요.").to_string()
            } else {
                format!("{excluded} {}", t("caches set to never clean", "önbellek 'asla temizleme' olarak ayarlı", "Caches auf 'nie bereinigen'", "cachés como 'no limpiar nunca'", "개 캐시가 정리 안 함으로 설정됨"))
            };
            let clear_excl = cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.settings.excluded.clear();
                this.settings_changed(cx);
            });
            let clear_hist = cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.clear_history();
                cx.notify();
            });
            let reset = cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.settings = rs_core::settings::Settings::default();
                set_autostart(false);
                this.settings_changed(cx);
            });
            if let Some(tag) = &self.update_found {
                card = card.child(div().text_size(px(11.5 * z)).text_color(p.accent).child(format!("{} {tag}", t("Update available:", "Güncelleme var:", "Update verfügbar:", "Actualización disponible:", "업데이트 가능:"))));
            }
            card = card
                .child(div().text_size(px(10.5 * z)).text_color(p.text_tertiary).child(t("Data", "Veriler", "Daten", "Datos", "데이터")))
                .child(
                    h_flex().w_full().items_center().gap(px(8.0 * z)).flex_wrap()
                        .child(div().flex_1().text_size(px(11.5 * z)).text_color(p.text_secondary).child(excluded_txt))
                        .child(button("rs-clear-excl", t("Clear never-clean list", "Listeyi temizle", "Liste leeren", "Vaciar lista", "목록 비우기"), Btn::Quiet, None, excluded > 0, z, p, clear_excl))
                        .child(button("rs-clear-hist", t("Clear history", "Geçmişi temizle", "Verlauf leeren", "Borrar historial", "기록 지우기"), Btn::Quiet, None, true, z, p, clear_hist))
                        .child(button("rs-reset", t("Reset to defaults", "Varsayılana dön", "Auf Standard", "Restablecer", "기본값으로"), Btn::Quiet, None, true, z, p, reset))
                        .child({
                            let (d, _h) = schedule_time(&self.settings);
                            let day_names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
                            let next_day = cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.settings.schedule_day = Some(if d >= 7 { 1 } else { d + 1 });
                                this.reschedule(cx);
                            });
                            button("rs-sched-day", day_names[usize::from(d - 1)], Btn::Quiet, None, true, z, p, next_day)
                        })
                        .child({
                            let (_, h) = schedule_time(&self.settings);
                            let next_hour = cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.settings.schedule_hour = Some((h + 1) % 24);
                                this.reschedule(cx);
                            });
                            button("rs-sched-hour", format!("{h:02}:00"), Btn::Quiet, None, true, z, p, next_hour)
                        })
                        .child({
                            let notes = cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.whats_new = Some(release_notes(rs_core::VERSION));
                                cx.notify();
                            });
                            button("rs-update-log", t("Update log", "Güncelleme notları", "Änderungsprotokoll", "Novedades", "업데이트 내역"), Btn::Quiet, None, true, z, p, notes)
                        })
                        .child({
                            let on = self.settings.update_check;
                            let hit = cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.settings.update_check = !this.settings.update_check;
                                this.settings_changed(cx);
                                this.check_updates(cx);
                            });
                            let label = if on { t("Update check: on", "Güncelleme denetimi: açık", "Update-Suche: an", "Buscar actualizaciones: sí", "업데이트 확인: 켜짐") } else { t("Update check: off", "Güncelleme denetimi: kapalı", "Update-Suche: aus", "Buscar actualizaciones: no", "업데이트 확인: 꺼짐") };
                            button("rs-update-toggle", label, Btn::Quiet, None, true, z, p, hit)
                        }),
                );
        }

        v_flex()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .child(
                        div()
                            .id("rs-settings")
                            .flex_1()
                            .min_h(px(0.0))
                            .w_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.settings_scroll)
                            .child(card),
                    )
                    .child(Scrollbar::vertical(&self.settings_scroll).id("rs-settings-scrollbar").mode(ScrollbarMode::Always)),
            )
            .into_any_element()
    }
}
