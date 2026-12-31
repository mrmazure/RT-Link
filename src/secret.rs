//! Mots de passe chiffrés dans la configuration.
//!
//! La clé est rangée dans le coffre du système (Gestionnaire d'identification sous Windows), comme dans RT One.
//! Sans coffre, rien n'est perdu : le mot de passe reste écrit en clair.

use base64::{engine::general_purpose::STANDARD, Engine};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use std::sync::OnceLock;

pub const MARK: &str = "rtvoip-chiffre:1:";
type Key = [u8; 32];

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut b = [0; N];
    SystemRandom::new().fill(&mut b).ok()?;
    Some(b)
}

#[cfg(not(test))]
fn vault() -> Option<Key> {
    let e = keyring::Entry::new("RT Voip", "cle-des-mots-de-passe").ok()?;
    let read = || e.get_password().map(|t| STANDARD.decode(t).ok().and_then(|b| Key::try_from(b).ok()));
    match read() {
        Ok(k) => return k,
        Err(keyring::Error::NoEntry) => {}
        Err(_) => return None,
    }
    let k: Key = random()?;
    e.set_password(&STANDARD.encode(k)).ok()?;
    // Relue avant de servir : une clé mal rangée rendrait les mots de passe illisibles.
    read().ok().flatten().filter(|back| *back == k)
}

/// Les tests ne touchent pas au vrai coffre.
#[cfg(test)]
fn vault() -> Option<Key> {
    Some([7; 32])
}

fn cipher() -> Option<LessSafeKey> {
    static KEY: OnceLock<Option<Key>> = OnceLock::new();
    let k = KEY.get_or_init(vault).as_ref()?;
    Some(LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, k).ok()?))
}

/// Le coffre répond : les mots de passe seront chiffrés.
pub fn available() -> bool {
    cipher().is_some()
}

/// Forme à écrire dans le fichier.
pub fn hide(text: &str) -> String {
    let seal = || {
        let nonce: [u8; NONCE_LEN] = random()?;
        let mut data = text.as_bytes().to_vec();
        cipher()?.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut data).ok()?;
        Some(format!("{MARK}{}", STANDARD.encode([&nonce[..], &data].concat())))
    };
    if text.is_empty() || text.starts_with(MARK) {
        return text.into();
    }
    seal().unwrap_or_else(|| text.into())
}

/// Le mot de passe en clair, ou `None` si ce PC n'a pas la clé.
pub fn show(text: &str) -> Option<String> {
    let Some(b) = text.strip_prefix(MARK) else { return Some(text.into()) };
    let mut data = STANDARD.decode(b).ok()?;
    if data.len() < NONCE_LEN {
        return None;
    }
    let mut body = data.split_off(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(&data).ok()?;
    let clear = cipher()?.open_in_place(nonce, Aad::empty(), &mut body).ok()?;
    String::from_utf8(clear.to_vec()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aller_et_retour() {
        let h = hide("mot de passé");
        assert!(h.starts_with(MARK) && !h.contains("mot"));
        assert_eq!(hide(&h), h);
        assert_eq!(show(&h).as_deref(), Some("mot de passé"));
        assert_eq!(show("en clair").as_deref(), Some("en clair"));
        assert_eq!(show("rtvoip-chiffre:1:AAAA"), None);
        assert_eq!(hide(""), "");
    }
}
