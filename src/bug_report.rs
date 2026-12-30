//! Envoi d'un rapport de bug (avec archive ZIP des logs) vers radiotools.be, repris de RT One.
//! Le serveur est le même : le rapport commence par « [RT Link] » pour les distinguer.

use chrono::{Local, NaiveDate};
use serde::Deserialize;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

pub const BUG_REPORT_URL: &str = "https://www.radiotools.be/rtone/bug_report.php";
/// Écrit en base64 pour l'envoi, il grossit d'un tiers : 7,3 Mo, sous la limite de 8 Mo du serveur.
const MAX_ZIP_BYTES: usize = 5_500_000;

#[derive(Clone, Debug, Default)]
pub enum BugState {
    #[default]
    Idle,
    Sending,
    Sent(String),
    Error(String),
}

pub struct BugReport {
    pub name: String,
    pub email: String,
    /// Jour du problème (AAAA-MM-JJ), à choisir : seuls ses journaux partent.
    pub day: String,
    /// Heure, écrite librement.
    pub time: String,
    pub description: String,
    pub include_logs: bool,
    pub state: BugState,
    rx: Option<Receiver<Result<String, String>>>,
}

impl Default for BugReport {
    fn default() -> Self {
        Self {
            name: String::new(),
            email: String::new(),
            day: String::new(),
            time: String::new(),
            description: String::new(),
            include_logs: true,
            state: BugState::Idle,
            rx: None,
        }
    }
}

#[derive(Deserialize)]
struct ServerReply {
    ok: bool,
    #[serde(default)]
    message: String,
    #[serde(default)]
    error: String,
}

impl BugReport {
    pub fn sending(&self) -> bool {
        self.rx.is_some()
    }

    /// Le jour choisi ; ni une date mal écrite, ni un jour à venir.
    pub fn picked(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(self.day.trim(), "%Y-%m-%d").ok().filter(|d| *d <= Local::now().date_naive())
    }

    /// Lance l'envoi en arrière-plan pour ne pas figer l'interface.
    pub fn send(&mut self) {
        if self.rx.is_some() {
            return;
        }
        let Some(day) = self.picked() else {
            self.state = BugState::Error(t!("Choisissez le jour où le problème s'est produit.").into());
            return;
        };
        let desc = self.description.trim().to_string();
        if desc.is_empty() {
            self.state = BugState::Error(t!("Merci de décrire le problème avant d'envoyer.").into());
            return;
        }
        let email = self.email.trim().to_string();
        if !email.is_empty() && (!email.contains('@') || !email.contains('.')) {
            self.state = BugState::Error(t!("L'adresse e-mail saisie semble invalide.").into());
            return;
        }

        let name = self.name.trim().to_string();
        let occurred_at = format!("{} {}", day.format("%d/%m/%Y"), self.time.trim()).trim().to_string();
        let include_logs = self.include_logs;
        let version = crate::updater::display_version(crate::updater::CURRENT_VERSION);
        let os = format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH);

        self.state = BugState::Sending;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);

        std::thread::spawn(move || {
            let res = (|| -> Result<String, String> {
                let zip_bytes = if include_logs {
                    zip_files(&day_files(&rt_bricks::logger::logs_dir(), day))?
                } else {
                    None
                };
                post_report(
                    BUG_REPORT_URL,
                    &name,
                    &email,
                    &occurred_at,
                    &desc,
                    &version,
                    &os,
                    zip_bytes.as_deref(),
                )
            })();
            let _ = tx.send(res);
        });
    }

    /// Relève le résultat de l'envoi en cours.
    pub fn poll(&mut self) {
        let Some(rx) = self.rx.as_ref() else { return };
        match rx.try_recv() {
            Ok(Ok(msg)) => {
                self.rx = None;
                self.state = BugState::Sent(msg);
                self.description.clear();
            }
            Ok(Err(e)) => {
                self.rx = None;
                self.state = BugState::Error(e);
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
                self.state = BugState::Error(t!("L'envoi a été interrompu.").into());
            }
        }
    }
}

/// Journaux d'un jour, relus au plus toutes les deux secondes (la page se redessine en continu) : nombre et taille.
pub fn log_files_seen(day: NaiveDate) -> (usize, u64) {
    type Seen = (std::time::Instant, NaiveDate, (usize, u64));
    thread_local!(static SEEN: std::cell::Cell<Option<Seen>> = const { std::cell::Cell::new(None) });
    match SEEN.get() {
        Some((t, d, n)) if d == day && t.elapsed() < Duration::from_secs(2) => n,
        _ => {
            let l = day_files(&rt_bricks::logger::logs_dir(), day);
            let n = (l.len(), l.iter().filter_map(|(_, p)| fs::metadata(p).ok()).map(|m| m.len()).sum());
            SEEN.set(Some((std::time::Instant::now(), day, n)));
            n
        }
    }
}

/// Journaux de ce jour-là dans `dir` : le journal complet, puis celui des erreurs.
fn day_files(dir: &Path, day: NaiveDate) -> Vec<(String, PathBuf)> {
    let names = ["rt-link", "rt-link-errors"].map(|n| format!("{n}-{}.log", day.format("%Y-%m-%d")));
    names.into_iter().map(|n| (n.clone(), dir.join(n))).filter(|(_, p)| p.is_file()).collect()
}

/// Ces fichiers dans un ZIP en mémoire ; rien s'il n'y en a aucun.
fn zip_files(files: &[(String, PathBuf)]) -> Result<Option<Vec<u8>>, String> {
    let mut buf = Cursor::new(Vec::new());
    let mut added = 0usize;
    {
        let mut zip = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, path) in files {
            let Ok(data) = fs::read(path) else { continue };
            let data = rt_bricks::logger::hide_passwords(&String::from_utf8_lossy(&data)).into_bytes();
            if zip.start_file(name, opts).is_ok() && zip.write_all(&data).is_ok() {
                added += 1;
            }
        }
        zip.finish().map_err(|e| tf!("Erreur lors de la création du ZIP : {e}"))?;
    }
    let out = buf.into_inner();
    if out.len() > MAX_ZIP_BYTES {
        return Err(t!("Les journaux de ce jour sont trop lourds pour être envoyés. Décochez leur envoi.").into());
    }
    Ok((added > 0).then_some(out))
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = if chunk.len() > 1 { chunk[1] as usize } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as usize } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(n >> 18) & 0x3F] as char);
        out.push(TABLE[(n >> 12) & 0x3F] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) & 0x3F] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n & 0x3F] as char } else { '=' });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn post_report(
    url: &str,
    name: &str,
    email: &str,
    occurred_at: &str,
    description: &str,
    version: &str,
    os: &str,
    zip_data: Option<&[u8]>,
) -> Result<String, String> {
    let payload = serde_json::json!({
        "name": name,
        "email": email,
        "occurred_at": occurred_at,
        "app": "RT Link",
        "description": format!("[RT Link {version}] {description}"),
        "version": version,
        "os": os,
        "logs_zip_b64": zip_data.map(base64_encode).unwrap_or_default(),
    });
    let body = payload.to_string();

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .build();

    let ua = format!("RT-Link/{version}");
    let resp = agent
        .post(url)
        .set("User-Agent", &ua)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json; charset=utf-8")
        .send_string(&body);

    match resp {
        Ok(r) => {
            let text = r.into_string().unwrap_or_default();
            if let Ok(reply) = serde_json::from_str::<ServerReply>(&text) {
                if reply.ok {
                    Ok(if reply.message.is_empty() {
                        t!("Rapport envoyé avec succès.").into()
                    } else {
                        reply.message
                    })
                } else {
                    Err(if reply.error.is_empty() {
                        t!("Le serveur a refusé le rapport.").into()
                    } else {
                        reply.error
                    })
                }
            } else {
                // Page d'erreur, ou portail d'un réseau public : le rapport n'est pas arrivé.
                Err(t!("Le serveur n'a pas confirmé la réception du rapport : réessayez plus tard.").into())
            }
        }
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            if let Ok(reply) = serde_json::from_str::<ServerReply>(&text) {
                if !reply.error.is_empty() {
                    return Err(reply.error);
                }
            }
            Err(tf!("Erreur du serveur ({code})."))
        }
        Err(ureq::Error::Transport(t)) => Err(tf!("Connexion impossible : {t}")),
    }
}

/// Ouvre le dossier des journaux dans l'explorateur de fichiers.
pub fn open_logs_folder() {
    let dir = rt_bricks::logger::logs_dir();
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(&dir).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&dir).spawn();
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};

    /// Le rapport part tel que le serveur de RT One l'attend, avec un vrai ZIP des journaux.
    #[test]
    fn rapport_envoye() {
        let dir = std::env::temp_dir().join("rtlink-rapport");
        let _ = fs::remove_dir_all(&dir);
        rt_bricks::logger::init(dir.clone());
        rt_bricks::logger::log("INFO", "ligne normale");
        rt_bricks::logger::log("ERROR", "ligne d'erreur");
        // Un autre jour, qui ne doit pas partir.
        fs::write(dir.join("rt-link-2020-01-01.log"), "vieille ligne").unwrap();
        let today = Local::now().date_naive();
        assert_eq!(log_files_seen(today).0, 2);
        assert!(rt_bricks::logger::displayed_errors().iter().any(|e| e.message == "ligne d'erreur"));
        let zip = zip_files(&day_files(&dir, today)).unwrap();
        let mut z = zip::ZipArchive::new(Cursor::new(zip.clone().unwrap())).unwrap();
        let mut all = String::new();
        for i in 0..z.len() {
            z.by_index(i).unwrap().read_to_string(&mut all).unwrap();
        }
        assert!(all.contains("ligne normale") && all.contains("ligne d'erreur") && !all.contains("vieille"));

        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/bug", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut len = 0;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let ok = r#"{"ok":true,"message":"Merci"}"#;
            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{ok}", ok.len()).unwrap();
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()
        });
        assert_eq!(post_report(&url, "Léa", "", "hier", "Ça coupe", "1.0", "windows", zip.as_deref()), Ok("Merci".into()));
        let v = server.join().unwrap();
        assert_eq!(v["description"], "[RT Link 1.0] Ça coupe");
        assert_eq!(v["app"], "RT Link");
        assert!(v["logs_zip_b64"].as_str().unwrap().starts_with("UEsDB"));
    }
}
