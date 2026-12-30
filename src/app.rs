//! État, liaison avec RT One, et cadre de la fenêtre : barre du haut, navigation, barre d'état.

use crate::client::{Api, ApiErr, ConnCfg, Msg};
use crate::kit::*;
use crate::protocol::*;
use crate::theme::*;
use crate::widgets::{glyph, icon_color, pill, Icon};
use eframe::egui::{self, pos2, vec2, Align2, Rect, RichText, Sense, Stroke, Ui};
use rt_bricks::logger as log;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// En dessous de cette largeur, la navigation se réduit à ses icônes (comme RT One).
const WIDE: f32 = 1380.0;
/// Fenêtres de choix de fichier ouvertes par `pick`.
pub const PICK: &str = "app";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Live,
    Songs,
    Jingles,
    Playlists,
    Ads,
    News,
    Events,
    Streams,
    Config,
}

/// Ce qui attend la réponse à « vos changements ne sont pas sauvés ».
#[derive(Clone, PartialEq)]
pub enum Next {
    Open(u64),
    New(&'static str),
    Duplicate,
    Disconnect,
    /// La radio choisie dans la configuration. Vrai : s'y connecter.
    Radio(bool),
    Quit,
}

pub enum Confirm {
    Discard(Next),
    Delete(u64, String),
    /// Vider la corbeille de ces playlists.
    EmptyBin(Vec<u64>),
    /// Plusieurs playlists sélectionnées dans la liste.
    DeleteMany(Vec<u64>),
    /// La playlist a changé dans RT One pendant la modification ici. Vrai si elle y a été supprimée.
    Conflict(String, bool),
    /// Fermeture demandée alors que des fichiers locaux n'ont pas été envoyés.
    UnsentOnClose(Vec<String>),
    /// Fermeture demandée pendant l'envoi de chansons dans la base : combien il en reste.
    Adding(usize),
    /// Sauver demande d'abord l'envoi de ces fichiers.
    SendAndSave(Vec<String>),
    /// Au démarrage : la playlist et les fichiers laissés par la session précédente. Vrai : à reprendre.
    Resume { list: bool, files: bool },
    /// Une info d'agenda pas encore enregistrée, ou un son en route, avant de se déconnecter ou de fermer.
    News(Next),
    /// Configuration quittée sans « Sauver ». Vrai : le programme se ferme.
    Settings(bool),
    /// Ce qui est en marche et s'arrêterait en se déconnectant ou en fermant.
    Stop(Next, Vec<String>),
    /// La playlist à sauver ne passerait jamais à l'antenne, ou n'a pas de titre : pourquoi.
    Odd(Vec<String>),
    /// Fiche changée aussi dans RT One : celle d'ici, et la sienne.
    Sheet(Box<crate::bridge::Back>, serde_json::Value),
    /// Certificat que RT One présente, pas encore accepté ici : son serveur, et son empreinte.
    Cert(String, String),
    /// RT One refuse le compte.
    Account(String),
}

#[derive(Default)]
pub struct Shot {
    pub path: Option<String>,
    pub open: String,
    pub clicks: Vec<(egui::Pos2, egui::PointerButton)>,
}

pub struct App {
    pub cfg: ConnCfg,
    pub api: Api,
    /// Compte connecté et ses autorisations.
    pub me: Me,
    /// La liaison est voulue : si elle tombe, elle est reprise toute seule.
    pub want: bool,
    pub connected: bool,
    pub status: Option<(RemoteStatus, Instant)>,
    status_busy: bool,
    last_poll: Instant,
    last_lock: Instant,
    pub cat: Rc<RemoteCatalog>,
    /// Augmente à chaque catalogue reçu, pour refaire les listes filtrées.
    pub cat_no: u32,
    pub cat_busy: bool,
    pub msg: String,
    pub msg_bad: bool,
    pub view: View,
    pub confirm: Option<Confirm>,
    pub ple: crate::editor::Ple,
    pub lib: crate::library::Lib,
    pub rot: crate::rotation::Rotation,
    pub lists: crate::lists::Lists,
    /// Fenêtres reprises de RT One : propriétés, mix, voice track, enregistreur.
    pub br: crate::bridge::Bridge,
    /// Ajout de chansons à la base de RT One.
    pub adding: crate::adding::Adding,
    pub cue: crate::cue::Cue,
    /// La base a changé pendant qu'un catalogue arrivait : il faut le relire.
    pub stale: bool,
    pub live: crate::live::Live,
    /// La file à l'antenne, et vrai pendant que les fonctions de l'éditeur travaillent sur elle.
    pub air: crate::air::Air,
    pub ai: crate::ai::Ai,
    pub news: crate::news::News,
    pub in_air: bool,
    chat_open: bool,
    chat_input: String,
    chat_messages: Vec<ChatMessage>,
    chat_last_id: u64,
    chat_unread: usize,
    chat_busy: bool,
    chat_poll: Instant,
    /// L'historique est lu : un message de plus est nouveau.
    chat_known: bool,
    /// Ouvert tout seul à l'arrivée d'un message : ne prend pas le clavier.
    chat_auto: bool,
    /// Messages qui ne sont pas partis.
    chat_lost: Vec<String>,
    /// Messages des actions déjà lus ici.
    read: Vec<u64>,
    /// Rappel des fichiers non envoyés : 0 pas encore regardé, 1 à montrer, 2 montré.
    recall: u8,
    pub keep: crate::draft::Keeper,
    pub cfg_tab: crate::config::Tab,
    /// Radio dont la configuration montre le compte.
    pub cfg_radio: usize,
    /// Réglages affichés dans Configuration, appliqués par « Sauver ».
    pub form: crate::config::Form,
    /// L'entrée est écoutée pour le vumètre de la configuration.
    pub mic_watched: bool,
    pub bug: crate::bug_report::BugReport,
    pub updater: crate::updater::Updater,
    load: crate::load::Load,
    update_notice: Option<crate::updater::UpdateInfo>,
    allow_close: bool,
    /// Accord donné pour arrêter ce qui est en marche, le temps des questions suivantes. En images.
    stop_ok: u8,
    /// Une autre radio attend dans la configuration que le travail d'ici soit fini : ne pas le redemander.
    pub settings_later: bool,
    shot: Shot,
    frame: u32,
    asked: bool,
    /// Suite d'un choix de fichier.
    picked: Option<Box<dyn FnOnce(&mut App, Vec<PathBuf>)>>,
    /// Adresse et compte de la dernière liaison : la même reprend ce qui était en route.
    pub linked_to: String,
    /// Version de la base annoncée par RT One, puis depuis quand elle bouge, et son dernier changement.
    base_no: u64,
    base_moved: Option<(Instant, Instant)>,
    /// Le catalogue n'a pas pu être lu : quand.
    cat_failed: Option<Instant>,
    /// Lecture du catalogue que personne n'a demandée : elle ne remplace pas le message affiché.
    quiet: bool,
    /// À dire une fois la liaison reprise.
    later: Option<String>,
    last_ask: Instant,
    /// Micro perdu en parlant : reste à l'écran jusqu'à « J'ai compris ».
    mic_alert: Option<String>,
    /// « Tout abandonner » a été cliqué une fois.
    drop_sure: bool,
}

impl App {
    pub fn new(ctx: egui::Context, shot: Shot) -> Self {
        let (mut cfg, lost) = ConnCfg::load();
        rt_bricks::pick::wake(&ctx);
        // Captures de contrôle, dans une langue ou une autre.
        if let (Some(_), Ok(l)) = (&shot.path, std::env::var("RTLINK_LANG")) {
            cfg.lang = l;
        }
        crate::i18n::set(&cfg.lang);
        let api = Api::new(ctx, &cfg);
        let now = Instant::now();
        let mut a = App {
            api,
            me: Me::default(),
            want: false,
            connected: false,
            status: None,
            status_busy: false,
            last_poll: now,
            last_lock: now,
            cat: Default::default(),
            cat_no: 0,
            cat_busy: false,
            msg: t!("Prêt").into(),
            msg_bad: false,
            view: View::Playlists,
            confirm: None,
            ple: Default::default(),
            lib: Default::default(),
            rot: Default::default(),
            lists: Default::default(),
            br: crate::bridge::Bridge::new(&cfg, shot.path.is_some()),
            live: Default::default(),
            adding: Default::default(),
            cue: Default::default(),
            stale: false,
            air: Default::default(),
            ai: Default::default(),
            news: Default::default(),
            in_air: false,
            chat_open: false,
            read: vec![],
            chat_input: String::new(),
            chat_lost: vec![],
            chat_messages: Vec::new(),
            chat_last_id: 0,
            chat_unread: 0,
            chat_busy: false,
            chat_poll: now,
            chat_known: false,
            chat_auto: false,
            recall: 0,
            keep: crate::draft::Keeper::load(),
            cfg_tab: Default::default(),
            cfg_radio: cfg.radio,
            form: crate::config::Form::of(&cfg),
            mic_watched: false,
            bug: Default::default(),
            updater: Default::default(),
            load: Default::default(),
            update_notice: None,
            allow_close: false,
            stop_ok: 0,
            settings_later: false,
            shot,
            frame: 0,
            asked: false,
            picked: None,
            linked_to: String::new(),
            base_no: 0,
            base_moved: None,
            cat_failed: None,
            quiet: false,
            later: None,
            last_ask: now,
            mic_alert: None,
            drop_sure: false,
            cfg,
        };
        log::set_enabled(a.cfg.log);
        log::log("INFO", &format!("RT Link {} démarré ({} {})", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH));
        a.live.muted = a.shot.path.is_some();
        if !a.live.muted {
            a.updater.check(false);
            a.tidy_files();
        }
        if a.cfg.token.trim().is_empty() {
            a.view = View::Config;
            a.say(t!("Renseignez l'adresse de RT One et votre compte pour vous connecter."));
        } else if a.cfg.auto {
            a.connect();
        }
        if let Some(e) = lost {
            a.fail(e);
        }
        if !a.live.muted {
            crate::ping::start("rtlink", ConnCfg::folder(), a.cfg.usage_stats);
        }
        match a.shot.open.as_str() {
            "live" => a.view = View::Live,
            "chat" => a.chat_open = true,
            "ai" => a.sample_ai(),
            "songs" => a.view = View::Songs,
            "jingles" => a.view = View::Jingles,
            "ads" => a.view = View::Ads,
            "news" => a.view = View::News,
            "newsdress" => {
                a.view = View::News;
                a.show_news_pack();
            }
            "events" => a.view = View::Events,
            "streams" => a.view = View::Streams,
            "recorder" => a.toggle_recorder(),
            "config" => a.view = View::Config,
            "general" => (a.view, a.cfg_tab) = (View::Config, crate::config::Tab::General),
            "radiomenu" => a.api.ctx().memory_mut(|m| m.open_popup(egui::Id::new("radios"))),
            "randsong" => {
                a.ple.last_rule = crate::item::Rule { styles: vec!["Pop".into()], bpm_min: 95.0, bpm_max: 118.0, ..Default::default() };
                a.ple.win = Some(crate::editor::Win::RandomSong(0, vec![], a.ple.last_rule.clone()));
            }
            "randjingle" => a.ple.win = Some(crate::editor::Win::Jingle(0, vec![], crate::item::Rule::jingles(vec![], vec!["Matin".into(), "Soir".into()]))),
            "delay" => a.ple.win = Some(crate::editor::Win::Delay(0, 0.0)),
            "pickseq" => {
                let ad = |who: &str, title: &str, secs: f64, ad: bool| (who.to_string(), title.to_string(), secs, ad);
                let content = vec![ad("Jingle", "Jingle pub", 6.0, false), ad("Boulangerie", "Galette des rois", 30.0, true), ad("Garage", "Pneus hiver", 20.0, true)];
                let seq = |id, time, spots, content| crate::protocol::RemoteSequenceSummary { id, title: t!("PUBLICITÉ").into(), time, enabled: true, spots, duration: 56.0, content, ..Default::default() };
                a.cat = Rc::new(RemoteCatalog { sequences: vec![seq(1, 42300, 2, content), seq(2, 45900, 0, vec![])], ..Default::default() });
                a.ple.win = Some(crate::editor::Win::Sequence(0, Some(1)));
            }
            "sound" => (a.view, a.cfg_tab) = (View::Config, crate::config::Tab::Sound),
            _ => {}
        }
        if a.ple.win.is_some() {
            // Fenêtre d'insertion sans RT One : une playlist vide.
            (a.ple.perm, a.ple.edit) = (Perm::ALL, serde_json::from_value(serde_json::json!({})).ok());
        }
        a
    }

    pub fn say(&mut self, s: impl Into<String>) {
        self.tell(s.into(), false);
    }
    pub fn fail(&mut self, s: impl Into<String>) {
        self.tell(s.into(), true);
    }
    /// Message en bas de la fenêtre, gardé au journal une seule fois s'il se répète.
    fn tell(&mut self, s: String, bad: bool) {
        if s != self.msg {
            log::log(if bad { "ERROR" } else { "INFO" }, &s);
        }
        (self.msg, self.msg_bad) = (s, bad);
    }

    /// Ouvre une fenêtre de choix ; `then` reçoit la réponse, vide si rien n'est choisi. Le reste continue pendant ce temps.
    pub fn pick(&mut self, ask: rt_bricks::pick::Ask, kind: rt_bricks::pick::Kind, then: impl FnOnce(&mut App, Vec<PathBuf>) + 'static) {
        if ask.start(kind) {
            self.picked = Some(Box::new(then));
        }
    }
    fn pick_tick(&mut self) {
        if let Some(v) = rt_bricks::pick::answer(PICK) {
            if let Some(then) = self.picked.take() {
                then(self, v);
            }
        }
        if let Some(t) = rt_bricks::pick::said() {
            self.say(t);
        }
    }

    /// Retire les journaux et les voix plus vieux que la durée choisie. Un son qui attend encore son envoi reste.
    fn tidy_files(&self) {
        let (logs, voices) = (self.cfg.keep_logs, self.cfg.keep_voices);
        let draft = self.keep.old.iter().flat_map(|d| &d.files);
        let keep: Vec<PathBuf> = self.br.leftover.iter().chain(draft).map(|f| PathBuf::from(&f.0)).chain(crate::draft::waiting_sounds()).collect();
        let dir = PathBuf::from(&self.br.one.db.settings.voice_folder);
        std::thread::spawn(move || {
            log::tidy(&log::logs_dir(), "log", logs, &[]);
            log::tidy(&dir, "wav mp3 ogg flac m4a aac", voices, &keep);
        });
    }

    // ------------------------------------------------------------ liaison
    pub fn connect(&mut self) {
        if let Err(e) = self.cfg.save() {
            self.fail(tf!("Réglages non enregistrés : {e}"));
        }
        self.api.set(&self.cfg);
        self.forget_sounds();
        self.link_sounds(self.api.opener());
        self.want = true;
        self.connected = false;
        (self.cat_busy, self.chat_busy, self.ple.batch.busy) = (false, false, false);
        (self.base_no, self.base_moved, self.cat_failed) = (0, None, None);
        self.ple.unhook();
        if self.shot.path.is_none() {
            self.ai.reset();
        }
        if self.news.relink() {
            self.later = Some(t!("« Insérer maintenant » n'est pas parti avant la coupure : recommencez si besoin.").into());
        }
        self.say(tf!("Connexion à {}...", self.cfg.base_url()));
        self.poll_status();
    }

    fn poll_status(&mut self) {
        self.status_busy = true;
        self.last_poll = Instant::now();
        self.api.status();
    }

    /// Une radio sans nom prend celui de sa station.
    fn name_radio(&mut self) {
        let Some(name) = self.status.as_ref().map(|s| s.0.station.trim().to_string()).filter(|n| !n.is_empty()) else { return };
        let at = self.cfg.radio;
        if self.shot.path.is_none() && self.cfg.radios.get(at).is_some_and(|r| r.name.trim().is_empty()) && !self.form_dirty() {
            self.cfg.radios[at].name = name;
            self.reset_form();
            let _ = self.cfg.save();
        }
    }

    pub fn sync(&mut self) {
        if self.connected && !self.cat_busy {
            (self.cat_busy, self.quiet) = (true, false);
            (self.cat_failed, self.base_moved) = (None, None);
            self.api.catalog(&self.cat.no);
        }
    }

    /// La base a changé dans RT One, ou n'a pas pu être lue : elle est relue toute seule, une fois le calme revenu.
    fn follow_base(&mut self) {
        let calm = |(first, last): (Instant, Instant)| last.elapsed() >= Duration::from_secs(3) || first.elapsed() >= Duration::from_secs(20);
        if self.base_moved.is_some_and(calm) || self.cat_failed.is_some_and(|t| t.elapsed() >= Duration::from_secs(10)) {
            self.sync();
            self.quiet = true;
        }
    }

    /// Ce que RT One dit de sa base avec son état : sa version, et les playlists en cours de modification.
    fn base_seen(&mut self, no: u64, locked: Option<Vec<(u64, String)>>) {
        if let Some(l) = locked {
            let by = |id: u64| l.iter().find(|x| x.0 == id).map(|x| x.1.clone());
            if self.cat.playlists.iter().any(|p| p.locked_by != by(p.id)) {
                Rc::make_mut(&mut self.cat).playlists.iter_mut().for_each(|p| p.locked_by = by(p.id));
            }
        }
        let was = std::mem::replace(&mut self.base_no, no);
        if was != 0 && no != 0 && was != no {
            let now = Instant::now();
            self.base_moved = Some((self.base_moved.map_or(now, |m| m.0), now));
        }
    }

    pub fn disconnect(&mut self) {
        self.live.disconnect();
        self.close_playlist();
        (self.ple.batch.busy, self.ple.only) = (false, None);
        self.forget_adding();
        self.br.stop_sending();
        self.api.set(&self.cfg);
        (self.want, self.connected, self.cat_busy, self.status_busy, self.chat_busy) = (false, false, false, false, false);
        self.status = None;
        self.ai.reset();
        self.news = Default::default();
        self.me = Me::default();
        (self.ple.perm, self.ple.mine) = (Perm::ALL, vec![]);
        self.cat = Default::default();
        self.cat_no += 1;
        self.say(t!("Déconnecté"));
    }

    pub fn tick(&mut self) {
        self.pick_tick();
        self.live.tick();
        if let Some(c) = self.live.cert.take() {
            self.ask_cert(Some(c));
        }
        if let Some(e) = self.live.kicked.take() {
            self.fail(e);
        }
        if let Some(e) = self.live.lost_mic.take() {
            self.mic_alert = Some(e.clone());
            self.fail(e);
        }
        if self.live.is_talking() {
            self.mic_alert = None;
        }
        // Le vumètre d'entrée de la configuration rend le micro dès qu'on quitte sa page.
        if self.mic_watched && !(self.view == View::Config && self.cfg_tab == crate::config::Tab::Sound) {
            self.mic_watched = false;
            self.br.one.leave_input();
        }
        self.live.sync_preview_duck(
            self.br.one.preview_playing(),
            crate::live::same_device(&self.cfg.live_out, &self.cfg.preview_out),
        );
        while let Ok((session, m)) = self.api.rx.try_recv() {
            // Un essai de connexion ne dépend pas de la liaison en cours.
            if session == self.api.session || matches!(m, Msg::Ping(_)) {
                self.receive(m);
            }
        }
        self.bug.poll();
        if let Some(info) = self.updater.poll() {
            self.say(tf!("Nouvelle version disponible : RT Link {}", crate::updater::display_version(&info.version)));
            if !self.updater.last_was_manual() {
                self.update_notice = Some(info);
            }
        }
        self.tick_adding();
        self.tick_cue();
        self.tick_ai();
        self.tick_news();
        self.air_receive();
        self.note_unsent();
        if self.recall == 1 && self.confirm.is_none() {
            self.recall = 2;
            self.ask_resume();
        }
        self.note_draft();
        let wait = if self.connected { 2 } else { 5 };
        if self.want && !self.status_busy && self.last_poll.elapsed() >= Duration::from_secs(wait) {
            self.poll_status();
        }
        self.follow_base();
        // RT One dit avec son état quel est le dernier message : inutile de les redemander sans nouveau.
        let news = !self.chat_known || self.status.as_ref().is_none_or(|s| s.0.chat_last.is_none_or(|l| l != self.chat_last_id));
        if self.connected && !self.chat_busy && news && self.chat_poll.elapsed() >= Duration::from_secs(2) {
            self.chat_busy = true;
            self.chat_poll = Instant::now();
            self.api.fetch_chat(self.chat_last_id);
        }
        // La réservation s'éteint après cinq minutes : elle est renouvelée tant que la playlist est ouverte.
        if self.connected && self.last_lock.elapsed() >= Duration::from_secs(60) {
            self.last_lock = Instant::now();
            if let Some(id) = self.ple.reserved() {
                self.api.lock(id);
            }
        }
        // Prise par quelqu'un d'autre : redemandée jusqu'à ce qu'elle soit libre.
        if self.connected && self.last_ask.elapsed() >= Duration::from_secs(10) {
            self.last_ask = Instant::now();
            if let Some(id) = self.ple.id().filter(|id| self.ple.held.is_some() && self.ple.loading.is_none() && self.ple.edits(*id) && !self.br.one.is_open()) {
                self.api.lock(id);
            }
        }
    }

    /// Applique les autorisations reçues, qui peuvent changer dans RT One pendant le travail.
    fn account(&mut self, me: Me) {
        if self.me == me {
            return;
        }
        let was = self.ple.id().is_some_and(|id| self.ple.edits(id));
        // Même au retour d'une coupure : sans ce droit, la réservation ne pourrait plus être rendue ensuite.
        if let Some(id) = self.ple.reserved().filter(|id| !me.playlists.edit || !(me.only.is_empty() || me.only.contains(id))) {
            self.api.unlock(id);
        }
        (self.ple.perm, self.ple.mine) = (me.playlists, me.only.clone());
        self.me = me;
        if !self.connected {
            return;
        }
        self.say(t!("Les autorisations de votre compte ont changé dans RT One"));
        // Le droit d'éditer vient d'arriver : la playlist est rouverte pour être réservée.
        if let Some(id) = self.ple.id().filter(|id| !was && self.ple.edits(*id) && !self.ple.dirty()) {
            self.run(Next::Open(id));
        }
    }

    fn receive(&mut self, m: Msg) {
        match m {
            Msg::Ping(Ok(p)) => self.say(tf!("{} répond. Il reste à vérifier votre compte : « Se connecter ».", p.app)),
            Msg::Ping(Err(e)) => {
                self.ask_cert(e.cert);
                self.fail(e.msg)
            }
            Msg::Status(Ok((mut s, me))) => {
                self.status_busy = false;
                self.account(me);
                self.base_seen(s.base_no, s.locked.take());
                // Un message parti de RT One n'est plus à cacher : redémarré, il redonne les mêmes numéros.
                self.read.retain(|id| s.notices.iter().any(|n| n.id == *id));
                self.status = Some((s, Instant::now()));
                if !self.connected {
                    self.connected = true;
                    self.name_radio();
                    self.say(t!("Connecté, lecture du catalogue..."));
                    self.sync();
                    self.resume_uploads();
                    if let Some(id) = self.ple.reserved() {
                        self.api.lock(id);
                    }
                    if self.view == View::Config && !self.form_dirty() && self.ple.edit.is_none() && self.shot.path.is_none() {
                        self.view = View::Playlists;
                    }
                }
            }
            Msg::Status(Err(e)) => {
                self.status_busy = false;
                self.connected = false;
                self.cat_busy = false;
                // Avec un mauvais jeton, insister ne sert à rien.
                if e.code == 401 {
                    self.want = false;
                    if self.view != View::Config && self.confirm.is_none() {
                        self.confirm = Some(Confirm::Account(e.msg.clone()));
                    }
                }
                self.ask_cert(e.cert);
                self.fail(if self.want { tf!("{} Nouvel essai dans quelques secondes.", e.msg) } else { e.msg });
            }
            Msg::Catalog(res) => {
                self.cat_busy = false;
                match res {
                    Ok(c) => {
                        if !c.same {
                            self.set_catalog(c);
                        }
                        if let Some(t) = self.later.take() {
                            self.fail(t);
                        } else if !self.quiet {
                            let c = self.cat.clone();
                            self.say(tf!("Catalogue à jour : {} chansons, {} jingles, {} playlists et modèles", c.songs.len(), c.jingles.len(), c.playlists.len()));
                        }
                        if std::mem::take(&mut self.stale) {
                            self.sync();
                        }
                        self.batch_look();
                        self.link_sounds(self.api.opener());
                        self.on_air(|a| a.send_sounds());
                        self.recall = self.recall.max(1);
                        self.ple.refresh_templates(&self.cat);
                        if !self.asked && self.shot.path.is_some() {
                            self.asked = true;
                            if let Some(l) = self.shot.open.strip_prefix("add:") {
                                self.add_songs(l.split('|').map(Into::into).collect());
                            }
                            if let Some(p) = self.cat.playlists.first() {
                                self.api.open(p.id, self.ple.edits(p.id));
                            }
                            if self.view == View::Live {
                                self.connect_live();
                            }
                        }
                    }
                    Err(e) => {
                        self.cat_failed = Some(Instant::now());
                        self.fail(tf!("Catalogue non reçu : {}", e.msg))
                    }
                }
            }
            Msg::Opened { held, res } => self.playlist_opened(held, res),
            Msg::Saved { serial, sent, res } => self.playlist_saved(serial, sent, res),
            Msg::Generated { sent, res } => self.playlist_generated(sent, res),
            Msg::Batch(res) => self.batch_done(res),
            Msg::Rotation { key, res } => self.rotation_done(key, res),
            Msg::Redrawn { sent, at, res } => self.line_redrawn(sent, at, res),
            Msg::Changed { id, done, gone, res } => match res {
                Ok(()) => {
                    self.say(done);
                    if gone {
                        self.ple.forget(&[id]);
                    }
                    if self.ple.id() == Some(id) {
                        self.ple.clear();
                    }
                    self.sync();
                }
                Err(e) => self.fail(e.msg),
            },
            Msg::Emptied { gone, res } => {
                self.ple.forget(&gone);
                if self.ple.id().is_some_and(|id| gone.contains(&id)) {
                    self.ple.clear();
                }
                match res {
                    Ok(()) => self.say(tf!("{} playlist(s) supprimée(s) de la corbeille", gone.len())),
                    Err(e) => self.fail(tf!("{} playlist(s) supprimée(s) de la corbeille, mais pas toutes : {}", gone.len(), e.msg)),
                }
                self.sync();
            }
            Msg::Many { ids, deleted, res } => {
                if deleted {
                    self.ple.forget(&ids);
                }
                if self.ple.id().is_some_and(|id| ids.contains(&id)) {
                    self.ple.clear();
                }
                let done = tf!("{} playlist(s) {}", ids.len(), if deleted { t!("supprimée(s)") } else { t!("déplacée(s)") });
                match res {
                    Ok(()) => self.say(done),
                    Err(e) => self.fail(tf!("{done}, mais pas toutes : {}", e.msg)),
                }
                self.sync();
            }
            Msg::Locked { id, res } => {
                let waiting = self.ple.held.is_some();
                if self.ple.id() != Some(id) {
                    return;
                }
                match res {
                    // Libre, et réservée ici : la version de RT One d'abord, elle a pu changer.
                    Ok(()) if waiting && !self.ple.dirty() => {
                        self.run(Next::Open(id));
                        self.say(t!("La playlist est de nouveau libre : vous pouvez la modifier"));
                    }
                    Ok(()) if waiting => {
                        self.ple.held = None;
                        self.say(t!("La playlist est de nouveau libre : vous pouvez la modifier"));
                    }
                    Err(e) if e.code == 409 && waiting => self.ple.held = Some(e.msg),
                    Err(e) if e.code == 409 => {
                        self.fail(e.msg.clone());
                        self.ple.held = Some(e.msg.clone());
                        // Ce qui n'est pas sauvé ne peut plus l'être ici : le proposer dans une copie.
                        if self.ple.dirty() && self.confirm.is_none() {
                            self.confirm = Some(Confirm::Conflict(e.msg, e.deleted));
                        }
                    }
                    _ => {}
                }
            }
            Msg::Sheet { jingle, id, play, res } => self.sheet_received(jingle, id, play, res),
            Msg::SheetSaved { jingle, song, local, res } => self.sheet_saved(jingle, song, local, res),
            Msg::SoundSent { local, res } => self.sound_sent(local, res),
            Msg::MarksSaved { kind, id, marks, fade_out, res } => match res {
                Ok(()) => {
                    let cat = Rc::make_mut(&mut self.cat);
                    if let Some(s) = cat.songs.iter_mut().find(|x| kind == "songs" && x.id == id) {
                        (s.marks, s.fade_out) = (marks, fade_out);
                    } else if let Some(j) = cat.jingles.iter_mut().find(|x| kind == "jingles" && x.id == id) {
                        (j.marks, j.fade_out) = (marks, fade_out);
                    }
                    self.feed_one(kind == "jingles", id);
                    self.say(t!("Points de mix enregistrés dans RT One"));
                }
                Err(e) => {
                    // Les fenêtres reprennent les points que RT One a vraiment.
                    self.feed_bricks();
                    self.fail(tf!("Points non enregistrés : {}", e.msg));
                }
            },
            Msg::SongAdded(res) => self.song_added(res),
            Msg::Library { what, res } => self.library_done(what, res),
            Msg::CueAsked { ids, res } => self.cue_asked(ids, res),
            Msg::Cue(res) => self.cue_news(res),
            Msg::Csv(res) => match res {
                Ok(n) => self.say(tf!("{n} chanson(s) exportée(s) en CSV")),
                Err(e) => self.fail(tf!("Liste non exportée : {}", e.msg)),
            },
            Msg::Ran { name, res } => match res {
                Ok(_) => self.say(tf!("Action « {name} » lancée dans RT One")),
                // Une ancienne version ne dit rien de plus que le numéro de l'erreur.
                Err(e) if e.code == 404 && e.msg == tf!("Erreur {}", e.code) => self.fail(t!("RT One doit être mis à jour pour lancer des actions d'ici")),
                Err(e) => self.fail(tf!("Action « {name} » : {}", e.msg)),
            },
            Msg::AiList(res) => self.ai_listed(res),
            Msg::AiAsked(res) => self.ai_asked(res),
            Msg::AiLook { id, res } => self.ai_looked(id, res),
            Msg::NewsList(res) => self.news_listed(res),
            Msg::NewsDone { then, res } => self.news_done(then, res),
            Msg::NewsSound { no, res } => self.news_sound_sent(no, res),
            Msg::Chat(res) => {
                self.chat_busy = false;
                if let Ok(r) = res {
                    let me = self.me.username.clone();
                    if r.last_id < self.chat_last_id {
                        // RT One a redémarré : il numérote de nouveau à partir de 1.
                        self.chat_last_id = 0;
                        self.read.clear();
                        self.chat_messages.iter_mut().for_each(|m| m.id = 0);
                        self.api.fetch_chat(0);
                        self.chat_busy = true;
                        return;
                    }
                    for m in r.messages {
                        // Un message d'ici est déjà affiché depuis son envoi.
                        if m.id > self.chat_last_id && self.chat_messages.iter().all(|x| x.id != m.id) {
                            if !self.chat_open && m.from != me {
                                self.chat_unread += 1;
                            }
                            self.chat_messages.push(m);
                        }
                    }
                    self.chat_messages.sort_by_key(|m| m.id);
                    self.chat_last_id = r.last_id;
                    // En Direct, elle couvrirait les boutons : le bouton « Chat » compte les messages.
                    if std::mem::replace(&mut self.chat_known, true) && !self.chat_open && self.chat_unread > 0 && !self.live.wanted() {
                        (self.chat_open, self.chat_auto) = (true, true);
                    }
                    if self.chat_messages.len() > 200 {
                        let drop_n = self.chat_messages.len() - 200;
                        self.chat_messages.drain(0..drop_n);
                    }
                    if self.chat_open {
                        self.chat_unread = 0;
                    }
                }
            }
            Msg::ChatSent { text, res } => match res {
                Ok(m) => {
                    if !self.chat_messages.iter().any(|x| x.id == m.id) {
                        self.chat_messages.push(m);
                    }
                }
                Err(e) => {
                    self.chat_lost.push(text);
                    self.fail(tf!("Message non envoyé : {}", e.msg));
                }
            },
        }
    }

    pub fn set_catalog(&mut self, c: RemoteCatalog) {
        self.cat = Rc::new(c);
        self.cat_no += 1;
        self.feed_bricks();
    }

    /// RT One a présenté un certificat que ce PC ne connaît pas : la question se pose une fois.
    fn ask_cert(&mut self, cert: Option<(String, String)>) {
        if self.confirm.is_none() {
            self.confirm = cert.map(|(at, print)| Confirm::Cert(at, print));
        }
    }

    /// Fait `next` tout de suite, ou demande d'abord si des changements seraient perdus.
    pub fn ask(&mut self, next: Next) {
        if let Next::Radio(_) = next {
            // Ces fenêtres et ces envois travaillent sur la radio d'avant.
            let wait = if self.live.wanted() {
                Some(t!("Quittez d'abord le Direct, puis changez de radio"))
            } else if self.br.one.is_open() || self.br.one.recording() {
                Some(t!("Fermez d'abord les fenêtres ouvertes (propriétés, mix, enregistreur), puis changez de radio"))
            } else if self.connected && (self.adding.left() > 0 || self.br.uploading()) {
                Some(t!("Un envoi vers RT One est en cours : attendez la fin, puis changez de radio"))
            } else {
                None
            };
            if let Some(w) = wait {
                self.stay_here();
                return self.fail(w);
            }
        }
        if next == Next::Disconnect && self.stop_ok == 0 {
            let going = self.going(false);
            if !going.is_empty() {
                self.confirm = Some(Confirm::Stop(next, going));
                return;
            }
        }
        if matches!(next, Next::Disconnect | Next::Radio(_)) && self.news.unsaved() {
            if !self.news_flush(next.clone()) {
                self.confirm = Some(Confirm::News(next));
            }
        } else if self.ple.dirty() {
            self.confirm = Some(Confirm::Discard(next));
        } else {
            self.run(next);
        }
    }

    /// Ce qui est en marche, à dire avant de l'arrêter.
    fn going(&self, quit: bool) -> Vec<String> {
        let mut l = vec![];
        if self.live.wanted() {
            l.push(t!("Le Direct est en marche : votre micro et vos commandes s'arrêteront.").to_string());
        }
        let n = self.air_waiting();
        if n > 0 {
            l.push(tf!("{n} ligne(s) de la file à l'antenne attendent encore leur fichier : elles ne partiront pas."));
        }
        if quit && self.br.one.recording() {
            l.push(t!("Un enregistrement est en cours : il s'arrêtera ici, et son fichier sera gardé.").into());
        }
        if self.connected && self.br.uploading() {
            l.push(tf!("{} fichier(s) partent vers RT One : leur envoi sera interrompu.", self.sending_count()));
        }
        if !quit && self.adding.left() > 0 {
            l.push(tf!("{} chanson(s) ne sont pas encore dans la base de RT One : elles seront à ajouter de nouveau.", self.adding.left()));
        }
        l
    }

    pub fn run(&mut self, next: Next) {
        match next {
            Next::Open(id) => {
                self.close_playlist();
                self.ple.loading = Some(id);
                self.say(t!("Ouverture..."));
                self.api.open(id, self.ple.edits(id));
            }
            Next::New(kind) => {
                self.close_playlist();
                self.ple.new_list(kind);
            }
            Next::Duplicate => self.duplicate_playlist(),
            Next::Disconnect => self.disconnect(),
            Next::Radio(link) => {
                self.leave_radio();
                self.apply_config(link);
                // Une playlist laissée pour plus tard est peut-être de cette radio.
                self.recall = 0;
            }
            Next::Quit => self.allow_close = true,
        }
    }

    /// Oublie tout ce qui vient de cette radio : ses numéros désignent autre chose ailleurs.
    fn leave_radio(&mut self) {
        self.disconnect();
        (self.lib, self.lists, self.rot, self.air) = Default::default();
        (self.chat_messages, self.chat_last_id, self.chat_unread, self.chat_known) = Default::default();
        self.read.clear();
        self.br.one.close_all();
        self.cfg_radio = self.form.radio;
    }

    pub fn close_playlist(&mut self) {
        if let Some(id) = self.ple.reserved() {
            self.api.unlock(id);
        }
        self.ple.clear();
    }

    pub fn conflict(&mut self, e: ApiErr) {
        // Une question déjà posée reste : sauver de nouveau redira le conflit.
        if e.code == 409 && self.confirm.is_none() {
            self.confirm = Some(Confirm::Conflict(e.msg.clone(), e.deleted));
        }
        self.fail(e.msg);
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        let Some(c) = self.confirm.take() else { return };
        match c {
            Confirm::UnsentOnClose(names) => {
                let (mut send_now, mut close_anyway, mut cancel) = (false, false, false);
                let open = dialog(ctx, t!("Fichiers non envoyés"), vec2(500.0, 280.0), |ui| {
                    note(ui, t!("Ces fichiers ajoutés à la playlist ne sont pas encore arrivés dans RT One. Si vous fermez, la playlist et ces fichiers vous seront reproposés au prochain démarrage."));
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().id_salt("unsent_close_list").max_height(120.0).show(ui, |ui| {
                        for n in &names {
                            ui.label(RichText::new(format!("• {n}")).font(mono(11.5)).color(TEXT()));
                        }
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        cancel = btn(ui, Look::Neutral, t!("Annuler"), vec2(96.0, 34.0), true).clicked();
                        right(ui, |ui| {
                            send_now = btn(ui, Look::Primary, t!("Envoyer maintenant"), vec2(150.0, 34.0), self.connected).clicked();
                            close_anyway = btn(ui, Look::Danger, t!("Fermer sans envoyer"), vec2(150.0, 34.0), true).clicked();
                        });
                    });
                });
                if send_now {
                    self.start_upload_batch();
                } else if close_anyway {
                    self.keep_draft();
                    self.allow_close = true;
                } else if open && !cancel {
                    self.confirm = Some(Confirm::UnsentOnClose(names));
                }
                return;
            }
            Confirm::Settings(quit) => {
                let (mut yes, mut no, mut stay) = (false, false, false);
                let open = dialog(ctx, t!("Configuration non sauvée"), vec2(460.0, 120.0), |ui| {
                    note(ui, t!("Vous avez changé des réglages sans cliquer sur « Sauver ». Les garder ?"));
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        stay = btn(ui, Look::Neutral, t!("Annuler"), vec2(100.0, 34.0), true).clicked();
                        right(ui, |ui| {
                            yes = btn(ui, Look::Primary, t!("Sauver"), vec2(110.0, 34.0), true).clicked();
                            no = btn(ui, Look::Danger, t!("Ne pas sauver"), vec2(130.0, 34.0), true).clicked();
                        });
                    });
                });
                if yes || no {
                    // En fermant, une autre radio attend le prochain démarrage, sauf si du travail d'ici serait perdu.
                    let ask = self.moves() && self.busy_here();
                    let done = match yes {
                        true if quit && !ask => self.apply_config(false),
                        true => self.save_config(false) && !(quit && ask),
                        false => {
                            self.reset_form();
                            true
                        }
                    };
                    if !done {
                        self.view = View::Config;
                    } else if quit {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                } else if !open || stay {
                    self.view = View::Config;
                } else {
                    self.confirm = Some(Confirm::Settings(quit));
                }
                return;
            }
            Confirm::SendAndSave(names) => {
                let (mut go, mut cancel) = (false, false);
                let open = dialog(ctx, t!("Envoyer et sauver"), vec2(480.0, 260.0), |ui| {
                    note(ui, t!("Pour sauver la playlist, RT One a besoin de ces nouveaux fichiers. Les envoyer maintenant ?"));
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().id_salt("send_save_list").max_height(120.0).show(ui, |ui| {
                        for n in &names {
                            ui.label(RichText::new(format!("• {n}")).font(mono(11.5)).color(TEXT()));
                        }
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        cancel = btn(ui, Look::Neutral, t!("Annuler"), vec2(96.0, 34.0), true).clicked();
                        right(ui, |ui| go = btn(ui, Look::Primary, t!("Envoyer et sauver"), vec2(160.0, 34.0), self.connected).clicked());
                    });
                });
                if go {
                    self.save_now();
                } else if open && !cancel {
                    self.confirm = Some(Confirm::SendAndSave(names));
                } else {
                    self.ple.drop_save();
                }
                return;
            }
            Confirm::Stop(next, going) => {
                let (mut yes, mut cancel) = (false, false);
                let quit = next == Next::Quit;
                let open = dialog(ctx, if quit { t!("Fermer RT Link ?") } else { t!("Se déconnecter ?") }, vec2(500.0, 90.0 + 34.0 * going.len() as f32), |ui| {
                    for l in &going {
                        ui.add(egui::Label::new(RichText::new(format!("•  {l}")).font(reg(12.5)).color(TEXT())).wrap());
                        ui.add_space(2.0);
                    }
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        cancel = btn(ui, Look::Neutral, t!("Annuler"), vec2(100.0, 34.0), true).clicked();
                        right(ui, |ui| yes = btn(ui, Look::Danger, if quit { t!("Fermer") } else { t!("Se déconnecter") }, vec2(140.0, 34.0), true).clicked());
                    });
                });
                if yes {
                    self.stop_ok = 5;
                    if quit {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        self.ask(next);
                    }
                } else if open && !cancel {
                    self.confirm = Some(Confirm::Stop(next, going));
                }
                return;
            }
            Confirm::Resume { mut list, mut files } => {
                let (draft, sounds) = self.resume_text();
                let (mut go, mut none, mut later) = (false, false, false);
                // La croix ne fait rien perdre : elle vaut « Plus tard ».
                let open = dialog(ctx, t!("Reprendre le travail en cours ?"), vec2(520.0, 300.0), |ui| {
                    note(ui, t!("RT Link s'est arrêté avant la fin. Voici ce qui n'était pas encore dans RT One :"));
                    ui.add_space(10.0);
                    if let Some(d) = &draft {
                        check(ui, &mut list, t!("Reprendre la playlist, avec ses changements"));
                        ui.indent("resume_list", |ui| ui.add(egui::Label::new(RichText::new(d).font(reg(12.0)).color(SOFT())).truncate()));
                        ui.add_space(8.0);
                    }
                    if !sounds.is_empty() {
                        check(ui, &mut files, &tf!("Envoyer maintenant à RT One ({} fichier(s))", sounds.len()));
                        ui.indent("resume_files", |ui| {
                            egui::ScrollArea::vertical().id_salt("resume_scroll").max_height(110.0).show(ui, |ui| {
                                for n in &sounds {
                                    ui.label(RichText::new(format!("• {n}")).font(mono(11.5)).color(TEXT()));
                                }
                            });
                        });
                        if draft.is_none() {
                            note(ui, t!("Ils iront dans ses dossiers ; remettez-les ensuite dans une playlist avec « Insérer », sans second envoi."));
                        } else if list && !files {
                            note(ui, t!("Ils restent dans la playlist, à envoyer quand vous voudrez."));
                        }
                        ui.add_space(8.0);
                    }
                    ui.add_space(6.0);
                    if self.drop_sure {
                        ui.label(RichText::new(t!("Ce travail sera perdu. Vraiment tout abandonner ?")).font(bold(12.5)).color(BAD()));
                        ui.horizontal(|ui| {
                            if btn(ui, Look::Neutral, t!("Non, revenir"), vec2(130.0, 34.0), true).clicked() {
                                self.drop_sure = false;
                            }
                            right(ui, |ui| none = btn(ui, Look::Danger, t!("Tout abandonner"), vec2(130.0, 34.0), true).clicked());
                        });
                        return;
                    }
                    ui.horizontal(|ui| {
                        if btn(ui, Look::Neutral, t!("Tout abandonner"), vec2(130.0, 34.0), true).clicked() {
                            self.drop_sure = true;
                        }
                        later = btn(ui, Look::Neutral, t!("Plus tard"), vec2(110.0, 34.0), true).on_hover_text(t!("Rien n'est perdu : la question reviendra au prochain démarrage, ou en passant sur la radio de cette playlist")).clicked();
                        right(ui, |ui| go = btn(ui, Look::Primary, t!("Reprendre"), vec2(130.0, 34.0), self.connected && ((list && draft.is_some()) || (files && !sounds.is_empty()))).clicked());
                    });
                });
                if go || none {
                    self.drop_sure = false;
                    self.resume(go && list, go && files);
                } else if later || !open {
                    self.drop_sure = false;
                    self.resume_later();
                } else {
                    self.confirm = Some(Confirm::Resume { list, files });
                }
                return;
            }
            _ => {}
        }
        let (title, text, yes, look) = match &c {
            Confirm::Discard(Next::Quit) => (t!("Changements non sauvés"), t!("La playlist ouverte a des changements qui ne sont pas encore sauvés dans RT One. Vous pouvez les retrouver au prochain démarrage.").to_string(), t!("Abandonner"), Look::Danger),
            Confirm::Discard(_) => (t!("Changements non sauvés"), t!("La playlist ouverte a des changements qui ne sont pas encore sauvés dans RT One. Les abandonner ?").to_string(), t!("Abandonner"), Look::Danger),
            Confirm::Delete(id, name) => (t!("Supprimer la playlist"), tf!("Voulez-vous vraiment supprimer « {name} » dans RT One ?") + self.unsaved_too(&[*id]), t!("Supprimer"), Look::Danger),
            Confirm::EmptyBin(ids) => (t!("Vider la corbeille"), tf!("Voulez-vous vraiment supprimer définitivement les {} playlist(s) de la corbeille de RT One ? Elles ne pourront pas être récupérées.", ids.len()), t!("Supprimer"), Look::Danger),
            Confirm::DeleteMany(ids) => (t!("Supprimer les playlists"), tf!("Voulez-vous vraiment supprimer ces {} playlists dans RT One ?", ids.len()) + self.unsaved_too(ids), t!("Supprimer"), Look::Danger),
            Confirm::Adding(n) => (t!("Envoi en cours"), tf!("{n} chanson(s) ne sont pas encore arrivées dans la base de RT One. Si vous fermez maintenant, elles seront à ajouter de nouveau."), t!("Fermer"), Look::Danger),
            Confirm::News(n) => (t!("Agenda / News pas à jour"), t!("Un changement n'a pas pu être enregistré dans RT One, ou un son n'y est pas encore arrivé. Ces changements seraient perdus.").to_string(), match n { Next::Quit => t!("Fermer"), Next::Radio(_) => t!("Changer de radio"), _ => t!("Se déconnecter") }, Look::Danger),
            Confirm::Conflict(m, _) => (t!("Playlist modifiée ailleurs"), tf!("{m}. Vos changements ne sont pas sauvés : vous pouvez les garder dans une copie."), t!("Sauver une copie"), Look::Primary),
            Confirm::Odd(why) => (t!("Cette playlist ne passera pas"), why.join("\n"), t!("Sauver quand même"), Look::Danger),
            Confirm::Sheet(b, _) => (t!("Fiche modifiée ailleurs"), tf!("« {} » a aussi été changée dans RT One, sur les mêmes réglages. Votre version remplacerait ce changement.", b.song.title), t!("Garder ma version"), Look::Primary),
            Confirm::Cert(at, print) => (t!("Certificat à accepter"), tf!("La liaison avec {at} est chiffrée, avec un certificat que RT One a fabriqué lui-même. Acceptez-le si vous réglez cette liaison pour la première fois, si RT Link vient d'être mis à jour, ou si RT One vient d'être réinstallé. Sinon, quelqu'un se fait peut-être passer pour lui.\nEmpreinte : {print}"), t!("Accepter"), Look::Primary),
            Confirm::Account(m) => (t!("Compte refusé"), tf!("{m}\nVotre travail reste ouvert ici."), t!("Configuration"), Look::Primary),
            Confirm::UnsentOnClose(_) | Confirm::Resume { .. } | Confirm::SendAndSave(_) | Confirm::Settings(_) | Confirm::Stop(..) => unreachable!(),
        };
        let reload = matches!(c, Confirm::Conflict(_, false) | Confirm::Sheet(..));
        let fix = matches!(c, Confirm::Odd(_));
        let quit = matches!(c, Confirm::Discard(Next::Quit));
        let (mut ok, mut again, mut cancel) = (false, false, false);
        let open = dialog(ctx, title, vec2(if quit || reload || matches!(c, Confirm::Cert(..)) { 500.0 } else { 440.0 }, 120.0), |ui| {
            note(ui, &text);
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                cancel = btn(ui, Look::Neutral, if fix { t!("Corriger") } else { t!("Annuler") }, vec2(100.0, 34.0), true).clicked();
                right(ui, |ui| {
                    ok = btn(ui, look, yes, vec2(130.0, 34.0), true).clicked();
                    if reload {
                        again = btn(ui, Look::Neutral, t!("Prendre celle de RT One"), vec2(0.0, 34.0), true).clicked();
                    }
                    if quit {
                        again = btn(ui, Look::Primary, t!("Fermer, reprendre plus tard"), vec2(0.0, 34.0), true).clicked();
                    }
                });
            });
        });
        match (ok, again, c) {
            (true, _, Confirm::Discard(next)) => {
                if quit {
                    self.drop_draft();
                }
                self.run(next);
            }
            (_, true, Confirm::Discard(next)) => {
                self.keep_draft();
                self.run(next);
            }
            (true, _, Confirm::Delete(id, name)) => self.api.delete(id, tf!("« {name} » supprimée")),
            (true, _, Confirm::EmptyBin(ids)) => self.api.empty_bin(ids),
            (true, _, Confirm::DeleteMany(ids)) => self.api.many(ids, None, None),
            (true, _, Confirm::Conflict(..)) => self.save_copy(),
            (true, _, Confirm::Odd(_)) => {
                self.ple.odd_ok = true;
                self.save_checked();
            }
            (true, _, Confirm::Sheet(b, _)) => self.sheet_force(*b),
            (_, true, Confirm::Sheet(b, theirs)) => self.sheet_theirs(*b, theirs),
            (true, _, Confirm::Cert(at, print)) => {
                // Celui d'avant, pour ce même serveur, ne sert plus.
                let head = format!("{at} ");
                for l in [&mut self.cfg.certs, &mut self.form.certs] {
                    l.retain(|c| !c.starts_with(&head));
                    l.push(crate::tls::line(&at, &print));
                }
                self.live.follow(&self.cfg);
                self.connect();
            }
            (true, _, Confirm::Account(_)) => (self.view, self.cfg_tab) = (View::Config, crate::config::Tab::Link),
            (true, _, Confirm::News(next)) => {
                self.news.forget_unsaved();
                if next == Next::Quit {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    self.ask(next);
                }
            }
            (true, _, Confirm::Adding(_)) => {
                self.forget_adding();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            (_, true, _) => {
                if let Some(id) = self.ple.id() {
                    self.run(Next::Open(id));
                }
            }
            (_, _, c) if open && !cancel => self.confirm = Some(c),
            (_, _, Confirm::Discard(Next::Radio(_)) | Confirm::News(Next::Radio(_))) => self.stay_here(),
            (_, _, Confirm::Odd(_)) => self.ple.drop_save(),
            (_, _, Confirm::Sheet(b, _)) => self.sheet_refused(*b),
            (_, _, Confirm::Cert(..)) => self.want = false,
            _ => {}
        }
    }

    /// La playlist ouverte fait partie de ce qui va être supprimé, avec des changements pas encore sauvés.
    fn unsaved_too(&self, ids: &[u64]) -> &'static str {
        if self.ple.dirty() && self.ple.id().is_some_and(|id| ids.contains(&id)) { t!("\n\nElle est ouverte ici, avec des changements pas encore sauvés : ils seront perdus aussi.") } else { "" }
    }

    fn update_window(&mut self, ctx: &egui::Context) {
        use crate::updater::{display_version, CURRENT_VERSION};
        // Une question en cours passe avant.
        let Some(info) = self.update_notice.clone().filter(|_| self.confirm.is_none()) else { return };
        let (mut later, mut get) = (false, false);
        let open = dialog(ctx, t!("Mise à jour disponible"), vec2(460.0, 150.0), |ui| {
            heading(ui, &tf!("RT Link {} est disponible", display_version(&info.version)));
            note(ui, &tf!("Version actuelle : {}   •   Nouvelle version : {}", display_version(CURRENT_VERSION), display_version(&info.version)));
            small_label(ui, &info.details());
            info.print(ui);
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                later = btn(ui, Look::Neutral, t!("Plus tard"), vec2(120.0, 34.0), true).clicked();
                right(ui, |ui| get = btn(ui, Look::Primary, t!("Télécharger"), vec2(140.0, 34.0), true).clicked());
            });
        });
        if get {
            crate::updater::open_download(&info.url);
        }
        if get || later || !open {
            self.update_notice = None;
        }
    }

    // ------------------------------------------------------------ cadre
    fn app_logo(ui: &mut Ui, size: f32) {
        let ctx = ui.ctx().clone();
        let id = egui::Id::new("rt_link_top_logo");
        // L'image se charge hors de `data_mut` : les deux prennent le même verrou, et RT Link se figerait.
        let cached = ctx.data(|d| d.get_temp::<Option<egui::TextureHandle>>(id));
        let tex = cached.unwrap_or_else(|| {
            let loaded = eframe::icon_data::from_png_bytes(include_bytes!("../assets/logo_top.png")).ok().map(|icon| {
                let img = egui::ColorImage::from_rgba_unmultiplied([icon.width as usize, icon.height as usize], &icon.rgba);
                ctx.load_texture("rt_link_logo_tex", img, egui::TextureOptions::LINEAR)
            });
            ctx.data_mut(|d| d.insert_temp(id, loaded.clone()));
            loaded
        });
        if let Some(tex) = tex {
            let rounding = egui::Rounding::same(size * (109.0 / 474.0));
            let resp = ui.add(egui::Image::new(&tex).fit_to_exact_size(vec2(size, size)).rounding(rounding));
            ui.painter().rect_stroke(
                resp.rect.shrink(0.5),
                rounding,
                Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 110)),
            );
        } else {
            ui.label(RichText::new(G_BROADCAST).font(reg(16.0)).color(ACCENT_TEXT()));
        }
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top").exact_height(56.0).show_separator_line(false).frame(bar()).show(ctx, |ui| {
            let full = ui.max_rect();
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                Self::app_logo(ui, 36.0);
                ui.add_space(4.0);
                ui.label(RichText::new("RT").font(bold(14.5)).color(TEXT()));
                ui.label(RichText::new("Link").font(reg(14.5)).color(ACCENT_TEXT()));
                ui.add_space(14.0);
                egui::menu::bar(ui, |ui| {
                    ui.spacing_mut().button_padding = vec2(9.0, 6.0);
                    ui.menu_button(RichText::new(t!("Studio")).font(reg(12.5)).color(SOFT()), |ui| {
                        ui.set_min_width(230.0);
                        if ui.add_enabled(self.connected, egui::Button::new(t!("Synchroniser maintenant"))).clicked() {
                            self.sync();
                            ui.close_menu();
                        }
                        if self.want {
                            if ui.button(t!("Se déconnecter")).clicked() {
                                self.ask(Next::Disconnect);
                                ui.close_menu();
                            }
                        } else if ui.button(t!("Se connecter")).clicked() {
                            self.connect();
                            ui.close_menu();
                        }
                        if ui.button(t!("Configuration...")).clicked() {
                            self.view = View::Config;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button(t!("Quitter")).clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                    ui.menu_button(RichText::new(t!("Actions")).font(reg(12.5)).color(SOFT()), |ui| {
                        ui.set_min_width(230.0);
                        let sets = &self.cat.act.sets;
                        if sets.is_empty() {
                            note(ui, t!("Aucune action enregistrée. Elles se préparent dans RT One, Configuration > Actions."));
                        } else if !self.me.live {
                            note(ui, t!("Votre compte n'a pas le droit d'agir sur l'antenne."));
                        }
                        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                            for (id, name) in sets {
                                if ui.add_enabled(self.connected && self.me.live, egui::Button::new(name)).clicked() {
                                    self.api.run_set(*id, name.clone());
                                    ui.close_menu();
                                }
                            }
                        });
                    });
                    self.ai_menu(ui);
                });
                right(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if btn(ui, Look::Neutral, G_GEAR, vec2(36.0, 34.0), true).on_hover_text(t!("Configuration")).clicked() {
                        self.view = View::Config;
                    }
                    let chat_label = if self.chat_unread > 0 {
                        tf!("Chat ({})", self.chat_unread)
                    } else {
                        t!("Chat").to_string()
                    };
                    let chat_look = if self.chat_unread > 0 { Look::Primary } else { Look::Neutral };
                    if btn(ui, chat_look, &chat_label, vec2(0.0, 34.0), true).on_hover_text(t!("Chat studio avec RT One")).clicked() {
                        self.chat_open = !self.chat_open;
                        if self.chat_open {
                            self.chat_unread = 0;
                        }
                    }
                    let label = if self.cat_busy { tf!("{G_REFRESH}  Synchronisation...") } else { tf!("{G_REFRESH}  Synchroniser") };
                    if btn(ui, Look::Neutral, &label, vec2(0.0, 34.0), self.connected && !self.cat_busy).on_hover_text(t!("Relire les chansons, jingles, playlists et publicités de RT One")).clicked() {
                        self.sync();
                    }
                    let station = self.status.as_ref().map(|s| s.0.station.clone()).filter(|s| !s.is_empty()).unwrap_or("RT One".into());
                    let (dot, state) = match (self.connected, self.want) {
                        (true, _) => (OK(), t!("Connecté")),
                        (_, true) => (CAUTION(), t!("Connexion...")),
                        _ => (FAINT(), t!("Hors ligne")),
                    };
                    let resp = pill(ui, dot, &station, state).on_hover_text(if self.connected { tf!("{}, sur {}", self.me.username, self.cfg.base_url()) } else { self.cfg.base_url() });
                    let many = self.cfg.radios.len() > 1;
                    let menu = egui::Id::new("radios");
                    if resp.clicked() {
                        if many {
                            ui.memory_mut(|m| m.toggle_popup(menu));
                        } else {
                            self.view = View::Config;
                        }
                    }
                    let mut go = None;
                    egui::popup_below_widget(ui, menu, &resp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                        ui.set_min_width(230.0);
                        small_label(ui, t!("MES RADIOS"));
                        for (i, r) in self.cfg.radios.iter().enumerate() {
                            let ready = [&r.host, &r.user, &r.token].iter().all(|t| !t.trim().is_empty());
                            if ui.add_enabled(ready, egui::SelectableLabel::new(i == self.cfg.radio, r.label())).clicked() {
                                go = Some(i);
                            }
                        }
                        ui.separator();
                        if ui.button(t!("Gérer les radios...")).clicked() {
                            (self.view, self.cfg_tab) = (View::Config, crate::config::Tab::Link);
                        }
                    });
                    if let Some(i) = go.filter(|i| *i != self.cfg.radio || !self.want) {
                        // Une radio ajoutée ou retirée sans « Sauver » décale les numéros.
                        if self.form_dirty() {
                            (self.view, self.cfg_tab) = (View::Config, crate::config::Tab::Link);
                            self.fail(t!("Sauvez ou annulez d'abord les réglages modifiés, puis changez de radio"));
                        } else {
                            self.go_radio(i);
                        }
                    }
                });
            });
            ui.painter().line_segment([pos2(0.0, full.bottom()), pos2(full.right() + 16.0, full.bottom())], Stroke::new(1.0_f32, LINE()));
        });
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        self.load.tick();
        egui::TopBottomPanel::bottom("status").exact_height(30.0).show_separator_line(false).frame(bar()).show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                right(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    // L'ordinateur de RT Link, pas celui de RT One. Largeur fixe : le reste de la ligne ne bouge pas.
                    let ram = self.load.ram.map_or(String::new(), |(used, total)| {
                        let go = |b: u64| rt_bricks::model::fmt_dec1(b as f64 / (1u64 << 30) as f64);
                        tf!("Cet ordinateur (RT Link) : {} Go de mémoire utilisés sur {} Go", go(used), go(total))
                    });
                    for (label, v, high, tip) in [
                        ("RAM", self.load.ram_percent(), 80.0, ram.as_str()),
                        ("CPU", self.load.cpu, 75.0, t!("Cet ordinateur (RT Link) : processeur utilisé par tous les programmes, relevé toutes les 2 secondes")),
                    ] {
                        let c = match v {
                            Some(v) if v >= 90.0 => BAD(),
                            Some(v) if v >= high => CAUTION(),
                            _ => SOFT(),
                        };
                        let value = v.map_or("  — %".into(), |v| format!("{v:>3.0} %"));
                        ui.label(RichText::new(value).font(mono(11.0)).color(c)).on_hover_text(tip);
                        ui.label(RichText::new(label).font(reg(11.0)).color(MUTED())).on_hover_text(tip);
                        ui.add_space(10.0);
                    }
                    if let Some((s, _)) = self.status.as_ref().filter(|_| self.connected) {
                        for (label, value, c) in [
                            (t!("En file"), s.queue_len.to_string(), SOFT()),
                            (t!("Base"), tf!("{} chansons", self.cat.songs.len()), SOFT()),
                            (t!("Pige"), if s.logger_active { t!("Enregistrement") } else { t!("Non active") }.to_string(), if s.logger_active { OK() } else { SOFT() }),
                            (t!("Encodeurs"), format!("{}/{}", s.encoders_active, s.encoders_total), encoders_color(s)),
                        ] {
                            ui.label(RichText::new(value).font(mono(11.0)).color(c));
                            ui.label(RichText::new(label).font(reg(11.0)).color(MUTED()));
                            ui.add_space(10.0);
                        }
                        if !s.alerts.is_empty() {
                            ui.label(RichText::new(tf!("{G_WARNING}  {} alerte(s)", s.alerts.len())).font(bold(11.0)).color(BAD())).on_hover_text(s.alerts.join("\n"));
                            ui.add_space(10.0);
                        }
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        // Envoi des fichiers de ce PC vers RT One : barre de progression compacte.
                        if self.sending_count() > 0 {
                            let prog = self.upload_part();
                            ui.add(
                                egui::ProgressBar::new(prog)
                                    .desired_width(210.0)
                                    .desired_height(14.0)
                                    .fill(ACCENT())
                                    .text(RichText::new(tf!("Envoi {}/{} · {:.0} %", (self.br.upload_done + 1).min(self.br.upload_total), self.br.upload_total, prog * 100.0)).font(mono(10.5)).color(TEXT())),
                            );
                            ui.add_space(8.0);
                            ui.ctx().request_repaint_after(Duration::from_millis(120));
                        }
                        // Dans la vue Chansons, le bandeau le montre déjà.
                        if let Some((part, text)) = self.adding_part().filter(|_| self.view != View::Songs) {
                            ui.add(egui::ProgressBar::new(part).desired_width(260.0).desired_height(14.0).fill(ACCENT()).text(RichText::new(text).font(mono(10.5)).color(TEXT())));
                            ui.add_space(8.0);
                            ui.ctx().request_repaint_after(Duration::from_millis(120));
                        }
                        if self.view != View::Songs && self.cue.running() {
                            self.cue_bar(ui);
                            ui.add_space(8.0);
                        }
                        // Une erreur reste visible pendant qu'un son arrive.
                        if let Some((path, part)) = rt_bricks::remote::loading().filter(|_| !self.msg_bad) {
                            let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
                            ui.label(RichText::new(format!("{:.0} %", part * 100.0)).font(mono(11.0)).color(ACCENT_TEXT()));
                            ui.add_space(6.0);
                            ui.add(egui::Label::new(RichText::new(tf!("{G_HEADPHONES}  Réception de {name}")).font(reg(11.5)).color(TEXT())).truncate());
                            ui.ctx().request_repaint_after(Duration::from_millis(200));
                            return;
                        }
                        ui.add(egui::Label::new(RichText::new(&self.msg).font(reg(11.5)).color(if self.msg_bad { BAD() } else { SOFT() })).truncate());
                    });
                });
            });
        });
    }

    fn nav(&mut self, ctx: &egui::Context) {
        let wide = ctx.screen_rect().width() >= WIDE;
        egui::SidePanel::left("nav")
            .exact_width(if wide { 184.0 } else { 56.0 })
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::none().fill(PANEL()).inner_margin(egui::Margin::symmetric(8.0, 12.0)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let rec = self.br.one.recording().then_some(REC_HOVER());
                let live_dot = self.live.is_talking().then_some(REC_HOVER()).or_else(|| self.live.is_connected().then_some(OK()));
                let unsaved = self.ple.dirty().then_some(CAUTION());
                for (v, label, ic, dot) in [
                    (Some(View::Live), t!("Direct"), Icon::Antenna, live_dot),
                    (Some(View::Songs), t!("Chansons"), Icon::Note, None),
                    (Some(View::Jingles), t!("Jingles / Habillage"), Icon::Cart, None),
                    (Some(View::Playlists), t!("Playlist"), Icon::EditList, unsaved),
                    (Some(View::Ads), t!("Publicité"), Icon::Spot, None),
                    (Some(View::News), t!("Agenda / News"), Icon::News, self.news.unsaved().then_some(CAUTION())),
                    (Some(View::Events), t!("Événements"), Icon::Event, None),
                    (Some(View::Streams), t!("Stream externe"), Icon::Stream, None),
                    (None, t!("Enregistreur"), Icon::Mic, rec),
                    (Some(View::Config), t!("Configuration"), Icon::Gear, self.form_dirty().then_some(CAUTION())),
                ] {
                    if matches!(v, None | Some(View::Config)) {
                        ui.add_space(6.0);
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                        ui.painter().rect_filled(r, 0.0, LINE());
                        ui.add_space(6.0);
                    }
                    // L'enregistreur est une fenêtre, comme dans RT One.
                    let is_live = v == Some(View::Live);
                    let sel = v.map_or(self.br.one.w.recorder, |v| self.view == v);
                    let btn_h = if is_live { 68.0 } else { 34.0 };
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), btn_h), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
                    let p = ui.painter();
                    if sel || resp.hovered() {
                        p.rect_filled(r, 7.0, if sel { RAISED() } else { CARD() });
                    } else if is_live {
                        p.rect_filled(r, 7.0, CARD().gamma_multiply(0.7));
                    }
                    p.text(
                        pos2(r.left() + 20.0, r.center().y),
                        Align2::CENTER_CENTER,
                        glyph(ic),
                        icons(if is_live { 22.0 } else { 17.0 }),
                        if sel { ACCENT_TEXT() } else if is_live { SOFT() } else { MUTED() },
                    );
                    if wide {
                        left(
                            p,
                            r.with_min_x(r.left() + 34.0),
                            label,
                            if sel || is_live { bold(if is_live { 14.0 } else { 12.5 }) } else { reg(12.5) },
                            if sel || is_live { TEXT() } else { SOFT() },
                        );
                    }
                    if let Some(c) = dot {
                        p.circle_filled(pos2(r.right() - 9.0, if wide { r.center().y } else { r.top() + 9.0 }), 4.0, c);
                    }
                    if is_live {
                        ui.add_space(6.0);
                        let (sr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                        ui.painter().rect_filled(sr, 0.0, LINE());
                        ui.add_space(6.0);
                    }
                    if resp.clicked() {
                        match v {
                            Some(v) => self.go(v),
                            None => self.toggle_recorder(),
                        }
                    }
                    if !wide {
                        resp.on_hover_text(label);
                    }
                }
                if wide {
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| self.on_air_card(ui));
                }
            });
    }

    /// Rappel de ce qui passe à l'antenne, en lecture seule.
    fn on_air_card(&self, ui: &mut Ui) {
        let Some((s, at)) = self.status.as_ref().filter(|_| self.connected) else { return };
        let stretch = s.stretch.as_ref().map(crate::protocol::Stretch::line);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if stretch.is_some() { 114.0 } else { 96.0 }), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, 10.0, BG());
        let line = |a: f32, b: f32| Rect::from_x_y_ranges((r.left() + 3.0)..=(r.right() - 3.0), (r.top() + a)..=(r.top() + b));
        let playing = !s.current_title.is_empty();
        let (state, c) = match (playing, s.paused) {
            (true, true) => (t!("En pause"), CAUTION()),
            (true, false) => (t!("À l'antenne"), OK()),
            _ => (t!("À l'arrêt"), MUTED()),
        };
        left(p, line(6.0, 24.0), &format!("{G_BROADCAST}  {state}"), bold(11.0), c);
        if playing {
            let (a, t) = names(&s.current_title);
            left(p, line(25.0, 43.0), if a.is_empty() { &t } else { &a }, bold(12.0), TEXT());
            left(p, line(42.0, 60.0), if a.is_empty() { "" } else { &t }, reg(11.5), SOFT());
            let pos = (s.current_pos + if s.paused { 0.0 } else { at.elapsed().as_secs_f64() }).max(0.0);
            let len = s.current_len;
            let pos = if len > 0.0 { pos.min(len) } else { pos };
            let bar = Rect::from_x_y_ranges((r.left() + 9.0)..=(r.right() - 9.0), (r.top() + 66.0)..=(r.top() + 70.0));
            p.rect_filled(bar, 2.0, RAISED());
            if len > 0.0 {
                p.rect_filled(bar.with_max_x(bar.left() + bar.width() * (pos / len) as f32), 2.0, ACCENT_TEXT());
            }
            let times = if len > 0.0 { format!("{} / {}", hms(pos), hms(len)) } else { hms(pos) };
            left(p, line(73.0, 91.0), &times, mono(10.5), MUTED());
        }
        cell(p, line(6.0, 24.0), &s.mode, reg(10.0), MUTED(), Align2::RIGHT_CENTER);
        let mut tip = if playing { s.current_title.clone() } else { t!("Rien n'est diffusé en ce moment").to_string() };
        if let (Some((text, good)), Some(i)) = (stretch, &s.stretch) {
            let color = good.map_or(MUTED(), |g| if g { OK() } else { CAUTION() });
            left(p, line(91.0, 109.0), &tf!("Time stretch → {}", i.until), bold(11.0), color);
            tip = format!("{tip}\n{text}");
        }
        resp.on_hover_text(tip);
    }

    /// Change de vue. Choisir une vue dans la navigation annule une insertion en attente.
    pub fn go(&mut self, v: View) {
        (self.lib.target, self.lib.over, self.lib.bed) = (None, false, false);
        // Une liste ouverte depuis Direct sert la file à l'antenne, jusqu'au retour à l'éditeur.
        let lists = matches!(v, View::Songs | View::Jingles | View::Streams);
        self.lib.air = self.air.ready && lists && (self.in_air || self.lib.air || self.view == View::Live);
        self.view = v;
    }

    // ------------------------------------------------------------ captures
    fn take_shot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.path.clone() else { return };
        ctx.request_repaint();
        self.frame += 1;
        // Une fois la liste reçue : l'ouvrir plus tôt fermerait la fenêtre.
        if self.frame == 60 && self.shot.open == "action" {
            self.open_action(0, true);
            self.br.one.sample_actions();
        }
        let after = 150 + 20 * self.shot.clicks.len() as u32;
        if self.frame == after {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        let img = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
        if let Some(img) = img {
            let _ = image::save_buffer(path, img.as_raw(), img.width() as u32, img.height() as u32, image::ColorType::Rgba8);
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// Encodeurs dans la barre d'état, comme dans RT One : vert dès qu'un encodeur diffuse, rouge en cas de souci. Un encodeur
/// arrêté exprès n'en est pas un.
fn encoders_color(s: &RemoteStatus) -> egui::Color32 {
    if s.encoders_bad { BAD() } else if s.encoders_active > 0 { OK() } else { SOFT() }
}

fn bar() -> egui::Frame {
    egui::Frame::none().fill(PANEL()).inner_margin(egui::Margin::symmetric(16.0, 0.0))
}

/// Message centré d'une vue sans données.
pub fn empty(ui: &mut Ui, ic: Icon, text: &str) {
    ui.add_space(ui.available_height() * 0.3);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(glyph(ic)).font(icons(40.0)).color(icon_color(ic).gamma_multiply(0.6)));
        ui.add_space(6.0);
        ui.label(RichText::new(text).font(reg(13.0)).color(MUTED()));
    });
}

impl App {
    /// Messages envoyés par les actions de RT One. Le compte à rebours continue entre deux nouvelles.
    fn notices(&mut self, ctx: &egui::Context) {
        let Some((s, at)) = self.status.as_ref().filter(|_| self.connected) else { return };
        let gone = at.elapsed().as_secs() as u32;
        let list: Vec<_> = s.notices.iter().filter(|n| !self.read.contains(&n.id)).map(|n| rt_bricks::command::Notice { left: n.left.map(|l| l.saturating_sub(gone)), ..n.clone() }).collect();
        if !list.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        if let Some(id) = rt_bricks::action_list::notices(ctx, &list) {
            self.read.push(id);
        }
    }

    /// Micro perdu en parlant : dit par-dessus la page, quelle qu'elle soit.
    fn mic_window(&mut self, ctx: &egui::Context) {
        let Some(text) = self.mic_alert.clone() else { return };
        egui::Area::new(egui::Id::new("mic_alert")).order(egui::Order::Foreground).anchor(Align2::CENTER_TOP, vec2(0.0, 64.0)).show(ctx, |ui| {
            egui::Frame::none().fill(PANEL()).stroke(Stroke::new(2.0_f32, BAD())).rounding(10.0).inner_margin(egui::Margin::same(14.0)).show(ui, |ui| {
                ui.set_max_width(560.0);
                ui.horizontal(|ui| {
                    ui.allocate_ui(vec2(420.0, 34.0), |ui| ui.add(egui::Label::new(RichText::new(format!("{G_WARNING}  {text}")).font(bold(13.5)).color(BAD())).wrap()));
                    if btn(ui, Look::Danger, t!("J'ai compris"), vec2(110.0, 34.0), true).clicked() {
                        self.mic_alert = None;
                    }
                });
            });
        });
    }

    fn chat_window(&mut self, ctx: &egui::Context) {
        if !self.chat_open {
            return;
        }
        let mut open = self.chat_open;
        let mut send = false;
        let connected = self.connected;
        let me = self.me.username.clone();
        // Une vraie fenêtre, à part, comme dans RT One.
        rt_bricks::dialog::dialog(t!("Chat studio — RT Link / RT One"), vec2(420.0, 480.0))
            .id(egui::Id::new("rtlink_chat_win"))
            .resizable(vec2(300.0, 260.0))
            .standalone()
            .quiet(self.chat_auto)
            .open(&mut open)
            .show(ctx, |ui| {
                if !connected {
                    note(ui, t!("Connectez-vous à RT One pour envoyer et recevoir des messages."));
                }
                let input_h = 44.0 + 32.0 * self.chat_lost.len().min(3) as f32;
                let scroll_h = (ui.available_height() - input_h).max(80.0);
                egui::ScrollArea::vertical()
                    .id_salt("rtlink_chat_scroll")
                    .max_height(scroll_h)
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.chat_messages.is_empty() {
                            note(ui, t!("Aucun message pour l'instant."));
                        }
                        for m in &self.chat_messages {
                            let mine = !me.is_empty() && m.from == me;
                            let col = if mine { ACCENT_TEXT() } else { OK() };
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                ui.label(RichText::new(&m.time).font(mono(10.5)).color(MUTED()));
                                ui.label(RichText::new(format!("{} :", m.from)).font(bold(11.5)).color(col));
                                ui.label(RichText::new(&m.text).font(reg(12.0)).color(TEXT()));
                            });
                            ui.add_space(3.0);
                        }
                    });
                ui.separator();
                let (mut again, mut forget) = (None, None);
                for (i, t) in self.chat_lost.iter().enumerate().take(3) {
                    ui.horizontal(|ui| {
                        if btn(ui, Look::Ghost, G_X, vec2(24.0, 24.0), true).on_hover_text(t!("Oublier ce message")).clicked() {
                            forget = Some(i);
                        }
                        if btn(ui, Look::Neutral, t!("Renvoyer"), vec2(0.0, 24.0), connected).clicked() {
                            again = Some(i);
                        }
                        ui.add(egui::Label::new(RichText::new(tf!("Pas envoyé : {t}")).font(reg(12.0)).color(BAD())).truncate()).on_hover_text(t);
                    });
                }
                if let Some(i) = again {
                    self.api.send_chat(self.chat_lost.remove(i));
                } else if let Some(i) = forget {
                    self.chat_lost.remove(i);
                }
                ui.horizontal(|ui| {
                    let fw = (ui.available_width() - 96.0).max(120.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.chat_input)
                            .desired_width(fw)
                            .hint_text(t!("Écrire un message...")),
                    );
                    if connected && resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        send = true;
                        resp.request_focus();
                    }
                    if btn(ui, Look::Primary, t!("Envoyer"), vec2(80.0, 28.0), connected && !self.chat_input.trim().is_empty()).clicked() {
                        send = true;
                    }
                });
            });
        if send {
            let text = self.chat_input.trim().to_string();
            if !text.is_empty() {
                self.api.send_chat(text);
                self.chat_input.clear();
            }
        }
        self.chat_open = open;
        self.chat_auto &= open;
        if self.chat_open {
            self.chat_unread = 0;
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        // Clics simulés avant une capture, un toutes les vingt images.
        let Some(k) = self.frame.checked_sub(120) else { return };
        if let Some((pos, button)) = self.shot.clicks.get((k / 20) as usize).copied() {
            match k % 20 {
                0 => raw.events.push(egui::Event::PointerMoved(pos)),
                n @ (2 | 4) => raw.events.push(egui::Event::PointerButton { pos, button, pressed: n == 2, modifiers: Default::default() }),
                _ => {}
            }
        }
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        // Dans la configuration, la langue et le thème choisis se voient avant « Sauver ».
        crate::i18n::set(if self.view == View::Config { &self.form.lang } else { &self.cfg.lang });
        self.tick();
        if self.shot.path.is_some() {
            ctx.set_embed_viewports(true);
        }
        set_theme(ctx, if self.view == View::Config { &self.form.theme } else { &self.cfg.theme });
        self.top_bar(ctx);
        self.status_bar(ctx);
        self.nav(ctx);
        let margin = egui::Margin { left: 16.0, right: 12.0, top: 12.0, bottom: 6.0 };
        egui::CentralPanel::default().frame(egui::Frame::none().fill(BG()).inner_margin(margin)).show(ctx, |ui| match self.view {
            View::Live => self.live_view(ui),
            View::Songs => self.songs_view(ui),
            View::Jingles => self.jingles_view(ui),
            View::Playlists => self.playlist_view(ui),
            View::Ads => self.ads_view(ui),
            View::News => self.news_view(ui),
            View::Events => self.events_view(ui),
            View::Streams => self.streams_view(ui),
            View::Config => self.config_view(ui),
        });
        self.insert_windows(ctx);
        self.on_air(|a| a.insert_windows(ctx));
        self.air_windows(ctx);
        self.brick_windows(ctx);
        self.adding_windows(ctx);
        self.cue_window(ctx);
        self.notices(ctx);
        self.chat_window(ctx);
        self.mic_window(ctx);
        self.ai_window(ctx);
        self.news_windows(ctx);
        self.settings_later &= self.view != View::Config && self.form_dirty();
        if self.view != View::Config && self.confirm.is_none() && !self.news.closing() && !self.settings_later && self.form_dirty() {
            self.confirm = Some(Confirm::Settings(false));
        }
        self.confirm_window(ctx);
        self.update_window(ctx);
        self.air_send(ctx);
        // L'accord vaut pour les questions posées à la suite, pas pour la prochaine fermeture.
        if self.confirm.is_none() && !self.news.closing() {
            self.stop_ok = self.stop_ok.saturating_sub(1);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            let unsent = self.pending_sounds();
            let going = if self.stop_ok > 0 { vec![] } else { self.going(true) };
            if self.confirm.as_ref().is_some_and(|c| !matches!(c, Confirm::Resume { .. })) {
                // Une question est déjà à l'écran : elle passe d'abord.
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if !going.is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm = Some(Confirm::Stop(Next::Quit, going));
            } else if self.form_dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm = Some(Confirm::Settings(true));
            } else if self.adding.missing() > 0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm = Some(Confirm::Adding(self.adding.missing()));
            } else if self.news.unsaved() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                if !self.news_flush(Next::Quit) {
                    self.confirm = Some(Confirm::News(Next::Quit));
                }
            } else if !unsent.is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm = Some(Confirm::UnsentOnClose(
                    unsent.iter().map(|(p, _)| crate::bridge::file_name(p).to_string()).collect(),
                ));
            } else if self.ple.dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm = Some(Confirm::Discard(Next::Quit));
            }
        }
        if self.allow_close && self.shot.path.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        self.take_shot(ctx);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        log::log("INFO", "RT Link fermé");
        self.live.leave();
        crate::draft::over().ok();
        // Une prise en cours est terminée proprement, et reste dans le dossier des voix.
        self.br.one.close_all();
        self.br.one.finish_recording();
        if let Some(id) = self.ple.reserved().filter(|_| self.connected) {
            self.api.unlock_now(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Se déconnecter pendant le Direct demande d'abord ; un droit retiré rend la réservation.
    #[test]
    fn deconnexion_pendant_le_direct() {
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-chat"));
        let mut a = App::new(egui::Context::default(), Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        a.want = true;
        a.live.want_connected = true;
        a.ask(Next::Disconnect);
        assert!(a.want && matches!(&a.confirm, Some(Confirm::Stop(Next::Disconnect, l)) if l.len() == 1));
        a.confirm = None;
        a.stop_ok = 5;
        a.ask(Next::Disconnect);
        assert!(!a.want && a.confirm.is_none() && !a.live.wanted());

        // Un message d'action fermé, puis RT One redémarré : le nouveau numéro 1 se voit.
        a.read = vec![1, 2];
        let s = RemoteStatus { notices: vec![rt_bricks::command::Notice { id: 2, ..Default::default() }], ..Default::default() };
        a.connected = true;
        a.receive(Msg::Status(Ok((s, Me::default()))));
        assert_eq!(a.read, [2]);
        // Playlists élaborées puis supprimées : la liste ne les attend plus.
        a.ple.only = Some([4, 5].into());
        a.receive(Msg::Many { ids: vec![4], deleted: true, res: Ok(()) });
        assert_eq!(a.ple.only, Some([5].into()));
        a.receive(Msg::Changed { id: 5, done: String::new(), gone: true, res: Ok(()) });
        assert_eq!(a.ple.only, None);
        // Des messages de chat qui ne partent pas restent là, tous.
        for t in ["Bonjour", "Tu es là ?"] {
            a.receive(Msg::ChatSent { text: t.into(), res: Err(ApiErr { msg: "x".into(), ..Default::default() }) });
        }
        assert_eq!(a.chat_lost, ["Bonjour", "Tu es là ?"]);
    }

    /// La base change dans RT One : relue une fois le calme revenu ; un verrou se voit sans rien relire.
    #[test]
    fn catalogue_suivi_tout_seul() {
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-chat"));
        let mut a = App::new(egui::Context::default(), Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        let status = |a: &mut App, base_no, locked: Vec<(u64, String)>| a.receive(Msg::Status(Ok((RemoteStatus { base_no, locked: Some(locked), chat_last: Some(0), ..Default::default() }, Me::default()))));
        status(&mut a, 5, vec![]);
        assert!(a.connected && a.cat_busy && a.base_moved.is_none());
        let p = RemotePlaylistSummary { id: 7, ..Default::default() };
        a.receive(Msg::Catalog(Ok(RemoteCatalog { no: "x".into(), playlists: vec![p], ..Default::default() })));
        status(&mut a, 5, vec![(7, "Zoé".into())]);
        assert!(a.cat.playlists[0].locked_by.as_deref() == Some("Zoé") && !a.cat_busy);
        status(&mut a, 6, vec![]);
        a.follow_base();
        assert!(a.cat.playlists[0].locked_by.is_none() && !a.cat_busy, "pas tout de suite");
        let ago = Instant::now().checked_sub(Duration::from_secs(4)).unwrap();
        a.base_moved = Some((ago, ago));
        a.follow_base();
        assert!(a.cat_busy && a.quiet && a.base_moved.is_none());
        a.msg = "Avant".into();
        a.receive(Msg::Catalog(Ok(RemoteCatalog { no: "x".into(), same: true, ..Default::default() })));
        assert!(a.cat.playlists.len() == 1 && a.msg == "Avant", "inchangé : la liste reste");
        // Une lecture ratée est refaite.
        a.cat_busy = true;
        a.receive(Msg::Catalog(Err(ApiErr { msg: "x".into(), ..Default::default() })));
        a.cat_failed = Instant::now().checked_sub(Duration::from_secs(11));
        a.follow_base();
        assert!(a.cat_busy);
        a.disconnect();
    }

    /// Playlist prise par un collègue : elle s'ouvre à la modification dès qu'il la rend.
    #[test]
    fn lecture_seule_puis_libre() {
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-chat"));
        let mut a = App::new(egui::Context::default(), Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        (a.connected, a.ple.perm) = (true, Perm::ALL);
        a.ple.loading = Some(7);
        let p = serde_json::json!({ "id": 7, "rev": 1, "kind": "Scheduled", "title": "Matin", "items": [] });
        a.playlist_opened(Some("Modifiée par Zoé".into()), Ok(p));
        let locked = |a: &mut App, res| a.receive(Msg::Locked { id: 7, res });
        locked(&mut a, Err(ApiErr { code: 409, msg: "Modifiée par Paul".into(), ..Default::default() }));
        assert!(a.ple.held.as_deref() == Some("Modifiée par Paul") && a.confirm.is_none());
        locked(&mut a, Ok(()));
        assert!(a.ple.loading == Some(7) && a.ple.held.is_none(), "rouverte");
        a.disconnect();
    }

    #[test]
    fn chat_ouvert_a_l_arrivee_d_un_message() {
        // Des réglages vides : jamais ceux de ce PC.
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-chat"));
        let mut a = App::new(egui::Context::default(), Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        a.me.username = "Léa".into();
        let m = |id: u64, from: &str| ChatMessage { id, from: from.into(), text: format!("{from} {id}"), ..Default::default() };
        let got = |a: &mut App, last_id, messages| a.receive(Msg::Chat(Ok(ChatReply { messages, last_id })));
        // L'historique lu en arrivant n'ouvre rien.
        got(&mut a, 2, vec![m(1, "RT One"), m(2, "Zoé")]);
        assert!(!a.chat_open && a.chat_unread == 2 && a.chat_messages.len() == 2);
        // Son propre message non plus, même relu ensuite, et il ne cache pas celui écrit juste avant.
        a.chat_unread = 0;
        a.receive(Msg::ChatSent { text: String::new(), res: Ok(m(3, "Léa")) });
        got(&mut a, 3, vec![m(3, "Léa")]);
        assert!(!a.chat_open && a.chat_messages.len() == 3);
        a.receive(Msg::ChatSent { text: String::new(), res: Ok(m(5, "Léa")) });
        got(&mut a, 5, vec![m(4, "RT One"), m(5, "Léa")]);
        assert!(a.chat_open && a.chat_auto && a.chat_messages.iter().map(|m| m.id).eq(1..=5));
        // RT One relancé : il numérote de nouveau à partir de 1.
        a.chat_open = false;
        got(&mut a, 1, vec![]);
        assert!(!a.chat_open && a.chat_messages.len() == 5);
        got(&mut a, 1, vec![m(1, "RT One")]);
        assert!(a.chat_open && a.chat_messages.len() == 6);
    }

    /// Un compte limité à certaines playlists ne voit que celles-là dans l'éditeur ; la file à l'antenne n'est pas limitée.
    #[test]
    fn playlists_du_compte() {
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-chat"));
        let ctx = egui::Context::default();
        rt_bricks::theme::install(&ctx);
        let mut a = App::new(ctx.clone(), Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        let p = |id, kind: &str, title: &str| RemotePlaylistSummary { id, kind: kind.into(), title: title.into(), ..Default::default() };
        let playlists = vec![p(1, "scheduled", "Matin"), p(2, "scheduled", "Soir"), p(3, "template", "Rock"), p(4, "template", "Jazz"), p(5, "archived", "Vieille")];
        a.cat = Rc::new(RemoteCatalog { playlists, ..Default::default() });
        a.ple.new_list("Scheduled");
        let seen = |a: &mut App| {
            let mut all = String::new();
            for _ in 0..3 {
                all.clear();
                let out = ctx.run(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 900.0))), ..Default::default() }, |ctx| {
                    ctx.set_embed_viewports(true);
                    egui::CentralPanel::default().show(ctx, |ui| a.playlist_view(ui));
                    a.insert_windows(ctx);
                });
                for s in out.shapes {
                    if let egui::Shape::Text(t) = s.shape {
                        all += t.galley.text();
                        all.push('\n');
                    }
                }
            }
            ["Matin", "Soir", "Rock", "Jazz", "Vieille"].into_iter().filter(|n| all.lines().any(|l| l == *n)).collect::<Vec<_>>()
        };
        assert_eq!(seen(&mut a), ["Matin", "Soir"], "sans limite : tout");
        a.account(Me { playlists: Perm::ALL, only: vec![2, 3], ..Default::default() });
        assert_eq!(seen(&mut a), ["Soir"]);
        a.ple.tab = 1;
        assert_eq!(seen(&mut a), ["Rock"]);
        a.ple.tab = 2;
        assert!(seen(&mut a).is_empty());
        // La fenêtre « Insérer un modèle ».
        a.ple.win = Some(crate::editor::Win::Template(0));
        assert_eq!(seen(&mut a), ["Rock"]);
        // Limitée même sans droit de modifier ; une playlist qu'il vient de créer s'ajoute.
        a.ple.win = None;
        a.ple.tab = 0;
        a.account(Me { only: vec![2, 3], ..Default::default() });
        assert_eq!(seen(&mut a), ["Soir"]);
        a.created(&[1]);
        assert_eq!(seen(&mut a), ["Matin", "Soir"]);
        a.in_air = true;
        a.ple = crate::editor::Ple::air();
        a.ple.perm = Perm::ALL;
        a.ple.win = Some(crate::editor::Win::Template(0));
        a.ple.tab = 2;
        assert_eq!(seen(&mut a), ["Rock", "Jazz", "Vieille"]);
    }
}
