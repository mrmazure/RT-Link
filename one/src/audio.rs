//! Sortie audio (rodio), enregistreur (micro -> WAV) et analyse des formes d'onde.
//! Copie de RT One ; ici, tous les sons s'ouvrent par `remote.rs`, au fil de leur réception.

use crate::guard::Whole;
use crate::streaming::Codec;
use rodio::cpal;
use rodio::cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rodio::dynamic_mixer::{mixer, DynamicMixer, DynamicMixerController};
use rodio::{OutputStream, Sink, Source};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Verrou, même si une autre tâche s'est arrêtée brutalement en le tenant.
fn whole<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Audio {
    _stream: Option<OutputStream>,
    /// Sortie interne : son fil s'arrête avec elle.
    _idle: Option<Idle>,
    /// Mélange de tout ce que joue cette sortie.
    mix: Option<Arc<DynamicMixerController<f32>>>,
    tap: TapOut,
    /// Ce que cette sortie joue en ce moment.
    pub vu: Vu,
    /// Fréquence du mélange.
    pub rate: u32,
    /// Change à chaque ouverture d'une carte.
    pub id: u64,
    pub error: Option<String>,
}

struct Idle(Arc<AtomicBool>);

impl Drop for Idle {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

type TapFn = Box<dyn FnMut(Vec<i16>) + Send>;
type TapOut = Arc<Mutex<Option<TapFn>>>;

/// Niveau gauche et droit d'une sortie, lu par les vumètres.
#[derive(Clone, Default)]
pub struct Vu(Arc<[AtomicU32; 2]>);

impl Vu {
    pub fn get(&self) -> [f32; 2] {
        [0, 1].map(|c| f32::from_bits(self.0[c].load(Ordering::Relaxed)))
    }
}

/// Côté carte son : suit les crêtes, qui redescendent en douceur. Revient à zéro quand la sortie se ferme.
pub struct VuFeed {
    vu: Vu,
    peak: [f32; 2],
    fall: f32,
    n: u32,
}

impl VuFeed {
    pub fn new(vu: &Vu, rate: u32) -> Self {
        VuFeed { vu: vu.clone(), peak: [0.0; 2], fall: (-1.0 / (0.15 * rate.max(1) as f32)).exp(), n: 0 }
    }
    /// Une trame, telle qu'elle part à la carte.
    pub fn push(&mut self, lr: [f32; 2]) {
        for c in 0..2 {
            self.peak[c] = lr[c].abs().max(self.peak[c] * self.fall);
        }
        self.n += 1;
        if self.n >= 256 {
            self.n = 0;
            for c in 0..2 {
                self.vu.0[c].store(self.peak[c].min(1.0).to_bits(), Ordering::Relaxed);
            }
        }
    }
}

impl Drop for VuFeed {
    fn drop(&mut self) {
        self.vu.0.iter().for_each(|l| l.store(0, Ordering::Relaxed));
    }
}

/// Mélange envoyé à la carte son, copié au passage pour le bus webcast.
struct Tap {
    mix: DynamicMixer<f32>,
    feed: VuFeed,
    /// Échantillon gauche, en attendant le droit.
    left: Option<f32>,
    buf: Vec<i16>,
    out: TapOut,
}

impl Iterator for Tap {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        // Jamais terminé : sans rien à jouer, du silence.
        let s = self.mix.next().unwrap_or(0.0);
        match self.left.take() {
            Some(l) => self.feed.push([l, s]),
            None => self.left = Some(s),
        }
        self.buf.push((s.clamp(-1.0, 1.0) * 32767.0) as i16);
        if self.buf.len() >= 960 {
            let v = std::mem::replace(&mut self.buf, Vec::with_capacity(960));
            if let Some(f) = self.out.whole().as_mut() {
                f(v);
            }
        }
        Some(s)
    }
}

impl Source for Tap {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        2
    }
    fn sample_rate(&self) -> u32 {
        self.mix.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

impl Audio {
    fn closed(error: Option<String>) -> Self {
        Audio { _idle: None, _stream: None, mix: None, tap: TapOut::default(), vu: Vu::default(), rate: 0, id: 0, error }
    }

    /// Copie de tout ce que joue cette sortie, en stéréo à `rate`.
    pub fn set_tap(&self, f: Option<TapFn>) {
        *self.tap.whole() = f;
    }

    fn sink(&self) -> Option<Sink> {
        let (sink, queue) = Sink::new_idle();
        self.mix.as_ref()?.add(queue);
        Some(sink)
    }

    /// Sortie interne silencieuse : aucun périphérique matériel ouvert, mais le mix et le tap
    /// continuent de tourner en temps réel pour alimenter le bus webcast (encodeurs, pige, etc.).
    fn internal_silent(rate: u32) -> Self {
        let (mix, output) = mixer(2, rate);
        let tap = TapOut::default();
        let vu = Vu::default();
        let mut source = Tap { feed: VuFeed::new(&vu, rate), left: None, mix: output, buf: vec![], out: tap.clone() };
        let alive = Arc::new(AtomicBool::new(true));
        let alive_flag = alive.clone();
        std::thread::spawn(move || {
            let chunk_frames = (rate as usize) / 50; // 20 ms
            let chunk_samples = chunk_frames * 2;
            let chunk_dur = std::time::Duration::from_millis(20);
            let mut next_tick = std::time::Instant::now() + chunk_dur;
            while alive_flag.load(Ordering::Relaxed) {
                for _ in 0..chunk_samples {
                    if source.next().is_none() {
                        break;
                    }
                }
                let now = std::time::Instant::now();
                if next_tick > now {
                    std::thread::sleep(next_tick - now);
                } else {
                    next_tick = now;
                }
                next_tick += chunk_dur;
            }
        });
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Audio { _idle: Some(Idle(alive)), _stream: None, mix: Some(mix), tap, vu, rate, id: NEXT.fetch_add(1, Ordering::Relaxed), error: None }
    }

    pub fn new(muted: bool, device: &str) -> Self {
        if muted {
            return Audio::closed(None);
        }
        if device == INTERNAL_OUT || device == NONE_DEVICE {
            crate::logger::log("INFO", "Sortie audio interne (sans carte son)");
            return Audio::internal_silent(48_000);
        }
        let host = cpal::default_host();
        let mut chosen = None;
        if device != "Sortie par défaut" {
            if let Ok(devs) = host.output_devices() {
                let want = device.trim().to_lowercase();
                for d in devs {
                    if let Ok(n) = d.name() {
                        if n == device || n.trim().to_lowercase() == want {
                            chosen = Some(d);
                            break;
                        }
                    }
                }
            }
        }
        let rate = chosen
            .as_ref()
            .map_or_else(|| host.default_output_device().and_then(|d| d.default_output_config().ok()), |d| d.default_output_config().ok())
            .map_or(48_000, |c| c.sample_rate().0);
        let (mix, output) = mixer(2, rate);
        let tap = TapOut::default();
        let vu = Vu::default();
        let source = Tap { feed: VuFeed::new(&vu, rate), left: None, mix: output, buf: vec![], out: tap.clone() };
        let res = match chosen {
            Some(d) => OutputStream::try_from_device(&d),
            None => OutputStream::try_default(),
        }
        .map_err(|e| e.to_string())
        .and_then(|(s, h)| h.play_raw(source).map(|_| s).map_err(|e| e.to_string()));
        match res {
            Ok(s) => {
                crate::logger::log("INFO", &format!("Sortie audio ouverte : {device}"));
                static NEXT: AtomicU64 = AtomicU64::new(1);
                Audio { _idle: None, _stream: Some(s), mix: Some(mix), tap, vu, rate, id: NEXT.fetch_add(1, Ordering::Relaxed), error: None }
            }
            Err(e) => {
                crate::logger::log("ERROR", &format!("Sortie audio « {device} » : {e}"));
                Audio::closed(Some(tf!("Carte son : {}", e)))
            }
        }
    }

    /// Sortie de pré-écoute.
    pub fn monitor(muted: bool, device: &str) -> Self {
        Audio::strict(t!("Pré-écoute"), muted, device)
    }

    /// Sortie du cartoucheur.
    pub fn carts(muted: bool, device: &str) -> Self {
        Audio::strict(t!("Cartoucheur"), muted, device)
    }

    /// Si la carte choisie est absente, rien n'est joué : se rabattre sur la sortie par défaut
    /// pourrait envoyer le son à l'antenne.
    fn strict(name: &str, muted: bool, device: &str) -> Self {
        if muted {
            return Audio::closed(None);
        }
        if device == INTERNAL_OUT || device == NONE_DEVICE {
            return Audio::internal_silent(48_000);
        }
        if device != "Sortie par défaut" && !output_devices().iter().any(|n| n == device) {
            return Audio::closed(Some(tf!("{name} : carte son « {device} » introuvable")));
        }
        let mut a = Audio::new(muted, device);
        a.error = a.error.map(|e| format!("{name} : {e}"));
        a
    }

    pub fn available(&self) -> bool {
        self.mix.is_some()
    }

    /// Joue une source continue (signal final en direct).
    pub fn play_live<S>(&self, src: S) -> Option<Sink>
    where
        S: Source<Item = i16> + Send + 'static,
    {
        let sink = self.sink()?;
        sink.append(src);
        Some(sink)
    }

    /// Prépare un fichier en arrière-plan, volume à zéro, pour ne jamais figer la fenêtre. Sans `since`, il attend en pause à la
    /// position `at`. Avec, il démarre là où il en serait s'il jouait depuis cet instant. `ram` est
    /// le même fichier, s'il a été ouvert d'avance.
    /// `at` et l'attente se comptent en secondes d'écoute, à la vitesse `speed`.
    pub fn load(&self, path: &str, at: f64, speed: f64, back: Option<f64>, since: Option<Instant>, ram: Option<Arc<Ram>>) -> Loading {
        let (tx, rx) = channel();
        if let Some(mix) = self.mix.clone().filter(|_| !path.is_empty()) {
            let path = path.to_string();
            std::thread::spawn(move || {
                let _held = ram;
                let sink = open_at(&path, back, at * speed).map(|mut src| {
                    if speed != 1.0 {
                        src = Box::new(src.speed(speed as f32).convert_samples());
                    }
                    match since {
                        None => true,
                        // Le temps passé à décoder est rattrapé à son tour, jusqu'à être à l'heure.
                        Some(t) => {
                            let mut done = at;
                            loop {
                                let left = at + t.elapsed().as_secs_f64() - done;
                                if left < 0.002 || !skip(&mut src, left) {
                                    break;
                                }
                                done += left;
                            }
                            true
                        }
                    };
                    let (sink, queue) = Sink::new_idle();
                    sink.set_volume(0.0);
                    if since.is_none() {
                        sink.pause();
                    }
                    sink.append(src);
                    mix.add(queue);
                    sink
                });
                let _ = tx.send(sink);
            });
        }
        Loading(rx)
    }

    /// Démarre aussitôt un son déjà préparé, volume à zéro.
    pub fn start(&self, src: Samples) -> Option<Sink> {
        let mix = self.mix.as_ref()?;
        let (sink, queue) = Sink::new_idle();
        sink.set_volume(0.0);
        sink.append(src);
        mix.add(queue);
        Some(sink)
    }

}

/// Fichier en cours de préparation.
pub struct Loading(Receiver<Option<Sink>>);

impl Loading {
    /// `None` : pas encore prêt. `Some(None)` : illisible, absent, ou pas de carte son.
    pub fn poll(&self) -> Option<Option<Sink>> {
        match self.0.try_recv() {
            Ok(s) => Some(s),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        }
    }
}

pub type Samples = Box<dyn Source<Item = i16> + Send>;

/// Son entier, une fois reçu. À n'appeler que hors de la fenêtre : attend la fin de la réception.
pub fn decoder(path: &str, _looped: bool) -> Option<Samples> {
    let s = crate::remote::sound(path)?;
    s.wait_all();
    s.error().is_none().then(|| s.reader(0.0, None)).flatten().map(|r| Box::new(r) as Samples)
}

/// Fichier du mix demandé d'avance à RT One.
pub struct Ram(#[allow(dead_code)] Option<crate::remote::Sound>);

impl Ram {
    pub fn prepare(path: &str) -> Arc<Ram> {
        Arc::new(Ram(crate::remote::sound(path)))
    }
}

/// Ouvre un son à la position `at`, dès qu'il y en a assez pour l'écouter sans coupure.
pub fn open_at(path: &str, back: Option<f64>, at: f64) -> Option<Samples> {
    let s = crate::remote::sound(path)?;
    s.wait_for(at, crate::remote::known_length(path));
    s.reader(at, back).map(|r| Box::new(r) as Samples)
}

/// Avance de `secs` secondes. Faux si le fichier est fini.
pub fn skip(src: &mut Samples, secs: f64) -> bool {
    let frames = (secs.max(0.0) * src.sample_rate() as f64).round() as usize;
    match frames * src.channels() as usize {
        0 => true,
        n => src.nth(n - 1).is_some(),
    }
}

/// Valeur spéciale pour les sorties audio : fonctionne en interne sans carte son (alimente toujours le bus webcast).
pub const INTERNAL_OUT: &str = "Interne";
/// Valeur spéciale pour les cartes d'acquisition / entrées : aucune carte sélectionnée.
pub const NONE_DEVICE: &str = "Aucune";

pub fn output_devices() -> Vec<String> {
    let mut v = vec!["Sortie par défaut".to_string(), INTERNAL_OUT.to_string()];
    if let Ok(devs) = cpal::default_host().output_devices() {
        for d in devs {
            if let Ok(n) = d.name() {
                v.push(n);
            }
        }
    }
    v
}

pub fn input_devices() -> Vec<String> {
    let mut v = vec!["Entrée par défaut".to_string(), NONE_DEVICE.to_string()];
    if let Ok(devs) = cpal::default_host().input_devices() {
        for d in devs {
            if let Ok(n) = d.name() {
                v.push(n);
            }
        }
    }
    v
}

// ---------------------------------------------------------------- Enregistreur

type Writing = std::thread::JoinHandle<Result<(), String>>;

/// Écrit un WAV dans sa propre tâche : un disque lent (antivirus, NAS) ne retarde jamais la carte son.
fn wav_writer(path: &Path, spec: hound::WavSpec) -> Result<(Sender<Vec<i16>>, Writing), String> {
    let mut w = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    let (tx, rx) = channel::<Vec<i16>>();
    let task = std::thread::spawn(move || {
        // À la première erreur, la tâche se termine : l'enregistreur le voit et prévient aussitôt.
        let res = rx.into_iter().try_for_each(|v| v.iter().try_for_each(|s| w.write_sample(*s)));
        // Même après une erreur : ce qui est déjà écrit reste lisible.
        let end = w.finalize();
        res.and(end).map_err(|e| tf!("Impossible d'écrire le fichier : {}", e))
    });
    Ok((tx, task))
}

/// Attente au plus de la fin d'écriture d'une prise : au-delà, l'interface et l'antenne ne restent pas figées.
const WRITE_WAIT: Duration = Duration::from_secs(4);

pub struct RecFormat {
    pub codec: Codec,
    pub bitrate: u32,
    pub ffmpeg: String,
    pub mono: bool,
}

/// Entrée son ouverte. Sur Mac, `cpal` laisse tourner une carte (autre que celle par défaut) après sa
/// fermeture : elle est arrêtée d'abord, sinon chaque réouverture ajoute une copie du son.
pub struct Capture(cpal::Stream);

impl Capture {
    pub fn new(s: cpal::Stream) -> Self {
        Capture(s)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.0.pause();
    }
}

pub struct Recorder {
    stream: Option<Capture>,
    /// Destination des échantillons du micro : une tâche les encode ou les écrit.
    writer: Arc<Mutex<Option<Sender<Vec<i16>>>>>,
    encoder: Option<Writing>,
    /// Prises arrêtées dont le fichier se termine encore.
    closing: Vec<Writing>,
    level: Arc<AtomicU32>,
    level_l: Arc<AtomicU32>,
    level_r: Arc<AtomicU32>,
    pub paused: Arc<AtomicBool>,
    downmix_mono: Arc<AtomicBool>,
    pub started: Option<Instant>,
    pub accumulated: f64,
    pub pause_started: Option<Instant>,
    pub path: Option<PathBuf>,
    pub error: Option<String>,
    spec: Option<hound::WavSpec>,
    pub armed_device: String,
    /// Dernière ouverture essayée.
    tried: Option<Instant>,
    /// C'est la carte qui manque : elle sera réessayée. Les autres erreurs restent affichées.
    absent: bool,
    /// Dernier son reçu de la carte, en millisecondes depuis `clock`, et erreur qu'elle a signalée.
    heard: Arc<AtomicU64>,
    lost: Arc<Mutex<Option<String>>>,
    clock: Instant,
    /// Crêtes de l'enregistrement en cours, au pas de `PEAKS_PER_SEC`.
    pub peaks: Vec<f32>,
    /// Lancé par un événement programmé : lui seul est arrêté par un événement.
    pub by_event: bool,
}

impl Default for Recorder {
    fn default() -> Self {
        Recorder {
            stream: None,
            writer: Arc::new(Mutex::new(None)),
            encoder: None,
            closing: vec![],
            level: Arc::new(AtomicU32::new(0)),
            level_l: Arc::new(AtomicU32::new(0)),
            level_r: Arc::new(AtomicU32::new(0)),
            paused: Arc::new(AtomicBool::new(false)),
            downmix_mono: Arc::new(AtomicBool::new(false)),
            started: None,
            accumulated: 0.0,
            pause_started: None,
            path: None,
            error: None,
            spec: None,
            armed_device: String::new(),
            tried: None,
            absent: false,
            heard: Arc::new(AtomicU64::new(0)),
            lost: Arc::new(Mutex::new(None)),
            clock: Instant::now(),
            peaks: vec![],
            by_event: false,
        }
    }
}

impl Recorder {
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
    pub fn levels_lr(&self) -> [f32; 2] {
        [
            f32::from_bits(self.level_l.load(Ordering::Relaxed)),
            f32::from_bits(self.level_r.load(Ordering::Relaxed)),
        ]
    }
    pub fn is_armed(&self) -> bool {
        self.stream.is_some()
    }
    pub fn is_recording(&self) -> bool {
        self.started.is_some()
    }
    pub fn elapsed(&self) -> f64 {
        match (self.started, self.pause_started) {
            (Some(_), Some(_)) => self.accumulated,
            (Some(s), None) => self.accumulated + s.elapsed().as_secs_f64(),
            _ => self.accumulated,
        }
    }

    /// Faut-il ouvrir la carte ? Une carte en erreur est réessayée toutes les cinq secondes : elle peut être rebranchée.
    pub fn due(&self) -> bool {
        !self.is_armed() && (self.error.is_none() || (self.absent && self.tried.is_none_or(|t| t.elapsed() > Duration::from_secs(5))))
    }

    /// Une même erreur n'est notée au journal qu'une fois.
    fn fail(&mut self, level: &str, msg: String) {
        if self.error.as_ref() != Some(&msg) {
            crate::logger::log(level, &msg);
        }
        self.error = Some(msg);
        self.absent = true;
    }

    /// Ouvre la carte d'acquisition (vumètre actif) sans enregistrer.
    pub fn arm(&mut self, device: &str) {
        if self.stream.is_some() && self.armed_device == device {
            return;
        }
        self.stream = None;
        // Retenue même si l'ouverture échoue : sinon elle serait réessayée à chaque image.
        (self.armed_device, self.tried, self.absent) = (device.to_string(), Some(Instant::now()), false);
        // Neufs à chaque ouverture : l'ancienne carte peut encore se plaindre.
        self.heard = Arc::new(AtomicU64::new(self.clock.elapsed().as_millis() as u64));
        self.lost = Arc::new(Mutex::new(None));
        if device == NONE_DEVICE {
            return;
        }
        if let Some(e) = crate::mic_right::refused() {
            self.fail("ERROR", e.into());
            return;
        }
        let host = cpal::default_host();
        let mut dev = None;
        if device != "Entrée par défaut" && !device.trim().is_empty() {
            if let Ok(devs) = host.input_devices() {
                let want = device.trim().to_lowercase();
                let mut fallback_sub = None;
                for d in devs {
                    if let Ok(n) = d.name() {
                        if n == device || n.trim().to_lowercase() == want {
                            dev = Some(d);
                            break;
                        }
                        if fallback_sub.is_none() && (n.to_lowercase().contains(&want) || want.contains(&n.to_lowercase())) {
                            fallback_sub = Some(d);
                        }
                    }
                }
                if dev.is_none() {
                    dev = fallback_sub;
                }
            }
            if dev.is_none() {
                let msg = tf!("Carte d'acquisition « {device} » introuvable");
                self.fail("WARN", msg);
                return;
            }
        }
        let dev = match dev.or_else(|| host.default_input_device()) {
            Some(d) => d,
            None => {
                let msg = t!("Aucune carte d'acquisition (micro) trouvée").to_string();
                self.fail("ERROR", msg);
                return;
            }
        };
        let actual_name = dev.name().unwrap_or_else(|_| device.to_string());
        let supported_ok = |f: cpal::SampleFormat| {
            matches!(
                f,
                cpal::SampleFormat::F32
                    | cpal::SampleFormat::I16
                    | cpal::SampleFormat::U16
                    | cpal::SampleFormat::I32
                    | cpal::SampleFormat::F64
            )
        };
        let cfg = match dev.default_input_config().ok().filter(|c| supported_ok(c.sample_format())) {
            Some(c) => c,
            None => {
                let alt = dev.supported_input_configs().ok().and_then(|mut it| {
                    it.find(|r| supported_ok(r.sample_format())).map(|r| r.with_max_sample_rate())
                });
                match alt {
                    Some(c) => c,
                    None => {
                        let msg = tf!("Carte acquisition « {actual_name} » : aucune configuration audio compatible");
                        self.fail("ERROR", msg);
                        return;
                    }
                }
            }
        };
        let channels = cfg.channels();
        self.spec = Some(hound::WavSpec {
            channels,
            sample_rate: cfg.sample_rate().0,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        });
        let writer = self.writer.clone();
        let level = self.level.clone();
        let level_l = self.level_l.clone();
        let level_r = self.level_r.clone();
        let paused = self.paused.clone();
        let downmix_mono = self.downmix_mono.clone();
        let ch_count = channels.max(1) as usize;
        let sr = cfg.sample_rate().0.max(1) as f32;
        let err_name = actual_name.clone();
        let (lost, heard, clock) = (self.lost.clone(), self.heard.clone(), self.clock);
        let err_fn = move |e| {
            crate::logger::log("ERROR", &format!("Flux acquisition « {err_name} » : {e}"));
            *whole(&lost) = Some(tf!("Carte acquisition « {err_name} » : {e}"));
        };
        let sc: cpal::StreamConfig = cfg.clone().into();
        let handle = move |data: &[f32]| {
            heard.store(clock.elapsed().as_millis() as u64, Ordering::Relaxed);
            let mut pl = 0f32;
            let mut pr = 0f32;
            let frames = data.len() / ch_count;
            if ch_count >= 2 {
                for frame in data.chunks_exact(ch_count) {
                    pl = pl.max(frame[0].abs());
                    pr = pr.max(frame[1].abs());
                }
            } else {
                for &s in data {
                    let a = s.abs();
                    pl = pl.max(a);
                    pr = pl;
                }
            }
            let peak = pl.max(pr);
            // Décroissance indépendante de la taille du buffer (constante de temps ~180 ms).
            let dt = (frames.max(1) as f32) / sr;
            let decay = (-dt / 0.18).exp();
            let smooth = |atom: &AtomicU32, p: f32| {
                let old = f32::from_bits(atom.load(Ordering::Relaxed));
                let v = if p >= old { p } else { (old * decay).max(p) };
                atom.store(v.to_bits(), Ordering::Relaxed);
            };
            smooth(&level_l, pl);
            smooth(&level_r, pr);
            smooth(&level, peak);
            if paused.load(Ordering::Relaxed) {
                return;
            }
            let mono = downmix_mono.load(Ordering::Relaxed) && ch_count >= 2;
            if let Some(tx) = whole(&writer).as_ref() {
                let sample = |s: f32| (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                let buf: Vec<i16> = if mono {
                    data.chunks_exact(ch_count).map(|frame| sample(frame.iter().sum::<f32>() / ch_count as f32)).collect()
                } else {
                    data[..frames * ch_count].iter().map(|&s| sample(s)).collect()
                };
                let _ = tx.send(buf);
            }
        };
        let stream = match cfg.sample_format() {
            cpal::SampleFormat::F32 => {
                let h = handle;
                dev.build_input_stream(&sc, move |d: &[f32], _| h(d), err_fn, None)
            }
            cpal::SampleFormat::I16 => {
                let h = handle;
                dev.build_input_stream(
                    &sc,
                    move |d: &[i16], _| {
                        let v: Vec<f32> = d.iter().map(|s| *s as f32 / 32768.0).collect();
                        h(&v)
                    },
                    err_fn,
                    None,
                )
            }
            cpal::SampleFormat::U16 => {
                let h = handle;
                dev.build_input_stream(
                    &sc,
                    move |d: &[u16], _| {
                        let v: Vec<f32> = d.iter().map(|s| (*s as f32 - 32768.0) / 32768.0).collect();
                        h(&v)
                    },
                    err_fn,
                    None,
                )
            }
            cpal::SampleFormat::I32 => {
                let h = handle;
                dev.build_input_stream(
                    &sc,
                    move |d: &[i32], _| {
                        let v: Vec<f32> = d.iter().map(|s| *s as f32 / 2_147_483_648.0).collect();
                        h(&v)
                    },
                    err_fn,
                    None,
                )
            }
            cpal::SampleFormat::F64 => {
                let h = handle;
                dev.build_input_stream(
                    &sc,
                    move |d: &[f64], _| {
                        let v: Vec<f32> = d.iter().map(|s| *s as f32).collect();
                        h(&v)
                    },
                    err_fn,
                    None,
                )
            }
            f => {
                let msg = tf!("Format non pris en charge : {:?}", f);
                self.fail("ERROR", msg);
                return;
            }
        };
        match stream {
            Ok(s) => {
                if let Err(e) = s.play() {
                    let msg = tf!("Impossible de démarrer la carte « {actual_name} » : {e}");
                    self.fail("ERROR", msg);
                    return;
                }
                crate::logger::log(
                    "INFO",
                    &format!(
                        "Carte acquisition démarrée : {actual_name} ({} Hz, {} ch, {:?})",
                        cfg.sample_rate().0,
                        channels,
                        cfg.sample_format()
                    ),
                );
                self.stream = Some(Capture::new(s));
                self.error = None;
            }
            Err(e) => {
                let msg = tf!("Carte acquisition « {actual_name} » : {e}");
                self.fail("ERROR", msg);
            }
        }
    }

    pub fn disarm(&mut self) {
        if !self.is_recording() {
            self.stream = None;
            self.level.store(0f32.to_bits(), Ordering::Relaxed);
            self.level_l.store(0f32.to_bits(), Ordering::Relaxed);
            self.level_r.store(0f32.to_bits(), Ordering::Relaxed);
        }
    }

    /// Le fichier de la dernière prise n'est pas encore entièrement écrit.
    pub fn writing(&self) -> bool {
        !self.closing.is_empty()
    }

    /// À appeler à chaque image : retient le niveau pour dessiner l'enregistrement en cours. Rend la raison si
    /// la prise vient de s'interrompre toute seule.
    pub fn poll(&mut self) -> Option<String> {
        let before = self.is_recording().then(|| self.path.clone()).flatten();
        let mut cut = None;
        // Plus rien ne s'écrit : disque plein, dossier réseau perdu, ffmpeg arrêté.
        if self.is_recording() && self.encoder.as_ref().is_some_and(|t| t.is_finished()) {
            let e = self.encoder.take().and_then(|t| t.join().ok()).and_then(Result::err);
            cut = Some(e.unwrap_or_else(|| t!("Le fichier ne s'écrit plus").into()));
        }
        // La carte a signalé une erreur et n'envoie plus rien : débranchée. Un simple accroc, lui, continue.
        let silent = self.clock.elapsed().as_millis() as u64 - self.heard.load(Ordering::Relaxed).min(self.clock.elapsed().as_millis() as u64);
        if self.stream.is_some() && silent > 1000 {
            if let Some(e) = whole(&self.lost).take() {
                self.stream = None;
                for l in [&self.level, &self.level_l, &self.level_r] {
                    l.store(0f32.to_bits(), Ordering::Relaxed);
                }
                self.error = Some(e.clone());
                // Une prise coupée laisse son message : il dit où est ce qui a pu être écrit.
                (self.absent, self.tried) = (!self.is_recording(), Some(Instant::now()));
                cut = cut.or(Some(e));
            }
        }
        if let Some(e) = cut.take().filter(|_| self.is_recording()) {
            self.stop_now();
            let msg = match before {
                Some(p) => tf!("Enregistrement interrompu : {e}. Ce qui a pu être écrit : {}", p.display()),
                None => tf!("Enregistrement interrompu : {e}."),
            };
            crate::logger::log("ERROR", &msg);
            self.error = Some(msg.clone());
            cut = Some(msg);
        }
        let mut i = 0;
        while i < self.closing.len() {
            if self.closing[i].is_finished() {
                if let Ok(Err(e)) = self.closing.remove(i).join() {
                    crate::logger::log("ERROR", &format!("Enregistrement : {e}"));
                    self.error = Some(e);
                }
            } else {
                i += 1;
            }
        }
        if self.is_recording() {
            let n = (self.elapsed() * PEAKS_PER_SEC) as usize;
            if n > self.peaks.len() {
                let l = self.level().min(1.0);
                self.peaks.resize(n, l);
            }
        }
        cut
    }

    /// Lance l'enregistrement. Si l'encodage est impossible, le fichier est écrit en WAV.
    pub fn start(&mut self, path: PathBuf, device: &str, fmt: &RecFormat) {
        if self.is_recording() {
            return;
        }
        self.error = None;
        self.arm(device);
        if !self.is_armed() && self.error.is_none() {
            self.error = Some(t!("Aucune carte d'acquisition n'est choisie : l'enregistrement ne peut pas partir").into());
        }
        let mut spec = match self.spec {
            Some(s) if self.is_armed() => s,
            _ => return,
        };
        self.downmix_mono.store(fmt.mono, Ordering::Relaxed);
        if fmt.mono {
            spec.channels = 1;
        }
        if let Some(parent) = path.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                self.error = Some(tf!("Dossier des enregistrements inaccessible ({}) : {e}", parent.display()));
                return;
            }
        }
        let mut path = path;
        let mut out = None;
        if fmt.codec != Codec::Wav {
            match crate::streaming::file_encoder(&fmt.ffmpeg, fmt.codec, fmt.bitrate, spec.sample_rate, spec.channels, &path) {
                Ok((tx, task)) => {
                    self.encoder = Some(task);
                    out = Some(tx);
                }
                Err(e) => {
                    self.error = Some(tf!("{e} : enregistrement en WAV"));
                    path.set_extension("wav");
                }
            }
        }
        if out.is_none() {
            match wav_writer(&path, spec) {
                Ok((tx, task)) => {
                    self.encoder = Some(task);
                    out = Some(tx);
                }
                Err(e) => {
                    self.error = Some(tf!("Impossible d'écrire le fichier : {}", e));
                    return;
                }
            }
        }
        self.peaks.clear();
        self.paused.store(false, Ordering::Relaxed);
        self.accumulated = 0.0;
        self.pause_started = None;
        self.path = Some(path);
        self.by_event = false;
        self.started = Some(Instant::now());
        *whole(&self.writer) = out;
    }

    pub fn toggle_pause(&mut self) {
        if !self.is_recording() {
            return;
        }
        if let Some(_p) = self.pause_started.take() {
            self.started = Some(Instant::now());
            self.paused.store(false, Ordering::Relaxed);
        } else {
            if let Some(s) = self.started {
                self.accumulated += s.elapsed().as_secs_f64();
            }
            self.pause_started = Some(Instant::now());
            self.paused.store(true, Ordering::Relaxed);
        }
    }

    /// Termine l'enregistrement ; renvoie le fichier, prêt à être lu, et sa durée.
    pub fn stop(&mut self) -> Option<(PathBuf, f64)> {
        self.stop_within(WRITE_WAIT)
    }

    /// Termine l'enregistrement sans attendre : le fichier se finit en arrière-plan.
    pub fn stop_now(&mut self) -> Option<(PathBuf, f64)> {
        self.stop_within(Duration::ZERO)
    }

    /// Avant de quitter : laisse le temps aux fichiers en cours de se terminer.
    pub fn finish(&mut self) {
        self.stop_now();
        let t = Instant::now();
        while self.closing.iter().any(|c| !c.is_finished()) && t.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.poll();
    }

    fn stop_within(&mut self, wait: Duration) -> Option<(PathBuf, f64)> {
        if !self.is_recording() {
            return None;
        }
        let dur = self.elapsed();
        self.started = None;
        self.pause_started = None;
        self.accumulated = dur;
        // Fermer le canal : la tâche d'écriture termine le fichier.
        drop(whole(&self.writer).take());
        if let Some(task) = self.encoder.take() {
            let t = Instant::now();
            while !task.is_finished() && t.elapsed() < wait {
                std::thread::sleep(Duration::from_millis(2));
            }
            if !task.is_finished() && !wait.is_zero() {
                self.error = Some(t!("Le fichier enregistré n'est pas encore terminé : le disque est très lent").into());
            }
            self.closing.push(task);
            self.poll();
        }
        self.path.clone().map(|p| (p, dur))
    }
}

// ---------------------------------------------------------------- Analyse

#[derive(Clone)]
pub struct Analysis {
    pub duration: f64,
    /// crêtes 0..1, 20 valeurs par seconde
    pub peaks: Arc<Vec<f32>>,
    pub real: bool,
}

pub const PEAKS_PER_SEC: f64 = 20.0;

#[derive(Default)]
pub struct Analyzer {
    pub results: Arc<Mutex<HashMap<String, Analysis>>>,
}

impl Analyzer {
    pub fn new() -> Self {
        Analyzer::default()
    }

    /// Forme d'onde d'un son ; incomplète (`real` faux) tant qu'il arrive.
    pub fn get(&mut self, path: &str, fallback_duration: f64) -> Option<Analysis> {
        if path.is_empty() || path.starts_with('#') {
            return None;
        }
        // Demandé à chaque image : le son reste prêt à être rejoué.
        let s = crate::remote::sound(path);
        if let Some(a) = self.results.whole().get(path) {
            return Some(a.clone());
        }
        let s = s?;
        let (done, bad) = (s.done(), s.error().is_some());
        let peaks = s.all_peaks();
        if peaks.is_empty() {
            return None;
        }
        let duration = if done && !bad { s.ready() } else { s.ready().max(crate::remote::known_length(path).unwrap_or(fallback_duration)) };
        let a = Analysis { duration, peaks: Arc::new(peaks), real: done && !bad };
        if a.real {
            let mut l = self.results.whole();
            // Une longue journée ne les garde pas toutes : une forme d'onde oubliée se refait à partir du son.
            if l.len() >= 64 {
                if let Some(k) = l.keys().next().cloned() {
                    l.remove(&k);
                }
            }
            l.insert(path.to_string(), a.clone());
        }
        Some(a)
    }
}

/// Durée d'un fichier de ce PC, sans le garder pour l'écoute.
pub fn on_disk(path: &str) -> Option<f64> {
    use rodio::Source;
    let read = || -> Option<f64> {
        if let Some(d) = crate::length::of_file(path) {
            return Some(d);
        }
        let open = || std::fs::File::open(path).ok();
        let mp4 = std::io::Read::bytes(open()?).skip(4).take(4).flatten().eq(*b"ftyp");
        if mp4 {
            let src = symphonia::core::io::MediaSourceStream::new(Box::new(open()?), Default::default());
            let p = symphonia::default::get_probe().format(&Default::default(), src, &Default::default(), &Default::default()).ok()?;
            let c = &p.format.tracks().iter().find(|t| t.codec_params.sample_rate.is_some())?.codec_params;
            return Some(c.n_frames? as f64 / c.sample_rate? as f64);
        }
        let d = rodio::Decoder::new(std::io::BufReader::new(open()?)).ok()?;
        if let Some(t) = d.total_duration() {
            return Some(t.as_secs_f64());
        }
        let per_sec = d.sample_rate() as f64 * d.channels() as f64;
        Some(d.count() as f64 / per_sec)
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).ok().flatten().filter(|d| *d > 0.0)
}

/// Attend la fin de la réception : hors de la fenêtre, ou pour un fichier de ce PC.
pub fn analyze_file(path: &str) -> Option<Analysis> {
    let s = crate::remote::sound(path)?;
    s.wait_all();
    (s.error().is_none() && s.ready() > 0.0).then(|| Analysis { duration: s.ready(), peaks: Arc::new(s.all_peaks()), real: true })
}

/// Détecte automatiquement le début et la fin (Next) utiles d'un fichier audio
/// à partir de son enveloppe de crêtes (20 valeurs/s), avec un seuil adaptatif
/// basé sur le niveau global (90e percentile des zones actives).
/// Laisse une marge avant l'attaque (100 ms) et une marge généreuse en fin (350 ms)
/// pour ne jamais couper la parole ou une fin de son trop tôt.
pub fn detect_trim(peaks: &[f32], duration: f64) -> (f64, f64) {
    if peaks.is_empty() || duration <= 0.2 {
        return (0.0, duration.max(0.0));
    }
    let mut active: Vec<f32> = peaks.iter().copied().filter(|&v| v > 0.002).collect();
    if active.is_empty() {
        return (0.0, duration);
    }
    active.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let max_p = *active.last().unwrap_or(&0.0);
    if max_p < 0.005 {
        return (0.0, duration);
    }
    let p90 = active[(active.len() * 90 / 100).min(active.len() - 1)];
    // Seuil adaptatif relatif au niveau global (protégé par un plancher anti-souffle).
    let start_thr = (p90 * 0.10).clamp(0.006, 0.10);
    let end_thr = (p90 * 0.07).clamp(0.005, 0.08);
    let strong_thr = p90 * 0.25;

    let mut start_bin = 0usize;
    let mut found_start = false;
    for i in 0..peaks.len() {
        let ok = peaks[i] >= strong_thr
            || (peaks[i] >= start_thr && peaks.get(i + 1).is_some_and(|&n| n >= start_thr));
        if ok {
            start_bin = i;
            found_start = true;
            break;
        }
    }
    if !found_start {
        return (0.0, duration);
    }

    let mut end_bin = peaks.len().saturating_sub(1);
    for i in (start_bin..peaks.len()).rev() {
        if peaks[i] >= end_thr {
            end_bin = i;
            break;
        }
    }

    // Marges de sécurité : 100 ms avant le début, 350 ms après la fin détectée.
    let start = ((start_bin as f64 / PEAKS_PER_SEC) - 0.10).max(0.0);
    let end = (((end_bin + 1) as f64 / PEAKS_PER_SEC) + 0.35).min(duration);
    if end <= start + 0.15 {
        return (0.0, duration);
    }
    (start, end)
}

/// Fin de la parole dans une voix : dernier passage au niveau de la voix, prolongé tant que le son ne
/// retombe pas. Une respiration, un clic de souris ou un bruit isolé ensuite ne comptent pas.
pub fn speech_end(peaks: &[f32], duration: f64) -> f64 {
    let mut lv: Vec<f32> = peaks.iter().copied().filter(|v| *v > 0.002).collect();
    lv.sort_by(f32::total_cmp);
    let Some(&loud) = lv.get(lv.len() * 9 / 10) else { return duration };
    // Le bruit de fond de la pièce ne doit pas passer pour de la voix.
    let noise = lv[lv.len() / 20];
    let voice = loud * 0.25;
    let quiet = (loud * 0.08).max(noise * 2.0).clamp(0.004, voice.max(0.004));
    let mut end: Option<usize> = None;
    let mut i = 0;
    while i < peaks.len() {
        if peaks[i] < quiet {
            i += 1;
            continue;
        }
        let from = i;
        while i < peaks.len() && peaks[i] >= quiet {
            i += 1;
        }
        // Une syllabe dure au moins 0,15 s ; la dernière, plus faible, suit la voix de près.
        let run = &peaks[from..i];
        let spoken = run.len() >= 3 && run.iter().filter(|v| **v >= voice).count() >= 2;
        let last = end.is_some_and(|e| from - e <= 2) && run.iter().any(|v| *v >= loud * 0.15);
        if spoken || last {
            end = Some(i);
        }
    }
    end.map_or(duration, |e| (e as f64 / PEAKS_PER_SEC).min(duration))
}

/// Durée connue tout de suite : annoncée par RT One, ou lue dans un fichier de ce PC.
pub fn quick_duration(path: &str) -> Option<f64> {
    if let Some(f) = crate::remote::local_file(path) {
        return crate::length::of_file(&f).or_else(|| analyze_file(path).map(|a| a.duration));
    }
    crate::remote::known_length(path)
}

#[cfg(test)]
mod vu_tests {
    use super::*;

    #[test]
    fn niveau_de_ce_qui_sort() {
        let vu = Vu::default();
        let mut f = VuFeed::new(&vu, 48_000);
        (0..512).for_each(|i| f.push([if i % 2 == 0 { 0.5 } else { -0.5 }, 0.1]));
        let [l, r] = vu.get();
        assert!((l - 0.5).abs() < 0.01 && (r - 0.1).abs() < 0.01, "{l} {r}");
        (0..48_000).for_each(|_| f.push([0.0; 2]));
        assert!(vu.get()[0] < 0.01, "le silence fait redescendre");
        (0..512).for_each(|_| f.push([0.5; 2]));
        drop(f);
        assert_eq!(vu.get(), [0.0; 2], "sortie fermée");
    }

    /// Un son joué par une vraie sortie (sans carte) fait bouger son vumètre, puis le relâche.
    #[test]
    fn la_pre_ecoute_bouge() {
        let a = Audio::monitor(false, INTERNAL_OUT);
        let sound = rodio::buffer::SamplesBuffer::new(2, 48_000, [16_000i16, 4_000].repeat(48_000));
        let sink = a.start(Box::new(sound)).unwrap();
        sink.set_volume(1.0);
        std::thread::sleep(Duration::from_millis(300));
        let [l, r] = a.vu.get();
        assert!((l - 0.488).abs() < 0.03 && (r - 0.122).abs() < 0.03, "{l} {r}");
        sink.stop();
        std::thread::sleep(Duration::from_millis(900));
        assert!(a.vu.get()[0] < 0.02);
    }
}
