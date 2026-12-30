//! Types JSON échangés avec le serveur de RT One (`app/src/remote.rs`).
//! Un champ absent prend sa valeur par défaut : un RT One un peu plus ancien reste lisible.

use rt_bricks::model::FadeCurve;
use serde::{Deserialize, Serialize};

/// Ce qu'un compte peut faire dans une section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct Perm {
    pub add: bool,
    pub edit: bool,
    pub delete: bool,
}

impl Perm {
    pub const ALL: Perm = Perm { add: true, edit: true, delete: true };
}

/// Le compte connecté, tel que RT One le connaît.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Me {
    pub username: String,
    /// Connecté avec le jeton général.
    pub is_admin: bool,
    pub playlists: Perm,
    pub songs: Perm,
    pub ads: Perm,
    #[serde(default)]
    pub live: bool,
    /// Recherches par IA. Absent d'un RT One plus ancien : refusées.
    #[serde(default)]
    pub ai: bool,
    /// Agenda / News. Absent d'un RT One plus ancien, qui ne sait pas les régler à distance.
    #[serde(default)]
    pub news: Option<Perm>,
    /// Seules playlists que ce compte peut modifier ou supprimer ; vide : toutes.
    #[serde(default)]
    pub only: Vec<u64>,
    #[serde(default)]
    pub reads: Reads,
}

/// Rubriques que ce compte peut consulter. Un RT One plus ancien les montre toutes.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Reads {
    pub playlists: bool,
    pub songs: bool,
    pub ads: bool,
    pub news: bool,
}

impl Default for Reads {
    fn default() -> Self {
        Reads { playlists: true, songs: true, ads: true, news: true }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ChatMessage {
    pub id: u64,
    pub from: String,
    pub text: String,
    pub time: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ChatReply {
    pub messages: Vec<ChatMessage>,
    pub last_id: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct LiveItem {
    pub uid: u64,
    pub kind: String,
    pub title: String,
    pub artist: String,
    pub intro: f64,
    pub outro: f64,
    pub duration: f64,
    pub song_id: Option<u64>,
    pub time_label: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct LiveSnapshot {
    pub station: String,
    pub mode: String,
    pub paused: bool,
    pub live_talk: bool,
    pub current: Option<LiveItem>,
    pub current_pos: f64,
    pub current_len: f64,
    pub current_intro_left: f64,
    pub current_outro_left: f64,
    pub queue: Vec<LiveItem>,
    pub history: Vec<LiveItem>,
    pub server_ms: u64,
    pub current_playlist: String,
    pub next_playlist: String,
    pub next_ad: String,
    pub next_event: String,
    pub automatic: bool,
    pub block: bool,
    pub skip_intro: bool,
    pub loop_intro: bool,
    pub ignore_mix_end: bool,
    pub refrain: bool,
    pub repeat: bool,
    /// Heure de départ de la première ligne de la file, en secondes depuis minuit.
    pub next_at: i64,
    pub level: f32,
    /// Point Start de l'objet en cours : `current_pos` compte à partir de lui.
    pub current_start: f64,
    pub stretch: Option<Stretch>,
}

/// Time stretch en cours dans RT One (`app/src/stretch.rs`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Stretch {
    /// Heure visée, et fin prévue : vide si la playlist est trop courte pour le calcul.
    pub until: String,
    pub end: String,
    pub speed: f64,
    /// Chansons encore à ajuster.
    pub songs: usize,
    pub on_time: bool,
}

impl Stretch {
    /// La phrase de RT One, et si tout tombe à l'heure (`None` : pas encore de calcul).
    pub fn line(&self) -> (String, Option<bool>) {
        let (at, s) = (&self.until, rt_bricks::stretch::percent(self.speed));
        if self.end.is_empty() {
            (tf!("Time stretch  ·  fin visée {at}  ·  playlist trop courte pour le calcul"), None)
        } else if self.on_time {
            (tf!("Time stretch {s} ({} ch.)  ·  fin à {at}", self.songs), Some(true))
        } else {
            (tf!("Time stretch {s} ({} ch.)  ·  fin visée {at}, prévue {}", self.songs, self.end), Some(false))
        }
    }
}

/// Premières lignes de la file à l'antenne (`app/src/air_link.rs`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AirQueue {
    /// Dernière modification prise en compte, et numéros donnés à ses nouvelles lignes.
    pub ack: u32,
    pub ids: Vec<(u64, u64)>,
    /// Ce qui n'a pas pu se faire. `note_no` change à chaque message.
    pub note: String,
    pub note_no: u32,
    pub total: usize,
    pub items: Vec<serde_json::Value>,
    pub current: Option<serde_json::Value>,
    /// Fond sonore à l'antenne.
    pub bed: Option<serde_json::Value>,
    pub history: Vec<LiveItem>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct PingReply {
    pub app: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RemoteStatus {
    pub station: String,
    pub mode: String,
    pub paused: bool,
    pub current_title: String,
    pub current_pos: f64,
    pub current_len: f64,
    pub queue_len: usize,
    pub encoders_active: usize,
    pub encoders_total: usize,
    /// Un encodeur ne joint pas son serveur, ou ne reçoit aucun son. Absent d'un RT One plus ancien.
    #[serde(default)]
    pub encoders_bad: bool,
    pub logger_active: bool,
    pub alerts: Vec<String>,
    pub updated_at: String,
    /// Messages d'une action pour l'animateur.
    pub notices: Vec<rt_bricks::command::Notice>,
    pub stretch: Option<Stretch>,
    /// Droits du compte, et dernier message du tchat. Absents d'un RT One plus ancien.
    pub me: Option<Me>,
    pub chat_last: Option<u64>,
    /// Change avec la base de RT One : le catalogue est alors à relire. 0 : pas connu.
    pub base_no: u64,
    /// Playlists en cours de modification, et par qui.
    pub locked: Option<Vec<(u64, String)>>,
}

/// Points de mix, en secondes depuis le début du fichier.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marks {
    pub start: f64,
    pub intro: f64,
    pub refrain_in: f64,
    pub refrain_out: f64,
    pub outro: f64,
    pub end: f64,
    /// Durée du fondu d'entrée (s).
    pub fade_in: f64,
}

/// Les mêmes points, dans les fenêtres de RT One.
impl From<Marks> for rt_bricks::model::Marks {
    fn from(m: Marks) -> Self {
        Self { start: m.start, intro: m.intro, refrain_in: m.refrain_in, refrain_out: m.refrain_out, outro: m.outro, end: m.end, fade_in: m.fade_in }
    }
}
impl From<rt_bricks::model::Marks> for Marks {
    fn from(m: rt_bricks::model::Marks) -> Self {
        Self { start: m.start, intro: m.intro, refrain_in: m.refrain_in, refrain_out: m.refrain_out, outro: m.outro, end: m.end, fade_in: m.fade_in }
    }
}

impl Marks {
    pub fn intro_len(&self) -> f64 {
        if self.intro > self.start { self.intro - self.start } else { 0.0 }
    }
    pub fn outro_len(&self) -> f64 {
        if self.outro > 0.0 && self.outro < self.end { self.end - self.outro } else { 0.0 }
    }
    /// Durée du refrain, s'il est encodé ; sinon zéro.
    pub fn refrain_len(&self) -> f64 {
        (self.refrain_out - self.refrain_in).max(0.0)
    }
    /// Intro et outro d'une chanson à afficher, comme dans RT One : zéro si la voix commence ou finit avec elle, rien si
    /// aucun point ne parle de la voix.
    pub fn voice_shown(&self) -> (Option<f64>, Option<f64>) {
        let m = rt_bricks::model::Marks { start: self.start, intro: self.intro, refrain_in: self.refrain_in, refrain_out: self.refrain_out, outro: self.outro, end: self.end, fade_in: self.fade_in };
        (m.intro_shown(), m.outro_shown())
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RemoteSong {
    pub id: u64,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub category: String,
    pub genre: String,
    pub style: String,
    pub genre3: String,
    pub language: String,
    pub year: i32,
    /// 0 : pas encore calculé, ou RT One d'avant.
    pub bpm: f32,
    pub rating: u8,
    pub weight: u8,
    pub enabled: bool,
    pub hitlist: bool,
    pub last_play: i64,
    pub added: i64,
    pub comment: String,
    pub path: String,
    pub marks: Marks,
    pub fade_out: f64,
    pub lufs: Option<f32>,
    pub peak: Option<f32>,
    pub duration: f64,
    /// Durée du fichier entier.
    pub file_duration: f64,
    /// Ne passe qu'à certains mois, jours, heures ou dates.
    pub limited: bool,
}

impl RemoteSong {
    /// Ce que les critères d'une chanson aléatoire regardent.
    pub fn traits(&self) -> rt_bricks::random_rule::Traits<'_> {
        rt_bricks::random_rule::Traits {
            enabled: self.enabled,
            rating: self.rating,
            year: self.year,
            bpm: self.bpm,
            hit: self.hitlist,
            comment: &self.comment,
            styles: self.styles(),
            language: &self.language,
            secs: if self.marks.end > self.marks.start { self.marks.end - self.marks.start } else { self.duration },
            limited: self.limited,
        }
    }
    pub fn styles(&self) -> [&str; 3] {
        [&self.genre, &self.style, &self.genre3]
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RemoteJingle {
    pub id: u64,
    pub title: String,
    pub family: String,
    pub group: String,
    pub enabled: bool,
    pub comment: String,
    pub path: String,
    pub marks: Marks,
    pub fade_out: f64,
    pub volume: u8,
    pub lufs: Option<f32>,
    pub peak: Option<f32>,
    pub duration: f64,
    pub file_duration: f64,
    /// Ne passe qu'à certains mois, jours, heures ou dates.
    pub limited: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RemotePlaylistSummary {
    pub id: u64,
    pub title: String,
    pub kind: String,
    pub start_minute: u32,
    pub start_second: u32,
    pub start_date: String,
    pub end_date: String,
    pub days: Vec<bool>,
    pub nonstop: bool,
    pub item_count: usize,
    pub duration: f64,
    pub locked_by: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RemoteSequenceSummary {
    pub id: u64,
    pub title: String,
    pub comment: String,
    pub time: u32,
    pub enabled: bool,
    pub days: Vec<bool>,
    pub start_date: String,
    pub end_date: String,
    pub forced: bool,
    pub duration: f64,
    pub spots: usize,
    /// Contenu d'aujourd'hui : client (ou nature de l'habillage), titre, durée, et publicité ou non.
    pub content: Vec<(String, String, f64, bool)>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RemoteEventSummary {
    pub id: u64,
    pub name: String,
    pub comment: String,
    pub time: u32,
    pub hourly: bool,
    pub enabled: bool,
    pub action: String,
    pub days: Vec<bool>,
    pub date_from: String,
    pub date_to: String,
    pub mode: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RemoteStreamSummary {
    pub id: u64,
    pub name: String,
    pub group: String,
    pub url: String,
    pub volume: u8,
    pub fade_out: f64,
    pub max_min: u32,
    pub stop_on: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RemoteCatalog {
    /// Reconnaît cette version ; `same` : rien n'a changé depuis celle qu'on a, le reste est vide.
    pub no: String,
    pub same: bool,
    pub songs: Vec<RemoteSong>,
    pub jingles: Vec<RemoteJingle>,
    pub playlists: Vec<RemotePlaylistSummary>,
    pub sequences: Vec<RemoteSequenceSummary>,
    pub events: Vec<RemoteEventSummary>,
    pub ext_streams: Vec<RemoteStreamSummary>,
    pub genres: Vec<String>,
    pub languages: Vec<String>,
    pub mix: MixRules,
    /// Réglages retenus des fonds sonores et superpositions, par nom de fichier en minuscules.
    pub bed_presets: std::collections::BTreeMap<String, rt_bricks::model::BedPreset>,
    /// Enregistreurs programmés : numéro et nom.
    pub recorders: Vec<(u64, String)>,
    /// Le reste de ce que les actions peuvent viser (RT One d'avant : rien).
    #[serde(default)]
    pub act: rt_bricks::command::Lists,
}

/// Réglages de mixage de RT One (Configuration > Mixages).
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct MixRules {
    /// RT One les envoie vides tant que son catalogue n'est pas prêt.
    #[serde(deserialize_with = "curve::<_, 0>")]
    pub fade_curve: FadeCurve,
    #[serde(deserialize_with = "curve::<_, 1>")]
    pub duck_curve: FadeCurve,
    pub bg_volume: u8,
    pub bg_fade: f64,
    pub default_fade: f64,
    /// Rappelés dans la fiche d'une chanson.
    pub gen_rating_min: u8,
    pub gen_rating_max: u8,
    pub hit_rotation_days: u32,
    /// RT One retire de l'antenne le deuxième de deux jingles qui se suivent.
    pub no_double_jingles: bool,
    /// Volume visé par la normalisation, si elle est en marche dans RT One.
    pub lufs: Option<f32>,
}

/// Une courbe vide vaut celle par défaut : 0 pour les fondus, 1 pour la musique baissée sous une voix.
fn curve<'a, D: serde::Deserializer<'a>, const DUCK: u8>(d: D) -> Result<FadeCurve, D::Error> {
    let or = MixRules::default();
    Ok(Option::<FadeCurve>::deserialize(d)?.unwrap_or(if DUCK == 1 { or.duck_curve } else { or.fade_curve }))
}

impl Default for MixRules {
    fn default() -> Self {
        MixRules {
            fade_curve: FadeCurve::Logarithmic,
            duck_curve: FadeCurve::Linear,
            bg_volume: 20,
            bg_fade: 1.0,
            default_fade: 2.0,
            gen_rating_min: 1,
            gen_rating_max: 10,
            hit_rotation_days: 30,
            no_double_jingles: false,
            lufs: None,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct UploadReply {
    pub filename: String,
    /// Ligne de playlist prête à insérer, préparée par RT One.
    pub item: serde_json::Value,
}

/// Agendas et flashs d'informations (`app/src/news_link.rs`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NewsList {
    pub rev: u64,
    /// Heure de RT One.
    pub now: String,
    /// `None` : rien n'a changé depuis `rev`.
    pub news: Option<Vec<NewsBlock>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NewsBlock {
    pub id: u64,
    pub name: String,
    pub stories: Vec<NewsStory>,
    /// Version de l'habillage, et ses trois listes.
    pub pack_rev: u64,
    pub before: Vec<serde_json::Value>,
    pub between: Vec<serde_json::Value>,
    pub after: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NewsStory {
    pub rev: u64,
    pub story: rt_bricks::story::Story,
}

/// Recherche CueRT de RT One.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct CueReply {
    pub run: u64,
    pub busy: bool,
    pub total: usize,
    pub done: usize,
    pub found: usize,
    pub message: String,
    /// Chansons qui ont déjà des points : RT One attend une confirmation.
    pub existing: usize,
    /// Fiches changées, et d'où reprendre la suite.
    pub songs: Vec<rt_bricks::model::Song>,
    pub next: usize,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct CsvReply {
    pub count: usize,
    pub text: String,
}

/// Playlist ou modèle complet (`SavedPlaylist` de RT One), gardé en JSON : les champs que ce
/// programme ne connaît pas repartent tels quels.
/// Playlists créées à partir d'un modèle, dans l'ordre des dates. `left` : créneaux sans titre correspondant.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct BatchReply {
    pub ids: Vec<u64>,
    pub left: usize,
}

pub type FullPlaylist = serde_json::Value;

#[cfg(test)]
mod tests {
    use super::*;

    /// RT One n'a pas encore préparé son catalogue : ses courbes arrivent vides, le reste compte quand même.
    #[test]
    fn courbes_vides() {
        let m: MixRules = serde_json::from_str(r#"{"fade_curve":null,"duck_curve":null,"bg_volume":35}"#).unwrap();
        assert!(m.fade_curve == FadeCurve::Logarithmic && m.duck_curve == FadeCurve::Linear && m.bg_volume == 35);
        let m: MixRules = serde_json::from_str(r#"{"fade_curve":"Linear"}"#).unwrap();
        assert!(m.fade_curve == FadeCurve::Linear && m.bg_volume == 20);
    }
}
