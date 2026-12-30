//! Quand un son peut être tiré au sort : ses mois, ses jours et ses heures.
//! Même fichier dans RT One (`app/src`) et RT Link (`one/src`) : à garder identique.

use crate::editors::right;
use crate::i18n::tr;
use crate::theme::*;
use crate::windows::days_edit;
use chrono::{DateTime, Datelike, Local, NaiveDate, Timelike};
use egui::{vec2, RichText, Sense, Ui};

const MONTHS: [&str; 12] = [
    k!("mois|Janv"), k!("mois|Févr"), k!("mois|Mars"), k!("mois|Avril"), k!("mois|Mai"), k!("mois|Juin"),
    k!("mois|Juil"), k!("mois|Août"), k!("mois|Sept"), k!("mois|Oct"), k!("mois|Nov"), k!("mois|Déc"),
];

/// Un moment, prêt à comparer à beaucoup de fiches.
pub struct Moment {
    hour: usize,
    day: usize,
    month: usize,
    /// AAAA-MM-JJ
    pub date: String,
}

impl Moment {
    pub fn new(at: DateTime<Local>) -> Self {
        Moment { hour: at.hour() as usize, day: at.weekday().num_days_from_monday() as usize, month: at.month0() as usize, date: at.format("%Y-%m-%d").to_string() }
    }
    pub fn at(secs: i64) -> Self {
        Self::new(DateTime::from_timestamp(secs, 0).map(|d| d.with_timezone(&Local)).unwrap_or_else(Local::now))
    }
    /// Permis à ce moment ? Une case absente est cochée.
    pub fn fits(&self, months: &[bool], days: &[bool], hours: &[bool]) -> bool {
        [(months, self.month), (days, self.day), (hours, self.hour)].iter().all(|(l, i)| l.get(*i).copied().unwrap_or(true))
    }
}

/// Passe un de ces jours de la semaine ? Une date de début seule : ce jour-là uniquement ; une période courte ne
/// compte que les jours qu'elle contient.
pub fn on_weekday(days: &[bool], start: &str, end: &str, wd: usize) -> bool {
    let read = |t: &str| NaiveDate::parse_from_str(t.trim(), "%Y-%m-%d").ok();
    let inside = read(start).is_none_or(|a| {
        let last = if end.trim().is_empty() { Some(a) } else { read(end) };
        last.is_none_or(|b| a.iter_days().take(7).take_while(|d| *d <= b).any(|d| d.weekday().num_days_from_monday() as usize == wd))
    });
    inside && days.get(wd).copied().unwrap_or(true)
}

/// Petits boutons Lu à Di sur une ligne, un ou plusieurs au choix. Vrai si le choix change.
pub fn day_filter(ui: &mut Ui, w: f32, on: &mut [bool; 7]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let names = [t!("Lu"), t!("Ma"), t!("Me"), t!("Je"), t!("Ve"), t!("Sa"), t!("Di")];
        for (d, name) in on.iter_mut().zip(names) {
            // Dessinés ici : ceux de `chip` ont des marges trop larges pour un panneau étroit.
            let (r, resp) = ui.allocate_exact_size(vec2(((w - 18.0) / 7.0).floor(), 24.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, *d, name));
            let fill = match (*d, resp.hovered() || resp.has_focus()) {
                (true, false) => ACCENT(),
                (true, true) => ACCENT_HOVER(),
                (false, false) => RAISED(),
                (false, true) => RAISED_HOVER(),
            };
            ui.painter().rect_filled(r, 6.0, fill);
            center(ui.painter(), r, name, bold(12.0), if *d { ON_ACCENT() } else { TEXT() });
            if resp.clicked() {
                *d = !*d;
                changed = true;
            }
        }
    });
    changed
}

/// Au moins une case est décochée.
pub fn limited(months: &[bool], days: &[bool], hours: &[bool]) -> bool {
    [months, days, hours].iter().any(|l| l.contains(&false))
}

/// Une suite de cases, avec « Toutes » et « Aucune ».
fn grid(ui: &mut Ui, w: f32, label: &str, all: (&str, &str), per_row: usize, on: &mut Vec<bool>, name: impl Fn(usize) -> String) {
    ui.push_id(label, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
            ui.horizontal(|ui| {
                ui.set_width(w);
                small_label(ui, label);
                right(ui, |ui| {
                    for (text, v) in [(all.1, false), (all.0, true)] {
                        if btn(ui, Look::Ghost, text, vec2(0.0, 24.0), true).clicked() {
                            on.fill(v);
                        }
                    }
                });
            });
            let cw = (w - 3.0 * (per_row - 1) as f32) / per_row as f32;
            for (row, part) in on.chunks_mut(per_row).enumerate() {
                ui.horizontal(|ui| {
                    for (k, v) in part.iter_mut().enumerate() {
                        if chip(ui, &name(row * per_row + k), *v, vec2(cw, 26.0)) {
                            *v = !*v;
                        }
                    }
                });
            }
        });
    });
}

fn full(l: &mut Vec<bool>, n: usize) {
    if l.len() != n {
        *l = vec![true; n];
    }
}

fn months_edit(ui: &mut Ui, w: f32, months: &mut Vec<bool>) {
    full(months, 12);
    grid(ui, w, t!("Mois autorisés"), (t!("mois|Tous"), t!("mois|Aucun")), if w >= 520.0 { 12 } else if w >= 300.0 { 6 } else { 4 }, months, |i| tr(MONTHS[i]).to_string());
}

fn hours_edit(ui: &mut Ui, w: f32, hours: &mut Vec<bool>) {
    full(hours, 24);
    let per_row = if w >= 370.0 { 12 } else if w >= 300.0 { 8 } else { 6 };
    grid(ui, w, t!("Heures autorisées"), (t!("Toutes"), t!("Aucune")), per_row, hours, |i| format!("{i:02}"));
}

/// Mois, jours et heures d'une fiche.
pub fn edit(ui: &mut Ui, w: f32, months: &mut Vec<bool>, days: &mut Vec<bool>, hours: &mut Vec<bool>) {
    months_edit(ui, w, months);
    form(ui, t!("Jours autorisés"), |ui| days_edit(ui, days));
    hours_edit(ui, w, hours);
    never(ui, &[&*months, &*days, &*hours]);
}

fn never(ui: &mut Ui, lists: &[&Vec<bool>]) {
    if lists.iter().any(|l| !l.is_empty() && !l.contains(&true)) {
        ui.add(egui::Label::new(RichText::new(t!("Une ligne n'a aucune case cochée : ce son ne sera jamais tiré au sort.")).font(reg(11.5)).color(CAUTION())).wrap());
    }
}

/// Les mêmes réglages, à donner à plusieurs fiches à la fois. Seules les lignes cochées changent.
#[derive(Clone, Debug, PartialEq)]
pub struct Many {
    /// Mois, jours, heures.
    pub on: [bool; 3],
    pub months: Vec<bool>,
    pub days: Vec<bool>,
    pub hours: Vec<bool>,
}

impl Default for Many {
    fn default() -> Self {
        Many { on: [false; 3], months: vec![true; 12], days: vec![true; 7], hours: vec![true; 24] }
    }
}

impl Many {
    pub fn any(&self) -> bool {
        self.on.contains(&true)
    }
    pub fn edit(&mut self, ui: &mut Ui, w: f32) {
        check(ui, &mut self.on[0], t!("Changer les mois"));
        if self.on[0] {
            months_edit(ui, w, &mut self.months);
        }
        check(ui, &mut self.on[1], t!("Changer les jours"));
        if self.on[1] {
            form(ui, t!("Jours autorisés"), |ui| days_edit(ui, &mut self.days));
        }
        check(ui, &mut self.on[2], t!("Changer les heures"));
        if self.on[2] {
            hours_edit(ui, w, &mut self.hours);
        }
        let used: Vec<&Vec<bool>> = [&self.months, &self.days, &self.hours].into_iter().zip(self.on).filter(|x| x.1).map(|x| x.0).collect();
        never(ui, &used);
    }
    pub fn put(&self, months: &mut Vec<bool>, days: &mut Vec<bool>, hours: &mut Vec<bool>) {
        for (on, new, old) in [(self.on[0], &self.months, months), (self.on[1], &self.days, days), (self.on[2], &self.hours, hours)] {
            if on {
                old.clone_from(new);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn jours_d_une_playlist() {
        let on = |days: &[bool], a: &str, b: &str| (0..7).filter(|wd| on_weekday(days, a, b, *wd)).collect::<Vec<_>>();
        let (all, week) = ([true; 7], [true, true, true, true, true, false, false]);
        assert_eq!(on(&week, "", ""), [0, 1, 2, 3, 4]);
        // Le 29 décembre 2026 est un mardi.
        assert_eq!(on(&all, "2026-12-29", ""), [1]);
        assert_eq!(on(&all, "2026-12-29", "2026-12-29"), [1]);
        assert_eq!(on(&week, "2026-12-31", "2027-01-03"), [3, 4]);
        assert_eq!(on(&all, "2026-12-01", "2027-01-31").len(), 7);
        assert_eq!(on(&all, "", "2027-01-31").len(), 7);
        assert_eq!(on(&[], "", "").len(), 7);
    }

    #[test]
    fn mois_jours_et_heures() {
        // Samedi 25 décembre 2027, 14 h 30.
        let m = Moment::new(Local.with_ymd_and_hms(2027, 12, 25, 14, 30, 0).unwrap());
        let without = |n: usize, i: usize| (0..n).map(|k| k != i).collect::<Vec<_>>();
        let (mo, d, h) = (vec![true; 12], vec![true; 7], vec![true; 24]);
        assert!(m.fits(&mo, &d, &h) && m.fits(&[], &[], &[]) && m.date == "2027-12-25");
        assert!(!m.fits(&without(12, 11), &d, &h) && !m.fits(&mo, &without(7, 5), &h) && !m.fits(&mo, &d, &without(24, 14)));
        assert!(m.fits(&without(12, 0), &without(7, 6), &without(24, 15)));
        assert!(!limited(&mo, &d, &h) && limited(&mo, &d, &without(24, 3)));
        // À plusieurs : seule la ligne cochée change.
        let many = Many { on: [true, false, false], months: without(12, 11), days: without(7, 0), ..Default::default() };
        let (mut a, mut b, mut c) = (mo, d.clone(), h.clone());
        many.put(&mut a, &mut b, &mut c);
        assert_eq!((a, b, c), (without(12, 11), d, h));
    }
}
