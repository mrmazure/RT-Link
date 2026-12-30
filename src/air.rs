//! La file à l'antenne de RT One, modifiable ici comme une playlist (vue « Direct »).
//!
//! RT One envoie ses premières lignes dès qu'elles changent. Ce qui est modifié ici repart aussitôt : la liste
//! voulue, avec celle d'où l'on est parti, et RT One n'applique que la différence. Tant qu'il n'a pas répondu,
//! ses listes plus anciennes sont ignorées ; ensuite, ce qui a été changé entre-temps est reposé sur la sienne.
//! Une ligne dont le son est encore sur ce PC reste ici, et part à son arrivée.

use crate::app::{App, View};
use crate::editor::{Moved, Ple};
use crate::item;
use crate::kit::*;
use crate::protocol::*;
use crate::theme::*;
use crate::widgets::{glyph, list_row, Icon};
use eframe::egui::{self, vec2, Ui};
use serde_json::{json, Value};
use std::time::Instant;

/// Une modification sans réponse pendant ce temps est perdue.
const LOST: std::time::Duration = std::time::Duration::from_secs(10);
/// Numéros donnés ici aux lignes que RT One n'a pas encore.
const OWN: u64 = 1 << 51;

pub struct Air {
    pub ple: Ple,
    /// La liste que RT One a, ou aura une fois la dernière modification appliquée.
    base: Vec<Value>,
    seq: u32,
    acked: bool,
    /// Pendant qu'une modification est en route : ce que RT One avait avant elle, l'objet en cours envoyé, et depuis quand.
    sent: Option<(Vec<Value>, Option<Value>, Instant)>,
    /// La liaison a été refaite avant la réponse : elle a pu arriver, ou non.
    unsure: Option<(Vec<Value>, Option<Value>)>,
    last_id: u64,
    /// Une liste est arrivée sur cette liaison.
    pub ready: bool,
    pub total: usize,
    pub current: Option<Value>,
    /// Fond sonore à l'antenne.
    pub bed: Option<Value>,
    /// Points de l'objet en cours changés ici, à envoyer.
    current_edit: Option<Value>,
    pub history: Vec<LiveItem>,
    note_no: Option<u32>,
    /// Fenêtre « Charger une playlist » : vrai pour les modèles.
    load: Option<bool>,
    load_find: String,
    load_today: bool,
    load_sel: Option<u64>,
    /// « Remplacer » attend une confirmation pour cette playlist.
    load_ask: Option<(u64, String)>,
    clear: bool,
    moved: Option<Moved>,
    /// Pour le bas de la file, plus loin que les lignes connues ici : partent quand leurs sons sont arrivés.
    pub tail: Vec<Value>,
}

impl Default for Air {
    fn default() -> Self {
        Air { ple: Ple::air(), base: vec![], seq: 0, acked: true, sent: None, unsure: None, last_id: OWN, ready: false, total: 0, current: None, bed: None, current_edit: None, history: vec![], note_no: None, load: None, load_find: String::new(), load_today: false, load_sel: None, load_ask: None, clear: false, moved: None, tail: vec![] }
    }
}

fn uid(v: &Value) -> u64 {
    v["uid"].as_u64().unwrap_or(0)
}
fn find(l: &[Value], u: u64) -> Option<usize> {
    l.iter().position(|v| uid(v) == u)
}

/// Repose sur la liste `now` de RT One ce qui a changé ici entre `base` et `mine`. Même règle que là-bas
/// (`air_link.rs`) : une ligne qu'il n'a plus est passée, elle ne revient pas.
fn merge(now: &[Value], base: &[Value], mine: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = now
        .iter()
        .filter_map(|n| match (find(base, uid(n)), find(mine, uid(n))) {
            (Some(_), None) => None,
            (Some(b), Some(m)) if base[b] != mine[m] => Some(mine[m].clone()),
            _ => Some(n.clone()),
        })
        .collect();
    let both = |l: &[Value], other: &[Value], out: &[Value]| -> Vec<u64> { l.iter().map(uid).filter(|u| find(other, *u).is_some() && find(out, *u).is_some()).collect() };
    let (old, new) = (both(base, mine, &out), both(mine, base, &out));
    if old != new {
        let places: Vec<usize> = (0..out.len()).filter(|i| new.contains(&uid(&out[*i]))).collect();
        let rows: Vec<Value> = new.iter().filter_map(|u| find(&out, *u).map(|i| out[i].clone())).collect();
        places.into_iter().zip(rows).for_each(|(i, r)| out[i] = r);
    }
    let mut after = None;
    for (k, m) in mine.iter().enumerate() {
        if find(base, uid(m)).is_some() {
            after = find(&out, uid(m)).map(|_| uid(m)).or(after);
            continue;
        }
        let next = || mine[k + 1..].iter().find_map(|n| find(&out, uid(n)));
        let i = after.and_then(|u| find(&out, u)).map(|i| i + 1).or_else(next).unwrap_or(0);
        out.insert(i, m.clone());
        after = Some(uid(m));
    }
    out
}

impl Air {
    /// Nouvelle liaison : les numéros de modification repartent de zéro.
    fn restart(&mut self) {
        (self.seq, self.acked, self.ready, self.current_edit, self.note_no) = (0, true, false, None, None);
        // Coupure avant la réponse : la liste de RT One fera foi, et il faudra le dire si la modification n'y est pas.
        self.unsure = self.sent.take().map(|s| (s.0, s.1));
    }

    /// La modification partie juste avant la coupure est-elle dans la file reçue ? `self.base` est la liste voulue. La
    /// file a pu avancer de quelques lignes, et RT One donne ses propres numéros.
    fn came(&self, old: &[Value], current: &Option<Value>, items: &[Value], now: &Option<Value>) -> bool {
        let bare = |v: &Value| {
            let mut v = v.clone();
            v["uid"] = Value::Null;
            v
        };
        let who = |v: &Value| ["path", "title", "kind"].map(|k| v[k].clone());
        let alike = |l: &[Value], from: usize, eq: &dyn Fn(&Value, &Value) -> bool| l.len() >= from && l[from..].len() <= items.len() && l[from..].iter().zip(items).all(|(a, b)| eq(a, b));
        // Avancée de `k` lignes, seulement si celles du début ne sont plus là.
        let left = |k: usize| self.base[..k].iter().all(|v| find(items, uid(v)).is_none());
        let list = (0..=3.min(self.base.len())).filter(|k| left(*k)).any(|k| {
            alike(&self.base, k, &|a, b| bare(a) == bare(b)) || (alike(&self.base, k, &|a, b| who(a) == who(b)) && !alike(old, k, &|a, b| who(a) == who(b)))
        });
        list && current.as_ref().is_none_or(|c| now.as_ref().is_some_and(|n| uid(n) != uid(c) || n["marks"] == c["marks"]))
    }

    /// Donne un numéro à chaque ligne nouvelle, copiée ou rétablie.
    fn number(&mut self) {
        let (base, last) = (&self.base, &mut self.last_id);
        let mut seen = std::collections::HashSet::new();
        self.ple.each_item(|it| {
            let u = uid(it);
            if !seen.insert(u) || u == 0 || (u < OWN && find(base, u).is_none()) {
                *last += 1;
                it["uid"] = json!(*last);
                seen.insert(*last);
            }
        });
    }

    /// Liste reçue. Rend un message de RT One à montrer.
    fn receive(&mut self, q: AirQueue) -> Option<String> {
        let mut note = (self.note_no.is_some_and(|n| n != q.note_no) && !q.note.is_empty()).then(|| crate::relay::told(&q.note));
        self.note_no = Some(q.note_no);
        self.history = q.history;
        self.total = q.total;
        self.bed = q.bed;
        if q.ack != self.seq {
            match &self.sent {
                Some(s) if s.2.elapsed() < LOST => return note,
                // Sans réponse depuis longtemps : elle est perdue. La liste de RT One fait foi, et l'on peut continuer.
                Some(_) => note = Some(t!("votre dernière modification n'est pas arrivée, refaites-la").into()),
                None => {}
            }
            self.acked = true;
        }
        self.sent = None;
        if let Some((old, current)) = self.unsure.take() {
            if !self.came(&old, &current, &q.items, &q.current) {
                note = Some(t!("votre dernière modification n'est pas arrivée, refaites-la").into());
            }
        }
        self.number();
        if !self.acked {
            let real = |it: &mut Value| {
                if let Some((_, r)) = q.ids.iter().find(|(t, _)| *t == uid(it)) {
                    it["uid"] = json!(r);
                }
            };
            self.base.iter_mut().for_each(real);
            self.ple.each_item(real);
        }
        let mine = merge(&q.items, &self.base, self.ple.items());
        self.moved = Some(self.ple.set_air(mine));
        self.base = q.items;
        // Des points changés entre-temps et pas encore envoyés restent.
        if self.current_edit.as_ref().is_none_or(|e| q.current.as_ref().is_none_or(|c| uid(c) != uid(e))) {
            self.current = q.current;
        }
        (self.acked, self.ready) = (true, true);
        note
    }

    /// Ce qu'il faut envoyer, si quelque chose a changé. `unsent` : le son de cette ligne est encore ici.
    fn wire(&mut self, unsent: impl Fn(&Value) -> bool) -> Option<Value> {
        if self.ple.items() == self.base.as_slice() && self.current_edit.is_none() {
            return None;
        }
        self.number();
        let l = self.ple.items();
        let late: Vec<bool> = l.iter().map(&unsent).collect();
        // Le mix d'une ligne voisine d'un son pas encore arrivé attend avec lui.
        let near = |i: usize| late[i] || i.checked_sub(1).is_some_and(|k| late[k]) || late.get(i + 1) == Some(&true);
        let (mut rows, mut next) = (vec![], vec![]);
        for (i, it) in l.iter().enumerate() {
            match find(&self.base, uid(it)) {
                None if late[i] => {}
                Some(b) if self.base[b] == *it || near(i) => {
                    rows.push(json!({ "uid": uid(it) }));
                    next.push(self.base[b].clone());
                }
                _ => {
                    rows.push(json!({ "uid": uid(it), "item": it }));
                    next.push(it.clone());
                }
            }
        }
        let same = next == self.base;
        if same && self.current_edit.is_none() {
            return None;
        }
        self.seq += 1;
        self.acked = false;
        let base: Vec<u64> = self.base.iter().map(uid).collect();
        let list = if same { (json!([]), json!([])) } else { (json!(base), json!(rows)) };
        self.sent = Some((std::mem::replace(&mut self.base, next), self.current_edit.clone(), Instant::now()));
        Some(json!({ "seq": self.seq, "base": list.0, "rows": list.1, "current": self.current_edit.take() }))
    }
}

impl App {
    /// Fait travailler les fonctions de l'éditeur de playlist sur la file à l'antenne.
    pub fn on_air<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        if self.in_air {
            return f(self);
        }
        std::mem::swap(&mut self.ple, &mut self.air.ple);
        self.in_air = true;
        let r = f(self);
        self.in_air = false;
        std::mem::swap(&mut self.ple, &mut self.air.ple);
        r
    }

    /// Reçoit la file, avant le dessin.
    pub fn air_receive(&mut self) {
        if std::mem::take(&mut self.live.fresh) {
            self.air.restart();
        }
        for q in std::mem::take(&mut self.live.queues) {
            let was = self.air.current.as_ref().map(uid).filter(|_| self.air.ready);
            let first = self.air.ple.items().first().filter(|i| self.still_here(i)).map(|i| (uid(i), item::text(i, "path").to_string(), item::text(i, "title").to_string()));
            if let Some(n) = self.air.receive(q) {
                self.say(tf!("RT One : {n}"));
            }
            // Son tour est venu avant son fichier : RT One a pris la ligne d'après.
            let (now, next) = (self.air.current.as_ref().map(uid), self.air.ple.items().first());
            if let (Some((u, path, title)), Some(was), Some(now)) = (first, was, now) {
                if was != now && now != u && next.is_some_and(|i| item::text(i, "path") == path && item::text(i, "title") == title) {
                    self.fail(tf!("« {title} » n'était pas encore arrivé dans RT One : la ligne suivante est passée avant"));
                }
            }
            // La file avance pendant qu'on choisit une chanson.
            if let (Some(m), Some((at, replace)), true) = (self.air.moved.take(), self.lib.target, self.lib.air) {
                self.lib.target = if replace { m.line(at).map(|i| (i, true)) } else { Some((m.place(at), false)) };
                if self.lib.target.is_none() {
                    self.fail(t!("La ligne à remplacer n'est plus dans la file à l'antenne"));
                }
            }
        }
        if !self.live.wanted() && self.air.ready {
            // Un fichier encore en route n'a plus de file où aller.
            let lost = self.air_waiting();
            if lost > 0 {
                self.fail(tf!("Direct arrêté : {lost} ligne(s) attendaient encore leur fichier et ne sont pas parties à l'antenne"));
            }
            // Les numéros continuent : un envoi encore en route ne tombe pas sur une autre ligne.
            self.air = Air { last_id: self.air.last_id, ..Default::default() };
            self.lib.air = false;
            if self.br.air {
                self.br.one.close_list_windows();
            }
        }
        let can = self.live.is_connected() && self.air.ready && !self.live.snap.block;
        self.air.ple.perm = Perm { add: can, edit: can, delete: can };
    }

    /// Un son de cette ligne n'est encore que sur ce PC.
    fn still_here(&self, it: &Value) -> bool {
        ["path", "carpet"].iter().any(|k| self.br.is_here(item::text(it, k)))
    }

    /// Lignes posées ici pour l'antenne et que RT One n'a pas encore, faute de leur fichier.
    pub fn air_waiting(&self) -> usize {
        self.air.ple.items().iter().chain(&self.air.tail).filter(|i| self.still_here(i)).count()
    }

    /// Envoie ce qui a changé, après le dessin.
    pub fn air_send(&mut self, ctx: &egui::Context) {
        if self.live.is_connected() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if !self.air.tail.is_empty() && self.air.ple.can_edit() && !self.air.tail.iter().any(|i| self.still_here(i)) {
            let mut new = std::mem::take(&mut self.air.tail);
            new.iter_mut().for_each(item::complete);
            let n = new.len();
            self.live.control(&json!({ "what": "append", "items": new }));
            self.say(tf!("{n} objet(s) à la fin de la file à l'antenne"));
        }
        // Une réponse à la fois, et pas pendant qu'un curseur bouge.
        if !self.air.acked || !self.air.ple.can_edit() || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let br = &self.br;
        let unsent = |it: &Value| br.is_here(item::text(it, "path")) || br.is_here(item::text(it, "carpet"));
        if let Some(v) = self.air.wire(unsent) {
            self.live.edit(&v);
        }
    }

    /// Points changés par l'éditeur de mix sur l'objet qui passe en ce moment.
    pub fn air_current_edited(&mut self, new: Value) {
        self.air.current = Some(new.clone());
        self.air.current_edit = Some(new);
    }

    /// Bouton de RT One, sans objet visé.
    pub fn air_button(&mut self, what: &str, on: bool) {
        self.live.control(&json!({ "what": what, "on": on }));
    }

    /// Lignes choisies dans une liste, pour la file à l'antenne. `end` : tout en bas ; sinon à la place
    /// demandée, après la ligne choisie, ou en premier.
    pub fn send_air(&mut self, mut new: Vec<Value>, end: bool, target: Option<(usize, bool)>) {
        if !self.on_air(|a| a.ple.can_edit()) {
            return self.fail(self.air_why());
        }
        let n = new.len();
        // Un son encore ici attend dans la liste : les lignes d'après RT One ne peuvent pas l'attendre.
        let here = new.iter().any(|i| self.still_here(i));
        // La file continue plus bas que ce qui est montré ici : la fin de cette liste n'est pas la sienne.
        if end && (!self.air.tail.is_empty() || here && self.air.total > self.on_air(|a| a.ple.items().len())) {
            self.air.tail.extend(new);
            self.on_air(|a| a.send_sounds());
            return self.say(tf!("{n} objet(s) à la fin de la file, dès leur arrivée dans RT One"));
        }
        if end && here {
            self.on_air(|a| {
                a.ple.insert(usize::MAX, new);
                a.send_sounds();
            });
            return self.say(tf!("{n} objet(s) à l'antenne, dès leur arrivée dans RT One"));
        }
        if end {
            new.iter_mut().for_each(item::complete);
            self.live.control(&json!({ "what": "append", "items": new }));
            return self.say(tf!("{n} objet(s) à la fin de la file à l'antenne"));
        }
        let at = self.on_air(|a| {
            let at = target.map(|t| t.0).or(a.ple.sel.map(|s| s + 1)).unwrap_or(0);
            if target.is_some_and(|t| t.1) {
                a.ple.replace(at, new.remove(0));
            }
            let from = at + target.is_some_and(|t| t.1) as usize;
            if !new.is_empty() {
                a.ple.insert(from, new);
            }
            a.send_sounds();
            at
        });
        self.say(tf!("{n} objet(s) à l'antenne, à partir de la position {}", at + 1));
    }

    pub fn air_why(&self) -> &'static str {
        if !self.live.is_connected() || !self.air.ready {
            t!("Connectez d'abord le direct")
        } else {
            t!("La playlist est verrouillée dans RT One (« Bloc »)")
        }
    }

    /// Titre de la file, boutons, puis la grille de l'éditeur.
    pub fn air_list(&mut self, ui: &mut Ui) {
        let can = self.air.ple.can_edit();
        let shown = self.air.ple.items().len();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            heading(ui, t!("À suivre"));
            if self.air.ready {
                small_label(ui, &if self.air.total > shown { tf!("{shown} premiers objets sur {}", self.air.total) } else { tf!("{shown} objet(s)") });
            }
            if self.live.snap.block {
                ui.label(egui::RichText::new(t!("Bloc : modifications verrouillées")).font(bold(11.5)).color(CAUTION()));
            }
            right(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if btn(ui, Look::Ghost, &tf!("{G_BROOM}  Vider"), vec2(0.0, 28.0), can && self.air.total > 0).on_hover_text(t!("Vide toute la file à l'antenne")).clicked() {
                    self.air.clear = true;
                }
                if btn(ui, Look::Ghost, &tf!("{G_FOLDER}  Charger une playlist"), vec2(0.0, 28.0), can).clicked() {
                    self.air.load = Some(false);
                }
                for (v, label, g) in [(View::Jingles, t!("Jingles"), G_CARTS), (View::Songs, t!("Chansons"), G_NOTES)] {
                    if btn(ui, Look::Neutral, &format!("{g}  {label}"), vec2(0.0, 28.0), can).on_hover_text(t!("Choisir ce qui part dans la file à l'antenne")).clicked() {
                        self.go(v);
                    }
                }
                if btn(ui, Look::Primary, &tf!("{G_PLUS}  Insérer"), vec2(0.0, 28.0), can).on_hover_text(t!("Après la ligne choisie, sinon en premier")).clicked() {
                    self.ple.close_insert();
                    self.air.ple.insert_at = Some(self.air.ple.sel.map_or(0, |s| s + 1));
                }
            });
        });
        if !self.air.tail.is_empty() {
            ui.horizontal(|ui| {
                let n = self.air.tail.len();
                let names: Vec<&str> = self.air.tail.iter().map(|i| item::text(i, "title")).collect();
                ui.label(egui::RichText::new(tf!("{n} objet(s) partiront à la fin de la file, dès l'arrivée de leurs fichiers.")).font(bold(12.0)).color(CAUTION())).on_hover_text(names.join("\n"));
                if btn(ui, Look::Neutral, t!("Ne pas les ajouter"), vec2(0.0, 26.0), true).clicked() {
                    self.air.tail.clear();
                }
            });
        }
        if self.br.failed_in(self.air.ple.items()) || self.br.failed_in(&self.air.tail) {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(tf!("{G_WARNING}  Un son n'a pas pu partir vers RT One : sa ligne attend ici.")).font(bold(12.0)).color(BAD()));
                if btn(ui, Look::Neutral, t!("Réessayer"), vec2(0.0, 26.0), self.connected).clicked() {
                    self.br.retry_sounds();
                    self.on_air(|a| a.send_sounds());
                }
            });
        }
        // Recalculé par RT One dès que la playlist change, puis reçu en direct.
        if let Some((text, good)) = self.live.snap.stretch.as_ref().map(crate::protocol::Stretch::line) {
            let color = good.map_or(MUTED(), |g| if g { OK() } else { CAUTION() });
            ui.label(egui::RichText::new(text).font(bold(12.0)).color(color));
        }
        ui.add_space(4.0);
        let cat = self.cat.clone();
        let w = ui.available_width() - 14.0;
        self.on_air(|a| {
            a.shortcuts(ui, can);
            a.grid(ui, w, &cat, None)
        });
    }

    /// « Charger une playlist » et « Vider ».
    pub fn air_windows(&mut self, ctx: &egui::Context) {
        // La liaison ou le droit de modifier a pu partir depuis l'ouverture de la fenêtre.
        let can = self.air.ple.can_edit();
        let why = self.air_why();
        let refused = |ui: &mut Ui| {
            if !can {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(why).font(bold(12.0)).color(CAUTION()));
            }
        };
        let taller = if can { 0.0 } else { 24.0 };
        if self.air.clear {
            let (mut yes, mut no) = (false, false);
            let open = dialog(ctx, t!("Vider la file à l'antenne"), vec2(420.0, 110.0 + taller), |ui| {
                note(ui, t!("Retirer tout ce qui suit l'objet en cours dans RT One ? Il ira au bout, puis RT One suivra ses réglages."));
                refused(ui);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    no = btn(ui, Look::Neutral, t!("Annuler"), vec2(100.0, 34.0), true).clicked();
                    right(ui, |ui| yes = btn(ui, Look::Danger, t!("Vider"), vec2(120.0, 34.0), can).clicked());
                });
            });
            if yes {
                self.air.tail.clear();
                self.air_button("clear", true);
            }
            self.air.clear = open && !yes && !no;
        }
        let Some(mut models) = self.air.load else { return };
        if let Some((id, title)) = self.air.load_ask.clone() {
            // Annuler revient à la liste.
            let (mut yes, mut no) = (false, false);
            let open = dialog(ctx, t!("Remplacer la playlist à l'antenne ?"), vec2(460.0, 130.0 + taller), |ui| {
                note(ui, &tf!("« {title} » prendra la place de tout ce qui attend à l'antenne. L'objet en cours va au bout, et les publicités déjà prévues restent."));
                refused(ui);
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    no = btn(ui, Look::Neutral, t!("Annuler"), vec2(110.0, 34.0), true).clicked();
                    right(ui, |ui| yes = btn(ui, Look::Danger, t!("Remplacer"), vec2(120.0, 34.0), can).clicked());
                });
            });
            if yes {
                self.load_on_air("replace", id, &title);
            } else if no || !open {
                self.air.load_ask = None;
            }
            return;
        }
        let cat = self.cat.clone();
        let mut pick = None;
        let day = chrono::Local::now().date_naive();
        let open = dialog(ctx, t!("Charger une playlist à l'antenne"), vec2(560.0, 470.0), |ui| {
            let w = ui.available_width();
            segmented(ui, &[(false, t!("Playlists")), (true, t!("Modèles"))], &mut models, w, 2);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let has_q = !self.air.load_find.trim().is_empty();
                // Un modèle n'a pas de jour de diffusion.
                let fw = w - if models { 0.0 } else { 120.0 } - if has_q { 28.0 } else { 0.0 };
                field(ui, &mut self.air.load_find, fw, t!("Rechercher..."), false);
                if has_q && btn(ui, Look::Ghost, G_X, vec2(24.0, 24.0), true).clicked() {
                    self.air.load_find.clear();
                }
                if !models {
                    ui.add_space(12.0);
                    check(ui, &mut self.air.load_today, t!("Aujourd'hui")).on_hover_text(t!("Uniquement les playlists du jour"));
                }
            });
            ui.add_space(6.0);
            let query = plain(self.air.load_find.trim());
            let today = !models && self.air.load_today;
            let shown: Vec<_> = cat
                .playlists
                .iter()
                .filter(|p| (p.kind == "template") == models && p.kind != "trashed")
                .filter(|p| query.is_empty() || plain(&p.title).contains(&query))
                .filter(|p| !today || crate::batch::airs_on(p, day))
                .collect();
            egui::ScrollArea::vertical().id_salt(("air_load", models, today, &query)).max_height(320.0).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if shown.is_empty() {
                    note(ui, if !query.is_empty() { t!("Aucun résultat.") } else if today { t!("Aucune playlist programmée aujourd'hui.") } else { t!("Rien à charger ici.") });
                }
                for p in &shown {
                    let mut sub = length(p.duration);
                    if p.kind == "archived" {
                        sub += t!("  ·  archive");
                    } else if !models && !p.days.is_empty() {
                        sub += &format!("  ·  {}", days_label(&p.days));
                    }
                    let icon = if p.nonstop { (glyph(Icon::Repeat), ACCENT_TEXT()) } else { (glyph(Icon::LoadList), MUTED()) };
                    let hm = if models { String::new() } else { format!("{:02}:{:02}", p.start_minute / 60, p.start_minute % 60) };
                    let r = list_row(ui, ui.id().with(p.id), self.air.load_sel == Some(p.id), Some(icon), ("", &p.title), &sub, &hm);
                    if r.clicked() {
                        self.air.load_sel = Some(p.id);
                    }
                    if r.double_clicked() && can {
                        pick = Some(("load", p.id, p.title.clone()));
                    }
                }
            });
            let sel = shown.iter().find(|p| Some(p.id) == self.air.load_sel);
            ui.add_space(6.0);
            let (hint, color) = match sel {
                _ if !can => (why, CAUTION()),
                None => (t!("Double-clic sur une playlist : l'ajouter en bas de la file."), MUTED()),
                Some(p) if p.nonstop => (t!("Playlist en boucle : elle remplacera toute boucle précédente."), ACCENT_TEXT()),
                _ => (" ", MUTED()),
            };
            ui.label(egui::RichText::new(hint).font(reg(11.5)).color(color));
            ui.add_space(6.0);
            right(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (how, label, look) in [("load", t!("Ajouter en bas"), Look::Primary), ("load_top", t!("Ajouter en haut"), Look::Neutral), ("replace", t!("Remplacer"), Look::Neutral)] {
                    if btn(ui, look, label, vec2(0.0, 32.0), can && sel.is_some()).clicked() {
                        pick = sel.map(|p| (how, p.id, p.title.clone()));
                    }
                }
            });
        });
        self.air.load = open.then_some(models);
        match pick {
            Some(("replace", id, title)) => self.air.load_ask = Some((id, title)),
            Some((how, id, title)) => self.load_on_air(how, id, &title),
            None if !open => self.air.load_sel = None,
            None => {}
        }
    }

    /// Envoie la playlist à l'antenne et ferme la fenêtre.
    fn load_on_air(&mut self, how: &str, id: u64, title: &str) {
        if !self.air.ple.can_edit() {
            return self.fail(self.air_why());
        }
        if how == "replace" {
            self.air.tail.clear();
        }
        self.live.control(&json!({ "what": how, "id": id }));
        self.say(tf!("« {title} » envoyée à l'antenne"));
        (self.air.load, self.air.load_sel, self.air.load_ask) = (None, None, None);
    }

    /// Heure de départ de la première ligne, en secondes depuis minuit.
    pub fn air_start(&self) -> f64 {
        self.live.snap.next_at as f64
    }

    /// Objet en cours pour l'éditeur de mix : sa position avance ici entre deux nouvelles.
    pub fn air_position(&self) -> (f64, bool) {
        let s = &self.live.snap;
        let since = self.live.since().filter(|_| !s.paused).map_or(0.0, |t: Instant| t.elapsed().as_secs_f64());
        (s.current_start + s.current_pos + since, !s.paused)
    }
}

/// Durée approchée, comme dans la fenêtre « Charger Playlist » de RT One.
fn length(secs: f64) -> String {
    let min = (secs / 60.0).round() as i64;
    match (min / 60, min % 60) {
        _ if secs < 1.0 => t!("durée inconnue").into(),
        (0, m) => tf!("≈ {} min", m.max(1)),
        (h, m) => format!("≈ {h} h {m:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(u: u64, t: &str) -> Value {
        json!({ "uid": u, "kind": "File", "title": t, "path": format!("{t}.mp3") })
    }
    fn list(l: &[(u64, &str)]) -> Vec<Value> {
        l.iter().map(|(u, t)| line(*u, t)).collect()
    }
    fn order(l: &[Value]) -> String {
        l.iter().map(|i| item::text(i, "title")).collect()
    }
    fn queue(ack: u32, ids: Vec<(u64, u64)>, items: Vec<Value>) -> AirQueue {
        AirQueue { ack, ids, total: items.len(), items, ..Default::default() }
    }
    fn air(l: &[(u64, &str)]) -> Air {
        let mut a = Air::default();
        a.receive(queue(0, vec![], list(l)));
        a.ple.perm = Perm::ALL;
        a
    }

    #[test]
    fn la_file_avance_pendant_une_modification() {
        let mut a = air(&[(1, "A"), (2, "B"), (3, "C")]);
        assert!(a.wire(|_| false).is_none());
        a.ple.insert(1, vec![line(0, "X")]);
        a.ple.sel = Some(2);
        let w = a.wire(|_| false).unwrap();
        assert_eq!((w["seq"].as_u64(), w["rows"].as_array().unwrap().len(), w["base"].clone()), (Some(1), 4, json!([1, 2, 3])));
        assert!(w["rows"][0]["item"].is_null() && w["rows"][1]["item"]["title"] == "X");
        // Une liste partie avant la réponse ne défait rien.
        a.receive(queue(0, vec![], list(&[(1, "A"), (2, "B"), (3, "C")])));
        assert_eq!(order(a.ple.items()), "AXBC");
        // Pendant l'aller-retour : C est supprimé ici, et A part à l'antenne là-bas.
        let mut l = a.ple.items().to_vec();
        let tmp = uid(&l[1]);
        l.pop();
        a.ple.put_items(l);
        a.receive(queue(1, vec![(tmp, 70)], list(&[(70, "X"), (2, "B"), (3, "C"), (4, "D")])));
        assert_eq!(order(a.ple.items()), "XBD");
        assert_eq!(a.ple.sel, Some(1), "la sélection suit B");
        let w = a.wire(|_| false).unwrap();
        assert_eq!((w["base"].clone(), w["rows"].clone()), (json!([70, 2, 3, 4]), json!([{ "uid": 70 }, { "uid": 2 }, { "uid": 4 }])));
    }

    #[test]
    fn un_son_en_route_attend_avec_ses_voisins() {
        let mut a = air(&[(1, "A"), (2, "B"), (3, "C")]);
        a.ple.insert(1, vec![line(0, "voix")]);
        let mut l = a.ple.items().to_vec();
        l[0]["fade_out"] = json!(2.0);
        a.ple.put_items(l);
        let here = |i: &Value| i["title"] == "voix";
        assert!(a.wire(here).is_none(), "rien à dire tant que la voix n'est pas arrivée");
        // La file avance : la voix garde sa place, devant B.
        a.receive(queue(0, vec![], list(&[(2, "B"), (3, "C")])));
        assert_eq!(order(a.ple.items()), "voixBC");
        // Une suppression ailleurs part sans attendre.
        let mut l = a.ple.items().to_vec();
        l.pop();
        a.ple.put_items(l);
        assert_eq!(a.wire(here).unwrap()["rows"], json!([{ "uid": 2 }]));
        a.receive(queue(1, vec![], list(&[(2, "B")])));
        let w = a.wire(|_| false).unwrap();
        assert_eq!((w["rows"][0]["item"]["title"].as_str(), w["rows"].as_array().unwrap().len()), (Some("voix"), 2));
    }

    #[test]
    fn copies_ordre_et_nouvelle_liaison() {
        let mut a = air(&[(1, "A"), (2, "B")]);
        let mut l = a.ple.items().to_vec();
        l.swap(0, 1);
        l.push(l[0].clone());
        a.ple.put_items(l);
        let w = a.wire(|_| false).unwrap();
        let u: Vec<u64> = w["rows"].as_array().unwrap().iter().map(uid).collect();
        assert!(u[..2] == [2, 1] && u[2] > OWN, "{w}");
        // Liaison reprise avant la réponse : ce que RT One a vraiment fait foi.
        a.restart();
        let note = a.receive(queue(0, vec![], list(&[(1, "A"), (2, "B")])));
        assert_eq!(order(a.ple.items()), "AB");
        assert!(a.wire(|_| false).is_none());
        assert!(note.is_some(), "la modification perdue est annoncée");
    }

    /// Seule la réponse s'est perdue : la modification est bien dans la file, rien n'est à refaire.
    #[test]
    fn modification_arrivee_juste_avant_la_coupure() {
        for left in [list(&[(1, "A"), (70, "X"), (2, "B")]), list(&[(70, "X"), (2, "B"), (3, "C")])] {
            let mut a = air(&[(1, "A"), (2, "B")]);
            a.ple.insert(1, vec![line(0, "X")]);
            a.wire(|_| false).unwrap();
            a.restart();
            assert!(a.receive(queue(0, vec![], left.clone())).is_none());
            assert_eq!(order(a.ple.items()), order(&left));
            assert!(a.wire(|_| false).is_none());
        }
    }

    /// RT One n'a jamais répondu à une modification : après dix secondes sa liste revient, et l'on peut continuer.
    #[test]
    fn modification_sans_reponse() {
        let mut a = air(&[(1, "A"), (2, "B")]);
        a.ple.insert(1, vec![line(0, "X")]);
        a.wire(|_| false).unwrap();
        let theirs = || queue(0, vec![], list(&[(1, "A"), (2, "B")]));
        assert!(a.receive(theirs()).is_none() && !a.acked);
        a.sent.as_mut().unwrap().2 -= LOST;
        assert!(a.receive(theirs()).is_some() && a.acked);
        assert_eq!(order(a.ple.items()), "AB");
        a.ple.insert(0, vec![line(0, "Y")]);
        assert_eq!(a.wire(|_| false).unwrap()["seq"], 2);
        a.receive(queue(2, vec![(a.last_id, 80)], list(&[(80, "Y"), (1, "A"), (2, "B")])));
        assert_eq!(order(a.ple.items()), "YAB");
    }

    /// Toute la vue Direct avec un vrai RT One ouvert, en AUTOMATIQUE, une dizaine de chansons dans sa file.
    /// `RT_LINK_ESSAI` : dossier qui contient `RT Link/config.json`, avec l'adresse et le compte.
    #[test]
    #[ignore = "demande un RT One d'essai ouvert"]
    fn antenne_reelle() {
        use rt_bricks::model::{ItemKind, PlaylistItem};
        let dir = std::path::PathBuf::from(std::env::var("RT_LINK_ESSAI").unwrap());
        std::env::set_var("APPDATA", &dir);
        let ctx = egui::Context::default();
        rt_bricks::theme::install(&ctx);
        let shot = crate::app::Shot { path: Some(String::new()), open: "live".into(), ..Default::default() };
        let mut a = App::new(ctx.clone(), shot);
        let frame = |a: &mut App| {
            a.tick();
            let _ = ctx.run(Default::default(), |ctx| {
                ctx.set_embed_viewports(true);
                egui::CentralPanel::default().show(ctx, |ui| a.live_view(ui));
                a.on_air(|a| a.insert_windows(ctx));
                a.air_windows(ctx);
                a.brick_windows(ctx);
                a.air_send(ctx);
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        // Attend que RT One ait répondu, et que sa liste (`base`) soit celle voulue.
        let until = |a: &mut App, what: &str, ok: &dyn Fn(&App) -> bool| {
            let t = Instant::now();
            while !ok(a) {
                assert!(t.elapsed().as_secs() < 15, "{what} : {} {:?}", a.msg, a.live.err);
                frame(a);
            }
        };
        let settled = |a: &App| a.air.acked && a.air.ple.items() == a.air.base.as_slice() && a.air.base.iter().all(|i| uid(i) < OWN);
        let title = |a: &App, i: usize| item::text(&a.air.base[i], "title").to_string();
        until(&mut a, "file", &|a| a.air.ready && a.air.base.len() == 20);
        let wave = |a: &App| a.air.current.as_ref().is_some_and(|c| uid(c) == a.live.wave.0) && a.live.wave.1.len() > 20 && a.live.wave.1.iter().any(|p| *p > 0.05);
        until(&mut a, "spectre", &wave);

        // Chanson insérée en deuxième, comme depuis « Chansons ».
        let new: Vec<Value> = a.cat.songs.iter().rev().take(1).map(item::song).collect();
        let name = item::text(&new[0], "title").to_string();
        a.send_air(new.clone(), false, Some((1, false)));
        until(&mut a, "insertion", &|a| settled(a) && title(a, 1) == name);
        // Déplacée, copiée, puis la copie retirée.
        let moved = uid(&a.air.base[1]);
        let mut l = a.air.ple.items().to_vec();
        l.swap(1, 2);
        a.air.ple.put_items(l);
        until(&mut a, "déplacement", &|a| settled(a) && uid(&a.air.base[2]) == moved);
        let total = a.air.total;
        a.send_air(new, true, None);
        until(&mut a, "à la fin", &|a| a.air.total == total + 1);

        // Un fichier de ce PC : une ligne l'attend, puis il arrive.
        let wav = |name: &str| {
            let p = dir.join(name).to_string_lossy().to_string();
            let mut w = hound::WavWriter::create(&p, hound::WavSpec { channels: 1, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int }).unwrap();
            (0..44100 * 3).for_each(|i| w.write_sample(((i as f32 * 0.06).sin() * 9000.0) as i16).unwrap());
            w.finalize().unwrap();
            p
        };
        let file = wav("Mon jingle été.wav");
        a.on_air(|a| a.send_file(std::path::Path::new(&file), "File", 1));
        assert!(item::text(&a.air.ple.items()[1], "path") == file && a.br.on_its_way(&file) && item::length(&a.air.ple.items()[1]) > 2.5);
        until(&mut a, "fichier", &|a| settled(a) && title(a, 1).contains("Mon jingle"));
        assert!(item::text(&a.air.base[1], "path") != file && item::length(&a.air.base[1]) > 2.5);

        // Une voix de ce PC, posée par une fenêtre de RT One.
        let voice = wav("Ma voix.wav");
        rt_bricks::remote::add_local(&voice);
        a.on_air(|a| a.open_mix(3));
        frame(&mut a);
        assert!(a.br.air && a.br.one.w.mix_editor.is_some());
        let u = a.br.one.db.new_id();
        a.br.one.db.queue.insert(3, PlaylistItem { uid: u, kind: ItemKind::VoiceTrack, title: "Ma voix.wav".into(), path: voice.clone(), marks: rt_bricks::model::Marks { end: 3.0, ..Default::default() }, ..Default::default() });
        until(&mut a, "voix", &|a| settled(a) && title(a, 3).contains("Ma voix"));
        assert!(item::text(&a.air.base[3], "path") != voice && item::kind(&a.air.base[3]) == "VoiceTrack");
        // Points réglés dans une fenêtre, sur une ligne puis sur l'objet en cours.
        a.br.one.db.queue[4].fade_out = 1.25;
        until(&mut a, "mix", &|a| settled(a) && a.air.base[4]["fade_out"] == 1.25);
        a.on_air(|a| a.open_mix(0));
        frame(&mut a);
        let mut c = a.air.current.clone().unwrap();
        c["fade_out"] = json!(2.75);
        a.air_current_edited(c);
        assert!(a.air.current_edit.is_some());
        frame(&mut a);
        until(&mut a, "mix en cours", &|a| a.air.acked && a.air.current_edit.is_none() && a.air.current.as_ref().is_some_and(|c| c["fade_out"] == 2.75));
        a.br.one.close_all();

        // Tirage au sort, modèle, boutons.
        let k = a.air.base.iter().position(|i| item::kind(i) == "Song" && !i["song_id"].is_null()).unwrap();
        let (u, was) = (uid(&a.air.base[k]), title(&a, k));
        a.live.control(&json!({ "what": "redraw", "id": u }));
        until(&mut a, "tirage", &|a| settled(a) && title(a, k) != was && a.air.base.iter().all(|i| uid(i) != u));
        let model = a.cat.playlists.iter().find(|p| p.kind == "template").map(item::template).unwrap();
        a.on_air(|a| a.ple.insert(0, vec![model]));
        until(&mut a, "modèle", &|a| settled(a) && a.air.base[..3].iter().all(|i| item::kind(i) == "Song" && !i["song_id"].is_null()));
        for what in ["skip_intro", "loop_intro", "ignore_mix_end", "refrain", "repeat", "pause"] {
            for on in [true, false] {
                a.air_button(what, on);
                until(&mut a, what, &|a| {
                    let s = &a.live.snap;
                    on == match what {
                        "skip_intro" => s.skip_intro,
                        "loop_intro" => s.loop_intro,
                        "ignore_mix_end" => s.ignore_mix_end,
                        "refrain" => s.refrain,
                        "repeat" => s.repeat,
                        _ => s.paused,
                    }
                });
            }
        }
        // Verrouillée : rien ne se modifie, d'ici non plus.
        a.air_button("block", true);
        until(&mut a, "bloc", &|a| a.live.snap.block && !a.air.ple.can_edit());
        a.air_button("block", false);
        until(&mut a, "débloqué", &|a| a.air.ple.can_edit());

        // L'objet suivant part pendant une modification : la sélection suit sa ligne, rien ne revient.
        a.air.ple.select(2..3);
        let (first, kept) = (uid(&a.air.base[0]), uid(&a.air.base[2]));
        a.live.next_only();
        let extra = a.cat.songs.iter().take(1).map(item::song).collect();
        a.send_air(extra, false, Some((5, false)));
        a.air.ple.select(2..3);
        until(&mut a, "suivant", &|a| settled(a) && a.air.current.as_ref().is_some_and(|c| uid(c) == first));
        assert!(a.air.base.iter().all(|i| uid(i) != first));
        assert_eq!(a.air.ple.sel.map(|i| uid(&a.air.base[i])), Some(kept));
        assert_eq!(a.air.base.len(), 20);
        until(&mut a, "spectre suivant", &wave);

        let id = a.cat.playlists.iter().find(|p| p.kind != "template").unwrap().id;
        let n = a.cat.playlists.iter().find(|p| p.id == id).unwrap().item_count;
        // RT One garde les publicités déjà prévues.
        let ads = a.air.base.iter().filter(|i| item::kind(i) == "Spot").count();
        a.live.control(&json!({ "what": "replace", "id": id }));
        until(&mut a, "remplacer", &|a| a.air.base.len() == n + ads);
        a.live.control(&json!({ "what": "load", "id": id }));
        until(&mut a, "ajouter", &|a| a.air.total == 2 * n + ads);
        let first = uid(&a.air.base[0]);
        a.live.control(&json!({ "what": "load_top", "id": id }));
        until(&mut a, "ajouter en haut", &|a| a.air.total == 3 * n + ads && a.air.base.get(n).is_some_and(|i| uid(i) == first));
        a.air_button("auto", false);
        until(&mut a, "manuel", &|a| !a.live.snap.automatic);
        a.air_button("clear", true);
        until(&mut a, "vider", &|a| a.air.total == 0 && a.air.ple.items().is_empty());
        a.live.disconnect();
        frame(&mut a);
        assert!(!a.air.ready && a.air.ple.items().is_empty());
    }
}
