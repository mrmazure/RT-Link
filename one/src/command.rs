//! Commandes données par les actions : ce qu'elles font, leurs réglages et leurs conditions.
//! Fichier identique dans RT One et dans RT Link (`one/src`).

use crate::model::RecRef;
use crate::tags::{last_part, Dated};
use serde::{Deserialize, Serialize};

/// Où va une playlist chargée par une action.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Place {
    /// Juste après l'action, à sa place dans la playlist.
    #[default]
    Here,
    Front,
    Back,
    Replace,
}

/// Sujet d'une recherche par IA.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AiWhat {
    /// Chanson à l'antenne, ou la dernière passée.
    Air,
    #[default]
    Next,
    /// Un prompt personnalisé de RT One.
    Prompt,
}

/// Ce que vise « Forçage » : ce qui a le droit de couper l'objet en cours.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Forced {
    #[default]
    Events,
    Ads,
    Both,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MidiKind {
    /// Note enfoncée puis relâchée aussitôt.
    #[default]
    Pulse,
    NoteOn,
    NoteOff,
    Control,
    Program,
}

impl MidiKind {
    pub const ALL: [MidiKind; 5] = [MidiKind::Pulse, MidiKind::NoteOn, MidiKind::NoteOff, MidiKind::Control, MidiKind::Program];
    pub fn label(&self) -> &'static str {
        match self {
            MidiKind::Pulse => t!("Note brève (appui)"),
            MidiKind::NoteOn => t!("Note enfoncée"),
            MidiKind::NoteOff => t!("Note relâchée"),
            MidiKind::Control => t!("Contrôleur (CC)"),
            MidiKind::Program => t!("Programme"),
        }
    }
}

/// Quand une action a le droit de s'exécuter. Rien de coché : toujours.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, Hash)]
#[serde(default)]
pub struct When {
    /// Lundi d'abord ; vide : tous les jours.
    pub days: Vec<bool>,
    /// Secondes depuis minuit ; deux heures égales : toute la journée.
    pub from: u32,
    pub to: u32,
    /// En AUTOMATIQUE seulement, ou en manuel seulement.
    pub auto: Option<bool>,
}

impl When {
    /// `wd` : jour de la semaine, lundi = 0 ; `sod` : secondes depuis minuit.
    pub fn ok(&self, wd: usize, sod: u32, auto: bool) -> bool {
        let night = self.from > self.to;
        let hours = self.from == self.to || if night { sod >= self.from || sod < self.to } else { sod >= self.from && sod < self.to };
        // Après minuit, une plage de nuit appartient encore à la veille.
        let wd = if night && sod < self.to { (wd + 6) % 7 } else { wd };
        hours && self.days.get(wd).copied().unwrap_or(true) && self.auto.is_none_or(|a| a == auto)
    }
    pub fn label(&self) -> String {
        let mut parts = vec![];
        if self.days.iter().any(|d| !d) {
            let names = [t!("Lu"), t!("Ma"), t!("Me"), t!("Je"), t!("Ve"), t!("Sa"), t!("Di")];
            parts.push(names.iter().zip(&self.days).filter(|(_, on)| **on).map(|(n, _)| *n).collect::<Vec<_>>().join(" "));
        }
        if self.from != self.to {
            parts.push(format!("{}-{}", hm(self.from), hm(self.to)));
        }
        match self.auto {
            Some(true) => parts.push(t!("en AUTOMATIQUE").into()),
            Some(false) => parts.push(t!("en manuel").into()),
            None => {}
        }
        parts.join(", ")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    DisableSequences,
    EnableSequences,
    StopBed,
    StartAutomation,
    StopAutomation,
    LoadPlaylist(String),
    Playlists(bool),
    Events(bool),
    /// Désactivé : ce qui arrive à son heure attend la fin de l'objet en cours, sans le couper.
    Forcing { what: Forced, on: bool },
    /// Bouton « Refrain » : ne diffuse que le refrain des chansons.
    Refrain(bool),
    StartRec(RecRef),
    StopRec(RecRef),
    /// `on` : en pause ; sinon l'enregistrement reprend, dans le même fichier.
    PauseRec { rec: RecRef, on: bool },
    /// Playlist ou modèle.
    Load { id: u64, name: String, at: Place },
    /// Une seule playlist programmée.
    Playlist { id: u64, name: String, on: bool },
    /// `index` absent : tous les encodeurs.
    Encoder { index: Option<usize>, name: String, on: bool },
    /// Finir à l'heure ; chaque heure, seules les minutes et les secondes de `at` comptent.
    Stretch { hourly: bool, at: u32 },
    /// Pendant un time stretch : change la dernière chanson avant l'heure pour finir au plus près.
    FitLast,
    ClearQueue,
    /// Un fichier du dossier, au hasard, placé juste après l'action. `file` et `secs` : le choix déjà fait et sa
    /// durée ; `by` : la ligne pour laquelle il l'a été.
    RandomFile {
        folder: String,
        sub: bool,
        #[serde(default)]
        file: String,
        #[serde(default)]
        secs: u32,
        #[serde(default)]
        by: u64,
    },
    /// Fichier retrouvé d'après la date et l'heure (tags.rs). `want` : le nom cherché, s'il manque.
    DatedFile {
        what: Dated,
        #[serde(default)]
        file: String,
        #[serde(default)]
        want: String,
        #[serde(default)]
        secs: u32,
        #[serde(default)]
        by: u64,
    },
    /// Agenda ou flash d'informations, placé juste après l'action ; `secs` : sa durée prévue.
    News {
        id: u64,
        name: String,
        #[serde(default)]
        secs: u32,
    },
    Launch { path: String, args: String },
    /// La playlist attend cette heure. Plus loin que `max_min` minutes, ou déjà passée : elle continue.
    Wait { hourly: bool, at: u32, max_min: u32, bed: String },
    Cart { bank: u64, id: u64, name: String, on: bool },
    CartStop,
    CartBank { id: u64, name: String },
    /// En pourcentage ; aucun des deux : ceux de la configuration.
    Volumes { voice: Option<u8>, bed: Option<u8> },
    Silence(bool),
    /// Vide : retour aux titres normaux.
    WebTitle(String),
    Http { post: bool, url: String, body: String },
    /// `secs` : compte à rebours ; zéro : aucun.
    Message { text: String, secs: u32 },
    Download { id: u64, name: String },
    /// Repère dans les enregistrements en cours ; vide : le titre à l'antenne.
    Marker(String),
    Midi { device: String, kind: MidiKind, channel: u8, num: u8, value: u8 },
    /// Recherche par IA ; `id` et `name` : le prompt ; `show` : ouvrir la réponse à l'écran.
    AskAi { what: AiWhat, id: u64, name: String, show: bool },
    /// Actions enregistrées dans la configuration.
    Saved { id: u64, name: String },
    If { when: When, run: Box<Command> },
}

/// Actions enregistrées sous un nom (Configuration > Actions).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ActionSet {
    pub id: u64,
    pub name: String,
    pub list: Vec<Command>,
}

/// Ce que RT One connaît et qu'une action peut viser. RT Link le reçoit avec le catalogue.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Lists {
    pub encoders: Vec<String>,
    /// Banques du cartoucheur, avec leurs cartouches.
    pub banks: Vec<(u64, String, Vec<(u64, String)>)>,
    pub downloads: Vec<(u64, String)>,
    pub midi: Vec<String>,
    pub sets: Vec<(u64, String)>,
    /// Prompts personnalisés pour l'IA.
    pub prompts: Vec<(u64, String)>,
    /// Agendas et flashs d'informations.
    pub news: Vec<(u64, String)>,
    /// Envoi FTP prêt dans RT One ; absent : RT One ne sait pas encore envoyer ces enregistrements.
    pub ftp: Option<bool>,
}

/// Message pour l'animateur, tel que RT Link le reçoit.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Notice {
    pub id: u64,
    pub text: String,
    /// Secondes restantes du compte à rebours.
    pub left: Option<u32>,
}

/// 08:00, ou 08:00:30.
pub fn hm(s: u32) -> String {
    let t = format!("{:02}:{:02}", s / 3600 % 24, s / 60 % 60);
    if s % 60 == 0 { t } else { format!("{t}:{:02}", s % 60) }
}

fn at_label(hourly: bool, at: u32) -> String {
    if hourly { tf!("chaque heure à {:02}:{:02}", at / 60 % 60, at % 60) } else { hm(at) }
}

/// Serveur d'une adresse : le reste peut contenir un mot de passe et ne s'affiche jamais.
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    host.rsplit('@').next().unwrap_or("").trim()
}

/// Secondes à attendre jusqu'à `at` ; `None` : trop loin, ou déjà passé.
pub fn wait_secs(hourly: bool, at: u32, max_min: u32, sod: f64) -> Option<f64> {
    let turn = if hourly { 3600.0 } else { 86400.0 };
    let left = (at as f64 % turn - sod).rem_euclid(turn);
    (left > 0.0 && left <= max_min as f64 * 60.0).then_some(left)
}

/// Titre d'une action autonome dans la playlist.
pub fn auto_title(list: &[Command]) -> String {
    match list {
        [] => t!("Action").into(),
        [one] => one.label(),
        [first, rest @ ..] => format!("{} (+{})", first.label(), rest.len()),
    }
}

/// Attentes prévues par ces commandes, à partir de l'heure `sod`, et durée des fichiers qu'elles ajoutent.
pub fn waits<'a>(list: impl IntoIterator<Item = &'a Command>, sod: f64) -> f64 {
    let mut t = sod;
    let today = chrono::Datelike::weekday(&chrono::Local::now()).num_days_from_monday() as usize;
    for mut c in list {
        // Une condition se juge à l'heure prévue. Ce calcul ne sert qu'en automatique.
        let mut on = true;
        while let Command::If { when, run } = c {
            on &= when.ok((today + (t / 86400.0) as usize) % 7, t.rem_euclid(86400.0) as u32, true);
            c = run;
        }
        if !on {
            continue;
        }
        match c {
            Command::Wait { hourly, at, max_min, .. } => t += wait_secs(*hourly, *at, *max_min, t.rem_euclid(86400.0)).unwrap_or(0.0),
            Command::RandomFile { secs, .. } | Command::DatedFile { secs, .. } | Command::News { secs, .. } => t += *secs as f64,
            _ => {}
        }
    }
    t - sod
}

impl Command {
    /// La commande elle-même, sans sa condition.
    pub fn inner(&self) -> &Command {
        match self {
            Command::If { run, .. } => run.inner(),
            c => c,
        }
    }

    pub fn inner_mut(&mut self) -> &mut Command {
        match self {
            Command::If { run, .. } => run.inner_mut(),
            c => c,
        }
    }

    pub fn label(&self) -> String {
        let on = |on: &bool| if *on { t!("Activer") } else { t!("Désactiver") };
        match self {
            Command::DisableSequences => t!("Désactiver les publicités").into(),
            Command::EnableSequences => t!("Activer les publicités").into(),
            Command::Playlists(b) => tf!("{} les playlists", on(b)),
            Command::Events(b) => tf!("{} les événements", on(b)),
            Command::Forcing { what: Forced::Events, on: b } => tf!("{} le forçage des événements", on(b)),
            Command::Forcing { what: Forced::Ads, on: b } => tf!("{} le forçage des publicités", on(b)),
            Command::Forcing { on: b, .. } => tf!("{} le forçage des événements et des publicités", on(b)),
            Command::Refrain(b) => tf!("{} les refrains", on(b)),
            Command::StartRec(r) => tf!("Démarrer l'enregistreur « {} »", r.name),
            Command::StopRec(r) => tf!("Stopper l'enregistreur « {} »", r.name),
            Command::PauseRec { rec, on: true } => tf!("Mettre en pause l'enregistreur « {} »", rec.name),
            Command::PauseRec { rec, .. } => tf!("Reprendre l'enregistreur « {} »", rec.name),
            Command::StopBed => t!("Stoppe le fond sonore").into(),
            Command::StartAutomation => t!("Passer en AUTOMATIQUE").into(),
            Command::StopAutomation => t!("Passer en mode manuel").into(),
            Command::LoadPlaylist(n) => tf!("Charger la playlist {}", n),
            Command::Load { name, at, .. } => match at {
                Place::Here => tf!("Charger « {} » ici", name),
                Place::Front => tf!("Charger « {} » au début", name),
                Place::Back => tf!("Charger « {} » à la fin", name),
                Place::Replace => tf!("Remplacer la suite par « {} »", name),
            },
            Command::Playlist { name, on: b, .. } => tf!("{} la playlist « {} »", on(b), name),
            Command::Encoder { index, name, on: b } => match index {
                None => tf!("{} tous les encodeurs", on(b)),
                Some(i) if name.is_empty() => tf!("{} l'encodeur {}", on(b), i + 1),
                Some(_) => tf!("{} l'encodeur {}", on(b), name),
            },
            Command::Stretch { hourly, at } => tf!("Finir à l'heure : {}", at_label(*hourly, *at)),
            Command::FitLast => t!("Ajuster la dernière chanson avant l'heure").into(),
            Command::ClearQueue => t!("Vider la suite de la playlist").into(),
            Command::RandomFile { folder, file, .. } if file.is_empty() => tf!("Fichier aléatoire du dossier « {} »", last_part(folder)),
            Command::RandomFile { file, .. } => tf!("Fichier aléatoire : « {} »", last_part(file)),
            Command::DatedFile { file, .. } if !file.is_empty() => tf!("Fichier du moment : « {} »", last_part(file)),
            Command::DatedFile { want, .. } if !want.is_empty() => tf!("Fichier du moment introuvable : « {} »", last_part(want)),
            Command::DatedFile { what, .. } => tf!("Fichier du moment : « {} »", last_part(&what.path)),
            Command::News { name, .. } => tf!("Agenda / News « {} »", name),
            Command::Launch { path, .. } => tf!("Lancer « {} »", path.trim().rsplit(['/', '\\']).next().unwrap_or("")),
            Command::Wait { hourly, at, .. } => tf!("Attendre {}", at_label(*hourly, *at)),
            Command::Cart { name, on: true, .. } => tf!("Lancer la cartouche « {} »", name),
            Command::Cart { name, .. } => tf!("Arrêter la cartouche « {} »", name),
            Command::CartStop => t!("Arrêter toutes les cartouches").into(),
            Command::CartBank { name, .. } => tf!("Cartoucheur : banque « {} »", name),
            Command::Volumes { voice: None, bed: None } => t!("Volumes de la configuration").into(),
            Command::Volumes { voice, bed } => {
                let mut l = vec![];
                l.extend(voice.map(|v| tf!("voix {v} %")));
                l.extend(bed.map(|v| tf!("fond {v} %")));
                tf!("Volumes : {}", l.join(", "))
            }
            Command::Silence(b) => tf!("{} le détecteur de silence", on(b)),
            Command::WebTitle(t) if t.trim().is_empty() => t!("Titre web : retour aux titres normaux").into(),
            Command::WebTitle(t) => tf!("Titre web : « {} »", t.trim()),
            Command::Http { url, .. } => tf!("Appeler {}", host_of(url)),
            Command::Message { text, .. } => tf!("Message : « {} »", text.trim()),
            Command::Download { name, .. } => tf!("Télécharger « {} »", name),
            Command::Marker(t) if t.trim().is_empty() => t!("Poser un repère").into(),
            Command::Marker(t) => tf!("Poser le repère « {} »", t.trim()),
            Command::Midi { device, .. } => tf!("Signal MIDI vers {}", device),
            Command::AskAi { what: AiWhat::Air, .. } => t!("Recherche IA : chanson à l'antenne").into(),
            Command::AskAi { what: AiWhat::Next, .. } => t!("Recherche IA : chanson suivante").into(),
            Command::AskAi { name, .. } => tf!("Recherche IA : « {} »", name),
            Command::Saved { name, .. } => tf!("Action « {} »", name),
            Command::If { when, run } => match when.label() {
                w if w.is_empty() => run.label(),
                w => format!("{} ({w})", run.label()),
            },
        }
    }

    /// Ce qui manque pour qu'elle fasse quelque chose.
    pub fn lack(&self) -> Option<&'static str> {
        let rec = |r: &RecRef| r.id.is_none() && r.name.trim().is_empty();
        match self {
            Command::If { run, .. } => run.lack(),
            Command::StartRec(r) | Command::StopRec(r) | Command::PauseRec { rec: r, .. } if rec(r) => Some(t!("Choisissez un enregistreur dans la liste ou donnez-lui un nom.")),
            Command::Load { id: 0, .. } | Command::Playlist { id: 0, .. } => Some(t!("Choisissez une playlist.")),
            Command::RandomFile { folder, .. } if folder.trim().is_empty() => Some(t!("Choisissez un dossier.")),
            Command::DatedFile { what, .. } => what.lack(),
            Command::News { id: 0, .. } => Some(t!("Choisissez un agenda ou un flash info.")),
            Command::Cart { id: 0, .. } => Some(t!("Choisissez une cartouche.")),
            Command::CartBank { id: 0, .. } => Some(t!("Choisissez une banque.")),
            Command::Download { id: 0, .. } => Some(t!("Choisissez un téléchargement.")),
            Command::AskAi { what: AiWhat::Prompt, id: 0, .. } => Some(t!("Choisissez un prompt.")),
            Command::Launch { path, .. } if path.trim().is_empty() => Some(t!("Indiquez le programme ou le fichier à ouvrir.")),
            Command::Http { url, .. } if !(url.trim().starts_with("http://") || url.trim().starts_with("https://")) || host_of(url).is_empty() => {
                Some(t!("L'adresse doit commencer par http:// ou https://"))
            }
            Command::Message { text, .. } if text.trim().is_empty() => Some(t!("Écrivez le message à afficher.")),
            Command::Midi { device, .. } if device.trim().is_empty() => Some(t!("Choisissez un appareil MIDI.")),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions() {
        let w = |days: &[usize], from: u32, to: u32, auto| When { days: if days.is_empty() { vec![] } else { (0..7).map(|d| days.contains(&d)).collect() }, from: from * 3600, to: to * 3600, auto };
        assert!(When::default().ok(3, 5000, false));
        let matin = w(&[0, 1], 6, 9, None);
        assert_eq!([(0, 6), (0, 9), (2, 7), (1, 8)].map(|(d, h)| matin.ok(d, h * 3600, true)), [true, false, false, true]);
        // Du vendredi 22 h au samedi 5 h.
        let nuit = w(&[4], 22, 5, None);
        assert_eq!([(4, 23), (5, 4), (4, 4), (5, 23)].map(|(d, h)| nuit.ok(d, h * 3600, true)), [true, true, false, false]);
        assert_eq!((w(&[], 0, 0, Some(true)).ok(0, 0, false), w(&[], 0, 0, Some(true)).ok(0, 0, true)), (false, true));
    }

    #[test]
    fn attentes() {
        let h = 3600.0;
        assert_eq!(wait_secs(false, 8 * 3600, 30, 7.75 * h), Some(900.0));
        // Déjà passée, ou trop loin : la playlist continue.
        assert_eq!(wait_secs(false, 8 * 3600, 30, 8.0 * h + 1.0), None);
        assert_eq!(wait_secs(false, 8 * 3600, 30, 7.0 * h), None);
        assert_eq!(wait_secs(true, 0, 10, 13.0 * h - 60.0), Some(60.0));
        assert_eq!(wait_secs(false, 60, 10, 24.0 * h - 60.0), Some(120.0));
        assert_eq!(waits(&[Command::StopBed, Command::Wait { hourly: false, at: 3600, max_min: 30, bed: String::new() }], h - 5.0), 5.0);
    }

    #[test]
    fn ecriture_et_textes() {
        let c = Command::If { when: When { auto: Some(true), ..Default::default() }, run: Box::new(Command::Load { id: 4, name: "Nuit".into(), at: Place::Here }) };
        assert_eq!(serde_json::from_str::<Command>(&serde_json::to_string(&c).unwrap()).unwrap(), c);
        assert_eq!(c.label(), "Charger « Nuit » ici (en AUTOMATIQUE)");
        // Le mot de passe d'une adresse ne s'affiche pas.
        let h = Command::Http { post: true, url: "https://moi:secret@api.telegram.org/bot123:ABC/send?x=1".into(), body: String::new() };
        assert_eq!((h.label().as_str(), h.lack()), ("Appeler api.telegram.org", None));
        assert!(Command::Http { post: false, url: "https://".into(), body: String::new() }.lack().is_some());
        assert_eq!(hm(28830), "08:00:30");
    }
}
