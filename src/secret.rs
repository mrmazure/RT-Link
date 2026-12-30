//! Mots de passe chiffrés dans les réglages de RT Link, avec une clé rangée dans le coffre du système (Gestionnaire
//! d'identification sous Windows, Trousseau sous macOS, Secret Service sous Linux), comme dans RT One.
//!
//! Sans coffre, un mot de passe reste écrit en clair, comme avant : la liaison marche quand même. Un mot de passe
//! illisible (réglages copiés d'un autre PC) garde sa forme chiffrée dans le fichier tant qu'il n'est pas entré de nouveau.

use base64::{engine::general_purpose::STANDARD, Engine};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Début de tout mot de passe chiffré.
const MARK: &str = "rtlink-chiffre:1:";

type Key = [u8; 32];

/// Textes que ce PC n'a pas pu lire, par compte.
static UNREAD: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut b = [0; N];
    SystemRandom::new().fill(&mut b).ok()?;
    Some(b)
}

/// La clé de ce PC, créée la première fois.
#[cfg(not(test))]
fn from_vault() -> Result<Key, String> {
    let e = keyring::Entry::new("RT Link", "cle-des-mots-de-passe").map_err(|e| e.to_string())?;
    let read = || e.get_password().map(|t| STANDARD.decode(t).ok().and_then(|b| Key::try_from(b).ok()));
    match read() {
        Ok(Some(k)) => return Ok(k),
        Ok(None) => return Err("clé illisible".into()),
        Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(e.to_string()),
    }
    let k: Key = random().ok_or("aucun nombre au hasard")?;
    e.set_password(&STANDARD.encode(k)).map_err(|e| e.to_string())?;
    // Relue avant de servir : une clé mal rangée rendrait les mots de passe illisibles.
    match read() {
        Ok(Some(back)) if back == k => Ok(k),
        _ => Err("la clé n'a pas été gardée".into()),
    }
}

/// Les tests ne touchent pas au vrai coffre.
#[cfg(test)]
fn from_vault() -> Result<Key, String> {
    Ok([7; 32])
}

/// Le coffre n'a pas répondu au dernier essai : ce qui s'enregistre reste en clair.
static CLEAR: AtomicBool = AtomicBool::new(false);

pub fn in_clear() -> bool {
    CLEAR.load(Ordering::Relaxed)
}

/// Une panne du coffre ne dure pas forcément : il est redemandé, mais pas plus d'une fois toutes les vingt secondes.
fn key() -> Option<Key> {
    static KEY: Mutex<(Option<Key>, Option<Instant>)> = Mutex::new((None, None));
    let mut k = KEY.lock().unwrap_or_else(|e| e.into_inner());
    if k.0.is_none() && k.1.is_none_or(|t| t.elapsed() > Duration::from_secs(20)) {
        k.1 = Some(Instant::now());
        k.0 = from_vault().inspect_err(|e| rt_bricks::logger::log("WARN", &format!("Coffre du système indisponible, mots de passe non chiffrés : {e}"))).ok();
        CLEAR.store(k.0.is_none(), Ordering::Relaxed);
    }
    k.0
}

fn cipher(k: &Key) -> Option<LessSafeKey> {
    Some(LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, k).ok()?))
}

fn seal(k: &Key, text: &str) -> Option<String> {
    let nonce: [u8; NONCE_LEN] = random()?;
    let mut data = text.as_bytes().to_vec();
    cipher(k)?.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut data).ok()?;
    Some(format!("{MARK}{}", STANDARD.encode([&nonce[..], &data].concat())))
}

fn open(k: &Key, text: &str) -> Option<String> {
    let mut data = STANDARD.decode(text.strip_prefix(MARK)?).ok()?;
    if data.len() < NONCE_LEN {
        return None;
    }
    let mut body = data.split_off(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(&data).ok()?;
    let clear = cipher(k)?.open_in_place(nonce, Aad::empty(), &mut body).ok()?;
    String::from_utf8(clear.to_vec()).ok()
}

/// Avant d'écrire. `who` désigne le compte.
pub fn hide(who: &str, s: &mut String) {
    if s.is_empty() {
        if let Some(old) = UNREAD.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(who)) {
            s.clone_from(old);
        }
    } else if !s.starts_with(MARK) {
        if let Some(t) = key().and_then(|k| seal(&k, s)) {
            *s = t;
        }
    }
}

/// Après avoir lu : le mot de passe en clair, en mémoire seulement. Vide s'il est illisible.
pub fn show(who: &str, s: &mut String) {
    if s.starts_with(MARK) {
        match key().and_then(|k| open(&k, s)) {
            Some(t) => *s = t,
            None => {
                rt_bricks::logger::log("ERROR", "Un mot de passe est illisible sur ce PC : à entrer de nouveau");
                let old = std::mem::take(s);
                UNREAD.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(who.into(), old);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chiffre_puis_relu() {
        let (k, other): (Key, Key) = ([1; 32], [2; 32]);
        let a = seal(&k, "été:c#d/é").unwrap();
        assert!(a.starts_with(MARK) && a != seal(&k, "été:c#d/é").unwrap());
        assert_eq!((open(&k, &a).as_deref(), open(&other, &a), open(&k, "en clair")), (Some("été:c#d/é"), None, None));
        // Réglages d'un autre PC : illisible ici, mais pas perdu.
        let far = seal(&other, "x").unwrap();
        let mut s = far.clone();
        show("h|9420|Léa", &mut s);
        assert_eq!(s, "");
        hide("h|9420|Léa", &mut s);
        assert_eq!(s, far);
    }
}
