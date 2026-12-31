//! Apparence commune à la suite RT (RT One, RT Link, RT Voip) : palette, polices, icônes, boutons et vu-mètres.

use egui::{pos2, vec2, Align2, Color32, FontFamily, FontId, Painter, Rect, Response, RichText, Sense, Stroke, Ui, Vec2};

pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub raised: Color32,
    pub raised_hover: Color32,
    pub field: Color32,
    pub line: Color32,
    pub text: Color32,
    pub soft: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub accent_text: Color32,
    pub sel_row: Color32,
    pub caution: Color32,
    pub ink: Color32,
    pub rec: Color32,
    pub rec_hover: Color32,
    pub bad: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub k_song: Color32,
    pub edge: Color32,
    pub select: Color32,
}

macro_rules! colors {
    ($($name:ident $field:ident),* $(,)?) => {
        $(#[allow(non_snake_case)]
        #[inline]
        pub fn $name() -> Color32 {
            now().$field
        })*
    };
}

colors! {
    BG bg,
    PANEL panel,
    CARD card,
    RAISED raised,
    RAISED_HOVER raised_hover,
    FIELD field,
    LINE line,
    TEXT text,
    SOFT soft,
    MUTED muted,
    FAINT faint,
    ACCENT accent,
    ACCENT_HOVER accent_hover,
    ON_ACCENT on_accent,
    ACCENT_TEXT accent_text,
    SEL_ROW sel_row,
    CAUTION caution,
    INK ink,
    REC rec,
    REC_HOVER rec_hover,
    BAD bad,
    OK ok,
    WARN warn,
    K_SONG k_song,
    EDGE edge,
    SELECT select,
}

static THEMES: [(&str, Palette); 4] = [
    ("dark", Palette {
        bg: Color32::from_rgb(0x15, 0x16, 0x18),
        panel: Color32::from_rgb(0x1d, 0x1f, 0x21),
        card: Color32::from_rgb(0x26, 0x28, 0x2b),
        raised: Color32::from_rgb(0x33, 0x36, 0x3a),
        raised_hover: Color32::from_rgb(0x41, 0x45, 0x4a),
        field: Color32::from_rgb(0x11, 0x12, 0x13),
        line: Color32::from_rgb(0x36, 0x39, 0x3d),
        text: Color32::from_rgb(0xf3, 0xf2, 0xee),
        soft: Color32::from_rgb(0xc8, 0xc8, 0xc4),
        muted: Color32::from_rgb(0x98, 0x9a, 0x9f),
        faint: Color32::from_rgb(0x62, 0x65, 0x6a),
        accent: Color32::from_rgb(0x4b, 0x4b, 0xdd),
        accent_hover: Color32::from_rgb(0x5f, 0x5f, 0xec),
        on_accent: Color32::WHITE,
        accent_text: Color32::from_rgb(0xa2, 0xa2, 0xff),
        sel_row: Color32::from_rgb(0x2b, 0x2b, 0x62),
        caution: Color32::from_rgb(0xf5, 0xc0, 0x43),
        ink: Color32::from_rgb(0x15, 0x16, 0x18),
        rec: Color32::from_rgb(0xd9, 0x3a, 0x40),
        rec_hover: Color32::from_rgb(0xea, 0x50, 0x55),
        bad: Color32::from_rgb(0xff, 0x8a, 0x85),
        ok: Color32::from_rgb(0x6f, 0xcf, 0x8b),
        warn: Color32::from_rgb(0xf0, 0x95, 0x5a),
        k_song: Color32::from_rgb(0x7f, 0xb0, 0xf5),
        edge: Color32::from_rgb(0x4c, 0x50, 0x55),
        select: Color32::from_rgb(0x3b, 0x3b, 0xa8),
    }),
    ("light", Palette {
        bg: Color32::from_rgb(0xe4, 0xe7, 0xec),
        panel: Color32::from_rgb(0xf4, 0xf5, 0xf8),
        card: Color32::from_rgb(0xff, 0xff, 0xff),
        raised: Color32::from_rgb(0xd9, 0xdd, 0xe5),
        raised_hover: Color32::from_rgb(0xc8, 0xce, 0xda),
        field: Color32::from_rgb(0xff, 0xff, 0xff),
        line: Color32::from_rgb(0xc5, 0xca, 0xd4),
        text: Color32::from_rgb(0x17, 0x19, 0x1d),
        soft: Color32::from_rgb(0x3b, 0x40, 0x49),
        muted: Color32::from_rgb(0x5d, 0x64, 0x70),
        faint: Color32::from_rgb(0x8d, 0x95, 0xa3),
        accent: Color32::from_rgb(0x4b, 0x4b, 0xdd),
        accent_hover: Color32::from_rgb(0x3a, 0x3a, 0xc2),
        on_accent: Color32::WHITE,
        accent_text: Color32::from_rgb(0x3f, 0x3f, 0xc9),
        sel_row: Color32::from_rgb(0xd2, 0xd5, 0xfb),
        caution: Color32::from_rgb(0xb8, 0x78, 0x00),
        ink: Color32::from_rgb(0xff, 0xff, 0xff),
        rec: Color32::from_rgb(0xcf, 0x2f, 0x37),
        rec_hover: Color32::from_rgb(0xb3, 0x24, 0x2c),
        bad: Color32::from_rgb(0xbd, 0x22, 0x29),
        ok: Color32::from_rgb(0x1a, 0x77, 0x3c),
        warn: Color32::from_rgb(0xab, 0x4c, 0x0b),
        k_song: Color32::from_rgb(0x23, 0x5f, 0xc0),
        edge: Color32::from_rgb(0xb4, 0xba, 0xc6),
        select: Color32::from_rgb(0xc3, 0xc6, 0xf7),
    }),
    ("funky", Palette {
        bg: Color32::from_rgb(0x1a, 0x0a, 0x2e),
        panel: Color32::from_rgb(0x25, 0x10, 0x3f),
        card: Color32::from_rgb(0x33, 0x17, 0x57),
        raised: Color32::from_rgb(0x4a, 0x24, 0x78),
        raised_hover: Color32::from_rgb(0x60, 0x30, 0x9a),
        field: Color32::from_rgb(0x11, 0x05, 0x20),
        line: Color32::from_rgb(0x58, 0x31, 0x90),
        text: Color32::from_rgb(0xff, 0xf4, 0xff),
        soft: Color32::from_rgb(0xe6, 0xcf, 0xfa),
        muted: Color32::from_rgb(0xbb, 0x9d, 0xdd),
        faint: Color32::from_rgb(0x84, 0x68, 0xad),
        accent: Color32::from_rgb(0xd8, 0x1b, 0x84),
        accent_hover: Color32::from_rgb(0xf0, 0x36, 0x9c),
        on_accent: Color32::WHITE,
        accent_text: Color32::from_rgb(0xff, 0x85, 0xcb),
        sel_row: Color32::from_rgb(0x7c, 0x1c, 0x6c),
        caution: Color32::from_rgb(0xff, 0xd2, 0x3f),
        ink: Color32::from_rgb(0x1a, 0x0a, 0x2e),
        rec: Color32::from_rgb(0xe8, 0x26, 0x2f),
        rec_hover: Color32::from_rgb(0xff, 0x4d, 0x55),
        bad: Color32::from_rgb(0xff, 0x92, 0x92),
        ok: Color32::from_rgb(0x5d, 0xff, 0xb0),
        warn: Color32::from_rgb(0xff, 0xa0, 0x4a),
        k_song: Color32::from_rgb(0x62, 0xcc, 0xff),
        edge: Color32::from_rgb(0x74, 0x46, 0xad),
        select: Color32::from_rgb(0xa0, 0x18, 0x78),
    }),
    ("ocean", Palette {
        bg: Color32::from_rgb(0x0c, 0x18, 0x22),
        panel: Color32::from_rgb(0x12, 0x23, 0x31),
        card: Color32::from_rgb(0x1a, 0x30, 0x42),
        raised: Color32::from_rgb(0x24, 0x42, 0x5a),
        raised_hover: Color32::from_rgb(0x30, 0x56, 0x72),
        field: Color32::from_rgb(0x08, 0x11, 0x19),
        line: Color32::from_rgb(0x28, 0x46, 0x5e),
        text: Color32::from_rgb(0xee, 0xf6, 0xfb),
        soft: Color32::from_rgb(0xbf, 0xd3, 0xe0),
        muted: Color32::from_rgb(0x8a, 0xa5, 0xb8),
        faint: Color32::from_rgb(0x57, 0x73, 0x88),
        accent: Color32::from_rgb(0x0b, 0x72, 0x85),
        accent_hover: Color32::from_rgb(0x0e, 0x8a, 0x9f),
        on_accent: Color32::WHITE,
        accent_text: Color32::from_rgb(0x66, 0xd9, 0xe8),
        sel_row: Color32::from_rgb(0x11, 0x48, 0x5c),
        caution: Color32::from_rgb(0xff, 0xc8, 0x57),
        ink: Color32::from_rgb(0x0c, 0x18, 0x22),
        rec: Color32::from_rgb(0xd9, 0x3a, 0x40),
        rec_hover: Color32::from_rgb(0xea, 0x50, 0x55),
        bad: Color32::from_rgb(0xff, 0x90, 0x89),
        ok: Color32::from_rgb(0x69, 0xdb, 0xa0),
        warn: Color32::from_rgb(0xff, 0x9e, 0x66),
        k_song: Color32::from_rgb(0x74, 0xc0, 0xfc),
        edge: Color32::from_rgb(0x3c, 0x61, 0x7d),
        select: Color32::from_rgb(0x0a, 0x5a, 0x6b),
    }),
];

static CURRENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn now() -> &'static Palette {
    &THEMES[CURRENT.load(std::sync::atomic::Ordering::Relaxed)].1
}

pub fn is_light() -> bool {
    BG().r() > 128
}

fn theme_label(id: &str) -> &'static str {
    match id {
        "light" => t!("Clair"),
        "funky" => t!("Funky"),
        "ocean" => t!("Océan"),
        _ => t!("Sombre"),
    }
}

pub fn set_theme(ctx: &egui::Context, id: &str) {
    let i = THEMES.iter().position(|t| t.0 == id).unwrap_or(0);
    if CURRENT.swap(i, std::sync::atomic::Ordering::Relaxed) != i {
        paint(ctx);
        ctx.request_repaint();
    }
}

pub fn theme_picker(ui: &mut Ui, cur: &mut String) -> bool {
    let on = THEMES.iter().position(|t| t.0 == *cur).unwrap_or(0);
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        for (i, (id, t)) in THEMES.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(138.0, 92.0), Sense::click());
            let p = ui.painter();
            let edge = if i == on { (2.5_f32, t.accent_text) } else if resp.hovered() { (1.5, t.muted) } else { (1.0, t.line) };
            p.rect(r.shrink(1.0), 9.0, t.bg, Stroke::new(edge.0, edge.1));
            let c = Rect::from_min_max(r.min + vec2(9.0, 9.0), pos2(r.right() - 9.0, r.top() + 58.0));
            p.rect_filled(c, 5.0, t.panel);
            for (k, (color, w)) in [(t.ok, 0.72), (t.caution, 0.55), (t.rec, 0.80)].into_iter().enumerate() {
                let y = c.top() + 10.0 + 12.0 * k as f32;
                p.circle_filled(pos2(c.left() + 9.0, y), 3.0, color);
                p.rect_filled(Rect::from_min_size(pos2(c.left() + 17.0, y - 2.0), vec2((c.width() - 24.0) * w, 4.0)), 2.0, t.soft);
            }
            p.rect_filled(Rect::from_min_size(pos2(c.right() - 28.0, c.bottom() - 12.0), vec2(22.0, 7.0)), 3.0, t.accent);
            center(p, Rect::from_min_max(pos2(r.left(), r.top() + 61.0), r.max - vec2(0.0, 7.0)), theme_label(id), bold(12.5), t.text);
            if resp.clicked() && i != on {
                picked = Some(*id);
            }
        }
    });
    if let Some(id) = picked {
        *cur = id.into();
    }
    picked.is_some()
}

// Icônes Phosphor
pub const G_PHONE: &str = "\u{e3b8}";
pub const G_PHONE_DOWN: &str = "\u{e3bc}";
pub const G_PHONE_IN: &str = "\u{e3be}";
pub const G_PHONE_OUT: &str = "\u{e3c0}";
pub const G_PHONE_MISSED: &str = "\u{e3c4}";
pub const G_BROADCAST: &str = "\u{e0f2}";
pub const G_HEADPHONES: &str = "\u{e2a6}";
pub const G_MIC: &str = "\u{e326}";
pub const G_MIC_OFF: &str = "\u{e328}";
pub const G_PAUSE: &str = "\u{e39e}";
pub const G_GEAR: &str = "\u{e270}";
pub const G_USERS: &str = "\u{e4d6}";
pub const G_USER_ADD: &str = "\u{e4ca}";
pub const G_BOOK: &str = "\u{e6f8}";
pub const G_HISTORY: &str = "\u{e1a0}";
pub const G_SLIDERS: &str = "\u{e432}";
pub const G_KEYPAD: &str = "\u{e3c8}";
pub const G_ERASE: &str = "\u{e0ae}";
pub const G_BELL: &str = "\u{e5e8}";
pub const G_BELL_OFF: &str = "\u{e0d4}";
pub const G_CHECK: &str = "\u{e182}";
pub const G_SAVE: &str = "\u{e248}";
pub const G_LIST: &str = "\u{e2f2}";
pub const G_INFO: &str = "\u{e2ce}";
pub const G_TRASH: &str = "\u{e4a6}";
pub const G_WINDOW: &str = "\u{e5da}";

pub fn bold(size: f32) -> FontId {
    FontId::new(size * 1.12, FontFamily::Name("bold".into()))
}
pub fn reg(size: f32) -> FontId {
    FontId::proportional(size * 1.12)
}
pub fn icons(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8], y: f32| {
        let tweak = egui::FontTweak { y_offset_factor: y, ..Default::default() };
        fonts.font_data.insert(name.into(), egui::FontData::from_static(bytes).tweak(tweak));
    };
    add("barlow", include_bytes!("../assets/Barlow-Regular.ttf"), 0.0);
    add("barlow-sb", include_bytes!("../assets/Barlow-SemiBold.ttf"), 0.0);
    add("plex-mono", include_bytes!("../assets/PlexMono-Medium.ttf"), 0.0);
    add("phosphor", include_bytes!("../assets/Phosphor-Bold.ttf"), 0.09);
    add("phosphor-fill", include_bytes!("../assets/Phosphor-Fill.ttf"), 0.0);
    // Kana et kanji, réglés comme dans RT One : Noto écrit plus haut et plus grand que Barlow.
    for (name, bytes) in [("noto-jp", &include_bytes!("../assets/NotoSansJP-Regular.otf")[..]), ("noto-jp-bold", &include_bytes!("../assets/NotoSansJP-Bold.otf")[..])] {
        let tweak = egui::FontTweak { scale: 0.95, y_offset_factor: -0.02, ..Default::default() };
        fonts.font_data.insert(name.into(), egui::FontData::from_static(bytes).tweak(tweak));
    }

    let rest = fonts.families[&FontFamily::Proportional].clone();
    let chain = |first: &str, jp: &str| {
        let mut v = vec![first.to_string(), "phosphor".to_string(), jp.to_string()];
        v.extend(rest.iter().cloned());
        v
    };
    fonts.families.insert(FontFamily::Proportional, chain("barlow", "noto-jp"));
    fonts.families.insert(FontFamily::Name("bold".into()), chain("barlow-sb", "noto-jp-bold"));
    fonts.families.insert(FontFamily::Monospace, chain("plex-mono", "noto-jp"));
    fonts.families.insert(FontFamily::Name("icons".into()), vec!["phosphor-fill".into()]);
    ctx.set_fonts(fonts);
    paint(ctx);
}

fn paint(ctx: &egui::Context) {
    let mut v = if is_light() { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = BG();
    v.window_fill = PANEL();
    v.window_stroke = Stroke::new(1.0_f32, LINE());
    v.window_rounding = 12.0.into();
    v.menu_rounding = 8.0.into();
    v.extreme_bg_color = FIELD();
    v.faint_bg_color = CARD();
    v.selection.bg_fill = SELECT();
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT_TEXT());
    v.hyperlink_color = ACCENT_TEXT();
    v.slider_trailing_fill = true;
    let w = &mut v.widgets;
    for (s, fill, line, text) in [
        (&mut w.inactive, RAISED(), EDGE(), TEXT()),
        (&mut w.hovered, RAISED_HOVER(), FAINT(), TEXT()),
        (&mut w.active, RAISED_HOVER(), ACCENT_TEXT(), TEXT()),
        (&mut w.open, CARD(), FAINT(), TEXT()),
        (&mut w.noninteractive, PANEL(), LINE(), SOFT()),
    ] {
        s.rounding = 7.0.into();
        s.bg_fill = fill;
        s.weak_bg_fill = fill;
        s.bg_stroke = Stroke::new(1.0_f32, line);
        s.fg_stroke = Stroke::new(1.2_f32, text);
        s.expansion = 0.0;
    }
    ctx.options_mut(|o| o.theme_preference = if is_light() { egui::ThemePreference::Light } else { egui::ThemePreference::Dark });
    let mut style = egui::Style { visuals: v, ..Default::default() };
    {
        use egui::TextStyle::*;
        style.text_styles = [
            (Heading, bold(15.0)),
            (Body, reg(13.0)),
            (Button, reg(13.0)),
            (Small, reg(11.5)),
            (Monospace, mono(12.5)),
        ]
        .into();
    }
    style.spacing.item_spacing = vec2(8.0, 7.0);
    style.spacing.button_padding = vec2(12.0, 7.0);
    style.spacing.interact_size.y = 32.0;
    style.spacing.icon_spacing = 8.0;
    style.spacing.menu_margin = egui::Margin::same(8.0);
    style.spacing.scroll = egui::style::ScrollStyle::solid();
    style.spacing.scroll.bar_width = 10.0;
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

pub fn cell(p: &egui::Painter, r: Rect, s: &str, font: FontId, c: Color32, align: Align2) {
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_owned(), font, c);
    let pad = if align == Align2::CENTER_CENTER { 2.0 } else { 6.0 };
    job.wrap = egui::text::TextWrapping::truncate_at_width((r.width() - 2.0 * pad).max(0.0));
    let g = p.layout_job(job);
    let x = match align {
        Align2::CENTER_CENTER => r.center().x - g.size().x / 2.0,
        Align2::RIGHT_CENTER => r.right() - pad - g.size().x,
        _ => r.left() + pad,
    };
    let cp = p.with_clip_rect(r.intersect(p.clip_rect()));
    cp.galley(pos2(x, r.center().y - g.size().y / 2.0), g, c);
}

pub fn left(p: &egui::Painter, r: Rect, s: &str, font: FontId, c: Color32) {
    cell(p, r, s, font, c, Align2::LEFT_CENTER);
}

pub fn center(p: &egui::Painter, r: Rect, s: &str, font: FontId, c: Color32) {
    cell(p, r, s, font, c, Align2::CENTER_CENTER);
}

/// Icône pleine, centrée sur un point.
pub fn icon(p: &Painter, at: egui::Pos2, g: &str, size: f32, c: Color32) {
    p.text(at, Align2::CENTER_CENTER, g, icons(size), c);
}

/// Mélange de deux couleurs, `k` de 0 à 1.
pub fn blend(a: Color32, b: Color32, k: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k.clamp(0.0, 1.0)) as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

// ---------------------------------------------------------------- boutons et champs

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Primary,
    Neutral,
    Ghost,
    /// Passage à l'antenne et suppressions.
    Danger,
    /// Mise en attente.
    Caution,
    /// Lancer un appel.
    Go,
}

impl Look {
    /// Fond, fond survolé, texte.
    fn colors(self) -> (Color32, Color32, Color32) {
        match self {
            Look::Primary => (ACCENT(), ACCENT_HOVER(), ON_ACCENT()),
            Look::Neutral => (RAISED(), RAISED_HOVER(), TEXT()),
            Look::Ghost => (Color32::TRANSPARENT, RAISED(), SOFT()),
            Look::Danger => (REC(), REC_HOVER(), Color32::WHITE),
            Look::Caution => (CAUTION(), blend(CAUTION(), TEXT(), 0.25), INK()),
            Look::Go => (Color32::from_rgb(0x1f, 0x8a, 0x4c), Color32::from_rgb(0x27, 0xa3, 0x5b), Color32::WHITE),
        }
    }
}

/// Retient où se trouve un bouton, pour que les tests cliquent dessus comme un utilisateur.
#[cfg(test)]
fn mark(ui: &Ui, label: &str, r: Rect) {
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(("bouton", label.to_string())), r));
}
#[cfg(not(test))]
fn mark(_: &Ui, _: &str, _: Rect) {}

/// Le bouton de l'application. `min` à zéro : la largeur suit le libellé.
pub fn btn(ui: &mut Ui, look: Look, label: &str, min: Vec2, enabled: bool) -> Response {
    let pad = if min.x > 0.0 { 6.0 } else { 14.0 };
    let w = ui.painter().layout_no_wrap(label.to_owned(), bold(12.0), TEXT()).size().x;
    face(ui, look, "", label, vec2((w + 2.0 * pad).max(min.x), min.y.max(26.0)), 12.0, enabled)
}

/// Grand bouton tactile : icône à gauche du libellé.
pub fn big(ui: &mut Ui, look: Look, g: &str, label: &str, size: Vec2, enabled: bool) -> bool {
    face(ui, look, g, label, size, 13.5, enabled).clicked()
}

/// Grande touche sans texte, avec son explication au survol.
pub fn big_tip(ui: &mut Ui, look: Look, g: &str, size: Vec2, tip: &str) -> bool {
    face(ui, look, g, "", size, 13.5, true).on_hover_text(tip).clicked()
}

/// Bouton carré : une grande icône, et son explication au survol.
pub fn icon_btn(ui: &mut Ui, look: Look, g: &str, tip: &str) -> bool {
    face(ui, look, g, "", vec2(46.0, 42.0), 13.5, true).on_hover_text(tip).clicked()
}

pub fn face(ui: &mut Ui, look: Look, g: &str, label: &str, size: Vec2, font: f32, enabled: bool) -> Response {
    // Une action désactivée ne garde pas une couleur délavée.
    let look = if !enabled && look != Look::Ghost { Look::Neutral } else { look };
    let (fill, hover, text) = look.colors();
    let text = if enabled { text } else { FAINT() };
    let (r, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let name = if label.is_empty() { g } else { label };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, name));
    mark(ui, name, r);
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let p = ui.painter();
    let f = if !enabled && look != Look::Ghost {
        CARD()
    } else if resp.is_pointer_button_down_on() {
        blend(hover, Color32::BLACK, 0.15)
    } else if resp.hovered() && enabled {
        hover
    } else {
        fill
    };
    let round = if size.y > 40.0 { 9.0 } else { 7.0 };
    p.rect_filled(r, round, f);
    if resp.has_focus() {
        p.rect_stroke(r.shrink(0.75), round, Stroke::new(1.5_f32, ACCENT_TEXT()));
    }
    let gs = font * 1.6;
    // Bouton étroit : le mot compte plus que l'icône.
    let wide = p.layout_no_wrap(label.to_owned(), bold(font), text).size().x + gs + 7.0;
    let g = if !label.is_empty() && wide > (size.x - 14.0) * 1.25 { "" } else { g };
    let side = match (g.is_empty(), label.is_empty()) {
        (true, _) => 0.0,
        (false, true) => gs,
        _ => gs + 7.0,
    };
    // Un libellé trop long s'écrit plus petit plutôt que coupé.
    let room = size.x - 14.0 - side;
    let lay = |z: f32| p.layout_no_wrap(label.to_owned(), bold(z), text);
    let mut t = lay(font);
    if t.size().x > room {
        t = lay((font * room / t.size().x).max(9.0));
    }
    let x = r.center().x - (side + t.size().x) / 2.0;
    if !g.is_empty() {
        icon(p, pos2(x + gs / 2.0, r.center().y), g, gs, text);
    }
    p.galley(pos2(x + side, r.center().y - t.size().y / 2.0), t, text);
    resp
}

pub fn push(ui: &mut Ui, label: &str) -> bool {
    btn(ui, Look::Neutral, label, vec2(0.0, 34.0), true).clicked()
}

/// Case à cocher carrée.
pub fn check(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let room = (ui.available_width() - 30.0).max(20.0);
    let g = ui.painter().layout(label.to_owned(), reg(12.5), TEXT(), room);
    let (r, mut resp) = ui.allocate_exact_size(vec2(30.0 + g.size().x, g.size().y.max(20.0) + 8.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, label));
    mark(ui, label, r);
    let p = ui.painter();
    let b = Rect::from_center_size(pos2(r.left() + 10.0, r.center().y), vec2(20.0, 20.0));
    let hot = resp.hovered() || resp.has_focus();
    let (fill, line) = if *on { (if hot { ACCENT_HOVER() } else { ACCENT() }, ACCENT()) } else { (FIELD(), if hot { MUTED() } else { FAINT() }) };
    p.rect(b, 4.0, fill, Stroke::new(1.0_f32, line));
    if *on {
        p.text(b.center(), Align2::CENTER_CENTER, G_CHECK, bold(13.0), ON_ACCENT());
    }
    p.galley(pos2(r.left() + 30.0, r.center().y - g.size().y / 2.0), g, TEXT());
    resp
}

pub fn field(ui: &mut Ui, s: &mut String, w: f32, hint: &str, password: bool) -> Response {
    let r = ui.add(
        egui::TextEdit::singleline(s)
            .desired_width(w - 20.0)
            .text_color(TEXT())
            .font(reg(13.0))
            .hint_text(RichText::new(hint).color(FAINT()))
            .margin(egui::Margin::symmetric(10.0, 7.0))
            .password(password),
    );
    mark(ui, hint, r.rect);
    r
}

pub fn small_label(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).font(reg(11.0)).color(MUTED()));
}
/// Explication en petit, qui revient à la ligne.
pub fn note(ui: &mut Ui, s: &str) {
    ui.add(egui::Label::new(RichText::new(s).font(reg(11.5)).color(MUTED())).wrap());
}
pub fn heading(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).font(bold(13.5)).color(TEXT()));
}
pub fn title(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).font(bold(18.0)).color(TEXT()));
}
/// Un libellé au-dessus de son réglage.
pub fn form<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        small_label(ui, label);
        add(ui)
    })
    .inner
}

/// Sélecteur en pastille. Vrai si le choix a changé.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, items: &[(T, &str)], cur: &mut T, w: f32) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    ui.painter().rect_filled(r, 8.0, FIELD());
    let cw = (r.width() - 6.0) / items.len() as f32;
    let mut changed = false;
    for (k, (t, label)) in items.iter().enumerate() {
        let cr = Rect::from_min_size(pos2(r.left() + 3.0 + k as f32 * cw, r.top() + 3.0), vec2(cw, 34.0));
        let resp = ui.interact(cr, ui.id().with(("seg", r.min.x as i32, r.min.y as i32, k)), Sense::click());
        mark(ui, label, cr);
        if resp.clicked() && *cur != *t {
            *cur = *t;
            changed = true;
        }
        let sel = *cur == *t;
        if sel {
            ui.painter().rect_filled(cr, 6.0, RAISED());
        }
        let fits = |z: &f32| ui.painter().layout_no_wrap(label.to_string(), bold(*z), TEXT()).size().x <= cr.width() - 6.0;
        let size = [12.0, 11.0, 10.0].into_iter().find(fits).unwrap_or(9.0);
        center(ui.painter(), cr, label, bold(size), if sel { TEXT() } else if resp.hovered() { SOFT() } else { MUTED() });
    }
    changed
}

/// Bloc de réglages à l'intérieur d'une vue.
pub fn card() -> egui::Frame {
    egui::Frame::none().fill(PANEL()).rounding(10.0).inner_margin(egui::Margin::same(14.0))
}

pub fn window_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(PANEL())
        .stroke(Stroke::new(1.0_f32, LINE()))
        .rounding(12.0)
        .shadow(egui::Shadow { offset: vec2(0.0, 10.0), blur: 32.0, spread: 0.0, color: Color32::from_black_alpha(150) })
        .inner_margin(egui::Margin::same(18.0))
}

pub fn right<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add).inner
}

// ---------------------------------------------------------------- vu-mètres, les mêmes que dans RT One

/// Amplitude 0..1 en position sur l'échelle -20..0 dB.
pub fn db_pos(level: f32) -> f32 {
    if level <= 0.0 { 0.0 } else { ((20.0 * level.log10() + 20.0) / 20.0).clamp(0.0, 1.0) }
}

/// Un niveau et son repère de crête, qui retombent en douceur.
#[derive(Default, Clone, Copy)]
pub struct Vu {
    level: f32,
    pos: f32,
    hold: f32,
}

impl Vu {
    pub fn feed(&mut self, now: f32, dt: f32) {
        self.level = now.max(self.level * (-dt / 0.12).exp());
        self.pos = db_pos(self.level);
        self.hold = self.pos.max(self.hold - dt * 0.35);
    }
}

/// Niveau stéréo, de -20 à 0 dB. Le téléphone est en mono : les deux barres vont ensemble.
pub fn meter(p: &Painter, r: Rect, title: &str, v: &Vu) {
    let (x0, x1) = (r.left() + 14.0, r.right());
    let at = |f: f32| x0 + (x1 - x0) * f.clamp(0.0, 1.0);
    p.text(r.left_top(), Align2::LEFT_TOP, title, reg(11.0), MUTED());
    let peak = v.pos > 0.965;
    p.text(pos2(r.right() - 12.0, r.top()), Align2::RIGHT_TOP, "PEAK", reg(9.5), if peak { BAD() } else { FAINT() });
    p.circle_filled(pos2(r.right() - 4.0, r.top() + 7.0), 3.5, if peak { REC_HOVER() } else { RAISED() });
    for (i, lab) in ["L", "R"].iter().enumerate() {
        let y = r.top() + 20.0 + i as f32 * 12.0;
        p.text(pos2(r.left(), y + 4.0), Align2::LEFT_CENTER, *lab, mono(9.5), FAINT());
        bar(p, Rect::from_x_y_ranges(x0..=x1, y..=(y + 8.0)), v);
    }
    let y = r.top() + 51.0;
    for (db, lab) in [(-20.0f32, "-20"), (-10.0, "-10"), (-6.0, "-6"), (-3.0, "-3"), (0.0, "0")] {
        let align = if db == -20.0 { Align2::LEFT_CENTER } else if db == 0.0 { Align2::RIGHT_CENTER } else { Align2::CENTER_CENTER };
        p.text(pos2(at((db + 20.0) / 20.0), y), align, lab, mono(9.0), FAINT());
    }
}

/// Une seule barre : vert jusqu'à -6 dB, ambre jusqu'à -3 dB, rouge au-dessus.
pub fn bar(p: &Painter, r: Rect, v: &Vu) {
    let at = |f: f32| r.left() + r.width() * f.clamp(0.0, 1.0);
    p.rect(r, 2.0, FIELD(), Stroke::new(1.0_f32, RAISED()));
    for (from, to, col) in [(0.0, 0.7, OK()), (0.7, 0.85, CAUTION()), (0.85, 1.0, REC())] {
        if v.pos > from {
            p.rect_filled(Rect::from_x_y_ranges(at(from)..=at(v.pos.min(to)), r.y_range()), 1.0, col);
        }
    }
    if v.hold > 0.01 {
        p.rect_filled(Rect::from_x_y_ranges((at(v.hold) - 2.0).max(r.left())..=at(v.hold), r.y_range()), 0.0, SOFT());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Aucun carré blanc : chaque caractère de chaque langue a son dessin, dans chaque police, et une ligne en japonais
    /// n'est pas plus haute qu'une autre.
    #[test]
    fn toutes_les_langues_se_dessinent() {
        let ctx = egui::Context::default();
        install(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let mut all: std::collections::BTreeSet<char> = "宇多田ヒカル髙橋﨑ＡＢＣ１２３～〜ー々♪「」『』…".chars().collect();
        for (_, name, json) in crate::i18n::LANGS {
            all.extend(name.chars());
            let texts: std::collections::HashMap<String, String> = serde_json::from_str(json).unwrap();
            all.extend(texts.values().flat_map(|t| t.chars()).filter(|c| !c.is_whitespace() && !c.is_control()));
        }
        for f in [reg(12.5), bold(12.5), mono(12.0)] {
            let missing: String = all.iter().filter(|c| !ctx.fonts(|x| x.has_glyph(&f, **c))).collect();
            assert!(missing.is_empty(), "{f:?} : {missing}");
            let high = |s: &str| ctx.fonts(|x| x.layout_no_wrap(s.into(), f.clone(), TEXT()).size().y);
            assert_eq!(high("Suivant"), high("着信を保留する"));
        }
    }
}
