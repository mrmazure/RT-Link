//! Ajout de chansons à la base de RT One, et ce qui se fait sur une sélection : modifier, supprimer.
//!
//! Tout se décide ici avant l'envoi : les fichiers sont lus sur ce PC et comparés à une base fraîche, avec le même
//! code que RT One (`one/src/dupes.rs`). Seules les chansons vraiment nouvelles partent, une à la fois ; un doublon
//! attend une réponse. RT One range le fichier et crée la fiche.

use crate::app::{App, View, PICK};
use crate::bridge::{file_name, song_of};
use crate::client::Res;
use crate::kit::*;
use crate::protocol::*;
use crate::theme::*;
use eframe::egui::{self, vec2, RichText, Ui};
use rt_bricks::automix::Points;
use rt_bricks::bulk::Bulk;
use rt_bricks::dupes::{sort, Choice, Dupe, Found, Index, Recent};
use rt_bricks::model::Song;
use rt_bricks::pick::{self, Kind};
use rt_bricks::remote;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// Formats que RT One reçoit.
const AUDIO: [&str; 6] = ["mp3", "wav", "flac", "ogg", "m4a", "aac"];
/// Les numéros donnés ici commencent là ; ceux de RT One sont plus petits.
const OWN: u64 = 1 << 52;

struct Job {
    song: Song,
    replace: Option<u64>,
    /// Le même à chaque essai : RT One reconnaît un envoi répété.
    key: String,
    tries: u8,
}

enum Read {
    Progress(String),
    /// Fichiers lus, et le nom de ceux qui sont illisibles.
    Done(Vec<Found>, Vec<String>, Box<Res<RemoteCatalog>>),
}

/// Ce que RT One vient de faire sur ses chansons.
pub enum LibWhat {
    Look,
    Edited,
    Deleted(Vec<u64>),
}

#[derive(Default)]
pub struct Adding {
    reader: Option<Receiver<Read>>,
    reading: String,
    jobs: VecDeque<Job>,
    busy: Option<Job>,
    wait: Option<Instant>,
    failed: Vec<(Job, String)>,
    done: usize,
    total: usize,
    pub dupes: Vec<Dupe>,
    /// Chansons nouvelles de cet ajout, et le numéro que RT One leur a donné.
    fresh: HashMap<u64, Song>,
    real: HashMap<u64, u64>,
    /// Arrivées, pas encore montrées dans la liste.
    arrived: Vec<Song>,
    shown: Option<Instant>,
    /// Chansons dont RT One calcule encore les points de mix.
    todo: BTreeSet<u64>,
    looks: u32,
    looked: Option<Instant>,
    looking: bool,
    /// « Modifier la sélection » et les chansons choisies à son ouverture.
    bulk: Option<(Bulk, Vec<u64>)>,
    delete: Vec<u64>,
}

impl Adding {
    fn idle(&self) -> bool {
        self.jobs.is_empty() && self.busy.is_none()
    }
    /// Chansons pas encore arrivées dans RT One.
    pub fn left(&self) -> usize {
        self.jobs.len() + self.busy.is_some() as usize
    }
    /// Les mêmes, avec celles que RT One a refusées et qui attendent « Réessayer ».
    pub fn missing(&self) -> usize {
        self.left() + self.failed.len()
    }
    /// Même RT One, nouvelle liaison : l'envoi coupé recommence, avec la même clé.
    pub fn relink(&mut self) {
        if let Some(j) = self.busy.take() {
            self.jobs.push_front(j);
        }
        (self.wait, self.looking) = (None, false);
    }
}

fn read_files(from: Vec<PathBuf>, fade: f64, tell: impl Fn(String) -> bool) -> Option<(Vec<Found>, Vec<String>)> {
    let (mut dirs, mut files): (Vec<_>, Vec<_>) = from.into_iter().partition(|p| p.is_dir());
    let mut seen = std::collections::HashSet::new();
    while let Some(d) = dirs.pop() {
        // Un raccourci de dossier peut ramener plus haut : chaque dossier n'est lu qu'une fois.
        if !std::fs::canonicalize(&d).is_ok_and(|real| seen.insert(real)) {
            continue;
        }
        if !tell(tf!("Lecture du dossier {}", d.display())) {
            return None;
        }
        for p in std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()) {
            if p.is_dir() { dirs.push(p) } else { files.push(p) }
        }
    }
    files.retain(|p| p.extension().is_some_and(|e| AUDIO.contains(&e.to_string_lossy().to_lowercase().as_str())));
    files.sort();
    files.dedup();
    let (total, mut out, mut bad) = (files.len(), vec![], vec![]);
    for (i, f) in files.iter().enumerate() {
        let path = f.to_string_lossy().to_string();
        if !tell(tf!("Analyse {}/{total} : {}", i + 1, file_name(&path))) {
            return None;
        }
        let f = rt_bricks::editors::read_song(&path, &path, fade);
        // RT One refuserait un fichier illisible : inutile de l'envoyer.
        if f.song.duration > 0.0 {
            out.push(f);
        } else {
            bad.push(file_name(&path).to_string());
        }
    }
    Some((out, bad))
}

impl App {
    /// Pourquoi l'ajout n'est pas possible maintenant.
    fn cannot_add(&self) -> Option<&'static str> {
        if !self.connected {
            Some(t!("Connectez-vous d'abord à RT One"))
        } else if !self.me.songs.add {
            Some(t!("Votre compte n'a pas le droit « Ajouter à la base » (RT One, Configuration > Contrôle à distance)"))
        } else if self.adding.reader.is_some() || !self.adding.dupes.is_empty() || !self.adding.idle() {
            // Un second ajout pendant l'envoi ne verrait pas les chansons encore en route.
            Some(t!("Un ajout est déjà en cours"))
        } else {
            None
        }
    }

    /// Lit ces fichiers, et ces dossiers avec tout ce qu'ils contiennent.
    pub fn add_songs(&mut self, from: Vec<PathBuf>) {
        if let Some(why) = self.cannot_add() {
            return self.fail(why);
        }
        let (tx, rx) = channel();
        let (fade, base, ctx) = (self.cat.mix.default_fade, self.api.fresh_catalog(), self.api.ctx().clone());
        std::thread::spawn(move || {
            let tell = |s| {
                ctx.request_repaint();
                tx.send(Read::Progress(s)).is_ok()
            };
            if let Some((found, bad)) = read_files(from, fade, tell) {
                // Relue maintenant : quelqu'un d'autre a pu ajouter des chansons depuis.
                let _ = tx.send(Read::Done(found, bad, Box::new(base())));
                ctx.request_repaint();
            }
        });
        self.adding.reader = Some(rx);
        self.adding.reading = t!("Lecture des fichiers...").into();
        self.view = View::Songs;
    }

    pub fn tick_adding(&mut self) {
        let mut read = None;
        if let Some(rx) = &self.adding.reader {
            for m in rx.try_iter() {
                match m {
                    Read::Progress(s) => self.adding.reading = s,
                    Read::Done(f, bad, cat) => read = Some((f, bad, cat)),
                }
            }
        }
        if let Some((found, bad, cat)) = read {
            self.adding.reader = None;
            match *cat {
                Ok(c) => {
                    self.set_catalog(c);
                    self.songs_found(found, bad);
                }
                Err(e) => self.fail(tf!("Aucune chanson ajoutée, la base de RT One n'a pas pu être relue : {}", e.msg)),
            }
        }
        if self.adding.busy.is_none() && self.connected && self.adding.wait.is_none_or(|t| t.elapsed() > Duration::from_secs(4)) {
            if let Some(mut j) = self.adding.jobs.pop_front() {
                // La chanson à remplacer vient de ce même ajout : elle a son vrai numéro si elle est arrivée.
                j.replace = j.replace.and_then(|id| if id < OWN { Some(id) } else { self.adding.real.get(&id).copied() });
                self.api.add_song(j.song.path.clone(), j.replace, j.key.clone());
                self.adding.busy = Some(j);
            }
        }
        let a = &mut self.adding;
        if !a.arrived.is_empty() && (a.idle() || a.shown.is_none_or(|t| t.elapsed() > Duration::from_secs(2))) {
            a.shown = Some(Instant::now());
            let songs = std::mem::take(&mut a.arrived);
            let ids: Vec<u64> = songs.iter().map(|s| s.id).collect();
            self.put_songs(songs);
            self.br.one.recent.get_or_insert_with(Default::default).put(ids, []);
            self.lib.again();
        }
        let a = &mut self.adding;
        if self.connected && !a.todo.is_empty() && !a.looking && a.looks < 60 && a.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(6)) {
            (a.looking, a.looked, a.looks) = (true, Some(Instant::now()), a.looks + 1);
            self.api.look_songs(a.todo.iter().copied().take(50).collect());
        }
    }

    fn songs_found(&mut self, found: Vec<Found>, bad: Vec<String>) {
        let db = &mut self.br.one.db;
        let index = Index::build(&db.songs, true);
        let (fresh, dupes, same) = sort(found, index, || db.new_id());
        let mut say = vec![tf!("{} chanson(s) à envoyer", fresh.len())];
        for (n, t) in [(same.len(), t!("fichier(s) déjà dans la base")), (dupes.len(), t!("doublon(s) à vérifier")), (bad.len(), t!("fichier(s) illisible(s)"))] {
            if n > 0 {
                say.push(format!("{n} {t}"));
            }
        }
        if bad.is_empty() {
            self.say(say.join("  ·  "));
        } else {
            let more = if bad.len() > 3 { "..." } else { "" };
            self.fail(format!("{} : {}{more}", say.join("  ·  "), bad.iter().take(3).cloned().collect::<Vec<_>>().join(", ")));
            rt_bricks::logger::log("WARN", &format!("Fichiers illisibles, pas ajoutés : {}", bad.join(", ")));
        }
        if !fresh.is_empty() || !same.is_empty() {
            let mut r = Recent::default();
            r.put([], same);
            self.br.one.recent = Some(r);
            self.lib.reset();
        }
        self.adding.fresh = fresh.iter().map(|s| (s.id, s.clone())).collect();
        self.adding.real.clear();
        self.adding.dupes = dupes;
        fresh.into_iter().for_each(|s| self.queue_song(s, None));
    }

    fn queue_song(&mut self, song: Song, replace: Option<u64>) {
        if self.adding.idle() {
            (self.adding.done, self.adding.total) = (0, 0);
        }
        let key = format!("{}-{}", self.me.username, chrono::Local::now().timestamp_nanos_opt().unwrap_or(0) as u64 ^ self.br.one.db.new_id());
        self.adding.total += 1;
        self.adding.jobs.push_back(Job { song, replace, key, tries: 0 });
    }

    /// Applique les réponses données pour les doublons.
    fn settle_dupes(&mut self, dupes: Vec<Dupe>) {
        let (mut kept, mut n) = (vec![], [0; 3]);
        for d in dupes {
            match d.choice {
                Choice::Keep => {
                    n[2] += 1;
                    kept.extend((d.old < OWN).then_some(d.old));
                }
                Choice::Replace => {
                    n[0] += 1;
                    self.queue_song(d.new, Some(d.old));
                }
                Choice::Both => {
                    n[1] += 1;
                    self.queue_song(d.new, None);
                }
            }
        }
        // Celles de la base sont montrées aussi : c'est peut-être leur fiche qui est à corriger.
        if self.br.one.recent.is_none() {
            self.lib.reset();
        }
        self.br.one.recent.get_or_insert_with(Default::default).put([], kept);
        self.lib.again();
        self.say(tf!("Doublons : {} à remplacer, {} à ajouter, {} laissée(s) de côté", n[0], n[1], n[2]));
    }

    pub fn song_added(&mut self, res: Res<Song>) {
        let Some(mut j) = self.adding.busy.take() else { return };
        self.adding.wait = None;
        match res {
            Ok(s) => {
                // Pas besoin de redemander à RT One un son qui vient d'ici.
                remote::alias(&s.path, &j.song.path);
                self.br.is_there(&s.path);
                let a = &mut self.adding;
                a.done += 1;
                a.real.insert(j.song.id, s.id);
                if s.points == Points::Todo {
                    a.todo.insert(s.id);
                    // Pendant un gros envoi aussi, les points déjà calculés sont demandés.
                    a.looks = 0;
                    a.looked.get_or_insert_with(Instant::now);
                }
                a.arrived.push(s);
                self.stale = self.stale || self.cat_busy;
            }
            // Liaison coupée : le même envoi reprendra.
            Err(e) if e.code == 0 && j.tries < 5 => {
                j.tries += 1;
                self.fail(tf!("{} : {} Nouvel essai dans quelques secondes.", file_name(&j.song.path), e.msg));
                self.adding.wait = Some(Instant::now());
                self.adding.jobs.push_front(j);
                return;
            }
            Err(e) => {
                self.fail(tf!("{} n'a pas été ajoutée : {}", file_name(&j.song.path), e.msg));
                // Un refus qui vaudrait pour toutes : les autres ne partent pas pour rien.
                let all = matches!(e.code, 401 | 403 | 404);
                self.adding.failed.push((j, e.msg.clone()));
                if all {
                    let rest = std::mem::take(&mut self.adding.jobs);
                    self.adding.failed.extend(rest.into_iter().map(|j| (j, e.msg.clone())));
                }
            }
        }
        let a = &self.adding;
        if a.idle() && a.done > 0 && !self.msg_bad {
            self.say(tf!("{} chanson(s) envoyée(s) dans la base de RT One", a.done));
        }
    }

    /// Fiches reçues de RT One : la liste et les fenêtres les prennent.
    pub fn put_songs(&mut self, songs: Vec<Song>) {
        let new: Vec<_> = songs.into_iter().map(crate::bridge::remote_song).collect();
        let ids: Vec<u64> = new.iter().map(|s| s.id).collect();
        {
            // Sans recopier la base, qui peut être longue.
            let all = &mut Rc::make_mut(&mut self.cat).songs;
            let at: HashMap<u64, usize> = all.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
            for s in new {
                match at.get(&s.id) {
                    Some(i) => all[*i] = s,
                    None => all.push(s),
                }
            }
        }
        // Au-delà, tout redonner aux fenêtres va plus vite.
        if ids.len() > 40 {
            self.cat_no += 1;
            return self.feed_bricks();
        }
        ids.into_iter().for_each(|id| self.feed_one(false, id));
    }

    pub fn library_done(&mut self, what: LibWhat, res: Res<Vec<Song>>) {
        if matches!(what, LibWhat::Look) {
            self.adding.looking = false;
        }
        let songs = match res {
            Ok(l) => l,
            Err(_) if matches!(what, LibWhat::Look) => return,
            Err(e) => return self.fail(tf!("Rien n'a été changé dans RT One : {}", e.msg)),
        };
        self.stale = self.stale || self.cat_busy;
        match what {
            LibWhat::Look => {
                let ready: Vec<Song> = songs.into_iter().filter(|s| s.points != Points::Todo).collect();
                ready.iter().for_each(|s| _ = self.adding.todo.remove(&s.id));
                if !ready.is_empty() {
                    self.put_songs(ready);
                }
            }
            LibWhat::Edited => {
                self.say(tf!("{} chanson(s) modifiée(s) dans RT One", songs.len()));
                self.put_songs(songs);
            }
            LibWhat::Deleted(ids) => {
                let mut cat = (*self.cat).clone();
                cat.songs.retain(|s| !ids.contains(&s.id));
                ids.iter().for_each(|id| _ = self.adding.todo.remove(id));
                self.set_catalog(cat);
                self.lib.picks.ids.retain(|id| !ids.contains(id));
                self.say(tf!("{} chanson(s) supprimée(s) de la base de RT One", ids.len()));
            }
        }
    }

    /// Autre connexion : ce qui n'est pas parti ne vaut que pour l'ancienne.
    pub fn forget_adding(&mut self) {
        let left = self.adding.left();
        self.adding = Adding::default();
        self.cue = Default::default();
        self.br.one.recent = None;
        self.lib.again();
        if left > 0 {
            rt_bricks::logger::log("INFO", &format!("Ajout de chansons abandonné : {left} pas envoyée(s)"));
        }
    }

    fn add_picked(&mut self, v: Vec<PathBuf>) {
        if !v.is_empty() {
            self.add_songs(v);
        }
    }

    /// `only` : les fichiers des seules chansons à garder.
    fn export_songs(&mut self, only: Option<std::collections::HashSet<String>>) {
        self.pick(pick::new(PICK).add_filter("CSV", &["csv"]).set_file_name("chansons.csv"), Kind::Save, |app, v| {
            if let Some(p) = v.into_iter().next() {
                app.say(t!("Export de la liste des chansons..."));
                app.api.export_csv(p, only);
            }
        });
    }

    // ------------------------------------------------------------ vue Chansons
    pub fn library_menus(&mut self, ui: &mut Ui) {
        let name = |s: &str| RichText::new(format!("{s}  {G_DOWN}")).font(bold(12.0)).color(SOFT());
        let why = self.cannot_add();
        let n = self.lib.picks.ids.len();
        ui.scope(|ui| {
            ui.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
            ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::NONE;
            ui.menu_button(name(t!("Chansons")), |ui| {
                let tip = why.unwrap_or_default();
                if ui.add_enabled(why.is_none(), egui::Button::new(t!("Ajouter Chansons depuis un dossier..."))).on_disabled_hover_text(tip).clicked() {
                    ui.close_menu();
                    self.pick(pick::new(PICK), Kind::Folder, |app, v| app.add_picked(v));
                }
                if ui.add_enabled(why.is_none(), egui::Button::new(t!("Ajout Chansons depuis fichiers..."))).on_disabled_hover_text(tip).clicked() {
                    ui.close_menu();
                    self.pick(pick::audio(PICK), Kind::Files, |app, v| app.add_picked(v));
                }
            });
            ui.menu_button(name(t!("Modifier")), |ui| {
                if ui.add_enabled(n == 1 && self.connected, egui::Button::new(t!("Propriétés de la chanson"))).clicked() {
                    if let Some(id) = self.lib.picks.ids.first().copied() {
                        self.open_sheet_in(false, id, false, self.lib.shown());
                    }
                    ui.close_menu();
                }
                if ui.add_enabled(n > 0 && self.can_edit_songs(), egui::Button::new(t!("Modifier la sélection..."))).clicked() {
                    self.bulk_edit();
                    ui.close_menu();
                }
                if ui.button(t!("Sélectionner toutes les chansons")).clicked() {
                    self.lib.pick_all();
                    ui.close_menu();
                }
                if ui.add_enabled(n > 0 && self.can_delete_songs(), egui::Button::new(t!("Supprimer de la base de données"))).clicked() {
                    self.ask_delete_songs();
                    ui.close_menu();
                }
            });
            ui.menu_button(name("CSV"), |ui| {
                if ui.add_enabled(self.connected, egui::Button::new(t!("Exporter la liste (CSV)..."))).clicked() {
                    ui.close_menu();
                    self.export_songs(None);
                }
                // La sélection s'il y en a une, sinon ce que montrent les filtres.
                let (ids, name) = if n > 0 { (self.lib.picks.ids.clone(), tf!("Exporter la sélection ({n})...")) } else { let l: BTreeSet<u64> = self.lib.shown().into_iter().collect(); let c = l.len(); (l, tf!("Exporter les chansons affichées ({c})...")) };
                if ui.add_enabled(self.connected && !ids.is_empty(), egui::Button::new(name)).clicked() {
                    ui.close_menu();
                    self.export_songs(Some(self.cat.songs.iter().filter(|s| ids.contains(&s.id)).map(|s| s.path.clone()).collect()));
                }
            });
            self.columns_menu(ui);
        });
    }

    pub fn can_edit_songs(&self) -> bool {
        self.connected && self.me.songs.edit
    }
    pub fn can_delete_songs(&self) -> bool {
        self.connected && self.me.songs.delete
    }
    pub fn bulk_edit(&mut self) {
        let ids: Vec<u64> = self.lib.picks.ids.iter().copied().collect();
        self.adding.bulk = (!ids.is_empty()).then(|| (Bulk::default(), ids));
    }
    pub fn ask_delete_songs(&mut self) {
        self.adding.delete = self.lib.picks.ids.iter().copied().collect();
    }

    /// Avancement de l'ajout, et choix de ce que montre la liste.
    pub fn adding_banner(&mut self, ui: &mut Ui) {
        let a = &self.adding;
        if a.reader.is_some() {
            let text = a.reading.clone();
            ui.horizontal(|ui| {
                if btn(ui, Look::Neutral, t!("Arrêter"), vec2(0.0, 30.0), true).clicked() {
                    self.adding.reader = None;
                    self.say(t!("Ajout arrêté : rien n'a été envoyé"));
                }
                ui.add(egui::Label::new(RichText::new(text).font(bold(12.5)).color(ACCENT_TEXT())).truncate());
            });
        }
        if let Some((part, text)) = self.adding_part() {
            ui.horizontal(|ui| {
                ui.add(egui::ProgressBar::new(part).desired_width(420.0).desired_height(18.0).fill(ACCENT()).text(RichText::new(text).font(reg(11.5)).color(TEXT())));
                if !self.adding.jobs.is_empty() && btn(ui, Look::Neutral, t!("Arrêter l'envoi"), vec2(0.0, 30.0), true).clicked() {
                    let n = self.adding.jobs.len();
                    self.adding.jobs.clear();
                    self.adding.total = self.adding.total.saturating_sub(n);
                    self.say(tf!("Envoi arrêté : {n} chanson(s) pas envoyée(s)"));
                }
            });
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
        if let (Some((_, why)), true) = (self.adding.failed.first(), self.adding.idle()) {
            let text = tf!("{G_WARNING}  {} chanson(s) pas envoyée(s) : {why}", self.adding.failed.len());
            let names = self.adding.failed.iter().take(20).map(|(j, w)| format!("{} : {w}", file_name(&j.song.path))).collect::<Vec<_>>().join("\n");
            ui.horizontal(|ui| {
                if btn(ui, Look::Primary, t!("Réessayer"), vec2(0.0, 30.0), self.connected).clicked() {
                    let l = std::mem::take(&mut self.adding.failed);
                    (self.adding.done, self.adding.total) = (0, l.len());
                    self.adding.jobs = l.into_iter().map(|(j, _)| Job { tries: 0, ..j }).collect();
                }
                if btn(ui, Look::Ghost, t!("Ignorer"), vec2(0.0, 30.0), true).clicked() {
                    self.adding.failed.clear();
                }
                ui.add(egui::Label::new(RichText::new(text).font(bold(12.0)).color(BAD())).truncate()).on_hover_text(names);
            });
        }
        self.cue_bar(ui);
        let Some(mut r) = self.br.one.recent.take() else { return };
        let count = |f: &std::collections::HashSet<u64>| self.cat.songs.iter().filter(|s| f.contains(&s.id)).count();
        let (n, show) = ((count(&r.fresh), count(&r.known)), r.show);
        // Rien n'est encore arrivé : la barre d'envoi suffit.
        let all = if n == (0, 0) && !self.adding.idle() { false } else { rt_bricks::dupes_ui::recent_banner(ui, &mut r, n) };
        if all || r.show != show {
            self.lib.picks.ids.clear();
            self.lib.again();
        }
        self.br.one.recent = (!all).then_some(r);
    }

    /// Part faite de l'envoi, et le texte de sa barre.
    pub fn adding_part(&self) -> Option<(f32, String)> {
        let a = &self.adding;
        if a.idle() {
            return None;
        }
        let now = a.busy.as_ref().and_then(|j| self.api.part(&j.song.path)).unwrap_or(0.0);
        let name = a.busy.as_ref().or(a.jobs.front()).map(|j| file_name(&j.song.path)).unwrap_or_default();
        Some(((a.done as f32 + now) / a.total.max(1) as f32, tf!("Envoi {}/{}  ·  {name}", (a.done + 1).min(a.total), a.total)))
    }

    pub fn adding_windows(&mut self, ctx: &egui::Context) {
        if !self.adding.dupes.is_empty() {
            let mut dupes = std::mem::take(&mut self.adding.dupes);
            let (db, fresh) = (&self.br.one.db, &self.adding.fresh);
            match rt_bricks::dupes_ui::dupes_dialog(ctx, &mut dupes, self.me.songs.edit, |id| db.song(id).or_else(|| fresh.get(&id))) {
                None => self.adding.dupes = dupes,
                Some(yes) => {
                    dupes.iter_mut().filter(|_| !yes).for_each(|d| d.choice = Choice::Keep);
                    self.settle_dupes(dupes);
                }
            }
        }
        if let Some((mut b, ids)) = self.adding.bulk.take() {
            let (cat, no) = (self.cat.clone(), self.cat_no);
            let (styles, langs) = (self.lib.styles(&cat, no), self.lib.languages(&cat, no));
            match b.show(ctx, ids.len(), &self.br.one.db.settings, &styles, &langs) {
                None => self.adding.bulk = Some((b, ids)),
                // La liaison ou le droit a disparu pendant la saisie : elle n'est pas perdue.
                Some(true) if !self.can_edit_songs() => {
                    self.adding.bulk = Some((b, ids));
                    self.fail(if self.connected { t!("Votre compte n'a pas le droit « Modifier les fiches » (RT One, Configuration > Contrôle à distance)") } else { t!("Connectez-vous d'abord à RT One") });
                }
                Some(true) => self.api.edit_songs(ids, b.fields()),
                _ => {}
            }
        }
        if !self.adding.delete.is_empty() {
            let ids = &self.adding.delete;
            let text = match self.cat.songs.iter().find(|s| ids[..] == [s.id]) {
                Some(s) => tf!("Voulez-vous vraiment supprimer « {} » de la base de données de RT One ? Son fichier audio reste sur le disque.", song_of(s).display()),
                None => tf!("Voulez-vous vraiment supprimer {} chanson(s) de la base de données de RT One ? Les fichiers audio restent sur le disque.", ids.len()),
            };
            let (mut yes, mut no) = (false, false);
            let open = dialog(ctx, t!("Supprimer des chansons"), vec2(440.0, 130.0), |ui| {
                note(ui, &text);
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    no = btn(ui, Look::Neutral, t!("Annuler"), vec2(110.0, 34.0), true).clicked();
                    right(ui, |ui| yes = btn(ui, Look::Danger, t!("Supprimer"), vec2(110.0, 34.0), self.connected).clicked());
                });
            });
            if yes {
                self.api.delete_songs(std::mem::take(&mut self.adding.delete));
            } else if no || !open {
                self.adding.delete.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un dossier qui se contient lui-même : la lecture finit, et chaque fichier n'est vu qu'une fois.
    #[test]
    fn dossier_en_boucle() {
        let d = std::env::temp_dir().join("rtlink-boucle");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::write(d.join("a/faux.mp3"), b"rien").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&d, d.join("a/b")).unwrap();
        #[cfg(windows)]
        std::process::Command::new("cmd").arg("/C").arg("mklink").arg("/J").arg(d.join("a").join("b")).arg(&d).output().unwrap();
        assert!(d.join("a/b/a").is_dir());
        let (found, bad) = read_files(vec![d.clone()], 2.0, |_| true).unwrap();
        assert!(found.is_empty() && bad == ["faux.mp3"]);
        assert!(read_files(vec![d.clone()], 2.0, |_| false).is_none());
        let _ = std::fs::remove_dir(d.join("a/b")).or_else(|_| std::fs::remove_file(d.join("a/b")));
        let _ = std::fs::remove_dir_all(&d);
    }
    use crate::app::Shot;
    use crate::client::ApiErr;

    fn app(dir: &str) -> App {
        // Des réglages vides : jamais ceux de ce PC.
        std::env::set_var("APPDATA", std::env::temp_dir().join(dir));
        let mut a = App::new(egui::Context::default(), Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        a
    }
    fn song(id: u64, artist: &str, title: &str) -> Song {
        Song { id, artist: artist.into(), title: title.into(), path: format!("C:/n/{artist} - {title}.mp3"), duration: 200.0, points: Points::Todo, ..Default::default() }
    }
    fn found(artist: &str, title: &str) -> Found {
        Found { song: song(0, artist, title), tags: Default::default() }
    }
    fn err(code: u16) -> Res<Song> {
        Err(ApiErr { code, msg: "non".into(), ..Default::default() })
    }
    /// Fait partir la chanson suivante, sans réseau.
    fn start(a: &mut App) {
        a.adding.busy = a.adding.jobs.pop_front();
    }

    #[test]
    fn ajout_a_distance() {
        let mut a = app("rtlink-ajout");
        let base = vec![Song { path: "E:/Musique/ABBA - Eagle.mp3".into(), ..song(5, "ABBA", "Eagle") }, song(6, "Queen", "Kiss")];
        a.set_catalog(RemoteCatalog { songs: base.into_iter().map(crate::bridge::remote_song).collect(), ..Default::default() });
        // Le même fichier rangé ailleurs, un doublon, et trois nouvelles.
        let other = Found { song: Song { path: "C:/n/02 Queen - Kiss.mp3".into(), ..song(0, "Queen", "Kiss") }, tags: Default::default() };
        a.songs_found(vec![found("ABBA", "Eagle"), other, found("ABBA", "Eagle (Live)"), found("Zoé", "Un"), found("Zoé", "Deux")], vec![]);
        assert!(a.cannot_add().is_some());
        assert_eq!((a.adding.left(), a.adding.dupes.len()), (3, 1));
        assert!(a.br.one.recent.as_ref().unwrap().known.contains(&5));

        // Coupure : la même chanson repart, avec la même clé.
        start(&mut a);
        let key = a.adding.busy.as_ref().unwrap().key.clone();
        a.song_added(err(0));
        assert!(a.adding.left() == 3 && a.adding.jobs[0].key == key && a.adding.wait.is_some() && a.adding.failed.is_empty());
        start(&mut a);
        a.song_added(Ok(song(100, "ABBA", "Eagle (Live)")));
        a.tick_adding();
        assert!(a.cat.songs.iter().any(|s| s.id == 100) && a.br.one.recent.as_ref().unwrap().fresh.contains(&100));

        // Points calculés par RT One : la liste les prend, et on ne les demande plus.
        a.library_done(LibWhat::Look, Ok(vec![song(100, "ABBA", "Eagle (Live)")]));
        assert!(a.adding.todo.contains(&100));
        let mut done = Song { points: Points::Done, ..song(100, "ABBA", "Eagle (Live)") };
        (done.marks.start, done.marks.end) = (1.5, 190.0);
        a.library_done(LibWhat::Look, Ok(vec![done]));
        assert!(a.adding.todo.is_empty() && a.cat.songs.iter().any(|s| s.id == 100 && s.marks.start == 1.5));

        // Doublon gardé : sa fiche est montrée, rien ne part.
        let d = std::mem::take(&mut a.adding.dupes);
        a.settle_dupes(d);
        assert!(a.adding.left() == 2 && a.br.one.recent.as_ref().unwrap().known.contains(&6));

        // Un fichier refusé n'arrête pas les autres ; un droit retiré, si.
        start(&mut a);
        a.song_added(err(400));
        assert_eq!((a.adding.left(), a.adding.failed.len()), (1, 1));
        a.adding.jobs.push_back(Job { song: song(9, "x", "y"), replace: None, key: String::new(), tries: 0 });
        start(&mut a);
        a.song_added(err(403));
        assert_eq!((a.adding.left(), a.adding.failed.len()), (0, 3));

        a.library_done(LibWhat::Deleted(vec![100]), Ok(vec![]));
        assert!(a.cat.songs.len() == 2 && !a.adding.todo.contains(&100));
    }
}
