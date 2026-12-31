//! Tous les sons de ces fenêtres : ceux de RT One, reçus au fil de l'eau, et ceux de ce PC.
//!
//! Le chemin d'un fichier, tel que RT One l'écrit dans ses fiches et ses playlists, sert de nom partout.
//! Un fichier de ce PC doit avoir été annoncé par `add_local` : le même chemin peut exister ici et là-bas
//! sans être le même son.
//!
//! Un fil reçoit le fichier, un autre le décode à mesure : la forme d'onde se dessine pendant le
//! chargement, et une liaison coupée reprend où elle en était.

use rodio::Source;
use std::collections::HashMap;
use std::io::{BufReader, Error, ErrorKind, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

/// Trames par bloc de son décodé.
const BLOCK: usize = 8192;
/// Au-delà, la suite n'est pas gardée : une heure prend déjà 600 Mo.
const MAX_SECS: usize = 5400;
/// Essais de suite sans rien recevoir avant d'abandonner.
const TRIES: u32 = 6;
/// Sons gardés prêts à rejouer ; ceux qui servent en ce moment ne comptent pas.
const KEEP: usize = 6;

/// Son ouvert à partir d'un octet : le flux, et la taille du fichier entier.
pub type Opened = (Box<dyn Read + Send>, usize);

/// Refus de RT One (`code`), ou panne de liaison (zéro), qui vaut un nouvel essai.
#[derive(Clone, Debug)]
pub struct Refusal {
    pub code: u16,
    pub msg: String,
}

/// Ouvre le fichier de ce chemin à partir de l'octet voulu.
pub type Opener = Arc<dyn Fn(&str, usize) -> Result<Opened, Refusal> + Send + Sync>;

struct Kept {
    sound: Sound,
    used: Instant,
    born: Instant,
    told: bool,
}

#[derive(Default)]
struct Hub {
    open: Option<Opener>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    sounds: HashMap<String, Kept>,
    /// Chemin utilisé dans les fenêtres, et fichier de ce PC.
    locals: HashMap<String, String>,
    lengths: HashMap<String, f64>,
}

static HUB: LazyLock<Mutex<Hub>> = LazyLock::new(Default::default);

fn hub() -> MutexGuard<'static, Hub> {
    HUB.lock().unwrap_or_else(|e| e.into_inner())
}

/// Liaison à utiliser. `wake` est appelé quand un son avance.
pub fn connect(open: Opener, wake: impl Fn() + Send + Sync + 'static) {
    let mut h = hub();
    h.open = Some(open);
    h.wake = Some(Arc::new(wake));
    // Un son refusé ou interrompu mérite un nouvel essai.
    h.sounds.retain(|_, k| k.sound.error().is_none());
}

/// Autre serveur : ses fichiers n'ont rien à voir avec ceux d'avant.
pub fn forget() {
    let mut h = hub();
    let h = &mut *h;
    h.locals.retain(|p, f| p == f);
    h.sounds.retain(|p, _| h.locals.contains_key(p));
    h.lengths.clear();
}

/// Durées annoncées par RT One. Rend les chemins dont le son a été remplacé là-bas : ce qui en a été reçu ne vaut plus.
pub fn set_lengths(all: impl IntoIterator<Item = (String, f64)>) -> Vec<String> {
    let mut h = hub();
    let mut moved = vec![];
    for (p, d) in all.into_iter().filter(|(p, d)| !p.is_empty() && *d > 0.0) {
        if h.lengths.insert(p.clone(), d).is_some_and(|old| (old - d).abs() > 0.25) && !h.locals.contains_key(&p) {
            h.sounds.remove(&p);
            moved.push(p);
        }
    }
    moved
}

/// Durée connue sans avoir reçu le fichier entier.
pub fn known_length(path: &str) -> Option<f64> {
    let h = hub();
    h.sounds.get(path).and_then(|k| k.sound.length()).or_else(|| h.lengths.get(path).copied())
}

/// Annonce un fichier de ce PC.
pub fn add_local(path: &str) {
    let mut h = hub();
    h.locals.insert(path.into(), path.into());
    h.sounds.remove(path);
}

/// Le fichier envoyé à RT One y porte ce chemin : inutile de le redemander.
pub fn alias(remote: &str, local: &str) {
    let mut h = hub();
    if let Some(f) = h.locals.get(local).cloned() {
        h.locals.insert(remote.into(), f);
        // Un fichier remplacé là-bas sous le même nom : l'ancien son ne vaut plus.
        h.sounds.remove(remote);
    }
}

/// Fichier de ce PC qui porte ce chemin.
pub fn local_file(path: &str) -> Option<String> {
    hub().locals.get(path).cloned()
}

/// Le son de ce chemin, demandé s'il ne l'a pas encore été. Un son en échec est retenté après 10 s.
pub fn sound(path: &str) -> Option<Sound> {
    if path.trim().is_empty() {
        return None;
    }
    let mut h = hub();
    let now = Instant::now();
    if let Some(k) = h.sounds.get_mut(path) {
        k.used = now;
        if k.sound.error().is_none() || k.born.elapsed().as_secs() < 10 {
            return Some(k.sound.clone());
        }
    }
    let wake = h.wake.clone();
    let wake = move || {
        if let Some(w) = &wake {
            w()
        }
    };
    let sound = if let Some(f) = h.locals.get(path).cloned() {
        Sound::stream(move |from| open_file(&f, from), wake)
    } else {
        let (open, p) = (h.open.clone()?, path.to_string());
        Sound::stream(move |from| open(&p, from), wake)
    };
    h.sounds.insert(path.into(), Kept { sound: sound.clone(), used: now, born: now, told: false });
    // Les plus anciens laissent la place, sauf ceux d'une fenêtre ouverte.
    while h.sounds.len() > KEEP {
        let old = h.sounds.iter().filter(|(_, k)| k.used.elapsed().as_secs() >= 3).min_by_key(|(_, k)| k.used).map(|(p, _)| p.clone());
        let Some(p) = old else { break };
        h.sounds.remove(&p);
    }
    Some(sound)
}

fn open_file(f: &str, from: usize) -> Result<Opened, Refusal> {
    let run = || -> std::io::Result<Opened> {
        let mut r = std::fs::File::open(f)?;
        let len = r.metadata()?.len() as usize;
        r.seek(SeekFrom::Start(from as u64))?;
        Ok((Box::new(r), len))
    };
    run().map_err(|e| Refusal { code: 404, msg: format!("Fichier illisible : {e}") })
}

/// Échecs pas encore annoncés : chemin et raison.
pub fn errors() -> Vec<(String, String)> {
    let mut h = hub();
    h.sounds.iter_mut().filter(|(_, k)| !k.told).filter_map(|(p, k)| k.sound.error().map(|e| (k.told = true, (p.clone(), e)).1)).collect()
}

/// Son demandé il y a peu et qui arrive encore : chemin et part reçue.
pub fn loading() -> Option<(String, f32)> {
    let h = hub();
    let busy = |k: &&Kept| !k.sound.done() && k.used.elapsed().as_secs() < 2;
    h.sounds.iter().filter(|(_, k)| busy(k)).max_by_key(|(_, k)| k.born).map(|(p, k)| (p.clone(), k.sound.progress()))
}

#[derive(Default)]
struct Net {
    buf: Vec<u8>,
    total: Option<usize>,
    done: bool,
    error: Option<String>,
}

#[derive(Default)]
struct Pcm {
    rate: u32,
    blocks: Vec<Arc<[[i16; 2]]>>,
    frames: usize,
    peaks: Vec<f32>,
    /// Début du décodage, pour juger de la vitesse de la liaison.
    began: Option<Instant>,
    done: bool,
    error: Option<String>,
}

#[derive(Default)]
struct Inner {
    net: Mutex<Net>,
    more: Condvar,
    pcm: RwLock<Pcm>,
    cancel: AtomicBool,
}

/// Arrête la réception quand plus personne n'écoute ce son.
struct Life(Arc<Inner>);
impl Drop for Life {
    fn drop(&mut self) {
        self.0.cancel.store(true, Relaxed);
        self.0.more.notify_all();
    }
}

#[derive(Clone)]
pub struct Sound {
    i: Arc<Inner>,
    _life: Arc<Life>,
}

impl Sound {
    /// `open(n)` ouvre le fichier à partir de l'octet `n`. `wake` est appelé quand il y a du nouveau.
    pub fn stream(open: impl Fn(usize) -> Result<Opened, Refusal> + Send + 'static, wake: impl Fn() + Send + Clone + 'static) -> Self {
        let i = Arc::new(Inner::default());
        let (net, told) = (i.clone(), wake.clone());
        std::thread::spawn(move || {
            receive(&net, open);
            told();
        });
        Self::decode(i, wake)
    }

    fn decode(i: Arc<Inner>, wake: impl Fn() + Send + 'static) -> Self {
        let work = i.clone();
        std::thread::spawn(move || {
            // Un fichier qui fait échouer le décodeur est illisible, sans plus.
            let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode(&work, &wake))).unwrap_or(false);
            let lost = work.net.lock().ok().and_then(|n| n.error.clone());
            if let Ok(mut p) = work.pcm.write() {
                p.done = true;
                p.error = lost.or_else(|| (!ok || p.frames == 0).then(|| "format impossible à écouter ici".to_string()));
            }
            // Tout est décodé : le fichier reçu ne sert plus.
            if let Ok(mut n) = work.net.lock() {
                n.buf = vec![];
            }
            wake();
        });
        Sound { _life: Arc::new(Life(i.clone())), i }
    }

    fn pcm<R>(&self, f: impl FnOnce(&Pcm) -> R) -> R {
        f(&self.i.pcm.read().unwrap_or_else(|e| e.into_inner()))
    }
    /// Secondes prêtes à l'écoute.
    pub fn ready(&self) -> f64 {
        self.pcm(|p| p.frames as f64 / p.rate.max(1) as f64)
    }
    /// Longueur du fichier, connue une fois tout reçu.
    pub fn length(&self) -> Option<f64> {
        self.pcm(|p| p.done && p.frames > 0).then(|| self.ready())
    }
    pub fn done(&self) -> bool {
        self.pcm(|p| p.done)
    }
    pub fn error(&self) -> Option<String> {
        self.pcm(|p| p.error.clone())
    }
    /// Part du fichier déjà reçue.
    pub fn progress(&self) -> f32 {
        if self.done() {
            return 1.0;
        }
        self.i.net.lock().map_or(0.0, |n| n.total.map_or(0.0, |t| n.buf.len() as f32 / t.max(1) as f32))
    }
    /// Forme d'onde reçue jusqu'ici, au pas de `PEAKS_PER_SEC`.
    pub fn all_peaks(&self) -> Vec<f32> {
        self.pcm(|p| p.peaks.clone())
    }
    /// Attend la fin de la réception.
    pub fn wait_all(&self) {
        while !self.done() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    /// Attend qu'il y ait de quoi écouter depuis `at` sans coupure : quelques secondes d'avance et, sur une
    /// liaison lente, assez pour que la suite arrive avant qu'on en ait besoin.
    pub fn wait_for(&self, at: f64, length: Option<f64>) {
        while !self.done() {
            let (ready, secs) = (self.ready(), self.pcm(|p| p.began.map_or(0.0, |b| b.elapsed().as_secs_f64())));
            let ahead = ready - at.max(0.0);
            let left = length.map_or(0.0, |l| (l - ready).max(0.0));
            if ahead >= 2.0 && left * secs / ready.max(0.1) < ahead * 0.8 + if length.is_some() { 0.0 } else { 1.0 } {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    /// Lecture à partir de `at`. `None` si rien n'a pu être décodé.
    pub fn reader(&self, at: f64, back: Option<f64>) -> Option<Reader> {
        let (rate, frames) = self.pcm(|p| (p.rate, p.frames));
        if rate == 0 || frames == 0 {
            return None;
        }
        let mut i = (at.max(0.0) * rate as f64).round() as usize * 2;
        // En boucle : échantillon où il reprend une fois au bout.
        let back = back.map(|b| (b.max(0.0) * rate as f64).round() as usize * 2);
        if let Some(b) = back.filter(|_| self.done() && i >= frames * 2) {
            let b = if b < frames * 2 { b } else { 0 };
            i = b + (i - frames * 2) % (frames * 2 - b);
        }
        Some(Reader { sound: self.clone(), rate, back, i, k: usize::MAX, block: Arc::from([]) })
    }
}

/// Lit un son pendant qu'il arrive. Ce qui manque encore passe en silence, sans décaler la suite.
pub struct Reader {
    sound: Sound,
    rate: u32,
    back: Option<usize>,
    /// Rang de l'échantillon, deux par trame.
    i: usize,
    k: usize,
    block: Arc<[[i16; 2]]>,
}

impl Iterator for Reader {
    type Item = i16;
    fn next(&mut self) -> Option<i16> {
        let mut f = self.i / 2;
        if f / BLOCK != self.k || f % BLOCK >= self.block.len() {
            let (block, done, frames) = self.sound.pcm(|p| (p.blocks.get(f / BLOCK).cloned(), p.done, p.frames));
            match block {
                Some(b) if f < frames => (self.k, self.block) = (f / BLOCK, b),
                _ if !done => {
                    self.i += 1;
                    return Some(0);
                }
                _ if self.back.is_some() && frames > 0 => {
                    let b = self.back.map_or(0, |b| b / 2).min(frames - 1);
                    (self.i, f) = (b * 2 + self.i % 2, b);
                    (self.k, self.block) = (b / BLOCK, self.sound.pcm(|p| p.blocks.get(b / BLOCK).cloned())?);
                }
                _ => return None,
            }
        }
        let s = self.block[f % BLOCK][self.i % 2];
        self.i += 1;
        Some(s)
    }
    /// Un saut ne coûte rien.
    fn nth(&mut self, n: usize) -> Option<i16> {
        self.i += n;
        self.next()
    }
}

impl Source for Reader {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        2
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

fn receive(i: &Inner, open: impl Fn(usize) -> Result<Opened, Refusal>) {
    let end = |error: Option<String>| {
        if let Ok(mut n) = i.net.lock() {
            n.done = true;
            n.error = error;
        }
        i.more.notify_all();
    };
    let (mut have, mut fails) = (0usize, 0u32);
    let mut buf = vec![0u8; 32 * 1024];
    loop {
        if i.cancel.load(Relaxed) {
            return end(None);
        }
        let why = match open(have) {
            Ok((mut r, total)) => {
                if let Ok(mut n) = i.net.lock() {
                    n.total = Some(total);
                }
                if total == 0 {
                    return end(Some("fichier vide".to_string()));
                }
                loop {
                    if i.cancel.load(Relaxed) {
                        return end(None);
                    }
                    match r.read(&mut buf) {
                        Ok(0) => break "liaison coupée".to_string(),
                        Ok(k) => {
                            if let Ok(mut n) = i.net.lock() {
                                n.buf.extend_from_slice(&buf[..k]);
                            }
                            i.more.notify_all();
                            have += k;
                            fails = 0;
                        }
                        Err(e) if e.kind() == ErrorKind::Interrupted => {}
                        Err(e) => break e.to_string(),
                    }
                    if have >= total {
                        return end(None);
                    }
                }
            }
            // Un refus de RT One ne changera pas en insistant.
            Err(e) if e.code != 0 => return end(Some(e.msg)),
            Err(e) => e.msg,
        };
        fails += 1;
        if fails >= TRIES {
            return end(Some(format!("Son interrompu : {why}")));
        }
        std::thread::sleep(Duration::from_millis(300 * fails as u64));
    }
}

/// Lecture du fichier en cours de réception : attend les octets qui manquent.
struct Pipe {
    i: Arc<Inner>,
    pos: u64,
}

impl Pipe {
    fn total(&self) -> std::io::Result<u64> {
        let mut n = self.i.net.lock().map_err(|_| Error::other("réception"))?;
        while n.total.is_none() && !n.done && !self.i.cancel.load(Relaxed) {
            n = self.i.more.wait(n).map_err(|_| Error::other("réception"))?;
        }
        n.total.map(|t| t as u64).ok_or_else(|| Error::other("réception"))
    }
}

impl Read for Pipe {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let mut n = self.i.net.lock().map_err(|_| Error::other("réception"))?;
        while self.pos >= n.buf.len() as u64 {
            if self.i.cancel.load(Relaxed) || n.error.is_some() {
                return Err(Error::other("réception"));
            }
            if n.done {
                return Ok(0);
            }
            n = self.i.more.wait(n).map_err(|_| Error::other("réception"))?;
        }
        let from = &n.buf[self.pos as usize..];
        let k = from.len().min(out.len());
        out[..k].copy_from_slice(&from[..k]);
        self.pos += k as u64;
        Ok(k)
    }
}

impl Seek for Pipe {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let p = match to {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::Current(d) => self.pos as i64 + d,
            SeekFrom::End(d) => self.total()? as i64 + d,
        };
        self.pos = u64::try_from(p).map_err(|_| Error::from(ErrorKind::InvalidInput))?;
        Ok(self.pos)
    }
}

/// Décode tout le son. Faux si le format est inconnu.
fn decode(i: &Arc<Inner>, wake: &dyn Fn()) -> bool {
    let pipe = || Pipe { i: i.clone(), pos: 0 };
    let mut head = [0u8; 8];
    if pipe().read_exact(&mut head).is_err() {
        return false;
    }
    let mut out = Out { i, wake, block: Vec::with_capacity(BLOCK), peak: 0.0, seen: 0, rate: 0 };
    if &head[4..] == b"ftyp" {
        // Au fil de l'eau d'abord ; un fichier dont l'index est à la fin demande d'être reçu en entier.
        return mp4::decode(pipe(), false, &mut out).or_else(|| mp4::decode(pipe(), true, &mut out)).is_some();
    }
    let Ok(d) = rodio::Decoder::new(BufReader::with_capacity(64 * 1024, pipe())) else { return false };
    let (ch, rate) = (d.channels().max(1) as usize, d.sample_rate().max(1));
    let mut d = d.into_iter();
    out.start(rate);
    // Un son mono est doublé ; au-delà de deux canaux, seuls les deux premiers s'entendent.
    while let Some(l) = d.next() {
        let r = if ch > 1 { d.next().unwrap_or(l) } else { l };
        for _ in 2..ch {
            d.next();
        }
        if !out.push([l, r]) {
            break;
        }
    }
    out.flush();
    true
}

/// Range le son décodé par blocs, avec sa forme d'onde.
struct Out<'a> {
    i: &'a Inner,
    wake: &'a dyn Fn(),
    block: Vec<[i16; 2]>,
    peak: f32,
    seen: usize,
    rate: u32,
}

impl Out<'_> {
    fn start(&mut self, rate: u32) {
        self.rate = rate;
        if let Ok(mut p) = self.i.pcm.write() {
            p.rate = rate;
            p.began = Some(Instant::now());
        }
    }
    fn push(&mut self, f: [i16; 2]) -> bool {
        self.block.push(f);
        if self.block.len() < BLOCK {
            return true;
        }
        self.flush();
        self.seen < MAX_SECS * self.rate as usize && !self.i.cancel.load(Relaxed)
    }
    fn flush(&mut self) {
        let block = std::mem::replace(&mut self.block, Vec::with_capacity(BLOCK));
        if block.is_empty() {
            return;
        }
        let mut peaks = vec![];
        let slot = |frame: usize| (frame as f64 / self.rate as f64 * crate::audio::PEAKS_PER_SEC) as usize;
        for f in &block {
            self.peak = self.peak.max(f[0].unsigned_abs().max(f[1].unsigned_abs()) as f32 / 32768.0);
            self.seen += 1;
            if slot(self.seen) != slot(self.seen - 1) {
                peaks.push(std::mem::take(&mut self.peak));
            }
        }
        if let Ok(mut p) = self.i.pcm.write() {
            p.frames += block.len();
            p.peaks.extend(peaks);
            p.blocks.push(block.into());
        }
        (self.wake)();
    }
}

/// M4A : rodio 0.20 n'annonce pas la taille du fichier à symphonia, qui en a besoin pour ce format.
/// Même contournement que `mp4.rs` dans RT One.
mod mp4 {
    use super::*;
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
    use symphonia::core::errors::Error as Bad;
    use symphonia::core::io::{MediaSource, MediaSourceStream};
    use symphonia::core::probe::Hint;

    struct Src(Pipe, bool);
    impl Read for Src {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(out)
        }
    }
    impl Seek for Src {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.0.seek(to)
        }
    }
    impl MediaSource for Src {
        fn is_seekable(&self) -> bool {
            self.1
        }
        fn byte_len(&self) -> Option<u64> {
            self.0.total().ok()
        }
    }

    pub fn decode(pipe: Pipe, seek: bool, out: &mut Out) -> Option<()> {
        let mut hint = Hint::new();
        hint.with_extension("m4a");
        let stream = MediaSourceStream::new(Box::new(Src(pipe, seek)), Default::default());
        let mut format = symphonia::default::get_probe().format(&hint, stream, &Default::default(), &Default::default()).ok()?.format;
        let known = |t: &&symphonia::core::formats::Track| t.codec_params.codec != CODEC_TYPE_NULL && symphonia::default::get_codecs().get_codec(t.codec_params.codec).is_some();
        let track = format.tracks().iter().find(known)?;
        let (id, params) = (track.id, track.codec_params.clone());
        let mut dec = symphonia::default::get_codecs().make(&params, &DecoderOptions::default()).ok()?;
        'all: while let Ok(packet) = format.next_packet() {
            if packet.track_id() != id {
                continue;
            }
            match dec.decode(&packet) {
                Ok(d) if d.frames() > 0 => {
                    let spec = *d.spec();
                    if out.rate == 0 {
                        out.start(spec.rate);
                    }
                    let mut buf = SampleBuffer::<i16>::new(d.capacity() as u64, spec);
                    buf.copy_interleaved_ref(d);
                    for f in buf.samples().chunks_exact(spec.channels.count().max(1)) {
                        if !out.push([f[0], *f.get(1).unwrap_or(&f[0])]) {
                            break 'all;
                        }
                    }
                }
                Ok(_) | Err(Bad::DecodeError(_)) => {}
                Err(_) => break,
            }
        }
        out.flush();
        (out.seen > 0).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une minute de son, envoyée lentement puis coupée une fois : tout arrive, et chaque position est la bonne.
    #[test]
    fn son_recu_au_fil_de_l_eau() {
        let spec = hound::WavSpec { channels: 2, sample_rate: 8000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut wav = std::io::Cursor::new(vec![]);
        let mut w = hound::WavWriter::new(&mut wav, spec).unwrap();
        (0..60 * 8000i32).for_each(|i| (0..2).for_each(|c| w.write_sample((i / 20 + c) as i16).unwrap()));
        w.finalize().unwrap();
        let data: Arc<[u8]> = wav.into_inner().into();
        struct Slow(Arc<[u8]>, usize, usize);
        impl Read for Slow {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(Duration::from_millis(4));
                let n = out.len().min(self.0.len().min(self.2) - self.1.min(self.0.len().min(self.2)));
                out[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
                self.1 += n;
                Ok(n)
            }
        }
        let all = data.clone();
        connect(Arc::new(move |p, from| {
            if p != "C:/Musique/a.wav" {
                return Err(Refusal { code: 404, msg: "Son inconnu".into() });
            }
            // La première liaison tombe au tiers du fichier.
            let end = if from == 0 { all.len() / 3 } else { usize::MAX };
            Ok((Box::new(Slow(all.clone(), from, end)), all.len()))
        }), || {});
        let s = sound("C:/Musique/a.wav").unwrap();
        s.wait_for(1.0, Some(60.0));
        assert!(!s.done(), "l'écoute doit partir avant la fin de la réception");
        let mut r = s.reader(1.0, None).unwrap();
        assert_eq!((r.next(), r.next()), (Some(400), Some(401)));
        s.wait_all();
        assert!(s.error().is_none() && (s.length().unwrap() - 60.0).abs() < 0.001);
        assert_eq!(s.all_peaks().len(), 1200);
        let mut r = s.reader(50.0, None).unwrap();
        assert_eq!((r.next(), r.nth(1)), (Some(20000), Some(20000)));
        assert_eq!(s.reader(59.0, None).unwrap().count(), 16000);
        assert_eq!(s.reader(61.0, Some(0.0)).unwrap().next(), Some(400));
        // Au bout, il reprend à l'Intro et non au début.
        assert_eq!(s.reader(61.0, Some(20.0)).unwrap().next(), s.reader(21.0, None).unwrap().next());
        let d = crate::audio::analyze_file("C:/Musique/a.wav").unwrap();
        assert!(d.real && (d.duration - 60.0).abs() < 0.001);
        // Une autre durée annoncée pour ce chemin : le son est redemandé.
        let len = |d| set_lengths([("C:/Musique/a.wav".to_string(), d)]);
        assert!(len(60.0).is_empty() && len(60.1).is_empty());
        assert_eq!(len(42.0), ["C:/Musique/a.wav"]);
        assert!(!hub().sounds.contains_key("C:/Musique/a.wav"));
        // Un refus est annoncé une fois, sans insister.
        let bad = sound("C:/Musique/absent.wav").unwrap();
        bad.wait_all();
        assert_eq!(errors(), vec![("C:/Musique/absent.wav".to_string(), "Son inconnu".to_string())]);
        assert!(errors().is_empty() && crate::audio::decoder("C:/Musique/absent.wav", false).is_none());
    }
}
