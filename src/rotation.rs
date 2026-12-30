//! Chansons en rouge : celles qui repasseraient trop tôt à la place visée. RT One fait le calcul
//! (`POST /api/rotation`), avec ses règles Day part, la file, les passages et les playlists du moment.

use crate::app::App;
use crate::client::Res;
use rt_bricks::clash::Report;
use serde_json::{json, Value};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// L'heure avance et les playlists changent : la réponse est redemandée à ce rythme.
const FRESH: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct Rotation {
    /// Liste et place de la réponse affichée, et contenu de la liste.
    key: (u64, u64),
    /// Liste et place montrées maintenant : une réponse pour une autre n'est pas prise.
    now: u64,
    asked: Option<Instant>,
    busy: bool,
    report: Option<Rc<Report>>,
    /// RT One ne connaît pas encore cette demande.
    old: bool,
}

fn hash(v: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn content(items: &[Value]) -> u64 {
    let mut h = DefaultHasher::new();
    for i in items {
        let n = |v: &Value| v.as_f64().map(f64::to_bits);
        (i["uid"].as_u64(), i["song_id"].as_u64(), n(&i["marks"]["start"]), n(&i["marks"]["end"]), n(&i["speed"]), i["mix"].as_str()).hash(&mut h);
        for k in ["command", "on_start", "on_end"] {
            // Seules les attentes déplacent la suite.
            if !i[k].is_null() {
                i[k].to_string().hash(&mut h);
            }
        }
    }
    h.finish()
}

impl App {
    /// Pour la vue Chansons, à la place où un double-clic mettrait la chanson. Rien avant la première réponse.
    pub fn rotation(&mut self) -> Option<Rc<Report>> {
        let air = self.lib.air;
        let (at, replace) = self.lib.target.map_or((None, false), |(i, r)| (Some(i), r));
        let ple = if air { &self.air.ple } else { &self.ple };
        if !self.connected || (!air && ple.edit.is_none()) {
            (self.rot.asked, self.rot.now) = (None, 0);
            if self.rot.report.take().is_some() {
                self.lib.again();
            }
            return None;
        }
        let place = |p: &Value| ["start_minute", "start_second", "start_date", "end_date", "days", "kind", "ignore_distance"].map(|k| p[k].to_string());
        let key = (hash((air, at, replace, ple.serial)), hash((content(ple.items()), ple.edit.as_ref().filter(|_| !air).map(place))));
        let rot = &mut self.rot;
        rot.now = key.0;
        if rot.key.0 != key.0 && rot.report.take().is_some() {
            // Une autre liste ou une autre place : la réponse d'avant ne vaut plus, ni ce qu'elle cachait.
            self.lib.again();
        }
        // Une réponse perdue avec la liaison ne bloque pas les suivantes.
        let waiting = rot.busy && rot.asked.is_some_and(|t| t.elapsed() < 2 * FRESH);
        if !waiting && (rot.key != key || rot.asked.is_none_or(|t| t.elapsed() > FRESH)) {
            (rot.key, rot.asked, rot.busy) = (key, Some(Instant::now()), true);
            let playlist = if air { Value::Null } else { ple.edit.clone().unwrap_or_default() };
            self.api.rotation(key, json!({ "playlist": playlist, "at": at, "replace": replace }));
        }
        self.api.ctx().request_repaint_after(FRESH);
        self.rot.report.clone()
    }

    pub fn rotation_done(&mut self, key: (u64, u64), res: Res<Report>) {
        self.rot.busy = false;
        self.rot.old = matches!(&res, Err(e) if e.code == 404);
        // La liste a pu changer pendant le calcul : tant que la place est la même, mieux vaut cette réponse que rien.
        if key.0 == self.rot.now {
            self.rot.report = res.ok().map(Rc::new);
            self.lib.again();
        }
    }

    pub fn rotation_missing(&self) -> bool {
        self.rot.old
    }
}
