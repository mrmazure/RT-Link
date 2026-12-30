//! Demandes HTTP vers RT One. Chacune a son fil ; la réponse arrive par un canal commun.

use crate::protocol::*;
use rt_bricks::ai_view::{Listing, Progress, Wish};
use rt_bricks::model::{Settings, Song};
pub use rt_bricks::remote::Opener;
use rt_bricks::remote::{Opened, Refusal};
use rt_bricks::streaming::Codec;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Duration;

/// Un RT One et le compte qu'on y a.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Radio {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub token: String,
    /// Tapis des voix : un fichier de cette radio-là.
    pub carpet: String,
}

impl Default for Radio {
    fn default() -> Self {
        Radio { name: String::new(), host: String::new(), port: 9420, user: String::new(), token: String::new(), carpet: String::new() }
    }
}

impl Radio {
    /// Son nom, ou son adresse tant qu'elle n'en a pas.
    pub fn label(&self) -> &str {
        [&self.name, &self.host].into_iter().map(|s| s.trim()).find(|s| !s.is_empty()).unwrap_or("RT One")
    }
    /// Même RT One, même compte ?
    pub fn same_link(&self, o: &Radio) -> bool {
        (&self.host, self.port, &self.user, &self.token) == (&o.host, o.port, &o.user, &o.token)
    }
}

/// `host`, `port`, `user` et `token` sont ceux de la radio choisie : le reste du programme ne connaît qu'elle.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnCfg {
    pub radios: Vec<Radio>,
    /// La radio choisie, dans `radios`.
    pub radio: usize,
    pub host: String,
    pub port: u16,
    /// Mot de passe du compte, ou jeton général de RT One.
    pub token: String,
    pub user: String,
    /// Se connecter dès l'ouverture.
    pub auto: bool,
    pub live_out: String,
    pub preview_out: String,
    pub rec: RecCfg,
    /// Envoyer le flux du Direct en stéréo (true) ou en mono (false).
    pub mic_stereo: bool,
    /// Tenir un journal par jour.
    pub log: bool,
    /// Compter ce PC parmi les utilisateurs (`ping.rs`).
    pub usage_stats: bool,
    /// Couleurs de l'interface.
    pub theme: String,
    /// Langue de l'interface.
    pub lang: String,
    /// Certificats acceptés pour les RT One joints en https : « serveur:port EMPREINTE ».
    pub certs: Vec<String>,
    /// Jours pendant lesquels les journaux et les voix enregistrées restent sur ce PC. 0 : toujours.
    pub keep_logs: u32,
    pub keep_voices: u32,
    /// Colonne de droite de la vue Direct réduite à un bouton.
    pub side_closed: bool,
    /// Colonnes de la liste des chansons choisies à la main ; `None` : celles que la place permet.
    pub song_columns: Option<Vec<String>>,
}

/// Réglages de l'enregistreur et du voice track sur ce PC.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecCfg {
    pub mic: String,
    pub codec: Codec,
    pub bitrate: u32,
    pub preroll: u32,
    pub mono: bool,
    pub fill: bool,
    pub carpet: String,
}

impl Default for RecCfg {
    fn default() -> Self {
        Self::of(&Settings::default())
    }
}

impl RecCfg {
    pub fn of(s: &Settings) -> Self {
        RecCfg { mic: s.input_device.clone(), codec: s.rec_codec, bitrate: s.rec_bitrate, preroll: s.rec_preroll, mono: s.rec_mono, fill: s.voice_fill, carpet: s.voice_carpet.clone() }
    }
    pub fn apply(&self, s: &mut Settings) {
        (s.input_device, s.rec_codec, s.rec_bitrate, s.rec_preroll) = (self.mic.clone(), self.codec, self.bitrate, self.preroll);
        (s.rec_mono, s.voice_fill, s.voice_carpet) = (self.mono, self.fill, self.carpet.clone());
        // Un tapis choisi sur ce PC, et pas encore envoyé à RT One.
        if std::path::Path::new(&self.carpet).is_file() {
            rt_bricks::remote::add_local(&self.carpet);
        }
    }
}

impl Default for ConnCfg {
    fn default() -> Self {
        let user = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_else(|_| "Animateur".into());
        Self {
            radios: vec![],
            radio: 0,
            host: "127.0.0.1".into(),
            port: 9420,
            token: String::new(),
            user,
            auto: true,
            live_out: String::new(),
            preview_out: String::new(),
            rec: RecCfg::default(),
            mic_stereo: false,
            log: true,
            usage_stats: true,
            theme: "dark".into(),
            lang: "fr".into(),
            certs: vec![],
            keep_logs: 90,
            keep_voices: 0,
            side_closed: false,
            song_columns: None,
        }
    }
}

impl ConnCfg {
    /// Toujours au même endroit, quel que soit le dossier d'où le programme est lancé.
    fn base_dir() -> PathBuf {
        // Chaque test garde son dossier, même si un autre change le sien au même moment.
        #[cfg(test)]
        {
            thread_local!(static HERE: PathBuf = PathBuf::from(std::env::var_os("APPDATA").unwrap()));
            return HERE.with(|h| h.clone());
        }
        #[cfg(not(test))]
        Self::system_dir()
    }
    #[cfg(not(test))]
    fn system_dir() -> PathBuf {
        if let Some(a) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            return PathBuf::from(a);
        }
        #[cfg(target_os = "linux")]
        {
            if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
                return PathBuf::from(xdg);
            }
            return std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")).unwrap_or_default();
        }
        #[cfg(not(target_os = "linux"))]
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support")).unwrap_or_default()
    }
    /// Dossier de RT Link sur ce PC.
    pub fn folder() -> PathBuf {
        let base = Self::base_dir();
        let app_dir = if cfg!(target_os = "linux") && std::env::var_os("APPDATA").is_none() { "rt-link" } else { "RT Link" };
        let dir = base.join(app_dir);
        #[cfg(target_os = "linux")]
        if std::env::var_os("APPDATA").is_none() && !dir.exists() {
            if let Some(home) = std::env::var_os("HOME") {
                let legacy = PathBuf::from(home).join("Library/Application Support/RT Link");
                if legacy.exists() {
                    let _ = std::fs::create_dir_all(&base);
                    let _ = std::fs::rename(&legacy, &dir);
                }
            }
        }
        dir
    }
    fn path() -> PathBuf {
        Self::folder().join("config.json")
    }
    /// Les réglages de ce PC, et ce qu'il faut dire s'ils n'ont pas pu être lus.
    pub fn load() -> (Self, Option<String>) {
        let (path, mut lost) = (Self::path(), None);
        // Garde la compatibilité avec l'ancien nom « RT One Remote ».
        let mut c: Self = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
                // Mis de côté : il contient peut-être encore l'adresse des radios.
                let aside = path.with_file_name(format!("config illisible {}.json", chrono::Local::now().format("%Y-%m-%d %H-%M-%S")));
                let _ = std::fs::rename(&path, &aside);
                lost = Some(tf!("Réglages illisibles ({e}) : ils sont à refaire. L'ancien fichier est gardé : {}", aside.display()));
                Self::default()
            }),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                lost = Some(tf!("Réglages illisibles ({e})"));
                Self::default()
            }
            Err(_) => std::fs::read(Self::base_dir().join("RT One Remote").join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default(),
        };
        c.each_token(crate::secret::show);
        // Un seul nom pour l'entrée du système, dans l'enregistreur comme en Direct.
        if matches!(c.rec.mic.trim(), "" | "Microphone par défaut") {
            c.rec.mic = RecCfg::default().mic;
        }
        c.radios = c.all_radios();
        let https: Vec<String> = c.radios.iter().map(|r| ConnCfg { host: r.host.clone(), port: r.port, ..Default::default() }).filter(|r| r.base_url().starts_with("https")).map(|r| r.address()).collect();
        crate::tls::bind_old(&mut c.certs, &https);
        c.radio = c.radio.min(c.radios.len() - 1);
        (c, lost)
    }
    /// Chaque mot de passe, avec de quoi reconnaître son compte.
    fn each_token(&mut self, f: fn(&str, &mut String)) {
        let who = |host: &str, port: u16, user: &str| format!("{}|{port}|{}", host.trim(), user.trim());
        f(&who(&self.host, self.port, &self.user), &mut self.token);
        for r in &mut self.radios {
            f(&who(&r.host, r.port, &r.user), &mut r.token);
        }
    }
    /// Les radios enregistrées. Un réglage d'avant n'en a qu'une, écrite à l'ancienne ; la radio choisie suit toujours
    /// `host`, `port`, `user` et `token`.
    pub fn all_radios(&self) -> Vec<Radio> {
        let mut all = self.radios.clone();
        if all.is_empty() {
            all.push(Radio::default());
        }
        let at = self.radio.min(all.len() - 1);
        let r = &mut all[at];
        (r.host, r.port, r.user, r.token, r.carpet) = (self.host.clone(), self.port, self.user.clone(), self.token.clone(), r.carpet.clone());
        all
    }
    /// Retient ces radios et choisit celle-ci.
    pub fn choose(&mut self, mut radios: Vec<Radio>, at: usize) {
        let at = at.min(radios.len().saturating_sub(1));
        let now = self.all_radios().swap_remove(self.radio.min(self.radios.len().saturating_sub(1)));
        // Celle d'avant retrouvera son tapis. Une adresse corrigée reste la même radio.
        let edited = (radios.len() == self.radios.len()).then_some(self.radio.min(radios.len().saturating_sub(1)));
        let old = radios.iter_mut().position(|r| r.same_link(&now)).or(edited);
        if let Some(r) = old.and_then(|i| radios.get_mut(i)) {
            r.carpet = self.rec.carpet.clone();
        }
        let Some(r) = radios.get(at).cloned() else { return };
        if !self.radios.is_empty() && old != Some(at) {
            self.rec.carpet = r.carpet;
        }
        (self.host, self.port, self.user, self.token) = (r.host, r.port, r.user, r.token);
        (self.radios, self.radio) = (radios, at);
    }
    pub fn save(&self) -> Result<(), String> {
        let mut c = self.clone();
        c.each_token(crate::secret::hide);
        let text = serde_json::to_string_pretty(&c).map_err(|e| e.to_string())?;
        write_safe(&Self::path(), text.as_bytes()).map_err(|e| e.to_string())
    }
    /// « serveur:port », comme les certificats acceptés le notent.
    pub fn address(&self) -> String {
        crate::live::parts(&self.base_url()).1.to_lowercase()
    }
    pub fn trust(&self) -> crate::tls::Trust {
        crate::tls::Trust::new(&self.address(), &self.certs)
    }
    /// Le mot de passe et la voix passeraient en clair : ni https, ni réseau déjà chiffré, ni ce PC.
    pub fn exposed(&self) -> bool {
        let url = self.base_url();
        !url.starts_with("https") && !self.host.trim().is_empty() && !sealed(&crate::live::parts(&url).1)
    }
    pub fn base_url(&self) -> String {
        let host = self.host.trim().trim_end_matches('/');
        if let Some(h) = host.strip_prefix("http://") {
            // Le port de la case à côté, sauf s'il est déjà dans l'adresse, ou si elle continue par un dossier.
            let port = if h.starts_with('[') { h.contains("]:") } else { h.contains(':') };
            if port || h.contains('/') { host.to_string() } else { format!("{host}:{}", self.port) }
        } else if host.starts_with("https://") || host.contains("://") {
            // Derrière un serveur web, qui a son propre port.
            host.to_string()
        } else if host.starts_with('[') && host.contains("]:") {
            format!("{}://{host}", Self::usual(host))
        } else if host.contains(':') && !host.starts_with('[') && host.matches(':').count() > 1 {
            format!("{}://[{host}]:{}", Self::usual(&format!("[{host}]")), self.port)
        } else if host.contains(':') && !host.starts_with('[') {
            // « 192.168.1.10:9420 » collé d'un bloc.
            format!("{}://{host}", Self::usual(host))
        } else {
            format!("{}://{host}:{}", Self::usual(host), self.port)
        }
    }
    /// Sans rien devant l'adresse, la liaison est chiffrée : RT One l'accepte sur le même port. Seule celle qui reste
    /// dans ce PC s'en passe. « http:// », tapé exprès, garde une liaison en clair.
    fn usual(host: &str) -> &'static str {
        let name = if host.starts_with('[') { host.split(']').next().unwrap_or(host).trim_start_matches('[') } else { host.split(':').next().unwrap_or(host) };
        let here = name.eq_ignore_ascii_case("localhost") || name.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback());
        if here { "http" } else { "https" }
    }
}

/// Adresse de ce PC, ou de Tailscale, qui chiffre tout lui-même.
fn sealed(at: &str) -> bool {
    let host = at.rsplit_once(':').map_or(at, |x| x.0).trim_matches(['[', ']']).to_lowercase();
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(a)) => a.is_loopback() || (a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64),
        Ok(std::net::IpAddr::V6(a)) => a.is_loopback() || a.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
        Err(_) => host == "localhost" || host.ends_with(".ts.net"),
    }
}

/// Une adresse du genre « https://nom:secret@serveur » ne doit laisser son secret ni à l'écran ni dans le journal.
pub fn without_password(t: &str) -> String {
    let mut out = String::new();
    for (i, part) in t.split("://").enumerate() {
        if i == 0 {
            out.push_str(part);
            continue;
        }
        let end = part.find(|c: char| c == '/' || c.is_whitespace()).unwrap_or(part.len());
        let from = part[..end].rfind('@').map_or(0, |i| i + 1);
        out.push_str("://");
        out.push_str(&part[from..]);
    }
    out
}

/// Écrit à côté puis met en place : une coupure de courant au milieu laisse le fichier d'avant.
pub fn write_safe(to: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = to.with_extension("tmp");
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create(true).truncate(true);
    // Les réglages contiennent des mots de passe : ce compte seul les lit.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    let mut f = open.open(&tmp)?;
    std::io::Write::write_all(&mut f, bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, to)
}

/// Clé d'une demande : si la réponse se perd, RT One reconnaît la même demande au lieu de la refaire.
pub fn new_key() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!("{:x}-{:x}-{:x}", chrono::Utc::now().timestamp_micros(), std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

/// Ce poste-ci, toujours le même : le même compte peut servir sur deux ordinateurs, et chacun garde ses réservations.
fn post_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let file = ConnCfg::base_dir().join("RT Link").join("poste.txt");
        let known = std::fs::read_to_string(&file).unwrap_or_default().trim().to_string();
        if !known.is_empty() && known.len() < 100 {
            return known;
        }
        let new = new_key();
        let _ = write_safe(&file, new.as_bytes());
        new
    })
}

/// Refus ou panne, avec le code HTTP (0 : pas de réponse).
#[derive(Clone, Debug, Default)]
pub struct ApiErr {
    pub code: u16,
    pub msg: String,
    pub deleted: bool,
    /// Fiche changée des deux côtés : la version de RT One.
    pub sheet: Option<Value>,
    /// Certificat pas encore accepté : son serveur, et son empreinte.
    pub cert: Option<(String, String)>,
}

impl ApiErr {
    fn new(msg: impl Into<String>) -> Self {
        ApiErr { msg: msg.into(), ..Default::default() }
    }
}

pub type Res<T> = Result<T, ApiErr>;

pub enum Msg {
    Ping(Res<PingReply>),
    /// État de l'antenne, et autorisations du compte : elles peuvent changer à tout moment.
    Status(Res<(RemoteStatus, Me)>),
    Catalog(Res<RemoteCatalog>),
    /// Playlist ouverte ; `held` : quelqu'un d'autre la modifie, elle est en lecture seule.
    Opened { held: Option<String>, res: Res<FullPlaylist> },
    /// `sent` : ce qui a été envoyé, pour reconnaître une modification faite entre-temps ; `serial` : la liste qui l'a demandé.
    Saved { serial: u64, sent: FullPlaylist, res: Res<FullPlaylist> },
    Generated { sent: FullPlaylist, res: Res<FullPlaylist> },
    /// Modèle élaboré pour plusieurs journées.
    Batch(Res<BatchReply>),
    /// Chansons trop proches d'un autre passage. `key` : la place pour laquelle on les a demandées.
    Rotation { key: (u64, u64), res: Res<rt_bricks::clash::Report> },
    /// Nouveau tirage d'une seule ligne.
    Redrawn { sent: FullPlaylist, at: usize, res: Res<FullPlaylist> },
    /// Action sur la liste : numéro visé, message, résultat.
    /// `gone` : c'était une suppression.
    Changed { id: u64, done: String, gone: bool, res: Res<()> },
    /// Corbeille vidée : playlists supprimées, et le premier refus.
    Emptied { gone: Vec<u64>, res: Res<()> },
    /// Plusieurs playlists supprimées ou déplacées : celles qui le sont, et le premier refus.
    Many { ids: Vec<u64>, deleted: bool, res: Res<()> },
    Locked { id: u64, res: Res<()> },
    Sheet { jingle: bool, id: u64, play: bool, res: Res<Value> },
    /// Fiche enregistrée ; `local` : fichier de ce PC envoyé avec elle, et son chemin dans RT One s'il est arrivé.
    SheetSaved { jingle: bool, song: Song, local: Option<(String, Option<String>)>, res: Res<Value> },
    /// Son de ce PC utilisé par la playlist ouverte.
    SoundSent { local: String, res: Res<UploadReply> },
    MarksSaved { kind: &'static str, id: u64, marks: Marks, fade_out: f64, res: Res<()> },
    /// Chanson envoyée dans la base, et fiches changées ou relues.
    SongAdded(Res<Song>),
    Library { what: crate::adding::LibWhat, res: Res<Vec<Song>> },
    /// Recherche CueRT demandée pour ces chansons, puis son avancement.
    CueAsked { ids: Vec<u64>, res: Res<CueReply> },
    Cue(Res<CueReply>),
    /// Liste des chansons écrite dans ce fichier : leur nombre.
    Csv(Res<usize>),
    /// Action enregistrée lancée dans RT One.
    Ran { name: String, res: Res<Value> },
    /// Historique des recherches par IA de RT One.
    AiList(Res<Listing>),
    /// Recherche demandée ; elle peut déjà avoir sa réponse.
    AiAsked(Res<Progress>),
    AiLook { id: u64, res: Res<Progress> },
    /// Agendas et flashs de RT One, puis la réponse à un changement demandé.
    NewsList(Res<NewsList>),
    NewsDone { then: crate::news::Then, res: Res<Value> },
    /// Son de ce PC envoyé pour un agenda.
    NewsSound { no: u64, res: Res<UploadReply> },
    Chat(Res<ChatReply>),
    ChatSent { text: String, res: Res<ChatMessage> },
}

/// Encode un texte pour une adresse.
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Accès à RT One, copiable dans un fil.
#[derive(Clone)]
struct Conn {
    url: String,
    token: String,
    user: String,
    agent: ureq::Agent,
    /// Pour les questions courtes, posées souvent : la même liaison ressert.
    quick: ureq::Agent,
    /// Ces réglages ont été remplacés : les envois en cours s'arrêtent.
    dead: Arc<AtomicBool>,
    trust: crate::tls::Trust,
    gate: Arc<Gate>,
    /// Octets des sons déjà partis, pour la barre d'envoi.
    gone: Arc<AtomicU64>,
    /// Le même compte pour le fichier que ce fil envoie, et ceux de tous les fichiers, avec leur taille.
    part: Arc<AtomicU64>,
    parts: Arc<RwLock<HashMap<String, (Arc<AtomicU64>, u64)>>>,
}

/// Deux fichiers partent à la fois : la liaison garde de la place pour la voix du Direct.
const AT_ONCE: usize = 2;

#[derive(Default)]
struct Gate(Mutex<usize>, Condvar);

struct Ticket<'a>(&'a Gate);

impl Gate {
    /// Attend son tour. `None` : la liaison a changé entre-temps.
    fn enter(&self, dead: &AtomicBool) -> Option<Ticket<'_>> {
        let mut n = self.0.lock().unwrap_or_else(|e| e.into_inner());
        while *n >= AT_ONCE && !dead.load(Ordering::Relaxed) {
            n = self.1.wait_timeout(n, Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner()).0;
        }
        if dead.load(Ordering::Relaxed) {
            return None;
        }
        *n += 1;
        Some(Ticket(self))
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        *self.0 .0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        self.0 .1.notify_one();
    }
}

/// Ce qui part avec une demande.
enum Body<'a> {
    None,
    Bytes(&'a [u8]),
    /// Un fichier de ce PC, lu à mesure, et sa taille.
    File(std::fs::File, u64),
}

/// Lit un fichier en comptant ce qui part.
struct Counted<'a> {
    file: std::fs::File,
    left: u64,
    count: [&'a AtomicU64; 2],
    dead: &'a AtomicBool,
}

impl std::io::Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.dead.load(Ordering::Relaxed) {
            return Err(std::io::ErrorKind::ConnectionAborted.into());
        }
        let most = buf.len().min(64 * 1024).min(self.left as usize);
        let n = std::io::Read::read(&mut self.file, &mut buf[..most])?;
        // Raccourci pendant l'envoi : RT One attendrait la suite.
        if n == 0 && most > 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        self.count.iter().for_each(|c| _ = c.fetch_add(n as u64, Ordering::Relaxed));
        Ok(n)
    }
}

impl Conn {
    fn to(cfg: &ConnCfg) -> Conn {
        let trust = cfg.trust();
        Conn { url: cfg.base_url(), token: cfg.token.trim().into(), user: cfg.user.trim().into(), agent: agent(60, &trust), quick: agent(8, &trust), trust, dead: Default::default(), gate: Default::default(), gone: Default::default(), part: Default::default(), parts: Default::default() }
    }
    /// Le même accès, pour une question courte.
    fn quickly(&self) -> Conn {
        Conn { agent: self.quick.clone(), ..self.clone() }
    }
    fn call(&self, method: &str, path: &str, body: Body) -> Res<Vec<u8>> {
        let mut out = vec![];
        std::io::Read::read_to_end(&mut self.ask(method, path, body, 0)?.into_reader(), &mut out).map_err(|e| ApiErr::new(tf!("Réponse interrompue : {e}")))?;
        Ok(out)
    }
    /// `from` : premier octet voulu, pour reprendre un fichier.
    fn ask(&self, method: &str, path: &str, body: Body, from: usize) -> Res<ureq::Response> {
        // Encodés : un accent ne passe pas dans un en-tête.
        let auth = format!("User {}:{}", enc(&self.user), enc(&self.token));
        let mut req = self.agent.request(method, &format!("{}{path}", self.url));
        // L'essai d'une adresse n'a pas de compte : le mot de passe ne part pas chez un inconnu.
        if !self.token.is_empty() {
            req = req.set("Authorization", &auth);
        }
        if from > 0 {
            req = req.set("Range", &format!("bytes={from}-"));
        }
        let t = std::time::Instant::now();
        let res = match body {
            Body::File(file, len) => req.set("Content-Type", "application/octet-stream").set("Content-Length", &len.to_string()).send(Counted { file, left: len, count: [&self.gone, &self.part], dead: &self.dead }),
            Body::Bytes(b) => req.set("Content-Type", "application/json").send_bytes(b),
            Body::None => req.call(),
        };
        let res = res.map_err(|e| match e {
            ureq::Error::Status(401, _) => ApiErr { code: 401, ..ApiErr::new(t!("Nom d'utilisateur ou mot de passe refusé : vérifiez votre compte dans RT One, Configuration > Contrôle à distance.")) },
            ureq::Error::Status(code, r) => {
                let v: serde_json::Value = r.into_string().ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
                ApiErr { code, msg: v["error"].as_str().map(crate::relay::told).unwrap_or(tf!("Erreur {code}")), deleted: v["deleted"] == true, sheet: v.get("sheet").cloned(), cert: None }
            }
            ureq::Error::Transport(_) if self.url.starts_with("https") && self.trust.refused().is_some() => ApiErr { cert: self.trust.refused(), ..ApiErr::new(t!("Le certificat de ce RT One n'est pas encore accepté sur ce PC.")) },
            ureq::Error::Transport(t) => ApiErr::new(match t.kind() {
                ureq::ErrorKind::Dns => t!("RT One introuvable : vérifiez l'adresse.").to_string(),
                ureq::ErrorKind::ConnectionFailed => t!("RT One ne répond pas : vérifiez l'adresse, le port, et que le contrôle à distance y est activé.").into(),
                _ => {
                    let t = without_password(&t.to_string());
                    tf!("Liaison interrompue ({t})")
                }
            }),
        });
        // Ce qui est demandé toutes les deux secondes n'encombre pas le journal : ses pannes y sont déjà.
        if !["/api/status", "/api/me", "/api/chat", "/api/library/cuert?", "/api/ai/list", "/api/ai/look", "/api/news?"].iter().any(|p| path.starts_with(p)) {
            let out = match &res {
                Ok(r) => r.status().to_string(),
                Err(e) => tf!("échec {} {}", e.code, e.msg),
            };
            rt_bricks::logger::log("HTTP", &format!("{method} {path} : {out} ({} ms)", t.elapsed().as_millis()));
        }
        res
    }
    /// Ouvre un son à partir de l'octet `from`, avec la taille du fichier entier.
    fn open_sound(&self, id: &str, from: usize) -> Res<Opened> {
        let r = self.ask("GET", &format!("/api/audio/{id}"), Body::None, from)?;
        let len: usize = r.header("Content-Length").and_then(|v| v.parse().ok()).ok_or_else(|| ApiErr::new(t!("Taille du son inconnue")))?;
        // Un serveur qui ne sait pas reprendre renvoie tout : le début est sauté.
        let skip = if r.status() == 206 { 0 } else { from };
        let mut reader = r.into_reader();
        if skip > 0 {
            std::io::copy(&mut std::io::Read::take(&mut reader, skip as u64), &mut std::io::sink()).map_err(|e| ApiErr::new(e.to_string()))?;
        }
        Ok((Box::new(reader), len + from - skip))
    }
    fn get<T: DeserializeOwned>(&self, path: &str) -> Res<T> {
        parse(&self.call("GET", path, Body::None)?)
    }
    fn post<T: DeserializeOwned>(&self, path: &str, v: &serde_json::Value) -> Res<T> {
        parse(&self.call("POST", path, Body::Bytes(v.to_string().as_bytes()))?)
    }
    /// Range une playlist dans un autre onglet.
    /// Refusée, celle qui est ouverte ici (`open`) reste réservée.
    fn set_kind(&self, id: u64, kind: &str, open: Option<u64>) -> Res<()> {
        self.act("lock", id)?;
        let res = self.get::<FullPlaylist>(&format!("/api/playlists/{id}")).and_then(|mut p| {
            p["kind"] = json!(kind);
            self.save(&p, "")
        });
        if res.is_ok() || open != Some(id) {
            let _ = self.act("unlock", id);
        }
        res.map(|_| ())
    }
    fn act(&self, what: &str, id: u64) -> Res<serde_json::Value> {
        self.post(&format!("/api/playlists/{what}"), &json!({ "id": id, "user": self.user, "post": post_id() }))
    }
    fn upload_file(&self, path: &str, kind: &str) -> Res<UploadReply> {
        self.with_file(path, |name| format!("/api/voicetracks?name={}&kind={kind}", enc(name)))
    }
    /// Envoie un fichier de ce PC, à son tour, en comptant ce qui est parti.
    fn with_file<T: DeserializeOwned>(&self, path: &str, to: impl FnOnce(&str) -> String) -> Res<T> {
        let Some(_turn) = self.gate.enter(&self.dead) else { return Err(ApiErr::new(t!("Envoi arrêté"))) };
        // Un fichier illisible le restera : pas la peine d'essayer de nouveau.
        let (file, len) = std::fs::File::open(path).and_then(|f| f.metadata().map(|m| (f, m.len()))).map_err(|e| ApiErr { code: 400, ..ApiErr::new(tf!("Fichier illisible ({e}).")) })?;
        let c = Conn { part: Default::default(), ..self.clone() };
        self.parts.write().unwrap_or_else(|e| e.into_inner()).insert(path.into(), (c.part.clone(), len));
        let res = c.call("POST", &to(path.rsplit(['/', '\\']).next().unwrap_or(path)), Body::File(file, len)).and_then(|b| parse(&b));
        self.parts.write().unwrap_or_else(|e| e.into_inner()).remove(path);
        res
    }
    /// `key` : la même tant que RT One n'a pas répondu.
    fn save(&self, pl: &FullPlaylist, key: &str) -> Res<FullPlaylist> {
        self.post(&format!("/api/playlists?user={}&key={key}&post={}", enc(&self.user), enc(post_id())), pl)
    }
}

fn parse<T: DeserializeOwned>(b: &[u8]) -> Res<T> {
    serde_json::from_slice(b).map_err(|e| ApiErr::new(tf!("Réponse illisible : {e}")))
}

pub struct Api {
    conn: Conn,
    tx: Sender<(u32, Msg)>,
    pub rx: Receiver<(u32, Msg)>,
    ctx: egui::Context,
    /// Une réponse d'une connexion précédente est ignorée.
    pub session: u32,
    /// Numéro de la fiche qui porte ce son : « 12 » pour une chanson, « j12 » pour un jingle.
    ids: Arc<RwLock<HashMap<String, String>>>,
}

impl Api {
    pub fn new(ctx: egui::Context, cfg: &ConnCfg) -> Self {
        let (tx, rx) = channel();
        let mut a = Api { conn: Conn::to(cfg), tx, rx, ctx, session: 0, ids: Default::default() };
        a.set(cfg);
        a
    }
    /// Prend de nouveaux réglages et oublie les demandes en cours.
    pub fn set(&mut self, cfg: &ConnCfg) {
        self.session += 1;
        self.conn.dead.store(true, Ordering::Relaxed);
        self.conn = Conn::to(cfg);
    }
    /// Octets partis depuis `count_again`.
    pub fn gone(&self) -> u64 {
        self.conn.gone.load(Ordering::Relaxed)
    }
    /// Part de ce fichier déjà envoyée, de 0 à 1. `None` : pas encore commencé, ou fini.
    pub fn part(&self, path: &str) -> Option<f32> {
        self.conn.parts.read().unwrap_or_else(|e| e.into_inner()).get(path).map(|(n, all)| (n.load(Ordering::Relaxed) as f32 / (*all).max(1) as f32).min(1.0))
    }
    pub fn count_again(&self) {
        self.conn.gone.store(0, Ordering::Relaxed);
    }
    fn go(&self, f: impl FnOnce(&Conn) -> Msg + Send + 'static) {
        let (c, tx, ctx, n) = (self.conn.clone(), self.tx.clone(), self.ctx.clone(), self.session);
        std::thread::spawn(move || {
            let _ = tx.send((n, f(&c)));
            ctx.request_repaint();
        });
    }
    pub fn ctx(&self) -> &egui::Context {
        &self.ctx
    }
    /// Sons des fiches du catalogue.
    pub fn know(&self, paths: impl IntoIterator<Item = (String, String)>) {
        *self.ids.write().unwrap_or_else(|e| e.into_inner()) = paths.into_iter().filter(|(p, _)| !p.is_empty()).collect();
    }
    /// Autres chemins qui mènent à une fiche, sans remplacer ceux du catalogue.
    pub fn know_more(&self, paths: impl IntoIterator<Item = (String, String)>) {
        let mut ids = self.ids.write().unwrap_or_else(|e| e.into_inner());
        for (p, id) in paths.into_iter().filter(|(p, _)| !p.is_empty()) {
            ids.entry(p).or_insert(id);
        }
    }
    /// Ouvre les sons de RT One d'après leur chemin.
    pub fn opener(&self) -> Opener {
        let (c, ids) = (Conn { agent: agent(20, &self.conn.trust), ..self.conn.clone() }, self.ids.clone());
        Arc::new(move |path, from| {
            let id = ids.read().unwrap_or_else(|e| e.into_inner()).get(path).cloned().unwrap_or_else(|| format!("file?path={}", enc(path)));
            c.open_sound(&id, from).map_err(|e| Refusal { code: e.code, msg: e.msg })
        })
    }
    pub fn ping(&self, cfg: &ConnCfg) {
        let (url, trust) = (cfg.base_url(), cfg.trust());
        self.go(move |c| Msg::Ping(Conn { url, agent: agent(8, &trust), trust, user: String::new(), token: String::new(), ..c.clone() }.get("/api/ping")));
    }
    pub fn status(&self) {
        self.go(|c| {
            let c = c.quickly();
            Msg::Status(c.get("/api/status").and_then(|mut s: RemoteStatus| {
                // Un RT One plus ancien les donne à part.
                let me = s.me.take().map_or_else(|| c.get("/api/me"), Ok)?;
                Ok((s, me))
            }))
        });
    }
    /// `known` : le catalogue déjà reçu. RT One ne le renvoie pas s'il n'a pas changé.
    pub fn catalog(&self, known: &str) {
        let path = format!("/api/catalog?known={}", enc(known));
        self.go(move |c| Msg::Catalog(c.get(&path)));
    }
    /// Lit la playlist, après l'avoir réservée si le compte peut la modifier.
    pub fn open(&self, id: u64, edit: bool) {
        self.go(move |c| {
            // Sans réservation, quelle qu'en soit la raison, elle ne se modifie pas.
            let held = edit.then(|| c.act("lock", id).err()).flatten().map(|e| e.msg);
            let res = c.get(&format!("/api/playlists/{id}"));
            if edit && held.is_none() && res.is_err() {
                let _ = c.act("unlock", id);
            }
            Msg::Opened { held, res }
        });
    }
    pub fn lock(&self, id: u64) {
        self.go(move |c| Msg::Locked { id, res: c.quickly().act("lock", id).map(|_| ()) });
    }
    pub fn unlock(&self, id: u64) {
        let c = self.conn.clone();
        std::thread::spawn(move || c.act("unlock", id));
    }
    /// À la fermeture : attend la réponse, mais pas longtemps.
    pub fn unlock_now(&self, id: u64) {
        let _ = Conn { agent: agent(2, &self.conn.trust), ..self.conn.clone() }.act("unlock", id);
    }
    pub fn save(&self, serial: u64, sent: FullPlaylist, key: String) {
        self.go(move |c| Msg::Saved { serial, res: c.save(&sent, &key), sent });
    }
    pub fn generate(&self, sent: FullPlaylist) {
        self.go(move |c| Msg::Generated { res: c.post("/api/playlists/generate", &sent), sent });
    }
    /// Une playlist par jour : RT One peut y passer un moment.
    pub fn batch(&self, ask: serde_json::Value) {
        self.go(move |c| Msg::Batch(Conn { agent: agent(600, &c.trust), ..c.clone() }.post("/api/playlists/batch", &ask)));
    }
    pub fn rotation(&self, key: (u64, u64), ask: serde_json::Value) {
        self.go(move |c| Msg::Rotation { key, res: c.post("/api/rotation", &ask) });
    }
    pub fn redraw(&self, sent: FullPlaylist, ask: FullPlaylist, at: usize) {
        self.go(move |c| Msg::Redrawn { res: c.post("/api/playlists/generate", &ask), sent, at });
    }
    pub fn delete(&self, id: u64, done: String) {
        self.go(move |c| Msg::Changed { id, done, gone: true, res: c.act("delete", id).map(|_| ()) });
    }
    /// Supprime celles de `ids` qui sont toujours dans la corbeille.
    pub fn empty_bin(&self, ids: Vec<u64>) {
        self.go(move |c| {
            let (mut gone, mut res) = (vec![], Ok(()));
            for id in ids {
                // Remise en place ou supprimée ailleurs entre-temps : rien à faire.
                let run = || -> Res<bool> {
                    // Réservée d'abord : personne ne la remet en place entre la vérification et la suppression.
                    c.act("lock", id)?;
                    let there = c.get::<FullPlaylist>(&format!("/api/playlists/{id}")).map(|p| p["kind"] == "Trashed");
                    if there.as_ref().is_ok_and(|t| *t) {
                        c.act("delete", id)?;
                    } else {
                        let _ = c.act("unlock", id);
                    }
                    there
                };
                match run() {
                    Ok(true) => gone.push(id),
                    Ok(false) => {}
                    Err(e) if e.code == 404 => {}
                    Err(e) => {
                        let lost = e.code == 0;
                        if res.is_ok() {
                            res = Err(e);
                        }
                        if lost {
                            break;
                        }
                    }
                }
            }
            Msg::Emptied { gone, res }
        });
    }
    /// Range une playlist dans un autre onglet.
    pub fn change_kind(&self, id: u64, kind: &'static str, done: String, open: Option<u64>) {
        self.go(move |c| Msg::Changed { id, done, gone: false, res: c.set_kind(id, kind, open) });
    }
    /// Range plusieurs playlists dans l'onglet `kind`, ou les supprime (`None`). Un refus n'arrête pas les autres.
    pub fn many(&self, ids: Vec<u64>, kind: Option<&'static str>, open: Option<u64>) {
        self.go(move |c| {
            let (mut ok, mut res) = (vec![], Ok(()));
            for id in ids {
                let one = match kind {
                    Some(k) => c.set_kind(id, k, open),
                    None => c.act("delete", id).map(|_| ()),
                };
                match one {
                    Ok(()) => ok.push(id),
                    // Supprimée ailleurs entre-temps : rien à faire.
                    Err(e) if e.code == 404 => {}
                    Err(e) => {
                        let lost = e.code == 0;
                        if res.is_ok() {
                            res = Err(e);
                        }
                        if lost {
                            break;
                        }
                    }
                }
            }
            Msg::Many { ids: ok, deleted: kind.is_none(), res }
        });
    }
    pub fn send_local(&self, local: String, kind: &'static str) {
        self.go(move |c| Msg::SoundSent { res: c.upload_file(&local, kind), local });
    }
    pub fn sheet(&self, jingle: bool, id: u64, play: bool) {
        self.go(move |c| Msg::Sheet { jingle, id, play, res: c.get(&sheet_url(jingle, id)) });
    }
    /// Enregistre une fiche, partie de la version `old`. `local` : son fichier est sur ce PC et part d'abord.
    /// `force` : elle remplace ce qui a été changé ailleurs.
    pub fn save_sheet(&self, jingle: bool, song: Song, mut sheet: Value, old: Value, (rename, force): (bool, bool), local: Option<String>) {
        self.go(move |c| {
            let mut sent = local.map(|l| (l, None));
            let mut run = || -> Res<Value> {
                if let Some((l, there)) = &mut sent {
                    let u = c.upload_file(l, "File")?;
                    sheet["path"] = u.item["path"].clone();
                    *there = u.item["path"].as_str().map(String::from);
                }
                c.post(&sheet_url(jingle, song.id), &json!({ "sheet": sheet, "old": old, "rename": rename, "force": force }))
            };
            let res = run();
            Msg::SheetSaved { jingle, song, local: sent, res }
        });
    }
    #[cfg(test)]
    fn open_sound_at(&self, id: &str, from: usize) -> bool {
        let read = |from| {
            let mut out = vec![];
            let (mut r, total) = self.conn.open_sound(id, from).unwrap();
            std::io::Read::read_to_end(&mut r, &mut out).unwrap();
            (out, total)
        };
        let ((all, n), (rest, m)) = (read(0), read(from));
        n == m && all.len() == n && rest == all[from..]
    }
    pub fn save_marks(&self, kind: &'static str, id: u64, marks: Marks, fade_out: f64) {
        let path = format!("/api/{kind}/{id}/marks");
        let body = json!({ "marks": marks, "fade_out": fade_out });
        self.go(move |c| Msg::MarksSaved { kind, id, marks, fade_out, res: c.post::<serde_json::Value>(&path, &body).map(|_| ()) });
    }
    /// Le catalogue, à lire dans un fil déjà lancé.
    pub fn fresh_catalog(&self) -> impl FnOnce() -> Res<RemoteCatalog> + Send + 'static {
        let c = self.conn.clone();
        move || c.get("/api/catalog")
    }
    /// Envoie une chanson dans la base. `replace` : la fiche qui reçoit ce fichier.
    pub fn add_song(&self, path: String, replace: Option<u64>, key: String) {
        self.go(move |c| {
            let more = replace.map(|id| format!("&replace={id}")).unwrap_or_default();
            Msg::SongAdded(c.with_file(&path, |name| format!("/api/library/add?name={}&key={}{more}", enc(name), enc(&key))))
        });
    }
    pub fn look_songs(&self, ids: Vec<u64>) {
        self.go(move |c| Msg::Library { what: crate::adding::LibWhat::Look, res: c.post("/api/library/look", &json!({ "ids": ids })) });
    }
    pub fn edit_songs(&self, ids: Vec<u64>, set: serde_json::Map<String, Value>) {
        self.go(move |c| Msg::Library { what: crate::adding::LibWhat::Edited, res: c.post("/api/library/edit", &json!({ "ids": ids, "set": set })) });
    }
    pub fn delete_songs(&self, ids: Vec<u64>) {
        self.go(move |c| {
            let res = c.post("/api/library/delete", &json!({ "ids": ids }));
            Msg::Library { what: crate::adding::LibWhat::Deleted(ids), res }
        });
    }
    /// `sure` : les points déjà là peuvent être remplacés.
    pub fn ask_cuert(&self, ids: Vec<u64>, sure: bool) {
        self.go(move |c| Msg::CueAsked { res: c.post("/api/library/cuert", &json!({ "ids": ids, "sure": sure })), ids });
    }
    pub fn follow_cuert(&self, from: usize) {
        self.go(move |c| Msg::Cue(c.get(&format!("/api/library/cuert?from={from}"))));
    }
    /// `only` : les fichiers des seules chansons à garder.
    pub fn export_csv(&self, to: std::path::PathBuf, only: Option<std::collections::HashSet<String>>) {
        self.go(move |c| {
            Msg::Csv(c.get::<CsvReply>("/api/library/csv").and_then(|r| {
                let (text, count) = match &only {
                    Some(paths) => csv_only(&r.text, paths),
                    None => (r.text, r.count),
                };
                std::fs::write(&to, text).map_err(|e| ApiErr::new(tf!("Écriture de {} impossible : {e}", to.display())))?;
                Ok(count)
            }))
        });
    }
    pub fn fetch_chat(&self, after: u64) {
        let path = format!("/api/chat?after={after}");
        self.go(move |c| Msg::Chat(c.quickly().get(&path)));
    }
    pub fn ai_list(&self, rev: u64) {
        self.go(move |c| Msg::AiList(c.get(&format!("/api/ai/list?rev={rev}"))));
    }
    pub fn ai_ask(&self, w: Wish) {
        self.go(move |c| Msg::AiAsked(serde_json::to_value(&w).map_err(|e| ApiErr::new(e.to_string())).and_then(|v| c.post("/api/ai/ask", &v))));
    }
    pub fn ai_look(&self, id: u64) {
        self.go(move |c| Msg::AiLook { id, res: c.get(&format!("/api/ai/look?id={id}")) });
    }
    pub fn news_list(&self, rev: u64) {
        self.go(move |c| Msg::NewsList(c.get(&format!("/api/news?rev={rev}"))));
    }
    /// `key` : la même tant que RT One n'a pas répondu.
    pub fn news_do(&self, op: Value, key: &str, then: crate::news::Then) {
        let path = format!("/api/news?key={key}");
        self.go(move |c| Msg::NewsDone { then, res: c.post(&path, &op) });
    }
    pub fn news_sound(&self, no: u64, local: String, kind: &'static str) {
        self.go(move |c| Msg::NewsSound { no, res: c.upload_file(&local, kind) });
    }
    pub fn run_set(&self, id: u64, name: String) {
        self.go(move |c| Msg::Ran { name, res: c.post("/api/actions/run", &json!({ "id": id })) });
    }
    pub fn send_chat(&self, text: String) {
        self.go(move |c| Msg::ChatSent { res: c.post("/api/chat", &json!({ "text": text })), text });
    }
}

fn sheet_url(jingle: bool, id: u64) -> String {
    format!("/api/{}/{id}", if jingle { "jingles" } else { "songs" })
}

/// Délai par échange, et non pour tout l'envoi : un long fichier a le temps de passer.
fn agent(secs: u64, trust: &crate::tls::Trust) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(secs.min(6)))
        .timeout_read(Duration::from_secs(secs))
        .timeout_write(Duration::from_secs(secs))
        .tls_config(trust.config())
        .build()
}

/// Le CSV de RT One réduit aux lignes dont le fichier est dans `paths`. La ligne de titres reste.
fn csv_only(text: &str, paths: &std::collections::HashSet<String>) -> (String, usize) {
    let (mut out, mut count) = (String::new(), 0);
    let (mut from, mut quoted, mut head) = (0, false, true);
    for (i, b) in text.bytes().enumerate() {
        match b {
            b'"' => quoted = !quoted,
            // Un commentaire sur plusieurs lignes est entre guillemets : la fiche n'est pas finie.
            b'\n' if !quoted => {
                let row = &text[from..=i];
                from = i + 1;
                let has = head || row.trim_end().split(';').any(|f| paths.contains(&f.trim_matches('"').replace("\"\"", "\"")));
                if has {
                    out.push_str(row);
                    count += !head as usize;
                }
                head = false;
            }
            _ => {}
        }
    }
    (out, count)
}

#[cfg(test)]
mod tests {
    #[test]
    fn csv_des_chansons_choisies() {
        let text = "\u{FEFF}Titre;Note;Fichier\r\nA;\"deux\r\nlignes; ici\";D:\\a.mp3\r\nB;;D:\\b.mp3\r\n";
        let (t, n) = super::csv_only(text, &["D:\\a.mp3".to_string()].into());
        assert_eq!((t.as_str(), n), ("\u{FEFF}Titre;Note;Fichier\r\nA;\"deux\r\nlignes; ici\";D:\\a.mp3\r\n", 1));
    }

    use super::*;

    /// En clair : il faut le dire. Par Tailscale ou dans ce PC, non. Sans rien devant, la liaison est chiffrée.
    #[test]
    fn adresses_exposees() {
        let at = |h: &str| ConnCfg { host: h.into(), port: 9420, ..Default::default() }.exposed();
        for h in ["", "192.168.1.20", "radio.be", "82.1.2.3", "127.0.0.1", "http://localhost", "http://100.100.1.2", "http://pc.tail1.ts.net", "https://radio.be"] {
            assert!(!at(h), "{h}");
        }
        for h in ["http://radio.be", "http://82.1.2.3", "http://radio.be:8080", "http://100.200.1.2", "http://192.168.1.20", "http://studio"] {
            assert!(at(h), "{h}");
        }
    }

    #[test]
    fn mot_de_passe_retire_des_adresses() {
        assert_eq!(without_password("https://moi:sec@ret@radio.be/live: timeout"), "https://radio.be/live: timeout");
        assert_eq!(without_password("http://radio.be/a@b rien"), "http://radio.be/a@b rien");
        assert_eq!(without_password("aucune adresse @ ici"), "aucune adresse @ ici");
    }

    /// Un réglage d'avant donne une radio ; chacune garde ensuite son compte et son tapis.
    #[test]
    fn plusieurs_radios() {
        let mut c: ConnCfg = serde_json::from_str(r#"{"host":"10.0.0.5","port":9500,"token":"a","user":"Léa","rec":{"carpet":"D:/un.mp3"}}"#).unwrap();
        c.radios = c.all_radios();
        assert_eq!((c.radios.len(), c.radios[0].host.as_str(), c.radios[0].port, c.radios[0].label()), (1, "10.0.0.5", 9500, "10.0.0.5"));
        let mut all = c.all_radios();
        all.push(Radio { name: "Radio 2".into(), host: "radio2.be".into(), user: "Léa".into(), token: "b".into(), ..Default::default() });
        c.choose(all, 1);
        assert_eq!((c.base_url().as_str(), c.token.as_str(), c.rec.carpet.as_str()), ("https://radio2.be:9420", "b", ""));
        c.rec.carpet = "E:/deux.mp3".into();
        let c: ConnCfg = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        let mut back = c.clone();
        back.choose(c.all_radios(), 0);
        assert_eq!((back.token.as_str(), back.port, back.rec.carpet.as_str(), back.radios[1].carpet.as_str()), ("a", 9500, "D:/un.mp3", "E:/deux.mp3"));
        // Adresse corrigée et autre radio choisie en une fois : chaque tapis reste avec la sienne.
        let mut c = c.clone();
        let mut all = c.all_radios();
        all[1].host = "radio2.example".into();
        c.choose(all, 0);
        assert_eq!((c.rec.carpet.as_str(), c.radios[1].carpet.as_str()), ("D:/un.mp3", "E:/deux.mp3"));
        // Une liste ou un numéro abîmés ne font pas tomber le programme.
        let c: ConnCfg = serde_json::from_str(r#"{"radio":9}"#).unwrap();
        assert_eq!(c.all_radios().len(), 1);
    }

    #[test]
    fn adresses() {
        let u = |h: &str| ConnCfg { host: h.into(), port: 9420, ..Default::default() }.base_url();
        assert_eq!(u(" 192.168.1.5 "), "https://192.168.1.5:9420");
        assert_eq!(u("192.168.1.5:8000"), "https://192.168.1.5:8000");
        assert_eq!(u("https://studio.example/"), "https://studio.example");
        assert_eq!(u("fd7a::1"), "https://[fd7a::1]:9420");
        assert_eq!(u("[fd7a::1]"), "https://[fd7a::1]:9420");
        assert_eq!(u("[fd7a::1]:8000"), "https://[fd7a::1]:8000");
        assert_eq!((u("127.0.0.1"), u("localhost:8000"), u("::1")), ("http://127.0.0.1:9420".into(), "http://localhost:8000".into(), "http://[::1]:9420".into()));
        assert_eq!(u("http://192.168.1.5"), "http://192.168.1.5:9420");
        assert_eq!(u("http://192.168.1.5:80/"), "http://192.168.1.5:80");
        assert_eq!(u("http://[fd7a::1]"), "http://[fd7a::1]:9420");
        assert_eq!(enc("Mon été.wav"), "Mon%20%C3%A9t%C3%A9.wav");
    }

    /// L'essai d'une adresse n'emporte ni nom ni mot de passe.
    #[test]
    fn essai_sans_mot_de_passe() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let a = Api::new(Default::default(), &ConnCfg { host: "10.0.0.5".into(), token: "secret".into(), user: "Lea".into(), ..Default::default() });
        a.ping(&ConnCfg { host: "127.0.0.1".into(), port, token: "secret".into(), user: "Lea".into(), ..Default::default() });
        let (mut s, _) = l.accept().unwrap();
        let mut b = [0; 4096];
        let n = s.read(&mut b).unwrap();
        let head = String::from_utf8_lossy(&b[..n]).to_string();
        s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").unwrap();
        assert!(head.starts_with("GET /api/ping") && !head.to_lowercase().contains("authorization") && !head.contains("secret"), "{head}");
    }

    /// Une seconde de son.
    fn vec_wav() -> Vec<u8> {
        let mut wav = std::io::Cursor::new(vec![]);
        let spec = hound::WavSpec { channels: 1, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::new(&mut wav, spec).unwrap();
        (0..44100).for_each(|i| w.write_sample(((i as f32 * 0.06).sin() * 9000.0) as i16).unwrap());
        w.finalize().unwrap();
        wav.into_inner()
    }

    /// Parcours complet contre le serveur de démonstration de RT One :
    /// dans mbstudio/app, `cargo test serveur_demo -- --ignored`, puis ici `cargo test parcours -- --ignored`.
    #[test]
    #[ignore = "demande le serveur de démonstration de RT One"]
    fn parcours() {
        use crate::item;
        use serde_json::json;
        let cfg = |user: &str| ConnCfg { host: "127.0.0.1".into(), port: 39420, token: if user == "Zoé" { "été" } else { "essai" }.into(), user: user.into(), ..Default::default() };
        let (a, b) = (Api::new(Default::default(), &cfg("Zoé")), Api::new(Default::default(), &cfg("Paul")));
        let next = |api: &Api| api.rx.recv_timeout(std::time::Duration::from_secs(20)).expect("sans réponse").1;
        a.catalog("");
        let Msg::Catalog(Ok(cat)) = next(&a) else { panic!("catalogue") };

        // Une ligne de chaque sorte.
        let stream = RemoteStreamSummary { id: 5, name: "Flux".into(), ..Default::default() };
        let jingle = RemoteJingle { id: 1, title: "Top".into(), path: cat.songs[1].path.clone(), ..Default::default() };
        let mut items = vec![
            item::song(&cat.songs[0]),
            item::jingle(&jingle),
            item::stream(&stream),
            item::random_song(&Default::default()),
            item::random_jingle("Tops"),
            item::template(&cat.playlists[0]),
            json!({ "kind": "SequenceMarker", "title": "PUB", "sequence_id": cat.sequences[0].id }),
            json!({ "kind": "Comment", "title": "Note" }),
            json!({ "kind": "Delay", "title": "DELAY", "marks": { "end": 4.0 } }),
        ];
        items.extend(item::commands().into_iter().map(|(t, v)| json!({ "kind": "Command", "title": t, "command": v })));
        items.iter_mut().for_each(item::complete);
        let mut e = crate::editor::Ple::default();
        e.new_list("Scheduled");
        let mut p = e.edit.take().unwrap();
        p["title"] = json!("Parcours d'été");
        p["items"] = json!(items);
        a.save(1, p, new_key());
        let Msg::Saved { res, .. } = next(&a) else { panic!() };
        let mut p = res.map_err(|e| e.msg).unwrap();
        let id = p["id"].as_u64().unwrap();
        assert!(id > 0);
        for (sent, got) in items.iter().zip(p["items"].as_array().unwrap()) {
            for k in ["kind", "title", "marks", "command", "sequence_id", "template_id", "stream_id", "song_id"] {
                assert!(sent[k].is_null() || sent[k] == got[k], "{k} : {sent} / {got}");
            }
        }

        // Une seule ligne tirée au sort, les autres intactes.
        let mut ask = p.clone();
        ask["items"][4]["rule"] = json!(null);
        a.redraw(p.clone(), ask, 3);
        let Msg::Redrawn { res, .. } = next(&a) else { panic!() };
        let drawn = res.map_err(|e| e.msg).unwrap();
        assert!(drawn["items"][3]["song_id"].is_u64() && drawn["items"][0] == p["items"][0]);

        // Un second poste : lecture seule, et sauvegarde refusée.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        a.open(id, true);
        assert!(matches!(next(&a), Msg::Opened { held: None, res: Ok(_) }));
        b.open(id, true);
        assert!(matches!(next(&b), Msg::Opened { held: Some(_), res: Ok(_) }));
        b.save(1, p.clone(), new_key());
        assert!(matches!(next(&b), Msg::Saved { res: Err(ApiErr { code: 409, .. }), .. }));

        // Une voix d'une seconde devient une ligne prête à sauver.
        let file = std::env::temp_dir().join("Lancement été n°1.wav");
        std::fs::write(&file, vec_wav()).unwrap();
        a.send_local(file.to_string_lossy().into(), "VoiceTrack");
        let Msg::SoundSent { res, .. } = next(&a) else { panic!() };
        let mut voice = res.map_err(|e| e.msg).unwrap().item;
        item::complete(&mut voice);
        assert!(item::is_voice(&voice) && (item::length(&voice) - 1.0).abs() < 0.2, "{voice}");
        p["items"].as_array_mut().unwrap().insert(0, voice);
        a.save(1, p, new_key());
        let Msg::Saved { res, .. } = next(&a) else { panic!() };
        assert_eq!(res.map_err(|e| e.msg).unwrap()["items"].as_array().unwrap().len(), items.len() + 1);

        a.delete(id, "ok".into());
        assert!(matches!(next(&a), Msg::Changed { res: Ok(()), .. }));

        // Un modèle élaboré pour trois jours donne trois playlists datées, visibles dans le catalogue.
        e.new_list("Template");
        let mut m = e.edit.take().unwrap();
        let mut slot = item::random_song(&Default::default());
        item::complete(&mut slot);
        (m["title"], m["items"]) = (json!("Modèle"), json!([slot]));
        a.save(1, m, new_key());
        let Msg::Saved { res, .. } = next(&a) else { panic!() };
        let model = res.map_err(|e| e.msg).unwrap()["id"].as_u64().unwrap();
        let day = |n: i64| (chrono::Local::now().date_naive() + chrono::Duration::days(n)).format("%Y-%m-%d").to_string();
        let b = crate::batch::Batch { start_date: day(1), end_date: day(3), start_sec: 72_000, ..Default::default() };
        a.batch(b.request(model));
        let Msg::Batch(res) = next(&a) else { panic!() };
        let ids = res.map_err(|e| e.msg).unwrap().ids;
        std::thread::sleep(std::time::Duration::from_millis(1500));
        a.catalog("");
        let Msg::Catalog(Ok(after)) = next(&a) else { panic!("catalogue") };
        let dates: Vec<_> = ids.iter().map(|id| after.playlists.iter().find(|p| p.id == *id).map(|p| p.start_date.clone())).collect();
        assert_eq!(dates, [Some(day(1)), Some(day(2)), Some(day(3))]);

        // Chansons trop proches : à l'antenne d'après la file, dans un modèle d'après ses seules lignes.
        let modele = json!({ "kind": "Template", "items": [item::song(&cat.songs[20])] });
        a.rotation((1, 2), json!({ "playlist": null, "at": 0, "replace": false }));
        let Msg::Rotation { key: (1, 2), res: Ok(air) } = next(&a) else { panic!("rotation") };
        assert!(air.dated && air.has(cat.songs[0].id));
        a.rotation((3, 4), json!({ "playlist": modele, "at": null, "replace": false }));
        let Msg::Rotation { res: Ok(m), .. } = next(&a) else { panic!("rotation") };
        assert!(!m.dated && m.has(cat.songs[20].id) && m.songs[&cat.songs[20].id][0].text(m.at) == "Déjà dans cette playlist, à la ligne 1");

        // À la corbeille puis de retour : la liste le montre à chaque fois.
        for (kind, shown) in [("Trashed", "trashed"), ("Scheduled", "scheduled")] {
            a.change_kind(ids[0], kind, "ok".into(), None);
            assert!(matches!(next(&a), Msg::Changed { res: Ok(()), .. }));
            std::thread::sleep(std::time::Duration::from_millis(1500));
            a.catalog("");
            let Msg::Catalog(Ok(c)) = next(&a) else { panic!("catalogue") };
            assert_eq!(c.playlists.iter().find(|p| p.id == ids[0]).unwrap().kind, shown);
        }
        // Vider la corbeille n'emporte que ce qui y est encore.
        a.change_kind(ids[0], "Trashed", "ok".into(), None);
        assert!(matches!(next(&a), Msg::Changed { res: Ok(()), .. }));
        std::thread::sleep(std::time::Duration::from_millis(1500));
        a.empty_bin(vec![ids[0], ids[1], 424242]);
        let Msg::Emptied { gone, res: Ok(()) } = next(&a) else { panic!("corbeille") };
        assert_eq!(gone, [ids[0]]);
        // Plusieurs à la fois : déplacées, puis supprimées ; celle qui n'existe plus ne gêne pas les autres.
        a.many(vec![ids[1], 424242, ids[2]], Some("Archived"), None);
        assert!(matches!(next(&a), Msg::Many { ids: ok, deleted: false, res: Ok(()) } if ok == [ids[1], ids[2]]));
        std::thread::sleep(std::time::Duration::from_millis(1500));
        a.catalog("");
        let Msg::Catalog(Ok(c)) = next(&a) else { panic!("catalogue") };
        assert!(ids[1..].iter().all(|id| c.playlists.iter().any(|p| p.id == *id && p.kind == "archived")));
        a.many(ids[1..].to_vec(), None, None);
        assert!(matches!(next(&a), Msg::Many { ids: ok, deleted: true, res: Ok(()) } if ok == ids[1..]));
        for id in [model] {
            a.delete(id, "ok".into());
            assert!(matches!(next(&a), Msg::Changed { res: Ok(()), .. }));
        }

        // Les sons arrivent à partir d'un simple nom de fichier, et un son absent le dit.
        use rt_bricks::remote;
        remote::connect(a.opener(), || {});
        a.know(cat.songs.iter().map(|s| (s.path.clone(), s.id.to_string())));
        let wait = |s: &remote::Sound| {
            let t = std::time::Instant::now();
            while !s.done() && t.elapsed().as_secs() < 20 {
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let mut ok = 0;
        for song in cat.songs.iter().take(12) {
            assert!(!song.path.contains(['/', '\\']));
            let (s, t) = (remote::sound(&song.path).unwrap(), std::time::Instant::now());
            while s.ready() < 0.5 && !s.done() {
                std::thread::sleep(Duration::from_millis(1));
            }
            let first = t.elapsed();
            wait(&s);
            println!("{} : écoutable en {first:.0?}, complet en {:.0?}, {:?} {:?}", song.path, t.elapsed(), s.length(), s.error());
            ok += s.length().is_some_and(|l| l > 1.0) as u32;
        }
        assert!(ok >= 11, "{ok} sons lus");
        let s = remote::sound("C:/ailleurs.mp3").unwrap();
        wait(&s);
        assert_eq!(s.error().as_deref(), Some("Son inconnu de RT One"));
        assert!(a.open_sound_at(&cat.songs[0].id.to_string(), 1000));

        // La fiche complète d'une chanson, avec un autre fichier pris sur ce PC.
        let f = Api::new(Default::default(), &ConnCfg { token: "été".into(), ..cfg("Fiches") });
        let id = cat.songs[1].id;
        f.sheet(false, id, true);
        let Msg::Sheet { play: true, res: Ok(mut sheet), .. } = next(&f) else { panic!("fiche") };
        let new = std::env::temp_dir().join("rtlink-parcours.wav");
        std::fs::write(&new, vec_wav()).unwrap();
        (sheet["title"], sheet["bpm"]) = (json!("Été changé"), json!(120.0));
        let song: Song = serde_json::from_value(sheet.clone()).unwrap();
        f.save_sheet(false, song.clone(), sheet.clone(), Value::Null, (false, false), Some(new.to_string_lossy().into()));
        let Msg::SheetSaved { local: Some((_, Some(there))), res, .. } = next(&f) else { panic!("envoi du fichier") };
        let back = res.map_err(|e| e.msg).unwrap();
        assert_eq!((back["title"].as_str(), back["path"].as_str()), (Some("Été changé"), Some(there.as_str())));
        a.save_sheet(false, song, sheet, Value::Null, (false, false), None);
        assert!(matches!(next(&a), Msg::SheetSaved { res: Err(ApiErr { code: 403, .. }), .. }));

        // Agenda / News : créé, rempli d'un son de ce PC, changé, habillé, puis supprimé.
        use crate::news::Then;
        let list = |api: &Api| {
            api.news_list(0);
            let Msg::NewsList(Ok(l)) = next(api) else { panic!("agendas") };
            l
        };
        let ask = |api: &Api, op: Value| {
            api.news_do(op, &new_key(), Then::Say(String::new()));
            let Msg::NewsDone { res, .. } = next(api) else { panic!("agenda") };
            res.map_err(|e| e.code)
        };
        let old = list(&a);
        a.news_list(old.rev);
        assert!(matches!(next(&a), Msg::NewsList(Ok(NewsList { news: None, .. }))), "rien de neuf");
        let nid = ask(&a, json!({ "op": "create", "name": "Agenda d'été" })).unwrap()["id"].as_u64().unwrap();
        a.news_sound(1, file.to_string_lossy().into(), "VoiceTrack");
        let Msg::NewsSound { res, .. } = next(&a) else { panic!() };
        let there = res.map_err(|e| e.msg).unwrap().item["path"].clone();
        let story = rt_bricks::story::Story { title: "Fête".into(), path: there.as_str().unwrap().into(), days: vec![true, true, true, true, true, false, false], ..Default::default() };
        let sid = ask(&a, json!({ "op": "story", "news": nid, "story": story })).unwrap()["id"].as_u64().unwrap();
        let block = |l: &NewsList| l.news.as_ref().unwrap().iter().find(|b| b.id == nid).cloned();
        let b = block(&list(&a)).unwrap();
        assert!(b.name == "Agenda d'été" && b.stories[0].story == rt_bricks::story::Story { id: sid, ..story.clone() });
        let changed = json!({ "op": "story", "news": nid, "rev": b.stories[0].rev, "story": rt_bricks::story::Story { id: sid, title: "Fête du village".into(), ..story } });
        let back = ask(&a, changed.clone()).unwrap();
        assert_eq!(ask(&a, changed), Err(409));
        let mut row = item::random_jingle("Tops");
        item::complete(&mut row);
        ask(&a, json!({ "op": "pack", "news": nid, "rev": b.pack_rev, "before": [row], "between": [], "after": [] })).unwrap();
        let b = block(&list(&a)).unwrap();
        assert!(b.stories[0].rev == back["rev"] && b.stories[0].story.title == "Fête du village" && b.before[0]["uid"] != 0);
        // Le son d'un agenda s'écoute d'ici, même hors des dossiers de réception.
        let own = &old.news.as_ref().unwrap()[0].stories[0].story.path;
        assert!(a.open_sound_at(&format!("file?path={}", enc(own)), 1000));
        // Droits : lire seulement, ou ajouter sans pouvoir supprimer.
        let c = Api::new(Default::default(), &ConnCfg { token: "été".into(), ..cfg("Créateur") });
        let l = Api::new(Default::default(), &ConnCfg { token: "été".into(), ..cfg("Lecteur") });
        assert!(block(&list(&l)).is_some());
        let copy = json!({ "op": "copy_story", "news": nid, "story": sid, "to": nid });
        assert_eq!((ask(&l, copy.clone()).err(), ask(&c, copy).err(), ask(&c, json!({ "op": "delete", "id": nid })).err()), (Some(403), None, Some(403)));
        ask(&a, json!({ "op": "delete", "id": nid })).unwrap();
        assert!(block(&list(&a)).is_none());

        // Un compte sans droit : ses autorisations arrivent, et RT One refuse le reste.
        let l = Api::new(Default::default(), &ConnCfg { token: "été".into(), ..cfg("Lecteur") });
        l.status();
        let Msg::Status(Ok((_, me))) = next(&l) else { panic!("compte refusé") };
        assert_eq!((me.username.as_str(), me.is_admin, me.playlists), ("Lecteur", false, Perm::default()));
        l.delete(9000, "ok".into());
        assert!(matches!(next(&l), Msg::Changed { res: Err(ApiErr { code: 403, .. }), .. }));
        let x = Api::new(Default::default(), &ConnCfg { token: "faux".into(), ..cfg("Lecteur") });
        x.status();
        assert!(matches!(next(&x), Msg::Status(Err(ApiErr { code: 401, .. }))));
    }
}
