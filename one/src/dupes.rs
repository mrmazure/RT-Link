//! Ajout de chansons : lecture des étiquettes du fichier et recherche des doublons déjà dans la base.
//!
//! Deux chansons sont les mêmes quand l'interprète et le titre disent la même chose une fois les accents, la casse, la
//! ponctuation et l'année mis de côté. Tout ce qui annonce une autre version (« Live », « Remix », « Acoustic »...)
//! reste dans le titre et les sépare. Les différences douteuses ne comptent que si les durées concordent.

use crate::model::Song;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Ce que dit le fichier lui-même.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub year: i32,
}

pub fn read_tags(path: &str) -> Option<Tags> {
    // Un fichier abîmé ne doit pas arrêter tout l'ajout.
    std::panic::catch_unwind(|| {
        use lofty::prelude::*;
        let opts = lofty::config::ParseOptions::new().read_properties(false).read_cover_art(false);
        let file = lofty::probe::Probe::open(path).ok()?.guess_file_type().ok()?.options(opts).read().ok()?;
        let text = |f: &dyn Fn(&lofty::tag::Tag) -> Option<String>| {
            let all = file.primary_tag().into_iter().chain(file.tags());
            all.filter_map(f).map(|s| s.trim_matches(['\0', ' ']).to_string()).find(|s| !s.is_empty()).unwrap_or_default()
        };
        let artist = text(&|t| t.artist().map(|s| s.replace('\0', ", ")));
        let nobody = ["unknown artist", "unknown", "artiste inconnu", "various artists", "various", "divers"].contains(&artist.to_lowercase().as_str());
        Some(Tags {
            artist: if nobody { String::new() } else { artist },
            title: text(&|t| t.title().map(|s| s.to_string())),
            album: text(&|t| t.album().map(|s| s.to_string())),
            year: file.tags().iter().filter_map(|t| t.year()).find(|y| (1900..=2100).contains(y)).unwrap_or(0) as i32,
        })
    })
    .ok()
    .flatten()
}

/// Interprète, titre et année à retenir pour un nouveau fichier. Le nom du fichier passe d'abord ; l'étiquette prend le
/// relais quand il ne dit pas tout, ou qu'il est écrit « Titre - Interprète ».
pub fn best_names(file: (String, String, i32), tags: &Tags) -> (String, String, i32) {
    let (artist, title, year) = file;
    let year = if year > 0 { year } else { tags.year };
    if tags.artist.is_empty() || tags.title.is_empty() {
        let artist = if artist.is_empty() { tags.artist.clone() } else { artist };
        return (artist, title, year);
    }
    let swapped = matches!((name(&title, &artist, year), name(&tags.artist, &tags.title, tags.year)), (Some(a), Some(b)) if a.same_words(&b));
    if artist.is_empty() || swapped {
        return (tags.artist.clone(), tags.title.clone(), year);
    }
    (artist, title, year)
}

/// Un interprète et un titre, ramenés à ce qui les distingue vraiment.
#[derive(Clone, Debug, PartialEq)]
pub struct Name {
    /// Mots des interprètes, invités compris.
    who: BTreeSet<String>,
    /// Les mêmes, collés dans l'ordre : « AC/DC » et « ACDC ».
    flat: String,
    title: String,
    /// Mentions qui n'annoncent pas une autre version : « Remastered 2011 », « Radio Edit »...
    aside: String,
}

/// Minuscules, sans accents ni ponctuation, coupées en mots.
fn words(s: &str) -> Vec<String> {
    let mut out = String::with_capacity(s.len());
    let low = s.to_lowercase();
    let mut last = ' ';
    let mut it = low.chars().peekable();
    while let Some(c) = it.next() {
        let inside = last.is_alphanumeric() && it.peek().is_some_and(|n| n.is_alphanumeric());
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => out.push('a'),
            'ç' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            // « P!nk », « Ke$ha »
            '!' if inside => out.push('i'),
            '$' if inside => out.push('s'),
            '\'' | '’' | '‘' | '´' | '`' | '\u{301}' | '\u{300}' | '\u{302}' | '\u{308}' | '\u{327}' => {}
            c if c.is_alphanumeric() => out.push(c),
            _ => out.push(' '),
        }
        last = c;
    }
    out.split_whitespace().map(String::from).collect()
}

/// Mots de liaison, sans lesquels les noms se comparent mieux. Un nom qui n'a rien d'autre les garde.
fn without(mut w: Vec<String>, drop: &[&str]) -> Vec<String> {
    if w.iter().any(|x| !drop.contains(&x.as_str())) {
        w.retain(|x| !drop.contains(&x.as_str()));
    }
    w
}

fn is_guest(w: &str) -> bool {
    matches!(w, "feat" | "ft" | "featuring" | "feats")
}

fn is_year(w: &str) -> bool {
    w.len() == 4 && w.parse::<i32>().is_ok_and(|y| (1900..=2100).contains(&y))
}

/// Mention sans importance pour reconnaître une chanson.
fn harmless(w: &[String]) -> bool {
    const FREE: [&str; 27] = [
        "official", "officiel", "officielle", "video", "clip", "audio", "lyrics", "lyric", "paroles", "music", "hd", "hq", "4k", "remaster",
        "remastered", "remasterise", "remasterisee", "digital", "digitally", "stereo", "original", "originale", "album", "single", "radio", "visualizer", "bonus",
    ];
    // Ces mots-là ne disent rien seuls, mais « Mix » ou « Edit » seul annonce une autre version.
    const WITH: [&str; 5] = ["edit", "version", "mix", "track", "the"];
    !w.is_empty() && w.iter().all(|x| FREE.contains(&x.as_str()) || WITH.contains(&x.as_str()) || is_year(x)) && w.iter().any(|x| FREE.contains(&x.as_str()))
}

/// Coupe un titre : ce qui est hors parenthèses, puis chaque parenthèse et chaque suite « - ... ».
fn pieces(title: &str) -> (String, Vec<String>) {
    // « (I Can't Get No) Satisfaction » : une parenthèse au début se lit avec la suite.
    if let Some((a, b)) = title.trim_start().strip_prefix('(').and_then(|r| r.split_once(')')).filter(|(_, b)| !b.trim().is_empty()) {
        return pieces(&format!("{a} {b}"));
    }
    let (mut out, mut asides, mut cur, mut depth) = (String::new(), vec![], String::new(), 0);
    for c in title.chars() {
        match c {
            '(' | '[' => {
                depth += 1;
                if depth > 1 {
                    cur.push(' ');
                }
            }
            ')' | ']' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    asides.push(std::mem::take(&mut cur));
                    out.push(' ');
                }
            }
            c if depth > 0 => cur.push(c),
            c => out.push(c),
        }
    }
    if !cur.trim().is_empty() {
        asides.push(cur);
    }
    let mut parts = out.split(" - ").map(String::from).collect::<Vec<_>>();
    let head = parts.remove(0);
    parts.extend(asides);
    (head, parts)
}

/// `None` : pas de titre, rien à comparer.
pub fn name(artist: &str, title: &str, year: i32) -> Option<Name> {
    const TIES: [&str; 13] = ["and", "et", "the", "x", "vs", "with", "avec", "feat", "ft", "featuring", "feats", "y", "und"];
    let mut who = words(artist);
    let (head, parts) = pieces(title);
    let mut head = words(&head);
    // L'année suit le titre dans les bases venues de MB Studio.
    if head.len() > 1 && year > 0 && head.last().is_some_and(|w| *w == year.to_string()) {
        head.pop();
    }
    if let Some(i) = head.iter().position(|w| is_guest(w)).filter(|i| *i > 0) {
        who.extend(head.split_off(i).into_iter().skip(1));
    }
    // « Titre Official Video », sans parenthèses.
    if let Some(i) = head.iter().position(|w| w.starts_with("offici")).filter(|i| *i > 0 && harmless(&head[*i..])) {
        head.truncate(i);
    }
    let mut text = head;
    let mut aside = String::new();
    for p in parts {
        let mut w = words(&p);
        if w.is_empty() || (w.len() == 1 && is_year(&w[0])) {
            continue;
        }
        if is_guest(&w[0]) || matches!(w[0].as_str(), "with" | "avec") {
            who.extend(w.into_iter().skip(1));
        } else if harmless(&w) {
            aside += &w.concat();
        } else {
            w.retain(|x| x != "version");
            text.extend(w);
        }
    }
    if text.is_empty() {
        text = words(title);
    }
    for w in &mut text {
        if matches!(w.as_str(), "pt" | "partie") {
            *w = "part".into();
        }
    }
    let title = without(text, &["the", "and", "et", "n"]).concat();
    if title.is_empty() {
        return None;
    }
    let who = without(who, &TIES);
    Some(Name { flat: who.concat(), who: who.into_iter().collect(), title, aside })
}

/// Une seule lettre d'écart, ailleurs qu'à la fin : « Good Time » et « Good Times » sont deux titres.
fn typo(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (a, b) = if a.len() > b.len() { (b, a) } else { (a, b) };
    let digits = |v: &[char]| v.iter().filter(|c| c.is_ascii_digit()).collect::<String>();
    if a.len() < 7 || b.len() - a.len() > 1 || a.last() != b.last() || digits(&a) != digits(&b) {
        return false;
    }
    let i = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    a[(i + (a.len() == b.len()) as usize).min(a.len())..] == b[(i + 1).min(b.len())..]
}

impl Name {
    fn same_who(&self, o: &Name) -> bool {
        self.flat == o.flat || self.who == o.who
    }
    fn same_words(&self, o: &Name) -> bool {
        self.title == o.title && self.same_who(o)
    }
    /// `gap` : écart des durées, `None` si l'une est inconnue.
    fn same(&self, o: &Name, gap: Option<f64>) -> bool {
        let near = |t: f64| gap.is_some_and(|g| g <= t);
        let who = self.same_who(o);
        if self.title == o.title && who {
            return if self.who.is_empty() { near(2.0) } else { self.aside == o.aside || gap.is_none() || near(20.0) };
        }
        if self.who.is_empty() || o.who.is_empty() {
            return false;
        }
        if self.title == o.title {
            // Un invité oublié, ou une faute de frappe dans le nom.
            return (near(5.0) && (self.who.is_subset(&o.who) || o.who.is_subset(&self.who))) || (near(3.0) && typo(&self.flat, &o.flat));
        }
        who && near(3.0) && typo(&self.title, &o.title)
    }
}

fn path_key(p: &str) -> String {
    p.trim().replace('/', "\\").to_lowercase()
}

/// Noms possibles d'une chanson de la base.
fn known_names(s: &Song) -> Vec<Name> {
    let mut v: Vec<Name> = name(&s.artist, &s.title, s.year).into_iter().collect();
    if s.year > 0 {
        // « Disco 2000 » : l'année fait partie du titre.
        v.extend(name(&s.artist, &format!("{} {}", s.title, s.year), 0));
        v.dedup();
    }
    // Fiche incomplète, ou titre coupé à 60 lettres par MB Studio : le nom du fichier en dit plus.
    if s.artist.trim().is_empty() || s.title.trim().is_empty() || s.title.chars().count() >= 58 {
        let (a, t, y) = crate::editors::parse_file_name(&s.path.replace('\\', "/"));
        v.extend(name(&a, &t, y));
    }
    v
}

/// Chanson trouvée dans un fichier à ajouter.
#[derive(Clone, Debug)]
pub struct Found {
    pub song: Song,
    pub tags: Tags,
}

impl Found {
    fn names(&self) -> Vec<Name> {
        let s = &self.song;
        let mut v: Vec<Name> = name(&s.artist, &s.title, s.year).into_iter().collect();
        if s.year > 0 {
            v.extend(name(&s.artist, &format!("{} {}", s.title, s.year), 0));
        }
        if !self.tags.artist.is_empty() {
            if let Some(t) = name(&self.tags.artist, &self.tags.title, self.tags.year) {
                // Nom et étiquette du même titre, dont un seul précise « Live » ou « Remix » : lui seul compte.
                let rest = |a: &str, b: &str| a.len() > b.len() && a.starts_with(b);
                if v.iter().all(|n| !rest(&n.title, &t.title)) {
                    v.retain(|n| !rest(&t.title, &n.title));
                    v.push(t);
                }
            }
        }
        v
    }
}

/// La base, rangée pour y retrouver une chanson sans la parcourir en entier.
#[derive(Default)]
pub struct Index {
    paths: HashMap<String, Vec<(u64, f64)>>,
    /// Fichiers d'un autre PC : le même nom et la même durée désignent le même fichier, où qu'il soit rangé.
    far: bool,
    names: Vec<(u64, f64, Name)>,
    by_title: HashMap<String, Vec<usize>>,
    by_artist: HashMap<String, Vec<usize>>,
}

impl Index {
    pub fn new(songs: &[Song]) -> Self {
        Self::build(songs, false)
    }
    pub fn build(songs: &[Song], far: bool) -> Self {
        let mut x = Index { far, ..Default::default() };
        songs.iter().for_each(|s| x.add(s));
        x
    }
    pub fn add(&mut self, s: &Song) {
        if !s.path.trim().is_empty() {
            self.paths.entry(self.file_key(&s.path)).or_default().push((s.id, s.duration));
        }
        for n in known_names(s) {
            let i = self.names.len();
            self.by_title.entry(n.title.clone()).or_default().push(i);
            self.by_artist.entry(n.flat.clone()).or_default().push(i);
            self.names.push((s.id, s.duration, n));
        }
    }
    fn file_key(&self, path: &str) -> String {
        let k = path_key(path);
        if self.far { k.rsplit('\\').next().unwrap_or_default().to_string() } else { k }
    }
    /// Chanson de la base qui joue déjà ce même fichier.
    pub fn file(&self, s: &Song) -> Option<u64> {
        let l = self.paths.get(&self.file_key(&s.path))?;
        l.iter().find(|(_, d)| !self.far || (*d > 0.0 && (d - s.duration).abs() < 0.1)).map(|x| x.0)
    }
    /// Chanson de la base qui est la même que celle-ci ; la plus ressemblante s'il y en a plusieurs.
    /// Vrai quand les noms disent exactement la même chose, faux quand une oreille humaine est utile.
    pub fn twin(&self, f: &Found) -> Option<(u64, bool)> {
        let len = f.song.duration;
        let none = vec![];
        let mut best: Option<(bool, f64, u64)> = None;
        let mut keep = |exact: bool, gap: Option<f64>, id: u64| {
            let g = gap.unwrap_or(1e6);
            if best.is_none_or(|(e, d, _)| (exact, -g) > (e, -d)) {
                best = Some((exact, g, id));
            }
        };
        let gap = |d: f64| (d > 0.0 && len > 0.0).then(|| (d - len).abs());
        for n in f.names() {
            let lists = [self.by_title.get(&n.title), self.by_artist.get(&n.flat)].map(|l| l.unwrap_or(&none));
            for (id, d, o) in lists.into_iter().flatten().map(|i| &self.names[*i]) {
                if n.same(o, gap(*d)) {
                    keep(n.same_words(o) && n.aside == o.aside, gap(*d), *id);
                }
            }
        }
        // « Titre - Interprète » d'un côté, « Interprète - Titre » de l'autre.
        if let Some(n) = name(&f.song.title, &f.song.artist, 0) {
            for (id, d, _) in self.by_title.get(&n.title).unwrap_or(&none).iter().map(|i| &self.names[*i]).filter(|x| n.same_words(&x.2)) {
                keep(false, gap(*d), *id);
            }
        }
        best.map(|b| (b.2, b.0))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice {
    Keep,
    Replace,
    Both,
}

pub struct Dupe {
    pub new: Song,
    /// Chanson de la base.
    pub old: u64,
    pub sure: bool,
    pub choice: Choice,
}

/// Fichiers trouvés, comparés à la base : à ajouter (avec leur numéro), à demander, et chansons qui y sont déjà.
pub fn sort(found: Vec<Found>, mut known: Index, mut new_id: impl FnMut() -> u64) -> (Vec<Song>, Vec<Dupe>, Vec<u64>) {
    let (mut fresh, mut dupes, mut same) = (vec![], vec![], vec![]);
    for f in found {
        if let Some(id) = known.file(&f.song) {
            same.push(id);
        } else if let Some((old, sure)) = known.twin(&f) {
            dupes.push(Dupe { new: f.song, old, sure, choice: Choice::Keep });
        } else {
            let s = Song { id: new_id(), ..f.song };
            known.add(&s);
            fresh.push(s);
        }
    }
    (fresh, dupes, same)
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Show {
    #[default]
    All,
    Fresh,
    Known,
}

/// Ce que montre la liste après un ajout : les nouvelles, et celles que la base avait déjà.
#[derive(Clone, Debug, Default)]
pub struct Recent {
    pub fresh: HashSet<u64>,
    pub known: HashSet<u64>,
    pub show: Show,
}

impl Recent {
    pub fn has(&self, id: u64) -> bool {
        let (f, k) = (self.fresh.contains(&id), self.known.contains(&id));
        match self.show {
            Show::All => f || k,
            Show::Fresh => f,
            Show::Known => k,
        }
    }
    pub fn put(&mut self, fresh: impl IntoIterator<Item = u64>, known: impl IntoIterator<Item = u64>) {
        self.fresh.extend(fresh);
        self.known.extend(known.into_iter().filter(|id| !self.fresh.contains(id)));
        self.known.retain(|id| !self.fresh.contains(id));
        if self.fresh.is_empty() || self.known.is_empty() {
            self.show = Show::All;
        }
    }
}

/// Fiche existante qui joue désormais le nouveau fichier : infos, réglages et passages restent.
pub fn replaced(old: &Song, new: &Song) -> Song {
    let mut s = Song { path: new.path.clone(), duration: new.duration, ..old.clone() };
    // Au dixième près c'est le même son : ses points de mix restent justes.
    if (old.duration - new.duration).abs() > 0.1 || crate::automix::unset(&old.marks, old.duration) {
        (s.marks, s.fade_out, s.points, s.lufs, s.peak) = (new.marks.clone(), new.fade_out, new.points, None, None);
    }
    if s.album.is_empty() {
        s.album = new.album.clone();
    }
    if s.year == 0 {
        s.year = new.year;
    }
    s
}
