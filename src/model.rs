//! Les lignes du standard et les fiches des auditeurs.

use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LineState {
    #[default]
    Idle,
    /// Appel entrant qui sonne.
    Ringing,
    /// Appel sortant, avant que l'autre décroche.
    Dialing,
    /// En conversation avec le standardiste.
    OffAir,
    /// En attente : l'auditeur entend l'antenne, mais n'y passe pas.
    Hold,
    OnAir,
}

impl LineState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => t!("Libre"),
            Self::Ringing => t!("Appel entrant"),
            Self::Dialing => t!("Numérotation"),
            Self::OffAir => t!("Hors antenne"),
            Self::Hold => t!("En attente"),
            Self::OnAir => t!("À l'antenne"),
        }
    }
    pub fn is_connected(self) -> bool {
        matches!(self, Self::OffAir | Self::Hold | Self::OnAir)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallerInfo {
    pub number: String,
    pub name: String,
    pub city: String,
    pub topic: String,
    pub tag: String,
    pub notes: String,
}

impl CallerInfo {
    pub fn title(&self) -> String {
        let (name, city) = (self.name.trim(), self.city.trim());
        match (name.is_empty(), city.is_empty()) {
            (false, false) => format!("{name} ({city})"),
            (false, true) => name.into(),
            _ if self.number.is_empty() => t!("Numéro masqué").into(),
            _ => pretty(&self.number),
        }
    }
}

/// Étiquettes posées d'un doigt sur un auditeur.
pub const QUICK_TAGS: [&str; 5] = [k!("Prêt antenne"), k!("Jeu / Quiz"), k!("Info / Témoin"), k!("Dédicace"), k!("VIP")];

#[derive(Clone, Debug, Default)]
pub struct PhoneLine {
    pub state: LineState,
    pub incoming: bool,
    pub caller: CallerInfo,
    /// L'appel dans le moteur SIP. Zéro : appel d'essai.
    pub call: u64,
    pub account: u64,
    pub since: Option<Instant>,
    pub state_since: Option<Instant>,
    pub answered: Option<Instant>,
    pub started: Option<chrono::DateTime<chrono::Local>>,
    /// Temps déjà passé à l'antenne, sans compter le passage en cours.
    pub on_air_sec: f32,
    pub muted: bool,
    /// Touches envoyées pendant l'appel, pour les relire.
    pub keys: String,
}

impl PhoneLine {
    pub fn talk_sec(&self) -> u64 {
        self.answered.or(self.since).map_or(0, |t| t.elapsed().as_secs())
    }
    pub fn state_sec(&self) -> u64 {
        self.state_since.map_or(0, |t| t.elapsed().as_secs())
    }
    /// Change d'état, en comptant le temps d'antenne.
    pub fn go(&mut self, st: LineState) {
        if self.state == LineState::OnAir {
            self.on_air_sec += self.state_since.map_or(0.0, |t| t.elapsed().as_secs_f32());
        }
        self.state = st;
        self.state_since = Some(Instant::now());
    }
}

/// Une étiquette du programme, dans la langue choisie. Elle est gardée en français dans les fichiers.
pub fn tag_name(s: &str) -> &str {
    QUICK_TAGS.iter().find(|t| **t == s).map_or(s, |t| crate::i18n::tr(t))
}

/// Un numéro tel qu'on le compose : sans espaces, points ni tirets.
pub fn clean_number(s: &str) -> String {
    let s = s.trim();
    let s = s.replace("(0)", "");
    s.chars().enumerate().filter(|(i, c)| c.is_ascii_digit() || matches!(c, '*' | '#') || (*c == '+' && *i == 0)).map(|(_, c)| c).collect()
}

/// Deux écritures d'un même numéro, +33 6…, 0033 6… et 06…, donnent la même clé. Un numéro d'un autre pays garde son
/// indicatif.
pub fn number_key(s: &str) -> String {
    let n = clean_number(s);
    let d = n.strip_prefix('+').or_else(|| n.strip_prefix("00")).unwrap_or(&n);
    match d.strip_prefix("33").filter(|r| r.len() == 9) {
        Some(r) => format!("0{r}"),
        None => d.into(),
    }
}

pub fn same_number(a: &str, b: &str) -> bool {
    number_key(a) == number_key(b)
}

/// Le même numéro, écrit une fois avec l'indicatif d'un pays et une fois sans : 0475… et +32 475…
pub fn maybe_same(a: &str, b: &str) -> bool {
    let short = |a: &str, b: &str| {
        let (n, far) = (clean_number(a), number_key(b));
        let near = n.strip_prefix('0').unwrap_or(&n);
        // Déjà écrit avec un indicatif, ce numéro n'est d'aucun autre pays.
        !n.starts_with('+') && !n.starts_with("00") && near.len() >= 7 && !far.starts_with('0') && far.strip_suffix(near).is_some_and(|c| (1..=3).contains(&c.len()) && !c.contains(['*', '#']))
    };
    short(a, b) || short(b, a)
}

/// Ce qui est cherché, en chiffres, se trouve-t-il dans ce numéro, quelle que soit la façon de l'écrire ?
pub fn number_has(number: &str, digits: &str) -> bool {
    let key = match digits.strip_prefix("+33").or_else(|| digits.strip_prefix("0033")) {
        Some(r) => format!("0{r}"),
        None => number_key(digits),
    };
    !digits.is_empty() && (clean_number(number).contains(digits) || !key.is_empty() && number_key(number).contains(&key))
}

/// Un numéro français par paires ; les autres sont laissés tels quels.
pub fn pretty(s: &str) -> String {
    let n = clean_number(s);
    let Some(rest) = n.strip_prefix("+33").filter(|r| r.len() == 9).or_else(|| n.strip_prefix('0').filter(|r| r.len() == 9 && !r.starts_with('0'))) else {
        return if s.trim().is_empty() { String::new() } else { s.trim().into() };
    };
    let d = format!("0{rest}");
    d.as_bytes().chunks(2).map(|c| std::str::from_utf8(c).unwrap_or("")).collect::<Vec<_>>().join(" ")
}

pub fn hms(sec: u64) -> String {
    if sec >= 3600 {
        format!("{}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
    } else {
        format!("{}:{:02}", sec / 60, sec % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeros() {
        assert_eq!(clean_number(" 06 12.34-56 78 "), "0612345678");
        assert_eq!(clean_number("+33 (0)6 12 34 56 78"), "+33612345678");
        assert_eq!(number_key("+33612345678"), number_key("06 12 34 56 78"));
        assert_ne!(number_key("17"), number_key("18"));
        assert_ne!(number_key("*123"), number_key("#123"));
        assert!(same_number("0033612345678", "06 12 34 56 78") && same_number("33612345678", "+33612345678") && same_number("0032475123456", "+32 475 12 34 56"));
        // Un Belge et un Français ne se confondent pas ; sans indicatif, on ne peut pas trancher.
        assert!(!same_number("+32475123456", "0475123456") && !maybe_same("+32475123456", "+33475123456"));
        assert!(maybe_same("+32475123456", "0475123456") && maybe_same("02 123 45 67", "+3221234567") && maybe_same("612345678", "+34612345678"));
        assert!(!maybe_same("3260", "+323260") && !maybe_same("0612345678", "0712345678"));
        assert!(number_has("+33612345678", "0612") && number_has("0612345678", "+33612") && !number_has("0612345678", "0713") && !number_has("06", ""));
        assert!(!number_has("0612345678", "00") && number_has("+32475123456", "0032475"));
        assert_eq!(pretty("+33612345678"), "06 12 34 56 78");
        assert_eq!(pretty("3260"), "3260");
        assert_eq!(pretty("0044207123456"), "0044207123456");
        assert_eq!(pretty("anonymous"), "anonymous");
    }
}
