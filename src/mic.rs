//! Micro du Direct : ouvert une seule fois, il envoie la voix à RT One tant que « parler » est enfoncé.
//!
//! Parler, se taire, passer de mono à stéréo ne rouvre rien. La carte n'est rouverte que si elle change ;
//! chaque ouverture a son numéro, et seule la dernière a le droit d'envoyer : même si le système laisse
//! tourner une ancienne capture, la voix ne peut pas partir en double.

use crate::live::{OutCmd, LIVE_MIC_AUDIO, LIVE_MIC_STEREO_AUDIO};
use rodio::cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rodio::cpal::{self, FromSample, Sample, SampleFormat, SizedSample};
use rt_bricks::audio::Capture;
use rt_bricks::logger::log;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// La voix part en PCM 16 bits à cette fréquence, par trames de 10 ms.
const MIC_RATE: f64 = 48_000.0;
const MIC_FRAME_SAMPLES: usize = 480;
pub const DEFAULT_MIC: &str = k!("Entrée par défaut");
/// Après la fermeture du micro, la voix encore dans la carte son part aussi (trames de 10 ms).
const TAIL: u32 = 12;
/// Une carte qui ne donne plus rien pendant ce temps est rouverte.
const SILENT: Duration = Duration::from_secs(3);

/// Partagé avec le fil de la carte son.
#[derive(Default)]
struct Shared {
    /// Numéro de la seule capture qui compte.
    turn: AtomicU32,
    sending: AtomicBool,
    /// Trames encore à envoyer une fois le micro refermé.
    tail: AtomicU32,
    stereo: AtomicBool,
    /// La carte a signalé une panne.
    broken: AtomicBool,
    /// Crêtes gauche et droite.
    level: [AtomicU32; 2],
    /// Avance à chaque bloc reçu de la carte.
    beat: AtomicU32,
    /// Trames de 10 ms envoyées depuis que le micro est ouvert à l'antenne.
    sent: AtomicUsize,
    tx: Mutex<Option<Sender<OutCmd>>>,
}

pub struct Mic {
    capture: Option<Capture>,
    device: String,
    /// Dernière entrée essayée, et la carte réellement ouverte : son nom et sa fréquence.
    tried: String,
    opened: (String, u32),
    /// Recherche de carte en cours, et vrai si elle a trouvé mieux.
    look: Option<Receiver<Seen>>,
    found: bool,
    shared: Arc<Shared>,
    checked: Option<Instant>,
    heard: (u32, Instant),
    since: Option<Instant>,
    said: String,
    /// Le micro choisi ne s'ouvre pas.
    pub err: Option<String>,
}

impl Default for Mic {
    fn default() -> Self {
        Mic { capture: None, device: String::new(), tried: String::new(), opened: Default::default(), look: None, found: false, shared: Default::default(), checked: None, heard: (0, Instant::now()), since: None, said: String::new(), err: None }
    }
}

fn clean(device: &str) -> &str {
    if device.trim().is_empty() { DEFAULT_MIC } else { device }
}

fn find(want: &str) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if want == DEFAULT_MIC {
        host.default_input_device()
    } else {
        host.input_devices().ok()?.find(|d| d.name().ok().as_deref() == Some(want))
    }
}

/// L'entrée cherchée, puis le nom et la fréquence de sa carte si elle est là.
type Seen = (String, Option<(String, u32)>);

fn seen(want: &str) -> Option<(String, u32)> {
    let d = find(want)?;
    Some((d.name().ok()?, d.default_input_config().ok()?.sample_rate().0))
}

impl Mic {
    pub fn is_open(&self) -> bool {
        self.capture.is_some()
    }

    pub fn listens(&self, device: &str) -> bool {
        self.is_open() && self.device == clean(device)
    }

    /// Gauche et droite ; les deux mêmes quand la voix part en mono.
    pub fn level(&self) -> [f32; 2] {
        let [l, r] = [0, 1].map(|k| f32::from_bits(self.shared.level[k].load(Relaxed)));
        if self.shared.stereo.load(Relaxed) { [l, r] } else { [l.max(r); 2] }
    }

    pub fn set_stereo(&self, on: bool) {
        self.shared.stereo.store(on, Relaxed);
    }

    /// Où part la voix. Rien de la liaison d'avant ne part sur la nouvelle : ni voix, ni fin de voix.
    pub fn send_to(&self, tx: Option<Sender<OutCmd>>) {
        if let Ok(mut g) = self.shared.tx.lock() {
            self.shared.sending.store(false, Release);
            self.shared.tail.store(0, Relaxed);
            *g = tx;
        }
    }

    /// Commence ou arrête d'envoyer. À l'arrêt, rend la durée de voix envoyée et celle du micro ouvert (s) :
    /// les deux doivent être égales.
    pub fn talk(&mut self, on: bool) -> Option<(f64, f64)> {
        if on {
            self.shared.tail.store(0, Relaxed);
            self.shared.sent.store(0, Relaxed);
            self.shared.sending.store(true, Release);
            self.since = Some(Instant::now());
            return None;
        }
        let was = self.since.take()?;
        let said = (self.shared.sent.load(Relaxed) as f64 / 100.0, was.elapsed().as_secs_f64());
        self.shared.tail.store(TAIL, Relaxed);
        // Après `tail` : qui voit le micro fermé voit aussi la fin de voix à envoyer.
        self.shared.sending.store(false, Release);
        Some(said)
    }

    /// Ouvre cette entrée, sauf si elle l'est déjà.
    pub fn need(&mut self, device: &str) -> Result<(), String> {
        if self.listens(device) && !self.shared.broken.load(Relaxed) {
            return Ok(());
        }
        self.checked = Some(Instant::now());
        (self.found, self.look) = (false, None);
        let r = self.open(clean(device));
        self.err = r.as_ref().err().cloned();
        r
    }

    /// À appeler à chaque image : rouvre l'entrée si elle a changé, si elle est en panne ou muette.
    pub fn watch(&mut self, device: &str, talking: bool) {
        let beat = self.shared.beat.load(Relaxed);
        if beat != self.heard.0 {
            self.heard = (beat, Instant::now());
        }
        let want = clean(device);
        if self.tried != want {
            let _ = self.need(device);
            return;
        }
        match self.look.as_ref().map(|r| r.try_recv()) {
            Some(Ok((w, now))) => {
                self.look = None;
                // Branchée, changée par le système, ou réglée à une autre fréquence.
                self.found = w == want && now.is_some_and(|n| !self.is_open() || n != self.opened);
            }
            // La recherche a planté : une autre partira.
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => self.look = None,
            _ => {}
        }
        if self.checked.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.checked = Some(Instant::now());
        let sick = self.is_open() && (self.shared.broken.load(Relaxed) || self.heard.1.elapsed() > SILENT);
        if sick || (self.found && !talking) {
            self.shared.broken.store(true, Relaxed);
            let _ = self.need(device);
        } else if !talking && self.look.is_none() {
            // Chercher la carte prend du temps, surtout si elle n'est plus là : à côté, sans figer l'écran.
            let ((tx, rx), want) = (channel(), want.to_string());
            self.look = Some(rx);
            std::thread::spawn(move || {
                let got = seen(&want);
                let _ = tx.send((want, got));
            });
        }
    }

    /// Referme la carte : le système ne montre plus le micro comme utilisé.
    pub fn close(&mut self) {
        // L'ancienne capture n'a plus le droit d'envoyer, avant même d'être arrêtée.
        self.shared.turn.fetch_add(1, Relaxed);
        self.capture = None;
        self.tried.clear();
        self.shared.broken.store(false, Relaxed);
        self.shared.level.iter().for_each(|l| l.store(0, Relaxed));
    }

    fn open(&mut self, want: &str) -> Result<(), String> {
        self.close();
        self.tried = want.into();
        if want == rt_bricks::audio::NONE_DEVICE {
            return Err(t!("Aucune carte d'entrée choisie : voyez Configuration > Cartes son.").into());
        }
        let dev = find(want).ok_or_else(|| tf!("Entrée « {want} » introuvable : choisissez-en une autre dans Configuration > Cartes son."))?;
        let cfg = dev.default_input_config().map_err(|e| tf!("Config micro : {e}"))?;
        let (rate, ch, fmt) = (cfg.sample_rate().0, cfg.channels().max(1) as usize, cfg.sample_format());
        let feeder = Feeder::new(&self.shared, rate, ch);
        let sc: cpal::StreamConfig = cfg.into();
        let stream = match fmt {
            SampleFormat::F32 => build::<f32>(&dev, &sc, feeder),
            SampleFormat::F64 => build::<f64>(&dev, &sc, feeder),
            SampleFormat::I16 => build::<i16>(&dev, &sc, feeder),
            SampleFormat::U16 => build::<u16>(&dev, &sc, feeder),
            SampleFormat::I32 => build::<i32>(&dev, &sc, feeder),
            other => return Err(tf!("Format micro non supporté : {other:?}")),
        }
        .map_err(|e| tf!("Ouverture micro : {e}"))?;
        // Gardée d'abord : si le démarrage échoue, elle est arrêtée proprement.
        let started = stream.play().map_err(|e| tf!("Démarrage micro : {e}"));
        let capture = Capture::new(stream);
        started?;
        self.capture = Some(capture);
        (self.device, self.opened) = (want.to_string(), (dev.name().unwrap_or_default(), rate));
        self.heard = (self.shared.beat.load(Relaxed), Instant::now());
        let say = tf!("Micro prêt : « {want} » ({rate} Hz, {ch} ch, {fmt:?})");
        if say != self.said {
            log("DIRECT", &say);
            self.said = say;
        }
        Ok(())
    }
}

fn build<T: SizedSample>(dev: &cpal::Device, sc: &cpal::StreamConfig, mut feeder: Feeder) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    f32: FromSample<T>,
{
    let (shared, turn) = (feeder.shared.clone(), feeder.turn);
    let failed = move |e: cpal::StreamError| {
        if shared.turn.load(Relaxed) == turn {
            shared.broken.store(true, Relaxed);
            log("ERROR", &format!("Micro du direct : {e}"));
        }
    };
    dev.build_input_stream(sc, move |data: &[T], _: &_| feeder.push(data), failed, None)
}

/// Une capture ouverte : reçoit les blocs de la carte et envoie la voix.
struct Feeder {
    shared: Arc<Shared>,
    turn: u32,
    ch: usize,
    was_sending: bool,
    resampler: MicResampler,
}

impl Feeder {
    fn new(shared: &Arc<Shared>, rate: u32, ch: usize) -> Self {
        Feeder { shared: shared.clone(), turn: shared.turn.load(Relaxed), ch, was_sending: false, resampler: MicResampler::new(rate as f64, false) }
    }

    fn push<T: cpal::Sample>(&mut self, data: &[T])
    where
        f32: FromSample<T>,
    {
        let sh = &self.shared;
        if sh.turn.load(Relaxed) != self.turn || data.is_empty() {
            return;
        }
        sh.beat.fetch_add(1, Relaxed);
        let on = sh.sending.load(Acquire) || sh.tail.load(Relaxed) > 0;
        let stereo = sh.stereo.load(Relaxed);
        if on && !self.was_sending || stereo != self.resampler.stereo {
            self.resampler.stereo = stereo;
            self.resampler.reset();
        }
        self.was_sending = on;
        let kind = if stereo { LIVE_MIC_STEREO_AUDIO } else { LIVE_MIC_AUDIO };
        let mut peak = [0.0f32; 2];
        for f in data.chunks_exact(self.ch) {
            let l = f32::from_sample(f[0]);
            let r = if self.ch >= 2 { f32::from_sample(f[1]) } else { l };
            peak = [peak[0].max(l.abs()), peak[1].max(r.abs())];
            if on {
                self.resampler.push_frame(l, r, |frame| {
                    // `try_lock` : le fil de la carte son n'attend jamais.
                    let ending = !sh.sending.load(Acquire);
                    if ending && sh.tail.load(Relaxed) == 0 {
                        return;
                    }
                    if let Some(tx) = sh.tx.try_lock().ok().as_ref().and_then(|g| g.as_ref()) {
                        if tx.send(OutCmd::Mic(kind, frame.to_vec())).is_ok() {
                            sh.sent.fetch_add(1, Relaxed);
                        }
                        // Dernière trame : l'ordre de fermeture peut partir derrière elle.
                        let left = sh.tail.load(Relaxed);
                        if ending && left > 0 && sh.tail.compare_exchange(left, left - 1, Relaxed, Relaxed).is_ok() && left == 1 {
                            let _ = tx.send(OutCmd::VoiceEnd);
                        }
                    }
                });
            }
        }
        (0..2).for_each(|k| sh.level[k].store(peak[k].min(1.0).to_bits(), Relaxed));
    }
}

/// Rééchantillonneur linéaire continu (sans coupure entre callbacks CoreAudio) vers 48 kHz mono ou stéréo `i16`.
/// Ajoute un passe-bas doux uniquement lors d'une réduction de fréquence (> 48 kHz) pour éviter l'aliasing.
struct MicResampler {
    step: f64,
    phase: f64,
    prev: [f32; 2],
    has_prev: bool,
    lp_alpha: f32,
    lp_state: [f32; 2],
    stereo: bool,
    /// Crête récente de chaque canal, et part de chacun dans le mono.
    heard: [f32; 2],
    share: [f32; 2],
    out_bytes: Vec<u8>,
}

impl MicResampler {
    fn new(in_rate: f64, stereo: bool) -> Self {
        let step = (in_rate / MIC_RATE).max(0.01);
        let lp_alpha = if in_rate > MIC_RATE + 1.0 {
            // Filtre passe-bas 1er ordre ~18 kHz pour éviter le repliement en 88.2 / 96 kHz.
            let rc = 1.0 / (std::f64::consts::TAU * 18_000.0);
            let dt = 1.0 / in_rate;
            (dt / (rc + dt)) as f32
        } else {
            1.0
        };
        let frame_bytes = MIC_FRAME_SAMPLES * if stereo { 4 } else { 2 };
        Self {
            step,
            phase: 0.0,
            prev: [0.0; 2],
            has_prev: false,
            lp_alpha,
            lp_state: [0.0; 2],
            stereo,
            heard: [0.0; 2],
            share: [0.5; 2],
            out_bytes: Vec::with_capacity(frame_bytes),
        }
    }

    fn frame_bytes(&self) -> usize {
        MIC_FRAME_SAMPLES * if self.stereo { 4 } else { 2 }
    }

    fn reset(&mut self) {
        self.phase = 0.0;
        self.prev = [0.0; 2];
        self.has_prev = false;
        self.lp_state = [0.0; 2];
        self.out_bytes.clear();
    }

    #[inline]
    fn write_frame(&mut self, l: f32, r: f32, emit: &mut impl FnMut(&[u8])) {
        if self.stereo {
            let pl = (l.clamp(-1.0, 1.0) * 32767.0) as i16;
            let pr = (r.clamp(-1.0, 1.0) * 32767.0) as i16;
            self.out_bytes.extend_from_slice(&pl.to_le_bytes());
            self.out_bytes.extend_from_slice(&pr.to_le_bytes());
        } else {
            // Carte à deux entrées avec un seul micro branché : lui seul compte, à son plein niveau.
            for (h, v) in self.heard.iter_mut().zip([l, r]) {
                *h = v.abs().max(*h * 0.99998);
            }
            let alone = |k: usize| self.heard[k] > 0.001 && self.heard[1 - k] < self.heard[k] * 0.01;
            let want = if alone(0) { [1.0, 0.0] } else if alone(1) { [0.0, 1.0] } else { [0.5, 0.5] };
            for (s, w) in self.share.iter_mut().zip(want) {
                *s += (w - *s).clamp(-0.001, 0.001);
            }
            let m = (l * self.share[0] + r * self.share[1]).clamp(-1.0, 1.0);
            let pm = (m * 32767.0) as i16;
            self.out_bytes.extend_from_slice(&pm.to_le_bytes());
        }
        if self.out_bytes.len() >= self.frame_bytes() {
            emit(&self.out_bytes);
            self.out_bytes.clear();
        }
    }

    /// Pousse une trame `(gauche, droite)` normalisée (`-1.0..=1.0`). Appelle `emit` à chaque trame complète de 10 ms.
    #[inline]
    fn push_frame(&mut self, raw_l: f32, raw_r: f32, mut emit: impl FnMut(&[u8])) {
        let (l, r) = if self.lp_alpha < 1.0 {
            self.lp_state[0] += self.lp_alpha * (raw_l - self.lp_state[0]);
            self.lp_state[1] += self.lp_alpha * (raw_r - self.lp_state[1]);
            (self.lp_state[0], self.lp_state[1])
        } else {
            (raw_l, raw_r)
        };
        if !self.has_prev {
            self.prev = [l, r];
            self.has_prev = true;
            if self.phase == 0.0 {
                self.write_frame(l, r, &mut emit);
                self.phase += self.step;
            }
            return;
        }
        while self.phase <= 1.0 {
            let t = self.phase as f32;
            let ol = self.prev[0] + (l - self.prev[0]) * t;
            let or = self.prev[1] + (r - self.prev[1]) * t;
            self.write_frame(ol, or, &mut emit);
            self.phase += self.step;
        }
        self.phase -= 1.0;
        self.prev = [l, r];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn reechantillonnage_continu_exact() {
        for (in_rate, chunks) in [
            (44_100.0, vec![64usize, 127, 256, 513, 199]),
            (48_000.0, vec![480usize, 128, 512]),
            (96_000.0, vec![256usize, 512, 1024]),
        ] {
            let mut r = MicResampler::new(in_rate, false);
            let mut frames = 0usize;
            let mut out = Vec::<i16>::new();
            let mut idx = 0usize;
            let total = (in_rate * 2.0) as usize;
            let mut ci = 0usize;
            while idx < total {
                let n = chunks[ci % chunks.len()].min(total - idx);
                ci += 1;
                for _ in 0..n {
                    let s = ((idx as f64 * 440.0 * std::f64::consts::TAU) / in_rate).sin() as f32 * 0.5;
                    idx += 1;
                    r.push_frame(s, s, |bytes| {
                        assert_eq!(bytes.len(), MIC_FRAME_SAMPLES * 2);
                        frames += 1;
                        out.extend(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
                    });
                }
            }
            assert!(frames >= 190, "{in_rate}: {frames} frames");
            let body = &out[4800..];
            let secs = body.len() as f64 / MIC_RATE;
            let hz = body.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count() as f64 / secs;
            let max_jump = body.windows(2).map(|w| (w[1] as i32 - w[0] as i32).abs()).max().unwrap();
            assert!((hz - 440.0).abs() < 1.0, "{in_rate}: got {hz:.2} Hz");
            assert!(max_jump < 1200, "{in_rate}: jump {max_jump}");
        }
    }

    #[test]
    fn stereo_separation_exacte() {
        let in_rate = 44_100.0;
        let mut r = MicResampler::new(in_rate, true);
        let (mut left, mut right) = (Vec::<i16>::new(), Vec::<i16>::new());
        let total = (in_rate * 1.0) as usize;
        for idx in 0..total {
            let t = idx as f64 / in_rate;
            let l = (t * 440.0 * std::f64::consts::TAU).sin() as f32 * 0.5;
            let rr = (t * 880.0 * std::f64::consts::TAU).sin() as f32 * 0.5;
            r.push_frame(l, rr, |bytes| {
                assert_eq!(bytes.len(), MIC_FRAME_SAMPLES * 4);
                for c in bytes.chunks_exact(4) {
                    left.push(i16::from_le_bytes([c[0], c[1]]));
                    right.push(i16::from_le_bytes([c[2], c[3]]));
                }
            });
        }
        let hz = |s: &[i16]| s.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count() as f64 / (s.len() as f64 / MIC_RATE);
        assert!((hz(&left[2400..]) - 440.0).abs() < 1.5, "G: {}", hz(&left[2400..]));
        assert!((hz(&right[2400..]) - 880.0).abs() < 1.5, "D: {}", hz(&right[2400..]));
    }

    /// Le cas du 26/12 : d'anciennes captures tournent encore. La voix reçue doit durer ce qu'elle a duré.
    #[test]
    fn une_ancienne_capture_n_envoie_rien() {
        let mut mic = Mic::default();
        let (tx, rx) = channel();
        mic.send_to(Some(tx));
        let mut open: Vec<Feeder> = vec![];
        for turn in 1..=5 {
            mic.close();
            open.push(Feeder::new(&mic.shared, 48_000, 2));
            let stereo = turn % 2 == 0;
            mic.set_stereo(stereo);
            mic.talk(true);
            // Une seconde de voix, donnée à toutes les captures encore en vie.
            for _ in 0..100 {
                open.iter_mut().for_each(|f| f.push(&[0.25f32; 960]));
            }
            let (sent, _) = mic.talk(false).unwrap();
            // La fin de la voix part encore, puis plus rien.
            for _ in 0..30 {
                open.iter_mut().for_each(|f| f.push(&[0.25f32; 960]));
            }
            let mut got: Vec<_> = rx.try_iter().collect();
            assert!(matches!(got.pop(), Some(OutCmd::VoiceEnd)));
            assert_eq!((got.len(), sent), (100 + TAIL as usize, 1.0), "ouverture {turn}");
            for g in got {
                let OutCmd::Mic(kind, b) = g else { panic!() };
                assert_eq!((kind, b.len()), if stereo { (LIVE_MIC_STEREO_AUDIO, 1920) } else { (LIVE_MIC_AUDIO, 960) });
                assert!(b.chunks_exact(2).all(|c| i16::from_le_bytes([c[0], c[1]]) == 8191));
            }
        }
    }

    /// Liaison coupée en parlant : la suivante ne reçoit rien tant qu'on n'a pas repris le micro.
    #[test]
    fn rien_ne_part_a_la_reconnexion() {
        let mut mic = Mic::default();
        let (tx, _old) = channel();
        mic.send_to(Some(tx));
        let mut f = Feeder::new(&mic.shared, 48_000, 1);
        mic.talk(true);
        f.push(&[0.5f32; 4800]);
        mic.talk(false);
        mic.send_to(None);
        f.push(&[0.5f32; 4800]);
        let (tx, rx) = channel();
        mic.send_to(Some(tx));
        (0..30).for_each(|_| f.push(&[0.5f32; 480]));
        assert_eq!(rx.try_iter().count(), 0);
        mic.talk(true);
        f.push(&[0.5f32; 480]);
        assert_eq!(rx.try_iter().count(), 1);
    }

    /// Un seul micro sur une carte à deux entrées : pas de voix deux fois moins forte.
    #[test]
    fn micro_sur_une_seule_entree() {
        for (l, r, want) in [(0.5, 0.0, 0.5), (0.0, 0.5, 0.5), (0.5, 0.5, 0.5), (0.5, 0.25, 0.375)] {
            let (mut m, mut last) = (MicResampler::new(48_000.0, false), 0);
            (0..4800).for_each(|_| m.push_frame(l, r, |b| last = i16::from_le_bytes([b[958], b[959]])));
            assert!((last as f32 / 32767.0 - want).abs() < 0.002, "{l} {r} : {last}");
        }
    }

    /// Mono et stéréo se changent en parlant, sans trame mélangée ni voix perdue.
    #[test]
    fn mono_stereo_en_parlant() {
        let mut mic = Mic::default();
        let (tx, rx) = channel();
        mic.send_to(Some(tx));
        let mut f = Feeder::new(&mic.shared, 44_100, 1);
        mic.talk(true);
        for n in 0..400 {
            mic.set_stereo(n / 100 % 2 == 1);
            f.push(&[8192i16; 441]);
        }
        let got: Vec<_> = rx.try_iter().collect();
        assert!((395..=400).contains(&got.len()), "{}", got.len());
        assert!(got.iter().all(|g| matches!(g, OutCmd::Mic(k, b) if b.len() == if *k == LIVE_MIC_STEREO_AUDIO { 1920 } else { 960 })));
    }

    /// Vraie carte : rouvrir et parler plusieurs fois ne multiplie pas la voix.
    #[test]
    #[ignore]
    fn vraie_carte() {
        let mut mic = Mic::default();
        let (tx, rx) = channel();
        mic.send_to(Some(tx));
        let names: Vec<String> = cpal::default_host().input_devices().unwrap().filter_map(|d| d.name().ok()).collect();
        println!("{names:?}");
        for turn in 0..4 {
            let want = if turn % 2 == 0 { DEFAULT_MIC } else { names.first().map_or(DEFAULT_MIC, |n| n) };
            if let Err(e) = mic.need(want) {
                println!("{want} : {e}");
                continue;
            }
            std::thread::sleep(Duration::from_millis(500));
            mic.talk(true);
            std::thread::sleep(Duration::from_secs(2));
            let (sent, open) = mic.talk(false).unwrap();
            println!("{want} : {sent:.2} s envoyées pour {open:.2} s ({} trames)", rx.try_iter().count());
            assert!((sent - open).abs() < 0.15);
        }
    }
}
