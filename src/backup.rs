//! Sauvegardes automatiques : une archive zip des réglages, de l'annuaire et du journal.

use crate::config::{BackupConfig, CONFIG, CONTACTS, JOURNAL};
use chrono::{Local, NaiveDateTime};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const FILES: [&str; 3] = [CONFIG, CONTACTS, JOURNAL];
/// Bien au-delà d'un vrai fichier : une archive piégée ne remplit pas la mémoire.
const MOST: u64 = 256 << 20;
const HEAD: &str = "RT Voip ";
const STAMP: &str = "%Y-%m-%d %Hh%Mm%S";

pub fn folder(cfg: &BackupConfig, data: &Path) -> PathBuf {
    if cfg.folder.trim().is_empty() { data.join("Sauvegardes") } else { PathBuf::from(cfg.folder.trim()) }
}

/// La date écrite dans le nom, et rien d'autre : un fichier posé là par quelqu'un n'est jamais une sauvegarde.
fn stamp(name: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(name.strip_prefix(HEAD)?.strip_suffix(".zip")?, STAMP).ok()
}

/// Les sauvegardes du dossier, la plus récente en premier.
pub fn list(dir: &Path) -> Vec<(NaiveDateTime, PathBuf)> {
    let mut v: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|f| Some((stamp(&f.file_name().to_string_lossy())?, f.path()))).collect();
    v.sort_by(|a, b| b.cmp(a));
    v
}

pub fn due(cfg: &BackupConfig, last: Option<NaiveDateTime>, now: NaiveDateTime) -> bool {
    // Une date dans le futur (horloge remise à l'heure) ne bloque pas les suivantes.
    cfg.enabled && last.is_none_or(|t| t > now || (now - t).num_minutes() >= cfg.every_hours as i64 * 60)
}

/// Fait une sauvegarde, puis retire les trop vieilles. Rien n'est retiré si la sauvegarde a échoué.
pub fn run(cfg: &BackupConfig, data: &Path, now: NaiveDateTime) -> Result<PathBuf, String> {
    let dir = folder(cfg, data);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{} : {e}", dir.display()))?;
    let to = dir.join(format!("{HEAD}{}.zip", now.format(STAMP)));
    make(data, &to)?;
    if cfg.keep_days > 0 {
        for (t, p) in list(&dir).into_iter().skip(1) {
            if (now - t).num_days() >= cfg.keep_days as i64 {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    Ok(to)
}

fn make(data: &Path, to: &Path) -> Result<(), String> {
    let tmp = to.with_extension("en-cours");
    let go = || -> Result<(), String> {
        let err = |e: std::io::Error| e.to_string();
        let mut z = zip::ZipWriter::new(std::fs::File::create(&tmp).map_err(err)?);
        for n in FILES {
            let p = data.join(n);
            if p.exists() {
                z.start_file(n, zip::write::SimpleFileOptions::default()).map_err(|e| e.to_string())?;
                z.write_all(&std::fs::read(&p).map_err(err)?).map_err(err)?;
            }
        }
        z.finish().map_err(|e| e.to_string())?.sync_all().map_err(err)?;
        read(&tmp)?;
        std::fs::rename(&tmp, to).map_err(err)
    };
    go().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        tf!("Sauvegarde impossible : {e}")
    })
}

/// Le contenu d'une archive, vérifié en entier.
fn read(p: &Path) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let mut all = vec![];
    for n in FILES {
        if let Ok(mut f) = z.by_name(n) {
            let mut b = vec![];
            f.by_ref().take(MOST + 1).read_to_end(&mut b).map_err(|e| e.to_string())?;
            let most = if n == CONFIG { 5 << 20 } else { MOST };
            if b.len() as u64 > most {
                return Err(tf!("{n} est illisible"));
            }
            if n != JOURNAL && serde_json::from_slice::<serde_json::Value>(&b).is_err() {
                return Err(tf!("{n} est illisible"));
            }
            all.push((n, b));
        }
    }
    if all.is_empty() { Err(t!("ce n'est pas une sauvegarde de RT Voip").into()) } else { Ok(all) }
}

/// Remet une sauvegarde en place. Les données actuelles sont d'abord sauvegardées à part, et leur archive est rendue ;
/// un ordinateur neuf n'en a pas.
pub fn restore(from: &Path, data: &Path) -> Result<Option<PathBuf>, String> {
    let all = read(from)?;
    if !FILES.iter().any(|n| data.join(n).exists()) {
        put(all, data)?;
        return Ok(None);
    }
    let dir = data.join("Avant restauration");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe = dir.join(format!("{HEAD}{}.zip", Local::now().format(STAMP)));
    make(data, &safe)?;
    put(all, data)?;
    Ok(Some(safe))
}

fn put(all: Vec<(&str, Vec<u8>)>, data: &Path) -> Result<(), String> {
    all.into_iter().try_for_each(|(n, b)| crate::config::write_whole(&data.join(n), &b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sauver_nettoyer_restaurer() {
        let data = crate::config::temp_dir("sauvegarde");
        std::fs::write(data.join(CONFIG), r#"{"theme":"ocean"}"#).unwrap();
        std::fs::write(data.join(JOURNAL), "{}\n").unwrap();
        let cfg = BackupConfig::default();
        let day = |d: i64| NaiveDateTime::parse_from_str("2026-01-01 10h00m00", STAMP).unwrap() + chrono::Duration::days(d);
        let dir = folder(&cfg, &data);
        assert!(due(&cfg, None, day(0)));
        let first = run(&cfg, &data, day(0)).unwrap();
        run(&cfg, &data, day(200)).unwrap();
        std::fs::write(dir.join("RT Voip notes.zip"), "à moi").unwrap();
        run(&cfg, &data, day(366)).unwrap();
        let l = list(&dir);
        assert_eq!(l.iter().map(|x| x.0).collect::<Vec<_>>(), [day(366), day(200)]);
        assert!(!first.exists() && dir.join("RT Voip notes.zip").exists());
        assert!(!due(&cfg, Some(day(0)), day(0) + chrono::Duration::hours(23)));
        assert!(due(&cfg, Some(day(0)), day(1)) && due(&cfg, Some(day(5)), day(1)));
        // Restaurer remet l'ancien, et garde celui d'avant.
        std::fs::write(data.join(CONFIG), r#"{"theme":"light"}"#).unwrap();
        let safe = restore(&l[0].1, &data).unwrap().unwrap();
        assert!(std::fs::read_to_string(data.join(CONFIG)).unwrap().contains("ocean"));
        assert!(String::from_utf8(read(&safe).unwrap()[0].1.clone()).unwrap().contains("light"));
        assert!(restore(&dir.join("RT Voip notes.zip"), &data).is_err());
        // Une sauvegarde ratée ne supprime rien.
        std::fs::write(data.join(CONFIG), "{abîmé").unwrap();
        assert!(run(&cfg, &data, day(2000)).is_err());
        assert_eq!(list(&dir).len(), 2);
        std::fs::remove_dir_all(data).unwrap();
    }

    /// Un ordinateur neuf n'a encore rien à mettre de côté.
    #[test]
    fn restaurer_sur_un_ordinateur_neuf() {
        let (old, new) = (crate::config::temp_dir("plein"), crate::config::temp_dir("vide"));
        std::fs::write(old.join(CONFIG), r#"{"theme":"ocean"}"#).unwrap();
        let z = run(&BackupConfig::default(), &old, Local::now().naive_local()).unwrap();
        restore(&z, &new).unwrap();
        assert!(std::fs::read_to_string(new.join(CONFIG)).unwrap().contains("ocean"));
        for d in [old, new] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }
}
