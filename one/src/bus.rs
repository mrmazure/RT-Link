//! Extrait de RT One.

const INTERNAL: &str = "Son interne du logiciel (boucle)";

/// Nom d'une carte son pour l'écran. Les réglages gardent le nom d'origine, qui sert à la retrouver.
pub fn device_label(name: &str) -> String {
    let plain = |n: &str| match n {
        "Sortie par défaut" => t!("Sortie par défaut").to_string(),
        "Entrée par défaut" => t!("Entrée par défaut").to_string(),
        crate::audio::INTERNAL_OUT => t!("Interne").to_string(),
        crate::audio::NONE_DEVICE => t!("Aucune").to_string(),
        INTERNAL => t!("Son interne du logiciel (boucle)").to_string(),
        _ => n.to_string(),
    };
    if let Some(n) = name.strip_prefix("Boucle : ") {
        let name = plain(n);
        tf!("Boucle : {name}")
    } else if let Some(n) = name.strip_prefix("Entrée : ") {
        let name = plain(n);
        tf!("Entrée : {name}")
    } else {
        plain(name)
    }
}
