//! Éditeur de playlists et de modèles : même disposition, mêmes gestes que dans RT One.

use crate::app::{empty, App, Confirm, Next, View};
use crate::client::Res;
use crate::item::{self, Rule};
use crate::kit::*;
use crate::protocol::*;
use crate::theme::*;
use rt_bricks::ai_view::{Wish, G_AI};
use crate::widgets::{self, col_widths, compact_menu, double_click, glyph, header_row, kind_icon, list_row, list_row_tags, menu_row, tinted, Cell, Icon, ROW_H};
use rt_bricks::{model::ItemKind, random_rule};
use eframe::egui::{self, pos2, vec2, Rect, RichText, Sense, Stroke, Ui};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Rubriques, dans l'ordre des onglets ; la dernière est la corbeille, l'icône à côté.
pub const KINDS: [&str; 4] = ["Scheduled", "Template", "Archived", "Trashed"];
pub const BIN: usize = 3;
/// `serial` de la file à l'antenne ; ceux des playlists ouvertes ne vont jamais jusque-là.
pub const AIR: u64 = 1 << 40;
const G_UPLOAD: &str = "\u{e4c0}";

/// Fenêtre ouverte au-dessus de l'éditeur. Le nombre est la ligne visée.
pub enum Win {
    /// Position d'insertion, ou lignes à modifier s'il y en a.
    RandomSong(usize, Vec<usize>, Rule),
    Jingle(usize, Vec<usize>, Rule),
    /// Position, et séquence choisie dans la fenêtre.
    Sequence(usize, Option<u64>),
    Template(usize),
    /// `true` : modifie la ligne au lieu d'en insérer une.
    Comment(usize, bool, String),
    Delay(usize, f64),
    /// Agenda ou flash info ; ne sert qu'à en remplacer un.
    News(usize),
}

pub struct Ple {
    /// Ce que le compte connecté peut faire des playlists.
    pub perm: Perm,
    /// Seules playlists qu'il peut modifier ou supprimer ; vide : toutes.
    pub mine: Vec<u64>,
    pub edit: Option<FullPlaylist>,
    /// Version connue de RT One.
    saved: Value,
    /// Change à chaque playlist ouverte : un son envoyé pour une autre n'arrive pas ici.
    pub serial: u64,
    /// Quelqu'un d'autre la modifie : lecture seule.
    pub held: Option<String>,
    pub loading: Option<u64>,
    /// Demande en cours (sauvegarde ou élaboration).
    pub busy: bool,
    /// Sauvegarde en route : ce qui était ouvert à son départ. RT One a pu recevoir une copie à la place.
    saving: Option<Value>,
    /// « Sauver une copie » est demandé, le temps d'envoyer les sons.
    pub as_copy: bool,
    /// Onglet choisi au clic sur « Sauver » : la liste y va, même si on en regarde un autre pendant l'envoi des sons.
    save_to: Option<usize>,
    /// Dates ou jours étranges : la personne a dit de sauver quand même.
    pub odd_ok: bool,
    /// Sauvegarde sans réponse : ce qu'elle était (numéro, onglet, copie), et la clé qui la fait reconnaître par RT One.
    unanswered: Option<(Value, String)>,
    /// Tirages déjà essayés pour la ligne en cours, qui rendaient la même chanson.
    draws: u8,
    pub tab: usize,
    /// Lignes sélectionnées dans la liste de gauche.
    marked: rt_bricks::marks::Marked,
    pub sel: Option<usize>,
    set: BTreeSet<usize>,
    anchor: Option<usize>,
    clipboard: Vec<Value>,
    /// Dernières lignes éliminées, avec leur place d'alors, et toute la liste juste avant.
    removed: Vec<(usize, Value)>,
    order: Vec<Value>,
    /// Ligne que « Remplacer » vise, telle qu'elle était au clic, et sa place d'alors.
    swap: Option<(usize, Value)>,
    /// Place où ira le fichier qu'on est en train de choisir.
    pick_at: Option<usize>,
    drag: Option<usize>,
    find: String,
    find_at: usize,
    pub list_search: String,
    pub list_today_only: bool,
    /// Jours choisis sous la recherche ; aucun : tous.
    pub list_days: [bool; 7],
    /// Seules playlists montrées : celles qui viennent d'être élaborées pour plusieurs journées.
    pub only: Option<BTreeSet<u64>>,
    pub batch: crate::batch::Batch,
    pub insert_at: Option<usize>,
    /// Menu « Superposition » ouvert, pour cette position.
    pub overlay_at: Option<usize>,
    /// Menu « Fond sonore » ouvert, pour cette position.
    pub bed_at: Option<usize>,
    pub win: Option<Win>,
    pub last_rule: Rule,
    /// Versions entières de la playlist, et la dernière vue.
    undo_stack: Vec<Value>,
    redo_stack: Vec<Value>,
    history_last: Option<Value>,
    history_serial: u64,
    /// Champ en cours de frappe : une seule étape pour tout le mot.
    typed: Option<(String, std::time::Instant)>,
}

/// Ce que « Annuler » ne change pas : RT One le règle.
const KEPT: [&str; 6] = ["id", "rev", "updated_at", "last_fired", "kind", "binned_at"];

/// Champs différents d'une version à l'autre.
fn changed(a: &Value, b: &Value) -> Vec<String> {
    let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else { return vec![] };
    let gone = a.keys().filter(|k| !b.contains_key(*k));
    b.iter().filter(|(k, v)| a.get(*k) != Some(v)).map(|x| x.0).chain(gone).filter(|k| !KEPT.contains(&k.as_str())).cloned().collect()
}

impl Default for Ple {
    fn default() -> Self {
        Ple {
            // Avant la connexion rien ne peut être envoyé ; ensuite RT One donne les vrais droits.
            perm: Perm::ALL,
            mine: vec![],
            edit: None,
            saved: Value::Null,
            serial: 0,
            held: None,
            loading: None,
            busy: false,
            saving: None,
            as_copy: false,
            save_to: None,
            odd_ok: false,
            unanswered: None,
            draws: 0,
            tab: 0,
            marked: Default::default(),
            sel: None,
            set: Default::default(),
            anchor: None,
            clipboard: vec![],
            swap: None,
            pick_at: None,
            removed: vec![],
            order: vec![],
            drag: None,
            find: String::new(),
            find_at: 0,
            list_search: String::new(),
            list_today_only: false,
            list_days: [false; 7],
            only: None,
            batch: Default::default(),
            insert_at: None,
            overlay_at: None,
            bed_at: None,
            win: None,
            last_rule: Rule::default(),
            undo_stack: vec![],
            redo_stack: vec![],
            history_last: None,
            history_serial: 0,
            typed: None,
        }
    }
}

/// Où sont passées les lignes quand RT One a envoyé une nouvelle liste.
pub struct Moved(Vec<Option<usize>>);

impl Moved {
    pub fn line(&self, i: usize) -> Option<usize> {
        self.0.get(i).copied().flatten()
    }
    /// Place d'insertion : à la suite de la ligne d'avant ; si elle est passée, devant celle d'après.
    pub fn place(&self, i: usize) -> usize {
        let after = (0..i).rev().find_map(|k| self.line(k)).map(|k| k + 1);
        after.or_else(|| (i..self.0.len()).find_map(|k| self.line(k))).unwrap_or(0)
    }
}

impl Ple {
    fn sync_history(&mut self) {
        let Some(e) = &self.edit else {
            (self.undo_stack, self.redo_stack, self.history_last) = Default::default();
            return;
        };
        let Some(last) = self.history_last.as_ref().filter(|_| self.history_serial == self.serial) else {
            (self.undo_stack, self.redo_stack, self.typed) = Default::default();
            (self.history_serial, self.history_last) = (self.serial, Some(e.clone()));
            return;
        };
        let mut keys = changed(last, e);
        if keys.is_empty() {
            return;
        }
        let prev = self.history_last.replace(e.clone());
        let field = keys.pop().filter(|k| keys.is_empty() && !k.ends_with("items"));
        // Des lettres qui se suivent dans le même champ font une seule étape.
        let goes_on = self.typed.take().is_some_and(|(k, at)| Some(&k) == field.as_ref() && at.elapsed().as_secs() < 2);
        self.typed = field.map(|k| (k, std::time::Instant::now()));
        self.redo_stack.clear();
        if goes_on {
            return;
        }
        self.undo_stack.extend(prev);
        if self.undo_stack.len() > 50 {
            self.undo_stack.remove(0);
        }
    }

    /// RT One a complété la liste (numéros de lignes...) : ce n'est pas une modification à annuler.
    fn settle_history(&mut self) {
        self.history_last.clone_from(&self.edit);
    }

    /// Les versions gardées pour « Annuler » et « Rétablir ».
    fn versions(&mut self) -> impl Iterator<Item = &mut Value> {
        self.undo_stack.iter_mut().chain(&mut self.redo_stack).chain(&mut self.history_last)
    }

    fn apply_history(&mut self, snap: Value) {
        let Some(e) = &mut self.edit else { return };
        for (k, v) in snap.as_object().into_iter().flatten().filter(|(k, _)| !KEPT.contains(&k.as_str())) {
            e[k] = v.clone();
        }
        let n = e["items"].as_array().map_or(0, |a| a.len());
        self.sel = self.sel.filter(|&i| i < n);
        self.anchor = self.anchor.filter(|&i| i < n);
        self.set.retain(|&i| i < n);
        // Des lignes éliminées sont peut-être déjà revenues.
        self.removed.clear();
        self.typed = None;
        self.settle_history();
    }

    fn undo(&mut self) -> bool {
        let Some(cur) = self.edit.clone() else { return false };
        let Some(prev) = self.undo_stack.pop() else { return false };
        self.apply_history(prev);
        self.redo_stack.push(cur);
        true
    }

    fn redo(&mut self) -> bool {
        let Some(cur) = self.edit.clone() else { return false };
        let Some(next) = self.redo_stack.pop() else { return false };
        self.apply_history(next);
        self.undo_stack.push(cur);
        true
    }

    /// Abandonne ce qui n'est pas sauvé : la playlist redevient telle que RT One la connaît. « Annuler » (Ctrl+Z) ramène les changements.
    pub fn revert(&mut self) -> bool {
        if !self.dirty() {
            return false;
        }
        self.sync_history();
        let Some(cur) = self.edit.replace(self.saved.clone()) else { return false };
        self.undo_stack.push(cur);
        self.redo_stack.clear();
        let n = self.items().len();
        self.sel = self.sel.filter(|&i| i < n);
        self.anchor = self.anchor.filter(|&i| i < n);
        self.set.retain(|&i| i < n);
        self.removed.clear();
        self.typed = None;
        self.settle_history();
        true
    }

    /// Nouvelle liaison : les réponses attendues ne viendront plus.
    pub fn unhook(&mut self) {
        (self.busy, self.as_copy, self.odd_ok) = (false, false, false);
        (self.saving, self.save_to, self.loading) = (None, None, None);
    }

    /// « Sauver » a été annulé avant de partir.
    pub fn drop_save(&mut self) {
        (self.as_copy, self.odd_ok, self.save_to) = (false, false, None);
    }

    /// La file à l'antenne : ses droits viennent avec la liaison.
    pub fn air() -> Self {
        Ple { serial: AIR, perm: Perm::default(), edit: Some(json!({ "id": 0, "items": [] })), ..Default::default() }
    }
    /// Les lignes, même en lecture seule : un son arrive aussi quand la playlist est verrouillée.
    fn raw(&mut self) -> Option<&mut Vec<Value>> {
        self.edit.as_mut()?.get_mut("items")?.as_array_mut()
    }
    pub fn each_item(&mut self, f: impl FnMut(&mut Value)) {
        self.raw().into_iter().flatten().for_each(f);
    }
    /// Liste venue de RT One : la sélection et les fenêtres suivent leurs lignes, reconnues à leur numéro.
    pub fn set_air(&mut self, new: Vec<Value>) -> Moved {
        let uid = |v: &Value| v["uid"].as_u64().filter(|u| *u != 0);
        let m = Moved(self.items().iter().map(|o| uid(o).and_then(|u| new.iter().position(|n| uid(n) == Some(u)))).collect());
        let line = |i: Option<usize>| i.and_then(|i| m.line(i));
        (self.sel, self.anchor, self.drag) = (line(self.sel), line(self.anchor), line(self.drag));
        self.set = self.set.iter().filter_map(|i| m.line(*i)).collect();
        self.insert_at = self.insert_at.map(|i| m.place(i));
        self.overlay_at = self.overlay_at.map(|i| m.place(i));
        self.bed_at = self.bed_at.map(|i| m.place(i));
        self.pick_at = self.pick_at.map(|i| m.place(i));
        if let Some(w) = &mut self.win {
            let kept = match w {
                Win::RandomSong(_, l, _) | Win::Jingle(_, l, _) if !l.is_empty() => {
                    *l = l.iter().filter_map(|i| m.line(*i)).collect();
                    (!l.is_empty()).then_some(())
                }
                Win::Comment(i, true, _) => m.line(*i).map(|k| *i = k),
                Win::RandomSong(i, ..) | Win::Comment(i, ..) | Win::Jingle(i, ..) | Win::Sequence(i, _) | Win::Template(i) | Win::News(i) | Win::Delay(i, _) => Some(*i = m.place(*i)),
            };
            if kept.is_none() {
                self.win = None;
            }
        }
        if let Some(l) = self.raw() {
            *l = new;
        }
        m
    }
    pub fn uses(&self, path: &str) -> bool {
        self.items().iter().any(|i| ["path", "carpet"].iter().any(|k| item::text(i, k) == path))
    }
    /// Playlists supprimées : la liste de celles qui viennent d'être élaborées ne les attend plus.
    pub fn forget(&mut self, ids: &[u64]) {
        if let Some(o) = &mut self.only {
            o.retain(|id| !ids.contains(id));
        }
        if self.only.as_ref().is_some_and(|o| o.is_empty()) {
            self.only = None;
        }
    }
    pub fn close_insert(&mut self) {
        (self.insert_at, self.overlay_at, self.bed_at, self.win, self.swap) = (None, None, None, None, None);
    }

    pub fn id(&self) -> Option<u64> {
        self.edit.as_ref()?["id"].as_u64().filter(|id| *id != 0)
    }
    /// Des changements d'ici manquent à RT One, même si quelqu'un d'autre vient de prendre la playlist.
    pub fn dirty(&self) -> bool {
        self.edit.as_ref().is_some_and(|e| *e != self.saved)
    }
    pub fn in_bin(&self) -> bool {
        self.edit.as_ref().is_some_and(|e| e["kind"] == KINDS[BIN])
    }
    /// Une playlist pas encore dans RT One demande le droit d'ajouter, les autres celui d'éditer.
    fn allowed(&self) -> bool {
        self.id().map_or(self.perm.add, |id| self.edits(id))
    }
    /// Fait partie des playlists laissées à ce compte ; les autres ne sont pas montrées.
    fn reaches(&self, id: u64) -> bool {
        self.mine.is_empty() || self.mine.contains(&id)
    }
    /// Droit de modifier cette playlist de RT One.
    pub fn edits(&self, id: u64) -> bool {
        self.perm.edit && self.reaches(id)
    }
    /// Droit de la supprimer.
    pub fn deletes(&self, id: u64) -> bool {
        self.perm.delete && self.reaches(id)
    }
    pub fn can_edit(&self) -> bool {
        self.edit.is_some() && self.held.is_none() && !self.in_bin() && self.allowed()
    }
    /// Playlist réservée à ce poste dans RT One.
    pub fn reserved(&self) -> Option<u64> {
        self.id().filter(|id| self.held.is_none() && self.edits(*id))
    }
    /// Sauver depuis un autre onglet crée une copie, donc une nouvelle playlist.
    fn copies(&self) -> bool {
        self.copies_to(self.tab)
    }
    fn copies_to(&self, tab: usize) -> bool {
        tab != BIN && self.edit.as_ref().is_some_and(|e| e["kind"] != KINDS[tab])
    }
    /// Rien ne se crée dans la corbeille ni dans les archives.
    fn new_kind(&self) -> &'static str {
        if matches!(self.tab, 1 | 2) { KINDS[1] } else { KINDS[0] }
    }
    fn can_save(&self) -> bool {
        self.can_save_to(self.tab)
    }
    fn can_save_to(&self, tab: usize) -> bool {
        self.can_edit() && (self.perm.add || self.id().is_none() || !self.copies_to(tab))
    }
    pub fn items(&self) -> &[Value] {
        self.edit.as_ref().and_then(|e| e["items"].as_array()).map_or(&[], |v| v)
    }
    fn items_mut(&mut self) -> Option<&mut Vec<Value>> {
        if !self.can_edit() {
            return None;
        }
        self.edit.as_mut()?.get_mut("items")?.as_array_mut()
    }
    /// Clic sur une ligne : seul, Ctrl (ajoute ou retire) ou Maj (depuis la dernière ligne cliquée).
    fn click(&mut self, i: usize, ctrl: bool, shift: bool) {
        match self.anchor.filter(|_| shift) {
            Some(a) => self.set.extend(a.min(i)..=a.max(i)),
            None if ctrl => {
                if !self.set.remove(&i) {
                    self.set.insert(i);
                }
            }
            None => self.set = [i].into(),
        }
        // Une ligne retirée au Ctrl+clic ne reste pas la ligne courante.
        self.sel = if self.set.contains(&i) { Some(i) } else { self.set.iter().min().copied() };
        self.anchor = Some(i);
    }
    pub fn select(&mut self, r: std::ops::Range<usize>) {
        self.sel = (!r.is_empty()).then_some(r.start);
        self.anchor = self.sel;
        self.set = r.collect();
    }
    /// Ferme la playlist ; l'onglet, la recherche et le presse-papiers restent.
    pub fn clear(&mut self) {
        *self = Ple {
            perm: self.perm,
            mine: std::mem::take(&mut self.mine),
            serial: self.serial + 1,
            tab: self.tab,
            list_search: std::mem::take(&mut self.list_search),
            list_today_only: self.list_today_only,
            list_days: self.list_days,
            only: self.only.take(),
            batch: std::mem::take(&mut self.batch),
            clipboard: std::mem::take(&mut self.clipboard),
            last_rule: std::mem::take(&mut self.last_rule),
            ..Default::default()
        };
    }
    pub fn new_list(&mut self, kind: &'static str) {
        self.clear();
        self.tab = KINDS.iter().position(|k| *k == kind).unwrap_or(0);
        let e = json!({
            "id": 0, "title": t!("Nouvelle Liste"), "comment": "", "kind": kind, "start_minute": 0, "start_second": 0, "start_date": "", "end_date": "",
            "scheduled": true, "days": vec![true; 7], "items": [], "template_items": [], "nonstop": false, "stop_current": false, "no_cut": false,
            "append_previous": false, "shuffle": false, "cancel_if_missing": false, "hide_title": false, "ignore_distance": false, "rev": 1,
        });
        self.saved = e.clone();
        self.edit = Some(e);
    }
    /// Reprend le nom et la durée actuels des modèles intégrés.
    pub fn refresh_templates(&mut self, cat: &RemoteCatalog) {
        let past = self.undo_stack.iter_mut().chain(&mut self.redo_stack).chain(&mut self.history_last);
        for pl in self.edit.iter_mut().chain([&mut self.saved]).chain(past) {
            for key in ["items", "template_items"] {
                for it in pl.get_mut(key).and_then(|v| v.as_array_mut()).into_iter().flatten().filter(|i| item::kind(i) == "Template") {
                    if let Some(p) = cat.playlists.iter().find(|p| Some(p.id) == it["template_id"].as_u64()) {
                        it["title"] = json!(p.title);
                        if let Some(m) = it.get_mut("marks").and_then(|m| m.as_object_mut()) {
                            m.insert("end".into(), json!(p.duration));
                        }
                    }
                }
            }
        }
    }
    /// Insère des lignes et les sélectionne. Chacune recevra son numéro de RT One.
    pub fn insert(&mut self, at: usize, mut new: Vec<Value>) -> bool {
        let Some(items) = self.items_mut() else { return false };
        let at = at.min(items.len());
        let n = new.len();
        new.iter_mut().for_each(item::complete);
        items.splice(at..at, new);
        self.select(at..at + n);
        true
    }
    /// Lignes revenues des fenêtres de RT One.
    pub fn put_items(&mut self, new: Vec<Value>) {
        if let Some(l) = self.items_mut() {
            *l = new;
        }
    }
    /// Le son `local` de ce PC est arrivé dans RT One, où il s'appelle `there`.
    pub fn swap_sound(&mut self, local: &str, there: &str) {
        let swap = |l: &mut [Value]| crate::bridge::swap_sound(l, local, there);
        if let Some(l) = self.raw() {
            swap(l);
        }
        // Annuler ne ramène pas le chemin de ce PC : le son est déjà là-bas.
        for v in self.versions() {
            for key in ["items", "template_items"] {
                if let Some(l) = v.get_mut(key).and_then(|l| l.as_array_mut()) {
                    swap(l);
                }
            }
        }
        swap(&mut self.clipboard);
        for (_, it) in &mut self.removed {
            swap(std::slice::from_mut(it));
        }
        swap(&mut self.order);
    }
    /// Remplace une ligne en gardant ses actions, qui tiennent à la place dans la playlist.
    pub fn replace(&mut self, at: usize, mut new: Value) {
        if let Some(old) = self.items_mut().and_then(|l| l.get_mut(at)) {
            for key in ["on_start", "on_end", "skip_if"] {
                if let Some(v) = old.get(key).filter(|v| !v.is_null()) {
                    new[key] = v.clone();
                }
            }
            if item::on_bed(old) && matches!(item::kind(&new), "Song" | "File" | "Jingle") {
                new["over_bed"] = json!(true);
            }
            item::complete(&mut new);
            for key in ["sequence_id", "from_template"] {
                if new[key].is_null() && !old[key].is_null() {
                    new[key] = old[key].clone();
                }
            }
            new["uid"] = old["uid"].clone();
            *old = new;
        }
    }
    /// Où se trouve maintenant la ligne à remplacer : la liste a pu bouger pendant qu'on choisissait.
    fn swap_line(&self) -> Option<usize> {
        let (at, old) = self.swap.as_ref()?;
        let l = self.items();
        match old["uid"].as_u64().filter(|u| *u != 0) {
            Some(u) => l.iter().position(|i| i["uid"].as_u64() == Some(u)),
            None => l.get(*at).filter(|i| *i == old).map(|_| *at).or_else(|| l.iter().position(|i| i == old)),
        }
    }
    /// Met l'objet choisi à la place `at` ou, pour « Remplacer », à celle de la ligne visée. Faux si elle n'est plus là.
    fn put(&mut self, at: usize, new: Value, air: bool) -> bool {
        if self.swap.is_none() {
            return self.insert(at, vec![new]);
        }
        let at = self.swap_line();
        self.swap = None;
        let Some(at) = at else { return false };
        let (s, e) = block(self.items(), at);
        // RT One remplit une séquence ou un modèle quand la ligne arrive : il lui faut une nouvelle ligne.
        if e - s > 1 || (air && matches!(item::kind(&new), "SequenceMarker" | "Template")) {
            if let Some(l) = self.items_mut() {
                l.drain(s..e);
            }
            return self.insert(s, vec![new]);
        }
        self.replace(at, new);
        self.select(at..at + 1);
        self.can_edit()
    }
    fn take_selected(&mut self) -> Vec<(usize, Value)> {
        let set = std::mem::take(&mut self.set);
        let Some(items) = self.items_mut() else { return vec![] };
        let n = items.len();
        let mut out: Vec<(usize, Value)> = set.into_iter().rev().filter(|i| *i < n).map(|i| (i, items.remove(i))).collect();
        out.reverse();
        // Un Maj+clic ne part pas d'une ligne qui n'est plus là.
        (self.sel, self.anchor) = (None, None);
        out
    }
    /// Élimine la sélection, qui pourra revenir.
    fn drop_selected(&mut self) {
        let before = self.items().to_vec();
        let gone = self.take_selected();
        if !gone.is_empty() {
            (self.removed, self.order) = (gone, before);
        }
    }
    /// Remet les lignes éliminées derrière leur voisine d'avant, sinon devant celle d'après, même si la liste a changé.
    fn put_back(&mut self) {
        let (back, order) = (std::mem::take(&mut self.removed), std::mem::take(&mut self.order));
        let same = |a: &Value, b: &Value| if a["uid"].as_u64().is_some_and(|u| u != 0) { a["uid"] == b["uid"] } else { a == b };
        let mut set = BTreeSet::new();
        if let Some(l) = self.items_mut() {
            for (at, it) in back {
                if it["uid"].as_u64().is_some_and(|u| u != 0 && l.iter().any(|x| x["uid"] == u)) {
                    continue;
                }
                // Deux lignes pareilles : la plus proche de sa place d'alors.
                let find = |i: usize| (0..l.len()).filter(|n| same(&order[i], &l[*n])).min_by_key(|n| n.abs_diff(i));
                let to = (0..at.min(order.len())).rev().find_map(find).map(|i| i + 1).or_else(|| (at + 1..order.len()).find_map(find)).unwrap_or(0);
                l.insert(to, it);
                set = set.into_iter().map(|s| if s >= to { s + 1 } else { s }).collect();
                set.insert(to);
            }
        }
        self.sel = set.first().copied();
        self.set = set;
    }
    fn move_to(&mut self, to: usize) {
        let before = self.set.iter().filter(|i| **i < to).count();
        let moved: Vec<Value> = self.take_selected().into_iter().map(|m| m.1).collect();
        let n = moved.len();
        if let Some(items) = self.items_mut() {
            let at = (to - before).min(items.len());
            items.splice(at..at, moved);
            self.select(at..at + n);
        }
    }
    /// Monter, descendre ou mettre en tête toute la sélection, qui reste groupée.
    fn shift(&mut self, a: Act) {
        let (Some(first), Some(last)) = (self.set.first().copied(), self.set.last().copied()) else { return };
        match a {
            Act::Up if first > 0 => self.move_to(first - 1),
            Act::Down if last + 1 < self.items().len() => self.move_to(last + 2),
            Act::Top => self.move_to(0),
            _ => {}
        }
    }
    fn total(&self, cat: &RemoteCatalog) -> f64 {
        let l = self.items();
        (0..l.len()).map(|i| step(l, i, cat)).sum()
    }
}

/// Lignes qui forment un tout avec la ligne `at` : une séquence publicitaire ou un agenda.
fn block(l: &[Value], at: usize) -> (usize, usize) {
    let (seq, news) = (&l[at]["sequence_id"], &l[at]["news"]["block"]);
    let marker = |i: usize| item::kind(&l[i]) == "SequenceMarker";
    let same = |i: usize| if seq.is_null() { !news.is_null() && l[i]["news"]["block"] == *news } else { l[i]["sequence_id"] == *seq };
    let (mut s, mut e) = (at, at + 1);
    // Deux fois la même séquence à la suite : chacune commence par sa ligne de titre.
    while s > 0 && same(s - 1) && !marker(s) {
        s -= 1;
    }
    while e < l.len() && same(e) && !marker(e) {
        e += 1;
    }
    (s, e)
}

/// Durée d'une ligne dans le déroulement ; une séquence pub compte pour ses spots du jour.
fn step(l: &[Value], i: usize, cat: &RemoteCatalog) -> f64 {
    seq_len(l, i, cat).unwrap_or_else(|| item::advance(&l[i], &l[i + 1..]))
}

/// Lignes que le clic droit sur `i` permet de régler ensemble : les créneaux de chansons aléatoires de la
/// sélection, ou tous ses jingles. `None` : la ligne `i` ne se règle pas.
fn random_rows(items: &[Value], sel: &BTreeSet<usize>, i: usize) -> Option<Vec<usize>> {
    let kind = item::kind(items.get(i)?);
    let ok = |k: &usize| items.get(*k).is_some_and(|it| item::kind(it) == kind && (kind == "Jingle" || (kind == "Song" && !it["rule"].is_null())));
    ok(&i).then(|| sel.iter().copied().filter(ok).collect())
}

/// Ce qui entoure les créneaux de chansons `mine`. Le contenu d'un modèle intégré n'est pas connu ici : il ne compte pas.
fn around(l: &[Value], mine: &[usize], cat: &RemoteCatalog) -> random_rule::Around {
    let mut a = random_rule::Around { mine: mine.len().max(1), ..Default::default() };
    for (i, it) in l.iter().enumerate().filter(|(i, it)| !mine.contains(i) && item::kind(it) != "Template") {
        match item::rule(it).filter(|_| item::kind(it) == "Song") {
            Some(r) => a.slot(r),
            None => a.air += step(l, i, cat),
        }
    }
    a
}

fn seq_len(l: &[Value], i: usize, cat: &RemoteCatalog) -> Option<f64> {
    let id = l[i]["sequence_id"].as_u64().filter(|_| item::kind(&l[i]) == "SequenceMarker")?;
    if l.get(i + 1).is_some_and(|n| n["sequence_id"].as_u64() == Some(id)) {
        return None;
    }
    cat.sequences.iter().find(|s| s.id == id).map(|s| s.duration)
}

impl App {
    // ------------------------------------------------------------ réponses de RT One
    pub fn playlist_opened(&mut self, held: Option<String>, res: Res<FullPlaylist>) {
        let asked = self.ple.loading.take();
        match res {
            Ok(p) => {
                if self.ple.edit.is_some() {
                    // Une autre liste a pris la place pendant l'ouverture : celle-ci est rendue aux collègues.
                    if let Some(id) = p["id"].as_u64().filter(|id| held.is_none() && self.ple.edits(*id) && self.ple.id() != Some(*id)) {
                        self.api.unlock(id);
                    }
                    return;
                }
                if asked.is_some() && p["id"].as_u64() != asked {
                    // Réservée en passant, puis quittée pour une autre avant d'arriver.
                    if let Some(id) = p["id"].as_u64().filter(|id| held.is_none() && self.ple.edits(*id)) {
                        self.api.unlock(id);
                    }
                    // Réponse à une demande d'avant : la bonne arrive encore.
                    self.ple.loading = asked;
                    return;
                }
                let kind = p["kind"].as_str().unwrap_or("Scheduled");
                self.ple.clear();
                self.ple.tab = KINDS.iter().position(|k| *k == kind).unwrap_or(0);
                match &held {
                    None if !p["id"].as_u64().is_some_and(|id| self.ple.edits(id)) => self.say(tf!("« {} » ouverte en lecture seule", item::text(&p, "title"))),
                    Some(h) => self.fail(tf!("{h} : ouverte en lecture seule")),
                    None => self.say(tf!("« {} » ouverte", item::text(&p, "title"))),
                }
                self.ple.held = held;
                self.ple.saved = p.clone();
                self.ple.edit = Some(p);
                let cat = self.cat.clone();
                self.ple.refresh_templates(&cat);
                self.resumed();
            }
            Err(e) if e.code == 404 && self.resume_gone() => {}
            Err(e) => self.fail(e.msg),
        }
    }

    /// Playlists que ce compte vient de créer : s'il est limité à certaines, RT One les ajoute aux siennes.
    pub fn created(&mut self, ids: &[u64]) {
        if !self.me.only.is_empty() {
            self.me.only.extend(ids);
            self.ple.mine = self.me.only.clone();
        }
    }

    pub fn playlist_saved(&mut self, serial: u64, sent: FullPlaylist, res: Res<FullPlaylist>) {
        if serial != self.ple.serial {
            // La liste sauvée a été fermée entre-temps : celle qui est ouverte n'a rien à voir avec cette réponse.
            match res {
                Ok(p) => {
                    self.say(tf!("« {} » enregistrée dans RT One (rév. {})", item::text(&p, "title"), p["rev"]));
                    if let Some(id) = p["id"].as_u64().filter(|_| sent["id"] == 0) {
                        self.created(&[id]);
                        self.ple.only.iter_mut().for_each(|o| _ = o.insert(id));
                    }
                    self.sync();
                }
                Err(e) => self.fail(tf!("« {} » n'est pas sauvée dans RT One : {}", item::text(&sent, "title"), e.msg)),
            }
            return;
        }
        self.ple.busy = false;
        // Sans réponse, la prochaine sauvegarde garde la même clé : RT One a peut-être déjà reçu celle-ci.
        if res.as_ref().err().is_none_or(|e| e.code != 0) {
            self.ple.unanswered = None;
        }
        self.ple.sync_history();
        match res {
            Ok(p) => {
                self.say(tf!("« {} » enregistrée dans RT One (rév. {})", item::text(&p, "title"), p["rev"]));
                let was = self.ple.saving.take().unwrap_or_else(|| sent.clone());
                // Une copie est partie : elle prend la place de l'originale, qui est rendue.
                let copy = was["id"] != sent["id"];
                if let Some(id) = p["id"].as_u64().filter(|_| sent["id"] == 0) {
                    self.created(&[id]);
                }
                if let (true, Some(id)) = (copy && self.ple.edit.as_ref().is_some_and(|e| e["id"] == was["id"]), self.ple.reserved()) {
                    self.api.unlock(id);
                }
                if let Some(e) = &mut self.ple.edit {
                    let new = sent["id"] == 0;
                    // Une playlist créée pendant que la liste est réduite s'y voit aussi.
                    if let (true, Some(o), Some(id)) = (new, &mut self.ple.only, p["id"].as_u64()) {
                        o.insert(id);
                    }
                    if *e == was {
                        *e = p.clone();
                        (self.ple.saved, self.ple.held) = (p, None);
                    } else if e["id"] == was["id"] {
                        // Modifiée pendant l'envoi : ces changements-là restent à sauver.
                        for k in ["id", "rev", "updated_at"].into_iter().chain(["kind", "title"].into_iter().filter(|_| copy)) {
                            e[k] = p[k].clone();
                        }
                        (self.ple.saved, self.ple.held) = (p, None);
                    }
                    self.ple.settle_history();
                    if let Some(id) = self.ple.reserved().filter(|_| new) {
                        self.api.lock(id);
                    }
                }
                self.sync();
            }
            Err(e) => {
                self.ple.saving = None;
                self.conflict(e)
            }
        }
    }

    pub fn playlist_generated(&mut self, sent: FullPlaylist, res: Res<FullPlaylist>) {
        // Une sauvegarde en route attend encore sa propre réponse.
        self.ple.busy = self.ple.saving.is_some();
        match res {
            Ok(p) if self.ple.edit.as_ref() == Some(&sent) => {
                let left = p["items"].as_array().into_iter().flatten().filter(|i| !i["rule"].is_null() && i["song_id"].is_null() && item::text(i, "path").is_empty()).count();
                if let Some(e) = &mut self.ple.edit {
                    e["items"] = p["items"].clone();
                    e["template_items"] = p["template_items"].clone();
                }
                // La liste n'a plus les mêmes lignes.
                self.ple.select(0..0);
                self.ple.removed.clear();
                if left > 0 {
                    self.fail(tf!("{left} créneau(x) sans titre correspondant dans la base : ils seront tirés au sort à l'antenne"));
                } else {
                    self.say(t!("Créneaux élaborés : « Rétablir modèle » pour revenir en arrière, « Sauver » pour garder"));
                }
            }
            Ok(_) => self.fail(t!("La playlist a changé pendant l'élaboration : recommencez")),
            Err(e) => self.fail(e.msg),
        }
    }

    pub fn line_redrawn(&mut self, sent: FullPlaylist, at: usize, res: Res<FullPlaylist>) {
        self.ple.busy = self.ple.saving.is_some();
        match res {
            Ok(p) if self.ple.edit.as_ref() == Some(&sent) => match p["items"].get(at).filter(|i| !i["song_id"].is_null()) {
                // La même chanson : le tirage est refait, quelques fois au plus.
                Some(new) if new["song_id"] == sent["items"][at]["song_id"] => {
                    if self.ple.draws < 5 {
                        self.ple.draws += 1;
                        return self.draw(at);
                    }
                    self.fail(t!("Aucune autre chanson correspondante trouvée"));
                }
                Some(new) => {
                    let mut new = new.clone();
                    // Choisie à la main, elle ne devient pas un créneau aléatoire.
                    if sent["items"][at]["rule"].is_null() {
                        new["rule"] = Value::Null;
                    }
                    self.say(tf!("Remplacé par : {}", item::text(&new, "title")));
                    self.ple.replace(at, new);
                }
                None => self.fail(t!("Aucune autre chanson correspondante trouvée")),
            },
            Ok(_) => self.fail(t!("La playlist a changé pendant le tirage : recommencez")),
            Err(e) => self.fail(e.msg),
        }
    }

    // ------------------------------------------------------------ actions
    /// Clic sur « Sauver » : la liste va dans l'onglet affiché en ce moment.
    pub fn save_playlist(&mut self) {
        (self.ple.save_to, self.ple.odd_ok) = (Some(self.ple.tab), false);
        self.save_checked();
    }

    /// Suite d'un « Sauver » déjà demandé.
    pub fn save_checked(&mut self) {
        let copy = self.ple.as_copy && self.ple.perm.add && self.ple.edit.is_some();
        let to = self.ple.save_to.unwrap_or(self.ple.tab);
        if self.ple.busy || !(copy || self.ple.can_save_to(to)) {
            return;
        }
        if let Some(d) = ["start_date", "end_date"].iter().filter_map(|k| self.ple.edit.as_ref().map(|e| item::text(e, k))).find(|d| !d.trim().is_empty() && crate::batch::read(d).is_none()) {
            self.ple.as_copy = false;
            return self.fail(tf!("Date incorrecte : « {d} ». Écrivez-la AAAA-MM-JJ, ou choisissez-la dans le calendrier."));
        }
        let list = !matches!(KINDS[to], "Template" | "Archived");
        let odd = self.ple.edit.as_ref().map_or(vec![], |e| crate::batch::odd(e, list, chrono::Local::now().date_naive()));
        if !odd.is_empty() && !self.ple.odd_ok {
            self.confirm = Some(Confirm::Odd(odd));
            return;
        }
        self.ple.odd_ok = true;
        // Envoyer consomme des données : jamais sans l'avoir demandé.
        let unsent = self.unsent();
        if !unsent.is_empty() {
            self.confirm = Some(Confirm::SendAndSave(unsent.iter().map(|p| crate::bridge::file_name(p).to_string()).collect()));
            return;
        }
        self.save_now();
    }

    /// Envoie ce qui manque, puis sauve.
    pub fn save_now(&mut self) {
        if self.wait_sounds() {
            return self.say(t!("Un son part encore vers RT One : la playlist sera sauvée dès son arrivée"));
        }
        let Some(mut p) = self.ple.edit.clone() else { return };
        self.ple.saving = Some(p.clone());
        let to = self.ple.save_to.take().unwrap_or(self.ple.tab);
        let copy = self.ple.as_copy;
        // Ce qui est ouvert ici ne change qu'une fois la copie arrivée : un échec ne coûte rien.
        if std::mem::take(&mut self.ple.as_copy) {
            p["title"] = json!(format!("{} (copie)", item::text(&p, "title")));
            if self.ple.in_bin() {
                p["kind"] = json!(KINDS[0]);
            }
            (p["id"], p["rev"]) = (json!(0), json!(1));
        } else if self.ple.copies_to(to) {
            // Comme dans RT One : sauver depuis un autre onglet y met une copie, l'original reste.
            p["kind"] = json!(KINDS[to]);
            (p["id"], p["rev"]) = (json!(0), json!(1));
        }
        self.ple.busy = true;
        self.say(t!("Sauvegarde dans RT One..."));
        let what = json!([p["id"], p["kind"], copy]);
        let old = self.ple.unanswered.take().filter(|u| u.0 == what).map(|u| u.1);
        let key = old.unwrap_or_else(crate::client::new_key);
        self.ple.unanswered = Some((what, key.clone()));
        self.api.save(self.ple.serial, p, key);
    }

    pub fn save_copy(&mut self) {
        if !self.ple.perm.add {
            return self.fail(t!("Votre compte ne permet pas de créer une playlist"));
        }
        self.ple.as_copy = true;
        self.save_playlist();
    }

    pub fn duplicate_playlist(&mut self) {
        let Some(mut e) = self.ple.edit.clone() else { return };
        self.close_playlist();
        e["id"] = json!(0);
        e["rev"] = json!(1);
        e["last_fired"] = json!("");
        // Rien ne se crée dans la corbeille.
        if e["kind"] == KINDS[BIN] {
            e["kind"] = json!(KINDS[0]);
        }
        self.ple.tab = KINDS.iter().position(|k| e["kind"] == *k).unwrap_or(0);
        e["title"] = json!(format!("{} (copie)", item::text(&e, "title")));
        // Au même horaire que l'original, l'une des deux ne passerait jamais : la copie attend le sien.
        let paused = e["kind"] == KINDS[0] && e["scheduled"] != false;
        e["scheduled"] = json!(false);
        self.ple.edit = Some(e);
        self.say(if paused { t!("Copie prête, inactive : réglez son horaire, cochez « Active », puis « Sauver »") } else { t!("Copie prête : « Sauver » pour l'enregistrer dans RT One") });
    }

    /// Fait tirer au sort une seule ligne par RT One, qui respecte ses règles de rotation.
    fn redraw(&mut self, at: usize) {
        self.ple.draws = 0;
        self.draw(at);
    }

    fn draw(&mut self, at: usize) {
        let Some(sent) = self.ple.edit.clone() else { return };
        let mut ask = sent.clone();
        for (i, it) in ask["items"].as_array_mut().into_iter().flatten().enumerate() {
            if i == at {
                if it["rule"].is_null() {
                    it["rule"] = json!(Rule::default());
                }
                it["song_id"] = Value::Null;
                it["path"] = json!("");
            } else {
                it["rule"] = Value::Null;
            }
        }
        self.ple.busy = true;
        self.say(t!("Tirage au sort dans RT One..."));
        self.api.redraw(sent, ask, at);
    }

    /// Ajoute un ou plusieurs fichiers de ce PC. À l'antenne ils partent tout de suite ; dans une playlist,
    /// ils attendent ici « Envoyer les nouveaux fichiers ».
    pub fn send_file(&mut self, path: &std::path::Path, kind: &'static str, at: usize) {
        self.send_files(&[path.to_path_buf()], kind, at);
    }

    pub fn send_files(&mut self, paths: &[std::path::PathBuf], kind: &'static str, at: usize) {
        let mut items = Vec::with_capacity(paths.len());
        let mut names = Vec::with_capacity(paths.len());
        for path in paths {
            let p = path.to_string_lossy().to_string();
            rt_bricks::remote::add_local(&p);
            self.br.pick_again(&p);
            let Some(end) = rt_bricks::audio::quick_duration(&p).filter(|d| *d > 0.0) else {
                self.fail(tf!("Fichier audio illisible : {}", crate::bridge::file_name(&p)));
                continue;
            };
            let name = crate::bridge::file_name(&p).to_string();
            names.push(name.clone());
            let mut it = json!({ "kind": kind, "title": name, "path": p, "marks": { "start": 0.0, "intro": 0.0, "refrain_in": 0.0, "refrain_out": 0.0, "outro": 0.0, "end": end, "fade_in": 0.0 } });
            // Fichier du même nom déjà réglé dans RT One : ses points reviennent.
            if let Some(k) = self.br.one.db.preset(&p, end) {
                (it["marks"], it["fade_out"], it["volume"], it["points"]) = (json!(k.marks), json!(k.fade_out), json!(k.volume), json!("Done"));
            }
            items.push(it);
        }
        if items.is_empty() {
            self.ple.swap = None;
            return;
        }
        let done = if self.ple.swap.is_some() { self.put(at, items.remove(0)) } else { self.ple.insert(at, items) };
        if !done {
            return;
        }
        let label = if names.len() == 1 { names[0].clone() } else { tf!("{} fichiers", names.len()) };
        if self.in_air {
            // RT One ne reçoit les lignes qu'une fois les fichiers entièrement arrivés.
            self.say(tf!("Envoi de {label} : ajout dans la file de RT One dès leur arrivée"));
            self.send_sounds();
        } else {
            self.view = View::Playlists;
            self.say(tf!("{label} ajouté(s), pas encore envoyé(s) : « Envoyer les nouveaux fichiers » quand tout est bon"));
        }
    }

    // ------------------------------------------------------------ vue
    pub fn playlist_view(&mut self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        let (lw, rw) = if area.width() > 1200.0 { (264.0, 280.0) } else { (222.0, 280.0) };
        let list = area.with_max_x(area.left() + lw);
        let insp = area.with_min_x(area.right() - rw);
        let mid = Rect::from_min_max(pos2(list.right() + 14.0, area.top()), pos2(insp.left() - 14.0, area.bottom()));

        ui.painter().rect_filled(list, 10.0, PANEL());
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("ple_list").max_rect(list.shrink(10.0)), |ui| self.saved_lists(ui, lw - 20.0));
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("ple_mid").max_rect(mid), |ui| {
            if self.ple.edit.is_some() {
                self.center_column(ui, mid.width());
            } else if self.ple.loading.is_some() {
                empty(ui, Icon::EditList, t!("Ouverture..."));
            } else {
                empty(ui, Icon::EditList, if self.connected { t!("Choisissez une playlist ou un modèle à gauche, ou créez-en un.") } else { t!("Connectez-vous à RT One pour voir ses playlists.") });
                ui.add_space(10.0);
                ui.vertical_centered(|ui| {
                    let kind = self.ple.new_kind();
                    let label = if kind == "Template" { t!("Nouveau modèle") } else { t!("Nouvelle playlist") };
                    if btn(ui, Look::Primary, &format!("{G_NEW}  {label}"), vec2(0.0, 34.0), self.connected && self.ple.perm.add).clicked() {
                        self.ask(Next::New(kind));
                    }
                });
            }
        });
        ui.painter().rect_filled(insp, 10.0, PANEL());
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("ple_insp").max_rect(insp.shrink(14.0)), |ui| {
            egui::ScrollArea::vertical().id_salt("ple_insp").auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(rw - 40.0);
                self.inspector(ui, rw - 44.0);
            });
        });
    }

    fn saved_lists(&mut self, ui: &mut Ui, w: f32) {
        segmented_icon(ui, &[(0usize, t!("onglet|Playlists")), (1, t!("onglet|Modèles")), (2, t!("Archives"))], (BIN, G_TRASH, t!("Corbeille : playlists dont la date est passée")), &mut self.ple.tab, w);
        ui.add_space(4.0);
        let has_q = !self.ple.list_search.trim().is_empty();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let fw = if has_q { w - 28.0 } else { w };
            field(ui, &mut self.ple.list_search, fw, t!("Rechercher..."), false);
            if has_q && btn(ui, Look::Ghost, G_X, vec2(24.0, 24.0), true).clicked() {
                self.ple.list_search.clear();
            }
        });
        ui.add_space(2.0);
        if self.ple.tab == 0 {
            // L'un remplace l'autre : ensemble, ils ne laisseraient souvent rien.
            if rt_bricks::airtime::day_filter(ui, w, &mut self.ple.list_days) {
                self.ple.list_today_only = false;
            }
            if check(ui, &mut self.ple.list_today_only, t!("Uniquement les playlists du jour")).clicked() {
                self.ple.list_days = [false; 7];
            }
            ui.add_space(2.0);
            if let Some(only) = &self.ple.only {
                note(ui, &tf!("Uniquement les {} playlist(s) qui viennent d'être élaborées.", only.len()));
                if btn(ui, Look::Primary, t!("Afficher toutes les playlists"), vec2(w, 28.0), true).clicked() {
                    (self.ple.only, self.ple.list_today_only, self.ple.list_days) = (None, false, [false; 7]);
                    self.ple.list_search.clear();
                }
                ui.add_space(4.0);
            }
        }
        if self.ple.tab == BIN {
            heading(ui, t!("Corbeille"));
            note(ui, t!("Clic droit sur une playlist pour la remettre en playlist, en modèle ou en archive."));
            ui.add_space(2.0);
            let ids: Vec<u64> = self.cat.playlists.iter().filter(|p| p.kind == "trashed" && self.ple.deletes(p.id)).map(|p| p.id).collect();
            if btn(ui, Look::Danger, &tf!("{G_TRASH}  Vider la corbeille"), vec2(w, 28.0), !ids.is_empty() && self.connected && self.ple.perm.delete).clicked() {
                self.confirm = Some(Confirm::EmptyBin(ids));
            }
            ui.add_space(4.0);
        }
        let today_only = self.ple.tab == 0 && self.ple.list_today_only;
        let days = Some(self.ple.list_days).filter(|d| self.ple.tab == 0 && d.contains(&true));
        let today = chrono::Local::now().date_naive();
        let query = self.ple.list_search.trim().to_lowercase();
        let tab = self.ple.tab;
        let cat = self.cat.clone();
        egui::ScrollArea::vertical().id_salt(("plelist", tab, today_only)).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let want = ["scheduled", "template", "archived", "trashed"][tab];
            let only = self.ple.only.clone().filter(|_| tab == 0);
            let shown: Vec<_> = cat
                .playlists
                .iter()
                .filter(|p| {
                    p.kind == want
                        && self.ple.reaches(p.id)
                        && (!today_only || crate::batch::airs_on(p, today))
                        && days.is_none_or(|l| (0..7).any(|d| l[d] && rt_bricks::airtime::on_weekday(&p.days, &p.start_date, &p.end_date, d)))
                        && (query.is_empty() || p.title.to_lowercase().contains(&query))
                        && only.as_ref().is_none_or(|o| o.contains(&p.id))
                })
                .collect();
            if shown.is_empty() {
                if !query.is_empty() {
                    note(ui, t!("Aucun résultat."));
                } else if only.is_some() && self.cat_busy {
                    note(ui, t!("Mise à jour de la liste..."));
                } else if days.is_some() {
                    note(ui, t!("Aucune playlist ces jours-là."));
                } else if today_only {
                    note(ui, t!("Aucune playlist programmée aujourd'hui."));
                } else if cat.playlists.iter().any(|p| p.kind == want && !self.ple.reaches(p.id)) {
                    note(ui, t!("Rien ici parmi les playlists et modèles de votre compte."));
                } else {
                    note(ui, [t!("Aucune playlist programmée."), t!("Aucun modèle d'émission."), t!("Aucune playlist archivée."), t!("La corbeille est vide.")][tab]);
                }
            }
            let order: Vec<u64> = shown.iter().map(|p| p.id).collect();
            let opened = self.ple.loading.or(self.ple.id());
            self.ple.marked.follow(opened, &order);
            // Ctrl+A, souris sur la liste et hors saisie de texte.
            if ui.ui_contains_pointer() && !ui.ctx().wants_keyboard_input() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::A)) {
                self.ple.marked.all(&order);
            }
            for p in shown {
                let days = if p.days.is_empty() { String::new() } else { format!("{}  ·  ", crate::batch::schedule_label(p)) };
                let sub = format!("{days}{}", tf!("{} objets", p.item_count));
                let hm = fmt_hms((p.start_minute * 60 + p.start_second) as i64);
                let open = self.ple.id() == Some(p.id);
                let mut tags: Vec<(egui::Color32, egui::Color32, String)> = Vec::new();
                if let Some(who) = &p.locked_by {
                    if *who != self.me.username {
                        tags.push((REC(), BAD(), tf!("Modifiée par {who}")));
                    }
                }
                if p.nonstop {
                    tags.push((ACCENT(), ACCENT_TEXT(), t!("Playlist en boucle").into()));
                }
                let tag_refs: Vec<(egui::Color32, egui::Color32, &str)> = tags.iter().map(|(d, fg, s)| (*d, *fg, s.as_str())).collect();
                let resp = list_row_tags(ui, ui.id().with(("pl", p.id)), self.ple.marked.has(p.id), None, ("", &p.title), &sub, &hm, &tag_refs);
                if resp.clicked() {
                    let (ctrl, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
                    // Changements à abandonner d'abord : la sélection ne bouge que si la playlist s'ouvre vraiment.
                    let waits = !ctrl && !shift && !open && self.ple.dirty();
                    if waits || (self.ple.marked.click(&order, p.id, ctrl, shift) && !open) {
                        self.ask(Next::Open(p.id));
                    }
                }
                resp.context_menu(|ui| {
                    let ids = self.ple.marked.targets(&order, p.id);
                    let many = ids.len() > 1;
                    let sfx = if many { format!(" ({})", ids.len()) } else { String::new() };
                    let unsaved = self.ple.dirty() && self.ple.id().is_some_and(|id| ids.contains(&id));
                    compact_menu(ui, if many { 220.0 } else { 190.0 });
                    for (k, label, ic) in [(0, t!("Déplacer vers Playlists"), Icon::EditList), (1, t!("Déplacer vers Modèles"), Icon::Copy), (2, t!("Déplacer vers Archives"), Icon::Save), (BIN, t!("Déplacer vers la corbeille"), Icon::Cross)] {
                        if k != tab && menu_row(ui, tinted(ic), &format!("{label}{sfx}"), self.connected && ids.iter().all(|id| self.ple.edits(*id))) {
                            if unsaved {
                                self.fail(if many { t!("Sauvez d'abord la playlist ouverte") } else { t!("Sauvez d'abord cette playlist") });
                            } else if many {
                                self.say(t!("Déplacement dans RT One..."));
                                self.ple.only.iter_mut().for_each(|o| o.extend(&ids));
                                self.api.many(ids.clone(), Some(KINDS[k]), self.ple.reserved());
                            } else {
                                let late = k == 0 && crate::batch::expired(p, chrono::Local::now().date_naive());
                                let hint = if late { t!(" dans Playlists. Sa date est passée : changez-la pour qu'elle repasse à l'antenne") } else { "" };
                                self.api.change_kind(p.id, KINDS[k], tf!("« {} » déplacée{hint}", p.title), self.ple.reserved());
                                self.ple.only.iter_mut().for_each(|o| _ = o.insert(p.id));
                            }
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if menu_row(ui, tinted(Icon::Cross), &format!("{}{sfx}", if tab == BIN { t!("Supprimer définitivement") } else { t!("Supprimer") }), self.connected && ids.iter().all(|id| self.ple.deletes(*id))) {
                        self.confirm = Some(if many { Confirm::DeleteMany(ids) } else { Confirm::Delete(p.id, p.title.clone()) });
                        ui.close_menu();
                    }
                });
            }
        });
    }

    fn center_column(&mut self, ui: &mut Ui, w: f32) {
        let cat = self.cat.clone();
        let edit = self.ple.can_edit();
        let known = self.ple.id();
        let read_only = match &self.ple.held {
            Some(h) if self.ple.dirty() => Some(tf!("{h}. Vos changements ne sont plus réservés : sauvez-les dans une copie.")),
            Some(h) => Some(tf!("{h} : lecture seule.")),
            None if self.ple.in_bin() => Some(t!("Dans la corbeille : lecture seule. Clic droit dans la liste pour la remettre en place.").into()),
            None if !edit => Some(t!("Votre compte ne permet pas de modifier cette playlist : lecture seule.").into()),
            None => None,
        };
        if let Some(why) = read_only {
            let hint = if self.ple.perm.add { t!(" « Doubler » pour travailler sur une copie.") } else { "" };
            egui::Frame::none().fill(INTRO().0).rounding(8.0).inner_margin(egui::Margin::symmetric(12.0, 7.0)).show(ui, |ui| {
                ui.set_width(w - 36.0);
                ui.label(RichText::new(format!("{G_WARNING}  {why}{hint}")).font(bold(12.0)).color(INTRO().1));
            });
        }
        ui.add_enabled_ui(edit, |ui| {
            ui.horizontal(|ui| {
                if let Some(e) = &mut self.ple.edit {
                    let (mut t, mut c) = (item::text(e, "title").to_string(), item::text(e, "comment").to_string());
                    if ui.add(egui::TextEdit::singleline(&mut t).desired_width(w * 0.55 - 24.0).font(bold(17.0)).text_color(TEXT()).margin(egui::Margin::symmetric(8.0, 4.0))).changed() {
                        e["title"] = json!(t);
                    }
                    if field(ui, &mut c, w * 0.45 - 8.0, t!("Commentaire"), false).changed() {
                        e["comment"] = json!(c);
                    }
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            let dirty = self.ple.dirty() || known.is_none() || self.ple.copies();
            if self.ple.held.is_some() && self.ple.dirty() {
                if action(ui, Look::Primary, G_SAVE, t!("Sauver une copie"), self.ple.perm.add && self.connected && !self.ple.busy) {
                    self.save_copy();
                }
            } else if action(ui, if dirty { Look::Primary } else { Look::Neutral }, G_SAVE, t!("Sauver"), self.ple.can_save() && self.connected && !self.ple.busy) {
                self.ple.as_copy = false;
                self.save_playlist();
            }
            let changed = self.ple.dirty();
            if btn(ui, if changed { Look::Neutral } else { Look::Ghost }, &tf!("{G_X}  Annuler les changements"), vec2(0.0, 34.0), changed && !self.ple.busy)
                .on_hover_text(t!("Abandonne tout ce qui n'est pas sauvé et revient à la dernière version enregistrée"))
                .clicked()
                && self.ple.revert()
            {
                self.say(t!("Changements annulés (Ctrl+Z pour les retrouver)"));
            }
            let unsent = self.unsent();
            let sending_files = self.sending_count();
            if unsent.is_empty() && sending_files > 0 {
                let lbl = tf!("Envoi en cours ({}/{})", self.br.upload_done, self.br.upload_total.max(sending_files));
                btn(ui, Look::Neutral, &lbl, vec2(0.0, 30.0), false);
            } else if !unsent.is_empty() {
                let lbl = tf!("{G_UPLOAD}  Envoyer les nouveaux fichiers ({})", unsent.len());
                if btn(ui, Look::Primary, &lbl, vec2(0.0, 30.0), self.connected)
                    .on_hover_ui(|ui| {
                        let mo = |p: &String| std::fs::metadata(p).map_or(0.0, |m| m.len() as f64 / 1e6);
                        ui.label(tf!("{:.1} Mo à envoyer à RT One. Rien ne part avant ce clic.", unsent.iter().map(mo).sum::<f64>()));
                        for p in unsent.iter().take(12) {
                            ui.label(tf!("• {} ({:.1} Mo)", crate::bridge::file_name(p), mo(p)));
                        }
                    })
                    .clicked()
                {
                    self.start_upload_batch();
                }
            }
            if action(ui, Look::Ghost, G_NEW, t!("Nouvelle"), self.ple.perm.add && self.connected) {
                self.ask(Next::New(self.ple.new_kind()));
            }
            if action(ui, Look::Ghost, G_COPY, t!("Doubler"), self.ple.perm.add) {
                self.ask(Next::Duplicate);
            }
            if action(ui, Look::Ghost, G_TRASH, t!("Supprimer"), known.is_some_and(|id| self.ple.deletes(id)) && self.ple.held.is_none() && self.connected) {
                if let (Some(id), Some(e)) = (known, &self.ple.edit) {
                    self.confirm = Some(Confirm::Delete(id, item::text(e, "title").into()));
                }
            }
        });
        let total = self.ple.total(&cat);
        let mut scroll_to = None;
        ui.horizontal_wrapped(|ui| {
            small_label(ui, t!("Durée"));
            ui.label(RichText::new(format!("{}h:{:02}m:{:02}s", (total / 3600.0) as u32, (total / 60.0) as u32 % 60, total as u32 % 60)).font(mono(13.0)).color(ACCENT_TEXT()));
            // Ce qui est déjà élaboré ne bouge plus : il faut d'abord « Rétablir modèle ».
            let rules = self.ple.items().iter().any(|i| !i["rule"].is_null() && i["song_id"].is_null() && item::text(i, "path").is_empty());
            if btn(ui, Look::Ghost, &tf!("{G_WAND}  Élaborer"), vec2(0.0, 30.0), rules && edit && self.connected && !self.ple.busy)
                .on_hover_text(t!("RT One remplace les créneaux aléatoires par de vrais titres et jingles, avec ses règles de rotation"))
                .clicked()
            {
                if let Some(e) = self.ple.edit.clone() {
                    self.ple.busy = true;
                    self.say(t!("Élaboration dans RT One..."));
                    self.api.generate(e);
                }
            }
            let drawn = self.ple.items().iter().filter(|i| item::drawn_song(i)).count();
            if btn(ui, Look::Ghost, &tf!("{G_DICE}  Désélaborer"), vec2(0.0, 30.0), drawn > 0 && edit && !self.ple.busy)
                .on_hover_text(t!("Remet en aléatoire les chansons tirées au sort, avec leurs critères. Tout le reste de la liste ne bouge pas."))
                .clicked()
            {
                self.ple.items_mut().into_iter().flatten().for_each(item::undraw);
                self.say(tf!("{drawn} chanson(s) remise(s) en aléatoire"));
            }
            let origin = self.ple.edit.as_ref().is_some_and(|e| e["template_items"].as_array().is_some_and(|t| !t.is_empty()));
            if btn(ui, Look::Ghost, t!("Rétablir modèle"), vec2(0.0, 30.0), origin && edit).on_hover_text(t!("Annule l'élaboration et remet les créneaux aléatoires d'origine")).clicked() {
                if let Some(e) = &mut self.ple.edit {
                    e["items"] = e["template_items"].take();
                    e["template_items"] = json!([]);
                }
                self.ple.select(0..0);
                self.say(t!("Modèle d'origine rétabli"));
            }
            self.ple.sync_history();
            let wants_kb = ui.ctx().wants_keyboard_input();
            // Une réponse de RT One est attendue sur cette liste : elle ne doit pas changer.
            let edit = edit && !self.ple.busy;
            let keys = edit && !wants_kb && !self.under_window(ui.ctx());
            let k_undo = keys && ui.input(|i| i.modifiers.command && !i.modifiers.shift && i.key_pressed(egui::Key::Z));
            let k_redo = keys && ui.input(|i| i.modifiers.command && (i.key_pressed(egui::Key::Y) || (i.modifiers.shift && i.key_pressed(egui::Key::Z))));
            let can_undo = edit && !self.ple.undo_stack.is_empty();
            let can_redo = edit && !self.ple.redo_stack.is_empty();
            if (btn(ui, Look::Ghost, &tf!("{G_LEFT}  Annuler"), vec2(0.0, 30.0), can_undo)
                .on_hover_text(t!("Annuler la dernière modification (Ctrl+Z)"))
                .clicked()
                || k_undo)
                && self.ple.undo()
            {
                self.say(t!("Modification annulée"));
            }
            if (btn(ui, Look::Ghost, &tf!("{G_RIGHT}  Rétablir"), vec2(0.0, 30.0), can_redo)
                .on_hover_text(t!("Rétablir la modification annulée (Ctrl+Y)"))
                .clicked()
                || k_redo)
                && self.ple.redo()
            {
                self.say(t!("Modification rétablie"));
            }
            let r = field(ui, &mut self.ple.find, 190.0, t!("Recherche"), false);
            let q = self.ple.find.trim().to_lowercase();
            let hits: Vec<usize> = if q.is_empty() { vec![] } else { self.ple.items().iter().enumerate().filter(|(_, i)| item::text(i, "title").to_lowercase().contains(&q)).map(|(i, _)| i).collect() };
            if r.changed() {
                self.ple.find_at = 0;
                scroll_to = hits.first().copied();
            } else if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !hits.is_empty() {
                // Entrée passe au résultat suivant.
                self.ple.find_at = (self.ple.find_at + 1) % hits.len();
                scroll_to = Some(hits[self.ple.find_at]);
                r.request_focus();
            }
            if !q.is_empty() {
                small_label(ui, &tf!("{} trouvé(s)", hits.len()));
            }
        });
        self.shortcuts(ui, edit);
        self.grid(ui, w - 14.0, &cat, scroll_to);
    }

    /// Une fenêtre ou un menu est par-dessus la page : les raccourcis de celle-ci ne répondent pas.
    pub fn under_window(&self, ctx: &egui::Context) -> bool {
        let p = &self.ple;
        self.confirm.is_some() || p.win.is_some() || p.insert_at.is_some() || p.overlay_at.is_some() || p.bed_at.is_some() || self.br.one.is_open() || crate::kit::covered(ctx) || ctx.memory(|m| m.any_popup_open())
    }

    /// Suppr, Ctrl+C, Ctrl+X, Ctrl+V et Ctrl+S, hors saisie de texte et sans fenêtre par-dessus. Sur la file à l'antenne,
    /// Ctrl+Z remet les lignes éliminées, et il n'y a rien à sauver.
    pub fn shortcuts(&mut self, ui: &mut Ui, edit: bool) {
        use egui::{Event, Key, Modifiers};
        if self.under_window(ui.ctx()) {
            return;
        }
        if !self.in_air && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S)) {
            // Comme le bouton : la playlist prise par quelqu'un d'autre part dans une copie.
            if !self.connected || self.ple.busy {
            } else if self.ple.held.is_some() && self.ple.dirty() && self.ple.perm.add {
                self.save_copy();
            } else if self.ple.can_save() {
                self.ple.as_copy = false;
                self.save_playlist();
            }
            return;
        }
        if ui.ctx().wants_keyboard_input() {
            return;
        }
        let edit = edit && !self.ple.busy;
        let (mut copy, mut cut, mut paste, mut del) = (false, false, false, false);
        ui.input(|i| {
            for e in &i.events {
                match e {
                    Event::Copy => copy = true,
                    Event::Cut => cut = true,
                    Event::Paste(_) => paste = true,
                    // Une touche restée enfoncée ne vide pas la liste.
                    Event::Key { key: Key::Delete, pressed: true, repeat: false, .. } => del = true,
                    _ => {}
                }
            }
        });
        let some = !self.ple.set.is_empty();
        let first = self.ple.set.first().copied().unwrap_or(0);
        if (copy || (cut && edit)) && some {
            self.line_action(first, Act::Copy);
        }
        if self.in_air && edit && !self.ple.removed.is_empty() && ui.input(|i| i.modifiers.command && !i.modifiers.shift && i.key_pressed(Key::Z)) {
            self.line_action(first, Act::Restore);
        }
        if (del || cut) && edit && some {
            self.line_action(first, Act::Remove);
        }
        if paste && edit && !self.ple.clipboard.is_empty() {
            // À la suite de la sélection, sinon à la fin.
            let at = self.ple.set.last().map_or(self.ple.items().len(), |l| l + 1);
            self.line_action(at, Act::Paste);
        }
    }

    pub fn grid(&mut self, ui: &mut Ui, gw: f32, cat: &RemoteCatalog, scroll_to: Option<usize>) {
        // À l'antenne, la colonne Refrain n'est là que si une chanson de la file en a un.
        let refrains = self.in_air && self.ple.items().iter().any(|i| item::refrain_len(i) > 0.0);
        let mut spec = vec![34.0, 74.0, 38.0, -0.62, 56.0, 56.0, 64.0, 34.0, -0.38];
        let mut heads = vec!["", t!("Horaire"), "^#", t!("playlist|Objet"), t!("^Intro"), t!("^Outro"), t!("^Durée"), "", t!("Propriétés")];
        if refrains {
            spec.insert(6, 60.0);
            heads.insert(6, t!("^Refrain"));
        }
        let widths = col_widths(&spec, gw);
        let cross_col = widths.len() - 2;
        header_row(ui, &heads, &widths, None);
        let edit = self.ple.can_edit();
        let q = self.ple.find.trim().to_lowercase();
        let mut t = self.ple.edit.as_ref().map_or(0.0, |e| e["start_minute"].as_f64().unwrap_or(0.0) * 60.0 + e["start_second"].as_f64().unwrap_or(0.0));
        if self.in_air {
            t = self.air_start();
        }
        let released = ui.input(|i| i.pointer.any_released());
        let mut act: Option<(usize, Act)> = None;
        let mut drop_to = None;
        egui::ScrollArea::vertical().id_salt(("plegrid", self.ple.serial)).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let n = self.ple.items().len();
            let links = item::bed_links(self.ple.items(), self.in_air && self.air.bed.is_some());
            // À l'antenne, RT One les retire lui-même.
            let twice = if cat.mix.no_double_jingles && !self.in_air { item::double_jingles(self.ple.items()) } else { vec![] };
            let ad_links = if self.in_air {
                widgets::group_links(n, |i| self.ple.items()[i]["sequence_id"].as_u64())
            } else {
                vec![None; n]
            };
            let tpl_links = if self.in_air {
                widgets::group_links(n, |i| self.ple.items()[i]["from_template"].as_u64())
            } else {
                vec![None; n]
            };
            if n == 0 {
                ui.add_space(12.0);
                note(ui, if self.in_air { t!("Rien à suivre : double-cliquez pour insérer un objet.") } else { t!("Playlist vide : double-cliquez pour insérer un objet.") });
            }
            // Une ligne glissée près d'un bord fait défiler la liste.
            if let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|_| self.ple.drag.is_some()) {
                let seen = ui.clip_rect();
                let by = (seen.top() + 36.0 - p.y).max(0.0) - (p.y - seen.bottom() + 36.0).max(0.0);
                if by != 0.0 {
                    let dt = ui.input(|i| i.stable_dt).min(0.1);
                    ui.scroll_with_delta(vec2(0.0, by.clamp(-60.0, 60.0) * 14.0 * dt));
                    ui.ctx().request_repaint();
                }
            }
            let menu = ui.ctx().memory(|m| m.any_popup_open());
            for i in 0..n {
                let items = self.ple.items();
                let it = &items[i];
                // Hors de l'écran : la place et l'heure sont comptées, rien n'est dessiné.
                let place = Rect::from_min_size(ui.cursor().min, vec2(gw, ROW_H));
                if scroll_to != Some(i) && !menu && !ui.is_rect_visible(place) {
                    ui.allocate_exact_size(place.size(), Sense::hover());
                    t += step(items, i, cat);
                    t += item::waits(it, t);
                    continue;
                }
                let kind = item::kind(it).to_string();
                let title = item::text(it, "title").to_string();
                let voice = item::is_voice(it) || kind == "Bed";
                let sel = self.ple.set.contains(&i);
                // À l'antenne la ligne garde son menu quand la file avance.
                let key = it["uid"].as_u64().filter(|u| self.in_air && *u != 0).unwrap_or(i as u64);
                let id = ui.id().with(("ple", self.ple.serial, key));
                let song_id = it["song_id"].as_u64();
                let has_rule = !it["rule"].is_null();
                let resp = if kind == "Comment" {
                    widgets::comment_row(ui, &fmt_hms(t as i64), &(i + 1).to_string(), &title, &widths, sel, id)
                } else {
                    let seq = seq_len(items, i, cat);
                    let lost = kind == "Template" && !cat.playlists.is_empty() && !cat.playlists.iter().any(|p| Some(p.id) == it["template_id"].as_u64());
                    let len = match seq {
                        Some(d) => dur(d),
                        None if item::open_ended(it) => if kind == "Delay" { t!("Sans fin").into() } else { t!("LIVE").into() },
                        None if voice => format!("({})", dur(item::length(it))),
                        None => dur(item::length(it)),
                    };
                    let is_ad = self.in_air && (matches!(kind.as_str(), "Spot" | "SequenceMarker") || !it["sequence_id"].is_null());
                    let state = ["path", "carpet"].iter().find_map(|k| self.sound_state(item::text(it, k)));
                    let (props, pc) = if let Some(st) = &state {
                        let (label, col) = st.label();
                        ([label, item::properties(it)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · "), col)
                    } else if lost {
                        (t!("Modèle supprimé : la ligne sera ignorée").to_string(), BAD())
                    } else if twice.contains(&i) {
                        (t!("Jingle de suite : supprimé à l'antenne (option activée dans RT One)").to_string(), BAD())
                    } else if seq.is_some() {
                        (t!("Séquence horaire · durée d'aujourd'hui").into(), WARN())
                    } else {
                        (item::properties(it), MUTED())
                    };
                    let (artist, name) = if kind == "Template" { (String::new(), title.clone()) } else { names(&title) };
                    let mut cells = vec![
                        Cell::icon(kind_icon(&kind)),
                        Cell::num(fmt_hms(t as i64)),
                        Cell::num((i + 1).to_string()).fg(if voice { K_VOICE() } else { MUTED() }).center(),
                        Cell::song(artist, name).fg(if matches!(kind.as_str(), "Delay" | "Command") { MUTED() } else { SOFT() }),
                        Cell::voice(item::voice_shown(it).0.filter(|_| !twice.contains(&i)), INTRO()),
                        Cell::voice(item::voice_shown(it).1.filter(|_| !twice.contains(&i)), OUTRO()),
                        Cell::num(len).fg(if seq.is_some() { WARN() } else { TEXT() }).center(),
                        Cell::new(if edit { G_X } else { "" }).fg(FAINT()).center(),
                        Cell::new(props.clone()).fg(pc),
                    ];
                    if refrains {
                        cells.insert(6, Cell::num(dur(item::refrain_len(it))).fg(MUTED()).center());
                    }
                    let r = widgets::grid_row(ui, &cells, &widths, sel, id);
                    if twice.contains(&i) {
                        widgets::row_alert(ui.painter(), r.rect, &widths, t!("Jingle de suite : supprimé à l'antenne"));
                    }
                    if is_ad {
                        let orange = |a| FADE().gamma_multiply(a as f32 / 255.0);
                        ui.painter().rect_filled(r.rect.shrink2(vec2(0.0, 1.0)), 4.0, orange(if sel { 56 } else { 32 }));
                        ui.painter().rect_filled(Rect::from_min_size(r.rect.left_top() + vec2(0.0, 2.0), vec2(3.5, ROW_H - 4.0)), 1.5, orange(255));
                    }
                    let px: f32 = widths[..=cross_col].iter().sum();
                    if let Some(part) = state.as_ref().and_then(|s| s.bar()) {
                        let bar = Rect::from_min_size(r.rect.left_bottom() + vec2(px + 8.0, -6.0), vec2(widths[cross_col + 1] - 16.0, 3.0));
                        ui.painter().rect_filled(bar, 1.5, FIELD());
                        ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * part), 1.5, pc);
                    }
                    if !props.is_empty() && r.hovered() && ui.input(|inp| inp.pointer.hover_pos()).is_some_and(|p| p.x > r.rect.left() + px) {
                        egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), id.with("tip"), |ui| {
                            ui.set_max_width(420.0);
                            ui.label(&props);
                            if self.in_air && state.as_ref().is_some_and(|s| s.missing()) {
                                ui.label(t!("Si son tour vient avant la fin de l'envoi, RT One passe à la suite sans l'attendre."));
                            }
                        });
                    }
                    r
                };
                widgets::paint_group_link(ui.painter(), resp.rect, tpl_links[i], 26.0, ACCENT_TEXT());
                widgets::paint_group_link(ui.painter(), resp.rect, ad_links[i], 29.0, FADE());
                widgets::paint_bed_link(ui.painter(), resp.rect, links[i]);
                t += step(self.ple.items(), i, cat);
                t += item::waits(&self.ple.items()[i], t);
                if !q.is_empty() && title.to_lowercase().contains(&q) {
                    ui.painter().rect_filled(resp.rect, 0.0, ACCENT_TEXT().gamma_multiply(0.14));
                }
                if scroll_to == Some(i) {
                    ui.scroll_to_rect(resp.rect, Some(egui::Align::Center));
                }
                let x0: f32 = widths[..cross_col].iter().sum();
                let cross = Rect::from_min_size(resp.rect.min + vec2(x0, 0.0), vec2(widths[cross_col], ROW_H));
                let on_cross = edit && ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| cross.contains(p));
                if on_cross && resp.hovered() {
                    ui.painter().rect_filled(cross.shrink(4.0), 5.0, INTRO().0);
                    center(ui.painter(), cross, G_X, reg(12.5), BAD());
                }
                if resp.clicked() {
                    if on_cross {
                        self.ple.select(i..i + 1);
                        act = Some((i, Act::Remove));
                    } else {
                        let (ctrl, shift) = ui.input(|k| (k.modifiers.command, k.modifiers.shift));
                        self.ple.click(i, ctrl, shift);
                    }
                }
                if !on_cross && edit && double_click(ui, &resp) {
                    act = Some((i, if kind == "Comment" { Act::Comment } else { Act::Insert }));
                }
                if edit && !on_cross && resp.drag_started_by(egui::PointerButton::Primary) {
                    if !self.ple.set.contains(&i) {
                        self.ple.select(i..i + 1);
                    }
                    self.ple.drag = Some(i);
                }
                if self.ple.drag.is_some_and(|d| d != i) && resp.contains_pointer() {
                    ui.painter().line_segment([resp.rect.left_top(), resp.rect.right_top()], Stroke::new(2.5_f32, ACCENT_TEXT()));
                    ui.painter().circle_filled(resp.rect.left_top(), 3.5, ACCENT_TEXT());
                    if released {
                        drop_to = Some(i);
                    }
                }
                resp.context_menu(|ui| {
                    compact_menu(ui, 190.0);
                    if !self.ple.set.contains(&i) {
                        self.ple.select(i..i + 1);
                    }
                    let count = self.ple.set.len();
                    let sfx = if count > 1 { format!(" ({count})") } else { String::new() };
                    // Mêmes règles que dans RT One.
                    let it = &self.ple.items()[i];
                    let sounds = song_id.is_some() || (kind != "Stream" && !item::text(it, "path").is_empty());
                    let undecided = !it["rule"].is_null() && !sounds;
                    let props = (sounds || edit) && !undecided && !matches!(kind.as_str(), "SequenceMarker" | "Stream" | "Template" | "Comment" | "Command");
                    let mixes = !matches!(kind.as_str(), "SequenceMarker" | "Command" | "Bed" | "Stream" | "Template" | "Comment");
                    let voice = item::is_voice(it);
                    if menu_row(ui, tinted(Icon::Headphones), t!("Pré-écoute"), sounds && self.connected) {
                        self.open_line(i, true);
                        ui.close_menu();
                    }
                    if menu_row(ui, tinted(Icon::Props), t!("Propriétés"), props && self.connected) {
                        self.open_line(i, false);
                        ui.close_menu();
                    }
                    let title = item::text(&self.ple.items()[i], "title").trim().to_string();
                    if matches!(kind.as_str(), "Song" | "File") && !title.is_empty() && menu_row(ui, (G_AI, ACCENT_TEXT()), t!("Recherche IA"), self.ai_ready()) {
                        self.ask_ai(Wish::Song { id: song_id, title });
                        ui.close_menu();
                    }
                    if menu_row(ui, tinted(Icon::Bed), t!("Mix"), mixes && self.connected) {
                        self.open_mix(i);
                        ui.close_menu();
                    }
                    if voice && menu_row(ui, tinted(Icon::Mic), t!("Régler le voice track…"), edit) {
                        self.open_voice(i, true);
                        ui.close_menu();
                    }
                    let mut row = |ui: &mut Ui, ic, label: &str, on: bool, a: Act| {
                        if menu_row(ui, ic, label, on) {
                            act = Some((i, a));
                            ui.close_menu();
                        }
                    };
                    if kind == "Comment" {
                        row(ui, tinted(Icon::EditList), t!("Modifier le commentaire…"), edit, Act::Comment);
                    }
                    ui.separator();
                    if !matches!(kind.as_str(), "SequenceMarker" | "Template" | "Comment") {
                        row(ui, tinted(Icon::Command), t!("Action…"), edit && self.connected, Act::Action);
                    }
                    row(ui, tinted(Icon::Insert), t!("Insérer ici"), edit, Act::Insert);
                    if let Some(all) = random_rows(self.ple.items(), &self.ple.set, i) {
                        let label = if has_rule { t!("Modifier les paramètres...") } else { t!("Remplacer par un jingle aléatoire...") };
                        let sfx = if all.len() > 1 { format!(" ({})", all.len()) } else { String::new() };
                        row(ui, tinted(Icon::Props), &format!("{label}{sfx}"), edit, Act::Rule);
                    }
                    // Un son de ce PC, une voix ou une action demandent la liaison.
                    let needs = matches!(kind.as_str(), "File" | "TimeAnnounce" | "Command") || voice;
                    row(ui, tinted(Icon::Repeat), t!("Remplacer"), edit && (self.connected || !needs), Act::Replace);
                    if kind == "Song" && (song_id.is_some() || has_rule) {
                        row(ui, tinted(Icon::Shuffle), t!("Remplacer aléatoire"), edit && self.connected && !self.ple.busy, Act::Redraw);
                    }
                    let (first, last) = (self.ple.set.first().copied().unwrap_or(i), self.ple.set.last().copied().unwrap_or(i));
                    row(ui, tinted(Icon::SendTop), &format!("{}{sfx}", t!("Envoi vers n. 1")), edit && last >= count, Act::Top);
                    ui.separator();
                    row(ui, tinted(Icon::Copy), &tf!("Copier{sfx}"), true, Act::Copy);
                    row(ui, tinted(Icon::Paste), t!("Coller ici"), edit && !self.ple.clipboard.is_empty(), Act::Paste);
                    row(ui, tinted(Icon::Insert), &tf!("Dupliquer{sfx}"), edit, Act::Duplicate);
                    ui.separator();
                    row(ui, (G_UP, SOFT()), &format!("{}{sfx}", t!("Monter")), edit && first > 0, Act::Up);
                    row(ui, (G_DOWN, SOFT()), &format!("{}{sfx}", t!("Descendre")), edit && last + 1 < n, Act::Down);
                    ui.separator();
                    row(ui, tinted(Icon::Cross), &tf!("Éliminer{sfx}"), edit, Act::Remove);
                    if self.in_air && !self.ple.items()[i]["sequence_id"].is_null() {
                        row(ui, tinted(Icon::Cross), t!("Supprimer la séquence"), edit, Act::RemoveSequence);
                    }
                    if !self.ple.removed.is_empty() {
                        row(ui, tinted(Icon::Insert), &tf!("Rétablir ({} éliminé(s))", self.ple.removed.len()), edit, Act::Restore);
                    }
                });
            }
            if !edit {
                return;
            }
            let (r, resp) = ui.allocate_exact_size(vec2(gw, ROW_H + 2.0), Sense::click());
            let r = r.shrink2(vec2(0.0, 2.0));
            let hov = resp.contains_pointer();
            ui.painter().rect_filled(r, 6.0, if hov { CARD() } else { PANEL() });
            left(ui.painter(), r.with_min_x(r.left() + widths[0]), &fmt_hms(t as i64), mono(12.0), MUTED());
            let tr = r.with_min_x(r.left() + widths[..3].iter().sum::<f32>());
            let more = if self.in_air { self.air.total.saturating_sub(n) } else { 0 };
            let hint = if more > 0 { tf!("{G_PLUS}  Double-clic gauche pour insérer ici  ·  encore {more} objet(s) ensuite") } else { tf!("{G_PLUS}  Double-clic gauche pour insérer  ·  Ctrl/Maj+clic : sélection multiple") };
            left(ui.painter(), tr, &hint, reg(12.0), if hov { TEXT() } else { MUTED() });
            if double_click(ui, &resp) {
                act = Some((n, Act::Insert));
            }
            if hov && self.ple.drag.is_some() {
                ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(2.5_f32, ACCENT_TEXT()));
                if released {
                    drop_to = Some(n);
                }
            }
            resp.context_menu(|ui| {
                compact_menu(ui, 210.0);
                for (label, a, on) in [(t!("Insérer"), Act::Insert, true), (t!("Coller à la fin"), Act::Paste, !self.ple.clipboard.is_empty()), (t!("Rétablir les éliminés"), Act::Restore, !self.ple.removed.is_empty())] {
                    if menu_row(ui, tinted(Icon::Insert), label, on) {
                        act = Some((n, a));
                        ui.close_menu();
                    }
                }
            });
        });
        if self.ple.drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if released {
                self.ple.drag = None;
                if let Some(to) = drop_to {
                    self.ple.move_to(to);
                }
            }
        }
        if let Some((i, a)) = act {
            self.line_action(i, a);
        }
    }

    fn line_action(&mut self, i: usize, a: Act) {
        let p = &mut self.ple;
        match a {
            Act::Insert => (p.insert_at, p.swap) = (Some(i), None),
            Act::Copy => {
                p.clipboard = p.set.iter().filter_map(|k| p.items().get(*k).cloned()).collect();
                let n = p.clipboard.len();
                // Les titres vont aussi dans le presse-papiers du système : Ctrl+V n'arrive ici que s'il n'est pas vide.
                let titles: Vec<&str> = p.clipboard.iter().map(|i| item::text(i, "title")).map(|t| if t.is_empty() { "-" } else { t }).collect();
                self.api.ctx().copy_text(titles.join("\n"));
                self.say(tf!("{n} élément(s) copié(s)"));
            }
            Act::Paste => {
                let new = p.clipboard.clone();
                p.insert(i, new);
            }
            Act::Duplicate => {
                let new: Vec<Value> = p.set.iter().filter_map(|k| p.items().get(*k).cloned()).collect();
                let at = p.set.last().map_or(i, |l| l + 1);
                p.insert(at, new);
            }
            Act::Comment => p.win = p.items().get(i).map(|it| Win::Comment(i, true, item::text(it, "title").into())),
            Act::Rule => {
                let Some(all) = random_rows(p.items(), &p.set, i) else { return };
                let it = &p.items()[i];
                p.win = Some(if item::kind(it) == "Song" {
                    Win::RandomSong(i, all, item::rule(it).unwrap_or_default())
                } else {
                    // Un jingle déjà choisi : sa famille et son groupe sont proposés.
                    let own = || {
                        let j = self.cat.jingles.iter().find(|j| !j.path.is_empty() && j.path.eq_ignore_ascii_case(item::text(it, "path")))?;
                        let one = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty()).into_iter().collect();
                        Some(Rule::jingles(one(&j.family), one(&j.group)))
                    };
                    Win::Jingle(i, all, item::rule(it).or_else(own).unwrap_or_default())
                });
            }
            Act::Replace => self.replace_line(i),
            Act::Redraw if self.in_air => {
                let uid = self.ple.items().get(i).and_then(|v| v["uid"].as_u64()).unwrap_or(0);
                self.live.control(&json!({ "what": "redraw", "id": uid }));
            }
            Act::Redraw => self.redraw(i),
            Act::Action => self.open_action(i, false),
            Act::RemoveSequence => {
                if i >= p.items().len() {
                    return;
                }
                let (from, to) = block(p.items(), i);
                if to == p.items().len() && self.air.total > to {
                    return self.fail(t!("Ce bloc continue sous les lignes affichées : réessayez quand il sera plus haut dans la file"));
                }
                p.select(from..to);
                p.drop_selected();
            }
            Act::Up | Act::Down | Act::Top => p.shift(a),
            Act::Remove => p.drop_selected(),
            Act::Restore => p.put_back(),
        }
    }

    /// Ouvre de quoi remplacer la ligne `i` par un objet du même genre.
    fn replace_line(&mut self, i: usize) {
        let Some(it) = self.ple.items().get(i).cloned() else { return };
        self.ple.close_insert();
        let kind = item::kind(&it).to_string();
        let seq = !it["sequence_id"].is_null() || kind == "SequenceMarker" || kind == "Spot";
        let news = !it["news"].is_null() || !it["command"]["News"].is_null();
        if (seq || news) && self.in_air && block(self.ple.items(), i).1 == self.ple.items().len() && self.air.total > self.ple.items().len() {
            return self.fail(t!("Ce bloc continue sous les lignes affichées : réessayez quand il sera plus haut dans la file"));
        }
        let view = match kind.as_str() {
            _ if seq || news => None,
            "Song" => Some(View::Songs),
            "Jingle" => Some(View::Jingles),
            "Stream" => Some(View::Streams),
            _ => None,
        };
        if let Some(v) = view {
            self.go(v);
            self.lib.target = Some((i, true));
            return;
        }
        if !seq && !news {
            // Ces deux fenêtres savent déjà enregistrer sur la ligne d'où elles viennent.
            if item::is_voice(&it) {
                self.open_voice(i, true);
                return self.br.one.voice_anew();
            }
            if kind == "Command" {
                self.open_action(i, false);
                return self.br.one.actions_anew();
            }
        }
        self.ple.swap = Some((i, it.clone()));
        match kind.as_str() {
            _ if news => self.ple.win = Some(Win::News(i)),
            _ if seq => self.ple.win = Some(Win::Sequence(i, it["sequence_id"].as_u64())),
            "Overlay" => self.ple.overlay_at = Some(i),
            "Bed" => self.ple.bed_at = Some(i),
            "Delay" => self.ple.win = Some(Win::Delay(i, if it["command"].is_null() { it["marks"]["end"].as_f64().unwrap_or(0.0) } else { 0.0 })),
            "Template" => self.ple.win = Some(Win::Template(i)),
            "Comment" => self.ple.win = Some(Win::Comment(i, false, String::new())),
            _ => self.pick_sounds("File", i),
        }
    }

    /// Choisit des fichiers de ce PC pour la place `at`, ou un seul pour la ligne que « Remplacer » vise. Le reste
    /// du programme continue pendant ce temps : la liste a pu bouger quand la réponse arrive.
    fn pick_sounds(&mut self, kind: &'static str, at: usize) {
        let (air, serial, swap) = (self.in_air, self.ple.serial, self.ple.swap.take());
        let before = at.checked_sub(1).and_then(|i| self.ple.items().get(i).cloned());
        self.ple.pick_at = Some(at);
        let how = if swap.is_some() { rt_bricks::pick::Kind::File } else { rt_bricks::pick::Kind::Files };
        self.pick(rt_bricks::pick::audio(crate::app::PICK), how, move |app, files| {
            let put = move |app: &mut App| {
                let at = app.ple.pick_at.take().unwrap_or(at);
                if files.is_empty() {
                    return;
                }
                if app.ple.serial != serial || !app.ple.can_edit() {
                    return app.fail(t!("La playlist a changé pendant le choix du fichier : recommencez"));
                }
                let l = app.ple.items();
                let moved = before.filter(|b| !air && l.get(at.wrapping_sub(1)) != Some(b)).and_then(|b| l.iter().position(|x| *x == b));
                app.ple.swap = swap;
                app.send_files(&files, kind, moved.map_or(at, |i| i + 1));
                app.ple.swap = None;
            };
            if air {
                app.on_air(put)
            } else {
                put(app)
            }
        });
    }

    /// L'objet choisi dans une fenêtre : à la place de la ligne visée par « Remplacer », sinon inséré.
    fn put(&mut self, at: usize, new: Value) -> bool {
        let title = item::text(&new, "title").to_string();
        let swaps = self.ple.swap.is_some();
        let done = self.ple.put(at, new, self.in_air);
        if swaps && done {
            self.say(tf!("Remplacé par : {title}"));
        } else if swaps {
            self.fail(t!("La ligne à remplacer n'existe plus"));
        }
        done
    }

    /// Titre et bouton d'une fenêtre d'insertion, qui sert aussi à remplacer.
    fn put_title(&self, insert: &'static str) -> &'static str {
        if self.ple.swap.is_some() { t!("Remplacer") } else { insert }
    }

    fn inspector(&mut self, ui: &mut Ui, w: f32) {
        let edit = self.ple.can_edit();
        // Dans l'onglet Playlists, « Sauver » en fait une playlist : son horaire se règle avant.
        let becomes = self.ple.tab == 0 && self.ple.perm.add;
        let Some(e) = &mut self.ple.edit else {
            heading(ui, t!("Programmation"));
            note(ui, t!("Ouvrez une playlist pour régler son horaire et ses options."));
            return;
        };
        if e["kind"] == "Template" && becomes {
            note(ui, t!("« Sauver » fera une playlist à partir de ce modèle, avec cet horaire. Le modèle, lui, reste tel quel."));
            ui.add_space(6.0);
        } else if e["kind"] == "Template" {
            heading(ui, t!("Modèle d'émission"));
            note(ui, t!("Un modèle sert uniquement de squelette (créneaux de chansons aléatoires, jingles, etc.). Il ne possède pas d'horaire de diffusion."));
            self.batch_panel(ui, w);
            ui.add_space(14.0);
            heading(ui, t!("Autres façons de l'utiliser"));
            note(ui, t!("Pour en faire une vraie playlist : « Élaborer », puis passez sur l'onglet Playlists et « Sauver ». Le modèle, lui, reste tel quel."));
            ui.add_space(6.0);
            note(ui, t!("Vous pouvez aussi insérer un modèle dans un autre modèle ou dans une playlist (double-clic, puis Modèle) : son contenu est généré au passage à l'antenne."));
            return;
        }
        if e["kind"] == "Archived" {
            note(ui, t!("Archive : cette playlist est conservée en sauvegarde et ne passera jamais à l'antenne."));
            ui.add_space(6.0);
        }
        if e["kind"] == "Trashed" {
            note(ui, t!("Dans la corbeille : cette playlist ne passera plus à l'antenne. Clic droit dans la liste pour la remettre en place."));
            ui.add_space(6.0);
        }
        ui.add_enabled_ui(edit, |ui| {
            heading(ui, t!("Programmation"));
            form(ui, t!("Horaire de début (HH:MM:SS)"), |ui| {
                let mut secs = (e["start_minute"].as_u64().unwrap_or(0) * 60 + e["start_second"].as_u64().unwrap_or(0)) as u32;
                if time_edit(ui, &mut secs, true) {
                    e["start_minute"] = json!(secs / 60);
                    e["start_second"] = json!(secs % 60);
                }
            });
            small_label(ui, t!("La playlist est lancée à son horaire et remplace directement celle en cours (elle n'est pas ajoutée à la suite)."));
            ui.add_space(4.0);
            let (mut from, mut to) = (item::text(e, "start_date").to_string(), item::text(e, "end_date").to_string());
            form(ui, t!("Date de début"), |ui| date_edit(ui, "start_date", &mut from, w, t!("Toutes les dates")));
            form(ui, t!("Date de fin"), |ui| end_edit(ui, "end_date", &mut to, w, t!("Jour unique si début seul")));
            lone_date(ui, &from, &mut to, w);
            for (key, d) in [("start_date", from), ("end_date", to)] {
                if d != item::text(e, key) {
                    e[key] = json!(d);
                }
            }
            form(ui, t!("Jours de diffusion"), |ui| {
                let mut days: Vec<bool> = e["days"].as_array().map(|d| d.iter().map(|b| b == &json!(true)).collect()).unwrap_or_default();
                let old = days.clone();
                days_edit(ui, &mut days);
                if days != old {
                    e["days"] = json!(days);
                }
            });
            ui.add_space(10.0);
            heading(ui, t!("Options"));
            for (key, label, desc) in [
                ("scheduled", t!("Active"), t!("Décochée, la playlist ne se lance plus toute seule à son horaire.")),
                ("nonstop", t!("Playlist en boucle"), t!("Une fois terminée, la playlist recommence depuis le début.")),
                ("stop_current", t!("Couper la diffusion en cours"), t!("Arrête immédiatement le titre à l'antenne au lancement.")),
                ("no_cut", t!("Protéger contre les interruptions"), t!("Empêche une autre playlist programmée de la remplacer avant la fin.")),
                ("append_previous", t!("Enchaîner après la playlist active"), t!("Attend la fin de la playlist précédente au lieu de la remplacer.")),
                ("shuffle", t!("Lecture aléatoire"), t!("Mélange l'ordre des titres à chaque chargement.")),
                ("cancel_if_missing", t!("Annuler si un fichier manque"), t!("Ne lance pas la playlist si un fichier audio est introuvable.")),
                ("hide_title", t!("Masquer le nom à l'antenne"), t!("Ne publie pas le titre de cette playlist dans les métadonnées.")),
                ("ignore_distance", t!("Ignorer les règles Day part"), t!("Ni délai entre un même artiste, album ou titre, ni règle de la veille.")),
            ] {
                let mut on = e[key] == true || (key == "scheduled" && e[key].is_null());
                if check(ui, &mut on, label).changed() {
                    e[key] = json!(on);
                }
                small_label(ui, desc);
                ui.add_space(3.0);
            }
        });
    }

    // ------------------------------------------------------------ insertion
    pub fn insert_windows(&mut self, ctx: &egui::Context) {
        if self.in_air && !self.ple.can_edit() {
            (self.ple.insert_at, self.ple.overlay_at, self.ple.bed_at) = (None, None, None);
        }
        self.insert_menu(ctx);
        self.overlay_menu(ctx);
        self.bed_menu(ctx);
        let Some(win) = self.ple.win.take().filter(|_| self.ple.can_edit()) else {
            if self.ple.overlay_at.is_none() && self.ple.bed_at.is_none() {
                self.ple.swap = None;
            }
            return;
        };
        let cat = self.cat.clone();
        self.ple.win = match win {
            Win::RandomSong(at, lines, rule) => self.random_window(ctx, &cat, at, lines, rule),
            Win::Jingle(at, lines, rule) => self.jingle_window(ctx, &cat, at, lines, rule),
            Win::Comment(at, change, text) => self.comment_window(ctx, at, change, text),
            Win::Delay(at, secs) => self.delay_window(ctx, at, secs),
            Win::Sequence(at, sel) => {
                let (mut sel, mut ok, mut cancel) = (sel, false, false);
                let open = dialog(ctx, self.put_title(t!("Insérer une publicité")), vec2(800.0, 400.0), |ui| {
                    note(ui, t!("Choisissez la séquence publicitaire à insérer : son contenu d'aujourd'hui s'affiche à droite."));
                    ui.add_space(6.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        ui.allocate_ui_with_layout(vec2(380.0, 300.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                            egui::ScrollArea::vertical().id_salt("seq_pick").auto_shrink([false, false]).show(ui, |ui| {
                                if cat.sequences.is_empty() {
                                    note(ui, t!("Aucune séquence publicitaire configurée."));
                                }
                                for s in &cat.sequences {
                                    let sub = tf!("{} spot(s) · {} aujourd'hui{}", s.spots, if s.duration > 0.0 { dur(s.duration) } else { "0:00".into() }, if s.enabled { "" } else { t!(" · désactivée") });
                                    let resp = list_row(ui, ui.id().with(s.id), sel == Some(s.id), Some(tinted(Icon::Spot)), ("", &s.title), &sub, &fmt_hms(s.time as i64));
                                    if resp.clicked() {
                                        sel = Some(s.id);
                                    }
                                    ok |= resp.double_clicked();
                                }
                            });
                        });
                        ui.allocate_ui_with_layout(vec2(400.0, 300.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                            egui::ScrollArea::vertical().id_salt("seq_content").auto_shrink([false, false]).show(ui, |ui| {
                                let Some(s) = cat.sequences.iter().find(|s| Some(s.id) == sel) else {
                                    note(ui, t!("Cliquez sur une séquence pour voir ce qu'elle contient."));
                                    return;
                                };
                                if s.content.is_empty() {
                                    note(ui, if s.spots > 0 { t!("Ce RT One n'envoie pas encore le contenu des plages : mettez-le à jour.") } else { t!("Aucune publicité ne passe dans cette plage aujourd'hui.") });
                                }
                                for (i, (who, title, secs, ad)) in s.content.iter().enumerate() {
                                    let icon = if *ad { tinted(Icon::Spot) } else { rt_bricks::widgets::kind_icon(rt_bricks::model::ItemKind::Jingle) };
                                    list_row(ui, ui.id().with(("in_seq", i)), false, Some(icon), (who, title), "", &dur(*secs));
                                }
                            });
                        });
                    });
                    let (o, c) = ok_row(ui, self.put_title(t!("Insérer")), sel.is_some());
                    ok |= o;
                    cancel |= c;
                });
                let pick = cat.sequences.iter().find(|s| ok && Some(s.id) == sel);
                let pick = pick.map(|s| json!({ "kind": "SequenceMarker", "title": format!("{} {}", fmt_hms(s.time as i64), s.title), "sequence_id": s.id }));
                self.picked(at, pick, open && !cancel, Win::Sequence(at, sel))
            }
            Win::Template(at) => {
                let me = self.ple.id();
                let (mut pick, mut cancel) = (None, false);
                let open = dialog(ctx, self.put_title(t!("Insérer un modèle")), vec2(448.0, 380.0), |ui| {
                    note(ui, t!("Son contenu sera généré au moment du passage à l'antenne."));
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        // Un modèle ne se contient pas lui-même.
                        let mut any = false;
                        for p in cat.playlists.iter().filter(|p| p.kind == "template" && Some(p.id) != me && self.ple.reaches(p.id)) {
                            any = true;
                            if list_row(ui, ui.id().with(p.id), false, Some(tinted(Icon::LoadList)), ("", &p.title), &tf!("{} objets", p.item_count), &hms(p.duration)).clicked() {
                                pick = Some(item::template(p));
                            }
                        }
                        if !any {
                            note(ui, t!("Aucun modèle à insérer."));
                        }
                    });
                    cancel = cancel_row(ui);
                });
                self.picked(at, pick, open && !cancel, Win::Template(at))
            }
            Win::News(at) => {
                let (mut pick, mut cancel) = (None, false);
                let open = dialog(ctx, self.put_title(t!("Insérer un agenda ou un flash info")), vec2(448.0, 380.0), |ui| {
                    note(ui, t!("Il tient sur une seule ligne. Son contenu est choisi juste avant son passage, d'après les dates et les jours de chaque info."));
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        if cat.act.news.is_empty() {
                            note(ui, t!("Aucun agenda ni flash info."));
                        }
                        for (id, name) in &cat.act.news {
                            if list_row(ui, ui.id().with(id), false, Some(tinted(Icon::News)), ("", name), "", "").clicked() {
                                let c = rt_bricks::command::Command::News { id: *id, name: name.clone(), secs: 0 };
                                pick = Some(json!({ "kind": "Command", "title": c.label(), "command": c }));
                            }
                        }
                    });
                    cancel = cancel_row(ui);
                });
                self.picked(at, pick, open && !cancel, Win::News(at))
            }
        };
    }

    fn picked(&mut self, at: usize, pick: Option<Value>, open: bool, win: Win) -> Option<Win> {
        match pick {
            Some(it) => {
                self.put(at, it);
                None
            }
            None => open.then_some(win),
        }
    }

    /// Ce qui se superpose au fond sonore : une chanson, un jingle ou un fichier.
    fn overlay_menu(&mut self, ctx: &egui::Context) {
        let Some(at) = self.ple.overlay_at else { return };
        let items = [Some((0, t!("Chanson"), Icon::Note)), Some((1, t!("Jingle / Habillage"), Icon::Cart)), Some((2, t!("Fichier audio de ce PC"), Icon::File))];
        let off: &[usize] = if self.connected { &[] } else { &[2] };
        let (pick, closed) = popup_list(ctx, "overlay", &tf!("Superposition  ·  position {}", at + 1), &items, off, &[]);
        if pick.is_some() || closed {
            self.ple.overlay_at = None;
        }
        match pick {
            Some(2) => self.pick_sounds("Overlay", at),
            Some(k) => {
                let Some(target) = self.view_target(at) else { return };
                self.go(if k == 0 { View::Songs } else { View::Jingles });
                (self.lib.target, self.lib.over) = (Some(target), true);
            }
            None => {}
        }
    }

    /// Ce qui sert de fond sonore : une chanson, un jingle ou un fichier de ce PC.
    fn bed_menu(&mut self, ctx: &egui::Context) {
        let Some(at) = self.ple.bed_at else { return };
        let items = [Some((0, t!("Chanson"), Icon::Note)), Some((1, t!("Jingle / Habillage"), Icon::Cart)), Some((2, t!("Fichier audio de ce PC"), Icon::File))];
        let off: &[usize] = if self.connected { &[] } else { &[2] };
        let (pick, closed) = popup_list(ctx, "bed_pick", &tf!("Fond sonore  ·  position {}", at + 1), &items, off, &[]);
        if pick.is_some() || closed {
            self.ple.bed_at = None;
        }
        match pick {
            Some(2) => self.pick_sounds("Bed", at),
            Some(k) => {
                let Some(target) = self.view_target(at) else { return };
                self.go(if k == 0 { View::Songs } else { View::Jingles });
                (self.lib.target, self.lib.bed) = (Some(target), true);
            }
            None => {}
        }
    }

    /// Ce que la liste des chansons ou des jingles doit viser : la ligne à remplacer, sinon la place `at`.
    fn view_target(&mut self, at: usize) -> Option<(usize, bool)> {
        if self.ple.swap.is_none() {
            return Some((at, false));
        }
        let line = self.ple.swap_line();
        self.ple.swap = None;
        if line.is_none() {
            self.fail(t!("La ligne à remplacer n'existe plus"));
        }
        line.map(|i| (i, true))
    }

    fn insert_menu(&mut self, ctx: &egui::Context) {
        let Some(at) = self.ple.insert_at else { return };
        let items = [
            Some((13, t!("Enregistreur"), Icon::Record)),
            Some((0, t!("Voice Track"), Icon::Mic)),
            None,
            Some((1, t!("Chanson"), Icon::Note)),
            Some((2, t!("Chanson aléatoire"), Icon::Shuffle)),
            Some((3, t!("Fichier audio de ce PC"), Icon::File)),
            Some((4, t!("Jingle / Habillage"), Icon::Cart)),
            Some((5, t!("Jingle aléatoire"), Icon::Dice)),
            Some((6, t!("Stream externe"), Icon::Stream)),
            Some((7, t!("Fond sonore"), Icon::Bed)),
            Some((14, t!("Superposition"), Icon::Overlay)),
            None,
            Some((8, t!("Modèle"), Icon::LoadList)),
            Some((9, t!("Séquence pub"), Icon::Spot)),
            Some((10, t!("Délai"), Icon::Delay)),
            Some((11, t!("Action"), Icon::Command)),
            Some((12, t!("Commentaire"), Icon::EditList)),
        ];
        let off: &[usize] = if self.connected { &[] } else { &[3] };
        let (pick, closed) = popup_list(ctx, "insert", &tf!("Insérer  ·  position {}", at + 1), &items, off, &[7, 14]);
        if pick.is_some() || closed {
            self.ple.insert_at = None;
        }
        match pick {
            Some(0) => self.open_voice(at, false),
            Some(13) => self.open_rec_mix(at),
            Some(k @ (1 | 4 | 6)) => {
                self.go(if k == 1 { View::Songs } else if k == 4 { View::Jingles } else { View::Streams });
                self.lib.target = Some((at, false));
            }
            Some(14) => self.ple.overlay_at = Some(at),
            Some(3) => self.pick_sounds("File", at),
            Some(7) => self.ple.bed_at = Some(at),
            Some(2) => self.ple.win = Some(Win::RandomSong(at, vec![], self.ple.last_rule.clone())),
            Some(5) => self.ple.win = Some(Win::Jingle(at, vec![], Rule::default())),
            Some(8) => self.ple.win = Some(Win::Template(at)),
            Some(9) => self.ple.win = Some(Win::Sequence(at, None)),
            Some(10) => self.ple.win = Some(Win::Delay(at, 0.0)),
            Some(11) => self.open_action(at, true),
            Some(_) => self.ple.win = Some(Win::Comment(at, false, String::new())),
            None => {}
        }
    }

    fn random_window(&mut self, ctx: &egui::Context, cat: &RemoteCatalog, at: usize, lines: Vec<usize>, mut rule: Rule) -> Option<Win> {
        let (styles, languages) = (self.lib.styles(cat, self.cat_no), self.lib.languages(cat, self.cat_no));
        let change = !lines.is_empty();
        let title = match lines.len() {
            0 => t!("Chanson aléatoire").to_string(),
            1 => t!("Modifier la chanson aléatoire").to_string(),
            n => tf!("Modifier {n} chansons aléatoires"),
        };
        let (mut ok, mut cancel) = (false, false);
        let of = if self.in_air { 0 } else { self.ple.id().unwrap_or(1) };
        let open = dialog(ctx, &title, vec2(random_rule::WIDTH - 32.0, 560.0), |ui| {
            let songs = || cat.songs.iter().map(|s| s.traits());
            let n = random_rule::edit(ui, &mut rule, &styles, &languages, of, |r| {
                // À l'antenne, la chanson n'est insérée qu'une fois : la file ne dit rien de la suite.
                let around = if self.in_air { Default::default() } else { around(self.ple.items(), &lines, cat) };
                random_rule::Count { every: random_rule::every(r, &around, songs()), ..random_rule::count(r, songs()) }
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                if btn(ui, Look::Ghost, t!("Rétablir par défaut"), vec2(0.0, 34.0), true).clicked() {
                    rule = Rule::default();
                }
                right(ui, |ui| {
                    ok = btn(ui, Look::Primary, if change { t!("Enregistrer") } else { t!("Insérer") }, vec2(110.0, 34.0), n.found > 0 || change).clicked();
                    cancel = btn(ui, Look::Neutral, t!("Annuler"), vec2(100.0, 34.0), true).clicked();
                });
            });
        });
        if ok {
            self.ple.last_rule = rule.clone();
            if !change {
                self.ple.insert(at, vec![item::random_song(&rule)]);
            }
            for i in lines {
                let Some(it) = self.ple.items_mut().and_then(|l| l.get_mut(i)).filter(|it| item::kind(it) == "Song" && !it["rule"].is_null()) else { continue };
                // D'autres critères : la chanson déjà choisie ne vaut plus, le créneau est à élaborer.
                if item::rule(it).as_ref() != Some(&rule) {
                    item::to_slot(it, item::random_song(&rule));
                }
                it["note"] = json!(rule.describe(ItemKind::Song));
                it["rule"] = json!(rule);
            }
            return None;
        }
        (open && !cancel).then_some(Win::RandomSong(at, lines, rule))
    }

    fn jingle_window(&mut self, ctx: &egui::Context, cat: &RemoteCatalog, at: usize, lines: Vec<usize>, mut rule: Rule) -> Option<Win> {
        let families = dedup_ci(cat.jingles.iter().map(|j| j.family.clone()));
        let groups = dedup_ci(cat.jingles.iter().map(|j| j.group.clone()));
        let change = !lines.is_empty();
        let title = match lines.len() {
            0 => t!("Jingle / Habillage aléatoire").to_string(),
            1 => t!("Modifier le jingle / habillage aléatoire").to_string(),
            n => tf!("Modifier {n} jingles / habillages"),
        };
        let fixed = lines.iter().filter(|i| self.ple.items().get(**i).is_some_and(|it| !item::text(it, "path").trim().is_empty())).count();
        let (mut ok, mut cancel) = (false, false);
        let open = dialog(ctx, &title, vec2(random_rule::WIDTH - 32.0, 420.0), |ui| {
            if fixed > 0 {
                note(ui, &tf!("{fixed} jingle(s) déjà choisi(s) sera(ont) remplacé(s) par un tirage au sort."));
            }
            let found = random_rule::edit_jingle(ui, &mut rule, &families, &groups, |r| {
                let on = || cat.jingles.iter().filter(|j| j.enabled);
                let fits = || on().filter(|j| r.accepts_jingle(&j.family, &j.group));
                (fits().count(), on().count(), fits().filter(|j| j.limited).count())
            });
            ui.add_space(2.0);
            (ok, cancel) = ok_row(ui, if change { t!("Enregistrer") } else { t!("Insérer") }, found > 0);
        });
        if ok {
            if !change {
                self.ple.insert(at, vec![item::jingle_slot(&rule)]);
            }
            for i in lines {
                if let Some(it) = self.ple.items_mut().and_then(|l| l.get_mut(i)).filter(|it| item::kind(it) == "Jingle") {
                    item::to_slot(it, item::jingle_slot(&rule));
                }
            }
            return None;
        }
        (open && !cancel).then_some(Win::Jingle(at, lines, rule))
    }

    fn comment_window(&mut self, ctx: &egui::Context, at: usize, change: bool, mut text: String) -> Option<Win> {
        let (mut ok, mut cancel) = (false, false);
        let open = dialog(ctx, if change { t!("Modifier le commentaire") } else { self.put_title(t!("Insérer un commentaire")) }, vec2(488.0, 250.0), |ui| {
            note(ui, t!("Indications affichées dans la playlist pour l'animateur. Ce bloc est ignoré par le moteur audio."));
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(155.0).show(ui, |ui| {
                ui.add(egui::TextEdit::multiline(&mut text).desired_width(f32::INFINITY).desired_rows(7).hint_text(t!("Saisissez votre note, rappel, consigne d'antenne, téléphone auditeur…")));
            });
            ui.add_space(10.0);
            (ok, cancel) = ok_row(ui, t!("Enregistrer"), !text.trim().is_empty());
        });
        if ok {
            let t = text.trim();
            if !change {
                self.put(at, json!({ "kind": "Comment", "title": t, "marks": { "end": 0.0 } }));
            } else if let Some(it) = self.ple.items_mut().and_then(|l| l.get_mut(at)) {
                it["title"] = json!(t);
            }
            return None;
        }
        (open && !cancel).then_some(Win::Comment(at, change, text))
    }

    fn delay_window(&mut self, ctx: &egui::Context, at: usize, mut secs: f64) -> Option<Win> {
        let (mut ok, mut cancel) = (false, false);
        let open = dialog(ctx, self.put_title(t!("Insérer un délai")), vec2(380.0, 160.0), |ui| {
            form(ui, t!("Durée du silence"), |ui| ui.add_sized(vec2(110.0, 28.0), egui::DragValue::new(&mut secs).range(0.0..=36000.0).speed(0.5).suffix(" s")));
            note(ui, if secs > 0.0 { t!("La playlist repart toute seule à la fin du délai.") } else { t!("0 seconde : sans fin. La playlist attend que l'on appuie sur SUIVANT.") });
            ui.add_space(12.0);
            (ok, cancel) = ok_row(ui, self.put_title(t!("Insérer")), true);
        });
        if ok {
            self.put(at, json!({ "kind": "Delay", "title": "DELAY", "marks": { "end": secs } }));
        }
        (open && !cancel && !ok).then_some(Win::Delay(at, secs))
    }
}

enum Act {
    Insert,
    Copy,
    Paste,
    Duplicate,
    Comment,
    Rule,
    Replace,
    Redraw,
    Up,
    Down,
    Top,
    Remove,
    Restore,
    Action,
    RemoveSequence,
}

fn cancel_row(ui: &mut Ui) -> bool {
    ui.add_space(6.0);
    ui.horizontal(|ui| right(ui, |ui| btn(ui, Look::Neutral, t!("Annuler"), vec2(100.0, 32.0), true).clicked())).inner
}

/// Boutons du bas : (validé, annulé).
fn ok_row(ui: &mut Ui, label: &str, ready: bool) -> (bool, bool) {
    ui.horizontal(|ui| {
        right(ui, |ui| {
            let ok = btn(ui, Look::Primary, label, vec2(110.0, 34.0), ready).clicked();
            (ok, btn(ui, Look::Neutral, t!("Annuler"), vec2(100.0, 34.0), true).clicked())
        })
    })
    .inner
}

/// Icône des vues où l'on choisit quoi insérer.
pub fn target_note(ui: &mut Ui, what: &str, target: Option<(usize, bool)>, over: bool, bed: bool) {
    if let Some((at, replace)) = target {
        let verb = if replace {
            t!("remplacer la ligne")
        } else if bed {
            t!("l'ajouter en fond sonore, à la position")
        } else if over {
            t!("l'ajouter sur le fond sonore, à la position")
        } else {
            t!("l'insérer à la position")
        };
        ui.label(RichText::new(tf!("{}  Double-cliquez sur {what} pour {verb} {}.", glyph(Icon::Insert), at + 1)).font(reg(12.0)).color(ACCENT_TEXT()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ple(n: usize) -> Ple {
        let mut p = Ple::default();
        p.new_list("Scheduled");
        p.insert(0, (0..n).map(|i| json!({ "kind": "Delay", "title": i.to_string() })).collect());
        p
    }
    fn order(p: &Ple) -> String {
        p.items().iter().map(|i| item::text(i, "title")).collect()
    }

    /// « Annuler les changements » : comme RT One la connaît, et rien n'attend plus d'être sauvé.
    #[test]
    fn annuler_les_changements() {
        let mut p = Ple { perm: crate::protocol::Perm { add: true, edit: true, delete: true }, ..Default::default() };
        p.new_list(KINDS[0]);
        assert!(!p.dirty() && !p.revert());
        p.sync_history();
        p.edit.as_mut().unwrap()["items"] = json!([{ "kind": "Comment", "title": "a" }]);
        assert!(p.dirty() && p.revert());
        assert!(!p.dirty() && p.items().is_empty());
        assert!(p.undo() && p.items().len() == 1, "Ctrl+Z ramène les changements");
    }

    #[test]
    fn regler_plusieurs_lignes_aleatoires() {
        let fixed = json!({ "kind": "Jingle", "uid": 7, "path": "a.mp3", "on_end": ["x"], "marks": { "end": 8.0 } });
        let mut l = vec![item::random_song(&Rule::default()), json!({ "kind": "Song", "marks": { "end": 100.0 } }), fixed, item::random_song(&Rule::default()), item::random_jingle("Tops")];
        let sel = (0..5).collect();
        assert_eq!(random_rows(&l, &sel, 0), Some(vec![0, 3]));
        assert_eq!(random_rows(&l, &sel, 1), None);
        assert_eq!(random_rows(&l, &sel, 2), Some(vec![2, 4]));
        // Un tour : le créneau réglé, un autre pareil, et 113 s d'autre chose.
        let a = around(&l, &[0], &RemoteCatalog::default());
        assert_eq!((a.mine, a.air), (1, 113.0));
        item::to_slot(&mut l[2], item::jingle_slot(&Rule::jingles(vec!["Sweeper".into()], vec!["Matin".into(), "Soir".into()])));
        assert!(l[2]["path"].is_null() && l[2]["uid"] == 7 && l[2]["on_end"] == json!(["x"]));
        assert_eq!((item::text(&l[2], "title"), item::rule(&l[2]).unwrap().groups().len()), ("Jingle aléatoire — Sweeper · Matin, Soir", 2));
    }

    #[test]
    fn retirer_une_ligne_de_la_selection() {
        let mut p = ple(6);
        p.click(1, false, false);
        p.click(3, true, false);
        p.click(3, true, false);
        assert_eq!((p.set.clone(), p.sel), ([1].into(), Some(1)));
        p.click(1, true, false);
        assert_eq!((p.set.len(), p.sel), (0, None));
    }

    #[test]
    fn deplacer_et_retablir() {
        let mut p = ple(6);
        p.set = [1, 2].into();
        p.move_to(5);
        assert_eq!((order(&p).as_str(), p.set.clone()), ("034125", [3, 4].into()));
        p.move_to(0);
        assert_eq!(order(&p), "120345");
        p.set = [0, 3, 5].into();
        let gone = p.take_selected();
        assert_eq!(order(&p), "204");
        for (at, it) in gone {
            p.items_mut().unwrap().insert(at, it);
        }
        assert_eq!(order(&p), "120345");
    }

    #[test]
    fn monter_descendre_a_plusieurs() {
        let mut p = ple(6);
        for (a, set, want) in [(Act::Up, [2, 3], "023145"), (Act::Down, [1, 2], "012345"), (Act::Down, [4, 5], "012345"), (Act::Top, [2, 3], "230145"), (Act::Up, [0, 1], "230145")] {
            p.set = set.into();
            p.shift(a);
            assert_eq!(order(&p), want);
        }
    }

    /// Annuler une élimination, puis « Rétablir » : pas de ligne en double. La plage Maj+clic reste dans la liste.
    #[test]
    fn annuler_puis_retablir() {
        let mut p = ple(3);
        p.sync_history();
        p.insert(3, vec![json!({ "kind": "Delay", "title": "3" })]);
        p.sync_history();
        p.click(3, false, false);
        assert!(p.undo() && order(&p) == "012");
        p.click(1, false, true);
        assert_eq!(p.set, [1].into());
        p.drop_selected();
        p.sync_history();
        assert!(p.undo() && p.removed.is_empty() && order(&p) == "012");
    }

    /// La liste a avancé ou changé depuis : les lignes reviennent près de leurs voisines.
    #[test]
    fn retablir_pres_des_voisines() {
        let mut p = ple(6);
        p.set = [4].into();
        p.drop_selected();
        p.items_mut().unwrap().drain(..2);
        p.put_back();
        assert_eq!((order(&p).as_str(), &p.set), ("2345", &[2].into()));
        let mut p = ple(6);
        p.set = [1, 2, 5].into();
        p.drop_selected();
        p.items_mut().unwrap().swap(0, 2);
        assert_eq!(order(&p), "430");
        p.put_back();
        assert_eq!((order(&p).as_str(), &p.set), ("453012", &[1, 4, 5].into()));
        p.set = (0..6).collect();
        p.drop_selected();
        p.put_back();
        assert_eq!(order(&p), "453012");
    }

    #[test]
    fn rien_ne_change_dans_la_corbeille() {
        let mut p = ple(1);
        p.edit.as_mut().unwrap()["kind"] = json!("Trashed");
        assert!(!p.can_edit() && !p.can_save() && p.items_mut().is_none());
        p.tab = 2;
        assert_eq!(p.new_kind(), "Template");
        p.tab = BIN;
        assert_eq!(p.new_kind(), "Scheduled");
    }

    #[test]
    fn droits_du_compte() {
        let non = Perm::default();
        // Créer sans pouvoir éditer : la nouvelle se remplit et se sauve, puis ne bouge plus.
        let mut p = ple(1);
        p.perm = Perm { add: true, ..non };
        assert!(p.can_save() && p.insert(0, vec![json!({})]));
        p.edit.as_mut().unwrap()["id"] = json!(5);
        assert!(!p.can_edit() && !p.can_save() && p.reserved().is_none() && !p.insert(0, vec![json!({})]));
        assert!(p.take_selected().is_empty());
        // Éditer sans pouvoir créer : pas de copie dans un autre onglet.
        p.perm = Perm { edit: true, ..non };
        assert!(p.can_save() && p.reserved() == Some(5));
        p.tab = 1;
        assert!(p.can_edit() && !p.can_save());
        // Limité à certaines playlists, dont celle-ci n'est pas : lecture seule. Une nouvelle reste possible.
        (p.tab, p.perm, p.mine) = (0, Perm::ALL, vec![8]);
        assert!(!p.can_edit() && p.reserved().is_none() && !p.deletes(5) && p.edits(8) && p.deletes(8));
        p.mine.push(5);
        assert!(p.can_edit() && p.can_save() && p.reserved() == Some(5));
        p.perm = non;
        p.clear();
        assert_eq!((p.perm, p.mine.len()), (non, 2));
    }

    #[test]
    fn remplacer_garde_la_place_et_suit_la_ligne() {
        let row = |uid: u64, kind: &str| json!({ "uid": uid, "kind": kind, "title": format!("L{uid}") });
        let mut p = ple(0);
        p.insert(0, vec![json!({}), json!({}), json!({})]);
        *p.raw().unwrap() = vec![row(1, "Song"), json!({ "uid": 2, "kind": "Delay", "title": "D", "on_end": ["StopBed"], "from_template": 8 }), row(3, "Song")];
        p.swap = Some((1, p.items()[1].clone()));
        // La file avance pendant qu'on choisit.
        p.set_air(vec![p.items()[1].clone(), row(3, "Song")]);
        assert!(p.put(1, json!({ "kind": "Delay", "title": "N" }), true) && p.swap.is_none());
        let it = &p.items()[0];
        assert!(it["title"] == "N" && it["uid"] == 2 && it["on_end"][0] == "StopBed" && it["from_template"] == 8 && p.items().len() == 2);
        // Partie à l'antenne : rien d'autre n'est touché.
        p.swap = Some((0, p.items()[0].clone()));
        p.set_air(vec![row(3, "Song")]);
        assert!(!p.put(0, json!({ "kind": "Delay" }), true) && p.items() == [row(3, "Song")]);
    }

    #[test]
    fn remplacer_une_publicite_entiere() {
        let ad = |uid: u64, kind: &str| json!({ "uid": uid, "kind": kind, "title": "", "sequence_id": 7 });
        let song = json!({ "uid": 1, "kind": "Song", "title": "" });
        let l = vec![song.clone(), ad(2, "SequenceMarker"), ad(3, "Spot"), ad(4, "SequenceMarker"), ad(5, "Spot"), song.clone()];
        for (at, want) in [(1, vec![1, 0, 4, 5, 1]), (2, vec![1, 0, 4, 5, 1]), (4, vec![1, 2, 3, 0, 1])] {
            let mut p = ple(0);
            *p.raw().unwrap() = l.clone();
            p.swap = Some((at, l[at].clone()));
            assert!(p.put(at, json!({ "kind": "SequenceMarker", "title": "X", "sequence_id": 9 }), true));
            assert_eq!(p.items().iter().map(|i| i["uid"].as_u64().unwrap()).collect::<Vec<_>>(), want);
        }
        assert_eq!(block(&l, 0), (0, 1));
    }

    #[test]
    fn lecture_seule_et_changements() {
        let mut p = ple(0);
        assert!(!p.dirty());
        assert!(p.insert(0, vec![json!({ "kind": "Delay" })]) && p.dirty());
        // Réservation perdue : plus rien ne se change ici, mais le travail reste à sauver.
        p.held = Some("Zoé".into());
        assert!(p.dirty() && !p.insert(0, vec![json!({})]));
        assert_eq!(p.items().len(), 1);
    }
}
