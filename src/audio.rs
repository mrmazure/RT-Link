//! Le mélangeur du standard et les quatre cartes son.
//!
//! Un seul fil fait tout le son, toutes les 20 ms : il lit les entrées, traite chaque appel, écrit les sorties et envoie
//! à chaque auditeur ce qu'il doit entendre. Les cartes ne font que remplir ou vider leur tampon.

use crate::config::{AudioConfig, DEFAULT_DEVICE, NONE_DEVICE};
use crate::dsp::{db, Chain, DspConfig, Limiter, Resampler, FRAME};
use crate::i18n::raw;
use crate::media::{lock, Media};
use crate::model::LineState;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, SizedSample, Stream, StreamConfig};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_LINES: usize = 8;
type Frame = [f32; FRAME];

/// Niveau maximum depuis la dernière lecture.
#[derive(Default)]
pub struct Level(AtomicU32);

impl Level {
    fn see(&self, pcm: &[f32]) {
        let top = pcm.iter().fold(0f32, |m, v| m.max(v.abs()));
        // Les nombres positifs gardent leur ordre une fois lus comme des entiers.
        self.0.fetch_max(top.to_bits(), Relaxed);
    }
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Relaxed))
    }
}

#[derive(Default)]
struct Line {
    state: Option<LineState>,
    muted: bool,
    media: Option<Arc<Media>>,
    /// Appel d'essai : une voix fabriquée, sans réseau.
    fake: bool,
    chain: Option<Chain>,
    /// Pour ce que l'auditeur entend : plusieurs voix fortes ensemble dépassent.
    limit: Limiter,
    voice: Vec<f32>,
    phase: f32,
}

#[derive(Clone, Default)]
struct Setup {
    audio: AudioConfig,
    dsp: DspConfig,
}

/// Ce que partagent le mélangeur, les cartes et l'interface.
#[derive(Default)]
pub struct Bus {
    lines: Mutex<[Line; MAX_LINES]>,
    setup: Mutex<Setup>,
    pub on_air: Level,
    pub on_air_in: Level,
    pub off_air: Level,
    pub off_air_in: Level,
    pub callers: [Level; MAX_LINES],
    reduction: AtomicU32,
    /// Sonnerie d'essai jusqu'à cet instant.
    ring_until: Mutex<Option<Instant>>,
}

impl Bus {
    pub fn configure(&self, audio: &AudioConfig, dsp: &DspConfig) {
        *lock(&self.setup) = Setup { audio: audio.clone(), dsp: dsp.clone() };
    }

    pub fn set(&self, i: usize, state: LineState, muted: bool) {
        let mut l = lock(&self.lines);
        let Some(l) = l.get_mut(i) else { return };
        if state == LineState::Idle {
            *l = Line::default();
        }
        l.state = Some(state);
        l.muted = muted;
    }

    pub fn attach(&self, i: usize, media: Option<Arc<Media>>) {
        if let Some(l) = lock(&self.lines).get_mut(i) {
            l.fake = media.is_none();
            l.media = media;
            l.chain = None;
        }
    }

    pub fn press(&self, i: usize, key: char) {
        if let Some(m) = lock(&self.lines).get(i).and_then(|l| l.media.as_ref()) {
            m.press(key);
        }
    }

    pub fn test_ring(&self) {
        *lock(&self.ring_until) = Some(Instant::now() + Duration::from_secs(3));
    }

    /// Ce que le compresseur retire en ce moment, en dB.
    pub fn reduction(&self) -> f32 {
        f32::from_bits(self.reduction.load(Relaxed))
    }
}

// ---------------------------------------------------------------- mélangeur

#[derive(Default)]
struct Mixer {
    /// Paquets depuis le début de la tonalité d'attente.
    tone: u64,
    ring: f32,
    /// Sortie antenne, sortie hors antenne : plusieurs voix fortes ensemble ne doivent pas saturer.
    limits: [Limiter; 2],
}

impl Mixer {
    /// 20 ms : (retour antenne, micro) donnent (sortie antenne, sortie hors antenne).
    fn run(&mut self, bus: &Bus, mut feed: Frame, mut mic: Frame) -> (Frame, Frame) {
        let Setup { audio: a, dsp } = lock(&bus.setup).clone();
        feed.iter_mut().for_each(|v| *v *= a.on_air_in_gain);
        mic.iter_mut().for_each(|v| *v *= a.off_air_in_gain);
        bus.on_air_in.see(&feed);
        bus.off_air_in.see(&mic);

        let mut lines = lock(&bus.lines);
        let mut voices = [[0f32; FRAME]; MAX_LINES];
        let state = |l: &Line| l.state.unwrap_or(LineState::Idle);
        let mut reduction = 0f32;
        for (i, l) in lines.iter_mut().enumerate() {
            let st = state(l);
            if st == LineState::Idle || st == LineState::Ringing {
                continue;
            }
            let v = &mut voices[i];
            if let Some(m) = &l.media {
                lock(&m.jitter).pull(v);
            } else if l.fake && st.is_connected() {
                murmur(&mut l.phase, i, v);
            }
            bus.callers[i].see(v);
            // L'anti-retour apprend dès que l'appel est pris : il est prêt au passage à l'antenne.
            let chain = l.chain.get_or_insert_with(|| Chain::new(&dsp));
            chain.set(&dsp);
            l.voice.resize(FRAME, 0.0);
            if st == LineState::OffAir && !dsp.also_off_air {
                chain.learn(v, &l.voice);
            } else if st.is_connected() {
                chain.echo(v, &l.voice);
            }
            if st == LineState::OnAir || (st == LineState::OffAir && dsp.also_off_air) {
                chain.tone(v);
                reduction = reduction.max(chain.reduction);
            }
            if l.muted {
                v.fill(0.0);
            }
        }
        bus.reduction.store(reduction.to_bits(), Relaxed);

        let mut on_air = [0f32; FRAME];
        let mut off_air = [0f32; FRAME];
        let add = |to: &mut Frame, from: &Frame, k: f32| to.iter_mut().zip(from).for_each(|(t, f)| *t += f * k);
        for (l, v) in lines.iter().zip(&voices) {
            match state(l) {
                LineState::OnAir => add(&mut on_air, v, a.on_air_out_gain),
                // La tonalité de l'opérateur s'entend pendant la numérotation.
                LineState::OffAir | LineState::Dialing => add(&mut off_air, v, a.off_air_out_gain),
                _ => {}
            }
        }
        let states: [LineState; MAX_LINES] = std::array::from_fn(|i| state(&lines[i]));
        for i in 0..MAX_LINES {
            let mut to = [0f32; FRAME];
            match states[i] {
                LineState::OnAir | LineState::OffAir => {
                    add(&mut to, if states[i] == LineState::OnAir { &feed } else { &mic }, 1.0);
                    for k in (0..MAX_LINES).filter(|k| *k != i && states[*k] == states[i]) {
                        add(&mut to, &voices[k], 1.0);
                    }
                }
                LineState::Hold => add(&mut to, &feed, a.hold_feed_gain),
                LineState::Dialing => {}
                _ => continue,
            }
            let l = &mut lines[i];
            to.iter_mut().for_each(|v| *v = l.limit.run(*v));
            if let Some(m) = &l.media {
                m.send(&mut to);
            }
            l.voice.clear();
            l.voice.extend_from_slice(&to);
        }
        // Appels sortants sans tonalité de l'opérateur : la nôtre, 1,5 s toutes les 5 s.
        let waits = lines.iter().any(|l| state(l) == LineState::Dialing && l.media.as_ref().is_none_or(|m| m.received.load(Relaxed) == 0));
        drop(lines);
        if waits && self.tone % 250 < 75 {
            for (i, v) in off_air.iter_mut().enumerate() {
                *v += 0.08 * a.off_air_out_gain * ((self.tone % 250 * FRAME as u64 + i as u64) as f32 * 440.0 / 8000.0 * std::f32::consts::TAU).sin();
            }
        }
        self.tone = if waits { self.tone + 1 } else { 0 };
        let trial = lock(&bus.ring_until).is_some_and(|t| t > Instant::now());
        if trial || (a.ringtone_enabled && states.contains(&LineState::Ringing)) {
            self.bell(&mut off_air, a.ringtone_volume);
        } else {
            self.ring = 0.0;
        }
        for (m, limit) in [&mut on_air, &mut off_air].into_iter().zip(&mut self.limits) {
            m.iter_mut().for_each(|v| *v = limit.run(*v));
        }
        bus.on_air.see(&on_air);
        bus.off_air.see(&off_air);
        (on_air, off_air)
    }

    /// Deux notes qui alternent, puis un silence.
    fn bell(&mut self, out: &mut Frame, vol: f32) {
        for v in out.iter_mut() {
            let t = self.ring % 2.4;
            self.ring += 1.0 / 8000.0;
            if t < 1.0 {
                let (k, at) = ((t / 0.125) as u32, t % 0.125);
                let f = if k % 2 == 0 { 880.0 } else { 1108.7 };
                let env = (at * 200.0).min(1.0) * (-at * 9.0).exp();
                let w = std::f32::consts::TAU * f * at;
                *v += vol * env * (0.8 * w.sin() + 0.25 * (2.0 * w).sin());
            }
        }
    }
}

/// Une « voix » d'essai, différente pour chaque ligne.
fn murmur(phase: &mut f32, line: usize, out: &mut Frame) {
    for v in out.iter_mut() {
        *phase += 1.0 / 8000.0;
        let t = *phase;
        let f = 130.0 + 22.0 * line as f32 + 14.0 * (t * 2.1).sin();
        let syl = ((t * 7.3).sin() * (t * 1.7 + line as f32).sin()).max(0.0);
        let w = std::f32::consts::TAU * f * t;
        *v = syl * 0.22 * (w.sin() + 0.6 * (2.0 * w).sin() + 0.45 * (5.0 * w).sin() + 0.25 * (9.0 * w).sin());
    }
}

// ---------------------------------------------------------------- cartes son

/// Tampon entre une carte et le mélangeur.
#[derive(Clone, Default)]
struct Pipe(Arc<Mutex<VecDeque<f32>>>);

impl Pipe {
    fn push(&self, v: impl Iterator<Item = f32>, keep: usize) {
        let mut q = lock(&self.0);
        q.extend(v);
        let over = q.len().saturating_sub(keep);
        q.drain(..over);
    }
}

pub enum Ask {
    Devices(Box<AudioConfig>),
    List,
    Stop,
}

#[derive(Clone, Default)]
pub struct Status {
    /// La carte (sortie antenne, retour, sortie hors antenne, micro) et ce qui ne va pas, à montrer avec `i18n::show`.
    pub errors: Vec<(usize, String)>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub listed: bool,
}

pub struct Audio {
    pub bus: Arc<Bus>,
    pub status: Arc<Mutex<Status>>,
    ask: Sender<Ask>,
    ended: Option<std::thread::JoinHandle<()>>,
}

impl Audio {
    pub fn start(audio: &AudioConfig, dsp: &DspConfig, wake: impl Fn() + Send + 'static) -> Self {
        let bus = Arc::new(Bus::default());
        bus.configure(audio, dsp);
        let status: Arc<Mutex<Status>> = Arc::default();
        let (ask, rx) = channel();
        let (b, s, cfg) = (bus.clone(), status.clone(), audio.clone());
        let ended = std::thread::Builder::new().name("cartes-son".into()).spawn(move || cards(b, s, cfg, rx, wake)).ok();
        Self { bus, status, ask, ended }
    }
    pub fn ask(&self, a: Ask) {
        let _ = self.ask.send(a);
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.ask(Ask::Stop);
        if let Some(t) = self.ended.take() {
            let _ = t.join();
        }
    }
}

/// Sur Mac, `cpal` laisse tourner une carte après sa fermeture : elle est arrêtée d'abord, sinon chaque réouverture
/// ajoute une copie du son.
struct Live(Stream);

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.0.pause();
    }
}

/// Une carte ouverte, à rouvrir quand `lost` passe à vrai.
struct Card {
    _stream: Option<Live>,
    opened: Instant,
    lost: Arc<AtomicBool>,
    /// Elle n'est plus là du tout.
    unplugged: Arc<AtomicBool>,
    error: Option<String>,
}

fn cards(bus: Arc<Bus>, status: Arc<Mutex<Status>>, mut cfg: AudioConfig, rx: Receiver<Ask>, wake: impl Fn()) {
    let host = cpal::default_host();
    let pipes: [Pipe; 4] = Default::default();
    // Le mélangeur lit les deux entrées à la fréquence de leur carte.
    let rates: Arc<[AtomicU32; 2]> = Arc::new([AtomicU32::new(48_000), AtomicU32::new(48_000)]);
    let stop = Arc::new(AtomicBool::new(false));
    let mixer = {
        let (bus, pipes, rates, stop) = (bus, pipes.clone(), rates.clone(), stop.clone());
        std::thread::Builder::new().name("melangeur".into()).spawn(move || mix_loop(&bus, &pipes, &rates, &stop))
    };
    // Sans hors antenne, le micro du standard ne sert pas : il reste fermé.
    let pick = |c: &AudioConfig, i: usize| if i == 3 && !c.off_air_enabled { NONE_DEVICE.into() } else { [&c.on_air_out, &c.on_air_in, &c.off_air_out, &c.off_air_in][i].clone() };
    let open = |c: &AudioConfig, i: usize| open_card(&host, &pick(c, i), i, &pipes[i], &rates);
    let mut open_now: [Card; 4] = std::array::from_fn(|i| open(&cfg, i));
    let report = |open_now: &[Card; 4]| {
        lock(&status).errors = open_now.iter().enumerate().filter_map(|(i, c)| Some((i, c.error.clone()?))).collect();
        wake();
    };
    report(&open_now);
    let mut retry = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(Ask::Devices(new)) => {
                for i in 0..4 {
                    if pick(&cfg, i) != pick(&new, i) {
                        // L'ancienne d'abord : certaines cartes ne s'ouvrent qu'une fois.
                        open_now[i]._stream = None;
                        open_now[i] = open(&new, i);
                    }
                }
                cfg = *new;
                report(&open_now);
            }
            Ok(Ask::List) => {
                let names = |it: Result<Vec<Device>, String>| {
                    let mut v: Vec<String> = it.unwrap_or_default().iter().filter_map(|d| d.name().ok()).collect();
                    v.sort();
                    v.dedup();
                    v
                };
                let outs = names(host.output_devices().map(|d| d.collect()).map_err(|e| e.to_string()));
                let ins = names(host.input_devices().map(|d| d.collect()).map_err(|e| e.to_string()));
                let mut s = lock(&status);
                (s.inputs, s.outputs, s.listed) = (ins, outs, true);
                drop(s);
                wake();
            }
            Ok(Ask::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let mut changed = false;
        for (i, c) in open_now.iter_mut().enumerate() {
            if c.lost.swap(false, Relaxed) {
                c._stream = None;
                // Un incident arrête la carte sans qu'elle soit partie : elle se rouvre aussitôt, sauf si elle vient de le faire.
                if !c.unplugged.swap(false, Relaxed) && c.opened.elapsed() > Duration::from_secs(3) {
                    *c = open(&cfg, i);
                    changed |= c.error.is_some();
                    continue;
                }
                c.error = Some(k!("carte débranchée").into());
                changed = true;
                retry = Instant::now();
            }
            if c.error.is_some() && retry.elapsed() > Duration::from_secs(3) {
                let new = open(&cfg, i);
                changed |= new.error != c.error;
                *c = new;
            }
        }
        if retry.elapsed() > Duration::from_secs(3) {
            retry = Instant::now();
        }
        if changed {
            report(&open_now);
        }
    }
    stop.store(true, Relaxed);
    if let Ok(m) = mixer {
        let _ = m.join();
    }
}

fn mix_loop(bus: &Bus, pipes: &[Pipe; 4], rates: &[AtomicU32; 2], stop: &AtomicBool) {
    const STEP: Duration = Duration::from_millis(20);
    let mut mixer = Mixer::default();
    let mut ins: [(u32, Resampler); 2] = std::array::from_fn(|_| (48_000, Resampler::new(48_000, 8_000, 25.0)));
    let mut next = Instant::now() + STEP;
    while !stop.load(Relaxed) {
        let mut read = |k: usize| {
            let rate = rates[k].load(Relaxed);
            if ins[k].0 != rate {
                ins[k] = (rate, Resampler::new(rate, 8_000, 25.0));
            }
            let mut f = [0f32; FRAME];
            ins[k].1.read(&mut lock(&pipes[2 * k + 1].0), &mut f);
            f
        };
        let (feed, mic) = (read(0), read(1));
        let (on, off) = mixer.run(bus, feed, mic);
        pipes[0].push(on.into_iter(), 4_000);
        pipes[2].push(off.into_iter(), 4_000);
        let now = Instant::now();
        if now < next {
            std::thread::sleep(next - now);
        }
        // Après une veille de l'ordinateur, on repart de maintenant au lieu de tout rattraper.
        next = if next + 10 * STEP < Instant::now() { Instant::now() + STEP } else { next + STEP };
    }
}

fn open_card(host: &cpal::Host, name: &str, i: usize, pipe: &Pipe, rates: &[AtomicU32; 2]) -> Card {
    let (lost, unplugged) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let flags = || (lost.clone(), unplugged.clone());
    let out = i % 2 == 0;
    let made = if name == NONE_DEVICE {
        Ok(None)
    } else {
        let found = if name == DEFAULT_DEVICE {
            if out { host.default_output_device() } else { host.default_input_device() }
        } else if out {
            host.output_devices().ok().and_then(|mut d| d.find(|d| d.name().is_ok_and(|n| n == name)))
        } else {
            host.input_devices().ok().and_then(|mut d| d.find(|d| d.name().is_ok_and(|n| n == name)))
        };
        match found {
            None if name == DEFAULT_DEVICE => Err(k!("aucune carte son").to_string()),
            None => Err(raw(k!("« {} » introuvable"), name)),
            Some(d) if out => open_out(&d, pipe.clone(), flags()).map(Some),
            Some(d) => open_in(&d, pipe.clone(), flags()).map(|(s, rate)| {
                rates[i / 2].store(rate, Relaxed);
                Some(s)
            }),
        }
    };
    match made {
        Ok(s) => Card { _stream: s.map(Live), opened: Instant::now(), lost, unplugged, error: None },
        Err(e) => Card { _stream: None, opened: Instant::now(), lost, unplugged, error: Some(e) },
    }
}

/// Carte à rouvrir, carte débranchée.
type Flags = (Arc<AtomicBool>, Arc<AtomicBool>);

/// Sous Windows et Linux, `cpal` ne fait plus passer aucun son après n'importe quelle erreur. Sur Mac, il continue.
fn flag((lost, unplugged): Flags) -> impl FnMut(cpal::StreamError) + Send + 'static {
    move |e| {
        let gone = matches!(e, cpal::StreamError::DeviceNotAvailable);
        // Linux ne fait pas la différence.
        unplugged.fetch_or(gone && !cfg!(target_os = "linux"), Relaxed);
        lost.fetch_or(gone || !cfg!(target_os = "macos"), Relaxed);
    }
}

macro_rules! by_format {
    ($format:expr, $f:ident($($a:expr),*)) => {
        match $format {
            SampleFormat::F32 => $f::<f32>($($a),*),
            SampleFormat::I16 => $f::<i16>($($a),*),
            SampleFormat::U16 => $f::<u16>($($a),*),
            SampleFormat::I32 => $f::<i32>($($a),*),
            f => return Err(raw(k!("format {} non géré"), f)),
        }
    };
}

fn open_out(d: &Device, pipe: Pipe, lost: Flags) -> Result<Stream, String> {
    fn build<T: SizedSample + cpal::FromSample<f32>>(d: &Device, c: &StreamConfig, pipe: Pipe, lost: Flags) -> Result<Stream, cpal::BuildStreamError> {
        let ch = c.channels as usize;
        let mut r = Resampler::new(8_000, c.sample_rate.0, 45.0);
        let mut mono = vec![];
        d.build_output_stream(
            c,
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                mono.resize(out.len() / ch, 0.0);
                r.read(&mut lock(&pipe.0), &mut mono);
                for (f, v) in out.chunks_mut(ch).zip(&mono) {
                    for (k, s) in f.iter_mut().enumerate() {
                        // Carte à plus de deux sorties : la première paire seulement.
                        *s = T::from_sample(if k < 2 { *v } else { 0.0 });
                    }
                }
            },
            flag(lost),
            None,
        )
    }
    let c = d.default_output_config().map_err(|e| e.to_string())?;
    let (format, c) = (c.sample_format(), c.config());
    let s = by_format!(format, build(d, &c, pipe, lost)).map_err(|e| e.to_string())?;
    s.play().map_err(|e| e.to_string())?;
    Ok(s)
}

fn open_in(d: &Device, pipe: Pipe, lost: Flags) -> Result<(Stream, u32), String> {
    fn build<T: SizedSample>(d: &Device, c: &StreamConfig, pipe: Pipe, lost: Flags) -> Result<Stream, cpal::BuildStreamError>
    where
        f32: cpal::FromSample<T>,
    {
        let (ch, keep) = (c.channels as usize, c.sample_rate.0 as usize / 2);
        d.build_input_stream(
            c,
            move |b: &[T], _: &cpal::InputCallbackInfo| {
                let n = ch.min(2);
                pipe.push(b.chunks_exact(ch).map(|f| f[..n].iter().map(|s| <f32 as cpal::FromSample<T>>::from_sample_(*s)).sum::<f32>() / n as f32), keep);
            },
            flag(lost),
            None,
        )
    }
    let c = d.default_input_config().map_err(|e| e.to_string())?;
    let (format, c) = (c.sample_format(), c.config());
    let s = by_format!(format, build(d, &c, pipe, lost)).map_err(|e| e.to_string())?;
    s.play().map_err(|e| e.to_string())?;
    Ok((s, c.sample_rate.0))
}

/// Gain en dB d'un réglage gardé en amplitude.
pub fn gain_db(v: f32) -> f32 {
    crate::dsp::to_db(v).max(-40.0)
}
pub fn from_gain_db(v: f32) -> f32 {
    if v <= -40.0 { 0.0 } else { db(v) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    fn top(f: &[f32]) -> f32 {
        f.iter().fold(0f32, |m, v| m.max(v.abs()))
    }

    /// Une ligne reliée à un faux auditeur : ce qu'il dit, ce qu'il entend.
    fn caller(bus: &Bus, i: usize, st: LineState) -> Arc<Media> {
        let (a, b) = (Media::new(43_000).unwrap(), Media::new(43_000).unwrap());
        a.set_remote(SocketAddr::from(([127, 0, 0, 1], b.port)));
        b.set_remote(SocketAddr::from(([127, 0, 0, 1], a.port)));
        bus.attach(i, Some(a));
        bus.set(i, st, false);
        b
    }

    #[test]
    fn chacun_entend_ce_qu_il_doit() {
        let bus = Bus::default();
        let dsp = DspConfig { echo_on: false, eq_on: false, comp_on: false, ..Default::default() };
        bus.configure(&AudioConfig::default(), &dsp);
        let air = caller(&bus, 0, LineState::OnAir);
        let off = caller(&bus, 1, LineState::OffAir);
        let hold = caller(&bus, 2, LineState::Hold);
        let ring = caller(&bus, 3, LineState::Ringing);
        let mut m = Mixer::default();
        let mut run = |feed: f32, mic: f32, says: [f32; 4]| {
            let mut last = ([0.0; FRAME], [0.0; FRAME]);
            let mut heard = [0f32; 4];
            for _ in 0..30 {
                for (c, s) in [&air, &off, &hold, &ring].iter().zip(says) {
                    c.send(&mut [s; FRAME]);
                }
                std::thread::sleep(Duration::from_millis(2));
                last = m.run(&bus, [feed; FRAME], [mic; FRAME]);
                std::thread::sleep(Duration::from_millis(2));
                for (c, h) in [&air, &off, &hold, &ring].iter().zip(&mut heard) {
                    let mut f = [0.0; FRAME];
                    lock(&c.jitter).pull(&mut f);
                    *h = f[0];
                }
            }
            (top(&last.0), top(&last.1), heard)
        };
        let near = |a: f32, b: f32| (a - b).abs() < 0.03;
        let (on, offa, heard) = run(0.4, 0.2, [0.1, 0.3, 0.5, 0.0]);
        assert!(near(on, 0.1), "l'antenne ne reçoit que la ligne à l'antenne : {on}");
        // La sonnerie s'ajoute à la voix hors antenne.
        assert!(offa >= 0.27, "{offa}");
        assert!(near(heard[0], 0.4) && near(heard[1], 0.2) && near(heard[2], 0.3), "{heard:?}");
        assert_eq!(heard[3], 0.0, "rien n'est envoyé tant que ça sonne");
        // Deux auditeurs à l'antenne s'entendent l'un l'autre, mais pas eux-mêmes.
        bus.set(1, LineState::OnAir, false);
        let (on, _, heard) = run(0.0, 0.0, [0.1, 0.3, 0.0, 0.0]);
        assert!(near(on, 0.4) && near(heard[0], 0.3) && near(heard[1], 0.1), "{on} {heard:?}");
        bus.set(1, LineState::OnAir, true);
        let (on, _, heard) = run(0.0, 0.0, [0.1, 0.3, 0.0, 0.0]);
        assert!(near(on, 0.1) && near(heard[0], 0.0), "muet : {on} {heard:?}");
        // Hors antenne ensemble : ils s'entendent, sans passer à l'antenne.
        bus.set(0, LineState::OffAir, false);
        bus.set(1, LineState::OffAir, false);
        let (on, _, heard) = run(0.0, 0.0, [0.1, 0.3, 0.5, 0.0]);
        assert!(near(on, 0.0) && near(heard[0], 0.3) && near(heard[1], 0.1) && near(heard[2], 0.0), "{on} {heard:?}");
        // L'un à l'antenne, l'autre non : chacun reste de son côté.
        bus.set(0, LineState::OnAir, false);
        let (_, _, heard) = run(0.0, 0.0, [0.1, 0.3, 0.5, 0.0]);
        assert!(near(heard[0], 0.0) && near(heard[1], 0.0) && near(heard[2], 0.0), "{heard:?}");
        // En attente : personne n'entend personne, et le standard non plus.
        bus.set(3, LineState::Idle, false);
        bus.set(0, LineState::Hold, false);
        bus.set(1, LineState::Hold, false);
        let (on, off, heard) = run(0.0, 0.0, [0.1, 0.3, 0.5, 0.0]);
        assert!(near(on, 0.0) && near(off, 0.0) && heard.iter().all(|h| near(*h, 0.0)), "{on} {off} {heard:?}");
    }

    /// Quatre voix fortes ensemble : le son baisse, il ne sature pas.
    #[test]
    fn plusieurs_voix_fortes_ne_saturent_pas() {
        let bus = Bus::default();
        bus.configure(&AudioConfig { on_air_in_gain: 4.0, ..Default::default() }, &DspConfig { echo_on: false, eq_on: false, comp_on: false, ..Default::default() });
        let who: Vec<_> = (0..4).map(|i| caller(&bus, i, LineState::OnAir)).collect();
        let mut m = Mixer::default();
        let (mut air, mut heard) = (vec![], vec![]);
        let wave = |k: usize, f: f32| -> Frame { std::array::from_fn(|i| 0.6 * ((k * FRAME + i) as f32 * f / 8000.0 * std::f32::consts::TAU).sin()) };
        for k in 0..80 {
            for (c, f) in who.iter().zip([400.0, 650.0, 1000.0, 1450.0]) {
                c.send(&mut wave(k, f));
            }
            std::thread::sleep(Duration::from_millis(2));
            let out = m.run(&bus, wave(k, 300.0), [0.0; FRAME]).0;
            std::thread::sleep(Duration::from_millis(2));
            let mut f = [0.0; FRAME];
            lock(&who[0].jitter).pull(&mut f);
            if k >= 30 {
                air.extend(out);
                heard.extend(f);
            }
        }
        for v in [&air, &heard] {
            // Écrêté, il resterait collé au maximum un quart du temps.
            let stuck = v.iter().filter(|x| x.abs() > 0.88).count() as f32 / v.len() as f32;
            assert!(top(v) < 0.92 && top(v) > 0.6 && stuck < 0.08, "crête {}, collé {stuck}", top(v));
        }
    }

    /// Un auditeur dont le téléphone renvoie notre son 180 ms plus tard, à travers le vrai codage.
    #[test]
    fn retour_dans_une_vraie_ligne() {
        let bus = Bus::default();
        let mut dsp = DspConfig { eq_on: false, comp_on: false, ..Default::default() };
        let mut level = |on: bool| {
            dsp.echo_on = on;
            bus.configure(&AudioConfig::default(), &dsp);
            let who = caller(&bus, 0, LineState::OnAir);
            let mut m = Mixer::default();
            let mut late: VecDeque<Frame> = std::iter::repeat_n([0.0; FRAME], 6).collect();
            let mut phase = 0.0;
            let mut sum = 0f32;
            for k in 0..500 {
                let mut feed = [0.0; FRAME];
                murmur(&mut phase, 1, &mut feed);
                let out = m.run(&bus, feed, [0.0; FRAME]).0;
                std::thread::sleep(Duration::from_millis(1));
                let mut got = [0.0; FRAME];
                lock(&who.jitter).pull(&mut got);
                late.push_back(got.map(|v| v * 0.4));
                who.send(&mut late.pop_front().unwrap());
                std::thread::sleep(Duration::from_millis(1));
                if k >= 350 {
                    sum += out.iter().map(|v| v * v).sum::<f32>();
                }
            }
            crate::dsp::to_db(sum.sqrt())
        };
        let (without, with) = (level(false), level(true));
        println!("retour à l'antenne : {without:.1} dB sans traitement, {with:.1} dB avec");
        assert!(without - with > 15.0);
    }

    /// À lancer à la main : temps de calcul de huit auditeurs à l'antenne.
    #[test]
    #[ignore]
    fn mesure_de_charge() {
        let bus = Bus::default();
        bus.configure(&AudioConfig::default(), &DspConfig::default());
        for i in 0..MAX_LINES {
            bus.attach(i, None);
            bus.set(i, LineState::OnAir, false);
        }
        let mut m = Mixer::default();
        let t = Instant::now();
        for _ in 0..500 {
            m.run(&bus, [0.2; FRAME], [0.0; FRAME]);
        }
        println!("8 lignes : {:.2} ms de calcul toutes les 20 ms", t.elapsed().as_secs_f64() * 2.0);
    }

    /// À lancer à la main : ouvre pour de vrai les sorties, en silence.
    #[test]
    #[ignore]
    fn vraies_sorties_en_silence() {
        let none = NONE_DEVICE.to_string();
        let cfg = AudioConfig { on_air_in: none.clone(), off_air_in: none, ringtone_enabled: false, ..Default::default() };
        let a = Audio::start(&cfg, &DspConfig::default(), || {});
        a.ask(Ask::List);
        std::thread::sleep(Duration::from_millis(1500));
        let s = lock(&a.status).clone();
        println!("{} sorties, {} entrées, erreurs : {:?}", s.outputs.len(), s.inputs.len(), s.errors);
        assert!(s.errors.is_empty() && s.listed);
    }

    /// Le retour appris hors antenne est déjà retiré à la première seconde d'antenne.
    #[test]
    fn retour_appris_hors_antenne() {
        let bus = Bus::default();
        bus.configure(&AudioConfig::default(), &DspConfig { eq_on: false, comp_on: false, ..Default::default() });
        let who = caller(&bus, 0, LineState::OffAir);
        let mut m = Mixer::default();
        let mut late: VecDeque<Frame> = std::iter::repeat_n([0.0; FRAME], 6).collect();
        let (mut phase, mut came, mut left) = (0.0, 0f32, 0f32);
        for k in 0..500 {
            if k == 400 {
                bus.set(0, LineState::OnAir, false);
            }
            let mut talk = [0.0; FRAME];
            murmur(&mut phase, 1, &mut talk);
            let out = m.run(&bus, talk, talk).0;
            std::thread::sleep(Duration::from_millis(1));
            let mut got = [0.0; FRAME];
            lock(&who.jitter).pull(&mut got);
            late.push_back(got.map(|v| v * 0.4));
            let mut back = late.pop_front().unwrap();
            if k >= 400 && k < 450 {
                came += back.iter().map(|v| v * v).sum::<f32>();
                left += out.iter().map(|v| v * v).sum::<f32>();
            }
            who.send(&mut back);
            std::thread::sleep(Duration::from_millis(1));
        }
        let less = 10.0 * (came / left.max(1e-9)).log10();
        println!("première seconde d'antenne : retour baissé de {less:.1} dB");
        assert!(less > 15.0, "{less:.1} dB");
    }
}
