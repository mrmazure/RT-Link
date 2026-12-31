//! Langue de l'interface. Tous les textes affichés viennent de `lang/fr.json`, `lang/en.json`, `lang/es.json`, `lang/it.json` et `lang/ja.json`.
//!
//! Dans le code, un texte s'écrit en français et sert de clé :
//! - `t!("Annuler")` : un texte simple ;
//! - `tf!("{n} chansons dans {}", nom)` : comme `format!`, avec les valeurs placées par la traduction ;
//! - `k!("Annuler")` : dans une constante, où la langue n'est pas connue ; `tr(CONSTANTE)` à l'affichage.
//!
//! Une clé « contexte|texte » distingue deux sens du même mot. Un texte absent du fichier s'affiche en
//! français. Les journaux de diagnostic, les données de la station et ce qui sert à relire un fichier
//! ne sont pas traduits.
//!
//! Les fichiers sont inclus dans le programme. Un dossier `lang` à côté de lui les remplace, texte par texte.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// Code enregistré dans les réglages, nom dans sa propre langue, textes d'origine.
pub const LANGS: [(&str, &str, &str); 5] = [
    ("fr", "Français", include_str!("../lang/fr.json")),
    ("en", "English", include_str!("../lang/en.json")),
    ("es", "Español", include_str!("../lang/es.json")),
    ("it", "Italiano", include_str!("../lang/it.json")),
    ("ja", "日本語", include_str!("../lang/ja.json")),
];

#[macro_export]
macro_rules! t {
    ($s:literal) => {
        $crate::i18n::tr($s)
    };
}

/// Marque un texte de constante, à traduire avec `tr` quand il est affiché.
#[macro_export]
macro_rules! k {
    ($s:literal) => {
        $s
    };
}

type Texts = HashMap<&'static str, &'static str>;

static NOW: AtomicUsize = AtomicUsize::new(0);

fn read(json: &str) -> Result<HashMap<String, String>, serde_json::Error> {
    serde_json::from_str(json.trim_start_matches('\u{feff}'))
}

fn tables() -> &'static [Texts; LANGS.len()] {
    static ALL: OnceLock<[Texts; LANGS.len()]> = OnceLock::new();
    ALL.get_or_init(|| {
        LANGS.map(|(code, _, json)| {
            let mut all = read(json).unwrap_or_default();
            if !cfg!(test) {
                let file = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("lang").join(format!("{code}.json"))));
                match file.and_then(|f| std::fs::read_to_string(f).ok()).map(|t| read(&t)) {
                    Some(Ok(own)) => all.extend(own),
                    Some(Err(e)) => crate::logger::log("ERROR", &format!("lang/{code}.json illisible, textes d'origine gardés : {e}")),
                    None => {}
                }
            }
            // Sur Mac, ces raccourcis se font avec la touche Pomme. « Ctrl » seul (cartoucheur) reste Ctrl.
            if cfg!(target_os = "macos") && !cfg!(test) {
                all.values_mut().filter(|v| v.contains("Ctrl")).for_each(|v| *v = v.replace("Ctrl+", "Cmd+").replace("Ctrl/", "Cmd/"));
            }
            // Gardés jusqu'à la fin du programme : un texte affiché est un simple `&'static str`.
            all.into_iter().map(|(k, v)| (&*k.leak(), &*v.leak())).collect()
        })
    })
}

/// Change la langue de tout ce qui sera affiché ensuite. Code inconnu : français.
pub fn set(code: &str) {
    NOW.store(LANGS.iter().position(|l| l.0 == code).unwrap_or(0), Ordering::Relaxed);
}

fn tr_in(lang: usize, key: &'static str) -> &'static str {
    match tables()[lang].get(key) {
        Some(t) => t,
        None => key.split_once('|').filter(|(c, _)| !c.contains(' ')).map_or(key, |(_, t)| t),
    }
}

/// Le texte dans la langue choisie.
pub fn tr(key: &'static str) -> &'static str {
    tr_in(NOW.load(Ordering::Relaxed), key)
}

/// Le texte dans chaque langue : pour relire un fichier exporté dans une autre.
pub fn every(key: &'static str) -> impl Iterator<Item = &'static str> {
    (0..LANGS.len()).map(move |l| tr_in(l, key))
}

/// Place les valeurs dans un texte. `{}` prend la suivante, `{1}` la deuxième, `{nom}` celle de ce nom.
fn place(text: &str, vals: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut seen: Vec<&str> = vec![];
    let mut rest = text;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        let Some(end) = tail.find('}').filter(|_| tail.starts_with('{')) else {
            out.push_str(&tail[..1]);
            rest = &tail[1..];
            continue;
        };
        let hole = &tail[1..end];
        let nth = seen.iter().filter(|s| **s == hole).count();
        seen.push(hole);
        let same = || vals.iter().filter(|v| v.0 == hole);
        let val = same().nth(nth).or_else(|| same().last()).or_else(|| vals.get(hole.parse::<usize>().ok()?));
        match val {
            Some(v) => out.push_str(&v.1),
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out + rest
}

/// Utilisé par `tf!`.
pub fn fill(key: &'static str, vals: &[(&str, String)]) -> String {
    place(tr(key), vals)
}
