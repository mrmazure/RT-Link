//! Propriétés d'une chanson ou d'un jingle, et ses points de mix : extrait de `editors.rs` de RT One.
//! `can_sheet` faux : la même fenêtre, sans rien qui modifie.

use crate::app::{App, Ask};
use crate::automix::{Class, Points};
use crate::dialog::dialog;
use crate::dupes::Found;
use crate::i18n::tr;
use crate::model::*;
use crate::theme::*;
use crate::widgets::{self, compact_menu, menu_row, tinted, Icon};
use crate::windows::{all_languages, all_styles, date_edit, editable_combo, pick_audio, Preview};
use chrono::Local;
use egui::{pos2, vec2, Align2, Color32, Rect, RichText, Sense, Stroke, Ui};

pub struct PropsState {
    pub song: Song,
    pub preview: Preview,
    pub zoom: (f64, f64),
    pub follow: usize,
    pub autoplay: bool,
    /// Point de mix tenu à la souris, et écart en pixels entre la souris et sa barre.
    pub drag: Option<(usize, f32)>,
    /// Vrai lorsque la fenêtre édite un jingle / habillage au lieu d'une chanson.
    pub is_jingle: bool,
    pub jingle_volume: u8,
    /// Ligne de playlist sans fiche (fond sonore, superposition, fichier) dont on règle les points : son numéro.
    pub line: Option<u64>,
    /// Son d'un agenda ou d'un flash dont on règle les points.
    pub news: Option<crate::app::NewsPlace>,
    /// Renommer le fichier en « Interprète - Titre » à la sauvegarde.
    pub rename: bool,
    /// Changée à la main depuis le dernier « Sauver ».
    pub dirty: bool,
    /// Fermeture demandée avec des changements : la question est posée.
    asking: bool,
}

/// Noms proposés dans les fiches.
pub struct KnownNames {
    styles: Vec<String>,
    languages: Vec<String>,
    families: Vec<String>,
    groups: Vec<String>,
}

impl PropsState {
    pub fn new(s: Song) -> Self {
        let end = s.marks.end.max(s.duration).max(1.0);
        PropsState { song: s, preview: Preview::default(), zoom: (0.0, end), follow: 0, autoplay: true, drag: None, is_jingle: false, jingle_volume: 100, line: None, news: None, rename: false, dirty: false, asking: false }
    }
    /// Seulement un son et ses points : pas de fiche.
    pub fn bare(&self) -> bool {
        self.line.is_some() || self.news.is_some()
    }

    pub fn new_jingle(j: &Jingle) -> Self {
        let dur = j.duration.max(j.marks.end).max(1.0);
        let mut marks = j.marks.clone();
        if marks.end <= 0.0 {
            marks.end = dur;
        }
        let s = Song {
            id: j.id,
            title: j.title.clone(),
            artist: j.family.clone(),
            album: j.group.clone(),
            path: j.path.clone(),
            duration: j.duration,
            marks,
            fade_out: j.fade_out,
            comment: j.comment.clone(),
            enabled: j.enabled,
            lufs: j.lufs,
            peak: j.peak,
            points: j.points,
            hours: j.hours.clone(),
            days: j.days.clone(),
            months: j.months.clone(),
            ..Default::default()
        };
        PropsState { song: s, preview: Preview::default(), zoom: (0.0, dur), follow: 0, autoplay: true, drag: None, is_jingle: true, jingle_volume: j.volume, line: None, news: None, rename: false, dirty: false, asking: false }
    }
}

/// « 01. Artiste - Titre (2018).mp3 » -> (artiste, titre, année)
pub fn parse_file_name(name: &str) -> (String, String, i32) {
    let stem = std::path::Path::new(name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut s = stem.trim().to_string();
    // numéro de piste en tête
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() && digits.len() <= 3 {
        let rest = s[digits.len()..].trim_start_matches(['.', ' ', '-', '_']).to_string();
        if rest.contains(" - ") {
            s = rest;
        }
    }
    let mut year = 0;
    if let Some(y) = s.split_whitespace().last().and_then(|w| w.trim_matches(['(', ')']).parse::<i32>().ok()) {
        if (1900..=2100).contains(&y) {
            year = y;
            if let Some(pos) = s.rfind(&y.to_string()) {
                s = s[..pos].trim_end_matches(['(', ' ']).to_string();
            }
        }
    }
    match s.split_once(" - ") {
        Some((a, t)) => (a.trim().to_string(), t.trim().to_string(), year),
        None => (String::new(), s.trim().to_string(), year),
    }
}

/// Fiche d'un nouveau fichier. `name` : le nom qu'il avait chez celui qui l'envoie.
pub fn read_song(path: &str, name: &str, fade: f64) -> Found {
    let dur = crate::audio::on_disk(path).unwrap_or(0.0);
    let tags = crate::dupes::read_tags(path).unwrap_or_default();
    let (artist, title, year) = crate::dupes::best_names(parse_file_name(name), &tags);
    let now = Local::now();
    let song = Song {
        artist,
        title,
        album: tags.album.clone(),
        year,
        path: path.into(),
        duration: dur,
        marks: Marks { end: dur, ..Default::default() },
        fade_out: fade,
        active_from: now.format("%Y-%m-%d").to_string(),
        added: now.timestamp(),
        points: Points::Todo,
        ..Default::default()
    };
    Found { song, tags }
}

/// État des points d'une fiche qu'on sauve : changés ici, le calcul automatique n'y touchera plus ; laissés
/// vides après un changement de fichier, ils restent à calculer.
fn saved_points(old: Option<(&Marks, f64, Points)>, s: &Song) -> Points {
    match old {
        _ if s.points == Points::Todo && crate::automix::unset(&s.marks, s.duration) => Points::Todo,
        Some((m, fade, p)) if crate::csv_io::same_marks(m, &s.marks) && (fade - s.fade_out).abs() < 0.005 => p,
        _ => Points::Done,
    }
}

pub(crate) const MARK_NAMES: [&str; 6] = [k!("Début"), k!("Intro"), k!("Début refrain"), k!("Fin refrain"), k!("Outro"), k!("Next")];

/// Poignée de fin du fade out sur la forme d'onde, à la suite des six points de mix.
const FADE_HANDLE: usize = 6;
/// Poignée de fin du fade in, qui part du Début.
const FADE_IN_HANDLE: usize = 7;

/// Couleur de chaque point de mix, la même sur la forme d'onde et dans la liste.
pub(crate) fn mark_colors() -> [Color32; 6] {
    [K_RANDOM(), REC_HOVER(), K_JINGLE(), K_JINGLE(), OK(), K_SONG()]
}

fn mark_get(m: &Marks, i: usize) -> f64 {
    [m.start, m.intro, m.refrain_in, m.refrain_out, m.outro, m.end][i]
}

/// `file` : durée du fichier, zéro si elle n'est pas connue. Le point y reste, et le Début avant Next.
fn mark_set(m: &mut Marks, i: usize, v: f64, file: f64) {
    const GAP: f64 = 0.1;
    let top = if file > GAP { file } else { f64::MAX };
    let v = if v.is_finite() { v.clamp(0.0, top) } else { 0.0 };
    let v = match i {
        0 if m.end > 0.0 => v.min((m.end - GAP).max(0.0)),
        5 => v.max(m.start + GAP).min(top),
        _ => v,
    };
    match i {
        0 => m.start = v,
        1 => m.intro = v,
        2 => m.refrain_in = v,
        3 => m.refrain_out = v,
        4 => m.outro = v,
        _ => m.end = v,
    }
}

/// Pose un point à cet endroit. À zéro il serait considéré comme absent ; seul le Début peut y aller.
fn mark_put(m: &mut Marks, i: usize, v: f64, file: f64) {
    mark_set(m, i, if i == 0 { v } else { v.max(0.01) }, file);
}

/// Ce qu'on demande depuis la carte d'un point de mix.
pub(crate) enum MarkAct {
    /// Nouvelle position ; zéro efface le point.
    Set(f64),
    /// Marquer à la position d'écoute.
    Here,
    /// Écouter à partir du point.
    Listen,
}

/// Un point de mix : sa position et tout ce qu'on peut en faire, sous la forme d'onde.
pub(crate) fn mark_card(ui: &mut Ui, w: f32, i: usize, v: f64, can: bool) -> Option<MarkAct> {
    let mut act = None;
    let (r, _) = ui.allocate_exact_size(vec2(w, 66.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 8.0, CARD());
    p.rect_filled(Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2(3.0, 18.0)), 1.5, mark_colors()[i]);
    let top = Rect::from_min_size(r.min + vec2(12.0, 4.0), vec2(w - 20.0, 26.0));
    left(p, top.with_max_x(top.right() - 70.0), tr(MARK_NAMES[i]), bold(12.0), TEXT());
    // Un point absent vaut 0, sauf le début qui peut vraiment être à zéro.
    let (txt, c) = if v <= 0.0 && i != 0 { ("--:--.--".to_string(), FAINT()) } else { (fmt_mmss_cent(v), TEXT()) };
    p.text(top.right_center(), Align2::RIGHT_CENTER, txt, mono(13.5), c);

    let bar = Rect::from_min_max(pos2(r.left() + 6.0, r.bottom() - 32.0), pos2(r.right() - 6.0, r.bottom() - 6.0));
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
    row.spacing_mut().item_spacing.x = 0.0;
    if !can {
        // Lecture seule : il ne reste que l'écoute, si le point existe.
        let on = v > 0.0 || i == 0;
        return btn(&mut row, Look::Neutral, t!("Écouter"), vec2(bar.width(), 26.0), on).on_hover_text(t!("Écouter à partir de ce point")).clicked().then_some(MarkAct::Listen);
    }
    let room = bar.width() - 4.0 * 26.0;
    let label = if room >= 66.0 { t!("Marquer") } else { G_MARK };
    if btn(&mut row, Look::Neutral, label, vec2(room, 26.0), true).on_hover_text(t!("Marquer à la position actuelle")).clicked() {
        act = Some(MarkAct::Here);
    }
    if mini(&mut row, G_LEFT, t!("- 0,01 s")) {
        act = Some(MarkAct::Set(v - 0.01));
    }
    if mini(&mut row, G_RIGHT, t!("+ 0,01 s")) {
        act = Some(MarkAct::Set(v + 0.01));
    }
    if mini(&mut row, G_PLAY, t!("Écouter à partir de ce point")) {
        act = Some(MarkAct::Listen);
    }
    // Le début et la fin existent toujours : ils ne s'effacent pas.
    if i != 0 && i != 5 && mini(&mut row, G_X, t!("Effacer")) {
        act = Some(MarkAct::Set(0.0));
    }
    act
}

/// Bloc titré de la fenêtre Propriétés ; `add` reçoit la largeur utile.
fn props_section(ui: &mut Ui, title: &str, w: f32, add: impl FnOnce(&mut Ui, f32)) {
    egui::Frame::none().fill(CARD()).rounding(10.0).inner_margin(egui::Margin::same(12.0)).show(ui, |ui| {
        ui.vertical(|ui| {
            let iw = w - 24.0;
            ui.set_width(iw);
            ui.set_min_height(236.0);
            ui.spacing_mut().item_spacing = vec2(12.0, 8.0);
            heading(ui, title);
            add(ui, iw);
        });
    });
}

/// Playlist ouverte dans RT Link.
#[derive(Default)]
pub struct PleState {
    pub edit: SavedPlaylist,
    pub sel: Option<usize>,
}

pub(crate) fn action(ui: &mut Ui, look: Look, glyph: &str, label: &str, enabled: bool) -> bool {
    btn(ui, look, &format!("{glyph}  {label}"), vec2(0.0, 34.0), enabled).clicked()
}

pub(crate) fn right<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add).inner
}

/// Champ de texte réservé aux chiffres. Rend le texte quand il vient de changer ; pendant la frappe,
/// il garde ce qui est tapé, même si le nombre n'est pas encore complet.
pub(crate) fn digits_edit(ui: &mut Ui, shown: String, w: f32, max: usize, decimal: bool) -> Option<String> {
    let id = ui.next_auto_id().with("digits");
    let typing = ui.memory(|m| m.has_focus(id));
    let mut text = if typing { ui.data(|d| d.get_temp::<String>(id)).unwrap_or(shown) } else { shown };
    let resp = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .desired_width(w - 16.0)
            .char_limit(max)
            .text_color(TEXT())
            .font(reg(12.5))
            .hint_text(RichText::new("--").color(FAINT()))
            .margin(egui::Margin::symmetric(8.0, 5.0)),
    );
    if resp.changed() {
        text = text.replace(',', ".");
        text.retain(|c| c.is_ascii_digit() || (decimal && c == '.'));
    }
    ui.data_mut(|d| d.insert_temp(id, text.clone()));
    resp.changed().then_some(text)
}

/// Année tapée au clavier ; vide = 0, non précisée.
pub(crate) fn year_edit(ui: &mut Ui, v: &mut i32, w: f32) {
    let shown = if *v == 0 { String::new() } else { v.to_string() };
    if let Some(t) = digits_edit(ui, shown, w, 4, false) {
        // Une année à moitié tapée n'est pas retenue.
        if t.is_empty() {
            *v = 0;
        } else if t.len() == 4 {
            *v = t.parse().unwrap_or(*v);
        }
    }
}

/// Tempo tapé au clavier ; vide = 0, non précisé.
pub(crate) fn bpm_edit(ui: &mut Ui, v: &mut f32, w: f32) {
    let shown = if *v <= 0.0 { String::new() } else { format!("{}", (*v * 10.0).round() / 10.0) };
    if let Some(t) = digits_edit(ui, shown, w, 5, true) {
        if t.is_empty() {
            *v = 0.0;
        } else if let Ok(n) = t.parse::<f32>() {
            *v = n.clamp(0.0, 250.0);
        }
    }
}

impl App {
    // ------------------------------------------------------------ Propriétés de la chanson / pré-écoute
    pub fn props_window(&mut self, ctx: &egui::Context) {
        let Some(mut ps) = self.w.props.take() else { return };
        let mut open = true;
        let mut save = false;
        let mut close = false;
        // Changer de fiche ou l'ajouter à la playlist : enregistrée seulement si elle a changé.
        let mut leave = false;
        let mut by_hand = false;
        let mut navigate_to: Option<u64> = None;
        // Sans le droit de modifier les chansons, il reste l'écoute et les points à regarder.
        // Une ligne de playlist sans fiche porte un numéro d'ici : il n'y a rien à enregistrer.
        let can = if ps.news.is_some() { self.can_news } else if ps.line.is_some() { self.can_list } else { self.can_sheet && ps.song.id < 1 << 52 };
        // Ouverte depuis une liste : on reste parmi les lignes affichées à ce moment-là, dans leur ordre.
        let there = |id: u64| if ps.is_jingle { self.db.jingles.iter().any(|j| j.id == id) } else { self.db.songs.iter().any(|s| s.id == id) };
        let shown = crate::marks::near(&self.nav.1, ps.song.id, there).filter(|_| self.nav.0 == ps.is_jingle);
        let (nav_pos, nav_total, prev_id, next_id) = if let Some((at, total, prev, next)) = shown {
            (Some(at), total, prev, next)
        } else if ps.is_jingle {
            let idx = self.db.jingles.iter().position(|j| j.id == ps.song.id);
            let prev = idx.and_then(|i| i.checked_sub(1)).map(|i| self.db.jingles[i].id);
            let next = idx.and_then(|i| self.db.jingles.get(i + 1)).map(|j| j.id);
            (idx.map(|i| i + 1), self.db.jingles.len(), prev, next)
        } else {
            // Devant les derniers ajouts, on passe de l'un à l'autre.
            let recent = self.recent.as_ref().filter(|r| r.has(ps.song.id));
            let ids: Vec<u64> = self.db.songs.iter().map(|s| s.id).filter(|id| recent.is_none_or(|r| r.has(*id))).collect();
            let idx = ids.iter().position(|id| *id == ps.song.id);
            let prev = idx.and_then(|i| i.checked_sub(1)).map(|i| ids[i]);
            let next = idx.and_then(|i| ids.get(i + 1)).copied();
            (idx.map(|i| i + 1), ids.len(), prev, next)
        };
        let st = self.db.settings.clone();
        let key = if ps.song.path.is_empty() { format!("#song{}", ps.song.id) } else { ps.song.path.clone() };
        let analysis = self.analyzer.get(&key, ps.song.marks.end.max(ps.song.duration).max(1.0));
        let file_dur = analysis.as_ref().map(|a| a.duration).unwrap_or(ps.song.duration).max(ps.song.marks.end).max(1.0);
        if ps.song.duration <= 0.0 {
            ps.song.duration = file_dur;
        }
        let pos = ps.preview.pos();
        // suivi / boucle : la pré-écoute continue jusqu'à la fin réelle du fichier (au-delà du point Next).
        if ps.preview.playing() && pos >= file_dur {
            if ps.follow == 2 {
                let s = ps.song.marks.start;
                ps.preview.play(&self.monitor, &ps.song.path.clone(), s);
            } else {
                ps.preview.stop();
            }
        }
        if ps.follow == 1 && ps.preview.playing() {
            let span = ps.zoom.1 - ps.zoom.0;
            if pos > ps.zoom.1 || pos < ps.zoom.0 {
                ps.zoom = ((pos - span * 0.1).max(0.0), (pos - span * 0.1).max(0.0) + span);
            }
        }
        // Tout tient sur une page : écoute et points de mix en haut, réglages en dessous.
        // La forme d'onde profite de la hauteur ; dans une petite fenêtre, seule la page défile.
        let known = self.known_names();
        let KnownNames { styles: dyn_styles, languages: dyn_langs, families: jingle_families, groups: jingle_groups } = &*known;
        let dlg_title = if ps.is_jingle {
            let name = if ps.song.artist.trim().is_empty() {
                ps.song.title.trim().to_string()
            } else {
                format!("{} — {}", ps.song.artist.trim(), ps.song.title.trim())
            };
            if ps.bare() { tf!("RT Link - Points de mix : {name}") } else { tf!("RT Link - Jingle / Habillage : {name}") }
        } else {
            let name = if ps.song.artist.trim().is_empty() {
                ps.song.title.trim().to_string()
            } else {
                format!("{} - {}", ps.song.artist.trim(), ps.song.title.trim())
            };
            tf!("RT Link - Chanson : {name}")
        };
        // Ce que l'analyse remplit toute seule ne compte pas comme un changement.
        let was = (ps.song.clone(), ps.jingle_volume);
        dialog(&dlg_title, if can { vec2(1392.0, 880.0) } else { vec2(1392.0, 560.0) })
            .id(egui::Id::new("song_props"))
            .resizable(vec2(1046.0, if can { 520.0 } else { 420.0 }))
            .standalone()
            .open(&mut open)
            .show(ctx, |ui| {
            by_hand = ui.input(|i| i.pointer.any_down() || i.pointer.any_released() || !i.events.is_empty());
            let w = ui.available_width().max(1000.0);
            let body_h = (ui.available_height() - 130.0).max(200.0);
            let wave_h = if can { (body_h - 525.0).clamp(120.0, 420.0) } else { (body_h - 160.0).clamp(120.0, 900.0) };
            // Bandeau : pochette, titre, compteur et lecture.
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
                crate::views::draw_cover(ui.painter(), r, Some(&ps.song.display()));
                let (tr, _) = ui.allocate_exact_size(vec2((w - 64.0 - 468.0).max(200.0), 64.0), Sense::hover());
                let line = |a: f32, b: f32| Rect::from_x_y_ranges(tr.x_range(), (tr.top() + a)..=(tr.top() + b));
                let header_title = if ps.is_jingle {
                    if ps.song.artist.is_empty() {
                        ps.song.title.to_uppercase()
                    } else {
                        format!("{} — {}", ps.song.artist, ps.song.title).to_uppercase()
                    }
                } else {
                    format!("{} - {}", ps.song.artist, ps.song.title).to_uppercase()
                };
                left(ui.painter(), line(0.0, 26.0), &header_title, bold(17.0), TEXT());
                left(ui.painter(), line(26.0, 45.0), &ps.song.file_name(), reg(12.0), SOFT());
                left(ui.painter(), line(45.0, 63.0), &format!("{}  ·  {:.2} s", ps.song.path, file_dur), reg(11.0), MUTED());
                right(ui, |ui| {
                    let path = ps.song.path.clone();
                    let next_tip = match nav_pos {
                        Some(p) if !can => tf!("Suivant ({p}/{nav_total})"),
                        Some(p) => tf!("Sauver et passer au suivant ({p}/{nav_total})"),
                        None => t!("Sauver et passer au fichier suivant").into(),
                    };
                    let prev_tip = match nav_pos {
                        Some(p) if !can => tf!("Précédent ({p}/{nav_total})"),
                        Some(p) => tf!("Sauver et passer au précédent ({p}/{nav_total})"),
                        None => t!("Sauver et passer au fichier précédent").into(),
                    };
                    if btn(ui, Look::Neutral, G_DOWN, vec2(36.0, 44.0), next_id.is_some()).on_hover_text(next_tip).clicked() {
                        leave = true;
                        navigate_to = next_id;
                    }
                    if btn(ui, Look::Neutral, G_UP, vec2(36.0, 44.0), prev_id.is_some()).on_hover_text(prev_tip).clicked() {
                        leave = true;
                        navigate_to = prev_id;
                    }
                    if btn(ui, Look::Neutral, G_STOP, vec2(44.0, 44.0), true).on_hover_text(t!("Arrêter")).clicked() {
                        ps.preview.stop();
                    }
                    let look = if ps.preview.playing() { Look::Neutral } else { Look::Primary };
                    if btn(ui, look, G_PLAY, vec2(44.0, 44.0), true).on_hover_text(t!("Écouter depuis la position actuelle")).clicked() {
                        ps.preview.play(&self.monitor, &path, pos);
                    }
                    let (r, _) = ui.allocate_exact_size(vec2(148.0, 44.0), Sense::hover());
                    ui.painter().rect_filled(r, 8.0, FIELD());
                    center(ui.painter(), r, &fmt_mmss_cent(pos), mono(20.0), if ps.preview.playing() { ACCENT_TEXT() } else { TEXT() });
                    check(ui, &mut ps.autoplay, t!("AutoPlay")).on_hover_text(t!("Lance l'écoute au passage d'un fichier à l'autre et au clic sur la forme d'onde"));
                });
            });
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("props_page").max_height(body_h).auto_shrink([false, true]).show(ui, |ui| {
                // La barre de défilement garde sa place à droite.
                let w = w - 14.0;
                ui.set_width(w);
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                // ---------------- écoute et points de mix
                ui.horizontal(|ui| {
                    small_label(ui, t!("Pendant l'écoute"));
                    segmented(ui, &[(0usize, t!("Vue fixe")), (1, t!("Suivre l'audio")), (2, t!("Boucle"))], &mut ps.follow, 330.0, 3);
                    let help = if !can {
                        t!("Clic : se placer  ·  Molette : zoom")
                    } else if w >= 1300.0 {
                        t!("Clic : se placer  ·  Glisser un point : le déplacer  ·  Molette : zoom  ·  Clic droit : insérer un point")
                    } else {
                        t!("Glisser un point : le déplacer  ·  Molette : zoom  ·  Clic droit : insérer")
                    };
                    small_label(ui, help);
                    right(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let span = ps.zoom.1 - ps.zoom.0;
                        if mini(ui, G_RIGHT, t!("Vers la droite")) {
                            ps.zoom.0 = (ps.zoom.0 + span / 4.0).min((file_dur - span).max(0.0));
                            ps.zoom.1 = ps.zoom.0 + span;
                        }
                        if mini(ui, G_LEFT, t!("Vers la gauche")) {
                            ps.zoom.0 = (ps.zoom.0 - span / 4.0).max(0.0);
                            ps.zoom.1 = ps.zoom.0 + span;
                        }
                        if mini(ui, G_ZOOM_OUT, t!("Zoom arrière")) {
                            let c = (ps.zoom.0 + ps.zoom.1) / 2.0;
                            let span = (span * 2.0).min(file_dur);
                            ps.zoom = ((c - span / 2.0).max(0.0), ((c - span / 2.0).max(0.0) + span).min(file_dur.max(span)));
                        }
                        if mini(ui, G_ZOOM_IN, t!("Zoom avant")) {
                            let c = pos.clamp(ps.zoom.0, ps.zoom.1);
                            let span = (span / 2.0).max(2.0);
                            ps.zoom = ((c - span / 2.0).max(0.0), (c - span / 2.0).max(0.0) + span);
                        }
                        if btn(ui, Look::Ghost, t!("Tout"), vec2(0.0, 26.0), true).clicked() {
                            ps.zoom = (0.0, file_dur);
                        }
                    });
                });
                if let Some(e) = &self.monitor.error {
                    ui.colored_label(BAD(), e);
                }
                let (wr, wresp) = ui.allocate_exact_size(vec2(w, wave_h), Sense::click_and_drag());
                let (z0, z1) = ps.zoom;
                // Zoom molette centré sur le curseur / défilement horizontal (Maj+molette)
                if wresp.hovered() {
                    let (scroll_delta, shift) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.shift));
                    let span = (z1 - z0).max(0.1);
                    if scroll_delta.x.abs() > 0.1 || (shift && scroll_delta.y.abs() > 0.1) {
                        let d = if scroll_delta.x.abs() > scroll_delta.y.abs() { -scroll_delta.x } else { -scroll_delta.y };
                        let shift_s = (d as f64 / wr.width().max(1.0) as f64) * span;
                        let nz0 = (z0 + shift_s).clamp(0.0, (file_dur - span).max(0.0));
                        ps.zoom = (nz0, (nz0 + span).min(file_dur.max(span)));
                    } else if scroll_delta.y.abs() > 0.1 {
                        if let Some(pt) = ui.input(|i| i.pointer.hover_pos()) {
                            let frac = ((pt.x - wr.left()) / wr.width().max(1.0)).clamp(0.0, 1.0) as f64;
                            let t_at_cur = z0 + frac * span;
                            let factor = if scroll_delta.y > 0.0 { 0.94 } else { 1.06 };
                            let new_span = (span * factor).clamp(2.0, file_dur.max(2.0));
                            let nz0 = (t_at_cur - frac * new_span).clamp(0.0, (file_dur - new_span).max(0.0));
                            ps.zoom = (nz0, (nz0 + new_span).min(file_dur.max(new_span)));
                        }
                    }
                    // La molette règle le zoom : elle ne doit pas aussi faire défiler la page.
                    ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
                }
                let p = ui.painter().with_clip_rect(wr.intersect(ui.clip_rect()));
                p.rect_filled(wr, 8.0, FIELD());
                let (z0, z1) = ps.zoom;
                let x_at = |t: f64| wr.left() + ((t - z0) / (z1 - z0).max(0.01)) as f32 * wr.width();
                let t_at = |x: f32| z0 + ((x - wr.left()) / wr.width()) as f64 * (z1 - z0);
                // Zones d'intro et d'outro sous la forme d'onde.
                let m = &ps.song.marks;
                if m.intro > m.start {
                    p.rect_filled(Rect::from_x_y_ranges(x_at(m.start)..=x_at(m.intro), wr.y_range()), 0.0, INTRO().0.gamma_multiply(0.6));
                }
                if m.outro > 0.0 && m.end > m.outro {
                    p.rect_filled(Rect::from_x_y_ranges(x_at(m.outro)..=x_at(m.end), wr.y_range()), 0.0, OUTRO().0.gamma_multiply(0.6));
                }
                // Rampe Fade Out : ancrée sur le point Next (end), jamais sur l'Outro.
                let fade_from = m.end;
                let fade_room = (file_dur - fade_from).max(0.0);
                let fade_x = x_at(fade_from + ps.song.fade_out.min(fade_room));
                let mut fade_label = None;
                let fx0 = x_at(fade_from);
                if fade_x >= wr.left() && fx0 <= wr.right() {
                    let col_fade = FADE();
                    let held = ps.drag.is_some_and(|(d, _)| d == FADE_HANDLE);
                    if fade_x > fx0 + 1.0 {
                        let pts = vec![pos2(fx0, wr.top()), pos2(fade_x, wr.top()), pos2(fade_x, wr.bottom())];
                        p.add(egui::Shape::convex_polygon(pts, FADE().gamma_multiply(0.18), Stroke::NONE));
                        p.line_segment([pos2(fx0, wr.top() + 2.0), pos2(fade_x, wr.bottom() - 2.0)], Stroke::new(2.0_f32, col_fade));
                        p.line_segment([pos2(fade_x, wr.top()), pos2(fade_x, wr.bottom())], Stroke::new(if held { 3.0_f32 } else { 1.5 }, col_fade));
                    }
                    let fg = p.layout_no_wrap(tf!("Fade out {:.1}s", ps.song.fade_out), bold(10.0), INK());
                    let size = fg.size() + vec2(8.0, 2.0);
                    let x = (fade_x - size.x).max(fx0 + 2.0).min(wr.right() - size.x).max(wr.left());
                    let fr = Rect::from_min_size(pos2(x, wr.bottom() - 20.0), size);
                    p.rect_filled(fr, 3.0, col_fade);
                    p.galley(fr.min + vec2(4.0, 1.0), fg, INK());
                    fade_label = Some(fr);
                }
                // Rampe Fade In : du Début à la fin de la montée.
                let rise_from = ps.song.marks.start;
                let rise_room = (ps.song.marks.end - rise_from).max(0.0).min(15.0);
                let rise = ps.song.marks.fade_in.min(rise_room);
                let rise_x = x_at(rise_from + rise);
                let rx0 = x_at(rise_from);
                let mut rise_label = None;
                if rise > 0.05 && rise_x >= wr.left() && rx0 <= wr.right() {
                    let col_fade = FADE();
                    let held = ps.drag.is_some_and(|(d, _)| d == FADE_IN_HANDLE);
                    let pts = vec![pos2(rx0, wr.top()), pos2(rise_x, wr.top()), pos2(rx0, wr.bottom())];
                    p.add(egui::Shape::convex_polygon(pts, FADE().gamma_multiply(0.18), Stroke::NONE));
                    p.line_segment([pos2(rx0, wr.bottom() - 2.0), pos2(rise_x, wr.top() + 2.0)], Stroke::new(2.0_f32, col_fade));
                    p.line_segment([pos2(rise_x, wr.top()), pos2(rise_x, wr.bottom())], Stroke::new(if held { 3.0_f32 } else { 1.5 }, col_fade));
                    let fg = p.layout_no_wrap(tf!("Fade in {:.1}s", rise), bold(10.0), INK());
                    let size = fg.size() + vec2(8.0, 2.0);
                    let x = (rise_x - size.x).max(rx0 + 2.0).min(wr.right() - size.x).max(wr.left());
                    let fr = Rect::from_min_size(pos2(x, wr.bottom() - 20.0), size);
                    p.rect_filled(fr, 3.0, col_fade);
                    p.galley(fr.min + vec2(4.0, 1.0), fg, INK());
                    rise_label = Some(fr);
                }
                if let Some(a) = &analysis {
                    widgets::waveform(&p, wr.shrink2(vec2(0.0, 46.0)).translate(vec2(0.0, 14.0)), &a.peaks, z0, z1, pos, ACCENT_TEXT(), MUTED());
                }
                let mut label_rects: Vec<(usize, Rect)> = vec![];
                for i in 0..6 {
                    let v = mark_get(&ps.song.marks, i);
                    if v <= 0.0 && i != 0 {
                        continue;
                    }
                    let x = x_at(v);
                    if x < wr.left() - 1.0 || x > wr.right() + 1.0 {
                        continue;
                    }
                    let held = ps.drag.is_some_and(|(d, _)| d == i);
                    p.line_segment([pos2(x, wr.top()), pos2(x, wr.bottom())], Stroke::new(if held { 3.0_f32 } else { 1.5 }, mark_colors()[i]));
                    let lab_y = wr.top() + 4.0 + (i % 3) as f32 * 18.0;
                    // Le point tenu affiche sa position à côté de son nom.
                    let name = if held { format!("{}  {}", tr(MARK_NAMES[i]), fmt_mmss_cent(v)) } else { tr(MARK_NAMES[i]).to_string() };
                    let galley = p.layout_no_wrap(name, bold(10.0), INK());
                    let lw = galley.size().x + 8.0;
                    let lr = Rect::from_min_size(pos2(if x + lw > wr.right() { x - lw } else { x }, lab_y), galley.size() + vec2(8.0, 2.0));
                    p.rect_filled(lr, 3.0, mark_colors()[i]);
                    p.galley(lr.min + vec2(4.0, 1.0), galley, INK());
                    label_rects.push((i, lr));
                }
                let xp = x_at(pos);
                p.line_segment([pos2(xp, wr.top()), pos2(xp, wr.bottom())], Stroke::new(2.0_f32, TEXT()));
                p.text(wr.right_bottom() - vec2(8.0, 6.0), Align2::RIGHT_BOTTOM, format!("-{}", fmt_ms(ps.song.marks.end - pos)), mono(12.0), SOFT());

                // Point sous la souris : son étiquette d'abord, sinon la barre la plus proche.
                let hit = |pt: egui::Pos2| {
                    if !can {
                        return None;
                    }
                    label_rects.iter().rev().find(|(_, lr)| lr.expand(3.0).contains(pt)).map(|(i, _)| *i).or_else(|| {
                        if fade_label.is_some_and(|r| r.expand(3.0).contains(pt)) {
                            return Some(FADE_HANDLE);
                        }
                        if rise_label.is_some_and(|r| r.expand(3.0).contains(pt)) {
                            return Some(FADE_IN_HANDLE);
                        }
                        (0..6)
                            .filter(|i| mark_get(&ps.song.marks, *i) > 0.0 || *i == 0)
                            .map(|i| (i, (x_at(mark_get(&ps.song.marks, i)) - pt.x).abs()))
                            .chain(fade_label.map(|_| (FADE_HANDLE, (fade_x - pt.x).abs())))
                            .chain(rise_label.map(|_| (FADE_IN_HANDLE, (rise_x - pt.x).abs())))
                            .filter(|(_, d)| *d <= 8.0)
                            .min_by(|a, b| a.1.total_cmp(&b.1))
                            .map(|(i, _)| i)
                    })
                };
                if ps.drag.is_some() || wresp.hover_pos().and_then(&hit).is_some() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                // Le point se prend là où le bouton a été enfoncé : la souris a déjà bougé quand le
                // glissement est reconnu.
                let grab = if wresp.drag_started_by(egui::PointerButton::Primary) {
                    ui.input(|i| i.pointer.press_origin()).and_then(|pt| hit(pt).map(|i| {
                        let x = if i == FADE_HANDLE { fade_x } else if i == FADE_IN_HANDLE { rise_x } else { x_at(mark_get(&ps.song.marks, i)) };
                        (i, pt.x - x)
                    }))
                } else {
                    None
                };

                // Menu contextuel (clic droit) : supprimer le point cliqué ou insérer un point ici
                let ctx_id = ui.id().with("wave_ctx_pos");
                if wresp.secondary_clicked() {
                    if let Some(pt) = ui.input(|i| i.pointer.latest_pos()) {
                        let hit_mark = hit(pt).filter(|i| *i < FADE_HANDLE);
                        ui.data_mut(|d| d.insert_temp(ctx_id, (t_at(pt.x).clamp(0.0, file_dur), hit_mark)));
                    }
                }
                if can {
                wresp.context_menu(|ui| {
                    compact_menu(ui, 220.0);
                    let (t_ctx, hit_mark) = ui
                        .data_mut(|d| d.get_temp::<(f64, Option<usize>)>(ctx_id))
                        .unwrap_or((pos, None));
                    if let Some(mi) = hit_mark {
                        if mi != 0 && mi != 5 {
                            if menu_row(ui, tinted(Icon::Cross), &tf!("Supprimer « {} »", tr(MARK_NAMES[mi])), true) {
                                mark_set(&mut ps.song.marks, mi, 0.0, file_dur);
                                ui.close_menu();
                            }
                            ui.separator();
                        }
                    }
                    ui.label(RichText::new(tf!("Insérer à {}", fmt_mmss_cent(t_ctx))).font(bold(11.5)).color(ACCENT_TEXT()));
                    for i in 0..6 {
                        if menu_row(ui, (G_MARK, mark_colors()[i]), &tf!("Placer « {} » ici", tr(MARK_NAMES[i])), true) {
                            mark_put(&mut ps.song.marks, i, t_ctx, file_dur);
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ps.song.marks.fade_in > 0.05 {
                        if menu_row(ui, tinted(Icon::Cross), t!("Supprimer le fade in"), true) {
                            ps.song.marks.fade_in = 0.0;
                            ui.close_menu();
                        }
                    } else if menu_row(ui, (G_MARK, FADE()), t!("Ajouter un fade in"), rise_room > 0.1) {
                        ps.song.marks.fade_in = st.default_fade.max(2.0).min(rise_room);
                        ui.close_menu();
                    }
                    // Le fondu part du point Next : il lui faut du son après ce point.
                    let fade_max = fade_room.min(15.0);
                    if ps.song.fade_out > 0.05 {
                        if menu_row(ui, tinted(Icon::Cross), t!("Supprimer le fade out"), true) {
                            ps.song.fade_out = 0.0;
                            ui.close_menu();
                        }
                    } else if fade_max >= 0.5 {
                        if menu_row(ui, (G_MARK, FADE()), t!("Ajouter un fade out"), true) {
                            ps.song.fade_out = st.default_fade.max(2.0).min(fade_max);
                            ui.close_menu();
                        }
                    } else {
                        menu_row(ui, (G_MARK, FADE()), t!("Fade out : avancez « Next »"), false);
                    }
                });
                }

                // glisser un marqueur / cliquer pour se positionner
                if grab.is_some() {
                    ps.drag = grab;
                }
                if let (Some((i, off)), true, Some(pt)) = (ps.drag, wresp.dragged(), wresp.interact_pointer_pos()) {
                    let t = t_at(pt.x - off);
                    if i == FADE_HANDLE {
                        // Même plage et même pas que le curseur ; le fondu s'arrête avec le fichier.
                        if fade_room > 0.0 {
                            ps.song.fade_out = (((t - fade_from) * 10.0).round() / 10.0).clamp(0.0, fade_room.min(15.0));
                        }
                    } else if i == FADE_IN_HANDLE {
                        // Il reste au moins un dixième : de quoi le reprendre à la souris.
                        ps.song.marks.fade_in = (((t - rise_from) * 10.0).round() / 10.0).max(0.1).min(rise_room);
                    } else {
                        // À zéro, un point serait considéré comme absent ; seul le début peut y aller.
                        let min = if i == 0 { 0.0 } else { 0.01 };
                        mark_set(&mut ps.song.marks, i, t.max(min), file_dur);
                    }
                }
                if wresp.drag_stopped() {
                    ps.drag = None;
                }
                if wresp.clicked() {
                    if let Some(pt) = wresp.interact_pointer_pos() {
                        let t = t_at(pt.x).clamp(0.0, file_dur);
                        let path = ps.song.path.clone();
                        ps.preview.seek(&self.monitor, &path, t);
                        if ps.autoplay && !ps.preview.playing() {
                            ps.preview.play(&self.monitor, &path, t);
                        }
                    }
                }
                // Barre de défilement horizontale sous le spectre (quand zoomé)
                let (sz0, sz1) = ps.zoom;
                let s_span = (sz1 - sz0).max(0.1);
                if file_dur > 0.5 && s_span < file_dur * 0.999 {
                    let (sb_rect, sb_resp) = ui.allocate_exact_size(vec2(w, 10.0), Sense::click_and_drag());
                    let sp = ui.painter();
                    sp.rect_filled(sb_rect, 5.0, CARD());
                    let frac = (s_span / file_dur).clamp(0.04, 1.0) as f32;
                    let thumb_w = (frac * w).max(28.0);
                    let left_frac = (sz0 / file_dur).clamp(0.0, 1.0) as f32;
                    let thumb_x = (sb_rect.left() + left_frac * w).min(sb_rect.right() - thumb_w);
                    let thumb = Rect::from_min_size(pos2(thumb_x, sb_rect.top()), vec2(thumb_w, 10.0));
                    sp.rect_filled(thumb, 5.0, ACCENT_TEXT());
                    if sb_resp.clicked() || sb_resp.dragged() {
                        if let Some(pt) = sb_resp.interact_pointer_pos() {
                            let f = ((pt.x - sb_rect.left()) / w).clamp(0.0, 1.0) as f64;
                            let nz0 = (f * file_dur - s_span * 0.5).clamp(0.0, (file_dur - s_span).max(0.0));
                            ps.zoom = (nz0, (nz0 + s_span).min(file_dur));
                        }
                    }
                }
                ui.horizontal(|ui| {
                    let cw = (w - 5.0 * 8.0) / 6.0;
                    for i in 0..6 {
                        let v = mark_get(&ps.song.marks, i);
                        match mark_card(ui, cw, i, v, can) {
                            Some(MarkAct::Set(t)) => mark_set(&mut ps.song.marks, i, t, file_dur),
                            Some(MarkAct::Here) => mark_put(&mut ps.song.marks, i, pos, file_dur),
                            Some(MarkAct::Listen) => {
                                let path = ps.song.path.clone();
                                ps.preview.play(&self.monitor, &path, v);
                            }
                            None => {}
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if !can {
                        small_label(ui, &tf!("Fade out {:.1}s", ps.song.fade_out));
                        if ps.song.marks.fade_in > 0.05 {
                            small_label(ui, &tf!("Fade in {:.1}s", ps.song.marks.fade_in));
                        }
                    } else {
                    ui.label(t!("Fade out"));
                    ui.spacing_mut().slider_width = 130.0;
                    ui.add(egui::Slider::new(&mut ps.song.fade_out, 0.0..=15.0).step_by(0.1).suffix(" s"))
                        .on_hover_text(tf!("Courbe de fondu : {}", st.fade_curve.label()));
                    if btn(ui, Look::Ghost, t!("Prédéfini"), vec2(0.0, 28.0), true).on_hover_text(tf!("Revenir au fondu par défaut ({:.1} s)", st.default_fade)).clicked() {
                        ps.song.fade_out = st.default_fade;
                    }
                    ui.add_space(8.0);
                    ui.label(t!("Fade in"));
                    ui.add(egui::Slider::new(&mut ps.song.marks.fade_in, 0.0..=15.0).step_by(0.1).suffix(" s"));
                    ui.add_space(8.0);
                    if !ps.is_jingle {
                        let cuert_busy = self.w.cuert_rx.is_some();
                        if btn(ui, Look::Neutral, if cuert_busy { t!("CueRT...") } else { t!("Récupérer les points CueRT") }, vec2(0.0, 28.0), !cuert_busy)
                            .on_hover_text(t!("Récupérer les points de mix à partir de la base collaborative CueRT"))
                            .clicked()
                        {
                            let q = crate::cuert::CueQuery::from_song(&ps.song, true);
                            let existing = crate::cuert::has_mix_points(&ps.song.marks, ps.song.points, ps.song.duration);
                            let label = if ps.song.artist.is_empty() { ps.song.title.clone() } else { format!("{} - {}", ps.song.artist, ps.song.title) };
                            self.request_cuert(q, existing, label);
                        }
                    }
                    {
                        let busy = self.automix.sheet_busy;
                        if btn(ui, Look::Neutral, if busy { t!("Calcul...") } else { t!("Points auto") }, vec2(0.0, 28.0), !busy && !ps.song.path.is_empty())
                            .on_hover_text(t!("Calculer Début, Next et fondu d'après le son du fichier"))
                            .clicked()
                        {
                            self.automix.ask_sheet(&ps.song, if ps.is_jingle { Class::Jingle } else { Class::Song });
                            ps.dirty = true;
                        }
                    }
                    }
                    right(ui, |ui| {
                        ui.label(RichText::new(fmt_ms(ps.song.marks.end - ps.song.marks.start)).font(mono(14.0)).color(TEXT()));
                        small_label(ui, t!("Durée de diffusion"));
                    });
                });
                // ---------------- réglages, tous visibles
                if !can || ps.bare() {
                    return;
                }
                if ps.is_jingle {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        let room = w - 24.0;
                        props_section(ui, t!("Fiche du jingle / habillage"), room * 0.40, |ui, iw| {
                            let s = &mut ps.song;
                            form(ui, t!("Titre"), |ui| field(ui, &mut s.title, iw, "", false));
                            let half = (iw - 12.0) / 2.0;
                            ui.horizontal(|ui| {
                                form(ui, t!("Famille"), |ui| editable_combo(ui, "jfam", &mut s.artist, jingle_families, half));
                                form(ui, t!("Groupe"), |ui| editable_combo(ui, "jgrp", &mut s.album, jingle_groups, half));
                            });
                            form(ui, t!("Commentaire"), |ui| field(ui, &mut s.comment, iw, "", false));
                        });
                        props_section(ui, t!("Diffusion"), room * 0.25, |ui, _iw| {
                            let s = &mut ps.song;
                            check(ui, &mut s.enabled, t!("Actif (peut être tiré au sort)"));
                            ui.add_space(4.0);
                            small_label(ui, &tf!("Durée : {}", dur(if s.marks.end > 0.0 { s.marks.end - s.marks.start } else { file_dur })));
                            if let Some(lufs) = s.lufs {
                                small_label(ui, &tf!("Loudness mémorisé : {:.1} LUFS", lufs));
                            }
                            small_label(ui, t!("Niveau de diffusion : 100 % (normalisé LUFS si activé)"));
                        });
                        props_section(ui, t!("Quand le diffuser"), room * 0.33, |ui, iw| {
                            let s = &mut ps.song;
                            crate::airtime::edit(ui, iw, &mut s.months, &mut s.days, &mut s.hours);
                        });
                    });
                } else {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let room = w - 24.0;
                    props_section(ui, t!("Fiche"), room * 0.40, |ui, iw| {
                        let s = &mut ps.song;
                        let half = (iw - 12.0) / 2.0;
                        ui.horizontal(|ui| {
                            form(ui, t!("Interprète"), |ui| field(ui, &mut s.artist, half, "", false));
                            form(ui, t!("Titre"), |ui| field(ui, &mut s.title, half, "", false));
                        });
                        ui.horizontal(|ui| {
                            form(ui, t!("Album"), |ui| field(ui, &mut s.album, iw - 2.0 * (70.0 + 12.0), "", false));
                            form(ui, t!("Année"), |ui| year_edit(ui, &mut s.year, 70.0));
                            form(ui, "BPM", |ui| bpm_edit(ui, &mut s.bpm, 70.0));
                        });
                        // Quatre listes sur une ligne, ou deux par deux si la place manque.
                        let per_row = if iw >= 440.0 { 4 } else { 2 };
                        let q = (iw - 12.0 * (per_row - 1) as f32) / per_row as f32 - 6.0;
                        let mut lists = [
                            (t!("Langue"), "plang", &mut s.language, dyn_langs),
                            (t!("Style 1"), "pgen", &mut s.genre, dyn_styles),
                            (t!("Style 2"), "psty", &mut s.style, dyn_styles),
                            (t!("Style 3"), "pgen3", &mut s.genre3, dyn_styles),
                        ];
                        for row in lists.chunks_mut(per_row) {
                            ui.horizontal(|ui| {
                                for (label, id, value, options) in row.iter_mut() {
                                    form(ui, label, |ui| editable_combo(ui, id, value, options, q));
                                }
                            });
                        }
                        form(ui, t!("Commentaire"), |ui| field(ui, &mut s.comment, iw, "", false));
                    });
                    props_section(ui, t!("Rotation"), room * 0.27, |ui, iw| {
                        let s = &mut ps.song;
                        form(ui, &tf!("Appréciation (jouée par le générateur : {} à {})", st.gen_rating_min, st.gen_rating_max), |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                let star = ((iw - 46.0) / 10.0).min(26.0);
                                for v in 1..=10u8 {
                                    let (r, resp) = ui.allocate_exact_size(vec2(star, 26.0), Sense::click());
                                    let c = if v <= s.rating { ACCENT_TEXT() } else if resp.hovered() { MUTED() } else { RAISED_HOVER() };
                                    ui.painter().text(r.center(), Align2::CENTER_CENTER, G_STAR, icons(19.0), c);
                                    if resp.clicked() {
                                        s.rating = v;
                                    }
                                }
                                ui.add_space(6.0);
                                ui.label(RichText::new(format!("{}/10", s.rating)).font(mono(12.0)).color(TEXT()));
                            });
                        });
                        ui.spacing_mut().slider_width = (iw - 68.0).max(50.0);
                        form(ui, t!("Priorité (0-10)"), |ui| ui.add(egui::Slider::new(&mut s.weight, 0..=10)))
                            .on_hover_text(t!("Multiplie la chance d'être choisie ; une chanson peu jouée récemment reçoit un bonus de variété."));
                        ui.horizontal(|ui| {
                            check(ui, &mut s.enabled, t!("Active")).on_hover_text(t!("La chanson peut être diffusée"));
                            let prev_hit = s.hitlist;
                            check(ui, &mut s.hitlist, t!("Rotation Hits"));
                            if s.hitlist && !prev_hit {
                                let days = if s.hit_days > 0 { s.hit_days } else { st.hit_rotation_days.max(1) };
                                s.hit_days = days;
                                let until = Local::now().date_naive() + chrono::Duration::days(days as i64);
                                s.hit_until = until.format("%Y-%m-%d").to_string();
                            } else if !s.hitlist && prev_hit {
                                s.hit_until.clear();
                            }
                        });
                        if s.hitlist {
                            let mut days = if s.hit_days > 0 { s.hit_days } else { st.hit_rotation_days.max(1) };
                            let changed = form(ui, t!("Durée Rotation Hits"), |ui| {
                                ui.add(egui::DragValue::new(&mut days).range(1..=365).suffix(" j")).changed()
                            });
                            if changed || s.hit_until.is_empty() {
                                s.hit_days = days;
                                let until = Local::now().date_naive() + chrono::Duration::days(days as i64);
                                s.hit_until = until.format("%Y-%m-%d").to_string();
                            }
                            small_label(ui, &tf!("Redevient normale le {}", s.hit_until));
                        }
                        let last = chrono::DateTime::from_timestamp(s.last_play, 0)
                            .filter(|_| s.last_play > 0)
                            .map(|d| d.with_timezone(&Local).format("%d/%m/%Y %H:%M").to_string())
                            .unwrap_or_else(|| t!("jamais").into());
                        note(ui, &tf!("{} diffusion(s)  ·  dernière : {last}", s.plays));
                        if let Some(d) = chrono::DateTime::from_timestamp(s.added, 0).filter(|_| s.added > 0) {
                            note(ui, &tf!("Ajoutée à la base le {}", d.with_timezone(&Local).format("%d/%m/%Y")));
                        }
                    });
                    props_section(ui, t!("Quand la diffuser"), room * 0.33, |ui, iw| {
                        let s = &mut ps.song;
                        let half = (iw - 12.0) / 2.0 - 8.0;
                        ui.horizontal(|ui| {
                            form(ui, t!("Actif depuis"), |ui| date_edit(ui, "props_from", &mut s.active_from, half, t!("AAAA-MM-JJ")));
                            form(ui, t!("Expiration"), |ui| date_edit(ui, "props_until", &mut s.expiration, half, t!("Jamais")));
                        });
                        crate::airtime::edit(ui, iw, &mut s.months, &mut s.days, &mut s.hours);
                    });
                });
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if can && !ps.bare() {
                    let go = action(ui, Look::Ghost, G_FOLDER, t!("Remplacer le fichier"), true);
                    if let Some(f) = pick_audio(("sheet", ps.is_jingle, ps.song.id), go) {
                        ps.dirty = true;
                        let path = f.to_string_lossy().to_string();
                        ps.preview.stop();
                        if let Some(d) = crate::audio::quick_duration(&path) {
                            ps.song.path = path;
                            ps.song.duration = d;
                            ps.song.fade_out = st.default_fade;
                            (ps.song.lufs, ps.song.peak) = (None, None);
                            // Autre son : les anciens points ne valent plus rien.
                            ps.song.marks = Marks { end: d, ..Default::default() };
                            ps.song.points = Points::Todo;
                            ps.zoom = (0.0, d);
                            self.automix.ask_sheet(&ps.song, if ps.is_jingle { Class::Jingle } else { Class::Song });
                        } else {
                            self.status = tf!("Fichier audio illisible : {}", path);
                        }
                    }
                }
                if can && !ps.is_jingle && btn(ui, if ps.rename { Look::Primary } else { Look::Ghost }, t!("Titrer Interprète - Titre"), vec2(0.0, 34.0), true)
                    .on_hover_text(t!("À la sauvegarde, RT One renomme le fichier en Interprète et Titre de la chanson"))
                    .clicked()
                {
                    ps.rename = !ps.rename;
                }
                right(ui, |ui| {
                    if can && action(ui, Look::Primary, G_CHECK, t!("Sauver et fermer"), true) {
                        save = true;
                        close = true;
                    }
                    if can && action(ui, Look::Neutral, G_SAVE, t!("Sauver"), true) {
                        save = true;
                    }
                    if self.can_list && !ps.bare() && action(ui, Look::Neutral, G_APPEND, t!("Ajouter à la playlist"), true) {
                        leave = true;
                        let s = ps.song.clone();
                        let uid = self.db.new_id();
                        if ps.is_jingle {
                            self.added.push(PlaylistItem {
                                uid,
                                kind: ItemKind::Jingle,
                                title: s.title,
                                path: s.path,
                                marks: s.marks,
                                fade_out: s.fade_out,
                                volume: ps.jingle_volume,
                                note: if s.artist.is_empty() { s.album } else { format!("{} · {}", s.artist, s.album) },
                                lufs: s.lufs,
                                peak: s.peak,
                                ..Default::default()
                            });
                        } else {
                            self.added.push(PlaylistItem::from_song(&s, uid));
                        }
                    }
                    if btn(ui, Look::Ghost, if can { t!("Annuler") } else { t!("Fermer") }, vec2(0.0, 34.0), true).clicked() {
                        close = true;
                    }
                });
            });
        });
        // Le fondu d'entrée s'entend aussi ici.
        let from_start = ps.preview.pos() - ps.song.marks.start;
        ps.preview.gain(if from_start < 0.0 { 1.0 } else { crate::model::fade_in_gain(from_start, ps.song.marks.fade_in) });
        ps.dirty |= can && by_hand && was != (ps.song.clone(), ps.jingle_volume);
        save |= leave && (ps.dirty || ps.rename);
        if save {
            ps.dirty = false;
        } else if navigate_to.is_none() && (!open || close) && ps.dirty {
            ps.asking = true;
        }
        if ps.asking {
            match crate::dialog::ask_discard(ctx, "song_props", t!("Les changements de cette fiche n'ont pas été enregistrés : ils seront perdus.")) {
                Some(true) => (open, close) = (false, true),
                answer => {
                    ps.asking = answer.is_none();
                    (open, close) = (true, false);
                }
            }
        }
        // Lecture seule : les flèches passent d'une fiche à l'autre sans rien enregistrer.
        if let Some(at) = ps.news.filter(|_| save && can) {
            self.asks.push(Ask::NewsMarks { at, path: ps.song.path.clone(), marks: ps.song.marks.clone(), fade: ps.song.fade_out });
        } else if let Some(uid) = ps.line.filter(|_| save && can) {
            self.keep_line(uid, &ps.song);
        } else if save && can {
            self.keep_sheet(&mut ps);
        }
        if navigate_to.is_none() && (!open || close) {
            ps.preview.stop();
            return;
        }
        if let Some(id) = navigate_to {
            // La fiche demandée arrive de RT One : celle-ci reste affichée d'ici là.
            ps.preview.stop();
            self.asks.push(Ask::Sheet { id, jingle: ps.is_jingle, play: ps.autoplay });
        }
        self.w.props = Some(ps);
    }

    /// Styles, langues, familles et groupes déjà employés : relus toutes les deux secondes, et non à chaque image.
    fn known_names(&mut self) -> std::rc::Rc<KnownNames> {
        if let Some((at, k)) = &self.w.known {
            if at.elapsed().as_secs() < 2 {
                return k.clone();
            }
        }
        let k = std::rc::Rc::new(KnownNames {
            styles: all_styles(&self.db),
            languages: all_languages(&self.db),
            families: crate::windows::dedup_ci(self.db.jingles.iter().map(|j| j.family.clone())),
            groups: crate::windows::dedup_ci(self.db.jingles.iter().map(|j| j.group.clone())),
        });
        self.w.known = Some((std::time::Instant::now(), k.clone()));
        k
    }

    /// Points réglés sur une ligne de playlist sans fiche, qui les garde.
    pub fn keep_line(&mut self, uid: u64, s: &Song) {
        let Some(it) = self.list().iter_mut().find(|i| i.uid == uid) else {
            self.status = t!("Cette ligne n'est plus dans la playlist : points non sauvegardés").into();
            return;
        };
        (it.marks, it.fade_out, it.points) = (s.marks.clone(), s.fade_out, Points::Done);
        let it = it.clone();
        self.db.remember_bed(&it);
        self.status = tf!("Points de mix sauvegardés : {}", it.title);
    }

    /// « Sauver » : la fiche part vers RT One, qui l'enregistre dans sa base.
    fn keep_sheet(&mut self, ps: &mut PropsState) {
        let s = &mut ps.song;
        if ps.is_jingle {
            let old = self.db.jingles.iter().find(|j| j.id == s.id);
            s.points = saved_points(old.map(|j| (&j.marks, j.fade_out, j.points)), s);
        } else {
            let old = self.db.song(s.id);
            s.points = saved_points(old.map(|o| (&o.marks, o.fade_out, o.points)), s);
        }
        self.status = t!("Envoi de la fiche à RT One...").into();
        self.asks.push(Ask::Save { song: s.clone(), jingle: ps.is_jingle, rename: std::mem::take(&mut ps.rename) });
    }
}
