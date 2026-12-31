//! Le son d'un appel sur le réseau : G.711, RTP, tampon de gigue et touches (RFC 4733).

use crate::dsp::FRAME;
use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const PCMU: u8 = 0;
pub const PCMA: u8 = 8;
/// Aucun type de charge négocié pour les touches.
pub const NO_DTMF: u8 = 255;

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------- G.711

pub fn decode(pt: u8, b: u8) -> f32 {
    let v = if pt == PCMA {
        let a = b ^ 0x55;
        let seg = (a >> 4) & 7;
        let m = ((a & 0x0f) as i32) << 4;
        let t = if seg == 0 { m + 8 } else { (m + 0x108) << (seg - 1) };
        if a & 0x80 != 0 { t } else { -t }
    } else {
        let u = !b;
        let t = ((((u & 0x0f) as i32) << 3) + 0x84) << ((u >> 4) & 7);
        if u & 0x80 != 0 { 0x84 - t } else { t - 0x84 }
    };
    v as f32 / 32768.0
}

pub fn encode(pt: u8, v: f32) -> u8 {
    let s = (v.clamp(-1.0, 1.0) * 32767.0) as i32;
    let mag = s.abs();
    if pt == PCMA {
        let m = (mag >> 3) as u32;
        let (seg, low) = if m < 32 {
            (0, m >> 1 & 0x0f)
        } else {
            let seg = 27 - m.leading_zeros();
            (seg, m >> seg & 0x0f)
        };
        ((seg as u8) << 4 | low as u8 | if s >= 0 { 0x80 } else { 0 }) ^ 0x55
    } else {
        let m = (mag.min(32635) + 0x84) as u32;
        let seg = 24 - m.leading_zeros();
        let low = m >> (seg + 3) & 0x0f;
        !((seg as u8) << 4 | low as u8 | if s < 0 { 0x80 } else { 0 })
    }
}

// ---------------------------------------------------------------- tampon de gigue

const SPAN: usize = 8192;

/// Remet les paquets dans l'ordre et à l'heure. Un paquet perdu est masqué en répétant le précédent, plus bas.
pub struct Jitter {
    buf: Vec<Option<f32>>,
    read: u32,
    last: u32,
    started: bool,
    playing: bool,
    /// Avance visée, en échantillons.
    want: usize,
    calm: u32,
    /// Le tampon s'est vidé : le prochain paquet dira si c'était un silence ou un retard.
    dry: bool,
    prev: [f32; FRAME],
    fade: f32,
    pub lost: u32,
}

impl Default for Jitter {
    fn default() -> Self {
        Self { buf: vec![None; SPAN], read: 0, last: 0, started: false, playing: false, want: 3 * FRAME, calm: 0, dry: false, prev: [0.0; FRAME], fade: 0.0, lost: 0 }
    }
}

impl Jitter {
    pub fn push(&mut self, ts: u32, pcm: &[f32]) {
        let ahead = ts.wrapping_sub(self.read) as i32;
        // Autre appareil ou transfert : le compteur repart ailleurs.
        if !self.started || ahead.unsigned_abs() as usize > SPAN - 2 * FRAME {
            self.buf.fill(None);
            self.read = ts;
            self.last = ts;
            self.started = true;
            self.playing = false;
        } else if self.dry {
            if ts.wrapping_sub(self.last) as i32 > 0 {
                // L'auditeur s'est tu, et son téléphone n'envoie rien pendant ce temps : on reprend à sa voix.
                (self.read, self.last) = (ts, ts);
            } else {
                // Le réseau a pris du retard : on se donne plus d'avance.
                self.want = (self.want + FRAME).min(12 * FRAME);
                self.calm = 0;
            }
        }
        self.dry = false;
        for (i, v) in pcm.iter().enumerate().take(SPAN / 4) {
            let t = ts.wrapping_add(i as u32);
            if t.wrapping_sub(self.read) as i32 >= 0 {
                self.buf[t as usize % SPAN] = Some(*v);
            }
        }
        let end = ts.wrapping_add(pcm.len() as u32);
        if end.wrapping_sub(self.last) as i32 > 0 {
            self.last = end;
        }
    }

    fn depth(&self) -> usize {
        (self.last.wrapping_sub(self.read) as i32).max(0) as usize
    }

    pub fn pull(&mut self, out: &mut [f32; FRAME]) {
        out.fill(0.0);
        if !self.started {
            return;
        }
        if !self.playing {
            if self.depth() < self.want {
                self.conceal(out);
                return;
            }
            self.skip_to(self.want);
            self.playing = true;
        }
        if self.depth() == 0 {
            (self.playing, self.dry) = (false, true);
            self.conceal(out);
            return;
        }
        self.calm += 1;
        if self.calm > 750 && self.want > 3 * FRAME {
            self.want -= FRAME;
            self.calm = 0;
        }
        if self.depth() > self.want + 5 * FRAME {
            self.skip_to(self.want + FRAME);
        }
        let mut holes = 0;
        for (i, o) in out.iter_mut().enumerate() {
            match self.buf[(self.read.wrapping_add(i as u32)) as usize % SPAN].take() {
                Some(v) => *o = v,
                None => {
                    holes += 1;
                    *o = self.prev[i] * 0.7;
                }
            }
        }
        self.read = self.read.wrapping_add(FRAME as u32);
        if holes == FRAME {
            self.lost += 1;
        }
        self.prev = *out;
        self.fade = 0.6;
    }

    fn skip_to(&mut self, keep: usize) {
        while self.depth() > keep {
            self.buf[self.read as usize % SPAN] = None;
            self.read = self.read.wrapping_add(1);
        }
    }

    fn conceal(&mut self, out: &mut [f32; FRAME]) {
        if self.fade > 0.05 {
            for (o, p) in out.iter_mut().zip(&self.prev) {
                *o = p * self.fade;
            }
            self.fade *= 0.5;
        }
    }
}

// ---------------------------------------------------------------- appel

struct Sender {
    seq: u16,
    ts: u32,
    ssrc: u32,
    first: bool,
    keys: VecDeque<char>,
    /// Touche en cours : code, paquets déjà envoyés, repère de temps de son début.
    key: Option<(u8, u32, u32)>,
    pause: u32,
}

/// D'où vient le son, et où l'envoyer.
#[derive(Default)]
struct Far {
    /// L'adresse annoncée pendant la négociation.
    told: Option<SocketAddr>,
    /// Là où part notre son.
    to: Option<SocketAddr>,
    /// Une autre adresse que celle annoncée, acceptée après plusieurs paquets de suite.
    other: Option<SocketAddr>,
    asking: Option<(SocketAddr, u32)>,
    heard: bool,
}

impl Far {
    /// Ce paquet fait-il partie de l'appel ?
    fn takes(&mut self, from: SocketAddr) -> bool {
        // Avant la négociation, tout paquet est étranger à l'appel.
        let Some(told) = self.told else { return false };
        if from.ip() == told.ip() {
            // Derrière une box, le son arrive d'un autre port. L'adresse annoncée l'emporte toujours.
            (self.to, self.other, self.heard) = (Some(from), None, true);
            return true;
        }
        if self.other.is_none_or(|o| o.ip() != from.ip()) {
            if self.other.is_some() || (self.heard && !private(told.ip())) {
                return false;
            }
            // Une adresse privée annoncée est injoignable : le son vient d'ailleurs. Quelques paquets de suite
            // écartent ceux, égarés, de l'appel d'avant.
            let n = self.asking.filter(|a| a.0 == from).map_or(1, |a| a.1 + 1);
            self.asking = Some((from, n));
            let enough = if private(told.ip()) { 3 } else { 10 };
            if n < enough {
                return false;
            }
        }
        self.other = Some(from);
        if private(told.ip()) {
            self.to = Some(from);
        }
        true
    }
}

/// Le canal son d'un appel. Fermé quand plus personne ne le tient.
pub struct Media {
    sock: UdpSocket,
    pub port: u16,
    remote: Mutex<Far>,
    pub codec: AtomicU8,
    pub dtmf: AtomicU8,
    /// Faux quand l'autre bout nous a mis en attente et ne veut plus rien recevoir.
    pub sending: AtomicBool,
    pub jitter: Mutex<Jitter>,
    sender: Mutex<Sender>,
    pub received: AtomicU64,
    last_in: Mutex<Instant>,
}

impl Media {
    /// Ouvre un port pair libre à partir de `base`.
    pub fn new(base: u16) -> Result<Arc<Self>, String> {
        let base = base.max(1024) & !1;
        let sock = (0..200u32)
            .map(|k| base as u32 + 2 * k)
            .filter(|p| *p < 65_534)
            .find_map(|p| UdpSocket::bind(("0.0.0.0", p as u16)).ok())
            .ok_or(t!("Aucun port libre pour le son de l'appel"))?;
        let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
        let port = sock.local_addr().map_err(|e| e.to_string())?.port();
        let m = Arc::new(Self {
            sock,
            port,
            remote: Mutex::default(),
            codec: AtomicU8::new(PCMA),
            dtmf: AtomicU8::new(NO_DTMF),
            sending: AtomicBool::new(true),
            jitter: Mutex::default(),
            sender: Mutex::new(Sender { seq: rand::random(), ts: rand::random(), ssrc: rand::random(), first: true, keys: VecDeque::new(), key: None, pause: 0 }),
            received: AtomicU64::new(0),
            last_in: Mutex::new(Instant::now()),
        });
        let weak = Arc::downgrade(&m);
        let sock = m.sock.try_clone().map_err(|e| e.to_string())?;
        std::thread::Builder::new()
            .name("son-entrant".into())
            .spawn(move || {
                let mut b = [0u8; 2048];
                loop {
                    let got = sock.recv_from(&mut b);
                    let Some(m) = weak.upgrade() else { return };
                    match got {
                        Ok((n, from)) => m.receive(&b[..n], from),
                        // Windows signale ainsi un port fermé en face : sans gravité.
                        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::ConnectionReset) => {}
                        Err(_) => std::thread::sleep(Duration::from_millis(50)),
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(m)
    }

    pub fn set_remote(&self, to: SocketAddr) {
        let mut far = lock(&self.remote);
        // Une simple vérification répète la même adresse : ce qui a été appris reste.
        if far.told != Some(to) {
            *far = Far { told: Some(to), to: Some(to), ..Default::default() };
        }
        drop(far);
        *lock(&self.last_in) = Instant::now();
    }

    #[cfg(test)]
    pub fn target(&self) -> Option<SocketAddr> {
        lock(&self.remote).to
    }

    /// Le décroché remet le compteur de silence à zéro.
    pub fn start_clock(&self) {
        *lock(&self.last_in) = Instant::now();
    }

    /// Temps depuis le dernier son reçu.
    pub fn silent_for(&self) -> Duration {
        lock(&self.last_in).elapsed()
    }

    fn receive(&self, b: &[u8], from: SocketAddr) {
        if b.len() < 13 || b[0] >> 6 != 2 {
            return;
        }
        if !lock(&self.remote).takes(from) {
            return;
        }
        let mut at = 12 + 4 * (b[0] & 0x0f) as usize;
        if b[0] & 0x10 != 0 {
            if b.len() < at + 4 {
                return;
            }
            at += 4 + 4 * u16::from_be_bytes([b[at + 2], b[at + 3]]) as usize;
        }
        let mut end = b.len();
        if b[0] & 0x20 != 0 {
            end = end.saturating_sub(b[b.len() - 1] as usize);
        }
        if at >= end {
            return;
        }
        *lock(&self.last_in) = Instant::now();
        self.received.fetch_add(1, Relaxed);
        let pt = b[1] & 0x7f;
        if pt != PCMA && pt != PCMU {
            return;
        }
        let ts = u32::from_be_bytes([b[4], b[5], b[6], b[7]]);
        let pcm: Vec<f32> = b[at..end].iter().map(|v| decode(pt, *v)).collect();
        lock(&self.jitter).push(ts, &pcm);
    }

    pub fn press(&self, key: char) {
        lock(&self.sender).keys.push_back(key);
    }

    /// Envoie 20 ms, et rend ce que l'autre bout entendra vraiment.
    pub fn send(&self, pcm: &mut [f32; FRAME]) {
        let Some(to) = lock(&self.remote).to else { return };
        let (pt, dtmf) = (self.codec.load(Relaxed), self.dtmf.load(Relaxed));
        let mut s = lock(&self.sender);
        let s = &mut *s;
        s.ts = s.ts.wrapping_add(FRAME as u32);
        s.pause = s.pause.saturating_sub(1);
        if s.key.is_none() && s.pause == 0 {
            if let Some(code) = s.keys.pop_front().and_then(|k| "0123456789*#ABCD".find(k)) {
                s.key = Some((code as u8, 0, s.ts));
            }
        }
        if let Some((code, sent, start)) = &mut s.key {
            *sent += 1;
            let (code, n, start) = (*code, *sent, *start);
            // 120 ms de touche, puis la fin répétée trois fois.
            let over = n > 6;
            if dtmf == NO_DTMF {
                if !over {
                    tone(code, (n - 1) * FRAME as u32, pcm);
                }
            } else {
                pcm.fill(0.0);
                let long = (n.min(6) * FRAME as u32) as u16;
                let body = [code, if over { 0x8a } else { 0x0a }, (long >> 8) as u8, long as u8];
                self.packet(s_head(s.seq, start, s.ssrc, dtmf, n == 1), &body, to);
                s.seq = s.seq.wrapping_add(1);
            }
            if n >= 9 {
                s.key = None;
                s.pause = 4;
            }
            if dtmf != NO_DTMF {
                return;
            }
        }
        if !self.sending.load(Relaxed) {
            pcm.fill(0.0);
            return;
        }
        let mut body = [0u8; FRAME];
        for (b, v) in body.iter_mut().zip(pcm.iter_mut()) {
            *b = encode(pt, *v);
            *v = decode(pt, *b);
        }
        self.packet(s_head(s.seq, s.ts, s.ssrc, pt, s.first), &body, to);
        s.first = false;
        s.seq = s.seq.wrapping_add(1);
    }

    fn packet(&self, head: [u8; 12], body: &[u8], to: SocketAddr) {
        let mut b = [0u8; 12 + FRAME];
        b[..12].copy_from_slice(&head);
        b[12..12 + body.len()].copy_from_slice(body);
        let _ = self.sock.send_to(&b[..12 + body.len()], to);
    }
}

fn s_head(seq: u16, ts: u32, ssrc: u32, pt: u8, mark: bool) -> [u8; 12] {
    let mut h = [0u8; 12];
    h[0] = 0x80;
    h[1] = pt | if mark { 0x80 } else { 0 };
    h[2..4].copy_from_slice(&seq.to_be_bytes());
    h[4..8].copy_from_slice(&ts.to_be_bytes());
    h[8..].copy_from_slice(&ssrc.to_be_bytes());
    h
}

pub fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local() || a.is_unspecified() || (a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64),
        IpAddr::V6(_) => false,
    }
}

/// Le son d'une touche, pour un opérateur qui ne comprend pas les touches envoyées à part.
pub fn tone(code: u8, from: u32, pcm: &mut [f32]) {
    const LOW: [f32; 4] = [697.0, 770.0, 852.0, 941.0];
    const HIGH: [f32; 4] = [1209.0, 1336.0, 1477.0, 1633.0];
    let (r, c) = match code {
        0 => (3, 1),
        1..=9 => ((code as usize - 1) / 3, (code as usize - 1) % 3),
        10 => (3, 0),
        11 => (3, 2),
        k => ((k as usize - 12) & 3, 3),
    };
    for (i, v) in pcm.iter_mut().enumerate() {
        let t = (from + i as u32) as f32 / 8000.0 * std::f32::consts::TAU;
        *v = 0.25 * (t * LOW[r]).sin() + 0.3 * (t * HIGH[c]).sin();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g711() {
        // Valeurs de référence de la norme.
        assert_eq!((encode(PCMU, 0.0), encode(PCMA, 0.0)), (0xff, 0xd5));
        assert_eq!((encode(PCMU, 1.0), encode(PCMA, 1.0)), (0x80, 0xaa));
        assert_eq!((encode(PCMU, -1.0), encode(PCMA, -1.0)), (0x00, 0x2a));
        for pt in [PCMU, PCMA] {
            for b in 0..=255u8 {
                let back = encode(pt, decode(pt, b));
                assert!(back == b || decode(pt, back) == decode(pt, b), "{pt} {b:02x} {back:02x}");
            }
            for i in -100..=100 {
                let v = i as f32 / 100.0;
                assert!((decode(pt, encode(pt, v)) - v).abs() < 0.035 * v.abs() + 0.002, "{pt} {v}");
            }
        }
    }

    #[test]
    fn gigue() {
        let mut j = Jitter::default();
        let frame = |k: u32| vec![(k % 90 + 1) as f32 / 100.0; FRAME];
        // En désordre, avec un paquet perdu : le 7.
        let order: Vec<u32> = vec![0, 2, 1, 3, 5, 4, 6, 8, 9, 10, 11, 12];
        let mut out = [0.0; FRAME];
        let mut heard = vec![];
        for k in order {
            j.push(1_000_000 + k * 160, &frame(k));
            j.pull(&mut out);
            if out[0] > 0.0 {
                heard.push((out[0] * 100.0).round() as i32 - 1);
            }
        }
        assert_eq!(heard[..7], [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(j.lost, 1);
        // Silence du réseau, puis reprise ailleurs dans le temps.
        for _ in 0..20 {
            j.pull(&mut out);
        }
        assert_eq!(out[0], 0.0);
        for k in 0..6 {
            j.push(3_000_000_000 + k * 160, &frame(40));
            j.pull(&mut out);
        }
        assert!((out[0] - 0.41).abs() < 0.01);
    }

    #[test]
    fn de_bout_en_bout_et_touches() {
        let (a, b) = (Media::new(42_000).unwrap(), Media::new(42_000).unwrap());
        assert_ne!(a.port, b.port);
        let at = |m: &Media| SocketAddr::from(([127, 0, 0, 1], m.port));
        a.set_remote(at(&b));
        b.set_remote(at(&a));
        a.press('5');
        let mut top = 0f32;
        for _ in 0..40 {
            let mut v = [0.3; FRAME];
            a.send(&mut v);
            std::thread::sleep(Duration::from_millis(3));
            let mut out = [0.0; FRAME];
            lock(&b.jitter).pull(&mut out);
            top = top.max(out[0]);
        }
        assert!(b.received.load(Relaxed) > 30 && (0.28..0.75).contains(&top), "{top}");
    }

    /// Un auditeur dont le téléphone n'envoie rien quand il se tait : le retard ne doit pas grandir à chaque silence.
    #[test]
    fn silences_sans_retard() {
        let (mut j, mut out) = (Jitter::default(), [0.0; FRAME]);
        let mut ts = 5_000u32;
        let mut waits = 0;
        for _ in 0..15 {
            let mut first = None;
            for k in 0..50 {
                j.push(ts, &[0.5; FRAME]);
                ts = ts.wrapping_add(160);
                j.pull(&mut out);
                if first.is_none() && out[0] > 0.4 {
                    first = Some(k);
                }
            }
            waits = first.unwrap();
            for _ in 0..30 {
                ts = ts.wrapping_add(160);
                j.pull(&mut out);
            }
        }
        assert!(waits <= 3, "{} ms de retard", waits * 20);
        // Un vrai retard du réseau, lui, fait prendre de l'avance.
        let before = j.want;
        for _ in 0..10 {
            j.push(ts, &[0.5; FRAME]);
            ts = ts.wrapping_add(160);
            j.pull(&mut out);
        }
        (0..5).for_each(|_| j.pull(&mut out));
        j.push(ts, &[0.5; FRAME]);
        assert_eq!(j.want, before + FRAME);
    }

    /// Des paquets égarés, avant le premier du vrai correspondant, ne détournent pas l'appel.
    #[test]
    fn paquets_egares() {
        let m = Media::new(44_000).unwrap();
        let pack = |v: f32| [&s_head(1, 1000, 7, PCMA, false)[..], &[encode(PCMA, v); FRAME]].concat();
        let (good, bad): (SocketAddr, SocketAddr) = ("80.1.1.1:4000".parse().unwrap(), "90.2.2.2:5000".parse().unwrap());
        m.set_remote(good);
        m.receive(&pack(0.9), bad);
        assert_eq!(m.received.load(Relaxed), 0);
        m.receive(&pack(0.5), good);
        assert_eq!((m.received.load(Relaxed), m.target()), (1, Some(good)));
        (0..50).for_each(|_| m.receive(&pack(0.9), bad));
        assert_eq!((m.received.load(Relaxed), m.target()), (1, Some(good)));
    }
}
