//! Colonnes de la liste des chansons : celles que la place permet, ou celles choisies dans le menu « Colonnes ».
//! Fichier commun à RT One et RT Link.

use crate::theme::*;
use eframe::egui::{self, RichText, Ui};

/// Largeur d'une colonne cachée.
const HIDDEN: f32 = 0.01;

fn seen() -> egui::Id {
    egui::Id::new("song_columns_seen")
}

/// Applique le choix aux largeurs. `spare` : largeur d'une colonne demandée alors que la place l'effaçait.
/// Une clé vide désigne une colonne toujours montrée.
pub fn apply(ui: &Ui, keys: &[&'static str], spec: &mut [f32], spare: &[f32], chosen: Option<&Vec<String>>) {
    if let Some(l) = chosen {
        for (i, k) in keys.iter().enumerate().filter(|(_, k)| !k.is_empty()) {
            spec[i] = match l.iter().any(|x| x == k) {
                false => HIDDEN,
                true if (0.0..1.0).contains(&spec[i]) => spare[i],
                true => spec[i],
            };
        }
    }
    let on: Vec<&'static str> = keys.iter().zip(spec.iter()).filter(|(k, w)| !k.is_empty() && !(0.0..1.0).contains(*w)).map(|(k, _)| *k).collect();
    ui.data_mut(|d| d.insert_temp(seen(), on));
}

/// Menu « Colonnes ». `None` dans `chosen` : choix automatique. Rend vrai si le choix a changé.
pub fn menu(ui: &mut Ui, cols: &[(&'static str, &str)], chosen: &mut Option<Vec<String>>) -> bool {
    let mut changed = false;
    ui.menu_button(RichText::new(format!("{}  {G_DOWN}", t!("Colonnes"))).font(bold(12.0)).color(SOFT()), |ui| {
        ui.set_min_width(200.0);
        let on: Vec<String> = match chosen {
            Some(l) => l.clone(),
            None => ui.data(|d| d.get_temp::<Vec<&'static str>>(seen())).unwrap_or_default().into_iter().map(String::from).collect(),
        };
        for (key, title) in cols {
            let was = on.iter().any(|k| k == key);
            let mut v = was;
            check(ui, &mut v, title.trim_start_matches('^'));
            if v != was {
                let mut l = on.clone();
                if v { l.push(key.to_string()) } else { l.retain(|k| k != key) }
                (*chosen, changed) = (Some(l), true);
            }
        }
        ui.separator();
        if ui.button(t!("Toutes les colonnes")).clicked() {
            (*chosen, changed) = (Some(cols.iter().map(|c| c.0.to_string()).collect()), true);
        }
        if ui.add_enabled(chosen.is_some(), egui::Button::new(t!("Choix automatique"))).on_hover_text(t!("Montre les colonnes que la largeur de la fenêtre permet")).clicked() {
            (*chosen, changed) = (None, true);
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colonnes_choisies() {
        let keys = ["", "langue", "bpm"];
        egui::__run_test_ui(|ui| {
            let go = |chosen: Option<Vec<String>>| {
                let mut w = [-1.0, HIDDEN, 44.0];
                apply(ui, &keys, &mut w, &[0.0, 60.0, 40.0], chosen.as_ref());
                w
            };
            assert_eq!(go(None), [-1.0, HIDDEN, 44.0], "choix automatique : comme la place le permet");
            assert_eq!(go(Some(vec!["langue".into()])), [-1.0, 60.0, HIDDEN]);
            assert_eq!(go(Some(vec!["langue".into(), "bpm".into()])), [-1.0, 60.0, 44.0]);
            assert_eq!(go(Some(vec![])), [-1.0, HIDDEN, HIDDEN]);
        });
    }
}
