//! Ce qui est gardé dans `%APPDATA%/RT Voip/` : réglages, annuaire et journal des appels.

use crate::dsp::DspConfig;
use crate::secret;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const DEFAULT_DEVICE: &str = k!("Périphérique par défaut");
pub const NONE_DEVICE: &str = k!("Aucun (désactivé)");

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Account {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    pub server: String,
    pub port: u16,
    pub username: String,
    pub auth_user: String,
    pub password: String,
    pub display_name: String,
    pub local_port: u16,
    pub rtp_port_start: u16,
    /// `PCMA` (Europe) ou `PCMU`.
    pub codec: String,
    pub register_expires: u32,
    /// Annonce l'adresse publique vue par l'opérateur au lieu de celle du réseau local.
    pub public_contact: bool,
    /// Prend aussi les appels qui ne viennent pas du serveur de l'opérateur.
    pub any_source: bool,
}

impl Default for Account {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            enabled: true,
            server: String::new(),
            port: 5060,
            username: String::new(),
            auth_user: String::new(),
            password: String::new(),
            display_name: String::new(),
            local_port: 5062,
            rtp_port_start: 16000,
            codec: "PCMA".into(),
            register_expires: 120,
            public_contact: false,
            any_source: false,
        }
    }
}

impl Account {
    pub fn label(&self) -> String {
        match (self.name.trim(), self.username.trim()) {
            ("", "") => t!("Nouveau compte").into(),
            ("", u) => u.into(),
            (n, _) => n.into(),
        }
    }
    pub fn usable(&self) -> bool {
        self.enabled && !self.server.trim().is_empty() && !self.username.trim().is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AudioConfig {
    /// Vers la console : la voix des auditeurs à l'antenne.
    pub on_air_out: String,
    /// Depuis la console : ce qu'entendent les auditeurs à l'antenne et en attente (N-1).
    pub on_air_in: String,
    /// Casque ou haut-parleur du standardiste.
    pub off_air_out: String,
    /// Micro du standardiste.
    pub off_air_in: String,
    /// Faux : personne ne parle aux auditeurs hors antenne, un appel attend ou passe à l'antenne.
    pub off_air_enabled: bool,
    pub on_air_out_gain: f32,
    pub on_air_in_gain: f32,
    pub off_air_out_gain: f32,
    pub off_air_in_gain: f32,
    pub hold_feed_gain: f32,
    pub ringtone_enabled: bool,
    pub ringtone_volume: f32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        let d = || DEFAULT_DEVICE.to_string();
        Self {
            on_air_out: d(),
            on_air_in: d(),
            off_air_out: d(),
            off_air_in: d(),
            off_air_enabled: true,
            on_air_out_gain: 1.0,
            on_air_in_gain: 1.0,
            off_air_out_gain: 1.0,
            off_air_in_gain: 1.0,
            hold_feed_gain: 0.75,
            ringtone_enabled: true,
            ringtone_volume: 0.35,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum AlertWhen {
    /// La fenêtre est réduite.
    Reduced,
    /// Elle est réduite, ou un autre programme est devant.
    Behind,
    Never,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AlertConfig {
    pub when: AlertWhen,
    pub full_screen: bool,
    pub blink: bool,
}

impl Default for AlertConfig {
    fn default() -> Self {
        Self { when: AlertWhen::Reduced, full_screen: false, blink: true }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LogConfig {
    pub enabled: bool,
    /// Zéro : sans limite.
    pub days: u32,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self { enabled: true, days: 365 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BackupConfig {
    pub enabled: bool,
    pub every_hours: u32,
    /// Zéro : gardées pour toujours.
    pub keep_days: u32,
    /// Vide : à côté des données.
    pub folder: String,
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self { enabled: true, every_hours: 24, keep_days: 365, folder: String::new() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppConfig {
    pub station: String,
    pub accounts: Vec<Account>,
    /// Le compte qui reçoit les appels. `None` : tous.
    pub incoming: Option<u64>,
    /// Le compte proposé pour appeler. `None` : le premier.
    pub outgoing: Option<u64>,
    pub audio: AudioConfig,
    pub dsp: DspConfig,
    pub alert: AlertConfig,
    pub log: LogConfig,
    pub backup: BackupConfig,
    pub line_count: usize,
    pub flash_border_on_ring: bool,
    pub auto_hold_previous_off_air: bool,
    pub theme: String,
    /// Code de `i18n::LANGS`.
    pub lang: String,
    /// Compter ce PC parmi les utilisateurs (`ping.rs`).
    pub usage_stats: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            station: String::new(),
            accounts: vec![],
            incoming: None,
            outgoing: None,
            audio: AudioConfig::default(),
            dsp: DspConfig::default(),
            alert: AlertConfig::default(),
            log: LogConfig::default(),
            backup: BackupConfig::default(),
            line_count: 6,
            flash_border_on_ring: true,
            auto_hold_previous_off_air: true,
            theme: "dark".into(),
            lang: "fr".into(),
            usage_stats: true,
        }
    }
}

impl AppConfig {
    pub fn account(&self, id: u64) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }
    /// Le compte proposé pour un nouvel appel.
    pub fn caller_account(&self) -> Option<u64> {
        let ok = |id: &u64| self.account(*id).is_some_and(Account::usable);
        self.outgoing.filter(ok).or_else(|| self.accounts.iter().find(|a| a.usable()).map(|a| a.id))
    }
    pub fn takes_calls(&self, id: u64) -> bool {
        // Un compte supprimé ou coupé ne rend pas la station injoignable.
        match self.incoming.and_then(|i| self.account(i)).filter(|a| a.usable()) {
            Some(a) => a.id == id,
            None => true,
        }
    }
    /// Remet d'accord les choix par défaut et les comptes qui existent, et borne ce qui a pu être écrit à la main.
    pub fn tidy(&mut self) {
        let known: Vec<u64> = self.accounts.iter().map(|a| a.id).collect();
        self.incoming = self.incoming.filter(|i| known.contains(i));
        self.outgoing = self.outgoing.filter(|i| known.contains(i));
        self.line_count = self.line_count.clamp(1, crate::audio::MAX_LINES);
        self.backup.every_hours = self.backup.every_hours.max(1);
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Contact {
    pub name: String,
    pub city: String,
    pub notes: String,
    pub tag: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Contacts {
    pub entries: BTreeMap<String, Contact>,
}

impl Contacts {
    /// Le numéro tel qu'il est écrit dans l'annuaire, et sa fiche.
    pub fn find(&self, number: &str) -> Option<(&String, &Contact)> {
        use crate::model::{maybe_same, number_key};
        let key = number_key(number);
        if key.is_empty() {
            return None;
        }
        // Le même pays d'abord, sinon le même numéro écrit sans indicatif.
        self.entries.iter().find(|(n, _)| number_key(n) == key).or_else(|| self.entries.iter().find(|(n, _)| maybe_same(n, number)))
    }
}

/// Un appel terminé.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Record {
    /// Secondes depuis 1970.
    pub at: i64,
    pub incoming: bool,
    pub answered: bool,
    pub number: String,
    pub name: String,
    pub city: String,
    pub topic: String,
    pub tag: String,
    pub account: String,
    /// Durée depuis le décroché.
    pub talk_sec: u64,
    pub on_air_sec: u64,
    pub end: String,
    /// Notes de l'appel, quand elles ne sont pas déjà dans l'annuaire.
    pub notes: String,
}

impl Record {
    pub fn time(&self) -> chrono::DateTime<chrono::Local> {
        chrono::DateTime::from_timestamp(self.at, 0).unwrap_or_default().with_timezone(&chrono::Local)
    }
}

// ---------------------------------------------------------------- fichiers

pub const CONFIG: &str = "config.json";
pub const CONTACTS: &str = "contacts.json";
pub const JOURNAL: &str = "appels.jsonl";

fn base() -> PathBuf {
    std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" })))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    let dir = base().join("RT Voip");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Écrit à côté puis remplace : une coupure ne laisse jamais un fichier à moitié écrit.
pub fn write_whole(p: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = p.with_extension("tmp");
    let go = || {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, p)
    };
    go().map_err(|e: std::io::Error| format!("{} : {e}", p.display()))
}

/// Lit un fichier JSON. Illisible, il est mis de côté au lieu d'être écrasé par des réglages vides.
fn read_json<T: serde::de::DeserializeOwned + Default>(p: &Path, trouble: &mut Vec<String>) -> T {
    let Ok(s) = std::fs::read_to_string(p) else {
        if p.exists() {
            trouble.push(tf!("{} ne se lit pas", p.display()));
        }
        return T::default();
    };
    match serde_json::from_str(s.trim_start_matches('\u{feff}')) {
        Ok(v) => v,
        Err(e) => {
            let aside = p.with_extension(format!("abime-{}.json", chrono::Local::now().format("%Y%m%d-%H%M%S")));
            let _ = std::fs::rename(p, &aside);
            trouble.push(tf!("{} était abîmé ({e}). Il a été gardé sous le nom {}", p.display(), aside.file_name().unwrap_or_default().to_string_lossy()));
            T::default()
        }
    }
}

pub struct Store {
    pub dir: PathBuf,
    /// Ce qui s'est mal passé à l'ouverture, à montrer une fois.
    pub trouble: Vec<String>,
}

impl Store {
    pub fn open() -> Self {
        let mut s = Self { dir: data_dir(), trouble: vec![] };
        let old = base().join("RT Phone");
        if !s.dir.join(CONFIG).exists() && old.join(CONFIG).exists() {
            s.adopt(&old);
        }
        s
    }

    /// Première ouverture sous le nom RT Voip : reprend une copie de tout ce que RT Phone avait gardé.
    fn adopt(&mut self, old: &Path) {
        let read = |n: &str| std::fs::read_to_string(old.join(n)).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
        if let Some(v) = read(CONFIG) {
            let mut cfg: AppConfig = serde_json::from_value(v.clone()).unwrap_or_default();
            let sip = &v["sip"];
            let mut a: Account = serde_json::from_value(sip.clone()).unwrap_or_default();
            if !a.server.is_empty() || !a.username.is_empty() {
                a.id = 1;
                a.name = "Compte principal".into();
                cfg.accounts = vec![a];
                (cfg.incoming, cfg.outgoing) = (Some(1), Some(1));
            }
            if let Err(e) = self.save_config(&cfg) {
                self.trouble.push(e);
            }
        }
        if old.join(CONTACTS).exists() {
            let _ = std::fs::copy(old.join(CONTACTS), self.dir.join(CONTACTS));
        }
        let list = read("history.json").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let text = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or("").to_string();
        for v in list.iter().rev() {
            use chrono::TimeZone;
            let at = chrono::NaiveDateTime::parse_from_str(&text(v, "timestamp"), "%d/%m/%Y %H:%M:%S").ok();
            let at = at.and_then(|t| chrono::Local.from_local_datetime(&t).earliest()).map_or(0, |t| t.timestamp());
            let sec = v["duration_sec"].as_u64().unwrap_or(0);
            let r = Record {
                at,
                incoming: text(v, "direction") != "Sortant",
                answered: true,
                number: text(v, "number"),
                name: text(v, "name"),
                city: text(v, "city"),
                topic: text(v, "topic"),
                talk_sec: sec,
                on_air_sec: if v["went_on_air"].as_bool() == Some(true) { sec } else { 0 },
                ..Default::default()
            };
            let _ = self.add_record(&r);
        }
    }

    pub fn load_config(&mut self) -> AppConfig {
        let mut c: AppConfig = read_json(&self.dir.join(CONFIG), &mut self.trouble);
        // Avant les messages qui suivent.
        crate::i18n::set(&c.lang);
        for a in &mut c.accounts {
            match secret::show(&a.password) {
                Some(p) => a.password = p,
                None => {
                    // La forme chiffrée reste dans le fichier tant qu'un nouveau mot de passe n'est pas entré.
                    self.trouble.push(tf!("Le mot de passe du compte « {} » vient d'un autre ordinateur : entrez-le de nouveau", a.label()));
                }
            }
        }
        c.tidy();
        c
    }

    pub fn save_config(&self, c: &AppConfig) -> Result<(), String> {
        let mut c = c.clone();
        for a in &mut c.accounts {
            a.password = secret::hide(&a.password);
        }
        let s = serde_json::to_string_pretty(&c).map_err(|e| e.to_string())?;
        write_whole(&self.dir.join(CONFIG), s.as_bytes())
    }

    pub fn load_contacts(&mut self) -> Contacts {
        read_json(&self.dir.join(CONTACTS), &mut self.trouble)
    }

    pub fn save_contacts(&self, c: &Contacts) -> Result<(), String> {
        let s = serde_json::to_string_pretty(c).map_err(|e| e.to_string())?;
        write_whole(&self.dir.join(CONTACTS), s.as_bytes())
    }

    /// Le plus récent en premier. Une ligne abîmée est passée, les autres restent.
    pub fn load_journal(&self) -> Vec<Record> {
        let s = std::fs::read(self.dir.join(JOURNAL)).unwrap_or_default();
        let mut v: Vec<Record> = String::from_utf8_lossy(&s).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        v.sort_by_key(|r| std::cmp::Reverse(r.at));
        v
    }

    pub fn add_record(&self, r: &Record) -> Result<(), String> {
        let line = serde_json::to_string(r).map_err(|e| e.to_string())? + "\n";
        let p = self.dir.join(JOURNAL);
        let go = || {
            use std::io::{Read, Seek, SeekFrom};
            let mut f = std::fs::File::options().create(true).read(true).append(true).open(&p)?;
            // Dernière ligne coupée par une panne : on repart à la ligne au lieu de la prolonger.
            let mut last = [b'\n'];
            if f.metadata()?.len() > 0 {
                f.seek(SeekFrom::End(-1))?;
                f.read_exact(&mut last)?;
            }
            let start = if last[0] == b'\n' { "" } else { "\n" };
            f.write_all(format!("{start}{line}").as_bytes())
        };
        go().map_err(|e: std::io::Error| tf!("Journal des appels : {e}"))
    }

    pub fn save_journal(&self, newest_first: &[Record]) -> Result<(), String> {
        let mut s = String::new();
        for r in newest_first.iter().rev() {
            s += &serde_json::to_string(r).map_err(|e| e.to_string())?;
            s.push('\n');
        }
        write_whole(&self.dir.join(JOURNAL), s.as_bytes())
    }

    /// Retire du journal ce qui dépasse la durée choisie. Rend le nombre d'appels retirés.
    pub fn purge(&self, list: &mut Vec<Record>, days: u32, now: i64) -> Result<usize, String> {
        if days == 0 {
            return Ok(0);
        }
        let from = now - days as i64 * 86_400;
        let before = list.len();
        // Zéro : date illisible dans l'ancien journal, on la garde.
        list.retain(|r| r.at >= from || r.at == 0);
        let gone = before - list.len();
        if gone > 0 {
            self.save_journal(list)?;
        }
        Ok(gone)
    }
}

/// Le journal pour un tableur, avec la marque d'encodage qu'attend Excel. Point-virgule en Europe, virgule ailleurs.
pub fn csv(list: &[Record]) -> String {
    let far = matches!(crate::i18n::code(), "en" | "ja");
    let (sep, day) = if far { (",", "%Y-%m-%d") } else { (";", "%d/%m/%Y") };
    let q = |s: &str| {
        // Un texte qui commence comme une formule ne doit pas s'exécuter dans le tableur.
        let s = if s.trim_start().starts_with(['=', '@', '-', '+']) && s.chars().any(|c| c.is_alphabetic() || c == '=') { format!("'{s}") } else { s.into() };
        if s.contains([',', ';', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
    };
    let mut o = String::from("\u{feff}") + &t!("Date;Heure;Sens;Réponse;Numéro;Nom;Ville;Sujet;Étiquette;Compte;Durée (s);À l'antenne (s);Fin").replace(';', sep) + sep + t!("Notes") + "\r\n";
    for r in list {
        let t = r.time();
        let row = [
            t.format(day).to_string(),
            t.format("%H:%M:%S").to_string(),
            if r.incoming { t!("Entrant") } else { t!("Sortant") }.into(),
            if r.answered { t!("Oui") } else { t!("Non") }.into(),
            // Entre crochets de texte : le zéro du début ne se perd pas.
            crate::model::pretty(&r.number),
            r.name.clone(),
            r.city.clone(),
            r.topic.clone(),
            crate::model::tag_name(&r.tag).into(),
            r.account.clone(),
            r.talk_sec.to_string(),
            r.on_air_sec.to_string(),
            crate::i18n::show(&r.end),
            r.notes.clone(),
        ];
        o += &row.iter().map(|s| q(s)).collect::<Vec<_>>().join(sep);
        o += "\r\n";
    }
    o
}

#[cfg(test)]
pub fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rtvoip-{name}-{}", rand::random::<u32>()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reprise_de_rt_phone() {
        let (old, new) = (temp_dir("vieux"), temp_dir("neuf"));
        std::fs::write(old.join(CONFIG), r#"{"sip":{"enabled":true,"server":"sip.exemple.fr","port":5080,"username":"0100","auth_user":"","password":"secret","display_name":"Studio","local_port":5062,"rtp_port_start":16000,"codec":"PCMA","register_expires":120,"auto_register":true},"audio":{"on_air_out":"Carte A","on_air_in":"x","off_air_out":"y","off_air_in":"z","on_air_out_gain":1.2,"on_air_in_gain":1.0,"off_air_out_gain":1.0,"off_air_in_gain":1.0,"hold_feed_gain":0.5,"ringtone_enabled":false,"ringtone_volume":0.35},"line_count":4,"flash_border_on_ring":true,"auto_hold_previous_off_air":false,"theme":"ocean","touch_mode":true}"#).unwrap();
        std::fs::write(old.join("history.json"), r#"[{"timestamp":"29/12/2026 18:00:00","direction":"Entrant","number":"0612345678","name":"Camille","city":"","topic":"","duration_sec":65,"went_on_air":true}]"#).unwrap();
        std::fs::write(old.join(CONTACTS), r#"{"entries":{"06 12 34 56 78":{"name":"Camille","city":"Lyon","notes":"","tag":"VIP"}}}"#).unwrap();
        let mut s = Store { dir: new.clone(), trouble: vec![] };
        s.adopt(&old);
        let c = s.load_config();
        assert!(s.trouble.is_empty(), "{:?}", s.trouble);
        let a = &c.accounts[0];
        assert_eq!((a.server.as_str(), a.port, a.password.as_str(), c.incoming, c.outgoing), ("sip.exemple.fr", 5080, "secret", Some(1), Some(1)));
        assert_eq!((c.line_count, c.theme.as_str(), c.audio.on_air_out.as_str(), c.auto_hold_previous_off_air), (4, "ocean", "Carte A", false));
        let raw = std::fs::read_to_string(new.join(CONFIG)).unwrap();
        assert!(!raw.contains("\"secret\"") && raw.contains(secret::MARK));
        let j = s.load_journal();
        assert_eq!((j.len(), j[0].talk_sec, j[0].on_air_sec, j[0].time().format("%d/%m/%Y %H").to_string().as_str()), (1, 65, 65, "29/12/2026 18"));
        assert_eq!(s.load_contacts().find("+33612345678").unwrap().1.city, "Lyon");
        // L'original n'a pas bougé.
        assert!(std::fs::read_to_string(old.join(CONFIG)).unwrap().contains("\"secret\""));
        for d in [old, new] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn journal() {
        let dir = temp_dir("journal");
        let mut s = Store { dir: dir.clone(), trouble: vec![] };
        let now = 1_800_000_000;
        for d in [400, 30, 1] {
            s.add_record(&Record { at: now - d * 86_400, number: "0612345678".into(), name: "=1+1;x".into(), ..Default::default() }).unwrap();
        }
        // Panne au milieu d'une ligne : l'appel suivant n'est pas perdu.
        std::fs::File::options().append(true).open(dir.join(JOURNAL)).unwrap().write_all(b"{\"at\":18").unwrap();
        s.add_record(&Record { at: now, ..Default::default() }).unwrap();
        let mut l = s.load_journal();
        assert_eq!(l.len(), 4);
        assert_eq!(l[0].at, now);
        assert_eq!(s.purge(&mut l, 0, now).unwrap(), 0);
        assert_eq!(s.purge(&mut l, 365, now).unwrap(), 1);
        assert_eq!(s.load_journal(), l);
        let c = csv(&l);
        assert!(c.contains("06 12 34 56 78") && c.contains("\"'=1+1;x\""), "{c}");
        let c = csv(&[Record { name: "\t=cmd()".into(), notes: "lot, taille L".into(), ..Default::default() }]);
        assert!(c.contains("'\t=cmd()") && c.contains("\"lot, taille L\""), "{c}");
        crate::i18n::set("en");
        let c = csv(&[Record { at: now, ..Default::default() }]);
        crate::i18n::set("fr");
        assert!(c.contains("Date,Time,") && c.contains("2027-01-15,"), "{c}");
        // Un fichier abîmé est mis de côté.
        std::fs::write(dir.join(CONFIG), "{pas du json").unwrap();
        s.load_config();
        assert_eq!(s.trouble.len(), 1);
        assert!(std::fs::read_dir(&dir).unwrap().flatten().any(|f| f.file_name().to_string_lossy().contains("abime")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn choix_des_comptes() {
        let a = |id| Account { id, server: "s".into(), username: format!("u{id}"), ..Default::default() };
        let mut c = AppConfig { accounts: vec![a(1), a(2), a(3)], ..Default::default() };
        assert!(c.takes_calls(1) && c.takes_calls(3));
        assert_eq!(c.caller_account(), Some(1));
        (c.incoming, c.outgoing) = (Some(2), Some(3));
        assert!(c.takes_calls(2) && !c.takes_calls(1));
        assert_eq!(c.caller_account(), Some(3));
        c.accounts[1].enabled = false;
        c.accounts[2].enabled = false;
        assert!(c.takes_calls(1));
        assert_eq!(c.caller_account(), Some(1));
        c.accounts.remove(1);
        c.tidy();
        assert_eq!((c.incoming, c.outgoing), (None, Some(3)));
    }
}
