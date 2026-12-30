//! Points de mix calculés d'après le son : Début, Next et durée du fondu. Extrait de RT One, pour le
//! bouton « Points auto » des propriétés.

use crate::app::App;
use crate::loudness::{measure, Measure, STEP};
use crate::model::{ItemKind, Marks, Song};
use std::sync::mpsc::{channel, Receiver, Sender};

/// D'où viennent les points de mix d'une chanson.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Points {
    /// Fiche d'avant le calcul automatique.
    #[default]
    Unknown,
    /// À calculer.
    Todo,
    /// Calculés, importés ou réglés à la main : le logiciel n'y touche plus de lui-même.
    Done,
}

impl Points {
    /// Écriture dans les fichiers CSV de la base.
    pub fn code(self) -> &'static str {
        match self {
            Points::Unknown => "",
            Points::Todo => "todo",
            Points::Done => "done",
        }
    }
    pub fn from_code(s: &str) -> Points {
        match s.trim() {
            "todo" => Points::Todo,
            "done" => Points::Done,
            _ => Points::Unknown,
        }
    }
}

/// Aucun point n'a été posé : la chanson passe du début à la fin du fichier.
pub fn unset(m: &Marks, duration: f64) -> bool {
    m.start < 0.001 && m.intro <= 0.0 && m.outro <= 0.0 && (m.end <= 0.0 || m.end >= duration - 0.05)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub next: f64,
    /// Son qui reste après Next, en secondes.
    pub tail: f64,
    /// Ce reste passe tel quel, sans fondu : une publicité ou une parole n'est jamais écourtée.
    pub rest: bool,
}

/// Ce que contient un fichier : la fin d'une chanson ne se cherche pas comme celle d'une publicité.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    Song,
    Jingle,
    Spot,
    Voice,
    File,
}

impl Class {
    /// `None` : pas de points à calculer. Un fond sonore tourne en boucle sur tout son fichier.
    pub fn of(k: ItemKind) -> Option<Class> {
        Some(match k {
            ItemKind::Song => Class::Song,
            ItemKind::Jingle => Class::Jingle,
            ItemKind::Spot => Class::Spot,
            ItemKind::File | ItemKind::Overlay => Class::File,
            k if k.is_voice() => Class::Voice,
            _ => return None,
        })
    }
}

impl Cue {
    /// Le fondu dure ce que dure la fin du son, sans dépasser le fondu par défaut : une fin nette reste nette.
    pub fn fade(&self, longest: f64) -> f64 {
        if self.rest {
            return 0.0;
        }
        (self.tail.max(0.1).min(longest.max(0.0)) * 100.0).round() / 100.0
    }
}

/// Volume moyen sur 0,4 s autour de chaque tranche.
fn smooth(level: &[f32]) -> Vec<f32> {
    let p: Vec<f64> = level.iter().map(|v| 10f64.powf(*v as f64 / 10.0)).collect();
    (0..p.len()).map(|i| (10.0 * (p[i.saturating_sub(4)..(i + 4).min(p.len())].iter().sum::<f64>() / 8.0).max(1e-12).log10()) as f32).collect()
}

pub fn cue(m: &Measure, class: Class) -> Option<Cue> {
    let vol = m.lufs;
    let song = class == Class::Song;
    if vol <= -60.0 || m.duration < if song { 3.0 } else { 0.3 } {
        return None;
    }
    let raw = &m.level;
    // Début : premier son audible suivi d'autres, un clic isolé ne compte pas ; puis l'attaque qui le précède.
    let first = (0..raw.len()).find(|&i| raw[i] > vol - 30.0 && raw[i + 1..].iter().take(10).filter(|v| **v > vol - 30.0).count() >= 3)?;
    let mut at = first;
    while at > 0 && first - at < 4 && raw[at - 1] > vol - 45.0 {
        at -= 1;
    }
    let start = at as f64 * STEP;

    let mut lv = smooth(raw);
    // Piste cachée : après 4 s de silence, la chanson est finie. Ailleurs, un blanc peut être voulu.
    let hush = (vol - 45.0).max(-65.0);
    let mut run = 0;
    for i in ((60.0 / STEP) as usize)..if song { lv.len() } else { 0 } {
        run = if lv[i] < hush { run + 1 } else { 0 };
        if run as f64 * STEP >= 4.0 {
            lv.truncate(i + 1 - run);
            break;
        }
    }
    // Volume de référence : celui de la chanson, corrigé par celui de ses 40 dernières secondes.
    let last = lv.iter().rposition(|v| *v > vol - 35.0)?;
    let mut end: Vec<f32> = lv[last.saturating_sub((40.0 / STEP) as usize)..=last].to_vec();
    end.sort_by(f32::total_cmp);
    let level = (vol + end[end.len() * 3 / 4]) / 2.0;
    let after = |min: f32| lv.iter().rposition(|v| *v > min).map(|i| (i + 1) as f64 * STEP);
    // Dernier son qui compte encore dans une parole ou une publicité.
    let full = after(vol - 25.0)?;
    let (next, rest) = match class {
        Class::Song => (after(level - 14.0)? - 0.13, false),
        Class::Jingle => (after(vol - 10.0)? - 0.13, false),
        Class::Spot | Class::Voice => (full, true),
        // Contenu inconnu : fondu seulement si le son s'éteint peu à peu, comme une chanson.
        Class::File => match after(level - 14.0)? {
            n if full - n >= 2.0 => (n - 0.13, false),
            _ => (full, true),
        },
    };
    let next = next.min(m.duration);
    if next < start + if song { 1.0 } else { 0.2 } {
        return None;
    }
    let sound = raw[..lv.len()].iter().rposition(|v| *v > vol - 35.0).map_or(next, |i| ((i + 1) as f64 * STEP).min(m.duration));
    let r = |v: f64| (v * 100.0).round() / 100.0;
    Some(Cue { start: r(start), next: r(next), tail: (sound - next).max(0.0), rest })
}

fn analyze(path: &str, class: Class) -> Option<(Cue, Measure)> {
    let m = measure(crate::audio::decoder(path, false)?)?;
    let mut c = cue(&m, class)?;
    if class == Class::Voice {
        // Comme pour une voix enregistrée ici : une respiration ou un clic de souris ne compte pas.
        let a = crate::audio::analyze_file(path)?;
        c.next = crate::audio::speech_end(&a.peaks, a.duration).clamp(c.start + 0.1, m.duration.max(c.start + 0.1));
    }
    Some((c, m))
}

/// Pose les points trouvés dans des repères existants : l'intro, le refrain et l'outro restent s'ils y tiennent.
pub fn place(m: &Marks, c: &Cue) -> Marks {
    let mut n = Marks { start: c.start, end: c.next, ..m.clone() };
    if n.intro <= n.start || n.intro >= n.end {
        n.intro = 0.0;
    }
    if n.refrain_in < n.start || n.refrain_out > n.end {
        (n.refrain_in, n.refrain_out) = (0.0, 0.0);
    }
    if n.outro <= n.start || n.outro >= n.end {
        n.outro = 0.0;
    }
    n
}

struct Found {
    id: u64,
    got: Option<(Cue, Measure)>,
}

/// Calcul demandé depuis les Propriétés.
pub struct AutoMix {
    tx: Sender<Found>,
    rx: Receiver<Found>,
    pub sheet_busy: bool,
}

impl Default for AutoMix {
    fn default() -> Self {
        let (tx, rx) = channel();
        AutoMix { tx, rx, sheet_busy: false }
    }
}

impl AutoMix {
    pub fn ask_sheet(&mut self, s: &Song, class: Class) {
        self.sheet_busy = true;
        let (tx, id, path) = (self.tx.clone(), s.id, s.path.clone());
        std::thread::spawn(move || {
            let got = std::panic::catch_unwind(|| analyze(&path, class)).ok().flatten();
            let _ = tx.send(Found { id, got });
        });
    }
}

impl App {
    pub fn poll_automix(&mut self) {
        while let Ok(f) = self.automix.rx.try_recv() {
            self.automix.sheet_busy = false;
            let longest = self.db.settings.default_fade;
            let Some(ps) = self.w.props.as_mut().filter(|p| p.song.id == f.id) else { continue };
            let Some((c, m)) = f.got else {
                self.status = t!("Points de mix : fichier introuvable ou illisible").into();
                continue;
            };
            ps.song.marks = place(&ps.song.marks, &c);
            ps.song.fade_out = c.fade(longest);
            ps.song.duration = m.duration;
            (ps.song.lufs, ps.song.peak) = (Some(m.lufs), Some(m.peak));
            ps.song.points = Points::Done;
            self.status = t!("Points de mix calculés").into();
        }
    }
}
