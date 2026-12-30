//! Retour casque du Direct : le son reçu de RT One, joué sans trou et avec le moins de retard possible.
//!
//! Même principe que la voix dans RT One : une petite réserve absorbe les irrégularités du réseau, et la lecture
//! accélère ou ralentit d'un rien pour la tenir. Un trou l'agrandit ; un réseau redevenu calme la réduit.

use rodio::Source;
use rt_bricks::audio::VuFeed;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Fréquence de lecture, et échantillons lus d'un coup (2 ms).
const RATE: u32 = 48_000;
const BLOCK: usize = 96;
/// Réserve (ms) : au départ, la plus petite, la plus grande, et ce qu'un trou ajoute.
const START: usize = 40;
const LEAST: usize = 30;
const MOST: usize = 200;
const MORE: usize = 15;
/// Avance tolérée au-dessus de la réserve (ms) ; au-delà, le retard est rattrapé d'un coup, en fondu.
const SLACK: usize = 80;
/// Sans trou pendant ce temps (s), la réserve peut baisser.
const CALM: u32 = 30;

struct Buf {
    q: VecDeque<f32>,
    /// Fréquence du son reçu.
    rate: u32,
    reserve: usize,
    filling: bool,
    /// Remplissage moyen, qui règle la vitesse.
    mean: f64,
    a: f32,
    b: f32,
    at: f64,
    /// Volume de reprise après un trou.
    rise: f32,
    /// Plus petit remplissage (ms) depuis `calm` échantillons joués.
    low: usize,
    calm: u32,
    holes: u32,
}

impl Default for Buf {
    fn default() -> Self {
        Buf { q: VecDeque::new(), rate: RATE, reserve: START, filling: true, mean: 0.0, a: 0.0, b: 0.0, at: 0.0, rise: 0.0, low: MOST, calm: 0, holes: 0 }
    }
}

impl Buf {
    fn ms(&self, n: usize) -> usize {
        n * self.rate as usize / 1000
    }

    /// Trop d'avance (le réseau a tout rendu d'un coup) : on saute, en fondu pour ne pas cliquer.
    fn trim(&mut self) {
        let (keep, fade) = (self.ms(self.reserve), self.ms(5));
        if self.q.len() <= keep + self.ms(SLACK) || keep <= fade {
            return;
        }
        let skip = self.q.len() - keep;
        for i in 0..fade {
            let t = i as f32 / fade as f32;
            self.q[skip + i] = self.q[i] * (1.0 - t) + self.q[skip + i] * t;
        }
        self.q.drain(..skip);
        self.mean = keep as f64;
    }

    fn read(&mut self, out: &mut [f32]) {
        let want = self.ms(self.reserve);
        if self.filling && self.q.len() >= want {
            (self.filling, self.rise, self.mean) = (false, 0.0, self.q.len() as f64);
        }
        self.mean += (self.q.len() as f64 - self.mean) * 0.01;
        let drift = if self.filling { 0.0 } else { (self.mean / want as f64 - 1.0).clamp(-1.0, 1.0) * 0.01 };
        let step = self.rate as f64 / RATE as f64 * (1.0 + drift);
        for o in out.iter_mut() {
            self.at += step;
            while self.at >= 1.0 {
                self.at -= 1.0;
                self.a = self.b;
                self.b = match if self.filling { None } else { self.q.pop_front() } {
                    Some(s) => {
                        self.rise = (self.rise + 1.0 / 96.0).min(1.0);
                        s * self.rise
                    }
                    None => {
                        if !self.filling {
                            self.filling = true;
                            self.holes += 1;
                            self.reserve = (self.reserve + MORE).min(MOST);
                            (self.low, self.calm) = (MOST, 0);
                        }
                        self.b * 0.98
                    }
                };
            }
            *o = self.a + (self.b - self.a) * self.at as f32;
        }
        if self.filling {
            return;
        }
        self.low = self.low.min(self.q.len() * 1000 / self.rate as usize);
        self.calm += out.len() as u32;
        if self.calm >= CALM * RATE {
            if self.low >= 15 {
                self.reserve = self.reserve.saturating_sub(5).max(LEAST);
            }
            (self.low, self.calm) = (MOST, 0);
        }
    }
}

/// Partagé entre le réseau, qui remplit, et la carte son, qui lit. Le nombre avance tant qu'elle lit.
#[derive(Clone, Default)]
pub struct Monitor(Arc<Mutex<Buf>>, Arc<AtomicU32>, Arc<AtomicU32>);

impl Monitor {
    fn push(&self, rate: u32, pcm: impl Iterator<Item = i16>) {
        // Décodé avant de prendre le verrou : la carte son l'attend, elle, en plein temps réel.
        let pcm: Vec<f32> = pcm.map(|s| s as f32 / 32768.0).collect();
        let mut b = self.buf();
        if b.rate != rate {
            *b = Buf { rate, reserve: b.reserve, holes: b.holes, ..Default::default() };
        }
        b.q.extend(pcm);
        b.trim();
        self.note(&b);
    }

    fn buf(&self) -> std::sync::MutexGuard<'_, Buf> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ce qui attend, pour l'écran : il le lit à chaque image, sans prendre le verrou.
    fn note(&self, b: &Buf) {
        self.2.store((b.q.len() as f64 * 1e5 / b.rate as f64) as u32, Ordering::Relaxed);
    }

    /// Paquet d'un RT One à jour (`back_sound.rs`).
    pub fn packet(&self, p: &[u8]) {
        if p.len() < 10 {
            return;
        }
        let rate = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
        let n = u16::from_le_bytes([p[4], p[5]]) as usize;
        if !(8_000..=RATE).contains(&rate) || p.len() < 10 + n.div_ceil(2) {
            return;
        }
        let level = i16::from_le_bytes([p[6], p[7]]) as i32;
        let pcm = crate::live::adpcm(level, p[8] as i32, &p[10..]);
        self.push(rate, pcm.take(n));
    }

    /// Retour d'un RT One plus ancien : 24 kHz, avec parfois un échantillon de trop en fin de paquet.
    pub fn old_24k(&self, p: &[u8]) {
        if p.len() < 4 {
            return;
        }
        let first = i16::from_le_bytes([p[0], p[1]]);
        let n = (p.len() - 4) * 2;
        let pcm = std::iter::once(first).chain(crate::live::adpcm(first as i32, p[2] as i32, &p[4..]));
        self.push(24_000, pcm.take(if n % 10 == 0 { n } else { n + 1 }));
    }

    pub fn raw_48k(&self, p: &[u8]) {
        self.push(RATE, p.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])));
    }

    /// Change à chaque lecture de la carte son.
    pub fn beat(&self) -> u32 {
        self.1.load(Ordering::Relaxed)
    }

    pub fn waiting_ms(&self) -> f64 {
        self.2.load(Ordering::Relaxed) as f64 / 100.0
    }

    /// Liaison fermée. Rend le nombre de trous et la réserve atteinte (ms).
    pub fn clear(&self) -> (u32, usize) {
        let b = std::mem::take(&mut *self.buf());
        self.2.store(0, Ordering::Relaxed);
        (b.holes, b.reserve)
    }

    pub fn source(&self, muted: Arc<AtomicBool>, feed: VuFeed) -> MonitorSource {
        MonitorSource { from: self.clone(), muted, feed, block: [0.0; BLOCK], at: BLOCK }
    }
}

/// Source `rodio`, jamais terminée.
pub struct MonitorSource {
    from: Monitor,
    muted: Arc<AtomicBool>,
    feed: VuFeed,
    block: [f32; BLOCK],
    at: usize,
}

impl Iterator for MonitorSource {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.at >= BLOCK {
            self.at = 0;
            self.from.1.fetch_add(1, Ordering::Relaxed);
            let mut b = self.from.buf();
            b.read(&mut self.block);
            self.from.note(&b);
            drop(b);
            if self.muted.load(Ordering::Relaxed) {
                self.block.fill(0.0);
            }
        }
        let s = self.block[self.at];
        self.at += 1;
        self.feed.push([s; 2]);
        Some(s)
    }
}

impl Source for MonitorSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        1
    }
    fn sample_rate(&self) -> u32 {
        RATE
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(at: usize, n: usize, rate: u32) -> Vec<i16> {
        (at..at + n).map(|i| ((i as f64 * 440.0 * std::f64::consts::TAU / rate as f64).sin() * 10_000.0) as i16).collect()
    }

    /// Joue `secs` secondes ; `late(t)` retient les paquets de 10 ms, `skew` est l'écart entre les deux horloges.
    fn play(m: &Monitor, rate: u32, skew: f64, secs: usize, late: impl Fn(usize) -> bool) -> (Vec<f32>, f64) {
        let (mut out, mut sent, mut due, mut wait) = (vec![], 0, 0.0, 0.0);
        let mut block = [0.0; BLOCK];
        for t in 0..secs * 100 {
            due += rate as f64 / 100.0 * skew;
            if !late(t) {
                let n = due as usize;
                due -= n as f64;
                m.push(rate, tone(sent, n, rate).into_iter());
                sent += n;
            }
            for _ in 0..5 {
                m.0.lock().unwrap().read(&mut block);
                out.extend(block);
            }
            wait += m.waiting_ms();
        }
        (out, wait / (secs * 100) as f64)
    }

    fn jump(v: &[f32]) -> f32 {
        v.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn regulier_sans_trou_ni_clic() {
        for (rate, skew) in [(48_000, 1.0), (44_100, 1.0), (48_000, 1.002), (48_000, 0.998), (24_000, 1.0)] {
            let m = Monitor::default();
            let (out, wait) = play(&m, rate, skew, 60, |_| false);
            let tail = &out[48_000..];
            let hz = tail.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f64 / 59.0;
            assert!((hz - 440.0).abs() < 3.0, "{rate} {skew} : {hz} Hz");
            assert!(jump(tail) < 0.02, "{rate} {skew} : saut {}", jump(tail));
            assert!(wait < 55.0, "{rate} {skew} : {wait} ms d'attente");
            assert_eq!(m.clear().0, 0);
        }
    }

    /// Wi-Fi qui retient le son 90 ms de temps en temps : quelques trous pour s'adapter, puis plus rien.
    #[test]
    fn wifi_irregulier() {
        let m = Monitor::default();
        let late = |t: usize| t % 130 < 9;
        play(&m, 48_000, 1.0, 15, late);
        let first = m.0.lock().unwrap().holes;
        assert!((1..=6).contains(&first), "{first}");
        let (out, wait) = play(&m, 48_000, 1.0, 25, late);
        assert_eq!(m.0.lock().unwrap().holes, first);
        assert!(wait < 130.0, "{wait}");
        // Le son saute d'une reprise du ton à l'autre entre les deux parties, pas ailleurs.
        assert!(jump(&out[48_000..]) < 0.02);
        // Réseau redevenu calme : le retard redescend.
        play(&m, 48_000, 1.0, 400, |_| false);
        let (_, wait) = play(&m, 48_000, 1.0, 10, |_| false);
        assert!(wait < 60.0, "{wait}");
    }

    /// Une demi-seconde bloquée, rendue d'un coup : pas de retard gardé, pas de clic.
    #[test]
    fn gros_blocage() {
        let m = Monitor::default();
        play(&m, 48_000, 1.0, 3, |_| false);
        let (out, _) = play(&m, 48_000, 1.0, 3, |t| (100..150).contains(&t));
        assert!(m.waiting_ms() < 100.0, "{}", m.waiting_ms());
        assert!(jump(&out[1000..]) < 0.12, "{}", jump(&out[1000..]));
        assert_eq!(m.clear().0, 1);
    }

    /// Rejoue à la vraie vitesse un retour gardé par RT One (`RTONE_RETOUR`) : ni trou, ni clic, ni bruit.
    #[test]
    #[ignore]
    fn rejoue_un_vrai_retour() {
        let raw = std::fs::read(std::env::var("RTONE_RETOUR").unwrap()).unwrap();
        let (m, mut at) = (Monitor::default(), 0);
        let net = m.clone();
        let t0 = std::time::Instant::now();
        std::thread::spawn(move || {
            let int = |i: usize| u32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
            while at < raw.len() {
                let (when, n) = (int(at) as u64, int(at + 4) as usize);
                std::thread::sleep(Duration::from_micros(when).saturating_sub(t0.elapsed()));
                net.packet(&raw[at + 8..at + 8 + n]);
                at += 8 + n;
            }
        });
        // Une carte qui demande 10 ms à la fois.
        let mut src = m.source(Default::default(), VuFeed::new(&Default::default(), RATE));
        let (mut out, mut wait) = (vec![], vec![]);
        for k in 0..285 {
            std::thread::sleep(Duration::from_millis(k * 10).saturating_sub(t0.elapsed()));
            out.extend(src.by_ref().take(480));
            wait.push(m.waiting_ms());
        }
        let tail = &out[24_000..];
        let hz = tail.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f64 * 48_000.0 / tail.len() as f64;
        let mean = wait[50..].iter().sum::<f64>() / (wait.len() - 50) as f64;
        println!("{hz:.1} Hz, plus grand saut {:.3}, réserve moyenne {mean:.0} ms, {} trous", jump(tail), m.0.lock().unwrap().holes);
        let top = tail.iter().fold(0.0f32, |a, s| a.max(s.abs()));
        assert!((hz - 440.0).abs() < 5.0 && jump(tail) < top * 0.09 && m.clear().0 == 0);
    }

    /// L'ancien RT One envoyait 241 échantillons pour 240.
    #[test]
    fn ancien_rt_one() {
        let m = Monitor::default();
        m.old_24k(&[0u8; 124]);
        assert_eq!(m.0.lock().unwrap().q.len(), 240);
    }
}
