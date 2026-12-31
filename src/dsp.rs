//! Traitement du son des appels : anti-retour, égaliseur, compresseur, limiteur. Tout se fait à 8 kHz, en mono.

use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

pub const RATE: f32 = 8_000.0;
/// Un paquet de téléphonie : 20 ms.
pub const FRAME: usize = 160;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Strength {
    Light,
    Normal,
    Strong,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DspConfig {
    pub echo_on: bool,
    pub echo_strength: Strength,
    pub anti_howl: bool,
    pub eq_on: bool,
    /// Coupe-bas, en hertz.
    pub low_cut: f32,
    pub low_db: f32,
    pub mid_db: f32,
    pub high_db: f32,
    pub comp_on: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
    /// Le même son dans le casque du standardiste, pour entendre l'auditeur comme il passera à l'antenne.
    pub also_off_air: bool,
}

impl Default for DspConfig {
    fn default() -> Self {
        Self {
            echo_on: true,
            echo_strength: Strength::Normal,
            anti_howl: false,
            eq_on: true,
            low_cut: 180.0,
            low_db: 0.0,
            mid_db: -1.5,
            high_db: 3.0,
            comp_on: true,
            threshold_db: -24.0,
            ratio: 3.0,
            attack_ms: 8.0,
            release_ms: 160.0,
            makeup_db: 6.0,
            also_off_air: false,
        }
    }
}

pub fn db(v: f32) -> f32 {
    10f32.powf(v / 20.0)
}
pub fn to_db(v: f32) -> f32 {
    20.0 * v.max(1e-7).log10()
}

// ---------------------------------------------------------------- filtres

#[derive(Clone, Copy, Default)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn set(&mut self, b: [f32; 3], a: [f32; 3]) {
        self.b = b.map(|v| v / a[0]);
        self.a = [a[1] / a[0], a[2] / a[0]];
    }
    pub fn high_pass(&mut self, f: f32) {
        let (s, c) = (2.0 * PI * f / RATE).sin_cos();
        let al = s / (2.0 * 0.7071);
        self.set([(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al]);
    }
    pub fn peak(&mut self, f: f32, q: f32, gain: f32) {
        let (s, c) = (2.0 * PI * f / RATE).sin_cos();
        let (al, a) = (s / (2.0 * q), 10f32.powf(gain / 40.0));
        self.set([1.0 + al * a, -2.0 * c, 1.0 - al * a], [1.0 + al / a, -2.0 * c, 1.0 - al / a]);
    }
    pub fn shelf(&mut self, f: f32, gain: f32, high: bool) {
        let (s, c) = (2.0 * PI * f / RATE).sin_cos();
        let a = 10f32.powf(gain / 40.0);
        let k = if high { -1.0 } else { 1.0 };
        let r = 2.0 * a.sqrt() * s / (2.0 * 0.7071);
        self.set(
            [a * ((a + 1.0) - k * (a - 1.0) * c + r), k * 2.0 * a * ((a - 1.0) - k * (a + 1.0) * c), a * ((a + 1.0) - k * (a - 1.0) * c - r)],
            [(a + 1.0) + k * (a - 1.0) * c + r, -k * 2.0 * ((a - 1.0) + k * (a + 1.0) * c), (a + 1.0) + k * (a - 1.0) * c - r],
        );
    }
    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
    fn gain_at(&self, f: f32) -> f32 {
        let w = 2.0 * PI * f / RATE;
        let part = |k: [f32; 3]| {
            let re = k[0] + k[1] * w.cos() + k[2] * (2.0 * w).cos();
            let im = k[1] * w.sin() + k[2] * (2.0 * w).sin();
            (re * re + im * im).sqrt()
        };
        part(self.b) / part([1.0, self.a[0], self.a[1]])
    }
}

fn eq_bands(c: &DspConfig) -> [Biquad; 4] {
    let mut e = [Biquad::default(); 4];
    e[0].high_pass(c.low_cut.clamp(40.0, 600.0));
    e[1].shelf(300.0, c.low_db, false);
    e[2].peak(1_000.0, 0.8, c.mid_db);
    e[3].shelf(2_300.0, c.high_db, true);
    e
}

/// Courbe de l'égaliseur, en dB, pour l'afficher.
pub fn eq_curve(c: &DspConfig, f: f32) -> f32 {
    to_db(eq_bands(c).iter().map(|b| b.gain_at(f)).product())
}

// ---------------------------------------------------------------- anti-retour

/// Durée d'écho couverte : 512 ms, de quoi suivre un mobile à travers deux opérateurs.
const TAPS: usize = 4096;

#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 8];
    let (ca, cb) = (a.chunks_exact(8), b.chunks_exact(8));
    for (x, y) in ca.zip(cb) {
        for i in 0..8 {
            s[i] += x[i] * y[i];
        }
    }
    s.iter().sum()
}

/// Retire de la voix de l'auditeur ce que nous venons de lui envoyer et que son téléphone nous renvoie.
///
/// Deux filtres : l'un apprend sans cesse, l'autre sert. Le premier ne remplace le second que s'il fait mieux : quand
/// l'auditeur parle en même temps que le studio, l'apprentissage déraille mais le son n'en souffre pas.
pub struct Echo {
    /// Son envoyé, en double exemplaire pour lire toujours une tranche continue.
    x: Vec<f32>,
    at: usize,
    learn: Vec<f32>,
    used: Vec<f32>,
    /// Pas d'apprentissage de chaque coefficient : plus grand là où l'écho se trouve.
    step: Vec<f32>,
    better: u32,
    /// Énergies récentes du son envoyé, par paquet, sur la durée du filtre.
    sent: [f32; TAPS / FRAME + 2],
    sent_at: usize,
    /// Part du son envoyé qui revient encore après le filtre.
    leak: f32,
    gain: f32,
}

impl Default for Echo {
    fn default() -> Self {
        Self {
            x: vec![0.0; TAPS * 2],
            at: 0,
            learn: vec![0.0; TAPS],
            used: vec![0.0; TAPS],
            step: vec![1.0; TAPS],
            better: 0,
            sent: [0.0; TAPS / FRAME + 2],
            sent_at: 0,
            leak: 0.05,
            gain: 1.0,
        }
    }
}

impl Echo {
    /// `io` : ce que l'auditeur envoie. `sent` : ce qui lui a été envoyé au même moment.
    pub fn run(&mut self, io: &mut [f32], sent: &[f32], strength: Strength) {
        let n = io.len().max(1) as f32;
        self.sent[self.sent_at] = sent.iter().map(|v| v * v).sum::<f32>() / n;
        self.sent_at = (self.sent_at + 1) % self.sent.len();
        let far = self.sent.iter().cloned().fold(0.0, f32::max);
        // Rien n'a été envoyé : rien à retirer, et rien à apprendre.
        if far < 1e-8 {
            sent.iter().for_each(|s| self.push(*s));
            self.gain += (1.0 - self.gain) * 0.5;
            return;
        }
        let (mut e_in, mut e_used, mut e_learn) = (0f32, 0f32, 0f32);
        for (v, s) in io.iter_mut().zip(sent) {
            self.push(*s);
            let x = &self.x[self.at..self.at + TAPS];
            let near = *v;
            let kept = near - dot(&self.used, x);
            let err = near - dot(&self.learn, x);
            let mut energy = [0f32; 8];
            for (g, x) in self.step.chunks_exact(8).zip(x.chunks_exact(8)) {
                for i in 0..8 {
                    energy[i] += g[i] * x[i] * x[i];
                }
            }
            let mu = 0.45 * err / (energy.iter().sum::<f32>() + 0.02);
            for ((w, g), x) in self.learn.iter_mut().zip(&self.step).zip(x) {
                *w += mu * g * x;
            }
            e_in += near * near;
            e_used += kept * kept;
            e_learn += err * err;
            *v = kept;
        }
        self.arbitrate(e_in, e_used, e_learn, far * n);
        self.suppress(io, e_used / n, far, strength);
    }

    fn push(&mut self, s: f32) {
        self.at = if self.at == 0 { TAPS - 1 } else { self.at - 1 };
        self.x[self.at] = s;
        self.x[self.at + TAPS] = s;
    }

    fn arbitrate(&mut self, e_in: f32, e_used: f32, e_learn: f32, sent: f32) {
        // Trop faible pour juger : la fin d'une syllabe ferait tout oublier.
        let quiet = sent * 1e-3 + 1e-6;
        // Le filtre utilisé fait pire que rien : l'écho a changé (transfert, haut-parleur).
        if e_used > 2.0 * e_in + quiet {
            self.used.fill(0.0);
        }
        if e_learn > 4.0 * e_in + quiet {
            self.learn.copy_from_slice(&self.used);
        }
        self.better = if e_learn < 0.9 * e_used && e_learn < 0.8 * e_in { self.better + 1 } else { 0 };
        if self.better >= 3 {
            self.used.copy_from_slice(&self.learn);
            self.better = 0;
        }
        let sum: f32 = self.learn.iter().map(|w| w.abs()).sum::<f32>() / TAPS as f32;
        for (g, w) in self.step.iter_mut().zip(&self.learn) {
            *g = if sum < 1e-7 { 1.0 } else { 0.4 + 0.6 * w.abs() / sum };
        }
    }

    /// Baisse ce qui reste quand l'auditeur ne parle pas.
    fn suppress(&mut self, io: &mut [f32], rest: f32, far: f32, strength: Strength) {
        let (floor, margin) = match strength {
            Strength::Light => (db(-8.0), 2.0),
            Strength::Normal => (db(-18.0), 4.0),
            Strength::Strong => (db(-36.0), 8.0),
        };
        let now = rest / far.max(1e-9);
        // Le reste d'écho est le plus petit rapport rencontré : la voix ne fait que l'augmenter.
        if far > 1e-5 {
            self.leak = if now < self.leak { self.leak * 0.8 + now * 0.2 } else { (self.leak * 1.004).min(0.25) };
        }
        let echo = self.leak * far * margin;
        let want = if rest > 1e-10 { ((rest - echo) / rest).max(0.0).sqrt().max(floor) } else { floor };
        // S'ouvre tout de suite sur la voix, se referme plus doucement.
        let k = if want > self.gain { 0.8 } else { 0.35 };
        let target = self.gain + (want - self.gain) * k;
        let step = (target - self.gain) / io.len().max(1) as f32;
        for v in io.iter_mut() {
            self.gain += step;
            *v *= self.gain;
        }
    }
}

/// Décale la voix de quelques hertz : une boucle entre haut-parleurs et micros ne peut plus s'installer.
struct Shift {
    hist: [f32; 64],
    at: usize,
    phase: f32,
    taps: [f32; 63],
}

impl Default for Shift {
    fn default() -> Self {
        let taps = std::array::from_fn(|i| {
            let k = i as i32 - 31;
            if k % 2 == 0 {
                0.0
            } else {
                let win = 0.54 + 0.46 * (PI * k as f32 / 32.0).cos();
                2.0 / (PI * k as f32) * win
            }
        });
        Self { hist: [0.0; 64], at: 0, phase: 0.0, taps }
    }
}

impl Shift {
    fn run(&mut self, x: f32) -> f32 {
        self.at = (self.at + 1) & 63;
        self.hist[self.at] = x;
        let im: f32 = self.taps.iter().enumerate().map(|(i, t)| t * self.hist[self.at.wrapping_sub(i) & 63]).sum();
        let re = self.hist[self.at.wrapping_sub(31) & 63];
        self.phase = (self.phase + 5.0 / RATE).fract();
        let (s, c) = (2.0 * PI * self.phase).sin_cos();
        re * c - im * s
    }
}

// ---------------------------------------------------------------- chaîne d'une ligne

/// Jamais au-dessus de -1 dB, sans cassure : le son baisse d'un coup, puis remonte doucement.
pub struct Limiter(f32);

impl Default for Limiter {
    fn default() -> Self {
        Self(1.0)
    }
}

impl Limiter {
    pub fn run(&mut self, x: f32) -> f32 {
        const TOP: f32 = 0.89;
        let need = if x.abs() > TOP { TOP / x.abs() } else { 1.0 };
        self.0 = if need < self.0 { need } else { self.0 + (need - self.0) * 0.002 };
        x * self.0
    }
}

pub struct Chain {
    cfg: DspConfig,
    echo: Echo,
    shift: Shift,
    eq: [Biquad; 4],
    env: f32,
    limit: Limiter,
    /// Réduction du compresseur, en dB, pour l'afficher.
    pub reduction: f32,
}

impl Chain {
    pub fn new(cfg: &DspConfig) -> Self {
        Self { cfg: cfg.clone(), echo: Echo::default(), shift: Shift::default(), eq: eq_bands(cfg), env: 0.0, limit: Limiter::default(), reduction: 0.0 }
    }

    pub fn set(&mut self, cfg: &DspConfig) {
        if *cfg != self.cfg {
            let z = self.eq.map(|b| b.z);
            self.eq = eq_bands(cfg);
            for (b, z) in self.eq.iter_mut().zip(z) {
                b.z = z;
            }
            // Remis en marche : ce qu'il savait date d'avant l'arrêt.
            if cfg.echo_on && !self.cfg.echo_on {
                self.echo = Echo::default();
            }
            self.cfg = cfg.clone();
        }
    }

    /// Apprend l'écho sans toucher au son.
    pub fn learn(&mut self, heard: &[f32; FRAME], sent: &[f32]) {
        if self.cfg.echo_on {
            self.echo.run(&mut heard.clone(), sent, self.cfg.echo_strength);
        }
    }

    pub fn echo(&mut self, io: &mut [f32], sent: &[f32]) {
        if self.cfg.echo_on {
            self.echo.run(io, sent, self.cfg.echo_strength);
        }
        if self.cfg.anti_howl {
            io.iter_mut().for_each(|v| *v = self.shift.run(*v));
        }
    }

    pub fn tone(&mut self, io: &mut [f32]) {
        let c = &self.cfg;
        let (at, re) = ((-1.0 / (c.attack_ms.max(0.5) * 0.001 * RATE)).exp(), (-1.0 / (c.release_ms.max(5.0) * 0.001 * RATE)).exp());
        let slope = 1.0 - 1.0 / c.ratio.max(1.0);
        let makeup = db(c.makeup_db);
        let mut deepest = 0f32;
        for v in io.iter_mut() {
            let mut x = *v;
            if c.eq_on {
                for b in &mut self.eq {
                    x = b.run(x);
                }
            }
            if c.comp_on {
                let over = (to_db(x.abs()) - c.threshold_db).max(0.0) * slope;
                let k = if over > self.env { at } else { re };
                self.env = over + (self.env - over) * k;
                deepest = deepest.max(self.env);
                x *= db(-self.env) * makeup;
            }
            *v = self.limit.run(x);
        }
        self.reduction = deepest;
    }
}

// ---------------------------------------------------------------- changement de fréquence

/// Demi-largeur du noyau, en échantillons de la plus lente des deux fréquences.
const HALF: usize = 24;
/// Points de la table par échantillon.
const FINE: usize = 256;

/// Lit un tampon à une autre fréquence, sans repliement, et rattrape en douceur l'écart entre deux horloges.
pub struct Resampler {
    /// Noyau pour t de 0 à `half`, en échantillons de la source.
    table: Vec<f32>,
    half: usize,
    hist: Vec<f32>,
    pos: f64,
    step: f64,
    /// Nombre d'échantillons de la source à garder d'avance.
    target: f64,
    fill: f64,
    primed: bool,
}

impl Resampler {
    pub fn new(from: u32, to: u32, ahead_ms: f64) -> Self {
        // Vers une fréquence plus basse, le noyau s'étale d'autant pour couper avant la moitié de la nouvelle.
        let stretch = (from as f64 / to as f64).max(1.0);
        let half = (HALF as f64 * stretch).ceil() as usize;
        let cut = 0.92 / stretch;
        let pi = std::f64::consts::PI;
        let table = (0..=half * FINE + 1)
            .map(|i| {
                let t = i as f64 / FINE as f64;
                let w = (t / half as f64).min(1.0);
                let a = pi * t * cut;
                let sinc = if a < 1e-9 { 1.0 } else { a.sin() / a };
                (cut * sinc * (0.42 + 0.5 * (pi * w).cos() + 0.08 * (2.0 * pi * w).cos())) as f32
            })
            .collect();
        let target = ahead_ms * from as f64 / 1000.0;
        Self { table, half, hist: vec![0.0; half * 2], pos: 0.0, step: from as f64 / to as f64, target, fill: target, primed: false }
    }

    /// Rend faux tant que la source n'a pas assez d'avance : `out` est alors du silence.
    pub fn read(&mut self, src: &mut std::collections::VecDeque<f32>, out: &mut [f32]) -> bool {
        let need = out.len() as f64 * self.step;
        let trim = |src: &mut std::collections::VecDeque<f32>| drop(src.drain(..src.len() - (self.target + need) as usize));
        if !self.primed {
            if (src.len() as f64) < self.target + need {
                out.fill(0.0);
                return false;
            }
            trim(src);
            self.primed = true;
            self.fill = self.target;
        } else if src.len() as f64 > self.target * 4.0 + need * 2.0 {
            trim(src);
            self.fill = self.target;
        }
        self.fill += (src.len() as f64 - need - self.fill) * 0.02;
        let bend = ((self.fill - self.target) / self.target.max(1.0) * 0.004).clamp(-0.004, 0.004);
        let step = self.step * (1.0 + bend);
        let len = self.hist.len();
        for n in 0..out.len() {
            self.pos += step;
            let take = self.pos as usize;
            self.pos -= take as f64;
            if src.len() < take {
                out[n..].fill(0.0);
                self.primed = false;
                self.hist.fill(0.0);
                return false;
            }
            // `take` reste petit : la carte la plus rapide donne 24 échantillons par point.
            self.hist.copy_within(take.., 0);
            for (h, v) in self.hist[len - take..].iter_mut().zip(src.drain(..take)) {
                *h = v;
            }
            let mut sum = 0f32;
            for (i, h) in self.hist.iter().enumerate() {
                let t = (i as f64 - (self.half as f64 - 1.0) - self.pos).abs() * FINE as f64;
                let k = (t as usize).min(self.half * FINE);
                let f = (t - k as f64) as f32;
                sum += h * (self.table[k] + (self.table[k + 1] - self.table[k]) * f);
            }
            out[n] = sum;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn rms(v: &[f32]) -> f32 {
        (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt()
    }

    /// Une fausse voix : bruit filtré par syllabes.
    fn voice(n: usize, seed: u64) -> Vec<f32> {
        let mut s = seed;
        let mut lp = 0f32;
        (0..n)
            .map(|i| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let w = ((s >> 40) as f32 / 8388608.0) - 1.0;
                lp += (w - lp) * 0.35;
                let t = i as f32 / RATE;
                let syl = (2.0 * PI * 3.1 * t + seed as f32).sin().max(0.0);
                lp * syl * 0.5
            })
            .collect()
    }

    fn call(near: &[f32], far: &[f32], delay: usize, level: f32, strength: Strength) -> Vec<f32> {
        let mut e = Echo::default();
        let mut out = vec![];
        for k in 0..far.len() / FRAME {
            let r = k * FRAME..(k + 1) * FRAME;
            let mut io: Vec<f32> = r.clone().map(|i| near[i] + if i >= delay { level * (far[i - delay] + 0.4 * if i > delay + 9 { far[i - delay - 9] } else { 0.0 }) } else { 0.0 }).collect();
            e.run(&mut io, &far[r], strength);
            out.extend(io);
        }
        out
    }

    #[test]
    fn le_retour_disparait() {
        let n = 8000 * 12;
        let far = voice(n, 3);
        for delay in [400, 1600, 3600] {
            let out = call(&vec![0.0; n], &far, delay, 0.4, Strength::Normal);
            let tail = n - 24000;
            let before = 0.4 * rms(&far[tail..]);
            let cut = to_db(before / rms(&out[tail..]));
            println!("retard {} ms : retour baissé de {cut:.1} dB", delay / 8);
            assert!(cut > 25.0, "{cut}");
        }
    }

    #[test]
    fn la_voix_de_l_auditeur_reste() {
        let n = 8000 * 14;
        let (far, near) = (voice(n, 3), voice(n, 11));
        let out = call(&near, &far, 1600, 0.3, Strength::Normal);
        let tail = 8000 * 8..n / FRAME * FRAME;
        let ratio = to_db(rms(&out[tail.clone()]) / rms(&near[tail.clone()]));
        let diff: Vec<f32> = tail.clone().map(|i| out[i] - near[i]).collect();
        let snr = to_db(rms(&near[tail]) / rms(&diff));
        println!("double parole : niveau {ratio:.1} dB, écart {snr:.1} dB sous la voix");
        assert!(ratio.abs() < 2.5 && snr > 8.0);
        // Sans rien envoyer, rien n'est touché.
        let out = call(&near, &vec![0.0; n], 1600, 0.3, Strength::Strong);
        assert_eq!(out[..8000], near[..8000]);
    }

    #[test]
    fn compresseur_et_limiteur() {
        let mut cfg = DspConfig { eq_on: false, makeup_db: 0.0, ..Default::default() };
        let run = |cfg: &DspConfig, amp: f32| {
            let mut c = Chain::new(cfg);
            let mut v: Vec<f32> = (0..8000).map(|i| amp * (2.0 * PI * 700.0 * i as f32 / RATE).sin()).collect();
            c.tone(&mut v);
            v[6000..].iter().fold(0f32, |m, x| m.max(x.abs()))
        };
        let (soft, loud) = (run(&cfg, db(-30.0)), run(&cfg, db(-6.0)));
        assert!((to_db(soft) + 30.0).abs() < 0.5, "sous le seuil, rien ne change : {}", to_db(soft));
        let want = -24.0 + 18.0 / 3.0;
        assert!((to_db(loud) - want).abs() < 2.0, "{} au lieu de {want}", to_db(loud));
        cfg.makeup_db = 24.0;
        assert!(run(&cfg, 1.0) <= 0.895);
    }

    #[test]
    fn egaliseur() {
        let c = DspConfig { low_cut: 200.0, low_db: 0.0, mid_db: 6.0, high_db: -6.0, ..Default::default() };
        assert!(eq_curve(&c, 60.0) < -18.0);
        assert!((eq_curve(&c, 1000.0) - 6.0).abs() < 1.0);
        assert!((eq_curve(&c, 3800.0) + 6.0).abs() < 1.2);
        let c = DspConfig { low_cut: 40.0, low_db: 6.0, mid_db: 0.0, high_db: 0.0, ..Default::default() };
        assert!((eq_curve(&c, 110.0) - 6.0).abs() < 1.2 && eq_curve(&c, 2500.0).abs() < 0.5);
    }

    #[test]
    fn changement_de_frequence() {
        let tone = |f: f32, rate: u32, n: usize| -> VecDeque<f32> { (0..n).map(|i| 0.5 * (2.0 * PI * f * i as f32 / rate as f32).sin()).collect() };
        let through = |f: f32, from: u32, to: u32| {
            let mut r = Resampler::new(from, to, 20.0);
            let mut src = tone(f, from, from as usize);
            let mut out = vec![0.0; to as usize / 2];
            assert!(r.read(&mut src, &mut out));
            let tail = out[to as usize / 8..].to_vec();
            to_db(rms(&tail) / 0.35355)
        };
        for (from, to) in [(8000, 48000), (8000, 44100), (48000, 8000), (44100, 8000), (16000, 8000)] {
            let g = through(1000.0, from, to);
            assert!(g.abs() < 0.3, "{from} vers {to} : {g} dB");
        }
        assert!(through(3300.0, 48000, 8000).abs() < 1.0);
        for f in [5000.0, 6500.0, 9000.0, 15000.0] {
            let g = through(f, 48000, 8000);
            assert!(g < -50.0, "{f} Hz se replie : {g} dB");
        }
        // L'image au-dessus de 4 kHz ne sort pas de la carte.
        let mut r = Resampler::new(8000, 48000, 20.0);
        let mut src = tone(1000.0, 8000, 8000);
        let mut out = vec![0.0; 24000];
        r.read(&mut src, &mut out);
        let t = &out[6000..];
        let bin = |f: f32| {
            let (mut re, mut im) = (0f32, 0f32);
            for (i, v) in t.iter().enumerate() {
                let w = 0.5 - 0.5 * (2.0 * PI * i as f32 / t.len() as f32).cos();
                let (s, c) = (2.0 * PI * f * i as f32 / 48000.0).sin_cos();
                re += v * w * c;
                im += v * w * s;
            }
            (re * re + im * im).sqrt()
        };
        assert!(to_db(bin(7000.0) / bin(1000.0)) < -55.0);
    }

    /// Deux cartes dont l'horloge diffère de 200 ppm : ni trou ni retard qui s'accumule.
    #[test]
    fn horloges_differentes() {
        for ppm in [-200.0, 200.0] {
            let mut r = Resampler::new(48000, 8000, 30.0);
            let mut src = VecDeque::new();
            let (mut due, mut holes, mut most) = (0f64, 0, 0);
            for k in 0..50 * 300 {
                due += 960.0 * (1.0 + ppm / 1e6);
                while due >= 1.0 {
                    src.push_back(0.1);
                    due -= 1.0;
                }
                let mut out = [0.0; FRAME];
                if !r.read(&mut src, &mut out) && k > 10 {
                    holes += 1;
                }
                most = most.max(src.len());
            }
            assert!(holes == 0 && most < 4800, "{ppm} : {holes} trous, {most}");
        }
    }
}
