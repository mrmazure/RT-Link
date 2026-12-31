//! Tient lieu du programme RT One autour des fenêtres copiées : la base reçue par la liaison, la sortie
//! de pré-écoute et l'enregistreur de ce PC. Rien n'est lu ni écrit dans les données de RT One : ce qui doit
//! y changer est demandé par `asks`, que RT Link transmet.

use crate::audio::{Analyzer, Audio, Recorder};
use crate::automix::AutoMix;
use crate::engine::{Deck, Engine};
use crate::guard::Whole;
use crate::model::*;
use crate::windows::{PropsState, Wins};
use chrono::Local;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Playlists,
    /// La file à l'antenne.
    Live,
}

/// Ce que ces fenêtres demandent à RT One.
pub enum Ask {
    /// Fiche complète à afficher, et à écouter aussitôt si `play`.
    Sheet { id: u64, jingle: bool, play: bool },
    /// Fiche à enregistrer. Un jingle a sa famille dans `artist` et son groupe dans `album`.
    Save { song: Song, jingle: bool, rename: bool },
    /// Points de mix d'une fiche, réglés dans l'éditeur de mix.
    Marks { id: u64, jingle: bool, marks: Marks, fade: f64 },
    /// Voix enregistrée pour un agenda ou un flash : une nouvelle info, ou le nouveau son de celle-ci.
    NewsVoice { news: u64, story: Option<u64>, voice: PlaylistItem },
    /// Points d'un son d'un agenda ou d'un flash.
    NewsMarks { at: NewsPlace, path: String, marks: Marks, fade: f64 },
}

/// Son d'un agenda : celui d'une info, ou une ligne de son intro (0), de ce qui passe entre les infos (1), de son outro (2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NewsPlace {
    Story { news: u64, story: u64 },
    Row { news: u64, slot: usize, uid: u64 },
}

pub struct App {
    pub db: Database,
    pub w: Wins,
    pub(crate) engine: Engine,
    pub(crate) analyzer: Analyzer,
    pub(crate) monitor: Audio,
    monitor_dev: String,
    pub(crate) recorder: Recorder,
    pub(crate) automix: AutoMix,
    pub status: String,
    pub sel: Option<usize>,
    pub(crate) view: View,
    /// Droits du compte : modifier les fiches, et modifier la playlist ouverte.
    pub can_sheet: bool,
    /// Chansons seules affichées après un ajout : « précédente » et « suivante » restent parmi elles.
    pub recent: Option<crate::dupes::Recent>,
    /// Fiche ouverte depuis une liste : jingles (vrai) ou chansons, et les lignes affichées alors.
    pub nav: (bool, Vec<u64>),
    pub can_list: bool,
    /// Modifier les agendas et les flashs.
    pub can_news: bool,
    pub asks: Vec<Ask>,
    /// « Ajouter à la playlist », depuis une fiche.
    pub added: Vec<PlaylistItem>,
    /// Enregistreurs programmés dans RT One : numéro et nom.
    pub recs: Vec<(u64, String)>,
    /// Le reste de ce que les actions peuvent viser.
    pub lists: crate::command::Lists,
    /// Ni carte son ni micro : essais et captures.
    pub muted: bool,
}

impl Default for App {
    fn default() -> Self {
        App {
            db: Database::default(),
            w: Wins::default(),
            engine: Engine::default(),
            analyzer: Analyzer::new(),
            monitor: Audio::monitor(true, ""),
            monitor_dev: "Sortie par défaut".into(),
            recorder: Recorder::default(),
            automix: AutoMix::default(),
            status: String::new(),
            sel: None,
            view: View::Playlists,
            can_sheet: false,
            recent: None,
            nav: Default::default(),
            can_list: false,
            can_news: false,
            asks: vec![],
            added: vec![],
            recs: vec![],
            lists: Default::default(),
            muted: false,
        }
    }
}

impl App {
    /// Carte son de pré-écoute (vide : celle du système). Rouverte dès qu'une fenêtre en a besoin.
    pub fn set_monitor(&mut self, device: &str) {
        let device = if device.trim().is_empty() { "Sortie par défaut" } else { device };
        if self.monitor_dev != device {
            self.monitor_dev = device.into();
            self.monitor = Audio::monitor(true, "");
        }
    }
    /// Ces sons ont changé dans RT One : leur forme d'onde est à refaire.
    pub fn forget_wave(&mut self, paths: &[String]) {
        if !paths.is_empty() {
            self.analyzer.results.whole().retain(|p, _| !paths.contains(p));
        }
    }
    pub fn forget_waves(&mut self) {
        self.analyzer.results.whole().clear();
    }
    /// Niveau de la pré-écoute, tel qu'il sort.
    pub fn monitor_vu(&self) -> [f32; 2] {
        self.monitor.vu.get()
    }
    /// Une fenêtre se sert de l'entrée ?
    fn input_busy(&self) -> bool {
        self.recording() || self.w.recorder || self.w.voice.is_some() || self.w.rec_mix.is_some()
    }
    /// Écoute cette entrée pour son vumètre, sans rien enregistrer. Rend son erreur s'il y en a une.
    pub fn watch_input(&mut self, device: &str) -> Option<String> {
        if !self.muted && !self.input_busy() {
            if self.recorder.armed_device != device {
                self.recorder.disarm();
                self.recorder.error = None;
            }
            if self.recorder.due() {
                self.recorder.arm(device);
            }
        }
        self.recorder.error.clone()
    }
    pub fn input_vu(&self) -> [f32; 2] {
        self.recorder.levels_lr()
    }
    /// Rend l'entrée ouverte par `watch_input`.
    pub fn leave_input(&mut self) {
        if !self.input_busy() {
            self.recorder.disarm();
            self.recorder.error = None;
        }
    }
    /// Travaille sur la file à l'antenne, ou sur la playlist ouverte. L'autre liste est vidée.
    pub fn work_on_air(&mut self, on: bool) {
        self.view = if on { View::Live } else { View::Playlists };
        self.db.queue.clear();
        self.w.ple.edit.items.clear();
        self.engine.decks.clear();
        self.engine.bed = None;
    }
    /// La liste sur laquelle travaillent les fenêtres.
    pub fn list(&mut self) -> &mut Vec<PlaylistItem> {
        if self.view == View::Live { &mut self.db.queue } else { &mut self.w.ple.edit.items }
    }
    pub fn chosen(&mut self) -> &mut Option<usize> {
        if self.view == View::Live { &mut self.sel } else { &mut self.w.ple.sel }
    }
    /// Objet en cours dans RT One, et sa position.
    pub fn set_current(&mut self, item: Option<PlaylistItem>, pos: f64, moving: bool) {
        self.engine.decks = item.map(|item| Deck { ends_at: item.marks.end, item, current: true, at: (pos, moving.then(std::time::Instant::now)) }).into_iter().collect();
    }
    pub fn current(&self) -> Option<&PlaylistItem> {
        self.engine.current().map(|d| &d.item)
    }
    /// Fond sonore à l'antenne dans RT One.
    pub fn set_bed(&mut self, bed: Option<PlaylistItem>) {
        self.engine.bed = bed;
    }
    pub fn set_block(&mut self, on: bool) {
        self.engine.block = on;
    }

    /// Une de ces fenêtres est-elle ouverte ?
    pub fn is_open(&self) -> bool {
        self.w.props.is_some() || self.w.recorder || self.edits_list()
    }
    /// Une fenêtre qui travaille sur la playlist ouverte ?
    pub fn edits_list(&self) -> bool {
        self.w.props.as_ref().is_some_and(|p| p.line.is_some()) || self.w.item_props.is_some() || self.w.mix_editor.is_some() || self.w.voice.is_some() || self.w.rec_mix.is_some() || self.w.actions.is_some()
    }
    pub fn recording(&self) -> bool {
        self.recorder.is_recording()
    }
    /// Vrai si une pré-écoute (propriétés, mix ou enregistreur) est en cours de lecture.
    pub fn preview_playing(&self) -> bool {
        self.w.props.as_ref().is_some_and(|p| p.preview.playing())
            || self.w.mix_editor.as_ref().is_some_and(|m| m.playing)
            || self.w.rec_mix.as_ref().is_some_and(|m| m.playing())
            || self.w.voice.as_ref().is_some_and(|d| d.playing())
            || self.w.rec.preview.playing()
    }

    /// Quelque chose bouge à l'écran : son joué, attendu ou enregistré.
    pub fn moving(&self) -> bool {
        self.recording()
            || self.recorder.is_armed()
            || self.w.props.as_ref().is_some_and(|p| p.preview.playing())
            || self.w.mix_editor.as_ref().is_some_and(|m| m.playing)
            || self.w.rec.preview.playing()
            || self.w.voice.as_ref().is_some_and(|v| v.playing())
            || self.w.rec_mix.as_ref().is_some_and(|m| m.playing())
    }

    /// Affiche les fenêtres ouvertes, dans le même ordre que RT One.
    pub fn show(&mut self, ctx: &egui::Context) {
        self.take_saved();
        if !self.is_open() && !self.recording() {
            if self.monitor.available() {
                self.monitor = Audio::monitor(true, "");
            }
            return;
        }
        // La carte son n'est ouverte que le temps de ces fenêtres.
        if !self.muted && !self.monitor.available() && self.monitor.error.is_none() {
            self.monitor = Audio::monitor(false, &self.monitor_dev);
            if let Some(e) = &self.monitor.error {
                self.status = e.clone();
            }
        }
        if let Some(e) = self.recorder.poll() {
            self.status = e;
        }
        self.poll_automix();
        self.poll_cuert();
        self.item_props_window(ctx);
        self.actions_window(ctx);
        self.recorder_window(ctx);
        // L'enregistreur ouvert depuis le mix occupe la fenêtre de celui-ci.
        let mix_busy = self.w.rec_mix.as_ref().is_some_and(|m| m.nested());
        self.rec_mix_window(ctx);
        self.voice_window(ctx);
        if !mix_busy {
            self.mix_editor_window(ctx);
        }
        self.props_window(ctx);
        self.confirm_cuert_window(ctx);
        if self.moving() {
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        } else if self.w.voice.is_some() || self.w.rec_mix.is_some() {
            // Au repos : le niveau du micro et la playlist derrière suffisent.
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Autre playlist, ou plus aucune : ses fenêtres se ferment. Une prise en cours est gardée sur le disque.
    pub fn close_list_windows(&mut self) {
        (self.w.mix_editor, self.w.voice, self.w.item_props, self.w.actions) = (None, None, None, None);
        self.w.props = self.w.props.take().filter(|p| p.line.is_none());
        // Une voix pour un agenda ne dépend pas de la playlist.
        if self.w.rec_mix.as_ref().is_some_and(|m| m.for_news()) {
            return;
        }
        if self.w.rec_mix.take().is_some() {
            if let Some((p, _)) = self.recorder.stop() {
                self.status = tf!("Voix non insérée, fichier conservé : {}", p.display());
            }
            self.recorder.disarm();
        }
    }

    /// Tout s'arrête et se ferme, prise en cours comprise.
    pub fn close_all(&mut self) {
        self.close_list_windows();
        self.w.rec_mix = None;
        if let Some(l) = self.recorder.stop() {
            self.w.rec.last = Some(l);
        }
        self.recorder.disarm();
        (self.w.props, self.w.recorder) = (None, false);
        self.w.rec.preview.stop();
    }

    /// Ouvre la carte de pré-écoute avant même que la fenêtre s'affiche.
    pub(crate) fn open_monitor(&mut self) {
        if !self.muted && !self.monitor.available() {
            self.monitor = Audio::monitor(false, &self.monitor_dev);
        }
    }

    /// Avant de quitter : la prise en cours est gardée, et son fichier terminé.
    pub fn finish_recording(&mut self) {
        self.recorder.finish();
    }

    /// Fiche reçue de RT One.
    pub fn show_sheet(&mut self, mut ps: PropsState, play: bool) {
        if let Some(old) = &self.w.props {
            (ps.autoplay, ps.follow) = (old.autoplay, old.follow);
        }
        if play {
            let (path, start) = (ps.song.path.clone(), ps.song.marks.start);
            self.open_monitor();
            ps.preview.play(&self.monitor, &path, start);
        }
        self.w.props = Some(ps);
    }

    /// RT One tient ses propres données ; la playlist, elle, se sauve par son bouton.
    pub(crate) fn save(&mut self) {}
}

pub fn recorder_path(db: &Database, prefix: &str, ext: &str) -> PathBuf {
    // Deux prises dans la même seconde ne s'écrasent pas.
    let name = format!("{prefix} {}", Local::now().format("%y%m%d-%H%M%S"));
    let at = |n: u32| PathBuf::from(&db.settings.voice_folder).join(if n < 2 { format!("{name}.{ext}") } else { format!("{name}_{n}.{ext}") });
    (1..).map(at).find(|p| !p.exists()).unwrap_or_else(|| at(1))
}

impl App {
    pub fn request_cuert(&mut self, query: crate::cuert::CueQuery, existing: bool, label: String) {
        if self.w.cuert_rx.is_some() {
            return;
        }
        if existing {
            self.w.confirm_cuert = Some((query, label));
        } else {
            self.start_cuert(query);
        }
    }

    fn start_cuert(&mut self, query: crate::cuert::CueQuery) {
        (self.w.cuert_total, self.w.cuert_done, self.w.cuert_found) = (1, 0, 0);
        self.status = t!("Recherche CueRT...").into();
        self.w.cuert_rx = Some(crate::cuert::spawn_fetch(vec![query]));
    }

    /// La fiche ouverte a déjà des points : ils ne sont pas remplacés sans question.
    fn confirm_cuert_window(&mut self, ctx: &egui::Context) {
        let Some((query, name)) = self.w.confirm_cuert.take() else { return };
        // Fiche fermée, ou une autre ouverte entre-temps.
        if self.w.props.as_ref().is_none_or(|ps| ps.song.id != query.song_id) {
            return;
        }
        match crate::dupes_ui::cuert_dialog(ctx, 1, 1, Some(&name)) {
            None => self.w.confirm_cuert = Some((query, name)),
            Some(true) => self.start_cuert(query),
            Some(false) => {}
        }
    }

    pub fn poll_cuert(&mut self) {
        let mut finished = false;
        let mut results = vec![];
        if let Some(rx) = &self.w.cuert_rx {
            loop {
                match rx.try_recv() {
                    Ok(r) => results.push(r),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
        }
        for r in results {
            self.w.cuert_done += 1;
            if r.found {
                self.w.cuert_found += 1;
                let longest = self.db.settings.default_fade;
                if r.is_single_props {
                    if let Some(ps) = &mut self.w.props {
                        if ps.song.id == r.song_id {
                            r.replace_on(&mut ps.song.marks, &mut ps.song.fade_out, ps.song.duration, longest);
                            ps.dirty = true;
                            if r.next.is_some() {
                                ps.song.points = crate::automix::Points::Done;
                            }
                        }
                    }
                }
            }
            if r.is_single_props {
                self.status = r.message.clone();
            } else {
                self.status = tf!(
                    "CueRT : {}/{} analysée(s), {} trouvée(s)",
                    self.w.cuert_done, self.w.cuert_total, self.w.cuert_found
                );
            }
        }
        if finished {
            if self.w.cuert_total > 1 {
                self.status = tf!(
                    "CueRT terminé : {}/{} chanson(s) mise(s) à jour",
                    self.w.cuert_found, self.w.cuert_total
                );
            }
            self.w.cuert_rx = None;
        }
    }
}

/// Secondes entre le départ de `it` et celui de l'objet suivant ; `after` : ce qui vient derrière lui.
pub fn advance(it: &PlaylistItem, after: &[PlaylistItem]) -> f64 {
    use crate::voice_track as vt;
    let cut;
    let it = if it.chorus(false) {
        cut = PlaylistItem { marks: it.chorus_marks(), refrain_only: false, ..it.clone() };
        &cut
    } else {
        it
    };
    // La chanson part la première, et la voix par-dessus.
    if vt::wait(it, after) > 0.0 {
        return 0.0;
    }
    let next = vt::ahead(Some(it), after);
    if vt::auto(it) {
        let intro = vt::intro_of(next);
        if it.kind != ItemKind::VoiceIntro || vt::starts_alone(it, intro) {
            return vt::lead(it, intro);
        }
        return 0.0;
    }
    // Une voix part à l'Outro de l'objet qui la précède.
    if next.is_some_and(|n| matches!(n.kind, ItemKind::VoiceTrack | ItemKind::VoiceOutro))
        && matches!(it.kind, ItemKind::Song | ItemKind::File | ItemKind::Jingle | ItemKind::Overlay)
        && it.mix == MixMode::Standard
        && !it.nothing_after
    {
        return (it.voice_point() - it.marks.start).max(0.0) / it.speed;
    }
    match it.kind {
        ItemKind::SequenceMarker | ItemKind::Command | ItemKind::Comment => 0.0,
        ItemKind::Bed => {
            if it.marks.intro > it.marks.start {
                (it.marks.intro - it.marks.start).max(0.0) / it.speed
            } else {
                0.0
            }
        }
        _ if it.mix == MixMode::Superpose => 0.0,
        ItemKind::VoiceIntro if next.map(|n| n.kind == ItemKind::Song && n.intro_len() > 0.05).unwrap_or(false) => 0.0,
        _ => {
            let mp = if it.nothing_after { it.marks.end } else { it.mix_point() };
            (mp - it.marks.start).max(0.0) / it.speed
        }
    }
}

pub fn item_key(it: &PlaylistItem) -> String {
    if it.path.is_empty() {
        format!("#{}", it.title)
    } else {
        it.path.clone()
    }
}

pub fn is_audio(p: &std::path::Path) -> bool {
    matches!(
        p.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref(),
        Some("mp3") | Some("wav") | Some("flac") | Some("ogg") | Some("m4a") | Some("aac") | Some("mp4")
    )
}
