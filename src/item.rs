//! Lignes de playlist, gardées en JSON : lecture, durée, libellés et création.
//! Mêmes règles que `PlaylistItem` dans RT One.

use crate::kit::fmt_dec1;
use crate::protocol::*;
use rt_bricks::command::Command;
use rt_bricks::model::ItemKind;
pub use rt_bricks::random_rule::RandomRule as Rule;
use serde::Deserialize;
use serde_json::{json, Value};

/// Nom de fichier d'un chemin Windows ou Mac, quel que soit le système d'ici.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn song(s: &RemoteSong) -> Value {
    let year = if s.year > 0 { format!(" {}", s.year) } else { String::new() };
    let file = if s.path.is_empty() { format!("{} - {}.mp3", s.artist, s.title) } else { file_name(&s.path).to_string() };
    json!({
        "kind": "Song", "title": format!("{file} - {} - {}{year}", s.artist, s.title), "path": s.path, "song_id": s.id,
        "marks": s.marks, "fade_out": s.fade_out, "lufs": s.lufs, "peak": s.peak,
    })
}

pub fn jingle(j: &RemoteJingle) -> Value {
    json!({
        "kind": "Jingle", "title": j.title, "path": j.path, "marks": j.marks, "fade_out": j.fade_out,
        "volume": j.volume, "note": j.group, "lufs": j.lufs, "peak": j.peak,
    })
}

pub fn stream(s: &RemoteStreamSummary) -> Value {
    json!({
        "kind": "Stream", "title": if s.name.trim().is_empty() { &s.url } else { &s.name }, "path": s.url.trim(),
        "marks": { "end": s.max_min as f64 * 60.0 }, "fade_out": s.fade_out, "volume": s.volume, "stream_id": s.id,
    })
}

/// RT One attend tous les points de mixage, et donne lui-même son numéro à chaque nouvelle ligne.
pub fn complete(it: &mut Value) {
    it["uid"] = json!(0);
    for key in ["start", "intro", "refrain_in", "refrain_out", "outro", "end", "fade_in"] {
        if !it["marks"][key].is_number() {
            it["marks"][key] = json!(0.0);
        }
    }
}

pub fn random_song(r: &Rule) -> Value {
    json!({ "kind": "Song", "title": t!("Chanson aléatoire"), "note": r.describe(ItemKind::Song), "marks": { "end": 180.0 }, "rule": r })
}

/// Chanson venue d'un créneau aléatoire déjà élaboré.
pub fn drawn_song(it: &Value) -> bool {
    kind(it) == "Song" && !it["rule"].is_null() && (!it["song_id"].is_null() || !text(it, "path").trim().is_empty())
}

/// « Désélaborer » : la chanson tirée au sort redevient son créneau, avec les mêmes critères.
pub fn undraw(it: &mut Value) {
    if let Some(r) = rule(it).filter(|_| drawn_song(it)) {
        let kept = it["rule"].take();
        to_slot(it, random_song(&r));
        it["rule"] = kept;
    }
}

pub fn random_jingle(group: &str) -> Value {
    jingle_slot(&Rule { jingle_group: group.into(), ..Default::default() })
}

pub fn jingle_slot(r: &Rule) -> Value {
    json!({ "kind": "Jingle", "title": r.jingle_title(), "note": r.describe(ItemKind::Jingle), "marks": { "end": 5.0 }, "rule": r })
}

/// La ligne devient ce créneau à tirer au sort ; elle garde son numéro, ses actions et sa place sur le fond sonore.
pub fn to_slot(it: &mut Value, mut slot: Value) {
    complete(&mut slot);
    for k in ["uid", "on_start", "on_end", "skip_if", "over_bed", "stop_bed", "nothing_after", "refrain_only", "mix", "sequence_id", "from_template"] {
        if !it[k].is_null() {
            slot[k] = it[k].take();
        }
    }
    *it = slot;
}

pub fn template(p: &RemotePlaylistSummary) -> Value {
    json!({ "kind": "Template", "title": p.title, "marks": { "end": p.duration }, "template_id": p.id })
}

pub fn text<'a>(it: &'a Value, key: &str) -> &'a str {
    it[key].as_str().unwrap_or("")
}
pub fn kind(it: &Value) -> &str {
    it["kind"].as_str().unwrap_or("Song")
}
pub fn is_voice(it: &Value) -> bool {
    kind(it).starts_with("Voice")
}
fn mark(it: &Value, key: &str) -> f64 {
    it["marks"][key].as_f64().unwrap_or(0.0)
}
pub fn rule(it: &Value) -> Option<Rule> {
    it.get("rule").filter(|r| !r.is_null()).and_then(|r| serde_json::from_value(r.clone()).ok())
}
pub fn length(it: &Value) -> f64 {
    (mark(it, "end") - mark(it, "start")).max(0.0)
}
pub fn intro_len(it: &Value) -> f64 {
    (mark(it, "intro") - mark(it, "start")).max(0.0)
}
/// Colonnes Intro et Outro : une chanson dit aussi quand elle n'en a pas, si ses points de mix sont faits.
pub fn voice_shown(it: &Value) -> (Option<f64>, Option<f64>) {
    if kind(it) == "Song" {
        let m = |k| mark(it, k);
        let m = rt_bricks::model::Marks { start: m("start"), intro: m("intro"), refrain_in: m("refrain_in"), refrain_out: m("refrain_out"), outro: m("outro"), end: m("end"), fade_in: 0.0 };
        return (m.intro_shown(), m.outro_shown());
    }
    (Some(intro_len(it)).filter(|v| *v > 0.0), Some(outro_len(it)).filter(|v| *v > 0.0))
}
/// Durée du refrain d'une chanson ; zéro s'il n'est pas encodé.
pub fn refrain_len(it: &Value) -> f64 {
    if kind(it) == "Song" { (mark(it, "refrain_out") - mark(it, "refrain_in")).max(0.0) } else { 0.0 }
}
pub fn outro_len(it: &Value) -> f64 {
    let (o, e) = (mark(it, "outro"), mark(it, "end"));
    if o > mark(it, "start") && o < e { e - o } else { 0.0 }
}
pub fn open_ended(it: &Value) -> bool {
    length(it) <= 0.0 && (kind(it) == "Stream" || (kind(it) == "Delay" && it["command"].is_null()))
}
fn mix(it: &Value) -> &str {
    it["mix"].as_str().unwrap_or("Standard")
}

/// Secondes entre le départ de `it` et celui de l'objet suivant (`app::advance` de RT One), à sa vitesse du moment
/// (time stretch).
pub fn advance(it: &Value, after: &[Value]) -> f64 {
    file_advance(it, after) / it["speed"].as_f64().filter(|s| *s > 0.1).unwrap_or(1.0)
}

fn file_advance(it: &Value, after: &[Value]) -> f64 {
    // Un fond sonore avec un point Intro joue d'abord ce début tout seul ; sinon il part avec l'objet qui le suit.
    let under = |i: &Value| kind(i) == "Bed" && intro_len(i) <= 0.0;
    let silent = |i: &&Value| matches!(kind(i), "Command" | "Comment" | "SequenceMarker") || under(i);
    let fits = |i: &Value| i["fit"] == true && is_voice(i);
    let outro_in = |i: &Value| mark(i, "outro") > mark(i, "start") && mark(i, "outro") < mark(i, "end");
    let nothing_after = it["nothing_after"] == true;
    let auto = fits(it) && mix(it) == "Standard" && !nothing_after && !outro_in(it);
    let next = after.iter().find(|i| !silent(i));
    // Voix partie après la chanson suivante (éditeur de mix) : même heure pour les deux.
    if it["late"].as_f64().unwrap_or(0.0) > 0.0
        && matches!(kind(it), "VoiceTrack" | "VoiceOutro")
        && mix(it) == "Standard"
        && !nothing_after
        && next.is_some_and(|n| matches!(kind(n), "Song" | "File" | "Jingle" | "Spot"))
    {
        return 0.0;
    }
    let next = if auto || next.is_some_and(fits) { next } else { after.iter().find(|i| !under(i)) };
    if auto {
        let intro = next.filter(|n| matches!(kind(n), "Song" | "File" | "Jingle")).map_or(0.0, intro_len);
        return if kind(it) != "VoiceIntro" || length(it) > intro { (length(it) - intro).max(0.0) } else { 0.0 };
    }
    if next.is_some_and(|n| matches!(kind(n), "VoiceTrack" | "VoiceOutro")) && matches!(kind(it), "Song" | "File" | "Jingle" | "Overlay") && mix(it) == "Standard" && !nothing_after {
        return if outro_in(it) { mark(it, "outro") - mark(it, "start") } else { length(it) };
    }
    match kind(it) {
        "SequenceMarker" | "Command" | "Comment" => 0.0,
        "Bed" => intro_len(it),
        _ if mix(it) == "Superpose" => 0.0,
        "VoiceIntro" if next.is_some_and(|n| kind(n) == "Song" && intro_len(n) > 0.05) => 0.0,
        _ if is_voice(it) && outro_in(it) && mix(it) == "Standard" && !nothing_after => mark(it, "outro") - mark(it, "start"),
        _ => length(it),
    }
}

/// Ce que couvre chaque fond sonore de la liste (`model::bed_links` de RT One). `live` : un fond joue déjà.
pub fn bed_links(items: &[Value], live: bool) -> Vec<Option<crate::widgets::BedLink>> {
    let quiet = |i: &Value| matches!(kind(i), "Command" | "Comment" | "SequenceMarker");
    let stop = |i: usize| {
        let it = &items[i];
        // Une voix ne coupe pas le fond qui part avec elle.
        let own = is_voice(it) && items[..i].iter().rev().find(|p| !quiet(p)).is_some_and(|p| kind(p) == "Bed");
        let ends = it["over_bed"] != true && mix(it) != "Superpose" && matches!(kind(it), "Song" | "File" | "Jingle" | "Spot" | "TimeAnnounce" | "Stream");
        let told = it["command"] == "StopBed" || it["on_start"].as_array().is_some_and(|l| l.iter().any(|c| c == "StopBed"));
        ends || (it["stop_bed"] == true && !own) || kind(it) == "Template" || told
    };
    crate::widgets::bed_links(items.len(), live, |i| kind(&items[i]) == "Bed", stop, |i| !quiet(&items[i]) && kind(&items[i]) != "Delay")
}

/// Jingles qui en suivent un autre sans rien entre les deux (`model::double_jingles` de RT One, sans publicité développée).
pub fn double_jingles(items: &[Value]) -> Vec<usize> {
    let mut after = false;
    let mut out = vec![];
    for (i, it) in items.iter().enumerate() {
        let stops = it["command"] == "StopAutomation" || it["on_start"].as_array().is_some_and(|l| l.iter().any(|c| c == "StopAutomation"));
        match kind(it) {
            "Command" if !stops => {}
            "Comment" | "Delay" => {}
            "Bed" if intro_len(it) <= 0.0 => {}
            "Jingle" if after => out.push(i),
            k => after = k == "Jingle",
        }
    }
    out
}

/// Actions proposées ici, avec leur écriture dans RT One.
pub fn commands() -> [(&'static str, Value); 6] {
    [
        (t!("Désactiver les publicités"), json!("DisableSequences")),
        (t!("Activer les publicités"), json!("EnableSequences")),
        (t!("Stoppe le fond sonore"), json!("StopBed")),
        (t!("Passer en AUTOMATIQUE"), json!("StartAutomation")),
        (t!("Passer en mode manuel"), json!("StopAutomation")),
        (t!("Activer les refrains"), json!({ "Refrain": true })),
    ]
}

/// Une action d'un RT One plus récent n'est pas connue ici.
fn command_label(c: &Value) -> String {
    Command::deserialize(c).map_or(t!("Action").into(), |c| c.label())
}

/// Secondes d'attente des actions « Attendre une heure précise » de cette ligne, à partir de l'heure `t`.
pub fn waits(it: &Value, t: f64) -> f64 {
    let list = std::iter::once(&it["command"]).chain(["on_start", "on_end"].iter().flat_map(|k| it[*k].as_array().into_iter().flatten()));
    let list: Vec<Command> = list.filter_map(|c| Command::deserialize(c).ok()).collect();
    rt_bricks::command::waits(&list, t)
}

/// Passe sur le fond sonore sans l'arrêter (`PlaylistItem::on_bed` de RT One).
pub fn on_bed(it: &Value) -> bool {
    kind(it) == "Overlay" || it["over_bed"] == true
}

/// Colonne « Propriétés ».
pub fn properties(it: &Value) -> String {
    let mut p: Vec<String> = vec![];
    let k = kind(it);
    match k {
        "VoiceTrack" => p.push(t!("Voice Track").into()),
        "VoiceIntro" => p.push(t!("Voice Intro").into()),
        "VoiceOutro" => p.push(t!("Voice Outro").into()),
        "Bed" => {
            let intro = intro_len(it);
            if intro > 0.05 {
                p.push(tf!("Fond sonore - Intro : {} s", fmt_dec1(intro)));
            } else {
                p.push(t!("Fond sonore").into());
            }
        }
        "Overlay" => p.push(t!("Superposition").into()),
        "Spot" => p.push(t!("Publicité").into()),
        "Jingle" => p.push(t!("Jingle").into()),
        "TimeAnnounce" => p.push(t!("Annonce Horaire").into()),
        "SequenceMarker" => p.push(t!("Séquence horaire").into()),
        "Stream" => p.push(t!("Stream externe").into()),
        "Template" => p.push(t!("Modèle : généré au passage à l'antenne").into()),
        "Comment" => return String::new(),
        _ => {}
    }
    if it["over_bed"] == true && k != "Overlay" {
        p.push(t!("Superposition").into());
    }
    if mix(it) == "Superpose" {
        p.push(t!("Mix Superposé").into());
    }
    if !it["command"].is_null() {
        p.push(command_label(&it["command"]));
    }
    for (key, when) in [("on_start", if k == "Command" { "" } else { t!("Au démarrage : ") }), ("on_end", t!("À la fin : "))] {
        let l: Vec<String> = it[key].as_array().into_iter().flatten().map(command_label).collect();
        if !l.is_empty() {
            p.push(format!("{when}{}", l.join(", ")));
        }
    }
    for (key, w) in [("after", t!("précédé")), ("before", t!("suivi"))] {
        let l: Vec<&str> = [("ad", t!("publicité")), ("event", t!("événement")), ("random", t!("aléatoire"))].iter().filter(|(f, _)| it["skip_if"][key][*f] == true).map(|(_, l)| *l).collect();
        if !l.is_empty() {
            p.push(tf!("Éliminer si {w} : {}", l.join("/")));
        }
    }
    let rise = it["marks"]["fade_in"].as_f64().unwrap_or(0.0);
    if rise > 0.05 {
        p.push(tf!("Fade in {} sec.", fmt_dec1(rise)));
    }
    let fade = it["fade_out"].as_f64().unwrap_or(0.0);
    if fade > 0.05 {
        p.push(tf!("Fade out +{} sec.", fmt_dec1(fade)));
    }
    for (key, l) in [("stop_bed", t!("Stoppe le fond sonore")), ("nothing_after", t!("Ne rien ajouter à la fin de cet objet")), ("refrain_only", t!("Activer Refrain"))] {
        if it[key] == true {
            p.push(l.into());
        }
    }
    if !text(it, "note").is_empty() {
        p.push(text(it, "note").into());
    }
    p.join(" - ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duree_du_refrain() {
        let song = |kind: &str, a: f64, b: f64| serde_json::json!({ "kind": kind, "marks": { "refrain_in": a, "refrain_out": b } });
        assert_eq!([song("Song", 40.0, 62.0), song("Song", 0.0, 0.0), song("Song", 40.0, 0.0), song("Jingle", 1.0, 5.0)].map(|i| refrain_len(&i)), [22.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn intro_et_outro_a_zero() {
        let s = |intro: f64, outro: f64, kind: &str| voice_shown(&json!({ "kind": kind, "marks": { "start": 1.0, "intro": intro, "outro": outro, "end": 100.0 } }));
        assert_eq!(s(9.0, 90.0, "Song"), (Some(8.0), Some(10.0)));
        assert_eq!(s(9.0, 0.0, "Song"), (Some(8.0), Some(0.0)));
        assert_eq!(s(0.0, 90.0, "Song"), (Some(0.0), Some(10.0)));
        // Intro marquée au tout début : la voix part avec la chanson.
        assert_eq!(s(0.01, 0.0, "Song"), (Some(0.0), Some(0.0)));
        // Début et Next seulement, comme après le calcul automatique : on ne sait rien de la voix.
        assert_eq!(s(0.0, 0.0, "Song"), (None, None));
        assert_eq!(s(9.0, 0.0, "Jingle"), (Some(8.0), None));
    }

    #[test]
    fn chanson_reprend_fichier_et_points() {
        let s = RemoteSong { id: 4, artist: "Aneka".into(), title: "Boy".into(), year: 1981, path: r"D:\Sons\a.mp3".into(), marks: Marks { start: 1.0, intro: 9.0, end: 200.0, ..Default::default() }, ..Default::default() };
        let it = song(&s);
        assert_eq!(crate::theme::names(text(&it, "title")), ("Aneka".into(), "Boy 1981".into()));
        assert_eq!((text(&it, "path"), length(&it), intro_len(&it)), (r"D:\Sons\a.mp3", 199.0, 8.0));
    }

    #[test]
    fn deselaborer_ne_touche_que_les_chansons_tirees() {
        let r = json!({ "styles": ["pop"], "year_from": 1980 });
        let list = vec![
            json!({ "kind": "Song", "uid": 5, "title": "A - B", "path": "a.mp3", "song_id": 9, "marks": { "end": 200.0 }, "rule": r, "on_end": ["StopBed"] }),
            json!({ "kind": "Song", "title": "Choisie", "path": "c.mp3", "song_id": 3, "rule": null }),
            json!({ "kind": "Jingle", "title": "J", "path": "j.mp3", "drawn": true }),
            json!({ "kind": "VoiceTrack", "path": "v.mp3" }),
            random_song(&Rule::default()),
        ];
        let mut new = list.clone();
        new.iter_mut().for_each(undraw);
        assert_eq!(new[1..], list[1..]);
        assert!(!drawn_song(&new[0]) && new[0]["song_id"].is_null() && text(&new[0], "path").is_empty());
        assert_eq!((&new[0]["rule"], &new[0]["uid"], &new[0]["on_end"]), (&list[0]["rule"], &json!(5), &json!(["StopBed"])));
        assert_eq!((text(&new[0], "title"), length(&new[0])), ("Chanson aléatoire", 180.0));
    }

    #[test]
    fn regle_filtre_les_chansons_du_catalogue() {
        let r = Rule { styles: vec!["pop".into()], year_from: 1980, ..Default::default() };
        let s = |style: &str, year| RemoteSong { style: style.into(), year, rating: 5, enabled: true, ..Default::default() };
        assert!(r.accepts(&s("Pop", 1985).traits()) && !r.accepts(&s("Pop", 1970).traits()) && !r.accepts(&s("Rock", 1985).traits()));
        let fast = Rule { bpm_min: 120.0, ..Default::default() };
        assert!(!fast.accepts(&s("Pop", 1985).traits()) && fast.accepts(&RemoteSong { bpm: 128.0, ..s("Pop", 1985) }.traits()));
    }

    #[test]
    fn deroulement_avec_voix() {
        let s = json!({ "kind": "Song", "marks": { "end": 100.0, "intro": 6.0, "outro": 90.0 } });
        let v = json!({ "kind": "VoiceTrack", "fit": true, "marks": { "end": 10.0 } });
        // La voix part à l'Outro et la chanson suivante quand il reste son intro.
        assert_eq!(advance(&s, &[v.clone(), s.clone()]), 90.0);
        assert_eq!(advance(&v, &[s.clone()]), 4.0);
        let late = json!({ "kind": "VoiceTrack", "fit": true, "late": 3.0, "marks": { "end": 10.0 } });
        assert_eq!(advance(&late, &[s.clone()]), 0.0);
        assert_eq!(advance(&s, &[]), 100.0);
        let mut fast = s.clone();
        fast["speed"] = json!(1.25);
        assert_eq!(advance(&fast, &[]), 80.0, "time stretch");
        assert_eq!(advance(&json!({ "kind": "Comment", "marks": { "end": 9.0 } }), &[]), 0.0);
    }

    /// Mêmes heures que `agenda_avec_fond_et_virgules` dans RT One.
    #[test]
    fn deroulement_d_un_agenda() {
        let it = |k: &str, end: f64| json!({ "kind": k, "fit": k == "VoiceTrack", "marks": { "end": end } });
        let mut l = vec![it("Song", 100.0), it("Bed", 60.0), it("VoiceTrack", 10.0), it("Overlay", 3.0), it("VoiceTrack", 8.0), it("Song", 90.0)];
        let all = |l: &[Value]| (0..5).map(|i| advance(&l[i], &l[i + 1..])).collect::<Vec<_>>();
        assert_eq!(all(&l), [100.0, 0.0, 10.0, 3.0, 8.0]);
        l[1]["marks"]["intro"] = json!(2.0);
        assert_eq!(all(&l), [100.0, 2.0, 10.0, 3.0, 8.0]);
        // Le trait va du fond à la dernière voix ; un fond déjà à l'antenne le fait partir d'au-dessus.
        let draw = |l: &[Value], live| bed_links(l, live).iter().map(|b| b.map_or('.', |b| if !b.above { '┌' } else if b.below { '│' } else { '└' })).collect::<String>();
        assert_eq!((draw(&l, false), draw(&l[2..], true), draw(&l[2..], false)), (".┌││└.".into(), "││└.".into(), "....".into()));
        l[3]["kind"] = json!("Jingle");
        assert_eq!(draw(&l, false), ".┌└...");
        // Superposé, le même jingle ne coupe plus le fond.
        l[3]["over_bed"] = json!(true);
        assert_eq!(draw(&l, false), ".┌││└.");
        assert_eq!(properties(&l[3]), "Jingle - Superposition");
        // Deux jingles : un commentaire entre eux ne les sépare pas, une voix si.
        let j = || it("Jingle", 3.0);
        assert_eq!(double_jingles(&[j(), it("Comment", 0.0), j(), it("VoiceTrack", 5.0), j(), it("SequenceMarker", 0.0), j()]), [2]);
    }

    #[test]
    fn actions_lisibles() {
        let it = json!({ "kind": "Command", "command": { "Refrain": false }, "fade_out": 2.5 });
        assert_eq!(properties(&it), "Désactiver les refrains - Fade out +2,5 sec.");
        let it = json!({ "kind": "Song", "on_end": ["StopAutomation", { "Wait": { "hourly": false, "at": 28800, "max_min": 30, "bed": "" } }, { "Futur": 1 }] });
        assert_eq!(properties(&it), "À la fin : Passer en mode manuel, Attendre 08:00, Action");
        assert_eq!(waits(&it, 28700.0), 100.0);
    }
}
