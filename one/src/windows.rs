//! Petites fenêtres et champs communs : extrait de `windows.rs` de RT One.

use crate::app::App;
use crate::audio::{Audio, Loading};
use crate::dialog::dialog;
use crate::i18n::tr;
use crate::model::*;
use crate::theme::*;
use chrono::Local;
use egui::{vec2, RichText, Sense, Stroke, Ui};
use rodio::Sink;
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Instant;

pub use crate::editors::*;

#[derive(Default)]
pub struct JingleState {
    pub preview: Preview,
}

#[derive(Default)]
pub struct Wins {
    pub props: Option<PropsState>,
    pub recorder: bool,
    pub item_props: Option<u64>,
    pub actions: Option<crate::actions::ActState>,
    pub insert_to_editor: bool,
    pub mix_editor: Option<crate::mix_editor::MixEditorState>,
    pub mix_lib: crate::mix_lib::MixLib,
    pub cuert_rx: Option<std::sync::mpsc::Receiver<crate::cuert::CueResult>>,
    pub cuert_total: usize,
    pub cuert_done: usize,
    pub cuert_found: usize,
    pub confirm_cuert: Option<(crate::cuert::CueQuery, String)>,
    pub jingle: JingleState,
    pub voice: Option<crate::voice_track::VoiceDlg>,
    pub cached_ins: Vec<String>,
    /// Nouvelle liste des cartes d'acquisition, en cours de lecture.
    pub ins_rx: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    pub rec: RecState,
    pub rec_mix: Option<crate::recorder::RecMix>,
    pub ple: PleState,
    pub known: Option<(Instant, std::rc::Rc<KnownNames>)>,
}

/// Lecteur de pré-écoute. Le compteur ne part que lorsque le son, reçu de RT One, est prêt.
#[derive(Default)]
pub struct Preview(RefCell<Play>);

#[derive(Default)]
struct Play {
    load: Option<Loading>,
    sink: Option<Sink>,
    pos0: f64,
    since: Option<Instant>,
}

impl Play {
    fn poll(&mut self) {
        let Some(got) = self.load.as_ref().and_then(|l| l.poll()) else { return };
        self.load = None;
        self.since = Some(Instant::now());
        if let Some(s) = got {
            s.set_volume(1.0);
            s.play();
            self.sink = Some(s);
        }
    }
    fn pos(&self) -> f64 {
        self.pos0 + self.since.map_or(0.0, |s| s.elapsed().as_secs_f64())
    }
}

impl Preview {
    pub fn pos(&self) -> f64 {
        let mut p = self.0.borrow_mut();
        p.poll();
        p.pos()
    }
    pub fn playing(&self) -> bool {
        let mut p = self.0.borrow_mut();
        p.poll();
        p.load.is_some() || p.since.is_some()
    }
    pub fn play(&mut self, audio: &Audio, path: &str, from: f64) {
        // Un son illisible le dit dans la barre d'état ; le compteur, lui, ne fait pas semblant.
        let broken = crate::remote::sound(path).is_none_or(|s| s.error().is_some());
        let load = (!broken).then(|| audio.load(path, from, 1.0, None, None, None));
        *self.0.get_mut() = Play { load, sink: None, pos0: from, since: None };
    }
    /// Volume de l'écoute, de 0 à 1.
    pub fn gain(&self, g: f64) {
        if let Some(s) = &self.0.borrow().sink {
            s.set_volume(g as f32);
        }
    }
    pub fn stop(&mut self) {
        let p = self.0.get_mut();
        *p = Play { pos0: p.pos(), ..Default::default() };
    }
    pub fn seek(&mut self, audio: &Audio, path: &str, to: f64) {
        if self.playing() {
            self.play(audio, path, to);
        } else {
            self.0.get_mut().pos0 = to;
        }
    }
}

/// Enregistreur simple : dernière prise et façon de la jouer.
pub struct RecState {
    pub kind: ItemKind,
    pub last: Option<(PathBuf, f64)>,
    pub preview: Preview,
    /// Prise à copier là où la personne le dira.
    pub copying: Option<(PathBuf, f64)>,
}

impl Default for RecState {
    fn default() -> Self {
        RecState { kind: ItemKind::VoiceTrack, last: None, preview: Preview::default(), copying: None }
    }
}

/// Avance de l'horloge de RT One sur celle de ce PC, en secondes : « aujourd'hui » est celui du studio.
static SHIFT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

pub fn set_today_shift(secs: i64) {
    SHIFT.store(secs, std::sync::atomic::Ordering::Relaxed);
}

pub fn today() -> chrono::NaiveDate {
    (Local::now() + chrono::Duration::seconds(SHIFT.load(std::sync::atomic::Ordering::Relaxed))).date_naive()
}

/// Normalise l'affichage d'un libellé (première lettre en majuscule).
pub fn normalize_label(s: &str) -> String {
    let t = s.trim();
    let mut chars = t.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

/// Déduplique des libellés sans tenir compte de la casse, triés alphabétiquement.
pub fn dedup_ci(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut map: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for raw in items {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        let key = t.to_lowercase();
        map.entry(key).or_insert_with(|| normalize_label(t));
    }
    map.into_values().collect()
}

pub fn all_styles(db: &Database) -> Vec<String> {
    let iter = db
        .settings
        .genres
        .iter()
        .cloned()
        .chain(db.songs.iter().flat_map(|s| [s.genre.clone(), s.style.clone(), s.genre3.clone()]));
    dedup_ci(iter)
}

pub fn all_languages(db: &Database) -> Vec<String> {
    let iter = db
        .settings
        .languages
        .iter()
        .cloned()
        .chain(db.songs.iter().map(|s| s.language.clone()));
    dedup_ci(iter)
}

pub fn editable_combo(ui: &mut Ui, _id_salt: &str, value: &mut String, options: &[String], width: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let fw = (width - 28.0).max(60.0);
        field(ui, value, fw, "", false);
        ui.menu_button(RichText::new(G_DOWN).font(reg(11.0)).color(SOFT()), |ui| {
            ui.set_min_width(width.max(150.0));
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                if ui.selectable_label(value.is_empty(), t!("(aucun)")).clicked() {
                    value.clear();
                    ui.close_menu();
                }
                for opt in options {
                    let sel = value.eq_ignore_ascii_case(opt);
                    if ui.selectable_label(sel, opt).clicked() {
                        *value = opt.clone();
                        ui.close_menu();
                    }
                }
            });
        });
    });
}

/// Une date tapée comme on l'écrit d'habitude (29/12/2026, 29-12-26, 2026/12/29) devient 2026-12-29.
pub fn iso_date(s: &str) -> Option<String> {
    let s = crate::width::narrow(s.trim());
    let part: Vec<&str> = s.split(['/', '-', '.', ' ']).filter(|p| !p.is_empty()).collect();
    let [a, b, c] = part[..] else { return None };
    let (y, m, d) = if a.len() == 4 { (a, b, c) } else { (c, b, a) };
    let y: i32 = y.parse().ok().filter(|_| matches!(y.len(), 2 | 4))?;
    let day = chrono::NaiveDate::from_ymd_opt(if y < 100 { 2000 + y } else { y }, m.parse().ok()?, d.parse().ok()?)?;
    Some(day.format("%Y-%m-%d").to_string())
}

/// Champ d'une date : remise en forme en le quittant, en rouge si ce n'en est pas une.
pub fn date_field(ui: &mut Ui, date: &mut String, width: f32, placeholder: &str) {
    let r = field(ui, date, width, placeholder, false);
    if r.has_focus() || date.trim().is_empty() {
        return;
    }
    match iso_date(date) {
        Some(d) if r.lost_focus() => *date = d,
        Some(_) => {}
        None => {
            ui.painter().rect_stroke(r.rect.expand(1.0), 5.0, Stroke::new(1.5_f32, BAD()));
            r.on_hover_text(t!("Date incorrecte : écrivez-la AAAA-MM-JJ, ou choisissez-la dans le calendrier."));
        }
    }
}

pub fn date_edit(ui: &mut Ui, id_salt: &str, date: &mut String, width: f32, placeholder: &str) {
    use chrono::Datelike;
    const MONTHS: [&str; 12] = [
        k!("Janvier"), k!("Février"), k!("Mars"), k!("Avril"), k!("Mai"), k!("Juin"),
        k!("Juillet"), k!("Août"), k!("Septembre"), k!("Octobre"), k!("Novembre"), k!("Décembre"),
    ];
    let cal_id = ui.id().with(("cal_view", id_salt));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let fw = (width - 34.0).max(110.0);
        date_field(ui, date, fw, placeholder);
        let btn_lbl = RichText::new(G_CALENDAR).font(icons(16.0)).color(ACCENT_TEXT());
        ui.menu_button(btn_lbl, |ui| {
            ui.set_width(238.0);
            let today = today();
            let parsed = chrono::NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d").ok();
            let (mut yr, mut mo) = ui
                .data_mut(|d| d.get_temp::<(i32, u32)>(cal_id))
                .unwrap_or_else(|| {
                    let base = parsed.unwrap_or(today);
                    (base.year(), base.month())
                });
            // Navigation mois
            ui.horizontal(|ui| {
                if ui.small_button("‹").clicked() {
                    if mo == 1 {
                        mo = 12;
                        yr -= 1;
                    } else {
                        mo -= 1;
                    }
                }
                ui.with_layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                    ui.label(RichText::new(format!("{} {yr}", tr(MONTHS[(mo - 1) as usize]))).font(bold(12.5)).color(TEXT()));
                });
                if ui.small_button("›").clicked() {
                    if mo == 12 {
                        mo = 1;
                        yr += 1;
                    } else {
                        mo += 1;
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(cal_id, (yr, mo)));
            ui.add_space(4.0);
            // Jours de la semaine
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for wd in [t!("Lu"), t!("Ma"), t!("Me"), t!("Je"), t!("Ve"), t!("Sa"), t!("Di")] {
                    let (r, _) = ui.allocate_exact_size(vec2(32.0, 18.0), Sense::hover());
                    center(ui.painter(), r, wd, bold(10.5), MUTED());
                }
            });
            // Grille des jours
            let first = chrono::NaiveDate::from_ymd_opt(yr, mo, 1).unwrap_or(today);
            let lead = first.weekday().num_days_from_monday() as i32;
            let days_in_month = if mo == 12 {
                chrono::NaiveDate::from_ymd_opt(yr + 1, 1, 1)
            } else {
                chrono::NaiveDate::from_ymd_opt(yr, mo + 1, 1)
            }
            .unwrap_or(today)
            .signed_duration_since(first)
            .num_days() as i32;
            for week in 0..6 {
                if week * 7 - lead >= days_in_month {
                    break;
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for col in 0..7 {
                        let dnum = week * 7 + col - lead + 1;
                        let (r, resp) = ui.allocate_exact_size(vec2(32.0, 26.0), if dnum >= 1 && dnum <= days_in_month { Sense::click() } else { Sense::hover() });
                        if dnum >= 1 && dnum <= days_in_month {
                            let cur_date = chrono::NaiveDate::from_ymd_opt(yr, mo, dnum as u32);
                            let is_sel = cur_date == parsed;
                            let is_today = cur_date == Some(today);
                            let fill = if is_sel {
                                ACCENT()
                            } else if resp.hovered() {
                                RAISED_HOVER()
                            } else if is_today {
                                SEL_ROW()
                            } else {
                                CARD()
                            };
                            ui.painter().rect_filled(r, 4.0, fill);
                            if is_today && !is_sel {
                                ui.painter().rect_stroke(r.shrink(0.5), 4.0, Stroke::new(1.0_f32, ACCENT_TEXT()));
                            }
                            let tc = if is_sel { ON_ACCENT() } else { TEXT() };
                            center(ui.painter(), r, &dnum.to_string(), reg(12.0), tc);
                            if resp.clicked() {
                                if let Some(cd) = cur_date {
                                    *date = cd.format("%Y-%m-%d").to_string();
                                }
                                ui.close_menu();
                            }
                        }
                    }
                });
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.small_button(t!("Aujourd'hui")).clicked() {
                    *date = today.format("%Y-%m-%d").to_string();
                    ui.data_mut(|d| d.insert_temp(cal_id, (today.year(), today.month())));
                    ui.close_menu();
                }
                if ui.small_button(t!("Effacer")).clicked() {
                    date.clear();
                    ui.close_menu();
                }
            });
        });
    });
}

/// Nombre à deux chiffres, à taper ou à choisir dans la liste. La saisie compte une fois validée.
pub fn num_pick(ui: &mut Ui, id: egui::Id, v: &mut u32, max: u32) -> bool {
    let before = *v;
    ui.spacing_mut().item_spacing.x = 1.0;
    let drag = egui::DragValue::new(v)
        .range(0..=max)
        .speed(0.1)
        .update_while_editing(false)
        .custom_formatter(|n, _| format!("{:02}", n as u32))
        .custom_parser(|s| s.trim().parse().ok());
    ui.add_sized(vec2(34.0, 26.0), drag);
    ui.menu_button(RichText::new(G_DOWN).font(reg(11.0)).color(SOFT()), |ui| {
        ui.set_min_width(56.0);
        // À l'ouverture, la liste montre la valeur en cours.
        let pass = ui.ctx().cumulative_pass_nr();
        let last: u64 = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default(id), pass));
        let opened = pass > last + 1;
        egui::ScrollArea::vertical().id_salt(id).max_height(220.0).show(ui, |ui| {
            for n in 0..=max {
                let r = ui.selectable_label(n == *v, RichText::new(format!("{n:02}")).font(mono(12.5)));
                if opened && n == *v {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
                if r.clicked() {
                    *v = n;
                    ui.close_menu();
                }
            }
        });
    });
    *v != before
}

pub fn time_edit(ui: &mut Ui, secs: &mut u32, with_seconds: bool) -> bool {
    let mut parts = [*secs / 3600, (*secs / 60) % 60, *secs % 60];
    let mut changed = false;
    let base_id = ui.id().with("time_edit");
    let count = if with_seconds { 3 } else { 2 };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (i, max) in [23u32, 59, 59].into_iter().enumerate().take(count) {
            if i > 0 {
                ui.label(RichText::new(":").font(mono(13.5)).color(MUTED()));
            }
            changed |= ui.horizontal(|ui| num_pick(ui, base_id.with(i), &mut parts[i], max)).inner;
        }
    });
    *secs = parts[0] * 3600 + parts[1] * 60 + if with_seconds { parts[2] } else { 0 };
    changed
}

pub fn days_edit(ui: &mut Ui, days: &mut Vec<bool>) {
    if days.len() != 7 {
        *days = vec![true; 7];
    }
    let w = ((ui.available_width() - 6.0 * 4.0) / 7.0).clamp(26.0, 44.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (i, d) in DAYS_SHORT.iter().enumerate() {
            if chip(ui, &tr(d).chars().take(2).collect::<String>(), days[i], vec2(w, 28.0)) {
                days[i] = !days[i];
            }
        }
    });
}

/// Choix d'un fichier audio de ce PC ; `go` : le bouton vient d'être cliqué.
pub fn pick_audio(key: impl std::hash::Hash, go: bool) -> Option<PathBuf> {
    let p = crate::pick::audio(key).file(go)?;
    crate::remote::add_local(&p.to_string_lossy());
    Some(p)
}

impl App {
    /// Insère dans la playlist ouverte : ici, il n'y en a pas d'autre.
    pub(crate) fn insert_item(&mut self, at: usize, mut item: PlaylistItem) {
        item.uid = self.db.new_id();
        let list = self.list();
        let at = at.min(list.len());
        list.insert(at, item);
        *self.chosen() = Some(at);
    }

    /// Propriétés d'un jingle de playlist ou d'historique ; `play_now` lance aussitôt l'écoute.
    pub fn open_jingle_item_props(&mut self, item: &PlaylistItem, play_now: bool) {
        let j = self
            .db
            .jingles
            .iter()
            .find(|j| !item.path.is_empty() && j.path.eq_ignore_ascii_case(&item.path))
            .cloned()
            .unwrap_or_else(|| Jingle {
                id: self.db.new_id(),
                title: item.title.clone(),
                family: String::new(),
                group: item.note.clone(),
                path: item.path.clone(),
                duration: item.marks.end.max(0.0),
                marks: item.marks.clone(),
                fade_out: item.fade_out,
                enabled: true,
                volume: 100,
                comment: String::new(),
                lufs: item.lufs,
                peak: item.peak,
                points: item.points,
                ..Default::default()
            });
        self.w.jingle.preview.stop();
        let mut ps = PropsState::new_jingle(&j);
        if play_now {
            let path = ps.song.path.clone();
            let start = ps.song.marks.start;
            ps.preview.play(&self.monitor, &path, start);
        }
        self.w.props = Some(ps);
    }

    // ------------------------------------------------------------ propriétés d'un objet de playlist
    /// L'objet réglé dans une fenêtre n'est plus dans la playlist : elle se ferme, et le dit.
    pub(crate) fn item_gone(&mut self, uid: u64) {
        self.status = match self.current().filter(|i| i.uid == uid) {
            Some(i) => tf!("« {} » vient de passer à l'antenne : la fenêtre de ses réglages s'est fermée", i.title),
            None => t!("L'objet n'est plus dans la playlist : la fenêtre de ses réglages s'est fermée").into(),
        };
    }

    pub fn item_props_window(&mut self, ctx: &egui::Context) {
        let Some(uid) = self.w.item_props else { return };
        let (in_editor, idx) = if let Some(i) = self.db.queue.iter().position(|i| i.uid == uid) {
            (false, i)
        } else if let Some(i) = self.w.ple.edit.items.iter().position(|i| i.uid == uid) {
            (true, i)
        } else {
            self.w.item_props = None;
            self.item_gone(uid);
            return;
        };
        // Bloc, ou playlist tenue par quelqu'un d'autre : à lire seulement.
        let can = self.can_list;
        let mut open = true;
        let playlists: Vec<String> = self.db.playlists.iter().map(|p| p.title.clone()).collect();
        let it = if in_editor {
            &mut self.w.ple.edit.items[idx]
        } else {
            &mut self.db.queue[idx]
        };
        let mut hand = false;
        dialog(t!("Propriétés de l'objet"), vec2(460.0, 560.0)).id(egui::Id::new("item_props")).open(&mut open).show(ctx, |ui| {
            let w = 420.0;
            let half = (w - 12.0) / 2.0;
            ui.set_width(w);
            if !can {
                ui.disable();
            }
            form(ui, t!("Titre"), |ui| field(ui, &mut it.title, w, "", false));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                form(ui, t!("Type"), |ui| {
                    egui::ComboBox::from_id_salt("ipk").selected_text(it.kind.label()).width(half).show_ui(ui, |ui| {
                        for k in ItemKind::ALL.into_iter().filter(|k| *k != ItemKind::Template) {
                            ui.selectable_value(&mut it.kind, k, k.label());
                        }
                    });
                });
                form(ui, t!("Mixage"), |ui| {
                    egui::ComboBox::from_id_salt("ipm").selected_text(it.mix.label()).width(half).show_ui(ui, |ui| {
                        for m in [MixMode::Standard, MixMode::Superpose, MixMode::NoMix] {
                            ui.selectable_value(&mut it.mix, m, m.label());
                        }
                    });
                });
            });
            form(ui, t!("Fichier"), |ui| {
                ui.horizontal(|ui| {
                    if let Some(p) = pick_audio(("item", uid), push(ui, &tf!("{G_FOLDER}  Choisir..."))) {
                        it.path = p.to_string_lossy().to_string();
                        it.marks = Marks { end: crate::audio::quick_duration(&it.path).unwrap_or(it.marks.end), ..Default::default() };
                        (it.speech_end, it.points) = (0.0, crate::automix::Points::Todo);
                    }
                    ui.add(egui::Label::new(if it.path.is_empty() { "—".to_string() } else { short_name(&it.path) }).truncate());
                });
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let size = vec2((w - 24.0) / 3.0, 28.0);
                form(ui, t!("Durée (s)"), |ui| hand |= ui.add_sized(size, egui::DragValue::new(&mut it.marks.end).range(0.0..=36000.0).speed(0.1)).changed());
                form(ui, t!("Intro (s)"), |ui| hand |= ui.add_sized(size, egui::DragValue::new(&mut it.marks.intro).range(0.0..=600.0).speed(0.1)).changed());
                form(ui, t!("Outro (point, s)"), |ui| hand |= ui.add_sized(size, egui::DragValue::new(&mut it.marks.outro).range(0.0..=36000.0).speed(0.1)).changed());
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.spacing_mut().slider_width = half - 60.0;
                form(ui, t!("Fade out"), |ui| {
                    ui.set_width(half);
                    hand |= ui.add(egui::Slider::new(&mut it.fade_out, 0.0..=15.0).step_by(0.1).suffix(" s")).changed();
                });
                form(ui, t!("Fade in"), |ui| {
                    ui.set_width(half);
                    hand |= ui.add(egui::Slider::new(&mut it.marks.fade_in, 0.0..=15.0).step_by(0.1).suffix(" s")).changed();
                });
            });
            // Réglé ici : le calcul automatique n'y touche plus.
            if hand {
                it.points = crate::automix::Points::Done;
            }
            if it.kind == ItemKind::Command {
                form(ui, t!("Commande"), |ui| {
                    let cur = it.command.clone().unwrap_or(Command::DisableSequences);
                    egui::ComboBox::from_id_salt("ipc").selected_text(cur.label()).width(w).show_ui(ui, |ui| {
                        let mut opts = vec![Command::DisableSequences, Command::EnableSequences, Command::StopBed, Command::StartAutomation, Command::StopAutomation];
                        for p in &playlists {
                            opts.push(Command::LoadPlaylist(p.clone()));
                        }
                        for o in opts {
                            let l = o.label();
                            if ui.selectable_label(Some(&o) == it.command.as_ref(), l).clicked() {
                                it.command = Some(o);
                            }
                        }
                    });
                });
            }
            ui.add_space(2.0);
            check(ui, &mut it.nothing_after, t!("Ne rien ajouter à la fin de cet objet"));
            check(ui, &mut it.stop_bed, t!("Stoppe le fond sonore"));
            let song = it.kind == ItemKind::Song;
            ui.add_enabled_ui(song || it.refrain_only, |ui| check(ui, &mut it.refrain_only, t!("Ne reproduit que le refrain")));
            form(ui, t!("Note"), |ui| field(ui, &mut it.note, w, "", false));
        });
        if hand {
            let it = if in_editor { &self.w.ple.edit.items[idx] } else { &self.db.queue[idx] }.clone();
            self.db.remember_bed(&it);
        }
        if !open {
            self.w.item_props = None;
        }
    }
}
