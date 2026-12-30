//! Réponses de RT One, écrites en français : montrées dans la langue de RT Link. Un message inconnu reste tel quel.

use rt_bricks::i18n::tr;

/// Chaque réponse, telle que RT One l'écrit (`remote.rs`, `air_link.rs`, `news_link.rs`). `{}` : ce qu'il y place.
const TEXTS: &[&str] = &[
    rt_bricks::k!("État serveur indisponible"),
    rt_bricks::k!("RT One est occupé : réessayez dans un instant"),
    rt_bricks::k!("RT One ne répond pas"),
    rt_bricks::k!("RT One n'accepte que les liaisons chiffrées : l'adresse commence par https://"),
    rt_bricks::k!("Permission refusée : consultation de cette rubrique"),
    rt_bricks::k!("Fichier audio illisible par RT One"),
    rt_bricks::k!("Trop de mots de passe refusés : attendez une minute"),
    rt_bricks::k!("Session impossible"),
    rt_bricks::k!("Permission refusée : {}"),
    rt_bricks::k!("prise d'antenne en direct"),
    rt_bricks::k!("recherches par IA"),
    rt_bricks::k!("édition des playlists"),
    rt_bricks::k!("suppression des playlists"),
    rt_bricks::k!("génération des playlists"),
    rt_bricks::k!("création de playlists"),
    rt_bricks::k!("modification de playlists"),
    rt_bricks::k!("actions à l'antenne"),
    rt_bricks::k!("modification de la file à l'antenne"),
    rt_bricks::k!("envoi de voice tracks"),
    rt_bricks::k!("ajout de chansons à la base"),
    rt_bricks::k!("modification des chansons"),
    rt_bricks::k!("suppression des chansons de la base"),
    rt_bricks::k!("modification des jingles"),
    rt_bricks::k!("votre compte ne peut modifier que certaines playlists"),
    rt_bricks::k!("ajout dans Agenda / News"),
    rt_bricks::k!("suppression dans Agenda / News"),
    rt_bricks::k!("modification dans Agenda / News"),
    rt_bricks::k!("Envoi trop gros ({} Mo au maximum)"),
    rt_bricks::k!("Écriture impossible : {}"),
    rt_bricks::k!("Son inconnu de RT One"),
    rt_bricks::k!("« {} » n'est pas un fichier audio"),
    rt_bricks::k!("« {} » est introuvable sur le PC de RT One : son dossier n'est pas dans les dossiers musicaux, ou le fichier a été déplacé"),
    rt_bricks::k!("Ce fichier n'est pas connu de RT One"),
    rt_bricks::k!("Ce fichier n'est pas connu de RT One : « {} »"),
    rt_bricks::k!("Votre compte n'a pas le droit d'ajouter l'action « {} »"),
    rt_bricks::k!("Le fichier n'a pas pu être renommé, rien n'a été enregistré : {}"),
    rt_bricks::k!("l'interprète et le titre doivent être remplis"),
    rt_bricks::k!("il est introuvable sur le PC de RT One"),
    rt_bricks::k!("« {} » existe déjà"),
    rt_bricks::k!("Cette fiche a été changée ailleurs pendant que vous la modifiiez ({})"),
    rt_bricks::k!("Antenne déjà prise en direct par {}"),
    rt_bricks::k!("Votre compte vient de prendre l'antenne sur un autre appareil."),
    rt_bricks::k!("Le direct vient d'être ouvert sur un autre appareil avec ce compte."),
    rt_bricks::k!("Votre droit de prendre l'antenne en direct vient d'être retiré dans RT One."),
    rt_bricks::k!("Modification refusée : RT One ne l'a pas comprise"),
    rt_bricks::k!("Playlist en cours de modification par {}"),
    rt_bricks::k!("Playlist invalide : {}"),
    rt_bricks::k!("Demande invalide"),
    rt_bricks::k!("Demande invalide : {}"),
    rt_bricks::k!("Points invalides : {}"),
    rt_bricks::k!("Fiche invalide : {}"),
    rt_bricks::k!("Message invalide : {}"),
    rt_bricks::k!("Message vide"),
    rt_bricks::k!("Modification invalide"),
    rt_bricks::k!("Numéro invalide"),
    rt_bricks::k!("La playlist est verrouillée (« Bloc ») : rien n'a été changé"),
    rt_bricks::k!("Action inconnue : {}"),
    rt_bricks::k!("Cette action n'existe plus dans RT One"),
    rt_bricks::k!("Playlist introuvable"),
    rt_bricks::k!("Chanson introuvable"),
    rt_bricks::k!("Jingle introuvable"),
    rt_bricks::k!("Cette playlist a été supprimée dans RT One"),
    rt_bricks::k!("Cette playlist a été modifiée dans RT One entre-temps"),
    rt_bricks::k!("Cette playlist n'existe plus dans RT One"),
    rt_bricks::k!("Modèle introuvable dans RT One"),
    rt_bricks::k!("Aucun jour à venir ne correspond à ces dates et à ces jours"),
    rt_bricks::k!("{} playlists au maximum à la fois : réduisez la période"),
    rt_bricks::k!("Format non accepté : envoyez un fichier {}"),
    rt_bricks::k!("Cette chanson n'est plus dans la base de RT One"),
    rt_bricks::k!("Ces chansons ne sont plus dans la base"),
    rt_bricks::k!("Chanson non ajoutée"),
    rt_bricks::k!("Une recherche CueRT est déjà en cours dans RT One : attendez qu'elle soit finie"),
    rt_bricks::k!("Fonction inconnue : mettez RT One à jour"),
    rt_bricks::k!("Trop tard pour changer le mix de l'objet en cours"),
    rt_bricks::k!("L'objet dont le mix a changé n'est plus à l'antenne"),
    rt_bricks::k!("Suppression des publicités bloquée par la configuration de RT One"),
    rt_bricks::k!("Cette chanson n'est plus dans la file"),
    rt_bricks::k!("Cette ligne n'est plus dans la file"),
    rt_bricks::k!("Remplacé par : {}"),
    rt_bricks::k!("Aucune autre chanson correspondante trouvée"),
    rt_bricks::k!("Cet agenda ou ce flash info n'existe plus dans RT One"),
    rt_bricks::k!("Cette info n'est plus dans RT One"),
    rt_bricks::k!("Donnez-lui un nom"),
    rt_bricks::k!("Cet agenda a été changé ailleurs entre-temps : regardez-le avant de le supprimer"),
    rt_bricks::k!("La date de fin de cette info est déjà passée"),
    rt_bricks::k!("Cette info a été changée ailleurs entre-temps"),
    rt_bricks::k!("Le son de cette info a été changé entre-temps"),
    rt_bricks::k!("L'habillage a été changé ailleurs entre-temps"),
    rt_bricks::k!("Aucune info à diffuser en ce moment"),
];

/// Ce qui remplit les trous de `form` dans `msg`, s'il a cette forme.
fn holes<'a>(form: &str, msg: &'a str) -> Option<Vec<&'a str>> {
    let mut parts = form.split("{}");
    let mut rest = msg.strip_prefix(parts.next()?)?;
    let mut out = vec![];
    let mut parts = parts.peekable();
    while let Some(p) = parts.next() {
        let at = if parts.peek().is_none() { rest.ends_with(p).then(|| rest.len() - p.len())? } else { rest.find(p)? };
        out.push(&rest[..at]);
        rest = &rest[at + p.len()..];
    }
    rest.is_empty().then_some(out)
}

/// Le message dans la langue choisie ici.
pub fn told(msg: &str) -> String {
    if let Some(t) = TEXTS.iter().find(|t| **t == msg) {
        return tr(t).into();
    }
    // La forme la plus précise : celle qui a le plus long texte fixe.
    let best = TEXTS.iter().filter(|t| t.contains("{}")).filter_map(|t| Some((t, holes(t, msg)?))).max_by_key(|(t, _)| t.len());
    let Some((form, vals)) = best else { return msg.into() };
    let mut out = String::new();
    let mut vals = vals.into_iter();
    for (i, part) in tr(form).split("{}").enumerate() {
        if i > 0 {
            // « Permission refusée : ajout… » : ce qui est refusé se traduit aussi.
            out += &vals.next().map(told).unwrap_or_default();
        }
        out += part;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formes_reconnues() {
        assert_eq!(holes("Playlist introuvable", "Playlist introuvable"), Some(vec![]));
        assert_eq!(holes("« {} » existe déjà", "« A » B » existe déjà"), Some(vec!["A » B"]));
        assert_eq!(holes("Permission refusée : {}", "Permission refusée : x"), Some(vec!["x"]));
        assert_eq!(holes("a {} b {} c", "a 1 b 2 c"), Some(vec!["1", "2"]));
        assert_eq!(holes("« {} » existe déjà", "existe déjà"), None);
        // En français, langue des tests, tout revient à l'identique.
        for m in ["Permission refusée : modification des chansons", "Remplacé par : Untel - Ailleurs", "Message jamais vu {}", "Écriture impossible : {disque}", ""] {
            assert_eq!(told(m), m);
        }
    }

    /// Chaque refus écrit dans RT One a sa traduction ici. Sans le code de RT One à côté, rien à vérifier.
    #[test]
    fn tous_les_refus_de_rt_one() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../RT One/app/src");
        let mut lost = vec![];
        for f in ["remote.rs", "air_link.rs", "news_link.rs"] {
            let Ok(src) = std::fs::read_to_string(dir.join(f)) else { return };
            for line in src.split("#[cfg(test)]\nmod tests").next().unwrap().lines().filter(|l| !l.trim_start().starts_with("//")) {
                for mark in ["refus(", "no(4", "Some(\"Permission", "return \"", "\"error\": \""] {
                    let Some(i) = line.find(mark) else { continue };
                    // Un morceau sur deux est entre guillemets ; le premier texte de la ligne après la marque compte.
                    let (mut at, mut found) = (0, None);
                    for (k, part) in line.split('"').enumerate() {
                        if k % 2 == 1 && at + part.len() > i && part.contains(' ') && part.chars().any(char::is_lowercase) {
                            found = Some(part);
                            break;
                        }
                        at += part.len() + 1;
                    }
                    // RT Link a sa propre phrase pour un mot de passe refusé.
                    let Some(text) = found.filter(|t| !t.starts_with("Nom d'utilisateur")) else { continue };
                    // Les valeurs nommées sont des trous comme les autres.
                    let mut text = text.to_string();
                    while let Some((a, b)) = text.find('{').and_then(|a| Some((a, a + text[a..].find('}')?))).filter(|(a, b)| b - a > 1) {
                        text.replace_range(a + 1..b, "");
                    }
                    if !TEXTS.contains(&text.as_str()) && !TEXTS.iter().any(|t| t.contains("{}") && holes(t, &text).is_some()) {
                        lost.push(format!("{f} : {text}"));
                    }
                }
            }
        }
        assert!(lost.is_empty(), "à ajouter dans relay.rs : {lost:#?}");
    }
}
