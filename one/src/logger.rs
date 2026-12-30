//! Journal de diagnostic quotidien, repris de RT One : un fichier par jour, et un autre pour les seules
//! erreurs (`rt-link-errors-AAAA-MM-JJ.log`). Rien n'est écrit tant que `init` n'a pas donné le dossier.

use chrono::Local;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

const MAX_MEMORY_ERRORS: usize = 2000;

#[derive(Clone, Debug)]
pub struct ErrorEntry {
    pub date: String,
    pub time: String,
    pub category: String,
    pub message: String,
}

static DIR: OnceLock<PathBuf> = OnceLock::new();
static ENABLED: AtomicBool = AtomicBool::new(true);
static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static ERRORS: OnceLock<Mutex<Vec<ErrorEntry>>> = OnceLock::new();
static LOADED_TODAY: AtomicBool = AtomicBool::new(false);

fn errors_buf() -> &'static Mutex<Vec<ErrorEntry>> {
    ERRORS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Retire d'un texte les mots de passe et les jetons écrits dans une adresse. Comme dans RT One.
pub fn hide_passwords(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        let url = &tail[..tail.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>')).unwrap_or(tail.len())];
        // Le dernier « @ » : un mot de passe peut lui-même en contenir un.
        let (host, query) = url.split_at(url.find('?').unwrap_or(url.len()));
        match (host.find(':'), host.rfind('@')) {
            (Some(a), Some(b)) if a < b => {
                out.push_str(&host[..=a]);
                out.push_str("***");
                out.push_str(&host[b..]);
            }
            _ => out.push_str(host),
        }
        // « ?token=... » vaut un mot de passe.
        for (i, part) in query.split_inclusive(['?', '&']).enumerate() {
            let cut = part.find('=').map_or(0, |c| c + 1);
            let name = part[..cut].to_lowercase();
            let secret = i > 0 && ["token", "key", "pass", "pwd", "secret", "auth", "sig"].iter().any(|k| name.contains(k));
            if secret {
                out.push_str(&part[..cut]);
                out.push_str("***");
                out.push_str(if part.ends_with('&') { "&" } else { "" });
            } else {
                out.push_str(part);
            }
        }
        rest = &tail[url.len()..];
    }
    out.push_str(rest);
    out
}

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn is_error_category(category: &str) -> bool {
    matches!(category.to_ascii_uppercase().as_str(), "ERROR" | "WARN" | "SILENCE" | "ALERT" | "ALERTE")
}

/// Dossier des journaux. Sans cet appel (essais), rien n'est gardé sur le disque.
pub fn init(dir: PathBuf) {
    let _ = fs::create_dir_all(&dir);
    let _ = DIR.set(dir);
}

pub fn logs_dir() -> PathBuf {
    DIR.get().cloned().unwrap_or_default()
}

pub fn today_error_log_path() -> PathBuf {
    let day = Local::now().format("%Y-%m-%d").to_string();
    logs_dir().join(format!("rt-link-errors-{day}.log"))
}

/// Liste des fichiers de log d'erreurs quotidiens (du plus récent au plus ancien).
pub fn error_log_files() -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(logs_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("rt-link-errors-") && n.ends_with(".log"))
        })
        .collect();
    files.sort();
    files.reverse();
    files
}

fn parse_error_line(date: &str, line: &str) -> Option<ErrorEntry> {
    let rest = line.strip_prefix('[')?;
    let (time, rest) = rest.split_once("] [")?;
    let (category, message) = rest.split_once("] ")?;
    Some(ErrorEntry {
        date: date.to_string(),
        time: time.to_string(),
        category: category.to_string(),
        message: message.to_string(),
    })
}

fn ensure_today_loaded() {
    if LOADED_TODAY.swap(true, Ordering::Relaxed) {
        return;
    }
    let path = today_error_log_path();
    let date = Local::now().format("%Y-%m-%d").to_string();
    if let Ok(content) = fs::read_to_string(path) {
        let mut loaded: Vec<ErrorEntry> = content.lines().filter_map(|l| parse_error_line(&date, l)).collect();
        if loaded.len() > MAX_MEMORY_ERRORS {
            loaded.drain(..loaded.len() - MAX_MEMORY_ERRORS);
        }
        if let Ok(mut buf) = errors_buf().lock() {
            // Le fichier contient déjà les erreurs notées depuis le lancement : les ajouter les montrerait deux fois.
            // S'il n'a pas pu être écrit, celles en mémoire restent.
            if loaded.len() >= buf.len() {
                *buf = loaded;
            }
        }
    }
}

/// Entrées d'erreurs actuellement affichées dans Configuration > Log.
pub fn displayed_errors() -> Vec<ErrorEntry> {
    ensure_today_loaded();
    errors_buf().lock().map(|b| b.clone()).unwrap_or_default()
}

/// Vide uniquement la fenêtre affichée dans le logiciel (ne supprime aucun fichier sur le disque).
pub fn clear_displayed_errors() {
    LOADED_TODAY.store(true, Ordering::Relaxed);
    if let Ok(mut buf) = errors_buf().lock() {
        buf.clear();
    }
}

/// Lit un fichier de log d'erreurs quotidien depuis le disque.
pub fn read_error_log_file(path: &Path) -> Vec<ErrorEntry> {
    let date = path
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("rt-link-errors-"))
        .unwrap_or("")
        .to_string();
    let Ok(content) = fs::read_to_string(path) else {
        return vec![];
    };
    content.lines().filter_map(|l| parse_error_line(&date, l)).collect()
}

/// Retire les fichiers de ce dossier plus vieux que `days` jours (0 : aucun), parmi ces extensions. `keep` : jamais.
pub fn tidy(dir: &Path, ext: &str, days: u32, keep: &[PathBuf]) {
    if days == 0 || dir.as_os_str().is_empty() {
        return;
    }
    let age = std::time::Duration::from_secs(days as u64 * 86_400);
    let old = |p: &Path| {
        let known = p.extension().and_then(|e| e.to_str()).is_some_and(|e| ext.split(' ').any(|x| x.eq_ignore_ascii_case(e)));
        known && !keep.iter().any(|k| k == p) && fs::symlink_metadata(p).ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok()?.elapsed().ok()).is_some_and(|a| a > age)
    };
    let n = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| old(p) && fs::remove_file(p).is_ok()).count();
    if n > 0 {
        log("INFO", &format!("{n} fichier(s) de plus de {days} jours supprimé(s) dans {}", dir.display()));
    }
}

#[test]
fn seuls_les_vieux_fichiers_partent() {
    let dir = std::env::temp_dir().join(format!("rtlink-tidy-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let put = |name: &str, days: u64| {
        let f = fs::File::create(dir.join(name)).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400)).unwrap();
        dir.join(name)
    };
    let keep = put("attend.WAV", 40);
    put("vieux.wav", 40);
    put("vieux.txt", 40);
    put("neuf.wav", 3);
    tidy(&dir, "wav mp3", 0, &[]);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 4);
    tidy(&dir, "wav mp3", 30, &[keep]);
    let mut left: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, ["attend.WAV", "neuf.wav", "vieux.txt"]);
    fs::remove_dir_all(dir).unwrap();
}

pub fn log(category: &str, msg: &str) {
    if DIR.get().is_none() {
        return;
    }
    let is_err = is_error_category(category);
    if !is_enabled() && !is_err {
        return;
    }
    let now = Local::now();
    let date = now.format("%Y-%m-%d").to_string();
    let ts = now.format("%H:%M:%S%.3f").to_string();
    let lock = LOCK.get_or_init(|| Mutex::new(()));
    if let Ok(_g) = lock.lock() {
        if is_enabled() {
            let path = logs_dir().join(format!("rt-link-{date}.log"));
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(f, "[{ts}] [{category}] {msg}");
            }
        }
        if is_err {
            let err_path = logs_dir().join(format!("rt-link-errors-{date}.log"));
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(err_path) {
                let _ = writeln!(f, "[{ts}] [{category}] {msg}");
            }
        }
    }
    if is_err {
        if let Ok(mut buf) = errors_buf().lock() {
            buf.push(ErrorEntry {
                date,
                time: ts,
                category: category.to_string(),
                message: msg.to_string(),
            });
            if buf.len() > MAX_MEMORY_ERRORS {
                let excess = buf.len() - MAX_MEMORY_ERRORS;
                buf.drain(..excess);
            }
        }
    }
}
