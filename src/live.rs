//! Prise d'antenne en direct (type MB Live) sur le port unique de RT One (`/api/live`).
//!
//! - Flux TCP bidirectionnel persistant (`TCP_NODELAY`) :
//!   - Montant : voix micro, état ON AIR, commande NEXT, PING, modifications de la file et boutons.
//!   - Descendant : retour antenne **Mix-Minus (N-1)** (sans sa propre voix), PONG (RTT + jitter),
//!     état de l'antenne, et file à chaque changement (voir `air.rs`).
//! - Les chronos affichés (Restant / Intro / Outro) sont automatiquement compensés par la latence
//!   totale mesurée pour que la voix arrive pile avant le chant sur RT One.

use crate::i18n::tr;
use crate::app::{empty, App};
use rt_bricks::logger::log;
use crate::client::ConnCfg;
use crate::kit::*;
use crate::protocol::{AirQueue, LiveSnapshot};
use crate::theme::*;
use rt_bricks::ai_view::{Wish, G_AI};
use crate::widgets::{compact_menu, db_pos, menu_row, meter, tile, tinted, waveform, Icon, Tile};
use eframe::egui::{self, pos2, vec2, Align2, Rect, RichText, Sense, Ui};
use crate::mic::{Mic, DEFAULT_MIC};
use crate::monitor::Monitor;
use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::cpal;
use rodio::{OutputStream, Sink};
use rt_bricks::audio::{Vu, VuFeed};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub const LIVE_MIC_AUDIO: u8 = 1;
const LIVE_TALK_STATE: u8 = 2;
const LIVE_CMD_NEXT: u8 = 3;
const LIVE_PING: u8 = 4;
const LIVE_CMD_NEXT_KEEP: u8 = 6;
const LIVE_EDIT: u8 = 7;
const LIVE_CONTROL: u8 = 8;
const LIVE_MONITOR_AUDIO: u8 = 10;
const LIVE_PONG: u8 = 11;
const LIVE_STATUS: u8 = 12;
const LIVE_MONITOR_ADPCM_24K: u8 = 13;
/// Retour casque d'un RT One à jour (demandé par `son=2`).
const LIVE_MONITOR_CLEAN: u8 = 18;
const LIVE_QUEUE: u8 = 14;
const LIVE_WAVE: u8 = 15;
const LIVE_KICKED: u8 = 16;
/// Voix/flux direct PCM 16 bits 48 kHz stéréo entrelacé (`[L, R, ...]`).
pub const LIVE_MIC_STEREO_AUDIO: u8 = 17;

/// Refus de RT One qu'un nouvel essai ne changerait pas.
/// Trop de demandes : RT One ne répond plus pendant un moment.
const BUSY: &str = k!("RT One a reçu trop d'essais depuis cette adresse : nouvel essai dans trente secondes.");
const REFUSED: [&str; 3] = [
    k!("Votre compte n'a pas le droit de prendre l'antenne en direct."),
    k!("L'antenne est déjà prise en direct par quelqu'un d'autre."),
    k!("Identifiants refusés."),
];

pub const DEFAULT_OUT: &str = k!("Sortie par défaut");

pub fn same_device(a: &str, b: &str) -> bool {
    fn norm(s: &str) -> &str {
        let t = s.trim();
        if t.is_empty() || t == DEFAULT_OUT { DEFAULT_OUT } else { t }
    }
    norm(a).eq_ignore_ascii_case(norm(b))
}

pub fn output_devices() -> Vec<String> {
    let mut v = vec![DEFAULT_OUT.to_string()];
    if let Ok(devs) = cpal::default_host().output_devices() {
        for d in devs {
            if let Ok(n) = d.name() {
                v.push(n);
            }
        }
    }
    v
}

fn find_output(name: &str) -> Option<cpal::Device> {
    cpal::default_host().output_devices().ok()?.find(|d| d.name().ok().as_deref() == Some(name))
}

/// Vrai si la carte choisie est absente et que celle du système la remplace.
fn open_output_stream(device: &str) -> Result<((OutputStream, rodio::OutputStreamHandle), bool), String> {
    let t = device.trim();
    let instead = !t.is_empty() && t != DEFAULT_OUT;
    if instead {
        if let Some(dev) = find_output(t) {
            return OutputStream::try_from_device(&dev).map(|o| (o, false)).map_err(|e| tf!("Sortie audio ({t}) : {e}"));
        }
        log("WARN", &format!("Sortie « {t} » introuvable : sortie par défaut utilisée"));
    }
    OutputStream::try_default().map(|o| (o, instead)).map_err(|e| tf!("Sortie audio : {e}"))
}

const IMA_INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];
const IMA_STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

/// Décode de l'IMA ADPCM (deux échantillons par octet), à partir de l'état donné.
pub fn adpcm(mut level: i32, index: i32, data: &[u8]) -> impl Iterator<Item = i16> + '_ {
    let mut index = index.clamp(0, 88);
    data.iter().flat_map(|b| [b & 0x0F, b >> 4]).map(move |c| {
        let step = IMA_STEP_TABLE[index as usize];
        let mut by = step >> 3;
        for (bit, part) in [(4u8, step), (2, step >> 1), (1, step >> 2)] {
            if c & bit != 0 {
                by += part;
            }
        }
        level = (if c & 8 != 0 { level - by } else { level + by }).clamp(-32768, 32767);
        index = (index + IMA_INDEX_TABLE[c as usize]).clamp(0, 88);
        level as i16
    })
}

fn enc_hdr(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Horloge du programme : une remise à l'heure de l'ordinateur ne fausse pas la mesure du retard.
fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Voix gardée au plus quand le réseau se bloque (trames de 10 ms) : la plus vieille est jetée, les ordres passent.
const VOICE_WAITING: usize = 30;

fn drop_old_voice(q: &mut VecDeque<OutCmd>) {
    let mut extra = q.iter().filter(|c| matches!(c, OutCmd::Mic(..))).count().saturating_sub(VOICE_WAITING);
    if extra > 0 {
        q.retain(|c| {
            let old = extra > 0 && matches!(c, OutCmd::Mic(..));
            extra -= old as usize;
            !old
        });
    }
}

fn write_frame(w: &mut TcpStream, kind: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut head = [0u8; 5];
    head[0] = kind;
    head[1..5].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    w.write_all(&head)?;
    if !payload.is_empty() {
        w.write_all(payload)?;
    }
    w.flush()
}

/// Ferme le micro chez RT One, qui joue d'abord la voix reçue, puis passe au suivant si `next`.
fn close_mic(w: &mut TcpStream, next: bool) -> std::io::Result<()> {
    write_frame(w, LIVE_TALK_STATE, &[0])?;
    if next {
        write_frame(w, LIVE_CMD_NEXT, &[])?;
    }
    Ok(())
}

/// Remplit `buf`, même si les données arrivent en plusieurs fois. RT One envoie son état dix fois par
/// seconde : un long silence veut dire que la liaison est perdue.
fn read_whole(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<()> {
    let (mut n, mut last) = (0, Instant::now());
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            Ok(k) => (n, last) = (n + k, Instant::now()),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) && last.elapsed() < Duration::from_secs(9) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn read_frame(r: &mut impl Read) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    read_whole(r, &mut head)?;
    let kind = head[0];
    let len = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if len > 2 * 1024 * 1024 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Trame trop grande"));
    }
    let mut buf = vec![0u8; len];
    if len > 0 {
        read_whole(r, &mut buf)?;
    }
    Ok((kind, buf))
}

/// Entre deux essais de liaison.
const RETRY: Duration = Duration::from_secs(2);
/// Temps laissé à une adresse pour répondre.
const DIAL: Duration = Duration::from_secs(6);

/// Ce que dit une adresse complète : chiffrée ou non, serveur et port, puis le dossier, s'il y en a un.
pub fn parts(url: &str) -> (bool, String, String) {
    let (kind, rest) = url.split_once("://").unwrap_or(("http", url));
    let (host, dir) = rest.split_once('/').unwrap_or((rest, ""));
    // « nom:secret@serveur » : seul le serveur compte ici.
    let host = host.rsplit_once('@').map_or(host, |x| x.1);
    let safe = kind.eq_ignore_ascii_case("https");
    let port = host.rsplit_once(':').is_some_and(|(h, p)| (!h.contains(':') || h.ends_with(']')) && p.parse::<u16>().is_ok());
    let addr = if port { host.to_string() } else { format!("{host}:{}", if safe { 443 } else { 80 }) };
    let dir = dir.trim_matches('/');
    (safe, addr, if dir.is_empty() { String::new() } else { format!("/{dir}") })
}

/// Ouvre la liaison, chiffrée pour une adresse en https.
/// `stop` : on n'en veut plus. Une adresse peut en désigner plusieurs, essayées l'une après l'autre : sans cela, un
/// ancien essai aboutirait après le nouveau, et prendrait sa place.
fn dial(safe: bool, addr: &str, trust: &crate::tls::Trust, stop: &AtomicBool) -> Result<TcpStream, String> {
    let fail = |e: String| tf!("Connexion live impossible ({addr}) : {e}");
    let mut last = t!("adresse introuvable").to_string();
    for a in addr.to_socket_addrs().map_err(|e| fail(e.to_string()))? {
        let made = TcpStream::connect_timeout(&a, DIAL);
        if stop.load(Ordering::Relaxed) {
            return Err(String::new());
        }
        match made {
            Ok(s) if safe => {
                let host = addr.rsplit_once(':').map_or(addr, |x| x.0);
                return crate::tls::pipe(s, host, trust).map_err(|e| if trust.refused().is_some() { t!("Le certificat de ce RT One n'est pas encore accepté sur ce PC.").into() } else { fail(e) });
            }
            Ok(s) => return Ok(s),
            Err(e) => last = e.to_string(),
        }
    }
    Err(fail(last))
}

pub enum OutCmd {
    Mic(u8, Vec<u8>),
    Talk(bool),
    StopAndNext,
    /// La fin de la voix est partie : la fermeture du micro peut suivre.
    VoiceEnd,
    NextOnly,
    /// Modification de la file, ou bouton (JSON).
    Air(u8, Vec<u8>),
    Close,
}

enum InEvt {
    /// Vrai si ce RT One ne connaît pas encore la file modifiable à distance.
    Connected(bool),
    Status(LiveSnapshot),
    Queue(AirQueue),
    /// Spectre d'un objet : son numéro, et ses crêtes.
    Wave(u64, Vec<f32>),
    Pong { rtt_ms: f64, host_jitter_ms: f64 },
    Error(String),
    /// Certificat pas encore accepté : son serveur, et son empreinte.
    Cert(String, String),
    /// RT One vient de retirer l'accès au direct.
    Kicked(String),
    Closed,
}

/// Latences moyennées sur une seconde : réseau, réserve de RT One, retour casque (ms).
#[derive(Default)]
struct Latency {
    sum: [f64; 3],
    n: u32,
    from: Option<Instant>,
    shown: [f64; 3],
}

impl Latency {
    fn add(&mut self, now: Instant, ms: [f64; 3]) {
        let from = *self.from.get_or_insert(now);
        (0..3).for_each(|i| self.sum[i] += ms[i]);
        self.n += 1;
        // La première mesure s'affiche sans attendre.
        if self.shown == [0.0; 3] || now.duration_since(from) >= Duration::from_secs(1) {
            self.shown = self.sum.map(|s| s / self.n as f64);
            (self.sum, self.n, self.from) = ([0.0; 3], 0, Some(now));
        }
    }
    fn total(&self) -> f64 {
        self.shown.iter().sum()
    }
}

pub struct Live {
    latency: Latency,
    /// Envoyée à RT One, qui l'affiche aussi.
    latency_ms: Arc<AtomicU32>,
    pub want_connected: bool,
    last_cfg: Option<(ConnCfg, String)>,
    last_retry: Option<Instant>,
    /// Attente avant le prochain essai.
    pause: Duration,
    /// Arrête un essai de liaison en cours, et dit quand son fil a fini.
    stop: Arc<AtomicBool>,
    over: Option<Receiver<()>>,
    /// Certificat refusé, à montrer.
    pub cert: Option<(String, String)>,
    connected: bool,
    pub connecting: bool,
    pub old_host: bool,
    /// Une nouvelle liaison vient de s'ouvrir.
    pub fresh: bool,
    /// Files reçues, pas encore prises par `air.rs`.
    pub queues: Vec<AirQueue>,
    /// Spectre de l'objet à l'antenne, calculé par RT One.
    pub wave: (u64, Vec<f32>),
    /// Ni carte son ni micro : essais et captures.
    pub muted: bool,
    talking: bool,
    monitor_on: bool,
    monitor_muted: Arc<AtomicBool>,
    monitor_buf: Monitor,
    _monitor_out: Option<(OutputStream, Sink)>,
    /// Dernière lecture vue de la carte son du retour, et dernier essai de l'ouvrir.
    monitor_heard: (u32, Instant),
    monitor_tried: Instant,
    /// La carte choisie manque : celle du système la remplace. Puis la recherche en cours de la première.
    monitor_instead: bool,
    monitor_back: Option<Receiver<bool>>,
    monitor_err: Option<String>,
    /// Niveau du retour, tel qu'il sort de la carte son.
    pub vu: Vu,
    tx: Option<Sender<OutCmd>>,
    rx: Option<Receiver<InEvt>>,
    mic: Mic,
    mic_level_ui: [f32; 2],
    /// La page « Direct » a été vue pour la dernière fois : ailleurs, le micro se referme.
    mic_seen: Option<Instant>,
    /// Micro ouvert ici, mais fermé dans RT One depuis cet instant.
    talk_off: Option<Instant>,
    /// Premier clic sur STOP : le second, dans les secondes qui suivent, arrête l'antenne.
    stop_asked: Option<Instant>,
    /// Dernier SUIVANT envoyé.
    next_at: Option<Instant>,
    pub mic_device: String,
    pub mic_stereo: bool,
    pub mic_devices: Vec<String>,
    pub out_device: String,
    pub out_devices: Vec<String>,
    pub snap: LiveSnapshot,
    snap_at: Option<Instant>,
    pub rtt_ms: f64,
    pub host_jitter_ms: f64,
    pub err: Option<String>,
    noted: (bool, bool, Option<String>, Option<String>),
    /// Accès retiré pendant le direct : à dire, quelle que soit la page ouverte.
    pub kicked: Option<String>,
    /// Micro coupé sans qu'on l'ait demandé : à dire aussi, partout.
    pub lost_mic: Option<String>,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            want_connected: false,
            last_cfg: None,
            last_retry: None,
            pause: RETRY,
            stop: Default::default(),
            over: None,
            cert: None,
            connected: false,
            connecting: false,
            old_host: false,
            fresh: false,
            queues: vec![],
            wave: (0, vec![]),
            muted: false,
            talking: false,
            monitor_on: true,
            monitor_muted: Arc::new(AtomicBool::new(false)),
            monitor_buf: Monitor::default(),
            _monitor_out: None,
            monitor_heard: (0, Instant::now()),
            monitor_tried: Instant::now(),
            monitor_instead: false,
            monitor_back: None,
            monitor_err: None,
            vu: Vu::default(),
            tx: None,
            rx: None,
            mic: Mic::default(),
            mic_level_ui: [0.0; 2],
            mic_seen: None,
            talk_off: None,
            stop_asked: None,
            next_at: None,
            mic_device: DEFAULT_MIC.into(),
            mic_stereo: false,
            mic_devices: vec![],
            out_device: DEFAULT_OUT.into(),
            out_devices: vec![],
            snap: LiveSnapshot::default(),
            snap_at: None,
            latency: Latency::default(),
            latency_ms: Default::default(),
            rtt_ms: 0.0,
            host_jitter_ms: 0.0,
            err: None,
            noted: Default::default(),
            kicked: None,
            lost_mic: None,
        }
    }
}

impl Live {
    pub fn is_talking(&self) -> bool {
        self.connected && self.talking
    }

    pub fn is_connected(&self) -> bool {
        self.connected
    }

    /// Le direct est demandé, même si la liaison est coupée pour l'instant.
    pub fn wanted(&self) -> bool {
        self.want_connected
    }

    /// Instant du dernier état reçu.
    pub fn since(&self) -> Option<Instant> {
        self.snap_at
    }

    fn air(&self, kind: u8, v: &serde_json::Value) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(OutCmd::Air(kind, v.to_string().into_bytes()));
        }
    }
    /// Modification de la file à l'antenne.
    pub fn edit(&self, v: &serde_json::Value) {
        self.air(LIVE_EDIT, v);
    }
    /// Bouton de RT One.
    pub fn control(&self, v: &serde_json::Value) {
        self.air(LIVE_CONTROL, v);
    }

    /// Sans carte son, rien n'attend : les compteurs n'ont pas ce retard à rattraper.
    fn monitor_ms(&self) -> f64 {
        if self._monitor_out.is_some() { self.monitor_buf.waiting_ms() } else { 0.0 }
    }

    /// Garde ouvert le micro choisi : le vu-mètre bouge même sans parler.
    fn watch_mic(&mut self) {
        self.mic.set_stereo(self.mic_stereo);
        if !self.muted {
            self.mic.watch(&self.mic_device, self.talking);
            if self.talking && self.mic.err.is_some() {
                let e = self.mic.err.clone().unwrap_or_default();
                self.lose_mic(tf!("Micro coupé, votre voix ne passe plus à l'antenne : {e}"));
            }
        }
    }

    fn lose_mic(&mut self, why: String) {
        self.stop_talk();
        self.lost_mic = Some(why);
    }

    /// Liaison tombée. En parlant, la voix ne passe plus : à dire partout, pas seulement sur cette page.
    fn cut(&mut self) {
        (self.connected, self.connecting) = (false, false);
        if self.talking {
            self.lose_mic(t!("Liaison coupée, votre voix ne passe plus à l'antenne. Une fois la liaison revenue, cliquez sur PARLER pour reprendre.").into());
        }
        self.stop_talk();
    }

    /// Rouvre le retour casque s'il s'est tu, et revient à la carte choisie dès qu'elle est rebranchée.
    fn watch_monitor(&mut self) {
        if !self.connected || self.muted {
            return;
        }
        let beat = self.monitor_buf.beat();
        if beat != self.monitor_heard.0 {
            self.monitor_heard = (beat, Instant::now());
        }
        // Ouvrir ou chercher une carte prend du temps : pas à chaque image, ni pendant qu'on parle si le son sort.
        if self.monitor_tried.elapsed() < Duration::from_secs(3) {
            return;
        }
        // Aucune carte ne s'est ouverte : attendre qu'il y en ait une, sans refaire l'essai ici, où il figerait l'écran.
        let lost = self._monitor_out.is_none() && self.monitor_err.is_some();
        let silent = self._monitor_out.is_none() || self.monitor_heard.1.elapsed() > Duration::from_secs(3);
        if silent && !lost {
            self.open_monitor();
        } else if lost || (self.monitor_instead && !self.talking) {
            self.monitor_tried = Instant::now();
            // Une carte absente peut faire attendre le système : cherchée à côté.
            let found = self.monitor_back.as_ref().map(|r| r.try_recv());
            if found == Some(Ok(true)) {
                self.monitor_back = None;
                return self.open_monitor();
            }
            if !matches!(found, Some(Err(std::sync::mpsc::TryRecvError::Empty))) {
                let ((tx, rx), want) = (channel(), self.out_device.trim().to_string());
                std::thread::spawn(move || tx.send(find_output(&want).is_some() || (lost && cpal::default_host().default_output_device().is_some())));
                self.monitor_back = Some(rx);
            }
        }
    }

    /// Prend une autre entrée, tout de suite si le micro est ouvert.
    pub fn set_mic(&mut self, mic: &str) {
        self.mic_device = mic.into();
        if let Some((_, m)) = &mut self.last_cfg {
            *m = mic.into();
        }
        if self.mic.is_open() {
            let _ = self.mic.need(mic);
        }
    }

    /// Bascule l'envoi du Direct entre mono et stéréo, même en parlant.
    pub fn set_mic_stereo(&mut self, stereo: bool) {
        self.mic_stereo = stereo;
        self.mic.set_stereo(stereo);
    }

    /// Niveau de cette entrée si le Direct l'écoute déjà : inutile de l'ouvrir une deuxième fois.
    pub fn mic_vu(&self, device: &str) -> Option<[f32; 2]> {
        self.mic.listens(device).then_some(self.mic_level_ui)
    }

    /// Note au journal ce qui a changé depuis la dernière fois.
    fn note(&mut self) {
        let now = (self.connected, self.is_talking(), self.err.clone(), self.mic.err.clone());
        if now == self.noted {
            return;
        }
        let was = std::mem::replace(&mut self.noted, now);
        let now = &self.noted;
        if was.0 != now.0 {
            log("DIRECT", if now.0 { "Direct ouvert" } else { "Direct fermé" });
        }
        if was.1 != now.1 {
            log("DIRECT", if now.1 { "Micro ouvert à l'antenne" } else { "Micro fermé" });
        }
        for (old, new) in [(&was.2, &now.2), (&was.3, &now.3)] {
            if let Some(e) = new.as_ref().filter(|_| old != new) {
                log("ERROR", &format!("Direct : {e}"));
            }
        }
    }

    /// Latence totale estimée (aller-retour réseau + jitter buffer hôte + tampon retour local), en secondes.
    pub fn total_latency_secs(&self) -> f64 {
        (self.latency.total() / 1000.0).clamp(0.0, 5.0)
    }

    /// Coupe temporairement le retour N-1 si la pré-écoute utilise la même carte son.
    /// Dès que la pré-écoute s'arrête, le retour revient uniquement si `monitor_on` est actif.
    pub fn sync_preview_duck(&self, preview_playing: bool, same_dev: bool) {
        let muted = !self.monitor_on || (same_dev && preview_playing);
        self.monitor_muted.store(muted, Ordering::Relaxed);
    }

    /// Change la carte son utilisée pour le retour Mix-Minus (N-1) à chaud.
    pub fn apply_output_device(&mut self, device: &str) {
        self.out_device = if device.trim().is_empty() { DEFAULT_OUT.into() } else { device.to_string() };
        if self.connected {
            self.open_monitor();
        }
    }

    pub fn connect(&mut self, cfg: &ConnCfg, mic: &str) {
        self.want_connected = true;
        self.last_cfg = Some((cfg.clone(), mic.to_string()));
        self.last_retry = Some(Instant::now());
        self.connect_once(cfg, mic);
    }

    fn connect_once(&mut self, cfg: &ConnCfg, mic: &str) {
        self.disconnect_socket();
        self.connecting = true;
        self.err = None;
        if !mic.is_empty() {
            self.mic_device = mic.to_string();
        }
        let (out_tx, out_rx) = channel::<OutCmd>();
        let (in_tx, in_rx) = channel::<InEvt>();
        self.tx = Some(out_tx.clone());
        self.mic.send_to(Some(out_tx));
        self.rx = Some(in_rx);
        self.monitor_muted.store(!self.monitor_on, Ordering::Relaxed);

        self.stop = Default::default();
        let ((over_tx, over_rx), stop, trust) = (channel::<()>(), self.stop.clone(), cfg.trust());
        self.over = Some(over_rx);
        let url = cfg.base_url();
        let auth = format!("User {}:{}", enc_hdr(cfg.user.trim()), enc_hdr(cfg.token.trim()));
        let mon_buf = self.monitor_buf.clone();
        let latency_ms = self.latency_ms.clone();

        std::thread::spawn(move || {
            // Rendu à la toute fin, quel que soit le chemin.
            let _over = over_tx;
            let (safe, addr, dir) = parts(&url);
            let mut stream = match dial(safe, &addr, &trust, &stop) {
                Ok(s) => s,
                Err(e) => {
                    if let Some((at, print)) = trust.refused().filter(|_| safe) {
                        let _ = in_tx.send(InEvt::Cert(at, print));
                    }
                    let _ = in_tx.send(InEvt::Error(e));
                    return;
                }
            };
            let _ = stream.set_nodelay(true);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            // Réseau figé : la liaison est refaite au lieu d'attendre sans fin.
            let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
            let req = format!(
                "GET {dir}/api/live?v=2&son=2 HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {auth}\r\nConnection: Upgrade\r\nUpgrade: rt-live\r\n\r\n"
            );
            if stream.write_all(req.as_bytes()).and_then(|_| stream.flush()).is_err() {
                let _ = in_tx.send(InEvt::Error(t!("Échec d'envoi de la requête live").into()));
                return;
            }
            let read_clone = match stream.try_clone() {
                Ok(c) => c,
                Err(e) => {
                    let _ = in_tx.send(InEvt::Error(e.to_string()));
                    return;
                }
            };
            let mut reader = BufReader::new(read_clone);
            let mut status_line = String::new();
            if reader.read_line(&mut status_line).is_err() || !status_line.contains("101") {
                let msg = if status_line.contains("403") {
                    tr(REFUSED[0])
                } else if status_line.contains("409") {
                    tr(REFUSED[1])
                } else if status_line.contains("401") {
                    tr(REFUSED[2])
                } else if status_line.contains("429") {
                    tr(BUSY)
                } else {
                    t!("RT One n'a pas accepté le flux direct (/api/live).")
                };
                let _ = in_tx.send(InEvt::Error(msg.into()));
                return;
            }
            let mut old_host = true;
            loop {
                let mut line = String::new();
                if !matches!(reader.read_line(&mut line), Ok(n) if n > 0) {
                    let _ = in_tx.send(InEvt::Error(t!("RT One n'a pas accepté le flux direct (/api/live).").into()));
                    return;
                }
                if line.trim().is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("x-rt-live:") {
                    old_host = v.trim().parse::<u32>().is_ok_and(|v| v < 2);
                }
            }
            let _ = in_tx.send(InEvt::Connected(old_host));
            let done = Arc::new(AtomicBool::new(false));
            let done_r = done.clone();
            let in_tx_r = in_tx.clone();
            let mon_r = mon_buf.clone();

            let reader_thread = std::thread::spawn(move || {
                while !done_r.load(Ordering::Relaxed) {
                    match read_frame(&mut reader) {
                        Ok((LIVE_MONITOR_ADPCM_24K, payload)) => {
                            mon_r.old_24k(&payload);
                        }
                        Ok((LIVE_MONITOR_CLEAN, payload)) => mon_r.packet(&payload),
                        Ok((LIVE_MONITOR_AUDIO, payload)) => mon_r.raw_48k(&payload),
                        Ok((LIVE_PONG, payload)) if payload.len() >= 12 => {
                            let t_send = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                            let host_jitter_ms = u32::from_le_bytes(payload[8..12].try_into().unwrap()) as f64;
                            let rtt_ms = now_ms().saturating_sub(t_send) as f64;
                            let _ = in_tx_r.send(InEvt::Pong { rtt_ms, host_jitter_ms });
                        }
                        Ok((LIVE_STATUS, payload)) => {
                            if let Ok(snap) = serde_json::from_slice::<LiveSnapshot>(&payload) {
                                let _ = in_tx_r.send(InEvt::Status(snap));
                            }
                        }
                        Ok((LIVE_QUEUE, payload)) => {
                            if let Ok(q) = serde_json::from_slice(&payload) {
                                let _ = in_tx_r.send(InEvt::Queue(q));
                            }
                        }
                        Ok((LIVE_WAVE, payload)) if payload.len() > 8 => {
                            let uid = u64::from_le_bytes(payload[..8].try_into().unwrap());
                            let _ = in_tx_r.send(InEvt::Wave(uid, payload[8..].iter().map(|b| *b as f32 / 255.0).collect()));
                        }
                        Ok((LIVE_KICKED, payload)) => {
                            let _ = in_tx_r.send(InEvt::Kicked(crate::relay::told(&String::from_utf8_lossy(&payload))));
                            break;
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
                done_r.store(true, Ordering::Relaxed);
                let _ = in_tx_r.send(InEvt::Closed);
            });

            let mut last_ping = Instant::now() - Duration::from_secs(2);
            // Micro refermé ici, fin de la voix encore en route : depuis quand, et s'il faut passer au suivant.
            let mut ending: Option<(Instant, bool)> = None;
            let mut waiting: VecDeque<OutCmd> = VecDeque::new();
            while !done.load(Ordering::Relaxed) {
                waiting.extend(out_rx.try_iter());
                drop_old_voice(&mut waiting);
                match waiting.pop_front().map_or_else(|| out_rx.recv_timeout(Duration::from_millis(100)), Ok) {
                    Ok(OutCmd::Mic(kind, bytes)) => {
                        if write_frame(&mut stream, kind, &bytes).is_err() {
                            break;
                        }
                    }
                    Ok(OutCmd::Talk(false)) => ending = Some((Instant::now(), false)),
                    Ok(OutCmd::Talk(true)) => {
                        // Reprise avant que la fermeture soit partie : le micro reste ouvert.
                        if ending.take().is_some_and(|e| e.1) && write_frame(&mut stream, LIVE_CMD_NEXT_KEEP, &[]).is_err() {
                            break;
                        }
                        if write_frame(&mut stream, LIVE_TALK_STATE, &[1]).is_err() {
                            break;
                        }
                    }
                    Ok(OutCmd::VoiceEnd) => {
                        if ending.take().is_some_and(|e| close_mic(&mut stream, e.1).is_err()) {
                            break;
                        }
                    }
                    Ok(OutCmd::StopAndNext) => {
                        if let Some(e) = &mut ending {
                            e.1 = true;
                        } else if write_frame(&mut stream, LIVE_CMD_NEXT, &[]).is_err() {
                            break;
                        }
                    }
                    Ok(OutCmd::NextOnly) => {
                        if write_frame(&mut stream, LIVE_CMD_NEXT_KEEP, &[]).is_err() {
                            break;
                        }
                    }
                    Ok(OutCmd::Air(kind, json)) => {
                        if write_frame(&mut stream, kind, &json).is_err() {
                            break;
                        }
                    }
                    Ok(OutCmd::Close) => {
                        if let Some(e) = ending {
                            let _ = close_mic(&mut stream, e.1);
                        }
                        break;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
                // La carte son ne donne plus rien : le micro se ferme quand même.
                if ending.is_some_and(|e| e.0.elapsed() > Duration::from_millis(300)) && ending.take().is_some_and(|e| close_mic(&mut stream, e.1).is_err()) {
                    break;
                }
                if last_ping.elapsed() >= Duration::from_secs(1) {
                    last_ping = Instant::now();
                    if write_frame(&mut stream, LIVE_PING, &[&now_ms().to_le_bytes()[..], &latency_ms.load(Ordering::Relaxed).to_le_bytes()].concat()).is_err() {
                        break;
                    }
                }
            }
            done.store(true, Ordering::Relaxed);
            let _ = stream.shutdown(std::net::Shutdown::Both);
            let _ = reader_thread.join();
        });
    }

    /// Sortie locale du retour (N-1), sur la carte choisie. Ouverte une fois la liaison faite, pas à chaque essai.
    fn open_monitor(&mut self) {
        // L'ancienne d'abord : deux cartes liraient le même son, un morceau chacune.
        self._monitor_out = None;
        if self.muted {
            return;
        }
        let made = open_output_stream(&self.out_device).and_then(|((stream, handle), instead)| {
            let sink = Sink::try_new(&handle).map_err(|e| tf!("Sortie audio : {e}"))?;
            Ok((stream, sink, instead))
        });
        match made {
            Ok((stream, sink, instead)) => {
                sink.append(self.monitor_buf.source(self.monitor_muted.clone(), VuFeed::new(&self.vu, 48_000)));
                self._monitor_out = Some((stream, sink));
                (self.monitor_instead, self.monitor_err) = (instead, None);
            }
            Err(e) => {
                if self.monitor_err.as_ref() != Some(&e) {
                    log("ERROR", &format!("Retour casque : {e}"));
                }
                self.monitor_err = Some(e);
            }
        }
        self.monitor_tried = Instant::now();
        self.monitor_heard = (self.monitor_buf.beat(), Instant::now());
    }

    /// Le programme se ferme : attend que RT One ait reçu la fermeture du micro, mais pas longtemps.
    pub fn leave(&mut self) {
        let safe = self.last_cfg.as_ref().is_some_and(|c| c.0.base_url().starts_with("https"));
        let was = self.connected;
        self.disconnect();
        if let Some(over) = self.over.take().filter(|_| was) {
            let _ = over.recv_timeout(Duration::from_millis(1200));
            if safe {
                // Le chiffrement se fait dans un autre fil, juste après.
                std::thread::sleep(Duration::from_millis(150));
            }
        }
    }

    /// De nouveaux réglages, ou un certificat accepté : le prochain essai s'en sert.
    pub fn follow(&mut self, cfg: &ConnCfg) {
        if let Some(l) = &mut self.last_cfg {
            l.0 = cfg.clone();
        }
    }

    pub fn disconnect(&mut self) {
        self.want_connected = false;
        self.last_cfg = None;
        self.last_retry = None;
        self.disconnect_socket();
    }

    fn disconnect_socket(&mut self) {
        self.stop_talk();
        self.stop.store(true, Ordering::Relaxed);
        self.mic.send_to(None);
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(OutCmd::Close);
        }
        self.rx = None;
        self._monitor_out = None;
        let (holes, reserve) = self.monitor_buf.clear();
        if self.connected {
            log("DIRECT", &format!("Retour casque : {holes} coupures, réserve {reserve} ms"));
        }
        self.connected = false;
        self.connecting = false;
        self.talking = false;
    }

    pub fn tick(&mut self) {
        let mut evts: Vec<InEvt> = self.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        // Son fil s'est arrêté sans rien dire : un essai qui ne finirait jamais bloquerait les suivants.
        if evts.is_empty() && self.connecting && self.over.as_ref().is_some_and(|o| o.try_recv() == Err(std::sync::mpsc::TryRecvError::Disconnected)) {
            evts = self.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
            if evts.is_empty() {
                evts.push(InEvt::Error(t!("RT One n'a pas accepté le flux direct (/api/live).").into()));
            }
        }
        for ev in evts {
            match ev {
                InEvt::Connected(old) => {
                    self.open_monitor();
                    self.connected = true;
                    self.old_host = old;
                    self.fresh = true;
                    self.queues.clear();
                    self.wave = (0, vec![]);
                    self.connecting = false;
                    self.pause = RETRY;
                    self.err = None;
                }
                InEvt::Cert(at, print) => {
                    // Réessayer ne servirait à rien : la question se pose d'abord.
                    self.want_connected = false;
                    self.cert = Some((at, print));
                }
                InEvt::Status(s) => {
                    // RT One a fermé le micro (voix perdue trop longtemps) : le bouton ne dit pas le contraire.
                    if s.live_talk || !self.talking || self.old_host {
                        self.talk_off = None;
                    } else if self.talk_off.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(2) {
                        self.lose_mic(t!("RT One a fermé votre micro : cliquez sur PARLER pour reprendre").into());
                    }
                    self.snap = s;
                    self.snap_at = Some(Instant::now());
                }
                InEvt::Queue(q) => self.queues.push(q),
                InEvt::Wave(uid, peaks) => self.wave = (uid, peaks),
                InEvt::Pong { rtt_ms, host_jitter_ms } => {
                    // Moyenne mobile lissée pour éviter que les chronos sautent.
                    self.rtt_ms = if self.rtt_ms <= 0.1 { rtt_ms } else { self.rtt_ms * 0.7 + rtt_ms * 0.3 };
                    self.host_jitter_ms = if self.host_jitter_ms <= 0.1 { host_jitter_ms } else { self.host_jitter_ms * 0.7 + host_jitter_ms * 0.3 };
                }
                InEvt::Error(e) => {
                    // Ne pas boucler sur un refus d'autorisation ou antenne déjà prise.
                    if REFUSED.iter().any(|r| e == tr(r)) || e.contains("droit") || e.contains("déjà prise") || e.contains("refusés") {
                        self.want_connected = false;
                    }
                    self.pause = if e == tr(BUSY) { Duration::from_secs(30) } else { RETRY };
                    self.err = Some(e);
                    self.cut();
                }
                InEvt::Kicked(e) => {
                    self.disconnect();
                    self.snap = LiveSnapshot::default();
                    (self.err, self.kicked) = (Some(e.clone()), Some(e));
                }
                InEvt::Closed => {
                    self.cut();
                    if self.want_connected {
                        self.err = Some(t!("Connexion interrompue — reconnexion automatique...").into());
                    }
                }
            }
        }
        if !self.connected {
            self.latency = Latency::default();
        } else {
            self.latency.add(Instant::now(), [self.rtt_ms, self.host_jitter_ms, self.monitor_ms()]);
        }
        self.latency_ms.store(self.latency.total().round() as u32, Ordering::Relaxed);
        // Quelle que soit la page ouverte : on parle aussi depuis Agenda / News.
        if self.talking {
            self.watch_mic();
        } else if self.mic.is_open() && self.mic_seen.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            self.mic.close();
        }
        self.watch_monitor();
        self.note();
        // Reconnexion automatique tant que le direct est voulu.
        if self.want_connected && !self.connected && !self.connecting && self.last_retry.is_none_or(|t| t.elapsed() >= self.pause) {
            if let Some((cfg, mic)) = self.last_cfg.clone() {
                self.last_retry = Some(Instant::now());
                self.connect_once(&cfg, &mic);
            }
        }
        let raw = self.mic.level();
        self.mic_level_ui = [0, 1].map(|k| raw[k].max(self.mic_level_ui[k] * 0.82));
    }

    fn start_talk(&mut self) -> Result<(), String> {
        if !self.connected {
            return Err(t!("Non connecté au flux direct").into());
        }
        if self.muted {
            return Err(t!("Micro coupé").into());
        }
        self.mic.set_stereo(self.mic_stereo);
        self.mic.need(&self.mic_device)?;
        if let Some(tx) = &self.tx {
            let _ = tx.send(OutCmd::Talk(true));
        }
        self.mic.talk(true);
        (self.talking, self.talk_off) = (true, None);
        Ok(())
    }

    pub fn stop_talk(&mut self) {
        // L'ordre part avant la fin de la voix : c'est elle qui le déclenche en arrivant (`VoiceEnd`).
        if self.talking {
            self.talking = false;
            if let Some(tx) = &self.tx {
                let _ = tx.send(OutCmd::Talk(false));
            }
        }
        if let Some((sent, open)) = self.mic.talk(false) {
            log("DIRECT", &format!("Voix envoyée : {sent:.1} s pour {open:.1} s de micro ouvert"));
        }
    }

    /// Un double-clic ne passe pas deux objets : le second appui est ignoré.
    fn once(&mut self) -> bool {
        let twice = self.next_at.is_some_and(|t| t.elapsed() < Duration::from_millis(500));
        if !twice {
            self.next_at = Some(Instant::now());
        }
        !twice
    }

    pub fn cut_and_next(&mut self) {
        self.stop_talk();
        if !self.once() {
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(OutCmd::StopAndNext);
        }
    }

    pub fn next_only(&mut self) {
        if !self.once() {
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(OutCmd::NextOnly);
        }
    }
}

impl App {
    pub fn live_view(&mut self, ui: &mut Ui) {
        // Le micro et la sortie se choisissent dans Configuration > Cartes son.
        self.live.mic_device = self.cfg.rec.mic.clone();
        self.live.mic_stereo = self.cfg.mic_stereo;
        // Ouvre le micro en local dès l'entrée sur Direct pour animer le vu-mètre en continu.
        self.live.mic_seen = Some(Instant::now());
        self.live.watch_mic();
        // Vingt-cinq images par seconde quand quelque chose bouge ; hors liaison et sans un bruit, dix suffisent.
        let busy = self.live.wanted() || self.live.mic_level_ui.iter().any(|l| *l > 0.003);
        ui.ctx().request_repaint_after(Duration::from_millis(if busy { 40 } else { 100 }));

        let main = ui.available_rect_before_wrap();
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("live_main").max_rect(main), |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            self.live_header(ui);
            self.live_now(ui);
            self.live_buttons(ui);
            let body = ui.available_rect_before_wrap();
            let shut = self.cfg.side_closed;
            let side = if shut { 34.0 } else if body.width() > 1150.0 { 290.0 } else { 236.0 };
            let list = body.with_max_x(body.right() - side - 12.0);
            ui.allocate_new_ui(egui::UiBuilder::new().id_salt("live_list").max_rect(list), |ui| {
                if self.air.ready {
                    self.air_list(ui);
                } else if self.live.is_connected() && self.live.old_host {
                    empty(ui, Icon::EditList, t!("Mettez RT One à jour pour voir et modifier ici sa playlist. Le micro et « Suivant » fonctionnent déjà."));
                } else if self.live.is_connected() || self.live.connecting {
                    empty(ui, Icon::EditList, t!("Lecture de la playlist à l'antenne..."));
                } else {
                    empty(ui, Icon::Antenna, if self.connected { t!("« Connecter le direct » pour prendre la main sur l'antenne de RT One.") } else { t!("Connectez-vous d'abord à RT One (Configuration).") });
                }
            });
            let panel = body.with_min_x(body.right() - side);
            ui.painter().rect_filled(panel, 10.0, PANEL());
            if !shut {
                ui.allocate_new_ui(egui::UiBuilder::new().id_salt("live_side").max_rect(panel.shrink(12.0).with_max_y(panel.bottom() - 42.0)), |ui| self.live_side(ui));
            }
            let tip = if shut { t!("Afficher la colonne de droite") } else { t!("Réduire cette colonne pour agrandir la playlist") };
            // Tout en bas, comme dans RT One.
            let at = Rect::from_min_max(pos2(panel.left() + 4.0, panel.bottom() - 36.0), pos2(panel.right() - 4.0, panel.bottom() - 6.0));
            let resp = ui.interact(at, ui.id().with("live_side_fold"), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
            if resp.hovered() {
                ui.painter().rect_filled(at, 6.0, CARD());
            }
            let fg = if resp.hovered() { TEXT() } else { MUTED() };
            if shut {
                ui.painter().text(at.center(), Align2::CENTER_CENTER, G_LEFT, icons(16.0), fg);
            } else {
                ui.painter().text(pos2(at.right() - 16.0, at.center().y), Align2::CENTER_CENTER, G_RIGHT, icons(16.0), fg);
                ui.painter().text(pos2(at.right() - 32.0, at.center().y), Align2::RIGHT_CENTER, t!("Réduire"), reg(12.0), fg);
            }
            if resp.clicked() {
                self.cfg.side_closed = !shut;
                let _ = self.cfg.save();
            }
            resp.on_hover_text(tip);
        });
    }

    fn live_header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            title(ui, t!("Direct"));
            if self.live.is_connected() {
                let lat = self.live.total_latency_secs() * 1000.0;
                let col = if lat < 180.0 { OK() } else if lat < 500.0 { CAUTION() } else { BAD() };
                ui.label(RichText::new(tf!("●  En ligne  ·  {lat:.0} ms")).font(bold(12.0)).color(col)).on_hover_text(tf!(
                    "Les compteurs sont avancés de {lat:.0} ms pour que la voix tombe juste\nRéseau {:.0} ms · RT One {:.0} ms · retour casque {:.0} ms",
                    self.live.latency.shown[0],
                    self.live.latency.shown[1],
                    self.live.latency.shown[2]
                ));
            } else if self.live.connecting {
                ui.spinner();
                small_label(ui, t!("Connexion au direct..."));
            } else {
                ui.label(RichText::new(t!("●  Hors ligne")).font(bold(12.0)).color(FAINT()));
            }
            right(ui, |ui| {
                if self.live.wanted() {
                    if btn(ui, Look::Neutral, t!("Déconnecter le direct"), vec2(0.0, 32.0), true).clicked() {
                        self.live.disconnect();
                    }
                } else if btn(ui, Look::Primary, t!("Connecter le direct"), vec2(0.0, 32.0), self.connected).clicked() {
                    self.connect_live();
                }
                let heard = self.live.monitor_on;
                if tile(ui, vec2(172.0, 32.0), Icon::Headphones, t!("Retour casque"), if heard { Tile::On } else { Tile::Idle }, if heard { t!("Couper le son de l'antenne dans le casque") } else { t!("Écouter l'antenne au casque, sans votre propre voix") }) {
                    self.live.monitor_on = !heard;
                    self.live.monitor_muted.store(heard, Ordering::Relaxed);
                }
                if let Some(err) = self.live.err.as_ref().or(self.live.mic.err.as_ref()).or(self.live.monitor_err.as_ref().filter(|_| self.live.connected)) {
                    ui.add(egui::Label::new(RichText::new(format!("{G_WARNING}  {err}")).font(bold(12.0)).color(BAD())).truncate());
                }
            });
        });
    }

    pub fn connect_live(&mut self) {
        let mic = self.cfg.rec.mic.clone();
        self.live.out_device = self.cfg.live_out.clone();
        self.live.connect(&self.cfg, &mic);
    }

    /// Objet à l'antenne et compteurs. Ils anticipent le retard de la liaison, pour que la voix tombe juste.
    fn live_now(&mut self, ui: &mut Ui) {
        let (full, _) = ui.allocate_exact_size(vec2(ui.available_width(), 124.0), Sense::hover());
        let p = ui.painter().clone();
        let on = self.live.is_connected();
        let s = &self.live.snap;
        let cur = s.current.as_ref().filter(|_| on);
        let late = self.live.total_latency_secs();
        let since = self.live.since().filter(|_| !s.paused).map_or(0.0, |t| t.elapsed().as_secs_f64());
        let len = s.current_len.max(0.0);
        let pos = (s.current_pos + since + late).max(0.0);
        let left_of = |v: f64| Some((v - since - late).max(0.0)).filter(|t| cur.is_some() && *t > 0.05);
        let rest = Some((len - pos).max(0.0)).filter(|_| cur.is_some() && len > 0.0);

        let mut x = full.right();
        let mut counter = |w: f32, label: &str, v: Option<f64>, size: f32, fg: egui::Color32, bg: egui::Color32| {
            let r = Rect::from_min_max(pos2(x - w, full.top()), pos2(x, full.bottom()));
            x -= w + 8.0;
            p.rect_filled(r, 10.0, bg);
            center(&p, r.with_max_y(r.top() + 40.0), label, reg(11.0), MUTED());
            p.text(pos2(r.center().x, r.top() + 72.0), Align2::CENTER_CENTER, v.map_or("-:--".into(), hms), mono(size), if v.is_some() { fg } else { FAINT() });
        };
        let (intro, outro) = (left_of(s.current_intro_left), left_of(s.current_outro_left));
        let ending = rest.is_some_and(|t| t < 10.0);
        counter(158.0, t!("Temps restant"), rest, 30.0, if ending { INTRO().1 } else { ACCENT_TEXT() }, if ending { INTRO().0 } else { PANEL() });
        counter(112.0, t!("Outro"), outro, 22.0, OUTRO().1, PANEL());
        counter(112.0, t!("Intro"), intro, 22.0, INTRO().1, if intro.is_some() { INTRO().0 } else { PANEL() });

        let r = full.with_max_x(x);
        p.rect_filled(r, 10.0, PANEL());
        let line = |a: f32, b: f32| Rect::from_x_y_ranges((r.left() + 6.0)..=(r.right() - 8.0), (r.top() + a)..=(r.top() + b));
        let (state, c) = match cur {
            _ if self.live.is_talking() => (t!("MICRO OUVERT"), REC_HOVER()),
            Some(_) if s.paused => (t!("En pause"), CAUTION()),
            Some(_) => (t!("À l'antenne"), OK()),
            None => (t!("À l'arrêt"), MUTED()),
        };
        let mode = if s.mode.is_empty() || !on { String::new() } else { tf!("   ·   Mode {}", s.mode) };
        left(&p, line(8.0, 26.0), &format!("{G_BROADCAST}  {state}{mode}"), bold(11.5), c);
        let Some(cur) = cur else {
            return left(&p, line(30.0, 60.0), if !on { t!("Direct non connecté") } else if s.automatic { t!("Aucun objet en lecture") } else { t!("AUTOMATIQUE pour démarrer") }, bold(17.0), FAINT());
        };
        let head = if cur.artist.is_empty() { cur.title.clone() } else { format!("{} - {}", cur.artist, cur.title).to_uppercase() };
        left(&p, line(28.0, 58.0), &head, bold(19.0), TEXT());
        let shown = pos.min(if len > 0.0 { len } else { f64::MAX });
        cell(&p, line(8.0, 26.0), &if len > 0.0 { format!("{} / {}", hms(shown), hms(len)) } else { hms(shown) }, mono(11.5), SOFT(), Align2::RIGHT_CENTER);
        let bar = Rect::from_x_y_ranges((r.left() + 14.0)..=(r.right() - 14.0), (r.top() + 62.0)..=(r.bottom() - 10.0));
        p.rect_filled(bar, 4.0, FIELD());
        let wave_peaks = (self.live.wave.0 == cur.uid && !self.live.wave.1.is_empty()).then_some(self.live.wave.1.as_slice());
        let start = s.current_start;
        let end = if len > 0.0 { start + len } else { start };
        let abs_pos = start + pos;
        let wave_dur = wave_peaks.map_or(0.0, |pk| pk.len() as f64 / rt_bricks::audio::PEAKS_PER_SEC);
        // Durée complète du fichier : le spectre n'est plus coupé au point Next ni au Début.
        let total = wave_dur.max(end).max(start);
        if total > 0.0 {
            // Récupère les 6 repères complets et les fondus depuis l'élément courant (sinon repli sur le snapshot).
            let cur_json = self.air.current.as_ref().filter(|c| c.get("uid").and_then(|v| v.as_u64()) == Some(cur.uid));
            let m_val = cur_json.and_then(|c| c.get("marks"));
            let m_f = |k: &str, fb: f64| m_val.and_then(|m| m.get(k)).and_then(|v| v.as_f64()).unwrap_or(fb);
            let m_start = m_f("start", start);
            let m_intro = m_f("intro", if cur.intro > 0.05 { start + cur.intro } else { 0.0 });
            let m_rin = m_f("refrain_in", 0.0);
            let m_rout = m_f("refrain_out", 0.0);
            let m_outro = m_f("outro", if cur.outro > 0.05 && len > cur.outro { end - cur.outro } else { 0.0 });
            // 0 : pas de point Next, l'objet va jusqu'au bout.
            let m_end = Some(m_f("end", end)).filter(|e| *e > 0.0).unwrap_or(end);
            let m_fade_in = m_f("fade_in", 0.0);
            let m_fade_out = cur_json.and_then(|c| c.get("fade_out")).and_then(|v| v.as_f64()).unwrap_or(0.0);
            let total = total.max(m_end).max(m_start).max(1.0);
            let at = |t: f64| bar.left() + (t / total).clamp(0.0, 1.0) as f32 * bar.width();
            if m_intro > m_start {
                p.rect_filled(Rect::from_x_y_ranges(at(m_start)..=at(m_intro), bar.y_range()), 4.0, INTRO().0);
            }
            if m_outro > 0.0 && m_end > m_outro {
                p.rect_filled(Rect::from_x_y_ranges(at(m_outro)..=at(m_end), bar.y_range()), 4.0, OUTRO().0);
            }
            let done = if self.live.is_talking() { REC_HOVER() } else { ACCENT_TEXT() };
            if let Some(peaks) = wave_peaks {
                waveform(&p, bar.with_max_y(bar.bottom() - 5.0).shrink2(vec2(0.0, 2.0)), peaks, 0.0, total, abs_pos, done, FAINT());
            }
            // Léger voile hors de la zone lue [Début .. Next] pour la distinguer du reste du fichier.
            let out_dim = egui::Color32::from_rgba_unmultiplied(0, 0, 0, 75);
            if m_start > 0.0 {
                p.rect_filled(Rect::from_x_y_ranges(bar.left()..=at(m_start), bar.y_range()), 0.0, out_dim);
            }
            if m_end > 0.0 && m_end < total {
                p.rect_filled(Rect::from_x_y_ranges(at(m_end)..=bar.right(), bar.y_range()), 0.0, out_dim);
            }
            let wp = p.with_clip_rect(bar.intersect(p.clip_rect()));
            let mut placed: Vec<Rect> = Vec::new();
            // Rampes Fade In (depuis Début) et Fade Out (ancrée sur Next), mêmes couleurs que RT One.
            let col_fade = FADE();
            let fade_fill = FADE().gamma_multiply(0.18);
            let rise = m_fade_in.min((m_end - m_start).max(0.0).min(15.0));
            let (rx0, rx1) = (at(m_start), at(m_start + rise));
            if rise > 0.05 && rx1 > rx0 + 1.0 {
                let pts = vec![pos2(rx0, bar.top()), pos2(rx1, bar.top()), pos2(rx0, bar.bottom())];
                wp.add(egui::Shape::convex_polygon(pts, fade_fill, egui::Stroke::NONE));
                wp.line_segment([pos2(rx0, bar.bottom() - 2.0), pos2(rx1, bar.top() + 2.0)], egui::Stroke::new(2.0_f32, col_fade));
                wp.line_segment([pos2(rx1, bar.top()), pos2(rx1, bar.bottom())], egui::Stroke::new(1.5_f32, col_fade));
                let galley = wp.layout_no_wrap(tf!("Fade in {rise:.1}s"), bold(9.0), INK());
                let size = galley.size() + vec2(6.0, 2.0);
                let lx = (rx1 - size.x).max(rx0 + 2.0).min(bar.right() - size.x).max(bar.left());
                let lr = Rect::from_min_size(pos2(lx, bar.bottom() - size.y - 7.0), size);
                wp.rect_filled(lr, 2.0, col_fade);
                wp.galley(lr.min + vec2(3.0, 1.0), galley, INK());
                placed.push(lr);
            }
            let fade_len = m_fade_out.min((total - m_end).max(0.0));
            let (fx0, fx1) = (at(m_end), at(m_end + fade_len));
            if fade_len > 0.05 && fx1 > fx0 + 1.0 {
                let pts = vec![pos2(fx0, bar.top()), pos2(fx1, bar.top()), pos2(fx1, bar.bottom())];
                wp.add(egui::Shape::convex_polygon(pts, fade_fill, egui::Stroke::NONE));
                wp.line_segment([pos2(fx0, bar.top() + 2.0), pos2(fx1, bar.bottom() - 2.0)], egui::Stroke::new(2.0_f32, col_fade));
                wp.line_segment([pos2(fx1, bar.top()), pos2(fx1, bar.bottom())], egui::Stroke::new(1.5_f32, col_fade));
                let galley = wp.layout_no_wrap(tf!("Fade out {fade_len:.1}s"), bold(9.0), INK());
                let size = galley.size() + vec2(6.0, 2.0);
                let lx = (fx1 - size.x).max(fx0 + 2.0).min(bar.right() - size.x).max(bar.left());
                let lr = Rect::from_min_size(pos2(lx, bar.bottom() - size.y - 7.0), size);
                wp.rect_filled(lr, 2.0, col_fade);
                wp.galley(lr.min + vec2(3.0, 1.0), galley, INK());
                placed.push(lr);
            }
            // Repères verticaux (mêmes couleurs et noms que RT One et l'éditeur de propriétés).
            let mark_colors = [K_RANDOM(), REC_HOVER(), K_JINGLE(), K_JINGLE(), OK(), K_SONG()];
            let mark_names = [t!("Début"), t!("Intro"), t!("Début refrain"), t!("Fin refrain"), t!("Outro"), t!("Next")];
            let marks = [m_start, m_intro, m_rin, m_rout, m_outro, m_end];
            for (i, v) in marks.into_iter().enumerate() {
                if v <= 0.0 && i != 0 {
                    continue;
                }
                let x = at(v);
                wp.line_segment([pos2(x, bar.top()), pos2(x, bar.bottom())], egui::Stroke::new(1.5_f32, mark_colors[i]));
                let galley = wp.layout_no_wrap(mark_names[i].to_string(), bold(9.0), INK());
                let size = galley.size() + vec2(6.0, 2.0);
                let lx = (if x + size.x + 1.0 > bar.right() { x - size.x - 1.0 } else { x + 1.0 }).clamp(bar.left(), (bar.right() - size.x).max(bar.left()));
                // Alterne haut/bas (Début et Outro en haut, Intro et Next en bas) pour éviter que deux étiquettes proches se chevauchent.
                let pref_bot = matches!(i, 1 | 3 | 5);
                let ys = if pref_bot { [bar.bottom() - size.y - 7.0, bar.top() + 2.0] } else { [bar.top() + 2.0, bar.bottom() - size.y - 7.0] };
                let ly = ys.into_iter().find(|&y| {
                    let cand = Rect::from_min_size(pos2(lx, y), size);
                    placed.iter().all(|r| !r.intersects(cand))
                });
                if let Some(y) = ly {
                    let lr = Rect::from_min_size(pos2(lx, y), size);
                    wp.rect_filled(lr, 2.0, mark_colors[i]);
                    wp.galley(lr.min + vec2(3.0, 1.0), galley, INK());
                    placed.push(lr);
                }
            }
            p.rect_filled(Rect::from_x_y_ranges(at(m_start)..=at(abs_pos).max(at(m_start)), (bar.bottom() - 4.0)..=bar.bottom()), 2.0, done);
            p.line_segment([pos2(at(abs_pos), bar.top()), pos2(at(abs_pos), bar.bottom())], egui::Stroke::new(2.0_f32, TEXT()));
        }
    }

    fn live_buttons(&mut self, ui: &mut Ui) {
        let on = self.live.is_connected();
        let full = on && !self.live.old_host;
        let s = self.live.snap.clone();
        let look = |usable: bool, pressed: bool| if !usable { Tile::Disabled } else if pressed { Tile::On } else { Tile::Idle };
        let w = ui.available_width();
        let meters = (w * 0.3).clamp(270.0, 420.0);
        let one = ((w - meters - 6.0 * 8.0) / 7.0).floor();
        ui.horizontal(|ui| {
            let size = vec2(one, 60.0);
            let talking = self.live.is_talking();
            if tile(ui, size, Icon::Mic, if talking { t!("MICRO OUVERT") } else { t!("PARLER") }, if talking { Tile::Live } else { look(on, false) }, if talking { t!("Couper le micro") } else { t!("Parler en direct à l'antenne") }) {
                if talking {
                    self.live.stop_talk();
                } else if let Err(e) = self.live.start_talk() {
                    self.fail(e);
                }
            }
            if tile(ui, vec2(one * 2.0, 60.0), Icon::Next, t!("STOP PARLER + SUIVANT"), look(on, false), t!("Coupe le micro et lance aussitôt l'objet suivant")) {
                self.live.cut_and_next();
            }
            if tile(ui, size, Icon::Automatic, t!("AUTOMATIQUE"), look(full, s.automatic), t!("Active le mode AUTOMATIQUE, ou repasse en manuel : le titre en cours va alors au bout, sans suite")) {
                self.air_button("auto", !s.automatic);
            }
            if tile(ui, size, Icon::Pause, t!("PAUSE"), look(full, s.paused), t!("Suspendre ou reprendre")) {
                self.air_button("pause", !s.paused);
            }
            // Entre PAUSE et SUIVANT, un clic à côté couperait l'antenne : il en faut deux.
            let sure = full && self.live.stop_asked.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
            if tile(ui, size, Icon::Stop, if sure { t!("ARRÊTER ?") } else { t!("STOP") }, if sure { Tile::Live } else { look(full, false) }, t!("Arrête la diffusion et passe en manuel. Cliquez deux fois.")) {
                self.live.stop_asked = (!sure).then(Instant::now);
                if sure {
                    self.air_button("stop", true);
                }
            }
            if tile(ui, size, Icon::Next, t!("SUIVANT"), look(on, false), t!("Lancer l'objet suivant, sans toucher au micro")) {
                self.live.next_only();
            }
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
            ui.painter().rect_filled(r, 10.0, PANEL());
            let half = (r.width() - 32.0) / 2.0;
            for (k, name, v) in [(0.0, t!("Micro"), self.live.mic_level_ui), (1.0, t!("Sortie antenne"), [if on { s.level } else { 0.0 }; 2])] {
                let m = Rect::from_min_size(r.min + vec2(10.0 + k * (half + 12.0), 1.0), vec2(half, 58.0));
                meter(ui.painter(), m, name, v.map(db_pos), [0.0, 0.0]);
            }
        });
        ui.horizontal(|ui| {
            let size = vec2(((w - 5.0 * 8.0) / 6.0).floor(), 32.0);
            for (ic, label, what, is, tip) in [
                (Icon::SkipIntro, t!("Passer l'Intro"), "skip_intro", s.skip_intro, t!("Démarre les chansons après leur intro")),
                (Icon::LoopIntro, t!("Boucle Intro"), "loop_intro", s.loop_intro, t!("Répète l'intro tant que c'est enclenché")),
                (Icon::IgnoreMix, t!("Ignorer mix fin"), "ignore_mix_end", s.ignore_mix_end, t!("Ignorer le point de mix de fin")),
                (Icon::Refrain, t!("Refrain"), "refrain", s.refrain, t!("Ne reproduit que le refrain")),
                (Icon::Lock, t!("Bloc"), "block", s.block, t!("Verrouille la playlist contre les modifications")),
                (Icon::Repeat, t!("Répétition"), "repeat", s.repeat, t!("Répète l'objet en cours")),
            ] {
                if tile(ui, size, ic, label, look(full, is), tip) {
                    self.air_button(what, !is);
                }
            }
        });
    }

    /// Ce qui arrive, et ce qui est passé.
    fn live_side(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 3.0;
        let s = &self.live.snap;
        for (ic, label, v) in [
            (Icon::EditList, t!("Playlist actuelle"), &s.current_playlist),
            (Icon::LoadList, t!("Prochaine playlist"), &s.next_playlist),
            (Icon::Spot, t!("Prochaine publicité"), &s.next_ad),
            (Icon::Event, t!("Prochain événement"), &s.next_event),
        ]
        .into_iter()
        {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            let v = if v.trim().is_empty() || !self.live.is_connected() { "—" } else { v.as_str() };
            let (g, c) = tinted(ic);
            ui.painter().text(pos2(r.left() + 9.0, r.center().y), Align2::CENTER_CENTER, g, icons(16.0), c);
            let t = r.with_min_x(r.left() + 18.0);
            left(ui.painter(), t.with_max_y(r.center().y), label, reg(10.5), MUTED());
            left(ui.painter(), t.with_min_y(r.center().y - 1.0), v, bold(12.0), TEXT());
            resp.on_hover_text(v);
        }
        ui.add_space(6.0);
        let past = if self.air.ready { self.air.history.clone() } else { self.live.snap.history.clone() };
        ui.horizontal(|ui| {
            heading(ui, t!("Historique"));
            small_label(ui, &tf!("{} derniers", past.len()));
        });
        let can = self.air.ple.can_edit();
        let mut again: Option<(u64, bool)> = None;
        egui::ScrollArea::vertical().id_salt("live_h_scroll").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if past.is_empty() {
                note(ui, t!("Aucun titre récent."));
            }
            for it in &past {
                let label = if it.artist.is_empty() { it.title.clone() } else { format!("{} - {}", it.artist.to_uppercase(), it.title) };
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, 5.0, CARD());
                }
                left(ui.painter(), r.with_max_x(r.left() + 66.0), &it.time_label, mono(11.0), MUTED());
                left(ui.painter(), r.with_min_x(r.left() + 60.0), &label, reg(11.5), SOFT());
                let song = it.song_id.filter(|id| self.cat.songs.iter().any(|s| s.id == *id));
                resp.context_menu(|ui| {
                    compact_menu(ui, 210.0);
                    let Some(id) = song else {
                        return note(ui, t!("Cet objet n'est pas dans les chansons de RT One."));
                    };
                    for (label, end) in [(t!("Repasser juste après"), false), (t!("Repasser à la fin"), true)] {
                        if menu_row(ui, tinted(Icon::Insert), label, can) {
                            again = Some((id, end));
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    for (ic, label, play) in [(Icon::Headphones, t!("Pré-écoute"), true), (Icon::Props, t!("Propriétés"), false)] {
                        if menu_row(ui, tinted(ic), label, self.connected) {
                            self.open_sheet(false, id, play);
                            ui.close_menu();
                        }
                    }
                    if menu_row(ui, (G_AI, ACCENT_TEXT()), t!("Recherche IA"), self.ai_ready()) {
                        self.ask_ai(Wish::Song { id: Some(id), title: label.clone() });
                        ui.close_menu();
                    }
                });
                resp.on_hover_text_at_pointer(tf!("{label}\nClic droit : repasser ou écouter"));
            }
        });
        if let Some((id, end)) = again {
            let new: Vec<_> = self.cat.songs.iter().filter(|s| s.id == id).map(crate::item::song).collect();
            self.send_air(new, end, (!end).then_some((0, false)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latence_affichee_une_fois_par_seconde() {
        let (t0, mut l) = (Instant::now(), Latency::default());
        // Vingt-cinq images par seconde, avec un retour casque qui saute de 40 à 80 ms.
        let mut seen = vec![];
        for i in 0..100u64 {
            l.add(t0 + Duration::from_millis(i * 40), [20.0, 10.0, if i % 2 == 0 { 40.0 } else { 80.0 }]);
            if seen.last() != Some(&l.total()) {
                seen.push(l.total());
            }
        }
        assert!(seen.len() <= 4, "{seen:?}");
        assert!(seen[1..].iter().all(|v| (v - 90.0).abs() < 2.0), "{seen:?}");
    }

    /// Réseau bloqué : la vieille voix est jetée, les ordres restent, dans leur ordre.
    #[test]
    fn la_vieille_voix_ne_retient_pas_les_ordres() {
        let mut q: VecDeque<OutCmd> = (0..200u8).map(|n| OutCmd::Mic(LIVE_MIC_AUDIO, vec![n])).collect();
        q.insert(100, OutCmd::NextOnly);
        q.push_back(OutCmd::Talk(false));
        drop_old_voice(&mut q);
        assert_eq!(q.len(), VOICE_WAITING + 2);
        assert!(matches!(q[0], OutCmd::NextOnly) && matches!(&q[1], OutCmd::Mic(_, b) if b[0] == 170) && matches!(q.back(), Some(OutCmd::Talk(false))));
    }

    /// RT One a coupé le micro : RT Link le ferme aussi et le dit.
    #[test]
    fn micro_ferme_par_rt_one() {
        let (tx, rx) = channel();
        let mut l = Live { muted: true, connected: true, talking: true, rx: Some(rx), ..Default::default() };
        let say = |l: &mut Live, on| {
            tx.send(InEvt::Status(LiveSnapshot { live_talk: on, ..Default::default() })).unwrap();
            l.tick();
        };
        say(&mut l, true);
        say(&mut l, false);
        assert!(l.talking, "pas sur un seul état");
        l.talk_off = Instant::now().checked_sub(Duration::from_secs(3));
        say(&mut l, false);
        assert!(!l.talking && l.lost_mic.is_some());
    }

    /// Liaison perdue en parlant : le micro se ferme et c'est dit, quelle que soit la page.
    #[test]
    fn liaison_coupee_en_parlant() {
        for ev in [InEvt::Closed, InEvt::Error("x".into())] {
            let (tx, rx) = channel();
            let mut l = Live { muted: true, connected: true, talking: true, rx: Some(rx), ..Default::default() };
            tx.send(ev).unwrap();
            l.tick();
            assert!(!l.talking && l.lost_mic.is_some());
        }
    }

    #[test]
    fn adresses_du_direct() {
        for (url, want) in [
            ("http://192.168.1.10:9420", (false, "192.168.1.10:9420", "")),
            ("https://maradio.be", (true, "maradio.be:443", "")),
            ("https://maradio.be:9420/", (true, "maradio.be:9420", "")),
            ("http://maradio.be/rtone/", (false, "maradio.be:80", "/rtone")),
            ("http://[fe80::1]:9420", (false, "[fe80::1]:9420", "")),
            ("https://[fe80::1]", (true, "[fe80::1]:443", "")),
        ] {
            let (safe, addr, dir) = parts(url);
            assert_eq!((safe, addr.as_str(), dir.as_str()), want);
        }
    }

    /// « Stop et suivant » : l'ordre part derrière la fin de la voix. Reprendre aussitôt garde le micro ouvert.
    #[test]
    fn la_fin_de_la_voix_part_avant_le_suivant() {
        let host = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = host.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut c, _) = host.accept().unwrap();
            c.write_all(b"HTTP/1.1 101 Switching Protocols\r\nX-RT-Live: 2\r\n\r\n").unwrap();
            c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut asked = vec![];
            while !asked.ends_with(b"\r\n\r\n") {
                let mut b = [0u8];
                c.read_exact(&mut b).unwrap();
                asked.push(b[0]);
            }
            let mut got = vec![];
            while let Ok((k, p)) = read_frame(&mut c) {
                if k != LIVE_PING {
                    got.push((k, p.first().copied().unwrap_or(9)));
                }
            }
            got
        });
        let mut l = Live { muted: true, ..Default::default() };
        l.connect(&ConnCfg { host: "127.0.0.1".into(), port, ..Default::default() }, "");
        while !l.is_connected() {
            l.tick();
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(200));
        let tx = l.tx.clone().unwrap();
        let voice = |n| tx.send(OutCmd::Mic(LIVE_MIC_AUDIO, vec![n])).unwrap();
        l.talking = true;
        l.cut_and_next();
        voice(1);
        voice(2);
        tx.send(OutCmd::VoiceEnd).unwrap();
        // Repris avant la fin : pas de fermeture.
        l.talking = true;
        l.stop_talk();
        tx.send(OutCmd::Talk(true)).unwrap();
        voice(3);
        // Carte muette : la fermeture part quand même.
        l.talking = true;
        l.stop_talk();
        std::thread::sleep(Duration::from_millis(600));
        voice(4);
        // Quitter en parlant ferme le micro d'abord.
        l.talking = true;
        l.disconnect();
        let (m, t) = (LIVE_MIC_AUDIO, LIVE_TALK_STATE);
        assert_eq!(server.join().unwrap(), [(m, 1), (m, 2), (t, 0), (LIVE_CMD_NEXT, 9), (t, 1), (m, 3), (t, 0), (m, 4), (t, 0)]);
    }

    #[test]
    fn acces_retire_pendant_le_direct() {
        let host = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = host.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut c, _) = host.accept().unwrap();
            c.write_all(b"HTTP/1.1 101 Switching Protocols\r\nX-RT-Live: 2\r\n\r\n").unwrap();
            std::thread::sleep(Duration::from_millis(200));
            write_frame(&mut c, LIVE_KICKED, "Votre droit vient d'être retiré.".as_bytes()).unwrap();
            // Pas de nouvel essai : l'accès a été retiré exprès.
            host.set_nonblocking(true).unwrap();
            std::thread::sleep(Duration::from_millis(3000));
            host.accept().is_err()
        });
        let mut l = Live { muted: true, ..Default::default() };
        l.connect(&ConnCfg { host: "127.0.0.1".into(), port, ..Default::default() }, "");
        let (t, mut was_on) = (Instant::now(), false);
        while t.elapsed() < Duration::from_millis(3000) {
            l.tick();
            if l.is_connected() {
                (was_on, l.talking) = (true, true);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(was_on && !l.is_connected() && !l.wanted() && !l.is_talking() && !l.connecting);
        assert_eq!(l.kicked.as_deref(), Some("Votre droit vient d'être retiré."));
        assert_eq!(l.err, l.kicked);
        assert!(server.join().unwrap());
    }
}
