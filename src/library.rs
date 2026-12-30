//! Chansons, et choix de ce qui part dans la playlist ouverte.

use crate::app::{empty, App, View};
use crate::editor::target_note;
use crate::item;
use crate::kit::*;
use crate::protocol::*;
use crate::theme::*;
use rt_bricks::ai_view::{Wish, G_AI};
use crate::widgets::{col_widths, compact_menu, double_click, glyph, grid_row, header_row, menu_row, tinted, Cell, Icon, ROW_H};
use eframe::egui::{self, vec2, Color32, RichText, Sense, Ui};
use serde_json::Value;
use rt_bricks::clash::{self, Report};
use rt_bricks::dupes::Recent;
use std::collections::BTreeSet;

#[derive(Clone, PartialEq)]
struct Filter {
    artist: String,
    title: String,
    wide: String,
    style: String,
    language: String,
    year: (i32, i32),
    rating: (u8, u8),
    weight: u8,
    hits: bool,
    fresh: bool,
    letter: Option<char>,
    sort: usize,
    asc: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Filter { artist: String::new(), title: String::new(), wide: String::new(), style: String::new(), language: String::new(), year: (0, 0), rating: (1, 10), weight: 0, hits: false, fresh: false, letter: None, sort: 1, asc: true }
    }
}

/// Sélection d'une liste, avec Ctrl et Maj.
#[derive(Default)]
pub struct Picks {
    pub ids: BTreeSet<u64>,
    anchor: Option<u64>,
}

impl Picks {
    pub fn click(&mut self, ui: &Ui, id: u64, shown: &[u64]) {
        let (ctrl, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
        let pos = |x: u64| shown.iter().position(|y| *y == x);
        match (self.anchor.and_then(pos), pos(id)) {
            // La plage repart toujours du dernier clic simple : elle s'allonge et se raccourcit.
            (Some(a), Some(b)) if shift => {
                if !ctrl {
                    self.ids.clear();
                }
                self.ids.extend(&shown[a.min(b)..=a.max(b)]);
                return;
            }
            _ if ctrl => {
                if !self.ids.remove(&id) {
                    self.ids.insert(id);
                }
            }
            _ => self.ids = [id].into(),
        }
        self.anchor = Some(id);
    }
    /// Clic droit : la ligne visée, ou toute la sélection si elle en fait partie.
    pub fn aim(&mut self, id: u64) {
        if !self.ids.contains(&id) {
            (self.ids, self.anchor) = ([id].into(), Some(id));
        }
    }
    /// Ce qu'un filtre cache ne reste pas choisi sans être vu.
    pub fn keep(&mut self, shown: &[u64]) {
        if !self.ids.is_empty() {
            let seen: std::collections::HashSet<u64> = shown.iter().copied().collect();
            self.ids.retain(|id| seen.contains(id));
        }
    }
    /// Ctrl+A, hors saisie de texte.
    /// `free` : aucune fenêtre n'est ouverte par-dessus la liste.
    pub fn all_key(&mut self, ui: &Ui, shown: &[u64], free: bool) {
        if free && !ui.ctx().wants_keyboard_input() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::A)) {
            self.ids = shown.iter().copied().collect();
        }
    }
    /// Les choisis, dans l'ordre affiché.
    pub fn ordered(&self, shown: &[u64]) -> Vec<u64> {
        shown.iter().copied().filter(|i| self.ids.contains(i)).collect()
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Send {
    Append,
    Insert,
    /// Toujours la playlist ouverte, même quand la liste sert la file à l'antenne.
    ListAppend,
    ListInsert,
    /// À l'antenne, juste après l'objet en cours, ou à la fin.
    AirNext,
    AirLast,
}

#[derive(Default)]
pub struct Lib {
    f: Filter,
    /// Lignes retenues, et ce qui les a donné : refaites seulement quand cela change.
    rows: Vec<usize>,
    made: Option<(Filter, u32)>,
    ids: Vec<u64>,
    pub picks: Picks,
    opts: (u32, Vec<String>, Vec<String>),
    /// Position attendue par « Insérer » ou « Remplacer » (vrai).
    pub target: Option<(usize, bool)>,
    /// Avec `target` : ce qui est choisi passera sur le fond sonore.
    pub over: bool,
    /// Avec `target` : ce qui est choisi servira de fond sonore.
    pub bed: bool,
    /// Ce qui est choisi part dans la file à l'antenne, et non dans la playlist ouverte.
    pub air: bool,
}

impl Lib {
    /// Chansons affichées, dans leur ordre.
    pub fn shown(&self) -> Vec<u64> {
        self.ids.clone()
    }
    fn options(&mut self, c: &RemoteCatalog, no: u32) {
        if self.opts.0 != no || self.opts.1.is_empty() {
            let styles = c.genres.iter().cloned().chain(c.songs.iter().flat_map(|s| s.styles().map(String::from)));
            let langs = c.languages.iter().cloned().chain(c.songs.iter().map(|s| s.language.clone()));
            self.opts = (no, dedup_ci(styles), dedup_ci(langs));
        }
    }
    pub fn styles(&mut self, c: &RemoteCatalog, no: u32) -> Vec<String> {
        self.options(c, no);
        self.opts.1.clone()
    }
    pub fn languages(&mut self, c: &RemoteCatalog, no: u32) -> Vec<String> {
        self.options(c, no);
        self.opts.2.clone()
    }

    /// La liste est à refaire : ce qu'elle doit montrer a changé.
    pub fn again(&mut self) {
        self.made = None;
    }
    /// Devant de nouvelles chansons : les filtres pourraient en cacher.
    pub fn reset(&mut self) {
        self.f = Filter { sort: self.f.sort, asc: self.f.asc, ..Default::default() };
        self.picks = Default::default();
        self.again();
    }
    pub fn pick_all(&mut self) {
        self.picks.ids = self.ids.iter().copied().collect();
    }

    /// `red` : chansons à masquer, trop proches d'un autre passage.
    fn refresh(&mut self, c: &RemoteCatalog, no: u32, recent: Option<&Recent>, red: Option<&Report>) {
        if self.made.as_ref().is_some_and(|(f, n)| *f == self.f && *n == no) {
            return;
        }
        self.rows = search(&c.songs, &self.f);
        if let Some(r) = recent {
            self.rows.retain(|i| r.has(c.songs[*i].id));
        }
        if let Some(r) = red {
            self.rows.retain(|i| !r.has(c.songs[*i].id));
        }
        self.ids = self.rows.iter().map(|i| c.songs[*i].id).collect();
        self.picks.keep(&self.ids);
        self.made = Some((self.f.clone(), no));
    }
}

/// Jour d'un instant, « 26/12/2026 » ; vide s'il est inconnu.
fn day(t: i64) -> String {
    let d = chrono::DateTime::from_timestamp(t, 0).filter(|_| t > 0);
    d.map(|d| d.with_timezone(&chrono::Local).format("%d/%m/%Y").to_string()).unwrap_or_default()
}

fn search(songs: &[RemoteSong], f: &Filter) -> Vec<usize> {
    let low = |s: &str| plain(s.trim());
    // Des bornes à l'envers valent la même plage.
    let year = if f.year.0 > 0 && f.year.1 > 0 { (f.year.0.min(f.year.1), f.year.0.max(f.year.1)) } else { f.year };
    let rating = (f.rating.0.min(f.rating.1), f.rating.0.max(f.rating.1));
    let (a, t, w, st, la) = (low(&f.artist), low(&f.title), low(&f.wide), low(&f.style), low(&f.language));
    let now = chrono::Local::now().timestamp();
    let mut rows: Vec<usize> = (0..songs.len())
        .filter(|i| {
            let s = &songs[*i];
            (a.is_empty() || plain(&s.artist).contains(&a))
                && (t.is_empty() || plain(&s.title).contains(&t))
                && (w.is_empty() || plain(&format!("{} {} {} {} {}", s.artist, s.title, s.album, s.comment, s.path)).contains(&w))
                && (st.is_empty() || s.styles().iter().any(|x| low(x) == st))
                && (la.is_empty() || low(&s.language) == la)
                && (year.0 == 0 || s.year >= year.0)
                && (year.1 == 0 || (s.year > 0 && s.year <= year.1))
                // Sans appréciation (0) : avec les moins bien notées.
                && (rating.0..=rating.1).contains(&s.rating.max(1))
                && s.weight >= f.weight
                && (!f.hits || s.hitlist)
                && (!f.fresh || (s.enabled && now - s.last_play > 3 * 3600))
                && f.letter.is_none_or(|l| plain(s.artist.trim_start()).starts_with(l.to_ascii_lowercase()))
        })
        .collect();
    let num = |v: f64| (v * 1000.0) as i64;
    match f.sort {
        2 => rows.sort_by_cached_key(|i| plain(&songs[*i].title)),
        3 => rows.sort_by_cached_key(|i| plain(&songs[*i].language)),
        4 => rows.sort_by_cached_key(|i| songs[*i].styles().map(plain)),
        5 => rows.sort_by_key(|i| songs[*i].year),
        6 => rows.sort_by_key(|i| songs[*i].rating),
        7 => rows.sort_by_key(|i| songs[*i].weight),
        8 => rows.sort_by_key(|i| num(songs[*i].marks.intro_len())),
        9 => rows.sort_by_key(|i| num(songs[*i].marks.refrain_len())),
        10 => rows.sort_by_key(|i| num(songs[*i].marks.outro_len())),
        11 => rows.sort_by_key(|i| num(songs[*i].duration)),
        12 => rows.sort_by_key(|i| songs[*i].added),
        13 => rows.sort_by_key(|i| songs[*i].last_play),
        _ => rows.sort_by_cached_key(|i| (plain(&songs[*i].artist), plain(&songs[*i].title))),
    }
    if !f.asc {
        rows.reverse();
    }
    rows
}

/// Colonnes de la liste, dans l'ordre ; vide : toujours montrée.
const SONG_COLS: [&str; 14] = ["", "", "", "langue", "styles", "annee", "appreciation", "priorite", "intro", "refrain", "outro", "duree", "ajoutee", "diffusee"];

impl App {
    /// Menu des colonnes de la liste des chansons.
    pub fn columns_menu(&mut self, ui: &mut Ui) {
        let titles = [t!("Langue"), t!("Styles"), t!("^Année"), t!("^Appr."), t!("^Priorité"), t!("^Intro"), t!("^Refrain"), t!("^Outro"), t!("^Durée"), t!("^Ajoutée le"), t!("^Diffusée le")];
        let cols: Vec<(&str, &str)> = SONG_COLS[3..].iter().copied().zip(titles).collect();
        if rt_bricks::columns::menu(ui, &cols, &mut self.cfg.song_columns) {
            let _ = self.cfg.save();
        }
    }

    /// Où part ce qui est choisi, quand le direct est connecté.
    pub fn destination(&mut self, ui: &mut Ui) {
        if !self.air.ready {
            return;
        }
        right(ui, |ui| {
            let mut air = self.lib.air;
            ui.allocate_ui(vec2(270.0, 30.0), |ui| segmented(ui, &[(false, t!("Playlist ouverte")), (true, t!("À l'antenne"))], &mut air, 270.0, 2));
            small_label(ui, t!("Envoyer vers"));
            if air != self.lib.air {
                (self.lib.air, self.lib.target, self.lib.over, self.lib.bed) = (air, None, false, false);
            }
        });
    }

    /// Boutons « Ajouter » et « Insérer », pour la playlist ouverte ou la file à l'antenne.
    pub fn send_buttons(&mut self, ui: &mut Ui, count: usize) -> Option<Send> {
        let air = self.lib.air;
        let on = count > 0 && if air { self.air.ple.can_edit() } else { self.ple.can_edit() };
        let tip = if air { if self.air.ple.can_edit() { t!("Dans la file à l'antenne") } else { self.air_why() } } else if self.ple.can_edit() { t!("Dans la playlist ouverte") } else if self.ple.edit.is_some() { t!("La playlist ouverte est en lecture seule") } else { t!("Ouvrez d'abord une playlist") };
        let mut out = None;
        if btn(ui, Look::Primary, &format!("{G_APPEND}  {}", if air { t!("À l'antenne, à la fin") } else { t!("Ajouter à la playlist (bas)") }), vec2(0.0, 34.0), on).on_hover_text(tip).clicked() {
            out = Some(Send::Append);
        }
        let label = if self.lib.target.is_some_and(|t| t.1) { t!("Remplacer") } else if air { t!("À l'antenne, après la ligne choisie") } else { t!("Insérer") };
        if btn(ui, Look::Neutral, &format!("{G_INSERT}  {label}"), vec2(0.0, 34.0), on).on_hover_text(tip).clicked() {
            out = Some(Send::Insert);
        }
        out
    }

    pub fn send_menu(&self, ui: &mut Ui, count: usize) -> Option<Send> {
        let sfx = if count > 1 { format!(" ({count})") } else { String::new() };
        let mut out = None;
        if menu_row(ui, (G_APPEND, TEXT()), &tf!("Ajouter à la playlist (bas){sfx}"), self.ple.can_edit()) {
            out = Some(Send::ListAppend);
        }
        if menu_row(ui, tinted(Icon::Insert), &tf!("Insérer{sfx}"), self.ple.can_edit()) {
            out = Some(Send::ListInsert);
        }
        if self.air.ready {
            ui.separator();
            let mic = (glyph(Icon::Antenna), OK());
            for (label, how) in [(t!("À l'antenne, juste après"), Send::AirNext), (t!("À l'antenne, à la fin"), Send::AirLast)] {
                if menu_row(ui, mic, &format!("{label}{sfx}"), self.air.ple.can_edit()) {
                    out = Some(how);
                }
            }
        }
        if out.is_some() {
            ui.close_menu();
        }
        out
    }

    /// Le double-clic insère à la position demandée, sinon ajoute à la fin.
    pub fn double_send(&self) -> Send {
        if self.lib.target.is_some() { Send::Insert } else { Send::Append }
    }

    pub fn send(&mut self, mut new: Vec<Value>, how: Send) {
        if new.is_empty() {
            return;
        }
        // Le menu nomme la playlist : il ne met rien à l'antenne. Une place choisie dans la file ne la concerne pas.
        let list = matches!(how, Send::ListAppend | Send::ListInsert);
        let how = match how {
            Send::ListAppend => Send::Append,
            Send::ListInsert => Send::Insert,
            h => h,
        };
        let air = self.lib.air && !list;
        let aimed = how == Send::Insert && air == self.lib.air;
        if aimed && self.lib.target.is_some() && self.lib.bed {
            new.iter_mut().for_each(|i| {
                i["kind"] = "Bed".into();
                if let Some(o) = i.as_object_mut() {
                    o.remove("over_bed");
                }
            });
        } else if aimed && self.lib.target.is_some() && self.lib.over {
            new.iter_mut().for_each(|i| i["over_bed"] = true.into());
        }
        match how {
            Send::AirNext => return self.send_air(new, false, Some((0, false))),
            Send::AirLast => return self.send_air(new, true, None),
            _ if air => {
                if !self.air.ple.can_edit() {
                    return self.fail(self.air_why());
                }
                let target = self.take_target(aimed);
                self.send_air(new, how == Send::Append, target);
                // Demandé depuis la vue Direct : on y revient.
                if target.is_some() {
                    self.go(View::Live);
                }
                return;
            }
            _ => {}
        }
        if !self.ple.can_edit() {
            self.fail(if self.ple.edit.is_some() { t!("La playlist ouverte est en lecture seule") } else { t!("Ouvrez d'abord une playlist, puis choisissez quoi y mettre") });
            return;
        }
        let n = new.len();
        let target = self.take_target(aimed);
        match (how, target) {
            (Send::Insert, Some((at, true))) => {
                let rest = new.split_off(1);
                self.ple.replace(at, new.remove(0));
                if !rest.is_empty() {
                    self.ple.insert(at + 1, rest);
                }
            }
            (Send::Insert, _) => {
                let at = target.map(|t| t.0).or(self.ple.sel.map(|s| s + 1)).unwrap_or(usize::MAX);
                self.ple.insert(at, new);
            }
            _ => {
                self.ple.insert(usize::MAX, new);
            }
        }
        let list = self.ple.edit.as_ref().map(|e| item::text(e, "title").to_string()).unwrap_or_default();
        self.say(tf!("{n} objet(s) dans « {list} » : pensez à sauver"));
        // Demandé depuis l'éditeur : on y revient.
        if target.is_some() {
            self.view = View::Playlists;
        }
    }

    /// La place demandée ne sert qu'une fois ; un autre envoi la laisse en attente.
    fn take_target(&mut self, aimed: bool) -> Option<(usize, bool)> {
        if !aimed {
            return None;
        }
        (self.lib.over, self.lib.bed) = (false, false);
        self.lib.target.take()
    }

    pub fn songs_view(&mut self, ui: &mut Ui) {
        let cat = self.cat.clone();
        let rot = self.rotation();
        self.lib.refresh(&cat, self.cat_no, self.br.one.recent.as_ref(), rot.as_deref().filter(|_| self.lib.f.fresh));
        let free = !self.under_window(ui.ctx());
        self.lib.picks.all_key(ui, &self.lib.ids, free);
        let mut send = None;
        let mut double = None;
        // Fiche à ouvrir, et à écouter aussitôt ou non.
        let mut sheet: Option<(u64, bool)> = None;
        let nsel = self.lib.picks.ids.len();
        ui.horizontal(|ui| {
            title(ui, t!("Chansons"));
            small_label(ui, &tf!("{} titres", cat.songs.len()));
            ui.add_space(8.0);
            self.library_menus(ui);
            self.destination(ui);
        });
        ui.horizontal(|ui| {
            send = self.send_buttons(ui, nsel);
            if action(ui, Look::Ghost, G_HEADPHONES, t!("Pré-écouter"), nsel == 1 && self.connected) {
                sheet = self.lib.picks.ids.first().map(|id| (*id, true));
            }
            if action(ui, Look::Ghost, G_PROPS, t!("Propriétés"), nsel == 1 && self.connected) {
                sheet = self.lib.picks.ids.first().map(|id| (*id, false));
            }
            if action(ui, Look::Ghost, G_CHECK, t!("Modifier la sélection"), nsel > 0 && self.can_edit_songs()) {
                self.bulk_edit();
            }
            self.cue_button(ui);
            small_label(ui, &tf!("{nsel} sélectionnée(s)"));
        });
        target_note(ui, t!("une chanson"), self.lib.target, self.lib.over, self.lib.bed);
        self.adding_banner(ui);
        if let Some(r) = &rot {
            r.legend(ui, self.lib.f.fresh);
        } else if self.connected && self.rotation_missing() {
            small_label(ui, t!("Mettez RT One à jour pour voir en rouge les chansons en conflit de rotation."));
        }
        ui.add_space(4.0);
        if cat.songs.is_empty() {
            empty(ui, Icon::Note, if self.connected { t!("Aucune chanson dans la base de RT One.") } else { t!("Connectez-vous à RT One pour voir ses chansons.") });
            return;
        }
        let area = ui.available_rect_before_wrap();
        let side = if area.width() > 1200.0 { 264.0 } else { 236.0 };
        let list = area.with_max_x(area.right() - side - 12.0);
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("lib_list").max_rect(list), |ui| {
            let w = list.width() - 14.0;
            let full = w > 1160.0;
            let mut spec = if full {
                [30.0, -1.6, -1.9, 80.0, 170.0, 52.0, 48.0, 62.0, 58.0, 60.0, 58.0, 56.0, 82.0, 82.0]
            } else {
                [30.0, -1.5, -1.7, 0.01, 130.0, 48.0, 44.0, 0.01, 54.0, 0.01, 54.0, 52.0, 78.0, 78.0]
            };
            let spare = [0.0, 0.0, 0.0, 66.0, 110.0, 44.0, 44.0, 54.0, 54.0, 54.0, 54.0, 52.0, 78.0, 78.0];
            rt_bricks::columns::apply(ui, &SONG_COLS, &mut spec, &spare, self.cfg.song_columns.as_ref());
            let widths = col_widths(&spec, w);
            let titles = ["", t!("Interprète"), t!("Titre"), t!("Langue"), t!("Styles"), t!("^Année"), t!("^Appr."), t!("^Priorité"), t!("^Intro"), t!("^Refrain"), t!("^Outro"), t!("^Durée"), t!("^Ajoutée le"), t!("^Diffusée le")];
            let shown: Vec<&str> = titles.iter().zip(&widths).map(|(t, w)| if *w < 1.0 { "" } else { *t }).collect();
            if let Some(c) = header_row(ui, &shown, &widths, Some((self.lib.f.sort, self.lib.f.asc))) {
                // Une date se lit de la plus récente à la plus ancienne.
                self.lib.f.asc = if self.lib.f.sort == c { !self.lib.f.asc } else { c < 12 };
                self.lib.f.sort = c;
            }
            let h = ui.available_height() - 38.0;
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().id_salt("libgrid").max_height(h).auto_shrink([false, false]).show_rows(ui, ROW_H, self.lib.rows.len(), |ui, range| {
                for i in range {
                    let s = &cat.songs[self.lib.rows[i]];
                    let c = |c: Color32| if s.enabled { c } else { FAINT() };
                    // Trop proche d'un autre passage, elle est en rouge.
                    let red = rot.as_ref().filter(|r| r.has(s.id));
                    let name = |col: Color32| if red.is_some() { clash::RED() } else { c(col) };
                    let styles = s.styles().into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
                    let cells = [
                        Cell::icon((glyph(Icon::Note), name(K_SONG()))),
                        Cell::new(s.artist.to_uppercase()).bold().fg(name(TEXT())),
                        Cell::new(s.title.clone()).fg(name(SOFT())).star(s.hitlist),
                        Cell::new(s.language.clone()).fg(c(MUTED())),
                        Cell::new(styles).fg(c(MUTED())),
                        Cell::num(if s.year > 0 { s.year.to_string() } else { String::new() }).fg(c(MUTED())).center(),
                        Cell::num(s.rating.to_string()).fg(c(ACCENT_TEXT())).center(),
                        Cell::num(s.weight.to_string()).fg(c(K_AUDIO())).center(),
                        Cell::voice(s.marks.voice_shown().0, INTRO()),
                        Cell::num(dur(s.marks.refrain_len())).fg(c(MUTED())).center(),
                        Cell::voice(s.marks.voice_shown().1, OUTRO()),
                        Cell::num(dur(s.duration)).fg(c(TEXT())).center(),
                        Cell::num(day(s.added)).fg(c(MUTED())).center(),
                        Cell::num(day(s.last_play)).fg(c(SOFT())).center(),
                    ];
                    let mut resp = grid_row(ui, &cells, &widths, self.lib.picks.ids.contains(&s.id), ui.id().with(("song", s.id)));
                    if let Some(r) = red {
                        resp = resp.on_hover_ui_at_pointer(|ui| r.tip(ui, s.id));
                    }
                    if resp.clicked() {
                        self.lib.picks.click(ui, s.id, &self.lib.ids);
                    }
                    if double_click(ui, &resp) {
                        double = Some(s.id);
                    }
                    resp.context_menu(|ui| {
                        compact_menu(ui, 210.0);
                        self.lib.picks.aim(s.id);
                        send = self.send_menu(ui, self.lib.picks.ids.len()).or(send);
                        ui.separator();
                        if menu_row(ui, tinted(Icon::Headphones), t!("Pré-écouter"), self.connected) {
                            sheet = Some((s.id, true));
                            ui.close_menu();
                        }
                        if menu_row(ui, tinted(Icon::Props), t!("Propriétés"), self.connected) {
                            sheet = Some((s.id, false));
                            ui.close_menu();
                        }
                        if menu_row(ui, (G_AI, ACCENT_TEXT()), t!("Recherche IA"), self.lib.picks.ids.len() == 1 && self.ai_ready()) {
                            self.ask_ai(Wish::Song { id: Some(s.id), title: format!("{} - {}", s.artist, s.title) });
                            ui.close_menu();
                        }
                        ui.separator();
                        if menu_row(ui, (G_CHECK, SOFT()), t!("Modifier la sélection..."), self.can_edit_songs()) {
                            self.bulk_edit();
                            ui.close_menu();
                        }
                        if menu_row(ui, tinted(Icon::Cross), t!("Supprimer de la base"), self.can_delete_songs()) {
                            self.ask_delete_songs();
                            ui.close_menu();
                        }
                    });
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let bw = ((w - 26.0 * 2.0) / 27.0).floor();
                for c in std::iter::once(None).chain(('A'..='Z').map(Some)) {
                    let (r, resp) = ui.allocate_exact_size(vec2(bw, 26.0), Sense::click());
                    let sel = self.lib.f.letter == c;
                    ui.painter().rect_filled(r, 5.0, if sel { ACCENT() } else if resp.hovered() { RAISED_HOVER() } else { CARD() });
                    center(ui.painter(), r, &c.map_or("*".into(), |c| c.to_string()), bold(11.5), if sel { ON_ACCENT() } else { SOFT() });
                    if resp.clicked() {
                        self.lib.f.letter = c;
                    }
                }
            });
        });

        let panel = area.with_min_x(area.right() - side);
        ui.painter().rect_filled(panel, 10.0, PANEL());
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("lib_side").max_rect(panel.shrink(14.0)), |ui| {
            egui::ScrollArea::vertical().id_salt("lib_side").auto_shrink([false, false]).show(ui, |ui| self.filters(ui, &cat, side - 40.0));
        });

        let make = |ids: &[u64]| -> Vec<Value> { ids.iter().filter_map(|id| cat.songs.iter().find(|s| s.id == *id)).map(item::song).collect() };
        if let Some(how) = send {
            let ids = self.lib.picks.ordered(&self.lib.ids);
            self.send(make(&ids), how);
        } else if let Some(id) = double {
            self.send(make(&[id]), self.double_send());
        }
        if let Some((id, play)) = sheet {
            self.open_sheet_in(false, id, play, self.lib.shown());
        }
    }

    fn filters(&mut self, ui: &mut Ui, cat: &RemoteCatalog, w: f32) {
        let any = |l: Vec<String>| -> Vec<String> { std::iter::once(String::new()).chain(l).collect() };
        let styles = any(self.lib.styles(cat, self.cat_no));
        let langs = any(self.lib.languages(cat, self.cat_no));
        let half = (w - 10.0) / 2.0;
        let n = self.lib.rows.len();
        let f = &mut self.lib.f;
        ui.horizontal(|ui| {
            heading(ui, t!("Filtres"));
            right(ui, |ui| {
                ui.label(RichText::new(tf!("{n} résultat(s)")).font(bold(12.0)).color(ACCENT_TEXT()));
            });
        });
        form(ui, t!("Interprète"), |ui| field(ui, &mut f.artist, w, "", false));
        form(ui, t!("Titre"), |ui| field(ui, &mut f.title, w, "", false));
        form(ui, t!("Recherche étendue"), |ui| field(ui, &mut f.wide, w, t!("Album, commentaire, fichier..."), false));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            form(ui, t!("Style"), |ui| combo_str(ui, "fgen", &mut f.style, &styles, half));
            form(ui, t!("Langue"), |ui| combo_str(ui, "flang", &mut f.language, &langs, half));
        });
        form(ui, t!("Année"), |ui| {
            ui.horizontal(|ui| {
                year_edit(ui, &mut f.year.0, 64.0);
                ui.label("–");
                year_edit(ui, &mut f.year.1, 64.0);
            });
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            form(ui, t!("Appréciation"), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add_sized(vec2(42.0, 28.0), egui::DragValue::new(&mut f.rating.0).range(1..=10));
                    ui.label("–");
                    ui.add_sized(vec2(42.0, 28.0), egui::DragValue::new(&mut f.rating.1).range(1..=10));
                });
            });
            form(ui, t!("Priorité min."), |ui| ui.add_sized(vec2(56.0, 28.0), egui::DragValue::new(&mut f.weight).range(0..=10)));
        });
        check(ui, &mut f.hits, t!("Rotation Hits"));
        check(ui, &mut f.fresh, t!("Exclure les chansons récemment diffusées, inactives ou en conflit de rotation"));
        if btn(ui, Look::Neutral, t!("Annuler la recherche"), vec2(w, 32.0), true).clicked() {
            *f = Filter { sort: f.sort, asc: f.asc, ..Default::default() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recherche_et_tri() {
        let s = |id, artist: &str, title: &str, year| RemoteSong { id, artist: artist.into(), title: title.into(), year, rating: 5, enabled: true, ..Default::default() };
        let l = [s(1, "Zoé", "Été", 1990), s(2, "abba", "Voulez", 1979), s(3, "ABBA", "Dancing", 1976)];
        let ids = |f: &Filter| search(&l, f).iter().map(|i| l[*i].id).collect::<Vec<_>>();
        assert_eq!(ids(&Filter::default()), [3, 2, 1]);
        assert_eq!(ids(&Filter { artist: "ZOÉ".into(), ..Default::default() }), [1]);
        assert_eq!(ids(&Filter { title: "ete".into(), ..Default::default() }), [1]);
        let l = [s(1, "Édith", "Foule", 0), s(2, "Eno", "By", 1975)];
        let ids = |f: &Filter| search(&l, f).iter().map(|i| l[*i].id).collect::<Vec<_>>();
        assert_eq!(ids(&Filter { letter: Some('E'), ..Default::default() }), [1, 2]);
        // Sans année, elle n'est pas « avant 1989 ». Des bornes à l'envers ne cachent pas tout.
        assert_eq!(ids(&Filter { year: (0, 1989), ..Default::default() }), [2]);
        assert_eq!(ids(&Filter { year: (1980, 1970), rating: (10, 1), ..Default::default() }), [2]);
        let l = [s(1, "Zoé", "Été", 1990), s(2, "abba", "Voulez", 1979), s(3, "ABBA", "Dancing", 1976)];
        let ids = |f: &Filter| search(&l, f).iter().map(|i| l[*i].id).collect::<Vec<_>>();
        assert_eq!(ids(&Filter { year: (0, 1980), sort: 5, asc: false, ..Default::default() }), [2, 3]);
        assert_eq!(ids(&Filter { letter: Some('A'), ..Default::default() }), [3, 2]);
    }
}
