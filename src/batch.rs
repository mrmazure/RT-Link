//! Élaborer un modèle pour plusieurs journées. RT One choisit les titres et crée les playlists.

use crate::i18n::tr;
use crate::app::{App, Next};
use crate::client::Res;
use crate::kit::*;
use crate::protocol::*;
use crate::theme::*;
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime};
use eframe::egui::{vec2, Ui};
use serde_json::{json, Value};

/// Comme dans RT One, qui refuse au-delà.
const MAX: usize = 100;

/// Journées demandées.
pub struct Batch {
    /// AAAA-MM-JJ, bornes comprises. Fin vide : le seul jour de début.
    pub start_date: String,
    pub end_date: String,
    pub days: Vec<bool>,
    /// Heure de lancement, en secondes depuis minuit : un modèle n'en a pas.
    pub start_sec: u32,
    /// RT One y travaille.
    pub busy: bool,
    /// Lectures du catalogue encore permises pour y trouver les nouvelles playlists.
    pub looks: u8,
}

impl Default for Batch {
    fn default() -> Self {
        Batch { start_date: String::new(), end_date: String::new(), days: vec![true; 7], start_sec: 0, busy: false, looks: 0 }
    }
}

pub fn read(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()
}

fn weekday(d: NaiveDate) -> usize {
    d.weekday().num_days_from_monday() as usize
}

impl Batch {
    /// Les jours à élaborer, sans ceux dont l'heure est passée. Au plus `MAX` + 1.
    pub fn dates(&self, now: NaiveDateTime) -> Vec<NaiveDate> {
        let Some(first) = read(&self.start_date) else { return vec![] };
        let last = if self.end_date.trim().is_empty() { Some(first) } else { read(&self.end_date) };
        let Some(last) = last else { return vec![] };
        let at = NaiveTime::from_num_seconds_from_midnight_opt(self.start_sec, 0).unwrap_or_default();
        first
            .max(now.date())
            .iter_days()
            .take_while(|d| *d <= last)
            .take(3660)
            .filter(|d| self.days.get(weekday(*d)).copied().unwrap_or(false) && d.and_time(at) >= now)
            .take(MAX + 1)
            .collect()
    }
    pub fn request(&self, model: u64) -> Value {
        json!({ "id": model, "start_date": self.start_date.trim(), "end_date": self.end_date.trim(), "days": self.days, "start_sec": self.start_sec })
    }
}

/// La playlist se lance-t-elle ce jour-là ?
pub fn airs_on(p: &RemotePlaylistSummary, d: NaiveDate) -> bool {
    let day = d.format("%Y-%m-%d").to_string();
    let (from, to) = (p.start_date.trim(), p.end_date.trim());
    let date_ok = if !from.is_empty() && to.is_empty() { day == from } else { (from.is_empty() || &day[..] >= from) && (to.is_empty() || &day[..] <= to) };
    p.kind == "scheduled" && date_ok && p.days.get(weekday(d)).copied().unwrap_or(true)
}

/// Ce qui empêcherait cette playlist de passer, à dire avant de la sauver. `list` : elle va dans l'onglet Playlists.
pub fn odd(p: &Value, list: bool, today: NaiveDate) -> Vec<String> {
    let text = |k: &str| p[k].as_str().unwrap_or("").trim();
    let mut l = vec![];
    if text("title").is_empty() {
        l.push(t!("Elle n'a pas de titre.").to_string());
    }
    if !list || p["scheduled"] == false {
        return l;
    }
    let days: Vec<bool> = p["days"].as_array().map_or(vec![], |d| d.iter().map(|b| b == true).collect());
    let on = |d: NaiveDate| days.get(weekday(d)).copied().unwrap_or(true);
    let (from, to) = (read(text("start_date")), read(text("end_date")));
    let last = to.or(from);
    if (0..7).all(|d| days.get(d) == Some(&false)) {
        l.push(t!("Aucun jour n'est coché : elle ne passera jamais.").into());
    } else if let (Some(a), Some(b)) = (from, to.filter(|b| from.is_some_and(|a| *b < a))) {
        l.push(tf!("Sa date de fin ({}) est avant sa date de début ({}) : elle ne passera jamais.", fmt_date(&b.to_string()), fmt_date(&a.to_string())));
    } else if last.is_some_and(|d| d < today) {
        l.push(t!("Ses dates sont déjà passées : elle ne passera plus.").into());
    } else if let (Some(a), Some(b)) = (from, last) {
        if !a.iter_days().take_while(|d| *d <= b).take(7).any(on) {
            l.push(t!("Aucun des jours cochés ne tombe à ces dates : elle ne passera jamais.").into());
        }
    }
    l
}

/// Dates passées : elle ne se lancera plus d'elle-même.
pub fn expired(p: &RemotePlaylistSummary, today: NaiveDate) -> bool {
    let last = if p.end_date.trim().is_empty() { &p.start_date } else { &p.end_date };
    NaiveDate::parse_from_str(last.trim(), "%Y-%m-%d").is_ok_and(|d| d < today)
}

/// Jours et dates d'une playlist ; « Mar 29-12-26 » pour un seul jour.
pub fn schedule_label(p: &RemotePlaylistSummary) -> String {
    let days = days_label(&p.days);
    match (p.start_date.trim(), p.end_date.trim()) {
        ("", "") => days,
        ("", e) => tf!("{days} · jusqu'au {}", fmt_date(e)),
        (s, NO_END) => tf!("{} · dès {}", days, fmt_date(s)),
        (s, e) if e.is_empty() || e == s => match read(s) {
            Some(d) if p.days.get(weekday(d)).copied().unwrap_or(true) => format!("{} {}", tr(DAYS_SHORT[weekday(d)]), fmt_date(s)),
            _ => format!("{days} · {}", fmt_date(s)),
        },
        (s, e) => format!("{days} · {} → {}", fmt_date(s), fmt_date(e)),
    }
}

impl App {
    /// Sous l'explication des modèles : période, jours, heure, et le bouton.
    pub fn batch_panel(&mut self, ui: &mut Ui, w: f32) {
        ui.add_space(12.0);
        heading(ui, t!("Élaborer pour plusieurs journées"));
        note(ui, t!("Crée une playlist programmée par jour choisi, avec des titres différents chaque jour. Le modèle reste tel quel."));
        ui.add_space(4.0);
        if !self.ple.perm.add {
            note(ui, t!("Votre compte ne permet pas de créer une playlist."));
            return;
        }
        let ask = &mut self.ple.batch;
        form(ui, t!("Date de début"), |ui| date_edit(ui, "batch_start", &mut ask.start_date, w, t!("AAAA-MM-JJ")));
        form(ui, t!("Date de fin"), |ui| date_edit(ui, "batch_end", &mut ask.end_date, w, t!("Jour unique si début seul")));
        form(ui, t!("Jours à élaborer"), |ui| days_edit(ui, &mut ask.days));
        form(ui, t!("Horaire de début (HH:MM:SS)"), |ui| time_edit(ui, &mut ask.start_sec, true));
        ui.add_space(4.0);
        if self.ple.batch.busy {
            btn(ui, Look::Neutral, t!("Élaboration dans RT One..."), vec2(w, 34.0), false);
            return;
        }
        let dates = self.ple.batch.dates(Local::now().naive_local());
        let n = dates.len();
        if n > MAX {
            note(ui, &tf!("{MAX} playlists au maximum à la fois : réduisez la période."));
        } else if n > 0 {
            let mut l: Vec<String> = dates.iter().take(8).map(|d| format!("{} {}", tr(DAYS_SHORT[weekday(*d)]), d.format("%d/%m"))).collect();
            if n > 8 {
                l.push("...".into());
            }
            note(ui, &l.join(", "));
        } else if !self.ple.batch.start_date.trim().is_empty() {
            note(ui, t!("Aucun jour à venir ne correspond à ces dates et à ces jours."));
        }
        let model = self.ple.id().filter(|_| !self.ple.dirty() && !self.ple.busy);
        if model.is_none() {
            note(ui, t!("Sauvez d'abord ce modèle."));
        } else if self.ple.items().is_empty() {
            note(ui, t!("Ce modèle est vide : ajoutez-y des objets, puis sauvez-le."));
        }
        let ready = model.is_some() && !self.ple.items().is_empty() && (1..=MAX).contains(&n);
        let label = match n {
            0 => t!("Élaborer les playlists").to_string(),
            1 => t!("Élaborer 1 playlist").to_string(),
            _ => tf!("Élaborer {n} playlists"),
        };
        if btn(ui, Look::Primary, &format!("{G_WAND}  {label}"), vec2(w, 34.0), ready && self.connected).clicked() {
            if let Some(id) = model {
                self.ple.batch.busy = true;
                self.say(t!("Élaboration dans RT One..."));
                self.api.batch(self.ple.batch.request(id));
            }
        }
        if ready {
            let sec = self.ple.batch.start_sec;
            let clash: Vec<_> = self.cat.playlists.iter().filter(|p| p.start_minute * 60 + p.start_second == sec && dates.iter().any(|d| airs_on(p, *d))).map(|p| format!("« {} »", p.title)).take(4).collect();
            if !clash.is_empty() {
                ui.add_space(4.0);
                note(ui, &tf!("{G_WARNING}  Déjà programmé à cette heure : {}. Une seule playlist pourra être lancée, celle dont la date est la plus précise.", clash.join(", ")));
            }
        }
    }

    /// Catalogue reçu : s'il date d'avant les nouvelles playlists, il est redemandé.
    pub fn batch_look(&mut self) {
        let have = |id: &u64| self.cat.playlists.iter().any(|p| p.id == *id);
        if self.ple.only.as_ref().is_none_or(|o| o.iter().all(have)) {
            self.ple.batch.looks = 0;
        } else if self.ple.batch.looks > 0 {
            self.ple.batch.looks -= 1;
            self.sync();
        }
    }

    /// RT One a créé les playlists : la liste ne montre plus qu'elles, et la première s'ouvre.
    pub fn batch_done(&mut self, res: Res<BatchReply>) {
        self.ple.batch.busy = false;
        let r = match res {
            Ok(r) if !r.ids.is_empty() => r,
            Ok(_) => return self.fail(t!("Aucune playlist n'a pu être élaborée")),
            Err(e) => return self.fail(e.msg),
        };
        self.ple.tab = 0;
        self.ple.batch.looks = 10;
        self.created(&r.ids);
        self.ple.only = Some(r.ids.iter().copied().collect());
        (self.ple.list_today_only, self.ple.list_days) = (false, [false; 7]);
        self.ple.list_search.clear();
        (self.ple.batch.start_date, self.ple.batch.end_date) = Default::default();
        // Un catalogue déjà en route ne les a pas encore.
        self.stale = self.stale || self.cat_busy;
        self.sync();
        // Ce qui a été changé dans l'éditeur pendant ce temps reste ouvert.
        if !self.ple.dirty() {
            self.run(Next::Open(r.ids[0]));
        }
        let done = tf!("{} playlist(s) élaborée(s) et programmée(s) dans RT One", r.ids.len());
        if r.left > 0 {
            self.fail(tf!("{done}, mais {} créneau(x) sans titre correspondant : ils seront tirés au sort à l'antenne", r.left));
        } else {
            self.say(done);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mardis_et_mercredis_de_deux_semaines() {
        let b = Batch { start_date: "2027-01-04".into(), end_date: "2027-01-17".into(), days: (0..7).map(|d| d == 1 || d == 2).collect(), start_sec: 8 * 3600, ..Default::default() };
        let l = |day: &str, h| b.dates(read(day).unwrap().and_hms_opt(h, 0, 0).unwrap()).iter().map(|d| d.format("%d").to_string()).collect::<Vec<_>>().join(" ");
        assert_eq!((l("2026-12-27", 12).as_str(), l("2027-01-05", 9).as_str()), ("05 06 12 13", "06 12 13"));
        let p = RemotePlaylistSummary { kind: "scheduled".into(), start_date: "2026-12-29".into(), days: vec![true; 7], ..Default::default() };
        assert_eq!(schedule_label(&p), "Mar 29-12-26");
        assert!(airs_on(&p, read("2026-12-29").unwrap()) && !airs_on(&p, read("2026-12-30").unwrap()));
    }
}
