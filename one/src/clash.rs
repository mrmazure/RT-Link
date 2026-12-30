//! Chansons qui repasseraient trop tôt d'après les règles Day part : ce que RT One en dit, et comment les
//! deux programmes le montrent. Le même fichier sert dans RT One et dans RT Link.

use crate::i18n::tr;
use crate::model::DAYS_SHORT;
use crate::theme::*;
use chrono::{Datelike, Local};
use egui::{Color32, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Artiste et titre d'une chanson trop proche d'un autre passage.
/// Plus soutenu que les autres messages d'erreur, et lisible sur un thème clair.
#[allow(non_snake_case)]
pub fn RED() -> Color32 {
    if is_light() { BAD() } else { Color32::from_rgb(0xff, 0x5c, 0x5c) }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Rule {
    /// La même chanson, déjà dans la liste, quel que soit l'écart : le générateur ne l'y remettrait pas.
    Here,
    Title,
    Artist,
    Album,
    Eve,
}

/// Une raison, et le passage en cause.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clash {
    pub rule: Rule,
    pub when: i64,
    /// L'autre chanson ; vide si c'est la même.
    pub song: String,
    /// Sa ligne dans la liste où l'on choisit, à partir de 1.
    pub line: Option<usize>,
    /// Playlist programmée où elle est prévue. Sans ligne ni playlist : déjà diffusée.
    pub list: Option<String>,
    /// Délai demandé, en minutes.
    pub min: u32,
}

/// Les chansons à montrer en rouge, pour une place précise.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    /// Heure prévue à cette place.
    pub at: i64,
    /// Faux pour un modèle ou une playlist sans passage à venir : seules ses propres lignes comptent.
    pub dated: bool,
    /// La playlist ignore les règles Day part.
    pub off: bool,
    pub songs: HashMap<u64, Vec<Clash>>,
}

/// « Mar 29/12 à 08:42 »
fn moment(t: i64) -> String {
    let Some(d) = chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&Local)) else { return String::new() };
    let (day, hour) = (format!("{} {}", tr(DAYS_SHORT[d.weekday().num_days_from_monday() as usize]), d.format("%d/%m")), d.format("%H:%M"));
    tf!("{day} à {hour}")
}

/// « 45 min », « 1 h 30 »
fn length(min: i64) -> String {
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m:02}"),
    }
}

impl Clash {
    pub fn text(&self, at: i64) -> String {
        if let (Rule::Here, Some(n)) = (self.rule, self.line) {
            return tf!("Déjà dans cette playlist, à la ligne {n}");
        }
        let rule = match self.rule {
            Rule::Here | Rule::Title => t!("Même titre"),
            Rule::Artist => t!("Même interprète"),
            Rule::Album => t!("Même album"),
            Rule::Eve => t!("Même heure à un jour d'écart"),
        };
        let when = moment(self.when);
        let place = match (self.line, &self.list) {
            (Some(n), _) => tf!("ligne {n} de cette playlist"),
            (_, Some(list)) => tf!("prévu dans « {list} », {when}"),
            _ => tf!("déjà diffusé, {when}"),
        };
        let mut s = format!("{rule} : ");
        if !self.song.is_empty() {
            s += &format!("{}, ", self.song);
        }
        s += &place;
        if self.rule != Rule::Eve {
            let (gap, min) = (length((at - self.when).abs() / 60), length(self.min as i64));
            s += &tf!(" ({gap} d'écart au lieu de {min})");
        }
        s
    }
}

impl Report {
    pub fn has(&self, song: u64) -> bool {
        self.songs.contains_key(&song)
    }

    /// Au survol d'une chanson en rouge.
    pub fn tip(&self, ui: &mut Ui, song: u64) {
        let Some(l) = self.songs.get(&song) else { return };
        ui.set_max_width(420.0);
        ui.label(RichText::new(t!("En conflit de rotation")).font(bold(12.5)).color(RED()));
        for c in l {
            ui.label(RichText::new(c.text(self.at)).font(reg(12.0)).color(TEXT()));
        }
    }

    /// Au-dessus de la liste : à quoi correspond le rouge.
    pub fn legend(&self, ui: &mut Ui, hide: bool) {
        let n = self.songs.len();
        let (c, s) = if self.off {
            (MUTED(), t!("Cette playlist ignore les règles Day part : aucune chanson n'est montrée en rouge.").to_string())
        } else if n == 0 {
            return;
        } else {
            let place = if self.dated { tf!("place visée : {}", moment(self.at)) } else { t!("comparaison avec les seules lignes de cette liste").into() };
            let s = if hide { tf!("{n} chanson(s) en conflit de rotation masquée(s) ({place}).") } else { tf!("En rouge : {n} chanson(s) en conflit de rotation ({place}). Survolez pour savoir pourquoi.") };
            (RED(), s)
        };
        ui.add(egui::Label::new(RichText::new(s).font(reg(11.5)).color(c)).truncate());
    }
}
