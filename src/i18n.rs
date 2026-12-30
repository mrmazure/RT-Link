//! Langue de l'interface, la même que dans les fenêtres reprises de RT One. Les textes de RT Link sont dans
//! `one/lang`, avec les leurs : `t!("Annuler")` et `tf!("{n} chansons")`, comme dans RT One (`one/src/i18n.rs`).

pub use rt_bricks::i18n::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeSet, HashMap};

    fn literal(s: &str) -> String {
        let (mut out, mut c) = (String::new(), s.chars().peekable());
        while let Some(x) = c.next() {
            match x {
                '"' => break,
                '\\' => match c.next().unwrap() {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let hex: String = c.by_ref().skip(1).take_while(|x| *x != '}').collect();
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
                    }
                    '\n' | '\r' => while c.next_if(|x| x.is_whitespace()).is_some() {},
                    x => out.push(x),
                },
                x => out.push(x),
            }
        }
        out
    }

    /// Textes des macros dans le code de RT Link et dans celui repris de RT One.
    fn keys() -> BTreeSet<(String, bool)> {
        let mut out = BTreeSet::new();
        for dir in [concat!(env!("CARGO_MANIFEST_DIR"), "/src"), concat!(env!("CARGO_MANIFEST_DIR"), "/one/src")] {
            for f in std::fs::read_dir(dir).unwrap().flatten() {
                if f.file_name() == "i18n.rs" || f.path().extension().is_none_or(|e| e != "rs") {
                    continue;
                }
                let src = std::fs::read_to_string(f.path()).unwrap();
                for (mac, filled) in [("t!(", false), ("tf!(", true), ("k!(", false)] {
                    for (i, _) in src.match_indices(mac) {
                        if src[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                            continue;
                        }
                        if let Some(s) = src[i + mac.len()..].trim_start().strip_prefix('"') {
                            out.insert((literal(s), filled));
                        }
                    }
                }
            }
        }
        out
    }

    fn holes(s: &str) -> Vec<String> {
        let s = s.replace("{{", "").replace("}}", "");
        let mut v: Vec<String> = s.split('{').skip(1).filter_map(|p| p.split_once('}')).map(|p| if p.0.parse::<usize>().is_ok() { String::new() } else { p.0.to_string() }).collect();
        v.sort();
        v
    }

    /// Chaque texte est dans chaque fichier de langue, avec les mêmes valeurs à placer. `RTLINK_TEXTES=fichier` écrit la liste.
    #[test]
    fn textes_complets() {
        let keys = keys();
        if let Ok(f) = std::env::var("RTLINK_TEXTES") {
            std::fs::write(f, serde_json::to_string(&keys.iter().map(|k| &k.0).collect::<Vec<_>>()).unwrap()).unwrap();
        }
        let used: BTreeSet<&str> = keys.iter().map(|k| k.0.as_str()).collect();
        for (code, _, json) in LANGS {
            let all: HashMap<String, String> = serde_json::from_str(json.trim_start_matches('\u{feff}')).unwrap();
            let missing: Vec<_> = used.iter().filter(|k| !all.contains_key(**k)).collect();
            assert!(missing.is_empty(), "one/lang/{code}.json, à ajouter : {missing:#?}");
            let unused: Vec<_> = all.keys().filter(|k| !used.contains(k.as_str())).collect();
            assert!(unused.is_empty(), "one/lang/{code}.json, plus utilisés : {unused:#?}");
            let bad: Vec<_> = keys.iter().filter(|(k, filled)| *filled && holes(k) != holes(&all[k])).map(|k| &k.0).collect();
            assert!(bad.is_empty(), "one/lang/{code}.json, valeurs entre accolades différentes : {bad:#?}");
        }
    }
}
