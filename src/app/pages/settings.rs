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
        self.p = self.palette_for(self.glass_shown);
        sync_kit_theme(cx, &self.p);
        cx.notify();
    }

    pub(in crate::app) fn settings_page(&self, z: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let mut card = v_flex()
            .w_full()
            .rounded(px(12.0))
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .px(px(18.0 * z))
            .py(px(14.0 * z))
            .gap(px(12.0 * z))
            .when(p.glass, |d| d.relative().shadow_lg().child(Self::glass_edge(p)));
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
                    )
                    .child(div().text_size(px(12.0 * z)).text_color(p.text_secondary).child(t(
                        "Changes save as you make them. Everything stays on this PC.",
                        "Değişiklikler yaptığın anda kaydedilir. Her şey bu bilgisayarda kalır.",
                        "Änderungen werden sofort gespeichert. Alles bleibt auf diesem PC.",
                        "Los cambios se guardan al momento. Todo se queda en este PC.",
                        "변경 사항은 바로 저장돼요. 모든 설정은 이 PC에만 남아요.",
                    ))),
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
                    .on_click(on)
                    .child(
                        div()
                            .size(px(30.0 * z))
                            .rounded_full()
                            .border_2()
                            .border_color(if selected { p.accent } else { Hsla { a: 0.0, ..p.border } })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().size(px(20.0 * z)).rounded_full().bg(swatch_color)),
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
                    .child(div().text_size(px(12.0 * z)).text_color(p.text_secondary).child(t(
                        "Used for buttons, bars and highlights.",
                        "Düğmelerde, çubuklarda ve vurgularda kullanılır.",
                        "Wird für Knöpfe, Balken und Markierungen verwendet.",
                        "Se usa en botones, barras y resaltados.",
                        "버튼, 막대, 강조 표시에 사용돼요.",
                    )))
                    .child(swatches),
            )
            .child(div().w_full().h(px(1.0)).bg(p.border));

        // administrator fast scan
        let admin = self.settings.admin_scan;
        let on_toggle = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.settings.admin_scan = !this.settings.admin_scan;
            this.settings_changed(cx);
        });
        let switch = h_flex()
            .id(ElementId::Name("rs-admin-scan".into()))
            .cursor_pointer()
            .w(px(44.0 * z))
            .h(px(24.0 * z))
            .px(px(3.0 * z))
            .items_center()
            .rounded_full()
            .bg(if admin { p.accent } else { p.tile_bg })
            .border_1()
            .border_color(if admin { p.accent } else { p.border })
            .when(admin, |d| d.justify_end())
            .child(div().size(px(16.0 * z)).rounded_full().bg(if admin { p.accent_text } else { p.text_secondary }))
            .on_click(on_toggle);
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
                    "When on, Usage reads the drive's file table directly, so a whole drive lists in seconds instead of minutes.",
                    "Açıkken Kullanım, sürücünün dosya tablosunu doğrudan okur; böylece bütün bir sürücü dakikalar yerine saniyeler içinde listelenir.",
                    "Wenn eingeschaltet, liest Speicherbelegung die Dateitabelle des Laufwerks direkt, sodass ein ganzes Laufwerk in Sekunden statt Minuten aufgelistet ist.",
                    "Cuando está activado, Uso lee directamente la tabla de archivos de la unidad, así que toda una unidad se lista en segundos en vez de minutos.",
                    "켜면 사용량이 드라이브의 파일 테이블을 직접 읽어서, 드라이브 전체가 몇 분이 아니라 몇 초 만에 나열돼요.",
                )))
                .child(para(t(
                    "Windows shows a permission prompt each time a drive is scanned this way. Choose No and the normal scan runs instead.",
                    "Bu şekilde her taramada Windows izin ister. Hayır'ı seçersen normal tarama çalışır.",
                    "Windows fragt bei jedem so gestarteten Scan nach der Berechtigung. Wähle Nein, und der normale Scan läuft.",
                    "Windows pide permiso cada vez que se analiza una unidad así. Elige No y se hace el análisis normal.",
                    "이렇게 스캔할 때마다 Windows가 권한을 물어봐요. 아니요를 고르면 일반 스캔이 실행돼요.",
                )))
                .child(para(t(
                    "The fast scan only reads file and folder names and sizes. It changes nothing on the drive and deletes nothing.",
                    "Hızlı tarama yalnızca dosya ve klasör adlarını ve boyutlarını okur. Sürücüde hiçbir şeyi değiştirmez, hiçbir şeyi silmez.",
                    "Der schnelle Scan liest nur Datei- und Ordnernamen sowie Größen. Er ändert nichts auf dem Laufwerk und löscht nichts.",
                    "El análisis rápido solo lee nombres y tamaños de archivos y carpetas. No cambia nada en la unidad ni borra nada.",
                    "빠른 스캔은 파일과 폴더의 이름과 크기만 읽어요. 드라이브의 무엇도 바꾸지 않고 아무것도 삭제하지 않아요.",
                )))
                .child(para(t(
                    "Off by default. The normal scan never asks for administrator rights.",
                    "Varsayılan olarak kapalı. Normal tarama hiçbir zaman yönetici izni istemez.",
                    "Standardmäßig aus. Der normale Scan verlangt nie Administratorrechte.",
                    "Desactivado por defecto. El análisis normal nunca pide permisos de administrador.",
                    "기본값은 꺼짐이에요. 일반 스캔은 관리자 권한을 요청하지 않아요.",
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
