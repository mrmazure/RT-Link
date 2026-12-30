//! Les fenêtres de RT One (dossier `one/`) autour de la playlist ouverte ici.
//!
//! RT Link garde ses lignes en JSON ; ces fenêtres travaillent sur de vrais `PlaylistItem`. `Rows` passe de
//! l'un à l'autre sans rien perdre : seul un champ changé par une fenêtre est réécrit. Un son de ce PC (voix,
//! tapis, fichier ajouté) part vers RT One quand on le demande (tout de suite pour l'antenne), et sa ligne
//! reçoit alors le chemin de là-bas. Ce qui n'est pas parti est noté sur le disque, et reproposé au démarrage.

use crate::app::{App, Confirm, View};
use crate::client::{Opener, Res};
use crate::item;
use crate::protocol::*;
use rt_bricks::app::{App as One, Ask};
use rt_bricks::model::{ItemKind, Jingle, PlaylistItem, PlaylistKind, SavedPlaylist, Song};
use rt_bricks::remote;
use rt_bricks::windows::PropsState;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};

/// Numéros donnés ici à ce que RT One ne connaît pas.
const OWN_IDS: u64 = 1 << 52;

struct Row {
    json: Value,
    /// Son `uid` ne vaut que pour ces fenêtres.
    item: PlaylistItem,
}

#[derive(Default)]
struct Rows(Vec<Row>);

/// Une ligne que ce programme ne sait pas lire reste à sa place, intacte.
fn typed(v: &Value, uid: u64) -> PlaylistItem {
    let read = serde_json::from_value(v.clone());
    PlaylistItem { uid, ..read.unwrap_or_else(|_| PlaylistItem { kind: ItemKind::Comment, title: item::text(v, "title").into(), ..Default::default() }) }
}

/// Reporte dans `into` les champs qui diffèrent entre `old` et `new`.
fn overlay<T: Serialize>(into: &mut Value, old: &T, new: &T) {
    let (Ok(old), Ok(Value::Object(new))) = (serde_json::to_value(old), serde_json::to_value(new)) else { return };
    for (k, v) in new {
        if k != "uid" && old[&k] != v {
            into[&k] = v;
        }
    }
}

impl Rows {
    /// Prend les lignes actuelles, chacune gardant son numéro tant qu'on la reconnaît. `None` : rien n'a changé.
    fn pull(&mut self, items: &[Value], mut new_id: impl FnMut() -> u64) -> Option<Vec<PlaylistItem>> {
        if self.0.len() == items.len() && self.0.iter().zip(items).all(|(r, v)| r.json == *v) {
            return None;
        }
        let mut free: Vec<Option<Row>> = std::mem::take(&mut self.0).into_iter().map(Some).collect();
        let mut out: Vec<Option<Row>> = items.iter().map(|_| None).collect();
        // Du plus sûr au moins sûr : après une sauvegarde, RT One a numéroté les nouvelles lignes.
        let same = |a: &Value, b: &Value, keys: &[&str]| keys.iter().all(|k| a[*k] == b[*k]);
        let no_uid = |v: &Value| {
            let mut v = v.clone();
            v["uid"] = Value::Null;
            v
        };
        let tests: [&dyn Fn(&Value, &Value) -> bool; 4] = [
            &|a, b| a == b,
            &|a, b| a["uid"].as_u64().is_some_and(|u| u != 0) && a["uid"] == b["uid"],
            &|a, b| same(a, b, &["kind", "title", "path"]) && no_uid(a) == no_uid(b),
            &|a, b| same(a, b, &["kind", "title", "path"]),
        ];
        for test in tests {
            for (i, v) in items.iter().enumerate().filter(|(i, _)| out[*i].is_none()).collect::<Vec<_>>() {
                let hit = |r: &Option<Row>| r.as_ref().is_some_and(|r| test(&r.json, v));
                let k = if free.get(i).is_some_and(hit) { Some(i) } else { free.iter().position(hit) };
                if let Some(r) = k.and_then(|k| free[k].take()) {
                    out[i] = Some(Row { json: v.clone(), item: typed(v, r.item.uid) });
                }
            }
        }
        self.0 = out.into_iter().zip(items).map(|(r, v)| r.unwrap_or_else(|| Row { json: v.clone(), item: typed(v, new_id()) })).collect();
        Some(self.items())
    }

    fn items(&self) -> Vec<PlaylistItem> {
        self.0.iter().map(|r| r.item.clone()).collect()
    }

    fn same(&self, items: &[PlaylistItem]) -> bool {
        self.0.len() == items.len() && self.0.iter().zip(items).all(|(r, i)| r.item == *i)
    }

    /// Lignes à remettre dans la playlist après le travail des fenêtres. `None` : elles n'ont rien changé.
    fn push(&mut self, items: &[PlaylistItem]) -> Option<Vec<Value>> {
        if self.same(items) {
            return None;
        }
        let mut old: HashMap<u64, Row> = std::mem::take(&mut self.0).into_iter().map(|r| (r.item.uid, r)).collect();
        self.0 = items
            .iter()
            .map(|it| {
                let json = match old.remove(&it.uid) {
                    Some(mut r) => {
                        if r.item != *it {
                            overlay(&mut r.json, &r.item, it);
                        }
                        r.json
                    }
                    // Nouvelle ligne : RT One lui donnera son numéro.
                    None => {
                        let mut v = serde_json::to_value(it).unwrap_or_default();
                        v["uid"] = json!(0);
                        v
                    }
                };
                Row { json, item: it.clone() }
            })
            .collect();
        Some(self.0.iter().map(|r| r.json.clone()).collect())
    }
}

/// Un son envoyé a maintenant un chemin dans RT One.
pub fn swap_sound(items: &mut [Value], local: &str, there: &str) {
    for it in items {
        for key in ["path", "carpet"] {
            if it[key] == local {
                it[key] = json!(there);
                if key == "path" && it["title"] == file_name(local) {
                    it["title"] = json!(file_name(there));
                }
            }
        }
    }
}

pub fn pending_uploads_path() -> std::path::PathBuf {
    crate::client::ConnCfg::folder().join("pending_uploads.json")
}

pub fn load_pending_uploads() -> Vec<(String, String)> {
    let Ok(txt) = std::fs::read_to_string(pending_uploads_path()) else {
        return vec![];
    };
    let list: Vec<(String, String)> = serde_json::from_str(&txt).unwrap_or_default();
    list.into_iter().filter(|(p, _)| std::path::Path::new(p).is_file()).collect()
}

pub fn save_pending_uploads(list: &[(String, String)]) {
    let path = pending_uploads_path();
    if list.is_empty() {
        let _ = std::fs::remove_file(&path);
        return;
    }
    if let Err(e) = serde_json::to_vec_pretty(list).map_err(Into::into).and_then(|t| crate::client::write_safe(&path, &t)) {
        rt_bricks::logger::log("ERROR", &format!("Liste des fichiers à envoyer non écrite : {e}"));
    }
}

pub fn file_name(p: &str) -> &str {
    p.rsplit(['/', '\\']).next().unwrap_or(p)
}

pub struct Bridge {
    pub one: One,
    rows: Rows,
    /// Playlist sur laquelle travaillent les fenêtres ; `air` : la file à l'antenne.
    serial: u64,
    pub air: bool,
    /// Objet à l'antenne : son numéro dans RT One, celui des fenêtres, et ce qu'elles ont reçu.
    cur: Option<(u64, Value, PlaylistItem)>,
    /// Sons de ce PC en route vers RT One, arrivés (avec leur chemin là-bas), et refusés.
    sending: BTreeSet<String>,
    sent: HashMap<String, String>,
    /// Date de chaque fichier à son envoi, et chemins dans RT One de tout ce qui est arrivé.
    dates: HashMap<String, Option<std::time::SystemTime>>,
    received: BTreeSet<String>,
    failed: BTreeSet<String>,
    /// Envois en cours : fichiers arrivés, fichiers demandés, et leur taille en octets.
    pub upload_done: usize,
    pub upload_total: usize,
    pub upload_bytes: u64,
    /// Fichiers d'une session précédente jamais partis, et ce que dit maintenant le fichier de rappel.
    pub leftover: Vec<(String, String)>,
    noted: Vec<(String, String)>,
    /// Playlist à sauver dès que ses sons sont arrivés.
    save_after: Option<u64>,
    /// Fichiers dont l'envoi a été coupé : ils repartent une fois la liaison reprise.
    resend: BTreeSet<String>,
    /// Dernière fiche reçue telle quelle, pour ne rien perdre de ce que ce programme ne connaît pas.
    sheet: Option<(bool, u64, Value)>,
    /// Fiches en cours d'enregistrement : ce qu'il faut pour les rouvrir si RT One les refuse.
    saving: Vec<Back>,
    /// Fiches refusées pendant qu'une autre était à l'écran : elles reviennent après elle.
    back: Vec<Back>,
    status: String,
}

pub struct Back {
    jingle: bool,
    pub song: Song,
    base: Value,
    /// Ce qui est parti vers RT One.
    sent: Value,
    rename: bool,
    /// RT One l'a refusée, et sa fenêtre est encore là.
    refused: bool,
}

impl Bridge {
    pub fn new(cfg: &crate::client::ConnCfg, muted: bool) -> Self {
        let mut one = One::default();
        one.muted = muted;
        cfg.rec.apply(&mut one.db.settings);
        one.set_monitor(&cfg.preview_out);
        let leftover = load_pending_uploads();
        one.db.settings.voice_folder = crate::client::ConnCfg::folder().join("VoiceTracks").to_string_lossy().into();
        Bridge { one, rows: Rows::default(), serial: 0, air: false, cur: None, sending: Default::default(), sent: Default::default(), dates: Default::default(), received: Default::default(), failed: Default::default(), upload_done: 0, upload_total: 0, upload_bytes: 0, noted: leftover.clone(), leftover, save_after: None, resend: Default::default(), sheet: None, saving: vec![], back: vec![], status: String::new() }
    }

    /// Une de ces lignes attend un son que RT One n'a pas pu recevoir ?
    pub fn failed_in(&self, items: &[Value]) -> bool {
        !self.failed.is_empty() && items.iter().any(|i| ["path", "carpet"].iter().any(|k| self.failed.contains(item::text(i, k))))
    }
    pub fn retry_sounds(&mut self) {
        self.failed.clear();
    }

    /// Ce chemin est dans RT One, même si son son est aussi sur ce PC.
    pub fn is_there(&mut self, there: &str) {
        self.received.insert(there.into());
    }

    /// Liaison fermée exprès : les envois en cours sont arrêtés.
    pub fn stop_sending(&mut self) {
        (self.sending, self.resend, self.save_after) = Default::default();
        (self.upload_done, self.upload_total, self.upload_bytes) = Default::default();
    }

    pub fn uploading(&self) -> bool {
        !self.sending.is_empty()
    }
    pub fn on_its_way(&self, path: &str) -> bool {
        self.sending.contains(path)
    }

    /// Fichier de ce PC que RT One n'a pas encore ?
    pub fn is_here(&self, path: &str) -> bool {
        !path.is_empty() && remote::local_file(path).is_some() && !self.received.contains(path)
    }

    /// Ce fichier vient d'être choisi : l'envoyer de nouveau s'il a échoué ou changé depuis.
    pub fn pick_again(&mut self, path: &str) {
        self.failed.remove(path);
        if self.sent.contains_key(path) && self.dates.get(path).is_some_and(|d| *d != changed_at(path)) {
            self.sent.remove(path);
        }
    }
}

fn changed_at(path: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Où en est l'envoi d'un son de ce PC.
#[derive(Debug, PartialEq)]
pub enum SoundState {
    Here,
    Waiting,
    Going(f32),
    Checking,
    Failed,
    Received,
}

impl SoundState {
    pub fn label(&self) -> (String, egui::Color32) {
        use rt_bricks::theme::*;
        match self {
            SoundState::Here => (t!("Pas encore envoyé").into(), CAUTION()),
            SoundState::Waiting => (t!("En attente d'envoi").into(), CAUTION()),
            SoundState::Going(p) => (tf!("Envoi {:.0} %", (p * 100.0).floor()), ACCENT_TEXT()),
            SoundState::Checking => (t!("Envoyé, réception…").into(), ACCENT_TEXT()),
            SoundState::Failed => (t!("Échec de l'envoi").into(), BAD()),
            SoundState::Received => (tf!("{G_CHECK} Reçu"), OK()),
        }
    }
    pub fn bar(&self) -> Option<f32> {
        match self {
            SoundState::Waiting => Some(0.0),
            SoundState::Going(p) => Some(*p),
            SoundState::Checking => Some(1.0),
            _ => None,
        }
    }
    /// RT One n'a pas encore ce son.
    pub fn missing(&self) -> bool {
        *self != SoundState::Received
    }
}

/// Fiche de la base, à partir de ce qu'en dit le catalogue : de quoi remplir les listes et les pistes.
pub fn song_of(s: &RemoteSong) -> Song {
    Song {
        id: s.id,
        artist: s.artist.clone(),
        title: s.title.clone(),
        album: s.album.clone(),
        path: s.path.clone(),
        category: s.category.clone(),
        genre: s.genre.clone(),
        style: s.style.clone(),
        genre3: s.genre3.clone(),
        language: s.language.clone(),
        year: s.year,
        rating: s.rating,
        weight: s.weight,
        marks: s.marks.clone().into(),
        duration: if s.file_duration > 0.0 { s.file_duration } else { s.marks.end },
        fade_out: s.fade_out,
        last_play: s.last_play,
        added: s.added,
        comment: s.comment.clone(),
        hitlist: s.hitlist,
        enabled: s.enabled,
        lufs: s.lufs,
        peak: s.peak,
        ..Default::default()
    }
}

fn jingle_of(j: &RemoteJingle) -> Jingle {
    Jingle {
        id: j.id,
        title: j.title.clone(),
        family: j.family.clone(),
        group: j.group.clone(),
        path: j.path.clone(),
        duration: if j.file_duration > 0.0 { j.file_duration } else { j.marks.end },
        marks: j.marks.clone().into(),
        fade_out: j.fade_out,
        enabled: j.enabled,
        volume: j.volume,
        comment: j.comment.clone(),
        lufs: j.lufs,
        peak: j.peak,
        ..Default::default()
    }
}

/// Reporte une fiche enregistrée dans le catalogue, sans le redemander en entier.
fn note_sheet(cat: &mut RemoteCatalog, jingle: bool, id: u64, v: &Value) {
    if jingle {
        if let (Some(d), Ok(j)) = (cat.jingles.iter_mut().find(|j| j.id == id), serde_json::from_value::<Jingle>(v.clone())) {
            let marks: Marks = j.marks.into();
            *d = RemoteJingle {
                id,
                title: j.title,
                family: j.family,
                group: j.group,
                enabled: j.enabled,
                comment: j.comment,
                path: j.path,
                duration: (marks.end - marks.start).max(0.0),
                marks,
                fade_out: j.fade_out,
                volume: j.volume,
                lufs: j.lufs,
                peak: j.peak,
                file_duration: j.duration,
                limited: rt_bricks::airtime::limited(&j.months, &j.days, &j.hours),
            };
        }
    } else if let (Some(d), Ok(s)) = (cat.songs.iter_mut().find(|s| s.id == id), serde_json::from_value::<Song>(v.clone())) {
        *d = remote_song(s);
    }
}

/// Fiche complète, ramenée à ce qu'en garde le catalogue.
pub fn remote_song(s: Song) -> RemoteSong {
    let limited = rt_bricks::airtime::limited(&s.months, &s.days, &s.hours) || !s.active_from.is_empty() || !s.expiration.is_empty();
    let marks: Marks = s.marks.into();
    RemoteSong {
        id: s.id,
        artist: s.artist,
        title: s.title,
        album: s.album,
        category: s.category,
        genre: s.genre,
        style: s.style,
        genre3: s.genre3,
        language: s.language,
        year: s.year,
        bpm: s.bpm,
        rating: s.rating,
        weight: s.weight,
        enabled: s.enabled,
        hitlist: s.hitlist,
        last_play: s.last_play,
        added: s.added,
        comment: s.comment,
        path: s.path,
        duration: (marks.end - marks.start).max(0.0),
        marks,
        fade_out: s.fade_out,
        lufs: s.lufs,
        peak: s.peak,
        file_duration: s.duration,
        limited,
    }
}

/// La fiche à l'écran après son enregistrement : ce qui n'a pas bougé depuis l'envoi prend la valeur de RT One.
fn followed(now: &Song, sent: &Song, new: &Song) -> Option<Song> {
    let [mut now, sent, new] = [now, sent, new].map(|s| serde_json::to_value(s).unwrap_or_default());
    for (k, v) in now.as_object_mut()? {
        if *v == sent[k] {
            v.clone_from(&new[k]);
        }
    }
    serde_json::from_value(now).ok()
}

/// Une valeur changée dans la fenêtre, posée sur la fiche reçue.
fn merged<T: Serialize + DeserializeOwned>(base: &Value, new: impl FnOnce(T) -> T) -> Option<Value> {
    let old: T = serde_json::from_value(base.clone()).ok()?;
    let new = new(serde_json::from_value(base.clone()).ok()?);
    let mut out = base.clone();
    overlay(&mut out, &old, &new);
    Some(out)
}

impl App {
    /// Liaison pour les sons, à refaire quand le compte ou l'adresse change.
    pub fn link_sounds(&mut self, open: Opener) {
        let ctx = self.api.ctx().clone();
        remote::connect(open, move || ctx.request_repaint_after(std::time::Duration::from_millis(60)));
    }

    /// Nouvelle liaison. Avec le même RT One et le même compte, tout ce qui était en route reprendra ; ailleurs, les sons
    /// et les chemins d'avant ne valent plus rien.
    pub fn forget_sounds(&mut self) {
        let here = format!("{}|{}", self.cfg.address(), self.cfg.user.trim());
        let same = std::mem::replace(&mut self.linked_to, here.clone()) == here;
        let b = &mut self.br;
        let cut = std::mem::take(&mut b.sending);
        (b.upload_done, b.upload_total, b.upload_bytes) = Default::default();
        if same {
            b.failed.clear();
            b.resend.extend(cut);
            self.adding.relink();
            self.cue = Default::default();
            // Leur réponse ne viendra plus : elles reviennent à l'écran, avec leurs changements.
            let (gone, kept) = std::mem::take(&mut self.br.saving).into_iter().partition(|b: &Back| !b.refused);
            self.br.saving = kept;
            Vec::into_iter(gone).for_each(|b| self.sheet_refused(b));
            return;
        }
        (b.sent, b.received, b.dates, b.failed, b.resend) = Default::default();
        (b.save_after, b.sheet, b.saving, b.back) = Default::default();
        b.one.forget_waves();
        remote::forget();
        self.forget_adding();
    }

    /// Liaison reprise : les envois coupés repartent, et la sauvegarde qui les attendait suivra.
    pub fn resume_uploads(&mut self) {
        let names = std::mem::take(&mut self.br.resend);
        if names.is_empty() {
            return;
        }
        let mut list = self.br.leftover.clone();
        list.extend(self.pending_sounds().into_iter().map(|(p, k)| (p, k.to_string())));
        list.retain(|f| names.contains(&f.0));
        self.start_upload_explicit(list);
    }

    /// Donne aux fenêtres la base reçue de RT One.
    pub fn feed_bricks(&mut self) {
        let c = &self.cat;
        let paths = c.songs.iter().map(|s| (s.path.clone(), s.id.to_string())).chain(c.jingles.iter().map(|j| (j.path.clone(), format!("j{}", j.id))));
        self.api.know(paths);
        let lengths = c.songs.iter().map(|s| (s.path.clone(), s.file_duration)).chain(c.jingles.iter().map(|j| (j.path.clone(), j.file_duration)));
        // Remplacé dans RT One sous le même nom : l'ancienne forme d'onde ne vaut plus.
        let moved = remote::set_lengths(lengths);
        self.br.one.forget_wave(&moved);
        let db = &mut self.br.one.db;
        db.songs = c.songs.iter().map(song_of).collect();
        db.jingles = c.jingles.iter().map(jingle_of).collect();
        let kind = |k: &str| match k {
            "template" => PlaylistKind::Template,
            "archived" => PlaylistKind::Archived,
            "trashed" => PlaylistKind::Trashed,
            _ => PlaylistKind::Scheduled,
        };
        db.playlists = c.playlists.iter().map(|p| SavedPlaylist { id: p.id, title: p.title.clone(), kind: kind(&p.kind), ..Default::default() }).collect();
        let (m, st) = (&c.mix, &mut db.settings);
        (st.bg_volume, st.bg_fade, st.default_fade) = (m.bg_volume, m.bg_fade, m.default_fade);
        (st.gen_rating_min, st.gen_rating_max, st.hit_rotation_days) = (m.gen_rating_min, m.gen_rating_max, m.hit_rotation_days);
        (st.fade_curve, st.duck_curve) = (m.fade_curve, m.duck_curve);
        (st.normalize_enabled, st.normalize_lufs) = (m.lufs.is_some(), m.lufs.unwrap_or(st.normalize_lufs));
        (st.genres, st.languages) = (c.genres.clone(), c.languages.clone());
        // Ceux réglés ici depuis restent, RT One les apprendra avec la playlist.
        let mine = std::mem::replace(&mut db.bed_presets, c.bed_presets.clone());
        for (k, p) in mine {
            db.bed_presets.entry(k).or_insert(p);
        }
        self.br.one.recs = c.recorders.clone();
        self.br.one.lists = c.act.clone();
    }

    /// Une seule fiche du catalogue a changé : les fenêtres la prennent, sans refaire tout le reste.
    pub fn feed_one(&mut self, jingle: bool, id: u64) {
        self.cat_no += 1;
        let (c, db) = (&self.cat, &mut self.br.one.db);
        let (path, len, key) = if jingle {
            let Some(j) = c.jingles.iter().find(|j| j.id == id) else { return };
            db.jingles.iter_mut().filter(|x| x.id == id).for_each(|x| *x = jingle_of(j));
            (j.path.clone(), j.file_duration, format!("j{id}"))
        } else {
            let Some(s) = c.songs.iter().find(|s| s.id == id) else { return };
            match db.songs.iter_mut().find(|x| x.id == id) {
                Some(x) => *x = song_of(s),
                None => db.songs.push(song_of(s)),
            }
            (s.path.clone(), s.file_duration, id.to_string())
        };
        let moved = remote::set_lengths([(path.clone(), len)]);
        self.br.one.forget_wave(&moved);
        self.api.know_more([(path, key)]);
    }

    /// Met les fenêtres à jour de la playlist ouverte. À faire avant d'en ouvrir une.
    fn pull_rows(&mut self) {
        let (pos, moving) = self.air_position();
        let b = &mut self.br;
        if b.serial != self.ple.serial {
            b.serial = self.ple.serial;
            b.air = self.in_air;
            b.one.close_list_windows();
            b.rows = Rows::default();
            b.one.work_on_air(self.in_air);
            b.cur = None;
        }
        if self.in_air {
            // Une ligne qui passe à l'antenne garde son numéro : l'éditeur de mix la reconnaît.
            b.cur = self.air.current.as_ref().map(|v| {
                let uid = v["uid"].as_u64().unwrap_or(0);
                let known = b.cur.take().filter(|c| c.0 == uid).map(|c| c.2.uid);
                let id = known.or_else(|| b.rows.0.iter().find(|r| r.json["uid"] == v["uid"]).map(|r| r.item.uid)).unwrap_or_else(|| b.one.db.new_id());
                (uid, v.clone(), typed(v, id))
            });
            b.one.set_current(b.cur.as_ref().map(|c| c.2.clone()), pos, moving);
            let one = &mut b.one;
            one.set_bed(self.air.bed.as_ref().map(|v| typed(v, v["uid"].as_u64().unwrap_or(0))));
            one.set_block(self.live.snap.block);
        }
        b.one.can_list = self.ple.can_edit();
        b.one.can_sheet = self.connected && self.me.songs.edit;
        b.one.can_news = self.connected && self.me.news.is_some_and(|p| p.edit);
        *b.one.chosen() = self.ple.sel;
        let db = &mut b.one.db;
        if let Some(l) = b.rows.pull(self.ple.items(), || db.new_id()) {
            // Un fichier déplacé depuis : le son de la fiche fait l'affaire.
            let known = l.iter().filter_map(|i| Some((i.path.clone(), i.song_id.filter(|id| self.cat.songs.iter().any(|s| s.id == *id))?.to_string())));
            self.api.know_more(known);
            *b.one.list() = l;
        }
    }

    /// Reporte dans la playlist ce que les fenêtres ont changé.
    fn push_rows(&mut self) {
        // « Ajouter à la playlist », depuis une fiche.
        let added = std::mem::take(&mut self.br.one.added);
        let n = if self.ple.can_edit() { added.len() } else { 0 };
        let local_added = added.iter().any(|i| self.br.is_here(&i.path) || self.br.is_here(&i.carpet));
        if n > 0 && self.in_air {
            // La file continue après les lignes connues ici : RT One met lui-même celle-ci au bout.
            let new = added.iter().map(|i| serde_json::to_value(i).unwrap_or_default()).collect();
            self.send_air(new, true, None);
        } else if n > 0 {
            self.br.one.list().extend(added);
        }
        // Points de l'objet en cours, changés par l'éditeur de mix.
        if let (Some((_, v, was)), Some(now)) = (&self.br.cur, self.br.one.current()) {
            if was != now {
                let mut v = v.clone();
                overlay(&mut v, was, now);
                self.air_current_edited(v);
            }
        }
        self.br.cur = self.br.cur.take().filter(|_| self.in_air);
        let one = &mut self.br.one;
        if self.br.rows.same(one.list()) {
            return;
        }
        if !self.ple.can_edit() {
            *one.list() = self.br.rows.items();
            return;
        }
        let sel = if n > 0 && !self.in_air { Some(one.list().len() - 1) } else { *one.chosen() };
        let before = self.ple.items().len();
        if let Some(l) = self.br.rows.push(one.list()) {
            let grown = l.len() != before;
            self.ple.put_items(l);
            if let Some(i) = sel.filter(|_| grown) {
                self.ple.select(i..i + 1);
            }
        }
        if n > 0 && !self.in_air && local_added {
            self.br.one.status = t!("Ajouté à la playlist : cliquez sur « Envoyer les nouveaux fichiers » pour transférer vers RT One").into();
        }
        // À l'antenne, un son part tout de suite ; dans une playlist, seulement quand on le demande.
        if self.in_air {
            self.send_sounds();
        }
    }

    /// Les fenêtres de RT One, et ce qu'elles demandent.
    pub fn brick_windows(&mut self, ctx: &egui::Context) {
        let one = &self.br.one;
        // Une fenêtre ouverte garde sa liste ; les autres (fiches, enregistreur) suivent la vue.
        let air = if one.edits_list() || one.recording() { self.br.air } else { self.view == View::Live && self.air.ready };
        if air {
            self.on_air(|a| a.run_windows(ctx));
        } else {
            self.run_windows(ctx);
        }
    }

    fn run_windows(&mut self, ctx: &egui::Context) {
        if self.br.one.is_open() || self.br.one.recording() {
            self.pull_rows();
        }
        self.br.one.show(ctx);
        self.push_rows();
        for a in std::mem::take(&mut self.br.one.asks) {
            self.brick_ask(a);
        }
        if self.br.one.status != self.br.status {
            self.br.status = self.br.one.status.clone();
            if !self.br.status.is_empty() {
                self.say(self.br.status.clone());
            }
        }
        if self.br.one.w.props.is_none() {
            if let Some(b) = self.br.back.pop() {
                self.sheet_back(b);
            }
        }
        for (path, why) in remote::errors() {
            self.fail(format!("{} : {why}", file_name(&path)));
        }
        // Réglages de l'enregistreur, gardés pour la prochaine fois.
        let rec = crate::client::RecCfg::of(&self.br.one.db.settings);
        if rec != self.cfg.rec && !ctx.input(|i| i.pointer.any_down()) {
            // La page Cartes son suit, sauf si un autre choix y attend « Sauver ».
            if self.form.mic == self.cfg.rec.mic {
                self.form.mic = rec.mic.clone();
            }
            self.cfg.rec = rec;
            let _ = self.cfg.save();
        }
    }

    fn brick_ask(&mut self, a: Ask) {
        // Une voix enregistrée hors liaison n'est pas perdue : elle attend.
        if let Ask::NewsVoice { news, story, voice } = &a {
            return self.news_voice(*news, *story, voice);
        }
        let off = t!("RT One n'est pas joignable pour l'instant : réessayez une fois connecté");
        // Des points d'agenda attendent la liaison, eux aussi. Une fiche à sauver revient à l'écran, plus bas.
        if !self.connected && !matches!(a, Ask::NewsMarks { .. } | Ask::Save { .. }) {
            return self.fail(off);
        }
        match a {
            Ask::Sheet { id, jingle, play } => self.api.sheet(jingle, id, play),
            Ask::Save { song, jingle, rename } => {
                let base = match &self.br.sheet {
                    Some((j, id, v)) if (*j, *id) == (jingle, song.id) => v.clone(),
                    _ => return self.fail(t!("Fiche non enregistrée : rouvrez-la, puis recommencez")),
                };
                let mut s = song.clone();
                // Réexporté sous le même nom depuis son dernier envoi : il repart.
                self.br.pick_again(&s.path);
                if let Some(there) = self.br.sent.get(&s.path) {
                    s.path = there.clone();
                }
                let local = self.br.is_here(&s.path).then(|| s.path.clone());
                let sheet = if jingle {
                    merged::<Jingle>(&base, |old| Jingle {
                        title: s.title,
                        family: s.artist,
                        group: s.album,
                        path: s.path,
                        duration: s.duration,
                        marks: s.marks,
                        fade_out: s.fade_out,
                        enabled: s.enabled,
                        comment: s.comment,
                        lufs: s.lufs,
                        peak: s.peak,
                        points: s.points,
                        hours: s.hours,
                        days: s.days,
                        months: s.months,
                        ..old
                    })
                } else {
                    merged::<Song>(&base, |_| s)
                };
                let Some(sheet) = sheet else { return self.fail(t!("Fiche illisible : rien n'a été enregistré")) };
                if !self.connected {
                    self.sheet_refused(Back { jingle, song, base, sent: sheet, rename, refused: false });
                    return self.fail(off);
                }
                if let Some(l) = &local {
                    // Déjà en route avec la playlist : pas de second envoi du même fichier.
                    if !self.note_upload(l) {
                        self.sheet_refused(Back { jingle, song, base, sent: sheet, rename, refused: false });
                        return self.fail(t!("Fiche non enregistrée : son fichier est déjà en cours d'envoi. Sauvez-la de nouveau dans un instant."));
                    }
                }
                self.br.saving.retain(|b| (b.jingle, b.song.id) != (jingle, song.id));
                self.br.saving.push(Back { jingle, song: song.clone(), base: base.clone(), sent: sheet.clone(), rename, refused: false });
                self.api.save_sheet(jingle, song, sheet, base, (rename, false), local);
            }
            Ask::NewsMarks { at, path, marks, fade } => self.news_marks(at, path, marks, fade),
            Ask::NewsVoice { .. } => {}
            Ask::Marks { id, jingle, marks, fade } => self.api.save_marks(if jingle { "jingles" } else { "songs" }, id, marks.into(), fade),
        }
    }

    /// Fiche refusée. Rien n'est à refaire : elle reste à l'écran, y revient, ou attend que l'autre se ferme.
    pub fn sheet_refused(&mut self, b: Back) {
        match self.br.one.w.props.as_mut() {
            None => self.sheet_back(b),
            Some(ps) if !ps.bare() && (ps.is_jingle, ps.song.id) == (b.jingle, b.song.id) => {
                (ps.rename, ps.dirty) = (ps.rename | b.rename, true);
                self.br.saving.push(Back { refused: true, ..b });
            }
            Some(_) => self.br.back.push(b),
        }
    }

    /// Changée des deux côtés : la version d'ici remplace l'autre.
    pub fn sheet_force(&mut self, mut b: Back) {
        // Son fichier est déjà arrivé avec le premier essai.
        if let Some(there) = b.sent["path"].as_str().and_then(|p| self.br.sent.get(p)) {
            b.sent["path"] = json!(there);
        }
        let (jingle, song, sheet, base, rename) = (b.jingle, b.song.clone(), b.sent.clone(), b.base.clone(), b.rename);
        self.br.saving.push(b);
        self.api.save_sheet(jingle, song, sheet, base, (rename, true), None);
    }

    /// Ou celle de RT One, à la place de la nôtre si elle est encore à l'écran.
    pub fn sheet_theirs(&mut self, b: Back, theirs: Value) {
        let id = b.song.id;
        if self.br.one.w.props.as_ref().is_some_and(|p| !p.bare() && (p.is_jingle, p.song.id) == (b.jingle, id)) {
            self.sheet_received(b.jingle, id, false, Ok(theirs));
        }
        self.sync();
    }

    fn sheet_back(&mut self, b: Back) {
        let mut ps = PropsState::new(b.song);
        (ps.is_jingle, ps.rename, ps.dirty) = (b.jingle, b.rename, true);
        ps.jingle_volume = b.base["volume"].as_u64().map_or(100, |v| v.min(255) as u8);
        self.br.sheet = Some((b.jingle, ps.song.id, b.base));
        self.br.one.show_sheet(ps, false);
    }

    // ------------------------------------------------------------ réponses de RT One
    pub fn sheet_received(&mut self, jingle: bool, id: u64, play: bool, res: Res<Value>) {
        let v = match res {
            Ok(v) => v,
            Err(e) => return self.fail(tf!("Fiche non reçue : {}", e.msg)),
        };
        let bad = t!("Fiche illisible : RT One et RT Link ne sont pas de la même version");
        let ps = if jingle {
            serde_json::from_value::<Jingle>(v.clone()).map(|j| PropsState::new_jingle(&j))
        } else {
            serde_json::from_value::<Song>(v.clone()).map(PropsState::new)
        };
        let Ok(ps) = ps else { return self.fail(bad) };
        let moved = remote::set_lengths([(ps.song.path.clone(), ps.song.duration)]);
        self.br.one.forget_wave(&moved);
        // « Suivant » juste après « Sauver » : si l'enregistrement a été refusé, l'ancienne fiche revient ensuite.
        let left = self.br.one.w.props.as_ref().filter(|p| !p.bare() && (p.is_jingle, p.song.id) != (jingle, id)).map(|p| (p.is_jingle, p.song.id));
        if let Some(i) = self.br.saving.iter().position(|b| b.refused && Some((b.jingle, b.song.id)) == left) {
            let b = self.br.saving.remove(i);
            self.br.back.push(b);
        }
        self.br.sheet = Some((jingle, id, v));
        self.br.one.show_sheet(ps, play);
        self.say(t!("Prêt"));
    }

    /// `local` : fichier de ce PC envoyé avec la fiche, et son chemin dans RT One s'il est arrivé.
    pub fn sheet_saved(&mut self, jingle: bool, song: Song, local: Option<(String, Option<String>)>, res: Res<Value>) {
        let id = song.id;
        if let Some((l, there)) = local {
            match there {
                Some(t) => self.sound_arrived(&l, &t),
                None => {
                    self.br.sending.remove(&l);
                    self.br.failed.insert(l);
                    self.uploads_over();
                }
            }
        }
        let open_here = |ps: &PropsState| !ps.bare() && (ps.is_jingle, ps.song.id) == (jingle, id);
        let sent = self.br.saving.iter().position(|b| (b.jingle, b.song.id) == (jingle, id)).map(|i| self.br.saving.remove(i));
        match res {
            Ok(v) => {
                note_sheet(std::rc::Rc::make_mut(&mut self.cat), jingle, id, &v);
                self.feed_one(jingle, id);
                if let Some(ps) = self.br.one.w.props.as_mut().filter(|p| open_here(p)) {
                    // Ce qui a été changé au studio entre-temps arrive avec la réponse ; ce qui est touché ici depuis reste.
                    let new = if jingle { serde_json::from_value::<Jingle>(v.clone()).map(|j| PropsState::new_jingle(&j).song) } else { serde_json::from_value(v.clone()) };
                    if let Some(s) = new.ok().and_then(|n| followed(&ps.song, &song, &n)) {
                        ps.song = s;
                    }
                }
                if self.br.sheet.as_ref().is_some_and(|(j, i, _)| (*j, *i) == (jingle, id)) {
                    self.br.sheet = Some((jingle, id, v));
                }
                self.say(tf!("Fiche de « {} » enregistrée dans RT One", if jingle { song.title } else { song.display() }));
            }
            Err(e) => {
                match (sent, e.sheet, &self.confirm) {
                    (Some(b), Some(theirs), None) if e.code == 409 => {
                        self.confirm = Some(Confirm::Sheet(Box::new(b), theirs));
                        return;
                    }
                    (Some(b), ..) => self.sheet_refused(b),
                    _ => {}
                }
                let name = if jingle { song.title } else { song.display() };
                self.fail(tf!("Fiche de « {name} » non enregistrée : {}", e.msg));
            }
        }
    }

    pub fn sound_sent(&mut self, local: String, res: Res<UploadReply>) {
        match res {
            Ok(u) => {
                let there = item::text(&u.item, "path").to_string();
                self.sound_arrived(&local, &there);
                if self.br.sending.is_empty() {
                    self.say(tf!("{} fichier(s) envoyé(s) à RT One", self.br.upload_done));
                } else {
                    self.say(tf!("{} envoyé à RT One", u.filename));
                }
                self.save_if_ready();
            }
            Err(e) => {
                self.br.sending.remove(&local);
                self.uploads_over();
                self.fail(tf!("{} n'a pas pu être envoyé à RT One : {} {}", file_name(&local), e.msg, if self.air.ple.uses(&local) { t!("« Réessayer », dans Direct.") } else { t!("« Envoyer les nouveaux fichiers » réessaie.") }));
                self.br.failed.insert(local);
                self.br.save_after = None;
            }
        }
    }

    fn sound_arrived(&mut self, local: &str, there: &str) {
        let b = &mut self.br;
        b.upload_done += b.sending.remove(local) as usize;
        b.leftover.retain(|(p, _)| p != local);
        b.sent.insert(local.into(), there.into());
        b.received.insert(there.into());
        remote::alias(there, local);
        self.ple.swap_sound(local, there);
        self.air.ple.swap_sound(local, there);
        swap_sound(&mut self.air.tail, local, there);
        // Les mêmes lignes dans les fenêtres : elles gardent leur numéro, donc restent ouvertes.
        for r in &mut b.rows.0 {
            swap_sound(std::slice::from_mut(&mut r.json), local, there);
            r.item = typed(&r.json, r.item.uid);
        }
        *b.one.list() = b.rows.items();
        if b.one.db.settings.voice_carpet == local {
            b.one.db.settings.voice_carpet = there.into();
        }
    }

    /// Tient à jour le rappel sur le disque : il doit survivre à un plantage.
    pub fn note_unsent(&mut self) {
        let mut here = self.pending_sounds();
        // Déjà parti pendant cette session : pas de second envoi.
        let gone: Vec<(String, String)> = here.iter().filter_map(|(p, _)| Some((p.clone(), self.br.sent.get(p)?.clone()))).collect();
        if !gone.is_empty() {
            gone.iter().for_each(|(p, there)| self.sound_arrived(p, there));
            here = self.pending_sounds();
        }
        let mut now = self.br.leftover.clone();
        // Une playlist en train d'être reprise n'est pas encore ouverte : ses sons comptent déjà.
        for (p, k) in here.into_iter().map(|(p, k)| (p, k.to_string())).chain(self.keep.coming()) {
            if now.iter().all(|(q, _)| *q != p) {
                now.push((p, k));
            }
        }
        if now != self.br.noted {
            save_pending_uploads(&now);
            self.br.noted = now;
        }
    }

    /// Compte un fichier de plus dans la barre d'envoi. Faux s'il est déjà en route.
    fn note_upload(&mut self, path: &str) -> bool {
        let b = &mut self.br;
        if b.sending.is_empty() {
            (b.upload_done, b.upload_total, b.upload_bytes) = Default::default();
            self.api.count_again();
        }
        if !b.sending.insert(path.into()) {
            return false;
        }
        b.dates.insert(path.into(), changed_at(path));
        b.upload_total += 1;
        b.upload_bytes += std::fs::metadata(path).map_or(0, |m| m.len());
        true
    }

    /// Après un échec : ce qui était compté est à refaire.
    fn uploads_over(&mut self) {
        let b = &mut self.br;
        if b.sending.is_empty() && b.upload_done == 0 {
            (b.upload_total, b.upload_bytes) = Default::default();
        }
    }

    /// Avancement de l'envoi, de 0 à 1.
    pub fn upload_part(&self) -> f32 {
        (self.api.gone() as f32 / self.br.upload_bytes.max(1) as f32).clamp(0.0, 1.0)
    }

    /// Lance l'envoi d'une liste explicite de fichiers `(chemin, type)` (ex. reprise après fermeture).
    pub fn start_upload_explicit(&mut self, list: Vec<(String, String)>) {
        self.br.failed.clear();
        let mut started = 0usize;
        for (p, kind) in list {
            if !std::path::Path::new(&p).is_file() || self.br.sent.contains_key(&p) || !self.note_upload(&p) {
                continue;
            }
            let kind_static: &'static str = match kind.as_str() {
                "VoiceIntro" => "VoiceIntro",
                "VoiceOutro" => "VoiceOutro",
                "Song" => "Song",
                "Spot" => "Spot",
                "Jingle" => "Jingle",
                "File" => "File",
                "Bed" => "Bed",
                "Overlay" => "Overlay",
                _ => "VoiceTrack",
            };
            self.api.send_local(p, kind_static);
            started += 1;
        }
        if started > 0 {
            self.say(tf!("Envoi de {started} fichier(s) vers RT One..."));
        }
    }

    // ------------------------------------------------------------ envoi des sons
    /// Fichiers locaux de la playlist ouverte pas encore envoyés à RT One.
    pub fn pending_sounds(&self) -> Vec<(String, &'static str)> {
        let mut left: Vec<(String, &'static str)> = vec![];
        // À l'antenne, celles qui attendent leur fichier pour partir au bout de la file comptent aussi.
        let tail: &[Value] = if self.in_air { &self.air.tail } else { &[] };
        for it in self.ple.items().iter().chain(tail) {
            for key in ["path", "carpet"] {
                let p = item::text(it, key);
                if left.iter().all(|(l, _)| l != p) && self.br.is_here(p) {
                    let kind = match item::kind(it) {
                        _ if key == "carpet" => "Bed",
                        "VoiceIntro" => "VoiceIntro",
                        "VoiceOutro" => "VoiceOutro",
                        "Song" => "Song",
                        "Spot" => "Spot",
                        "Jingle" => "Jingle",
                        "File" => "File",
                        "Bed" => "Bed",
                        "Overlay" => "Overlay",
                        _ => "VoiceTrack",
                    };
                    left.push((p.into(), kind));
                }
            }
        }
        left
    }

    /// `None` : un son de RT One.
    pub fn sound_state(&self, path: &str) -> Option<SoundState> {
        if !self.br.is_here(path) {
            return self.br.received.contains(path).then_some(SoundState::Received);
        }
        Some(match self.api.part(path) {
            _ if self.br.failed.contains(path) => SoundState::Failed,
            Some(p) if p < 1.0 => SoundState::Going(p),
            Some(_) => SoundState::Checking,
            None if self.in_air || self.br.sending.contains(path) => SoundState::Waiting,
            None => SoundState::Here,
        })
    }

    pub fn sending_count(&self) -> usize {
        self.br.sending.len()
    }

    /// Parmi ceux-là, ceux dont l'envoi n'est pas demandé.
    pub fn unsent(&self) -> Vec<String> {
        self.pending_sounds().into_iter().map(|p| p.0).filter(|p| !self.br.sending.contains(p) && !self.br.sent.contains_key(p)).collect()
    }

    /// Lance l'envoi manuel de tous les fichiers locaux en attente dans la playlist ouverte.
    pub fn start_upload_batch(&mut self) {
        self.br.failed.clear();
        self.send_sounds();
    }

    /// Envoie les sons de ce PC que la playlist utilise. Vrai s'il en reste en route.
    pub fn send_sounds(&mut self) -> bool {
        let left = self.pending_sounds();
        let mut wait = false;
        for (p, kind) in left {
            if let Some(there) = self.br.sent.get(&p).cloned() {
                self.sound_arrived(&p, &there);
                continue;
            }
            wait = true;
            if self.connected && !self.br.failed.contains(&p) && self.note_upload(&p) {
                self.say(tf!("Envoi de {} à RT One...", file_name(&p)));
                self.api.send_local(p, kind);
            }
        }
        wait
    }

    /// Avant de sauver : vrai si des sons sont encore en route, la sauvegarde se fera à leur arrivée.
    pub fn wait_sounds(&mut self) -> bool {
        self.br.failed.clear();
        let wait = self.send_sounds();
        self.br.save_after = wait.then_some(self.ple.serial);
        wait
    }

    fn save_if_ready(&mut self) {
        if self.br.save_after != Some(self.ple.serial) {
            return;
        }
        if self.pending_sounds().is_empty() {
            self.br.save_after = None;
            self.save_checked();
        } else if self.br.sending.is_empty() {
            self.br.save_after = None;
            self.say(t!("D'autres fichiers ont été ajoutés : la playlist n'est pas encore sauvée"));
        }
    }

    // ------------------------------------------------------------ ouverture des fenêtres
    /// Fiche d'une chanson ou d'un jingle ; `play` lance aussitôt l'écoute.
    pub fn open_sheet(&mut self, jingle: bool, id: u64, play: bool) {
        self.open_sheet_in(jingle, id, play, vec![]);
    }

    /// La même, depuis une liste : « précédent » et « suivant » restent parmi `shown`, les lignes affichées.
    pub fn open_sheet_in(&mut self, jingle: bool, id: u64, play: bool, shown: Vec<u64>) {
        self.br.one.nav = (jingle, shown);
        self.say(t!("Ouverture de la fiche..."));
        self.brick_ask(Ask::Sheet { id, jingle, play });
    }

    /// « Propriétés » ou « Pré-écoute » d'une ligne de la playlist ouverte.
    pub fn open_line(&mut self, at: usize, play: bool) {
        self.pull_rows();
        let Some(it) = self.br.one.list().get(at).cloned() else { return };
        let path = it.path.as_str();
        if let Some(id) = it.song_id.filter(|id| self.cat.songs.iter().any(|s| s.id == *id)) {
            return self.open_sheet(false, id, play);
        }
        if let Some(id) = self.cat.jingles.iter().find(|j| it.kind == ItemKind::Jingle && !path.is_empty() && j.path.eq_ignore_ascii_case(path)).map(|j| j.id) {
            return self.open_sheet(true, id, play);
        }
        let one = &mut self.br.one;
        match it.kind {
            k if k.is_voice() && one.can_list => {
                one.open_voice(at, !self.in_air, true);
                if play {
                    one.play_voice();
                }
            }
            // Pas de fiche dans RT One (fond sonore, superposition, fichier) : la même fenêtre, avec le son et ses points.
            _ if !path.is_empty() => {
                let mut ps = line_sheet(&it);
                ps.line = (!it.kind.is_voice()).then_some(it.uid);
                one.show_sheet(ps, play);
            }
            _ if one.can_list && !play => one.w.item_props = Some(it.uid),
            _ => self.fail(t!("Cette ligne n'a pas de fichier son")),
        }
    }

    /// Écoute et points d'un son d'agenda.
    pub fn open_news_sound(&mut self, at: rt_bricks::app::NewsPlace, it: &PlaylistItem, play: bool) {
        let mut ps = line_sheet(it);
        ps.news = Some(at);
        self.br.one.show_sheet(ps, play);
    }

    pub fn open_mix(&mut self, at: usize) {
        self.pull_rows();
        self.br.one.open_mix_editor_in(at, !self.in_air);
    }
    pub fn open_voice(&mut self, at: usize, edit: bool) {
        self.pull_rows();
        self.br.one.open_voice(at, !self.in_air, edit);
    }
    /// Enregistreur entre les deux objets qui entourent `at`.
    pub fn open_rec_mix(&mut self, at: usize) {
        self.pull_rows();
        self.br.one.open_rec_mix(at, !self.in_air);
    }
    /// Actions d'une ligne, ou nouvelle action à la place `at`.
    pub fn open_action(&mut self, at: usize, new: bool) {
        self.pull_rows();
        if new {
            self.br.one.new_action(at, !self.in_air);
        } else {
            self.br.one.open_actions(at, !self.in_air);
        }
    }
    pub fn toggle_recorder(&mut self) {
        self.br.one.w.recorder = !self.br.one.w.recorder;
    }
}

/// Fiche de passage d'une ligne sans fiche dans la base : ses points se sauvent dans la ligne.
fn line_sheet(it: &PlaylistItem) -> PropsState {
    PropsState::new_jingle(&Jingle {
        id: OWN_IDS,
        title: it.title.clone(),
        group: it.note.clone(),
        path: it.path.clone(),
        duration: remote::known_length(&it.path).unwrap_or(it.marks.end),
        marks: it.marks.clone(),
        fade_out: it.fade_out,
        lufs: it.lufs,
        peak: it.peak,
        points: it.points,
        volume: it.volume,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(uid: u64, title: &str) -> Value {
        json!({ "uid": uid, "kind": "Song", "title": title, "path": format!("C:/{title}.mp3"), "lufs": -9.3, "futur": [1, 2],
                "marks": { "start": 0.0, "intro": 4.0, "refrain_in": 0.0, "refrain_out": 0.0, "outro": 0.0, "end": 100.0 } })
    }
    fn uids(r: &Rows) -> Vec<u64> {
        r.0.iter().map(|r| r.item.uid).collect()
    }
    fn pull(r: &mut Rows, l: &[Value], n: &mut u64) -> Option<Vec<PlaylistItem>> {
        r.pull(l, || {
            *n += 1;
            *n
        })
    }

    #[test]
    fn seuls_les_champs_changes_repartent() {
        let (mut r, mut n) = (Rows::default(), 100);
        let l = [line(1, "a"), json!({ "uid": 2, "kind": "Hologramme", "title": "?" }), line(3, "b")];
        let mut items = pull(&mut r, &l, &mut n).unwrap();
        assert!(pull(&mut r, &l, &mut n).is_none() && r.push(&items).is_none());
        items[2].marks.intro = 7.5;
        items.swap(0, 2);
        items.push(PlaylistItem { uid: 900, title: "neuf".into(), ..Default::default() });
        let out = r.push(&items).unwrap();
        // Le reste, champs inconnus et nombres compris, est rendu à l'identique.
        let mut b = line(3, "b");
        b["marks"]["intro"] = json!(7.5);
        b["marks"]["fade_in"] = json!(0.0);
        assert_eq!((&out[0], &out[1], &out[2]), (&b, &l[1], &l[0]));
        assert_eq!((out[3]["uid"].clone(), out[3]["title"].as_str()), (json!(0), Some("neuf")));
        assert!(pull(&mut r, &out, &mut n).is_none());
    }

    #[test]
    fn une_ligne_garde_son_numero() {
        let (mut r, mut n) = (Rows::default(), 0);
        let mut l = vec![line(0, "a"), line(0, "a"), line(0, "b")];
        pull(&mut r, &l, &mut n);
        assert_eq!(uids(&r), [1, 2, 3]);
        // Sauvée : RT One a numéroté les lignes et complété l'une d'elles.
        for (i, v) in l.iter_mut().enumerate() {
            v["uid"] = json!(50 + i);
        }
        l[2]["points"] = json!("Done");
        pull(&mut r, &l, &mut n);
        assert_eq!(uids(&r), [1, 2, 3]);
        // Déplacée, puis une autre insérée devant.
        l.swap(0, 2);
        l.insert(0, line(0, "c"));
        pull(&mut r, &l, &mut n);
        assert_eq!(uids(&r), [4, 3, 2, 1]);
    }

    #[test]
    fn fiche_modifiee_sans_perte() {
        let mut base = serde_json::to_value(Song { id: 4, title: "Été".into(), lufs: Some(-9.3), ..Default::default() }).unwrap();
        (base["lufs"], base["futur"]) = (json!(-9.3), json!("gardé"));
        let out = merged::<Song>(&base, |s| Song { title: "Hiver".into(), ..s }).unwrap();
        base["title"] = json!("Hiver");
        assert_eq!(out, base);
    }

    /// « Suivant » juste après « Sauver » : la fiche refusée n'est pas perdue.
    #[test]
    fn fiche_refusee_revient() {
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-fiche"));
        let ctx = egui::Context::default();
        rt_bricks::theme::install(&ctx);
        let mut a = App::new(ctx.clone(), crate::app::Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        a.connected = true;
        let sheet = |id: u64, vol: u8| serde_json::to_value(Jingle { id, title: format!("J{id}"), volume: vol, ..Default::default() }).unwrap();
        a.sheet_received(true, 1, false, Ok(sheet(1, 60)));
        assert_eq!(a.br.one.w.props.as_ref().unwrap().jingle_volume, 60);
        let mut song = a.br.one.w.props.as_ref().unwrap().song.clone();
        song.title = "Changé".into();
        a.brick_ask(Ask::Save { song: song.clone(), jingle: true, rename: false });
        // Le volume réglé dans RT One reste.
        let sent = merged::<Jingle>(&sheet(1, 60), |old| Jingle { title: song.title.clone(), ..old }).unwrap();
        assert_eq!(sent["volume"], 60);
        a.sheet_received(true, 2, false, Ok(sheet(2, 100)));
        let no = || crate::client::ApiErr { msg: "x".into(), ..Default::default() };
        a.sheet_saved(true, song.clone(), None, Err(no()));
        assert_eq!(a.br.one.w.props.as_ref().unwrap().song.id, 2, "celle qui est ouverte reste");
        a.br.one.w.props = None;
        a.run_windows(&ctx);
        let back = &a.br.one.w.props.as_ref().unwrap().song;
        assert_eq!((back.id, back.title.as_str(), a.br.sheet.as_ref().unwrap().1), (1, "Changé", 1));
        // Refusée avant l'arrivée de la suivante : pareil.
        a.brick_ask(Ask::Save { song: song.clone(), jingle: true, rename: false });
        a.sheet_saved(true, song, None, Err(no()));
        a.sheet_received(true, 2, false, Ok(sheet(2, 100)));
        a.br.one.w.props = None;
        a.run_windows(&ctx);
        assert_eq!(a.br.one.w.props.as_ref().unwrap().song.id, 1);
        // Changée aussi au studio, au même endroit : la question se pose, et « ma version » repart.
        let song = a.br.one.w.props.as_ref().unwrap().song.clone();
        let ask = |a: &mut App| {
            a.brick_ask(Ask::Save { song: song.clone(), jingle: true, rename: false });
            a.sheet_saved(true, song.clone(), None, Err(crate::client::ApiErr { code: 409, msg: "x".into(), sheet: Some(sheet(1, 30)), ..Default::default() }));
            let Some(Confirm::Sheet(b, theirs)) = a.confirm.take() else { panic!("question") };
            (*b, theirs)
        };
        let (b, _) = ask(&mut a);
        a.sheet_force(b);
        assert_eq!(a.br.saving.len(), 1);
        // Enregistrée : ce que le studio a changé ailleurs dans la fiche arrive à l'écran.
        let mut v = sheet(1, 60);
        (v["title"], v["comment"]) = (json!("Changé"), json!("du studio"));
        a.sheet_saved(true, song.clone(), None, Ok(v));
        let ps = a.br.one.w.props.as_ref().unwrap();
        assert!(a.br.saving.is_empty() && ps.song.title == "Changé" && ps.song.comment == "du studio");
        let (b, theirs) = ask(&mut a);
        a.sheet_theirs(b, theirs);
        let ps = a.br.one.w.props.as_ref().unwrap();
        assert_eq!((ps.song.title.as_str(), ps.jingle_volume), ("J1", 30));
    }

    /// « Se reconnecter » au même RT One : l'envoi coupé et la sauvegarde qui l'attendait reprennent. Ailleurs, rien ne suit.
    #[test]
    fn reprise_apres_reconnexion() {
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-fiche"));
        let mut a = App::new(egui::Context::default(), crate::app::Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        a.forget_sounds();
        let file = std::env::temp_dir().join("rtlink-reprise.wav");
        std::fs::write(&file, b"x").unwrap();
        let p = file.to_string_lossy().to_string();
        remote::add_local(&p);
        a.connected = true;
        a.ple.new_list("Scheduled");
        a.ple.insert(0, vec![json!({ "kind": "File", "title": "x", "path": p, "marks": { "end": 1.0 } })]);
        a.ple.edit.as_mut().unwrap()["title"] = json!("T");
        a.save_playlist();
        a.confirm = None;
        a.save_now();
        assert!(a.br.sending.contains(&p) && a.br.save_after.is_some());
        a.forget_sounds();
        assert!(a.br.sending.is_empty() && a.br.save_after.is_some());
        a.resume_uploads();
        assert!(a.br.sending.contains(&p) && a.br.upload_total == 1);
        a.cfg.host = "10.9.8.7".into();
        a.forget_sounds();
        a.resume_uploads();
        assert!(a.br.sending.is_empty() && a.br.save_after.is_none());
        let _ = std::fs::remove_file(file);
    }

    /// Pour la fin d'une file plus longue que ce qui est montré, un fichier de ce PC attend à part.
    #[test]
    fn fin_de_file_avec_un_fichier_d_ici() {
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-fiche"));
        let mut a = App::new(egui::Context::default(), crate::app::Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        (a.air.ready, a.air.total, a.air.ple.perm) = (true, 80, Perm::ALL);
        a.on_air(|a| a.ple.new_list("Scheduled"));
        let here = "C:/voix-fin-de-file.wav";
        remote::add_local(here);
        a.send_air(vec![json!({ "kind": "Song", "title": "A", "path": "D:/a.mp3", "carpet": here })], true, None);
        assert!(a.air.tail.len() == 1 && a.on_air(|a| a.ple.items().len()) == 0 && a.air_waiting() == 1);
        assert!(a.on_air(|a| a.pending_sounds()).iter().any(|p| p == &(here.to_string(), "Bed")));
        a.sound_arrived(here, "E:/tapis.wav");
        assert!(a.air.tail[0]["carpet"] == "E:/tapis.wav" && a.air_waiting() == 0);
    }

    #[test]
    fn son_envoye_change_de_chemin() {
        let mut l = [json!({ "path": "C:/ici/voix.wav", "title": "voix.wav", "carpet": "C:/ici/t.mp3" }), json!({ "path": "C:/ici/voix.wav", "title": "Lancement" })];
        swap_sound(&mut l, "C:/ici/voix.wav", r"D:\La-bas\voix (2).wav");
        assert_eq!((l[0]["title"].as_str(), l[1]["title"].as_str()), (Some("voix (2).wav"), Some("Lancement")));
        assert!(l[1]["path"] == r"D:\La-bas\voix (2).wav" && l[0]["carpet"] == "C:/ici/t.mp3");
    }

    /// Une voix de ce PC insérée, envoyée et sauvée ; puis une fiche ouverte, modifiée et relue.
    /// Serveur : dans mbstudio/app, `cargo test serveur_demo -- --ignored`.
    #[test]
    #[ignore = "demande le serveur de démonstration de RT One"]
    fn fenetres_et_serveur() {
        let dir = std::env::temp_dir().join("rtlink-fenetres");
        std::fs::create_dir_all(dir.join("RT Link")).unwrap();
        std::env::set_var("APPDATA", &dir);
        // Un essai arrêté en route laisse, comme prévu, de quoi reprendre.
        for f in ["brouillon.json", "pending_uploads.json"] {
            let _ = std::fs::remove_file(dir.join("RT Link").join(f));
        }
        std::fs::write(dir.join("RT Link/config.json"), r#"{"host":"127.0.0.1","port":39420,"token":"essai","user":"Patron"}"#).unwrap();
        let ctx = egui::Context::default();
        rt_bricks::theme::install(&ctx);
        // Avec un chemin de capture, rien ne passe par la carte son.
        let mut a = App::new(ctx.clone(), crate::app::Shot { path: Some(String::new()), ..Default::default() });
        fn until(a: &mut App, ctx: &egui::Context, what: &str, ok: impl Fn(&App) -> bool) {
            let t = std::time::Instant::now();
            while !ok(a) {
                assert!(t.elapsed().as_secs() < 30, "{what} : {}", a.msg);
                a.tick();
                let _ = ctx.run(Default::default(), |ctx| {
                    ctx.set_embed_viewports(true);
                    a.brick_windows(ctx)
                });
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        until(&mut a, &ctx, "catalogue", |a| !a.cat.songs.is_empty() && a.ple.edit.is_some());

        a.ple.new_list("Scheduled");
        let songs: Vec<Value> = a.cat.songs[..2].iter().map(item::song).collect();
        a.ple.insert(0, songs);
        let wav = dir.join("Ma voix été.wav").to_string_lossy().to_string();
        let mut w = hound::WavWriter::create(&wav, hound::WavSpec { channels: 1, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int }).unwrap();
        (0..44100).for_each(|i| w.write_sample(((i as f32 * 0.06).sin() * 9000.0) as i16).unwrap());
        w.finalize().unwrap();
        remote::add_local(&wav);
        a.open_mix(0);
        assert!(a.br.one.w.mix_editor.is_some());
        let uid = a.br.one.db.new_id();
        let voice = PlaylistItem { uid, kind: ItemKind::VoiceTrack, title: "Ma voix été.wav".into(), path: wav.clone(), marks: rt_bricks::model::Marks { end: 1.0, ..Default::default() }, ..Default::default() };
        a.br.one.w.ple.edit.items.insert(1, voice);
        a.push_rows();
        assert_eq!((a.ple.items().len(), item::text(&a.ple.items()[1], "path")), (3, wav.as_str()));
        // Rien ne part tout seul, et le rappel est sur le disque.
        let noted = || load_pending_uploads().into_iter().map(|p| p.0).collect::<Vec<_>>();
        a.tick();
        assert!(a.br.sending.is_empty() && noted() == [wav.clone()]);
        // Un fichier choisi par erreur, puis retiré : jamais envoyé, et plus rappelé.
        let wrong = dir.join("Erreur.wav").to_string_lossy().to_string();
        std::fs::copy(&wav, &wrong).unwrap();
        a.send_file(std::path::Path::new(&wrong), "File", 1);
        a.tick();
        assert!((item::text(&a.ple.items()[1], "path"), item::length(&a.ple.items()[1])) == (wrong.as_str(), 1.0) && a.br.sending.is_empty());
        assert_eq!((noted().len(), a.unsent().len()), (2, 2));
        let mut l = a.ple.items().to_vec();
        l.remove(1);
        a.ple.put_items(l);
        a.tick();
        assert_eq!(noted(), [wav.clone()]);
        // Après un plantage, le programme relancé repropose la playlist et le fichier.
        let draft = || crate::draft::load();
        a.keep_draft();
        assert!(draft().is_some_and(|d| d.playlist["items"].as_array().unwrap().len() == 3 && d.files.len() == 1));
        let shot = || crate::app::Shot { path: Some(String::new()), ..Default::default() };
        let mut b = App::new(ctx.clone(), shot());
        until(&mut b, &ctx, "rappel", |b| matches!(b.confirm, Some(crate::app::Confirm::Resume { list: true, files: true })));
        assert!(noted() == [wav.clone()] && draft().is_some());
        b.confirm = None;
        // « Plus tard » : mise de côté, elle revient au démarrage suivant ou avec sa radio.
        b.resume_later();
        assert!(draft().is_none() && b.keep.old.is_none() && crate::draft::waiting_sounds() == [std::path::PathBuf::from(&wav)]);
        b.ask_resume();
        assert!(matches!(b.confirm.take(), Some(crate::app::Confirm::Resume { list: true, files: true })) && draft().is_some() && crate::draft::waiting_sounds().is_empty());
        b.resume(true, true);
        assert_eq!((b.br.upload_total, b.br.upload_bytes), (1, std::fs::metadata(&wav).unwrap().len()));
        assert!(b.ple.dirty() && b.ple.id().is_none() && b.ple.items().len() == 3);
        until(&mut b, &ctx, "envoi du rappel", |b| b.sending_count() == 0 && b.br.upload_done == 1);
        assert_eq!(b.upload_part(), 1.0);
        b.tick();
        assert!(noted().is_empty() && item::text(&b.ple.items()[1], "path") != wav);
        // Remis dans une playlist : RT One l'a déjà.
        b.ple.new_list("Scheduled");
        b.send_file(std::path::Path::new(&wav), "File", 0);
        b.tick();
        assert!(item::text(&b.ple.items()[0], "path") != wav && b.pending_sounds().is_empty() && b.br.sending.is_empty());
        drop(b);
        // Sauver demande d'abord, puis attend la voix et part tout seul.
        a.save_playlist();
        assert!(a.br.sending.is_empty() && matches!(a.confirm.take(), Some(crate::app::Confirm::SendAndSave(l)) if l.len() == 1));
        a.save_now();
        assert!(a.br.save_after.is_some() && a.ple.id().is_none());
        until(&mut a, &ctx, "sauvegarde", |a| a.ple.id().is_some() && !a.ple.dirty());
        let there = item::text(&a.ple.items()[1], "path").to_string();
        assert!(there != wav && there.contains("Ma voix") && item::text(&a.ple.items()[1], "title").contains("Ma voix"), "{there}");
        assert!(a.br.one.w.mix_editor.is_some() && a.br.one.w.ple.edit.items[1].uid == uid);
        assert!(!a.send_sounds() && noted().is_empty());
        a.tick();
        assert!(draft().is_none());
        let id = a.ple.id().unwrap();
        // Playlist déjà dans RT One : ses changements reviennent sur la version de là-bas.
        a.ple.edit.as_mut().unwrap()["title"] = json!("Titre pas sauvé");
        a.keep_draft();
        let mut c = App::new(ctx.clone(), shot());
        until(&mut c, &ctx, "rappel de la playlist", |c| matches!(c.confirm, Some(crate::app::Confirm::Resume { list: true, files: false })));
        c.confirm = None;
        c.resume(true, false);
        until(&mut c, &ctx, "reprise", |c| c.ple.id() == Some(id) && c.ple.dirty());
        assert_eq!((item::text(c.ple.edit.as_ref().unwrap(), "title"), c.ple.items().len(), c.ple.held.is_none()), ("Titre pas sauvé", 3, true));
        c.save_playlist();
        until(&mut c, &ctx, "sauvegarde après reprise", |c| !c.ple.dirty());
        c.tick();
        assert!(draft().is_none());
        drop(c);
        a.close_playlist();
        a.run(crate::app::Next::Open(id));
        until(&mut a, &ctx, "réouverture", |a| a.ple.id() == Some(id));
        a.open_mix(0);

        let song = a.cat.songs[0].id;
        a.open_sheet(false, song, false);
        until(&mut a, &ctx, "fiche", |a| a.br.one.w.props.is_some());
        let ps = a.br.one.w.props.as_mut().unwrap();
        (ps.song.title, ps.song.marks.intro) = ("Titre d'essai".into(), 9.25);
        let s = ps.song.clone();
        a.br.one.asks.push(Ask::Save { song: s, jingle: false, rename: false });
        until(&mut a, &ctx, "fiche enregistrée", |a| a.cat.songs.iter().any(|s| s.id == song && s.title == "Titre d'essai" && s.marks.intro == 9.25));
        assert_eq!(a.br.one.db.song(song).unwrap().title, "Titre d'essai");

        a.ple.edit.as_mut().unwrap()["title"] = json!("Supprimée là-bas");
        a.keep_draft();
        a.api.delete(id, "ok".into());
        until(&mut a, &ctx, "suppression", |a| a.br.one.w.mix_editor.is_none() && (a.ple.edit.is_none() || a.ple.id().is_none()));
        // Reprise quand même : elle redevient une playlist à sauver.
        let old = crate::draft::Draft { playlist: json!({ "id": id, "rev": 2, "kind": "Scheduled", "title": "Supprimée là-bas", "items": [] }), ..Default::default() };
        a.keep.old = Some(old);
        a.resume(true, false);
        until(&mut a, &ctx, "reprise d'une playlist supprimée", |a| a.ple.edit.is_some() && a.ple.dirty() && a.ple.id().is_none());
        a.drop_draft();
        assert!(draft().is_none());
    }
}
