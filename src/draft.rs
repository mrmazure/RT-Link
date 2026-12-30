//! Copie de secours de la playlist en cours de modification, écrite sur ce PC au fil des changements.
//!
//! Elle disparaît quand la playlist est sauvée ou abandonnée. Si elle est encore là au démarrage, c'est que
//! le programme s'est arrêté avant : la playlist et les sons jamais partis sont reproposés ensemble.

use crate::app::{App, Confirm, Next, View};
use crate::bridge::file_name;
use crate::client::ConnCfg;
use crate::editor::KINDS;
use crate::item;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub station: String,
    /// Adresse de RT One : deux radios peuvent porter le même nom. Vide dans une copie d'avant.
    pub address: String,
    /// Date de la copie, à montrer.
    pub at: String,
    pub playlist: Value,
    /// Sons de cette playlist qui sont encore sur ce PC, avec leur type.
    pub files: Vec<(String, String)>,
}

fn path() -> PathBuf {
    ConnCfg::folder().join("brouillon.json")
}

pub fn load() -> Option<Draft> {
    let _ = over();
    let d: Draft = serde_json::from_slice(&std::fs::read(path()).ok()?).ok()?;
    d.playlist["items"].is_array().then_some(d)
}

/// Copies laissées pour plus tard, de la plus ancienne à la plus récente.
fn waiting() -> Vec<(PathBuf, Draft)> {
    let Ok(dir) = std::fs::read_dir(ConnCfg::folder()) else { return vec![] };
    let mut all: Vec<PathBuf> = dir.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("brouillon-attente-") && n.ends_with(".json"))).collect();
    all.sort();
    all.into_iter().filter_map(|p| Some((p.clone(), serde_json::from_slice::<Draft>(&std::fs::read(&p).ok()?).ok()?))).filter(|(_, d)| d.playlist["items"].is_array()).collect()
}

/// Reprend la première copie en attente que `mine` accepte : elle redevient la copie en cours.
fn wake(mine: impl Fn(&Draft) -> bool) -> Option<Draft> {
    let (from, d) = waiting().into_iter().find(|(_, d)| mine(d))?;
    let _ = over();
    std::fs::rename(from, path()).ok()?;
    Some(d)
}

/// Met la copie en cours de côté.
fn set_aside() -> std::io::Result<()> {
    let _ = over();
    let name = format!("brouillon-attente-{}.json", chrono::Local::now().format("%Y%m%d%H%M%S%3f"));
    std::fs::rename(path(), ConnCfg::folder().join(name))
}

/// Sons des copies en attente : ils restent sur ce PC.
pub fn waiting_sounds() -> Vec<PathBuf> {
    waiting().into_iter().flat_map(|(_, d)| d.files).map(|f| PathBuf::from(f.0)).collect()
}

/// Écriture en cours, à côté : un disque lent ne fige pas l'écran. Une seule à la fois.
static BUSY: Mutex<Option<JoinHandle<std::io::Result<()>>>> = Mutex::new(None);

/// Attend la fin de l'écriture en cours, et en rend le résultat.
pub fn over() -> std::io::Result<()> {
    match BUSY.lock().unwrap_or_else(|e| e.into_inner()).take() {
        Some(j) => j.join().unwrap_or_else(|_| Err(std::io::Error::other("écriture interrompue"))),
        None => Ok(()),
    }
}

/// Rend le résultat de la fois d'avant.
fn write(d: Draft) -> std::io::Result<()> {
    let last = over();
    let job = std::thread::spawn(move || crate::client::write_safe(&path(), &serde_json::to_vec(&d)?));
    *BUSY.lock().unwrap_or_else(|e| e.into_inner()) = Some(job);
    last
}

fn forget() {
    let _ = over();
    let _ = std::fs::remove_file(path());
}

/// « http:// » ou « https:// » mènent au même RT One.
fn bare(url: &str) -> &str {
    url.split_once("://").map_or(url, |x| x.1)
}

/// Retire ce qui utilise un son disparu de ce PC. Rend le nombre de sons perdus.
fn without_lost(p: &mut Value, files: &[(String, String)], there: impl Fn(&str) -> bool) -> usize {
    let lost: Vec<&str> = files.iter().map(|f| f.0.as_str()).filter(|f| !there(f)).collect();
    if let Some(l) = p["items"].as_array_mut() {
        l.retain(|i| !lost.contains(&item::text(i, "path")));
        for i in l.iter_mut().filter(|i| lost.contains(&item::text(i, "carpet"))) {
            i["carpet"] = json!("");
        }
    }
    lost.len()
}

#[derive(Default)]
pub struct Keeper {
    /// Copie d'une session précédente, tant que la personne n'a pas répondu.
    pub old: Option<Draft>,
    /// Copie en train d'être reprise : sa playlist s'ouvre dans RT One.
    resume: Option<Draft>,
    /// Ce que contient le fichier, et quand il a été écrit.
    last: Option<Value>,
    at: Option<Instant>,
    /// Changements abandonnés en fermant : plus rien à garder.
    off: bool,
}

impl Keeper {
    pub fn load() -> Self {
        Keeper { old: load().or_else(|| wake(|_| true)), ..Default::default() }
    }

    /// Sons de la playlist en train d'être reprise.
    pub fn coming(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.resume.iter().flat_map(|d| d.files.iter().cloned())
    }
}

impl App {
    fn station(&self) -> String {
        self.status.as_ref().map(|s| s.0.station.clone()).unwrap_or_default()
    }

    /// Cette copie vient-elle de ce RT One ?
    fn from_here(&self, d: &Draft) -> bool {
        if d.address.is_empty() { d.station.is_empty() || d.station == self.station() } else { bare(&d.address) == bare(&self.cfg.base_url()) }
    }

    /// À chaque passage : la copie suit la playlist, une écriture par seconde au plus.
    pub fn note_draft(&mut self) {
        if self.keep.resume.is_some() {
            // L'ouverture n'a pas abouti : la question revient.
            if self.ple.loading.is_none() && self.confirm.is_none() && self.connected {
                self.keep.old = self.keep.resume.take();
                self.ask_resume();
            }
            return;
        }
        if self.keep.old.is_some() || self.keep.off {
            return;
        }
        if !self.ple.dirty() {
            if self.keep.last.take().is_some() {
                forget();
            }
        } else if self.keep.at.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            self.keep.at = Some(Instant::now());
            if self.keep.last != self.ple.edit {
                self.keep_draft();
            }
        }
    }

    /// Écrit la copie tout de suite.
    pub fn keep_draft(&mut self) {
        let Some(playlist) = self.ple.edit.clone().filter(|_| self.ple.dirty()) else { return };
        let files = self.pending_sounds().into_iter().map(|(p, k)| (p, k.to_string())).collect();
        self.keep.last = Some(playlist.clone());
        let d = Draft { station: self.station(), address: self.cfg.base_url(), at: chrono::Local::now().format("%d/%m à %H:%M").to_string(), playlist, files };
        if let Err(e) = write(d) {
            self.fail(tf!("Copie de secours de la playlist impossible : {e}"));
        }
        self.keep.at = Some(Instant::now());
    }

    /// Changements abandonnés à la fermeture.
    pub fn drop_draft(&mut self) {
        self.keep.off = true;
        forget();
    }

    /// Repropose ce qui était en cours à la fin de la session précédente.
    pub fn ask_resume(&mut self) {
        if self.keep.old.is_none() && self.keep.resume.is_none() && self.keep.last.is_none() && !self.ple.dirty() {
            // Laissée pour plus tard, et c'est maintenant sa radio.
            self.keep.old = wake(|d| self.from_here(d));
        }
        let (list, files) = (self.keep.old.is_some(), !self.br.leftover.is_empty());
        if list || files {
            self.confirm = Some(Confirm::Resume { list, files });
        }
    }

    /// « Plus tard » : rien n'est repris ni perdu. La question revient au prochain démarrage, ou avec la bonne radio.
    pub fn resume_later(&mut self) {
        if self.keep.old.is_none() {
            return;
        }
        match set_aside() {
            Ok(()) => self.keep.old = None,
            // Elle reste la copie en cours : la question reviendra.
            Err(e) => self.fail(tf!("Copie de secours de la playlist impossible : {e}")),
        }
    }

    /// Réponse : reprendre la playlist, et envoyer les fichiers. Ce qui n'est pas repris est oublié.
    pub fn resume(&mut self, list: bool, send: bool) {
        let draft = self.keep.old.take();
        if let Some(d) = draft.as_ref().filter(|_| list) {
            for (f, _) in d.files.iter().filter(|f| Path::new(&f.0).is_file()) {
                rt_bricks::remote::add_local(f);
            }
        }
        let left = self.br.leftover.clone();
        if send {
            self.start_upload_explicit(left);
        } else {
            self.br.leftover.clear();
        }
        match draft.filter(|_| list) {
            Some(mut d) => {
                self.view = View::Playlists;
                // Le fichier est toujours là : il s'effacera avec la playlist sauvée, même tout de suite.
                self.keep.last = Some(Value::Null);
                let known = d.playlist["id"].as_u64().filter(|id| *id != 0 && self.from_here(&d));
                if let Some(id) = known {
                    // La version de RT One d'abord, réservée à ce poste ; les changements d'ici reviennent dessus.
                    self.run(Next::Open(id));
                    self.keep.resume = Some(d);
                } else {
                    self.close_playlist();
                    d.playlist["id"] = json!(0);
                    d.playlist["rev"] = json!(1);
                    self.put_draft(d, "");
                }
            }
            None => forget(),
        }
    }

    /// Elle a été supprimée de RT One depuis. Faux si aucune reprise n'était en cours.
    pub fn resume_gone(&mut self) -> bool {
        let Some(mut d) = self.keep.resume.take() else { return false };
        d.playlist["id"] = json!(0);
        d.playlist["rev"] = json!(1);
        self.put_draft(d, t!(" : elle n'est plus dans RT One, « Sauver » l'y remettra"));
        true
    }

    /// La playlist demandée par une reprise vient de s'ouvrir.
    pub fn resumed(&mut self) {
        let Some(id) = self.ple.id().filter(|id| self.keep.resume.as_ref().is_some_and(|d| d.playlist["id"] == *id)) else { return };
        let Some(mut d) = self.keep.resume.take() else { return };
        if self.ple.held.is_some() || !self.ple.edits(id) {
            // Prise par quelqu'un d'autre : rien n'est perdu, les changements vont dans une copie.
            self.close_playlist();
            d.playlist["id"] = json!(0);
            d.playlist["rev"] = json!(1);
            d.playlist["title"] = json!(format!("{} (copie)", item::text(&d.playlist, "title")));
            return self.put_draft(d, t!(" dans une copie : l'originale n'est pas modifiable en ce moment"));
        }
        debug_assert_eq!(self.ple.id(), Some(id));
        let moved = self.ple.edit.as_ref().is_some_and(|e| e["rev"] != d.playlist["rev"]);
        self.put_draft(d, if moved { t!(". Attention : elle a aussi changé dans RT One, « Sauver » vous demandera laquelle garder") } else { "" });
    }

    fn put_draft(&mut self, mut d: Draft, more: &str) {
        let lost = without_lost(&mut d.playlist, &d.files, |f| Path::new(f).is_file());
        let title = item::text(&d.playlist, "title").to_string();
        self.ple.tab = KINDS.iter().position(|k| d.playlist["kind"] == *k).unwrap_or(0);
        self.ple.edit = Some(d.playlist);
        let cat = self.cat.clone();
        self.ple.refresh_templates(&cat);
        if lost > 0 {
            return self.fail(tf!("« {title} » reprise{more}. {lost} fichier(s) introuvable(s) sur ce PC : leurs lignes ont été retirées"));
        }
        self.say(tf!("« {title} » reprise{more}"));
    }

    /// Ce que propose la fenêtre de reprise : la playlist, puis les fichiers.
    pub fn resume_text(&self) -> (Option<String>, Vec<String>) {
        let list = self.keep.old.as_ref().map(|d| {
            let from = if self.from_here(d) { String::new() } else { tf!(", faite avec {}", d.station) };
            tf!("« {} »  ·  {} objets  ·  modifiée le {}{from}", item::text(&d.playlist, "title"), d.playlist["items"].as_array().map_or(0, |l| l.len()), d.at)
        });
        (list, self.br.leftover.iter().map(|f| file_name(&f.0).to_string()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meme_radio_chiffree_ou_non() {
        assert_eq!(bare("http://192.168.1.5:9420"), bare("https://192.168.1.5:9420"));
        assert_ne!(bare("https://a.be:9420"), bare("https://b.be:9420"));
    }

    #[test]
    fn sons_disparus_retires() {
        let mut p = json!({ "items": [{ "path": "a.wav" }, { "path": "b.wav", "carpet": "a.wav" }, { "path": "D:/radio/c.mp3" }] });
        let files = [("a.wav".to_string(), "File".to_string()), ("b.wav".into(), "File".into())];
        assert_eq!(without_lost(&mut p, &files, |f| f == "b.wav"), 1);
        assert_eq!(p["items"], json!([{ "path": "b.wav", "carpet": "" }, { "path": "D:/radio/c.mp3" }]));
    }
}
