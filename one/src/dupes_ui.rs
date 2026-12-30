//! Fenêtre des doublons et bandeau des derniers ajouts. Le même fichier sert dans RT One et dans RT Link.

use crate::dialog::dialog;
use crate::dupes::{Choice, Dupe, Recent, Show};
use crate::editors::right;
use crate::model::Song;
use crate::theme::*;
use chrono::Local;
use egui::{vec2, Align2, RichText, Sense, Ui};

/// Jour d'un instant, « 26/12/2026 » ; vide s'il est inconnu.
pub fn day(t: i64) -> String {
    let d = chrono::DateTime::from_timestamp(t, 0).filter(|_| t > 0);
    d.map(|d| d.with_timezone(&Local).format("%d/%m/%Y").to_string()).unwrap_or_default()
}

/// Demande quoi faire de chaque doublon. `Some(true)` : réponses validées ; `Some(false)` : fenêtre fermée sans répondre.
/// `replace` faux : le compte n'a pas le droit de changer une fiche.
pub fn dupes_dialog<'a>(ctx: &egui::Context, dupes: &mut [Dupe], replace: bool, song: impl Fn(u64) -> Option<&'a Song>) -> Option<bool> {
    let mut choices = vec![(Choice::Keep, t!("Garder l'ancienne")), (Choice::Replace, t!("Remplacer")), (Choice::Both, t!("Garder les deux"))];
    choices.retain(|c| replace || c.0 != Choice::Replace);
    let (mut open, mut go) = (true, false);
    let line = |s: &Song| if s.artist.is_empty() { s.title.clone() } else { format!("{} - {}", s.artist, s.title) };
    dialog(t!("Doublons trouvés"), vec2(860.0, 560.0)).id(egui::Id::new("dupes_dlg")).resizable(vec2(720.0, 360.0)).open(&mut open).show(ctx, |ui| {
        let w = ui.available_width();
        note(ui, &tf!("{} chanson(s) semblent déjà dans la base. « Remplacer » garde la fiche, ses réglages et ses diffusions, et lui donne le nouveau fichier.", dupes.len()));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            small_label(ui, t!("Pour toutes"));
            for (label, c) in choices.iter().map(|(c, l)| (*l, *c)) {
                if btn(ui, Look::Ghost, label, vec2(0.0, 28.0), true).clicked() {
                    dupes.iter_mut().for_each(|d| d.choice = c);
                }
            }
        });
        ui.add_space(4.0);
        let h = ui.available_height() - 46.0;
        let row_h = 74.0;
        egui::ScrollArea::vertical().id_salt("dupes").max_height(h).auto_shrink([false, false]).show_rows(ui, row_h, dupes.len(), |ui, range| {
            for i in range {
                let d = &mut dupes[i];
                let (r, _) = ui.allocate_exact_size(vec2(w - 14.0, row_h), Sense::hover());
                ui.painter().rect_filled(r.shrink2(vec2(0.0, 2.0)), 8.0, CARD());
                let side = 330.0;
                let text_w = r.width() - side - 24.0;
                let old = song(d.old);
                let when = old.map(|s| day(s.added)).filter(|s| !s.is_empty()).map(|s| tf!("ajoutée le {s}")).unwrap_or_default();
                for (k, tag, s, more) in [(0, t!("doublon|Dans la base"), old, when), (1, t!("doublon|Nouveau fichier"), Some(&d.new), String::new())] {
                    let Some(s) = s else { continue };
                    let y = r.top() + 8.0 + 30.0 * k as f32;
                    let p = ui.painter().with_clip_rect(egui::Rect::from_min_size(egui::pos2(r.left() + 12.0, y), vec2(text_w, 30.0)));
                    p.text(egui::pos2(r.left() + 12.0, y), Align2::LEFT_TOP, tag, reg(11.0), if k == 0 { MUTED() } else { ACCENT_TEXT() });
                    p.text(egui::pos2(r.left() + 112.0, y), Align2::LEFT_TOP, line(s), bold(12.5), TEXT());
                    let year = if s.year > 0 { s.year.to_string() } else { String::new() };
                    let sub = [hms(s.duration.round()), year, more, s.path.clone()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("  ·  ");
                    p.text(egui::pos2(r.left() + 112.0, y + 15.0), Align2::LEFT_TOP, sub, reg(10.5), MUTED());
                }
                let tip = old.map(|s| s.path.clone()).unwrap_or_default() + "\n" + &d.new.path;
                let zone = egui::Rect::from_min_size(r.min, vec2(text_w, row_h));
                ui.interact(zone, ui.id().with(("dupe", i)), Sense::hover()).on_hover_text(tip);
                let right = egui::Rect::from_min_size(egui::pos2(r.right() - side - 4.0, r.top() + 12.0), vec2(side, 54.0));
                // Posé dans la ligne sans déplacer la suivante.
                let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("dupe_pick", i)).max_rect(right));
                {
                    let ui = &mut child;
                    segmented(ui, &choices, &mut d.choice, side, choices.len());
                    if !d.sure {
                        ui.label(RichText::new(t!("À vérifier : les noms diffèrent un peu")).font(reg(11.0)).color(K_AUDIO()));
                    }
                }
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let n = |c: Choice| dupes.iter().filter(|d| d.choice == c).count();
            small_label(ui, &tf!("{} remplacée(s)  ·  {} ajoutée(s) en plus  ·  {} non ajoutée(s)", n(Choice::Replace), n(Choice::Both), n(Choice::Keep)));
            right(ui, |ui| go = btn(ui, Look::Primary, t!("Valider"), vec2(130.0, 34.0), true).clicked());
        });
    });
    if go {
        Some(true)
    } else {
        (!open).then_some(false)
    }
}

/// Bandeau au-dessus de la liste après un ajout. `n` : nouvelles, et déjà dans la base. Vrai : toute la base est redemandée.
pub fn recent_banner(ui: &mut Ui, r: &mut Recent, n: (usize, usize)) -> bool {
    let mut all = false;
    ui.horizontal(|ui| {
        let (a, b) = n;
        let text = match n {
            (_, 0) => tf!("Derniers ajouts : {a} chanson(s)"),
            (0, _) => tf!("Rien de nouveau : {b} chanson(s) déjà dans la base"),
            _ => tf!("Derniers ajouts : {a} nouvelle(s), {b} déjà dans la base"),
        };
        ui.label(RichText::new(text).font(bold(13.0)).color(ACCENT_TEXT()));
        if a > 0 && b > 0 {
            let items = [(Show::All, t!("Toutes")), (Show::Fresh, t!("ajouts|Nouvelles")), (Show::Known, t!("Déjà dans la base"))];
            ui.allocate_ui(vec2(360.0, 30.0), |ui| segmented(ui, &items, &mut r.show, 360.0, 3));
        }
        all = btn(ui, Look::Primary, t!("Afficher toute la base"), vec2(0.0, 30.0), true).clicked();
    });
    all
}

/// « Remplacer les points de mix ? » avant CueRT. `Some(true)` : remplacer ; `Some(false)` : fermée.
pub fn cuert_dialog(ctx: &egui::Context, total: usize, existing: usize, name: Option<&str>) -> Option<bool> {
    let (mut open, mut cancel, mut confirm) = (true, false, false);
    dialog(t!("Remplacer les points de mix ?"), vec2(440.0, 180.0)).id(egui::Id::new("confirm_cuert_dlg")).open(&mut open).show(ctx, |ui| {
        ui.set_width(408.0);
        let msg = match name {
            Some(name) if total == 1 => tf!("« {name} » possède déjà des points de mix définis. Voulez-vous les remplacer par ceux de CueRT ?"),
            _ if total == 1 => t!("Cette chanson possède déjà des points de mix définis. Voulez-vous les remplacer par ceux de CueRT ?").to_string(),
            _ => tf!("{existing} chanson(s) sur {total} sélectionnée(s) possèdent déjà des points de mix définis. Voulez-vous les remplacer par ceux de CueRT ?"),
        };
        note(ui, &msg);
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            cancel = btn(ui, Look::Neutral, t!("Annuler"), vec2(110.0, 34.0), true).clicked();
            right(ui, |ui| confirm = btn(ui, Look::Primary, t!("Remplacer"), vec2(110.0, 34.0), true).clicked());
        });
    });
    if confirm {
        Some(true)
    } else {
        (cancel || !open).then_some(false)
    }
}
