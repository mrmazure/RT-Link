//! Données de la station : base musicale, playlists, publicité, événements, réglages.
//! Copie de RT One, sans rien de ce qui touche à ses fichiers de données : RT Link reçoit tout par la liaison.

use serde::{Deserialize, Serialize};

pub const DAYS_SHORT: [&str; 7] = [k!("Lun"), k!("Mar"), k!("Mer"), k!("Jeu"), k!("Ven"), k!("Sam"), k!("Dim")];

/// Points de mix d'une chanson, en secondes depuis le début du fichier.
/// (Start, Intro, Ritin, Ritout, Outro, End, Fade out)
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub start: f64,
    pub intro: f64,
    pub refrain_in: f64,
    pub refrain_out: f64,
    /// 0 = pas d'outro. Sur une chanson : repère où le chanteur s'arrête (zone où un voice track
    /// peut parler), ne déclenche pas la chanson suivante. Sur une voix : calage de l'intro suivante.
    pub outro: f64,
    pub end: f64,
    /// Fondu d'entrée : durée de la montée du volume à partir du Début (s) ; 0 = départ net.
    #[serde(default)]
    pub fade_in: f64,
}

impl Marks {
    /// Un point lié au chant est posé. Le calcul automatique ne trouve que Début et Next : il ne dit rien de la voix.
    pub fn sung(&self) -> bool {
        self.intro > 0.0 || self.refrain_in > 0.0 || self.refrain_out > 0.0 || self.outro > 0.0
    }
    /// Intro d'une chanson à afficher. Zéro : la voix commence tout de suite. `None` : on ne sait pas.
    pub fn intro_shown(&self) -> Option<f64> {
        self.sung().then(|| if self.intro > 0.0 { (self.intro - self.start).max(0.0) } else { 0.0 })
    }
    /// Outro d'une chanson à afficher. Zéro : la voix va jusqu'à la fin. `None` : on ne sait pas.
    pub fn outro_shown(&self) -> Option<f64> {
        self.sung().then(|| if self.outro > 0.0 { (self.end - self.outro).max(0.0) } else { 0.0 })
    }
}

/// Volume pendant un fondu d'entrée de `len` secondes, `t` secondes après le Début : montée douce de 0 à 1.
pub fn fade_in_gain(t: f64, len: f64) -> f64 {
    if len <= 0.05 { 1.0 } else { FadeCurve::SCurve.gain(1.0 - t / len) }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Song {
    pub id: u64,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub path: String,
    pub category: String,
    pub genre: String,
    pub style: String,
    pub genre3: String,
    pub language: String,
    pub year: i32,
    /// Appréciation 1..10 (tri interne / filtre du générateur)
    pub rating: u8,
    /// Poids 0..10 (plus proche de 10 = plus de chances d'être générée)
    pub weight: u8,
    pub bpm: f32,
    pub marks: Marks,
    pub duration: f64,
    /// Fondu de sortie en secondes après le point de mix (« Fade out +2,5 sec. »)
    pub fade_out: f64,
    pub liner: String,
    pub hours: Vec<bool>,
    pub days: Vec<bool>,
    /// Mois permis, à partir de janvier.
    pub months: Vec<bool>,
    pub active_from: String,
    pub expiration: String,
    pub plays: u32,
    pub last_play: i64,
    /// Date d'ajout dans la base ; 0 = inconnue.
    pub added: i64,
    pub comment: String,
    pub hitlist: bool,
    /// Durée personnalisée en jours (0 = durée par défaut dans Configuration)
    pub hit_days: u32,
    /// Date de fin de la rotation hits (AAAA-MM-JJ)
    pub hit_until: String,
    pub enabled: bool,
    pub lufs: Option<f32>,
    pub peak: Option<f32>,
    pub points: crate::automix::Points,
}

impl Default for Song {
    fn default() -> Self {
        Song {
            id: 0,
            artist: String::new(),
            title: String::new(),
            album: String::new(),
            path: String::new(),
            category: "Récurrent".into(),
            genre: "Pop".into(),
            style: String::new(),
            genre3: String::new(),
            language: "Français".into(),
            year: 2020,
            rating: 5,
            weight: 5,
            bpm: 0.0,
            marks: Marks::default(),
            duration: 0.0,
            fade_out: 0.0,
            liner: String::new(),
            hours: vec![true; 24],
            days: vec![true; 7],
            months: vec![true; 12],
            active_from: String::new(),
            expiration: String::new(),
            plays: 0,
            last_play: 0,
            added: 0,
            comment: String::new(),
            hitlist: false,
            hit_days: 0,
            hit_until: String::new(),
            enabled: true,
            lufs: None,
            peak: None,
            points: Default::default(),
        }
    }
}

impl Song {
    pub fn display(&self) -> String {
        if self.year > 0 {
            format!("{} - {} {}", self.artist, self.title, self.year)
        } else {
            format!("{} - {}", self.artist, self.title)
        }
    }
    pub fn file_name(&self) -> String {
        match last_name(&self.path) {
            "" => format!("{} - {}.mp3", self.artist, self.title),
            n => n.to_string(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Song,
    File,
    Jingle,
    Spot,
    VoiceTrack,
    VoiceIntro,
    VoiceOutro,
    Bed,
    /// Fichier audio (ex. virgule sonore) joué en séquence sans couper le tapis.
    Overlay,
    Delay,
    TimeAnnounce,
    Command,
    SequenceMarker,
    /// Flux externe (webradio), adresse dans `path`.
    Stream,
    /// Modèle intégré, dont le contenu n'est généré qu'à l'antenne.
    Template,
    /// Commentaire libre affiché comme indication pour l'animateur (ignoré à la lecture).
    Comment,
}

impl ItemKind {
    pub fn label(&self) -> &'static str {
        crate::i18n::tr(self.key())
    }
    /// Nom en français, clé des autres langues.
    pub fn key(&self) -> &'static str {
        match self {
            ItemKind::Song => k!("Chanson"),
            ItemKind::File => k!("Fichier"),
            ItemKind::Jingle => k!("Jingle"),
            ItemKind::Spot => k!("Publicité"),
            ItemKind::VoiceTrack => k!("Voice Track"),
            ItemKind::VoiceIntro => k!("Voice Intro"),
            ItemKind::VoiceOutro => k!("Voice Outro"),
            ItemKind::Bed => k!("Fond sonore"),
            ItemKind::Overlay => k!("Superposition"),
            ItemKind::Delay => k!("Délai"),
            ItemKind::TimeAnnounce => k!("Annonce Horaire"),
            ItemKind::Command => k!("Action"),
            ItemKind::SequenceMarker => k!("Séquence horaire"),
            ItemKind::Stream => k!("Stream externe"),
            ItemKind::Template => k!("Modèle"),
            ItemKind::Comment => k!("Commentaire"),
        }
    }
    pub fn is_voice(&self) -> bool {
        matches!(self, ItemKind::VoiceTrack | ItemKind::VoiceIntro | ItemKind::VoiceOutro)
    }
    pub const ALL: [ItemKind; 16] = [
        ItemKind::Song,
        ItemKind::File,
        ItemKind::Jingle,
        ItemKind::Spot,
        ItemKind::VoiceTrack,
        ItemKind::VoiceIntro,
        ItemKind::VoiceOutro,
        ItemKind::Bed,
        ItemKind::Overlay,
        ItemKind::Delay,
        ItemKind::TimeAnnounce,
        ItemKind::Command,
        ItemKind::SequenceMarker,
        ItemKind::Stream,
        ItemKind::Template,
        ItemKind::Comment,
    ];
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixMode {
    Standard,
    Superpose,
    NoMix,
}

impl MixMode {
    pub fn label(&self) -> &'static str {
        match self {
            MixMode::Standard => t!("Mix Standard"),
            MixMode::Superpose => t!("Mix Superposé"),
            MixMode::NoMix => t!("Aucun Mix"),
        }
    }
}

/// Enregistreur visé par une action : une fiche des enregistrements programmés, ou un simple nom.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, Hash)]
#[serde(default)]
pub struct RecRef {
    pub id: Option<u64>,
    pub name: String,
    /// Démarré sous un simple nom : sa qualité (sinon celle de la pige) et son dossier (vide : celui de la pige).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<RecQuality>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// Démarré sous un simple nom : envoyer le fichier terminé sur le serveur FTP.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ftp: bool,
}

impl RecRef {
    /// Le même enregistreur, sans ses réglages : de quoi le stopper.
    pub fn bare(&self) -> RecRef {
        RecRef { id: self.id, name: self.name.clone(), ..Default::default() }
    }
}

/// Qualité d'un enregistrement.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(default)]
pub struct RecQuality {
    pub codec: crate::streaming::Codec,
    pub bitrate: u32,
    pub mono: bool,
}

impl Default for RecQuality {
    fn default() -> Self {
        RecQuality { codec: crate::streaming::Codec::Mp3, bitrate: 192, mono: false }
    }
}

pub use crate::command::Command;

/// Ce qu'est un objet pour ses voisins, dans les conditions d'élimination.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[serde(default)]
pub struct Near {
    pub ad: bool,
    pub event: bool,
    pub random: bool,
}

impl Near {
    /// Première condition cochée que ce voisin remplit.
    fn hit(&self, by: Near) -> Option<&'static str> {
        if self.ad && by.ad {
            Some(t!("une publicité"))
        } else if self.event && by.event {
            Some(t!("un événement"))
        } else if self.random && by.random {
            Some(t!("un fichier aléatoire"))
        } else {
            None
        }
    }
    fn list(&self) -> String {
        let all = [(self.ad, t!("publicité")), (self.event, t!("événement")), (self.random, t!("aléatoire"))];
        all.iter().filter(|(on, _)| *on).map(|(_, l)| *l).collect::<Vec<_>>().join("/")
    }
}

/// L'objet n'est pas joué si son voisin direct remplit une de ces conditions.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[serde(default)]
pub struct SkipIf {
    pub after: Near,
    pub before: Near,
}

impl SkipIf {
    /// Raison d'éliminer l'objet, selon ce qui le précède et ce qui le suit.
    pub fn reason(&self, prev: Near, next: Near) -> Option<String> {
        let a = self.after.hit(prev).map(|w| tf!("précédé par {w}"));
        a.or_else(|| self.before.hit(next).map(|w| tf!("suivi par {w}")))
    }
}

pub use crate::random_rule::RandomRule;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct PlaylistItem {
    pub uid: u64,
    pub kind: ItemKind,
    pub title: String,
    pub path: String,
    pub song_id: Option<u64>,
    pub marks: Marks,
    pub fade_out: f64,
    pub mix: MixMode,
    pub volume: u8,
    /// « Ne rien ajouter à la fin de cet objet »
    pub nothing_after: bool,
    pub stop_bed: bool,
    /// Chanson, jingle ou fichier qui passe sur le fond sonore sans l'arrêter, comme une superposition.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub over_bed: bool,
    pub command: Option<Command>,
    /// Extrait d'une chanson, réduit à son refrain (refrain.rs).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub refrain: bool,
    pub refrain_only: bool,
    pub skip_intro: bool,
    pub sequence_id: Option<u64>,
    pub note: String,
    pub rule: Option<RandomRule>,
    pub lufs: Option<f32>,
    pub peak: Option<f32>,
    /// Sur une voix : fin de la parole dans le fichier. Zéro tant qu'elle n'est pas connue.
    pub speech_end: f64,
    /// Sur une voix : elle se cale seule sur ses voisines, le blanc éventuel étant comblé par ce tapis (voice_track.rs).
    pub fit: bool,
    pub carpet: String,
    /// Sur une voix : secondes entre le départ de la chanson suivante et le sien. Zéro : la voix part la première.
    pub late: f64,
    /// Actions exécutées quand l'objet démarre, puis quand il laisse la place au suivant.
    pub on_start: Vec<Command>,
    pub on_end: Vec<Command>,
    pub skip_if: SkipIf,
    /// Objet apporté par un événement.
    pub event: bool,
    /// Verrouillé en première position : reste en tête même si une playlist, une pub ou un événement se charge.
    pub lock_first: bool,
    /// Jingle tiré au sort (une chanson tirée au sort garde, elle, sa règle).
    pub drawn: bool,
    /// Fiche du flux externe, où sont ses conditions d'arrêt.
    pub stream_id: Option<u64>,
    /// Modèle visé par une ligne `Template`.
    pub template_id: Option<u64>,
    pub points: crate::automix::Points,
    /// Vitesse donnée par le time stretch (stretch.rs) : 1.02 joue 2 % plus vite. Jamais enregistrée.
    #[serde(skip)]
    pub speed: f64,
}

impl Default for PlaylistItem {
    fn default() -> Self {
        PlaylistItem {
            uid: 0,
            kind: ItemKind::Song,
            title: String::new(),
            path: String::new(),
            song_id: None,
            marks: Marks::default(),
            fade_out: 0.0,
            mix: MixMode::Standard,
            volume: 100,
            nothing_after: false,
            stop_bed: false,
            over_bed: false,
            command: None,
            refrain: false,
            refrain_only: false,
            skip_intro: false,
            sequence_id: None,
            note: String::new(),
            rule: None,
            lufs: None,
            peak: None,
            speech_end: 0.0,
            fit: false,
            carpet: String::new(),
            late: 0.0,
            on_start: vec![],
            on_end: vec![],
            skip_if: SkipIf::default(),
            event: false,
            lock_first: false,
            drawn: false,
            stream_id: None,
            template_id: None,
            points: Default::default(),
            speed: 1.0,
        }
    }
}

impl PlaylistItem {
    /// Ce que cet objet représente pour ses voisins.
    pub fn near(&self) -> Near {
        Near {
            ad: matches!(self.kind, ItemKind::Spot | ItemKind::SequenceMarker) || self.sequence_id.is_some(),
            event: self.event,
            random: self.rule.is_some() || self.drawn,
        }
    }
    /// Reprend les actions de l'objet remplacé : elles tiennent à la place dans la playlist.
    pub fn keep_actions(&mut self, old: &PlaylistItem) {
        self.on_start = old.on_start.clone();
        self.on_end = old.on_end.clone();
        self.skip_if = old.skip_if;
        self.keep_over(old);
    }
    /// À la place d'une superposition, il passe lui aussi sur le fond sonore.
    pub fn keep_over(&mut self, old: &PlaylistItem) {
        self.over_bed = old.on_bed() && matches!(self.kind, ItemKind::Song | ItemKind::File | ItemKind::Jingle);
    }
    /// Passe sur le fond sonore sans l'arrêter (une voix aussi, mais sans l'être).
    pub fn on_bed(&self) -> bool {
        self.kind == ItemKind::Overlay || self.over_bed
    }
    /// Toutes les actions d'une action autonome.
    pub fn commands(&self) -> Vec<Command> {
        self.command.iter().chain(&self.on_start).cloned().collect()
    }
    /// Moment où la musique remonte sous une voix : à son Next, ou à la fin de la parole si le
    /// suivant est parti avant.
    pub fn talk_end(&self) -> f64 {
        self.marks.end.max(self.speech_end)
    }
    pub fn from_song(s: &Song, uid: u64) -> Self {
        PlaylistItem {
            uid,
            kind: ItemKind::Song,
            title: format!("{} - {}", s.file_name(), s.display()),
            path: s.path.clone(),
            song_id: Some(s.id),
            marks: s.marks.clone(),
            fade_out: s.fade_out,
            lufs: s.lufs,
            peak: s.peak,
            ..Default::default()
        }
    }
    /// Objet aléatoire pas encore tiré au sort : ni fichier, ni points. Une fois choisi, il garde
    /// sa règle (pour « Remplacer aléatoire ») mais se comporte comme les autres.
    pub fn undecided(&self) -> bool {
        self.rule.is_some() && self.song_id.is_none() && self.path.trim().is_empty()
    }
    /// Flux sans durée limitée, ou délai de 0 s : il passe jusqu'à ce qu'un titre, une coupure ou SUIVANT l'arrête.
    /// Une attente jusqu'à une heure est un délai avec sa commande : elle a toujours une fin.
    pub fn open_ended(&self) -> bool {
        (self.kind == ItemKind::Stream || (self.kind == ItemKind::Delay && self.command.is_none())) && self.marks.end <= self.marks.start
    }
    /// Ce qui s'affiche à la place de sa durée.
    pub fn open_label(&self) -> &'static str {
        if self.kind == ItemKind::Delay { t!("Sans fin") } else { t!("LIVE") }
    }
    pub fn length(&self) -> f64 {
        (self.marks.end - self.marks.start).max(0.0)
    }
    /// Point (absolu) où l'objet suivant démarre.
    /// Pour une chanson (ou tout élément non-voix), la suite démarre uniquement au point Next (`end`),
    /// jamais au point Outro. Sur une voix, Outro reste le repère de calage de l'intro suivante.
    pub fn mix_point(&self) -> f64 {
        if self.mix == MixMode::Superpose {
            return self.marks.start;
        }
        if self.mix == MixMode::NoMix {
            return self.marks.end;
        }
        if self.kind.is_voice() && self.marks.outro > self.marks.start && self.marks.outro < self.marks.end {
            self.marks.outro
        } else {
            self.marks.end
        }
    }
    /// Point (absolu) à partir duquel un Voice Track / Voice Outro peut démarrer sur cet objet.
    pub fn voice_point(&self) -> f64 {
        if self.mix == MixMode::NoMix {
            return self.marks.end;
        }
        if self.marks.outro > self.marks.start && self.marks.outro < self.marks.end {
            self.marks.outro
        } else {
            self.marks.end
        }
    }
    /// Refrain seul : par le bouton « Refrain » (`button`) ou par la case de cet objet.
    pub fn chorus(&self, button: bool) -> bool {
        (button || self.refrain_only) && self.kind == ItemKind::Song && self.marks.refrain_out > self.marks.refrain_in
    }
    /// Points de mix de cette chanson réduite à son refrain. Le fondu d'entrée est fait pour le Début : ici, on part d'ailleurs.
    pub fn chorus_marks(&self) -> Marks {
        let m = &self.marks;
        Marks { start: m.refrain_in, end: m.refrain_out, intro: 0.0, outro: 0.0, fade_in: 0.0, ..m.clone() }
    }
    pub fn intro_len(&self) -> f64 {
        if self.marks.intro > self.marks.start && !self.chorus(false) {
            self.marks.intro - self.marks.start
        } else {
            0.0
        }
    }
    /// Fichier qui n'a pas de fiche dans la base : ses points réglés à la main sont retenus par `Database::bed_presets`.
    /// Ceux d'un refrain ne valent que pour lui, pas pour le fichier de la chanson.
    pub fn external(&self) -> bool {
        !self.refrain && matches!(self.kind, ItemKind::Bed | ItemKind::Overlay | ItemKind::File) && self.song_id.is_none() && !self.path.trim().is_empty() && !self.path.contains("://")
    }
    fn mixed_as(&self, o: &PlaylistItem) -> bool {
        self.marks == o.marks && self.fade_out == o.fade_out && self.volume == o.volume
    }
    /// Où reprend un fond sonore arrivé au bout de son fichier : à son Intro, pour ne pas rejouer le jingle du début.
    pub fn loop_back(&self) -> f64 {
        self.marks.start.max(self.marks.intro).max(0.0)
    }
    /// Aucun point réglé : le fichier entier.
    pub fn no_points(&self) -> bool {
        let m = &self.marks;
        [m.start, m.intro, m.refrain_in, m.refrain_out, m.outro, m.fade_in, self.fade_out].iter().all(|v| *v < 0.005)
    }
    /// Le fond sonore s'arrête-t-il quand cet objet démarre ? Une voix ou un fichier de superposition passe dessus.
    pub fn ends_bed(&self) -> bool {
        use ItemKind::*;
        !self.over_bed && self.mix != MixMode::Superpose && matches!(self.kind, Song | File | Jingle | Spot | TimeAnnounce | Stream | Bed)
    }
    pub fn outro_len(&self) -> f64 {
        if self.marks.outro > 0.0 && self.marks.outro < self.marks.end {
            self.marks.end - self.marks.outro
        } else {
            0.0
        }
    }
    /// Description de la colonne « Propriétés »
    pub fn properties(&self) -> String {
        let mut parts: Vec<String> = vec![];
        if self.speed != 1.0 {
            parts.push(tf!("Time stretch {}", crate::stretch::percent(self.speed)));
        }
        match self.kind {
            ItemKind::VoiceTrack | ItemKind::VoiceIntro | ItemKind::VoiceOutro => {
                parts.push(self.kind.label().to_string());
                if self.volume != 100 {
                    parts.push(format!("Volume:{}", self.volume));
                }
                if !self.carpet.is_empty() {
                    parts.push(tf!("Tapis : {}", crate::model::short_name(&self.carpet)));
                }
            }
            ItemKind::Bed => {
                if self.intro_len() > 0.05 {
                    parts.push(tf!("Fond sonore - Intro : {} s", fmt_dec1(self.intro_len())));
                } else {
                    parts.push(t!("Fond sonore").into());
                }
            }
            ItemKind::Overlay => parts.push(t!("Superposition").into()),
            ItemKind::Spot => parts.push(t!("Publicité").into()),
            ItemKind::Jingle => parts.push(t!("Jingle").into()),
            ItemKind::TimeAnnounce => parts.push(t!("Annonce Horaire").into()),
            ItemKind::SequenceMarker => parts.push(t!("Séquence horaire").into()),
            ItemKind::Stream => parts.push(t!("Stream externe").into()),
            ItemKind::Template => parts.push(t!("Modèle : généré au passage à l'antenne").into()),
            ItemKind::Comment => return String::new(),
            _ => {}
        }
        if self.refrain {
            parts.push(t!("Refrain").into());
        }
        if self.over_bed && self.kind != ItemKind::Overlay {
            parts.push(t!("Superposition").into());
        }
        if self.mix == MixMode::Superpose {
            parts.push(t!("Mix Superposé").into());
        }
        if let Some(c) = &self.command {
            parts.push(c.label());
        }
        let labels = |l: &[Command]| l.iter().map(Command::label).collect::<Vec<_>>().join(", ");
        if !self.on_start.is_empty() {
            let when = if self.kind == ItemKind::Command { "" } else { t!("Au démarrage : ") };
            parts.push(format!("{when}{}", labels(&self.on_start)));
        }
        if !self.on_end.is_empty() {
            parts.push(tf!("À la fin : {}", labels(&self.on_end)));
        }
        for (n, w) in [(self.skip_if.after, t!("précédé")), (self.skip_if.before, t!("suivi"))] {
            if n != Near::default() {
                parts.push(tf!("Éliminer si {w} : {}", n.list()));
            }
        }
        if self.marks.fade_in > 0.05 {
            parts.push(tf!("Fade in {} sec.", fmt_dec1(self.marks.fade_in)));
        }
        if self.fade_out > 0.05 {
            parts.push(tf!("Fade out +{} sec.", fmt_dec1(self.fade_out)));
        }
        if self.stop_bed {
            parts.push(t!("Stoppe le fond sonore").into());
        }
        if self.nothing_after {
            parts.push(t!("Ne rien ajouter à la fin de cet objet").into());
        }
        if self.refrain_only {
            parts.push(t!("Activer Refrain").into());
        }
        if !self.note.is_empty() {
            parts.push(self.note.clone());
        }
        parts.join(" - ")
    }
}

/// Position dans un fichier de `len` secondes joué en boucle, qui reprend à `back` une fois au bout.
pub fn loop_pos(at: f64, len: f64, back: f64) -> f64 {
    let turn = len - back;
    if at < len || turn < 0.05 { at } else { back + (at - len) % turn }
}

pub fn fmt_dec1(v: f64) -> String {
    let s = format!("{:.1}", v);
    s.trim_end_matches(".0").replace('.', t!("décimale|,"))
}

/// Playlist enregistrée — peut être programmée à horaire fixe (« Horaire de début »).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PlaylistKind {
    #[default]
    Scheduled,
    Template,
    Archived,
    /// À la corbeille : ne passe plus à l'antenne, peut être remise ailleurs.
    Trashed,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct SavedPlaylist {
    pub id: u64,
    pub title: String,
    pub comment: String,
    pub kind: PlaylistKind,
    /// minutes depuis minuit
    pub start_minute: u32,
    /// secondes additionnelles (0..59)
    pub start_second: u32,
    /// date de début (AAAA-MM-JJ) : si end_date est vide, diffusion unique à cette date
    pub start_date: String,
    /// date de fin (AAAA-MM-JJ, optionnelle)
    pub end_date: String,
    pub scheduled: bool,
    pub days: Vec<bool>,
    pub items: Vec<PlaylistItem>,
    /// Sauvegarde des créneaux d'origine avant élaboration (pour « Rétablir »)
    pub template_items: Vec<PlaylistItem>,
    pub nonstop: bool,
    pub stop_current: bool,
    pub no_cut: bool,
    pub append_previous: bool,
    pub shuffle: bool,
    pub cancel_if_missing: bool,
    pub hide_title: bool,
    pub ignore_distance: bool,
    pub last_fired: String,
    /// Numéro de révision incrémenté à chaque sauvegarde (détection des conflits multi-utilisateurs).
    pub rev: u64,
    /// Date/heure de dernière modification (AAAA-MM-JJ HH:MM:SS).
    pub updated_at: String,
}

impl Default for SavedPlaylist {
    fn default() -> Self {
        SavedPlaylist {
            id: 0,
            title: t!("Nouvelle Liste").into(),
            comment: String::new(),
            kind: PlaylistKind::Scheduled,
            start_minute: 0,
            start_second: 0,
            start_date: String::new(),
            end_date: String::new(),
            scheduled: true,
            days: vec![true; 7],
            items: vec![],
            template_items: vec![],
            nonstop: false,
            stop_current: false,
            no_cut: false,
            append_previous: false,
            shuffle: false,
            cancel_if_missing: false,
            hide_title: false,
            ignore_distance: false,
            last_fired: String::new(),
            rev: 1,
            updated_at: String::new(),
        }
    }
}

// ==== suite
/// Objet publicitaire (un spot).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Spot {
    pub id: u64,
    pub client_id: u64,
    pub title: String,
    pub path: String,
    pub duration: f64,
    pub start_date: String,
    pub end_date: String,
    pub days: Vec<bool>,
    pub hours: Vec<bool>,
    pub max_per_day: u32,
    pub priority: u8,
    /// 0 = Premier, 1 = Dernier, 2 = Aléatoire, 3 = libre
    pub position: u8,
    pub plays_today: u32,
    pub plays_total: u32,
    pub plays_date: String,
    /// Points de mix ; une fin à zéro : pas encore calculés, le fichier passe en entier.
    pub marks: Marks,
    pub fade_out: f64,
    pub points: crate::automix::Points,
}

impl Spot {
    /// Autre son : ses points sont à refaire.
    pub fn replace_file(&mut self, path: String) {
        self.duration = crate::audio::quick_duration(&path).unwrap_or(self.duration);
        self.path = path;
        (self.marks, self.fade_out, self.points) = (Marks::default(), 0.0, crate::automix::Points::Todo);
    }
    /// Points pour l'antenne.
    pub fn air_marks(&self) -> Marks {
        if self.marks.end > 0.0 { self.marks.clone() } else { Marks { end: self.duration, ..self.marks.clone() } }
    }
}

impl Default for Spot {
    fn default() -> Self {
        Spot {
            id: 0,
            client_id: 0,
            title: t!("Nouveau spot").into(),
            path: String::new(),
            duration: 30.0,
            start_date: String::new(),
            end_date: String::new(),
            days: vec![true; 7],
            hours: vec![true; 24],
            max_per_day: 0,
            priority: 1,
            position: 3,
            plays_today: 0,
            plays_total: 0,
            plays_date: String::new(),
            marks: Marks::default(),
            fade_out: 0.0,
            points: Default::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FadeCurve {
    Linear,
    Logarithmic,
    Exponential,
    SCurve,
}

impl FadeCurve {
    pub const ALL: [FadeCurve; 4] = [
        FadeCurve::Linear,
        FadeCurve::Logarithmic,
        FadeCurve::Exponential,
        FadeCurve::SCurve,
    ];
    pub fn label(&self) -> &'static str {
        match self {
            FadeCurve::Linear => t!("Linéaire"),
            FadeCurve::Logarithmic => t!("Logarithmique (naturelle)"),
            FadeCurve::Exponential => t!("Exponentielle (rapide)"),
            FadeCurve::SCurve => t!("Courbe en S"),
        }
    }
    /// t = avancement 0..1 du fondu ; renvoie le gain restant 1..0
    pub fn gain(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            FadeCurve::Linear => 1.0 - t,
            // baisse perçue régulière : gain = 10^(-3t) normalisé (≈ -60 dB en fin)
            FadeCurve::Logarithmic => {
                let g = 10f64.powf(-3.0 * t);
                ((g - 0.001) / 0.999).max(0.0)
            }
            FadeCurve::Exponential => (1.0 - t).powi(3),
            FadeCurve::SCurve => 0.5 + 0.5 * (std::f64::consts::PI * t).cos(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Jingle {
    pub id: u64,
    pub title: String,
    /// Famille libre (ex: Top horaire, Sweeper, Matinale...)
    pub family: String,
    /// Groupe libre (ex: Émission matin, Weekend...)
    pub group: String,
    pub path: String,
    pub duration: f64,
    pub marks: Marks,
    pub fade_out: f64,
    pub enabled: bool,
    pub volume: u8,
    pub comment: String,
    pub lufs: Option<f32>,
    pub peak: Option<f32>,
    pub points: crate::automix::Points,
    /// Quand il peut être tiré au sort : heures, jours, mois.
    pub hours: Vec<bool>,
    pub days: Vec<bool>,
    pub months: Vec<bool>,
}

impl Default for Jingle {
    fn default() -> Self {
        Jingle {
            id: 0,
            title: String::new(),
            family: String::new(),
            group: String::new(),
            path: String::new(),
            duration: 0.0,
            marks: Marks::default(),
            fade_out: 0.0,
            enabled: true,
            volume: 100,
            comment: String::new(),
            lufs: None,
            peak: None,
            points: Default::default(),
            hours: vec![true; 24],
            days: vec![true; 7],
            months: vec![true; 12],
        }
    }
}

/// Habillage des séquences publicitaires : éléments joués avant, entre chaque pub, et après.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct AdPackaging {
    pub id: u64,
    pub name: String,
    pub before: Vec<PlaylistItem>,
    pub between: Vec<PlaylistItem>,
    pub after: Vec<PlaylistItem>,
}

/// Réglages de RT One dont ces fenêtres ont besoin, et ceux de l'enregistreur sur ce PC.
#[derive(Clone, Debug)]
pub struct Settings {
    pub bg_volume: u8,
    pub bg_fade: f64,
    pub default_fade: f64,
    pub gen_rating_min: u8,
    pub gen_rating_max: u8,
    pub hit_rotation_days: u32,
    pub fade_curve: FadeCurve,
    pub duck_curve: FadeCurve,
    pub genres: Vec<String>,
    pub languages: Vec<String>,
    pub voice_folder: String,
    pub voice_carpet: String,
    pub voice_fill: bool,
    pub input_device: String,
    pub rec_codec: crate::streaming::Codec,
    pub rec_bitrate: u32,
    pub rec_preroll: u32,
    pub rec_mono: bool,
    pub normalize_enabled: bool,
    pub normalize_lufs: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            bg_volume: 30,
            bg_fade: 1.0,
            default_fade: 2.0,
            gen_rating_min: 1,
            gen_rating_max: 10,
            hit_rotation_days: 30,
            fade_curve: FadeCurve::Logarithmic,
            duck_curve: FadeCurve::SCurve,
            genres: vec![],
            languages: vec![],
            voice_folder: String::new(),
            voice_carpet: String::new(),
            voice_fill: false,
            input_device: "Entrée par défaut".into(),
            rec_codec: crate::streaming::Codec::Wav,
            rec_bitrate: 192,
            rec_preroll: 5,
            rec_mono: false,
            normalize_enabled: false,
            normalize_lufs: -10.0,
        }
    }
}

#[derive(Default)]
pub struct Webcast {
    pub ffmpeg: String,
}

/// Ce que RT Link sait de la station. `queue` reçoit « Ajouter à la playlist », et RT Link le range.
#[derive(Default)]
pub struct Database {
    pub songs: Vec<Song>,
    pub jingles: Vec<Jingle>,
    pub spots: Vec<Spot>,
    pub queue: Vec<PlaylistItem>,
    pub playlists: Vec<SavedPlaylist>,
    pub settings: Settings,
    pub webcast: Webcast,
    /// Réglages retenus par RT One pour les fonds sonores et superpositions, par nom de fichier en minuscules.
    pub bed_presets: std::collections::BTreeMap<String, BedPreset>,
    last_id: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct BedPreset {
    pub marks: Marks,
    pub fade_out: f64,
    pub volume: u8,
}

/// Voir `Database::preset`.
pub fn find_preset<'a>(all: &'a std::collections::BTreeMap<String, BedPreset>, path: &str, len: f64) -> Option<&'a BedPreset> {
    Database::preset_keys(path).filter_map(|k| all.get(&k)).find(|p| len <= 0.0 || p.marks.end <= len + 0.5)
}

impl Database {
    pub fn bed_key(path: &str) -> Option<String> {
        let name = last_name(path).trim().to_lowercase();
        (!name.is_empty()).then_some(name)
    }
    /// Un réglage se retrouve par l'emplacement du fichier, ou par son nom s'il a été déplacé.
    fn preset_keys(path: &str) -> impl Iterator<Item = String> {
        let full = path.trim().to_lowercase();
        Some(full).filter(|p| !p.is_empty()).into_iter().chain(Self::bed_key(path))
    }
    /// Points retenus pour ce fichier. `len` : sa durée (0 : inconnue), pour ne pas prendre ceux d'un autre du même nom.
    pub fn preset(&self, path: &str, len: f64) -> Option<&BedPreset> {
        find_preset(&self.bed_presets, path, len)
    }
    /// Retient les points d'un fichier sans fiche dans la base.
    pub fn remember_bed(&mut self, it: &PlaylistItem) {
        if it.external() {
            let p = BedPreset { marks: it.marks.clone(), fade_out: it.fade_out, volume: it.volume };
            for k in Self::preset_keys(&it.path) {
                self.bed_presets.insert(k, p.clone());
            }
        }
    }
    /// Retient ce qui a été réglé entre `old` et `new`. Une ligne nouvelle ne remplace jamais un réglage connu.
    pub fn learn_points(&mut self, old: &[PlaylistItem], new: &[PlaylistItem]) {
        for it in new.iter().filter(|i| i.external()) {
            let known = match old.iter().find(|o| o.uid == it.uid && o.path == it.path) {
                Some(o) => o.mixed_as(it),
                None => it.no_points() || self.preset(&it.path, 0.0).is_some(),
            };
            if !known {
                self.remember_bed(it);
            }
        }
    }
    pub fn apply_bed_preset(&self, it: &mut PlaylistItem) {
        if let Some(p) = self.preset(&it.path, it.marks.end).filter(|_| it.external()) {
            (it.marks, it.fade_out, it.volume) = (p.marks.clone(), p.fade_out, p.volume);
        }
    }
    /// Numéros propres à cette session, loin de ceux de RT One.
    pub fn new_id(&mut self) -> u64 {
        self.last_id += 1;
        (1 << 52) + self.last_id
    }
    pub fn song(&self, id: u64) -> Option<&Song> {
        self.songs.iter().find(|s| s.id == id)
    }
    pub fn song_mut(&mut self, id: u64) -> Option<&mut Song> {
        self.songs.iter_mut().find(|s| s.id == id)
    }
}


/// Même fichier : ni les majuscules ni le sens des barres ne comptent.
pub fn same_path(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim().as_bytes(), b.trim().as_bytes());
    let c = |x: u8| if x == b'/' { b'\\' } else { x.to_ascii_lowercase() };
    !a.is_empty() && a.len() == b.len() && a.iter().zip(b).all(|(x, y)| c(*x) == c(*y))
}

/// Nom du fichier au bout d'un chemin, même écrit sur un autre système : RT One peut tourner sous Windows
/// et RT Link sur un Mac.
fn last_name(path: &str) -> &str {
    let own = !cfg!(windows) && path.starts_with('/');
    let cut = |c: char| c == '/' || (c == '\\' && !own);
    path.trim_end_matches(cut).rsplit(cut).next().unwrap_or("")
}

pub fn short_name(p: &str) -> String {
    match last_name(p) {
        "" => p.to_string(),
        n => n.to_string(),
    }
}

/// « --:11 », « -:03:41 » : format d'affichage des durées comme dans la grille d'origine
pub fn fmt_neg(secs: f64) -> String {
    if secs <= 0.0 {
        return String::new();
    }
    let s = secs.round() as i64;
    let m = s / 60;
    let ss = s % 60;
    if m == 0 {
        format!("--:{:02}", ss)
    } else {
        format!("-:{:02}:{:02}", m, ss)
    }
}

pub fn fmt_outro(secs: f64) -> String {
    if secs <= 0.0 {
        return String::new();
    }
    let s = secs.round() as i64;
    let m = s / 60;
    let ss = s % 60;
    if m == 0 {
        format!("-:--:{:02}", ss)
    } else {
        format!("-:{:02}:{:02}", m, ss)
    }
}

/// Valeur de `last_fired` pour un passage : le jour et l'heure prévue, pour qu'un horaire modifié repasse le jour même.
pub fn fired(today: &str, at: i64) -> String {
    format!("{today} {}", fmt_hms(at))
}

pub fn fmt_hms(secs_of_day: i64) -> String {
    let s = secs_of_day.rem_euclid(86400);
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

pub fn fmt_ms(secs: f64) -> String {
    let s = secs.max(0.0).round() as i64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

pub fn fmt_mmss_cent(secs: f64) -> String {
    let neg = secs < 0.0;
    let v = secs.abs();
    let m = (v / 60.0).floor() as i64;
    let s = v - (m as f64) * 60.0;
    format!("{}{:02}:{:05.2}", if neg { "-" } else { "" }, m, s)
}

pub fn parse_hms(s: &str) -> Option<u32> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    let nums: Option<Vec<u32>> = parts.iter().map(|p| p.trim().parse::<u32>().ok()).collect();
    let nums = nums?;
    match nums.len() {
        1 => Some(nums[0] * 3600),
        2 => Some(nums[0] * 3600 + nums[1] * 60),
        3 => Some(nums[0] * 3600 + nums[1] * 60 + nums[2]),
        _ => None,
    }
    .filter(|v| *v < 86400)
}

/// Petit générateur pseudo-aléatoire (xorshift) pour le générateur de playlist.
pub struct Rng(pub u64);
impl Rng {
    pub fn seeded() -> Self {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(12345);
        Rng(t | 1)
    }
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    pub fn f64(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn range(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

pub fn hash_str(s: &str) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}
