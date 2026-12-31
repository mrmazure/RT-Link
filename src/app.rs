//! Ce que fait le standard : lignes, comptes, journal, annuaire, sauvegardes. Le dessin est dans `views`.

use crate::audio::{Ask, Audio, MAX_LINES};
use crate::cfg_view::CfgPage;
use crate::config::{AppConfig, Contacts, Record, Store};
use crate::i18n::{show, tr};
use crate::media::{lock, Media};
use crate::model::{clean_number, CallerInfo, LineState, PhoneLine};
use crate::sip::{self, Cmd, Event, Reg};
use crate::theme::{set_theme, Vu};
use chrono::Local;
use egui::{Context, ViewportCommand};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Standard,
    Dial,
    Contacts,
    Journal,
    Config,
}

/// Question posée au milieu de l'écran.
#[derive(Clone, PartialEq)]
pub enum Confirm {
    DropContact(String),
    ClearJournal,
    DropAccount(u64),
    Restore(PathBuf),
    Quit,
}

#[derive(Default)]
pub struct Vus {
    pub on_air: Vu,
    pub on_air_in: Vu,
    pub off_air: Vu,
    pub off_air_in: Vu,
    pub lines: [Vu; MAX_LINES],
    pub reduction: f32,
}

/// Fiche de l'annuaire en cours de modification.
#[derive(Clone, Default)]
pub struct ContactDraft {
    /// Le numéro d'origine, vide pour une nouvelle fiche.
    pub from: String,
    pub number: String,
    pub c: crate::config::Contact,
}

/// Résultat d'un travail fait à côté, pour ne pas figer l'écran.
pub enum Done {
    Backup(Result<PathBuf, String>),
    BackupFolder(PathBuf),
    RestoreFile(PathBuf),
    Export(Result<PathBuf, String>),
}

pub struct App {
    pub cfg: AppConfig,
    /// Réglages en cours de modification dans la Configuration.
    pub draft: AppConfig,
    pub store: Store,
    pub contacts: Contacts,
    pub journal: Vec<Record>,
    /// Changent avec le journal et l'annuaire : les listes affichées ne sont refaites qu'à ce moment.
    pub journal_rev: u64,
    pub book_rev: u64,
    pub journal_list: (String, Vec<usize>),
    pub book_list: (String, Vec<String>),
    pub lines: Vec<PhoneLine>,
    pub selected: usize,
    pub view: View,
    pub page: CfgPage,
    pub audio: Audio,
    sip: Vec<sip::Line>,
    /// Comptes fermés, le temps qu'ils raccrochent et se désinscrivent.
    closing: Vec<sip::Line>,
    pub regs: HashMap<u64, (Reg, String)>,
    pub sip_log: Vec<String>,
    events: Receiver<Event>,
    out: sip::Out,
    pub done: Receiver<Done>,
    pub done_tx: Sender<Done>,

    pub number: String,
    pub dial_account: Option<u64>,
    pub dial_line: Option<usize>,
    pub search: String,
    pub journal_search: String,
    pub journal_kind: u8,
    pub editing: Option<ContactDraft>,
    /// L'appel dont le clavier de touches est ouvert.
    pub keys_open: Option<u64>,
    pub account_open: Option<u64>,
    pub show_password: bool,
    pub missed: usize,
    pub confirm: Option<Confirm>,

    pub vus: Vus,
    pub status: String,
    pub status_bad: bool,
    pub start: Instant,
    tests: usize,
    pub backup_busy: bool,
    pub backup_last: Option<chrono::NaiveDateTime>,
    pub backup_count: usize,
    pub backup_error: String,
    backup_look: Instant,
    /// Pas de nouvel essai avant, après un échec.
    backup_wait: Option<Instant>,
    /// Appels dont l'alerte a été écartée à la main.
    pub hushed: Vec<u64>,
    pub quitting: bool,
    pub focused: bool,
    pub minimized: bool,
    attention: bool,
    /// Heure d'un appel d'essai demandé d'avance.
    pub trial: Option<Instant>,
    pub updater: crate::updater::Updater,
    /// Nouvelle version trouvée au lancement, pas encore montrée ou écartée.
    pub update_notice: Option<crate::updater::UpdateInfo>,
}

/// Le numéro d'un appel d'essai commence ici : jamais confondu avec un vrai.
const FAKE: u64 = 1 << 60;

impl App {
    pub fn new(ctx: &Context, store: Store) -> Self {
        let mut store = store;
        let cfg = store.load_config();
        set_theme(ctx, &cfg.theme);
        let contacts = store.load_contacts();
        let mut journal = store.load_journal();
        if let Err(e) = store.purge(&mut journal, cfg.log.days, Local::now().timestamp()) {
            store.trouble.push(e);
        }
        let c = ctx.clone();
        let audio = Audio::start(&cfg.audio, &cfg.dsp, move || c.request_repaint());
        let (tx, events) = channel();
        let (tx, c) = (std::sync::Mutex::new(tx), ctx.clone());
        let out: sip::Out = Arc::new(move |e| {
            let _ = lock(&tx).send(e);
            c.request_repaint();
        });
        let (done_tx, done) = channel();
        let mut a = Self {
            draft: cfg.clone(),
            lines: vec![PhoneLine::default(); cfg.line_count],
            cfg,
            contacts,
            journal,
            journal_rev: 0,
            book_rev: 0,
            journal_list: Default::default(),
            book_list: Default::default(),
            selected: 0,
            view: View::Standard,
            page: CfgPage::General,
            audio,
            sip: vec![],
            closing: vec![],
            regs: HashMap::new(),
            sip_log: vec![],
            events,
            out,
            done,
            done_tx,
            number: String::new(),
            dial_account: None,
            dial_line: None,
            search: String::new(),
            journal_search: String::new(),
            journal_kind: 0,
            editing: None,
            keys_open: None,
            account_open: None,
            show_password: false,
            missed: 0,
            confirm: None,
            vus: Vus::default(),
            status: t!("Prêt").into(),
            status_bad: false,
            start: Instant::now(),
            tests: 0,
            backup_busy: false,
            backup_last: None,
            backup_count: 0,
            backup_error: String::new(),
            backup_look: Instant::now(),
            backup_wait: None,
            hushed: vec![],
            quitting: false,
            focused: true,
            minimized: false,
            attention: false,
            trial: None,
            updater: Default::default(),
            update_notice: None,
            store,
        };
        a.look_backups();
        if a.cfg.accounts.is_empty() {
            a.say(t!("Aucun compte VoIP : ajoutez-en un dans Configuration, Comptes VoIP"), false);
        }
        if !a.store.trouble.is_empty() {
            a.say(a.store.trouble.join("  ·  "), true);
        }
        a.sync_accounts();
        a
    }

    pub fn say(&mut self, s: impl Into<String>, bad: bool) {
        self.status = s.into();
        self.status_bad = bad;
        if bad {
            self.log(&self.status.clone());
        }
    }

    fn log(&mut self, s: &str) {
        self.sip_log.push(format!("{}  {s}", Local::now().format("%H:%M:%S")));
        if self.sip_log.len() > 400 {
            self.sip_log.drain(..100);
        }
    }

    pub fn dirty(&self) -> bool {
        self.draft != self.cfg
    }

    pub fn busy(&self) -> bool {
        self.lines.iter().any(|l| l.state != LineState::Idle)
    }

    pub fn ringing(&self) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.lines.len()).filter(|i| self.lines[*i].state == LineState::Ringing).collect();
        v.sort_by_key(|i| self.lines[*i].since);
        v
    }

    // ------------------------------------------------------------ comptes

    /// Ouvre, ferme ou rouvre les comptes selon les réglages. Un compte en communication attend la fin de l'appel.
    fn sync_accounts(&mut self) {
        self.closing.iter_mut().filter(|l| l.finished()).for_each(|l| l.wait());
        self.closing.retain(|l| !l.finished());
        let mut i = 0;
        while i < self.sip.len() {
            let a = &self.sip[i].account;
            let same = self.cfg.account(a.id).is_some_and(|b| b.usable() && same_line(a, b));
            let calling = self.lines.iter().any(|l| l.state != LineState::Idle && l.account == a.id);
            if same || calling {
                i += 1;
            } else {
                let l = self.sip.remove(i);
                l.stop();
                self.regs.remove(&l.account.id);
                self.closing.push(l);
            }
        }
        for a in self.cfg.accounts.iter().filter(|a| a.usable()) {
            let known = |v: &[sip::Line]| v.iter().any(|l| l.account.id == a.id);
            if !known(&self.sip) && !known(&self.closing) {
                self.sip.push(sip::Line::open(a.clone(), self.out.clone()));
            }
        }
    }

    pub fn reg(&self, id: u64) -> (Reg, String) {
        let (r, text) = self.regs.get(&id).cloned().unwrap_or((Reg::Off, k!("Désactivé").into()));
        (r, show(&text))
    }

    /// Faux si le compte n'est pas ouvert, par exemple pendant qu'il se reconnecte.
    fn command(&self, account: u64, c: Cmd) -> bool {
        self.sip.iter().find(|l| l.account.id == account).is_some_and(|l| l.send(c))
    }

    fn poll(&mut self) {
        while let Ok(e) = self.events.try_recv() {
            match e {
                Event::Reg { account, state, text } => {
                    if self.sip.iter().any(|l| l.account.id == account) {
                        self.regs.insert(account, (state, text));
                    }
                }
                Event::Log { account, text } => {
                    let name = self.cfg.account(account).map_or_else(String::new, |a| a.label());
                    self.log(&format!("[{name}] {text}"));
                }
                Event::Warn { text } => self.say(text, true),
                Event::Incoming { account, call, number, name, media } => self.incoming(account, call, number, name, Some(media)),
                Event::Progress { call } => {
                    if let Some(i) = self.find(call) {
                        self.say(tf!("Ligne {} : ça sonne chez {}", i + 1, self.lines[i].caller.title()), false);
                    }
                }
                Event::Connected { call } => {
                    if let Some(i) = self.find(call).filter(|i| self.lines[*i].state == LineState::Dialing) {
                        self.lines[i].answered = Some(Instant::now());
                        self.off_air(i);
                    }
                }
                Event::Ended { call, reason } => {
                    if let Some(i) = self.find(call) {
                        self.finish(i, &reason, self.lines[i].state == LineState::Dialing);
                    }
                }
            }
        }
    }

    fn find(&self, call: u64) -> Option<usize> {
        self.lines.iter().position(|l| l.state != LineState::Idle && l.call == call)
    }

    // ------------------------------------------------------------ appels

    fn incoming(&mut self, account: u64, call: u64, number: String, name: String, media: Option<Arc<Media>>) {
        if call < FAKE && !self.cfg.takes_calls(account) {
            self.command(account, Cmd::Hangup(call));
            self.log(t!("Appel refusé : ce compte ne prend pas les appels entrants"));
            return;
        }
        let mut caller = self.known(&number);
        if caller.name.is_empty() {
            caller.name = name;
        }
        let line = PhoneLine {
            state: LineState::Ringing,
            incoming: true,
            caller,
            call,
            account,
            since: Some(Instant::now()),
            state_since: Some(Instant::now()),
            started: Some(Local::now()),
            ..Default::default()
        };
        let who = line.caller.title();
        let Some(i) = self.lines.iter().position(|l| l.state == LineState::Idle) else {
            self.command(account, Cmd::Hangup(call));
            self.record(&line, k!("toutes les lignes étaient occupées"));
            self.say(tf!("Appel de {who} refusé : toutes les lignes sont occupées"), true);
            return;
        };
        let alone = !self.busy();
        self.lines[i] = line;
        self.audio.bus.attach(i, media);
        self.audio.bus.set(i, LineState::Ringing, false);
        if alone {
            self.selected = i;
        }
        self.say(tf!("Appel entrant sur la ligne {} : {who}", i + 1), false);
    }

    /// Une fiche remplie avec ce que l'annuaire sait de ce numéro.
    pub fn known(&self, number: &str) -> CallerInfo {
        let c = self.contacts.find(number).map(|x| x.1.clone()).unwrap_or_default();
        CallerInfo { number: number.into(), name: c.name, city: c.city, notes: c.notes, tag: c.tag, topic: String::new() }
    }

    fn go(&mut self, i: usize, st: LineState) {
        if self.lines[i].state == LineState::Ringing && st.is_connected() {
            self.command(self.lines[i].account, Cmd::Answer(self.lines[i].call));
            self.lines[i].answered = Some(Instant::now());
        }
        self.lines[i].go(st);
        self.audio.bus.set(i, st, self.lines[i].muted);
    }

    /// Parler à un auditeur hors antenne ; quand la station ne le fait pas, il attend en écoutant l'antenne.
    pub fn off_air(&mut self, i: usize) {
        if !self.cfg.audio.off_air_enabled {
            self.selected = i;
            return self.hold(i);
        }
        if self.cfg.auto_hold_previous_off_air {
            for k in 0..self.lines.len() {
                if k != i && self.lines[k].state == LineState::OffAir {
                    self.go(k, LineState::Hold);
                }
            }
        }
        self.go(i, LineState::OffAir);
        self.selected = i;
        self.say(tf!("Ligne {} : vous parlez à {}, hors antenne", i + 1, self.lines[i].caller.title()), false);
    }

    pub fn on_air(&mut self, i: usize) {
        self.go(i, LineState::OnAir);
        self.selected = i;
        self.say(tf!("Ligne {} : {} est à l'antenne", i + 1, self.lines[i].caller.title()), false);
    }

    pub fn hold(&mut self, i: usize) {
        // Décroché à l'instant : la fiche à remplir est la sienne.
        if self.lines[i].state == LineState::Ringing {
            self.selected = i;
        }
        self.go(i, LineState::Hold);
        self.say(tf!("Ligne {} : {} attend et entend l'antenne", i + 1, self.lines[i].caller.title()), false);
    }

    pub fn mute(&mut self, i: usize) {
        self.lines[i].muted = !self.lines[i].muted;
        self.audio.bus.set(i, self.lines[i].state, self.lines[i].muted);
    }

    pub fn hangup(&mut self, i: usize) {
        self.command(self.lines[i].account, Cmd::Hangup(self.lines[i].call));
        let why = if self.lines[i].state == LineState::Ringing { k!("refusé") } else { k!("raccroché par le standard") };
        self.finish(i, why, false);
    }

    /// Dit la fin d'un appel et libère sa ligne. Le journal vient après : s'il ne s'écrit pas, c'est cela qu'il faut lire.
    fn finish(&mut self, i: usize, end: &str, bad: bool) {
        let (who, reason) = (self.lines[i].caller.title(), show(end));
        self.say(tf!("Ligne {} : {who}, {reason}", i + 1), bad);
        self.close(i, end);
    }

    fn close(&mut self, i: usize, reason: &str) {
        let mut l = std::mem::take(&mut self.lines[i]);
        self.audio.bus.set(i, LineState::Idle, false);
        self.hushed.retain(|c| *c != l.call);
        l.go(LineState::Idle);
        self.record(&l, reason);
    }

    fn record(&mut self, l: &PhoneLine, reason: &str) {
        let missed = l.incoming && l.answered.is_none() && !matches!(reason, "refusé" | "pris sur un autre poste");
        // Les appels d'essai ne sont pas de vrais appels.
        if !self.cfg.log.enabled || l.call >= FAKE {
            return;
        }
        if missed && self.view != View::Journal {
            self.missed += 1;
        }
        let notes = l.caller.notes.trim();
        let kept = self.contacts.find(&l.caller.number).is_some_and(|c| c.1.notes.trim() == notes);
        let r = Record {
            at: l.started.map_or_else(|| Local::now().timestamp(), |t| t.timestamp()),
            incoming: l.incoming,
            answered: l.answered.is_some(),
            number: l.caller.number.clone(),
            name: l.caller.name.trim().into(),
            city: l.caller.city.trim().into(),
            topic: l.caller.topic.trim().into(),
            tag: l.caller.tag.clone(),
            account: self.cfg.account(l.account).map_or_else(String::new, |a| a.label()),
            talk_sec: l.answered.map_or(0, |t| t.elapsed().as_secs()),
            on_air_sec: l.on_air_sec.round() as u64,
            end: reason.into(),
            notes: if kept { String::new() } else { notes.into() },
        };
        if let Err(e) = self.store.add_record(&r) {
            self.say(e, true);
        }
        self.journal.insert(0, r);
        self.journal_rev += 1;
    }

    pub fn free_line(&self) -> Option<usize> {
        self.dial_line.filter(|i| self.lines.get(*i).is_some_and(|l| l.state == LineState::Idle)).or_else(|| self.lines.iter().position(|l| l.state == LineState::Idle))
    }

    /// Le compte par lequel partira le prochain appel.
    pub fn from_account(&self) -> Option<u64> {
        self.dial_account.filter(|i| self.cfg.account(*i).is_some_and(|a| a.usable())).or_else(|| self.cfg.caller_account())
    }

    pub fn dial(&mut self, raw: &str) {
        let number = clean_number(raw);
        if number.is_empty() {
            return self.say(t!("Composez d'abord un numéro"), true);
        }
        let Some(account) = self.from_account() else {
            return self.say(t!("Aucun compte VoIP actif pour appeler : voir Configuration, Comptes VoIP"), true);
        };
        let Some(i) = self.free_line() else {
            return self.say(t!("Toutes les lignes sont occupées"), true);
        };
        let base = self.cfg.account(account).map_or(16_000, |a| a.rtp_port_start);
        let media = match Media::new(base) {
            Ok(m) => m,
            Err(e) => return self.say(e, true),
        };
        let call = sip::next_call();
        self.lines[i] = PhoneLine {
            state: LineState::Dialing,
            caller: self.known(&number),
            call,
            account,
            since: Some(Instant::now()),
            state_since: Some(Instant::now()),
            started: Some(Local::now()),
            ..Default::default()
        };
        self.audio.bus.attach(i, Some(media.clone()));
        self.audio.bus.set(i, LineState::Dialing, false);
        self.say(tf!("Ligne {} : appel de {}", i + 1, self.lines[i].caller.title()), false);
        if !self.command(account, Cmd::Dial { call, number, media }) {
            // Le numéro reste composé, prêt à rappeler.
            return self.finish(i, k!("compte pas encore connecté"), true);
        }
        (self.selected, self.view) = (i, View::Standard);
        (self.dial_line, self.dial_account) = (None, None);
        self.number.clear();
    }

    /// Une touche pendant l'appel : serveurs vocaux, codes de conférence.
    pub fn press(&mut self, i: usize, k: char) {
        self.audio.bus.press(i, k);
        self.lines[i].keys.push(k);
    }

    /// Un faux appel, pour s'exercer sans téléphone.
    pub fn test_call(&mut self) {
        const WHO: [(&str, &str, &str, &str); 6] = [
            ("0639980001", "Camille", "Lyon", k!("Participe au quiz du matin")),
            ("0639980002", "Marc", "Marseille", k!("Réagit au débat sur les transports")),
            ("0639980003", "Sophie", "Bordeaux", k!("Dédicace pour les 30 ans de Lucas")),
            ("0639980004", "Karim", "Lille", k!("Bouchon sur la rocade nord")),
            ("0639980005", "Élodie", "Toulouse", k!("Question pour l'invité")),
            ("0639980006", "Paul", "Nantes", k!("Gros orage en cours")),
        ];
        let (n, name, city, topic) = WHO[self.tests % WHO.len()];
        self.tests += 1;
        let call = FAKE + self.tests as u64;
        self.incoming(0, call, n.into(), name.into(), None);
        if let Some(i) = self.find(call) {
            (self.lines[i].caller.city, self.lines[i].caller.topic) = (city.into(), tr(topic).into());
        }
    }

    pub fn is_test(&self, i: usize) -> bool {
        self.lines[i].call >= FAKE
    }

    // ------------------------------------------------------------ annuaire et réglages

    pub fn save_contacts(&mut self) {
        self.book_rev += 1;
        if let Err(e) = self.store.save_contacts(&self.contacts) {
            self.say(e, true);
        }
    }

    /// Garde la fiche de l'appel en cours dans l'annuaire.
    pub fn keep_caller(&mut self, i: usize) {
        let c = self.lines[i].caller.clone();
        if c.number.is_empty() {
            return;
        }
        let key = self.contacts.find(&c.number).map_or_else(|| c.number.clone(), |x| x.0.clone());
        let new = crate::config::Contact { name: c.name.trim().into(), city: c.city.trim().into(), notes: c.notes, tag: c.tag };
        let old = self.contacts.entries.insert(key.clone(), new.clone());
        // La même fiche, ouverte dans l'annuaire sans y avoir touché, suit.
        if let Some(e) = self.editing.as_mut().filter(|e| e.from == key && Some(&e.c) == old.as_ref()) {
            e.c = new;
        }
        self.save_contacts();
        self.say(t!("Fiche gardée dans l'annuaire"), false);
    }

    /// Fait entendre tout de suite les réglages en cours, avant même « Sauver ».
    pub fn preview(&mut self, ctx: &Context) {
        if crate::i18n::set(&self.draft.lang) {
            self.say(t!("Prêt"), false);
        }
        set_theme(ctx, &self.draft.theme);
        self.audio.bus.configure(&self.draft.audio, &self.draft.dsp);
    }

    pub fn save_draft(&mut self, ctx: &Context) {
        self.draft.tidy();
        let devices = {
            let (a, b) = (&self.cfg.audio, &self.draft.audio);
            (&a.on_air_out, &a.on_air_in, &a.off_air_out, &a.off_air_in, a.off_air_enabled) != (&b.on_air_out, &b.on_air_in, &b.off_air_out, &b.off_air_in, b.off_air_enabled)
        };
        self.cfg = self.draft.clone();
        self.preview(ctx);
        if devices {
            self.audio.ask(Ask::Devices(Box::new(self.cfg.audio.clone())));
        }
        if !self.cfg.audio.off_air_enabled {
            // Personne ne reste dans un état qui n'a plus de bouton.
            for i in 0..self.lines.len() {
                if self.lines[i].state == LineState::OffAir {
                    self.hold(i);
                }
            }
        }
        crate::ping::set_enabled(self.cfg.usage_stats);
        self.fit_lines();
        self.sync_accounts();
        self.look_backups();
        match self.store.save_config(&self.cfg) {
            Ok(()) => self.say(t!("Configuration sauvée"), false),
            Err(e) => self.say(e, true),
        }
        self.purge();
    }

    fn purge(&mut self) {
        match self.store.purge(&mut self.journal, self.cfg.log.days, Local::now().timestamp()) {
            Ok(0) => {}
            Ok(_) => self.journal_rev += 1,
            Err(e) => self.say(e, true),
        }
    }

    pub fn cancel_draft(&mut self, ctx: &Context) {
        self.draft = self.cfg.clone();
        self.preview(ctx);
    }

    /// Ajoute ou retire des lignes. Une ligne en communication n'est jamais retirée.
    fn fit_lines(&mut self) {
        while self.lines.len() > self.cfg.line_count && self.lines.last().is_some_and(|l| l.state == LineState::Idle) {
            self.lines.pop();
        }
        while self.lines.len() < self.cfg.line_count {
            self.lines.push(PhoneLine::default());
        }
        self.selected = self.selected.min(self.lines.len() - 1);
    }

    pub fn toggle_ring(&mut self) {
        let on = !self.cfg.audio.ringtone_enabled;
        self.cfg.audio.ringtone_enabled = on;
        self.draft.audio.ringtone_enabled = on;
        self.audio.bus.configure(&self.draft.audio, &self.draft.dsp);
        if let Err(e) = self.store.save_config(&self.cfg) {
            self.say(e, true);
        }
    }

    // ------------------------------------------------------------ sauvegardes

    pub fn look_backups(&mut self) {
        let l = crate::backup::list(&crate::backup::folder(&self.cfg.backup, &self.store.dir));
        (self.backup_last, self.backup_count) = (l.first().map(|x| x.0), l.len());
    }

    /// Dans le dossier affiché, même pas encore sauvé. Rien n'y est effacé tant qu'il n'a pas été choisi pour de bon.
    pub fn backup_now(&mut self) {
        let mut b = self.cfg.backup.clone();
        if self.new_folder() {
            (b.folder, b.keep_days) = (self.draft.backup.folder.clone(), 0);
        }
        self.start_backup(b);
    }

    pub fn new_folder(&self) -> bool {
        self.draft.backup.folder.trim() != self.cfg.backup.folder.trim()
    }

    fn start_backup(&mut self, cfg: crate::config::BackupConfig) {
        if self.backup_busy {
            return;
        }
        self.backup_busy = true;
        let dir = self.store.dir.clone();
        self.aside(move || Some(Done::Backup(crate::backup::run(&cfg, &dir, Local::now().naive_local()))));
    }

    /// Travail à côté : un disque réseau lent ou une fenêtre de choix ne fige pas les appels.
    pub fn aside(&self, f: impl FnOnce() -> Option<Done> + Send + 'static) {
        let tx = self.done_tx.clone();
        std::thread::spawn(move || {
            if let Some(d) = f() {
                let _ = tx.send(d);
            }
        });
    }

    fn finish_work(&mut self, ctx: &Context) {
        while let Ok(d) = self.done.try_recv() {
            match d {
                Done::Backup(r) => {
                    self.backup_busy = false;
                    self.backup_error = r.as_ref().err().cloned().unwrap_or_default();
                    // Un échec ne se répète pas chaque minute : on attend un quart d'heure.
                    self.backup_wait = r.is_err().then(|| Instant::now() + Duration::from_secs(900));
                    match r {
                        Ok(p) => self.say(tf!("Sauvegarde faite : {}", p.display()), false),
                        Err(e) => self.say(e, true),
                    }
                    self.look_backups();
                }
                Done::BackupFolder(p) => self.draft.backup.folder = p.to_string_lossy().into(),
                Done::RestoreFile(p) => self.confirm = Some(Confirm::Restore(p)),
                Done::Export(Ok(p)) => self.say(tf!("Journal exporté : {}", p.display()), false),
                Done::Export(Err(e)) => self.say(tf!("Export impossible : {e}"), true),
            }
            ctx.request_repaint();
        }
        // Une fois par minute : la sauvegarde due, et le journal trop vieux.
        if self.backup_look.elapsed() > Duration::from_secs(60) {
            self.backup_look = Instant::now();
            self.look_backups();
            let wait = self.backup_wait.is_some_and(|t| t > Instant::now());
            if !wait && crate::backup::due(&self.cfg.backup, self.backup_last, Local::now().naive_local()) {
                self.start_backup(self.cfg.backup.clone());
            }
            self.purge();
        }
    }

    pub fn restore(&mut self, from: &std::path::Path, ctx: &Context) {
        match crate::backup::restore(from, &self.store.dir) {
            Ok(before) => {
                self.store.trouble.clear();
                self.cfg = self.store.load_config();
                self.draft = self.cfg.clone();
                self.contacts = self.store.load_contacts();
                self.journal = self.store.load_journal();
                (self.journal_rev, self.book_rev, self.editing) = (self.journal_rev + 1, self.book_rev + 1, None);
                self.audio.ask(Ask::Devices(Box::new(self.cfg.audio.clone())));
                self.preview(ctx);
                self.fit_lines();
                self.sync_accounts();
                self.look_backups();
                let more = self.store.trouble.join("  ·  ");
                let done = if before.is_some() { t!("Sauvegarde restaurée. L'état d'avant est gardé dans « Avant restauration »") } else { t!("Sauvegarde restaurée") };
                self.say(if more.is_empty() { done.into() } else { more.clone() }, !more.is_empty());
            }
            Err(e) => self.say(tf!("Restauration impossible : {e}"), true),
        }
    }

    // ------------------------------------------------------------ à chaque image

    pub fn tick(&mut self, ctx: &Context) {
        self.poll();
        self.sync_accounts();
        self.fit_lines();
        self.finish_work(ctx);
        if let Some(info) = self.updater.poll() {
            self.say(tf!("Nouvelle version disponible : RT Voip {}", crate::updater::display_version(&info.version)), false);
            if !self.updater.last_was_manual() {
                self.update_notice = Some(info);
            }
        }
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        let b = &self.audio.bus;
        self.vus.on_air.feed(b.on_air.take(), dt);
        self.vus.on_air_in.feed(b.on_air_in.take(), dt);
        self.vus.off_air.feed(b.off_air.take(), dt);
        self.vus.off_air_in.feed(b.off_air_in.take(), dt);
        for (v, l) in self.vus.lines.iter_mut().zip(&b.callers) {
            v.feed(l.take(), dt);
        }
        self.vus.reduction = b.reduction().max(self.vus.reduction * (-dt / 0.15).exp());

        ctx.input(|i| {
            let v = i.viewport();
            self.focused = v.focused.unwrap_or(true);
            self.minimized = v.minimized.unwrap_or(false);
        });
        if self.trial.is_some_and(|t| t <= Instant::now()) {
            self.trial = None;
            self.test_call();
        }
        let ring = !self.ringing().is_empty();
        if ring != self.attention {
            self.attention = ring;
            let kind = if ring && !self.focused { egui::UserAttentionType::Critical } else { egui::UserAttentionType::Reset };
            ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(kind));
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && (self.busy() || self.dirty()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.minimized {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            }
            self.confirm = Some(Confirm::Quit);
        }
        // Seules ces pages ont des vu-mètres.
        let live = self.busy() || (self.view == View::Config && matches!(self.page, CfgPage::Audio | CfgPage::Dsp) && !self.minimized);
        ctx.request_repaint_after(Duration::from_millis(if live { 33 } else { 200 }));
    }

    /// Prépare une vue pour une capture d'écran.
    pub fn stage(&mut self, ctx: &Context, view: &str, trials: usize, theme: Option<&str>) {
        for k in 0..trials.min(self.lines.len()) {
            self.test_call();
            match k {
                0 => self.on_air(0),
                1 => self.hold(1),
                2 => self.off_air(2),
                _ => {}
            }
        }
        if trials > 0 {
            let c = &mut self.lines[0].caller;
            c.tag = "Prêt antenne".into();
            c.notes = t!("A déjà gagné en mars. Parle vite, lui demander de se rapprocher du téléphone. Rappeler après l'émission pour le lot.").into();
        }
        let (v, page) = view.split_once(':').unwrap_or((view, "0"));
        self.view = match v {
            "clavier" => View::Dial,
            "annuaire" => View::Contacts,
            "journal" => View::Journal,
            "config" => View::Config,
            _ => View::Standard,
        };
        if v == "config" {
            self.page = crate::cfg_view::PAGES[page.parse::<usize>().unwrap_or(0).min(crate::cfg_view::PAGES.len() - 1)].0;
            self.account_open = self.cfg.accounts.first().map(|a| a.id);
        } else {
            self.number = if page == "0" { String::new() } else { page.into() };
        }
        if let Some(t) = theme {
            self.cfg.theme = t.into();
            self.draft.theme = t.into();
            set_theme(ctx, t);
        }
    }

    /// Raccroche tout et rend les comptes à l'opérateur.
    pub fn leave(&mut self) {
        for i in 0..self.lines.len() {
            if self.lines[i].state != LineState::Idle {
                self.hangup(i);
            }
        }
        self.sip.iter().for_each(|l| l.stop());
        self.sip.iter_mut().chain(&mut self.closing).for_each(|l| l.wait());
    }
}

/// Un nom changé dans la liste n'oblige pas à se reconnecter.
fn same_line(a: &crate::config::Account, b: &crate::config::Account) -> bool {
    let mut a = a.clone();
    a.name.clone_from(&b.name);
    a == *b
}
