//! « Modifier la sélection » : la fenêtre de RT One (`editors.rs`). Ici, elle rend les champs à changer.

use crate::dialog::dialog;
use crate::editors::{bpm_edit, right, year_edit};
use crate::model::Settings;
use crate::theme::*;
use crate::windows::{date_edit, editable_combo};
use egui::{vec2, Align2, RichText, Sense};
use serde_json::{json, Map, Value};

pub struct Bulk {
    genre: String,
    style: String,
    genre3: String,
    language: String,
    rating: u8,
    weight: u8,
    hitlist: bool,
    hit_days: u32,
    enabled: bool,
    year: i32,
    bpm: f32,
    fade_out: f64,
    active_from: String,
    expiration: String,
    comment: String,
    apply: [bool; 14],
    when: crate::airtime::Many,
}

impl Default for Bulk {
    fn default() -> Self {
        Bulk {
            genre: String::new(),
            style: String::new(),
            genre3: String::new(),
            language: String::new(),
            rating: 5,
            weight: 5,
            hitlist: false,
            hit_days: 0,
            enabled: true,
            year: 0,
            bpm: 0.0,
            fade_out: 2.5,
            active_from: String::new(),
            expiration: String::new(),
            comment: String::new(),
            apply: [false; 14],
            when: Default::default(),
        }
    }
}

impl Bulk {
    /// Seuls les champs cochés, sous leur nom dans la fiche.
    pub fn fields(&self) -> Map<String, Value> {
        let a = &self.apply;
        let all = [
            (a[0], "comment", json!(self.comment)),
            (a[1], "genre", json!(self.genre)),
            (a[2], "style", json!(self.style)),
            (a[6], "genre3", json!(self.genre3)),
            (a[3], "language", json!(self.language)),
            (a[4], "rating", json!(self.rating)),
            (a[5], "weight", json!(self.weight)),
            (a[7], "hitlist", json!(self.hitlist)),
            (a[7] && self.hitlist, "hit_days", json!(self.hit_days)),
            (a[8], "enabled", json!(self.enabled)),
            (a[9], "year", json!(self.year)),
            (a[10], "bpm", json!(self.bpm)),
            (a[11], "fade_out", json!(self.fade_out)),
            (a[12], "active_from", json!(self.active_from)),
            (a[13], "expiration", json!(self.expiration)),
            (self.when.on[0], "months", json!(self.when.months)),
            (self.when.on[1], "days", json!(self.when.days)),
            (self.when.on[2], "hours", json!(self.when.hours)),
        ];
        all.into_iter().filter(|x| x.0).map(|(_, k, v)| (k.to_string(), v)).collect()
    }

    /// `Some(true)` : appliquer ; `Some(false)` : fenêtre fermée.
    pub fn show(&mut self, ctx: &egui::Context, count: usize, st: &Settings, dyn_styles: &[String], dyn_langs: &[String]) -> Option<bool> {
        let b = self;
        let (mut open, mut apply) = (true, false);
        // La fenêtre prend la hauteur de l'écran : les restrictions, en bas, se voient tout de suite.
        let h = (ctx.screen_rect().height() - 300.0).clamp(430.0, 640.0);
        dialog(t!("Modifier la sélection"), vec2(520.0, h + 130.0)).open(&mut open).show(ctx, |ui| {
            ui.set_width(488.0);
            note(ui, &tf!("{} chanson(s) sélectionnée(s). Seuls les champs cochés seront appliqués.", count));
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("bulk_scroll").max_height(h).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("bulk").num_columns(2).min_col_width(160.0).spacing(vec2(16.0, 8.0)).show(ui, |ui| {
                    check(ui, &mut b.apply[1], t!("Style 1"));
                    let was = b.genre.clone();
                    editable_combo(ui, "bg", &mut b.genre, dyn_styles, 270.0);
                    b.apply[1] |= b.genre != was;
                    ui.end_row();
                    check(ui, &mut b.apply[2], t!("Style 2"));
                    let was = b.style.clone();
                    editable_combo(ui, "bs2", &mut b.style, dyn_styles, 270.0);
                    b.apply[2] |= b.style != was;
                    ui.end_row();
                    check(ui, &mut b.apply[6], t!("Style 3"));
                    let was = b.genre3.clone();
                    editable_combo(ui, "bs3", &mut b.genre3, dyn_styles, 270.0);
                    b.apply[6] |= b.genre3 != was;
                    ui.end_row();
                    check(ui, &mut b.apply[3], t!("Langue"));
                    let was = b.language.clone();
                    editable_combo(ui, "bl", &mut b.language, dyn_langs, 270.0);
                    b.apply[3] |= b.language != was;
                    ui.end_row();
                    check(ui, &mut b.apply[4], t!("Appréciation"));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let star = 22.0;
                        for v in 1..=10u8 {
                            let (r, resp) = ui.allocate_exact_size(vec2(star, 24.0), Sense::click());
                            let c = if v <= b.rating { ACCENT_TEXT() } else if resp.hovered() { MUTED() } else { RAISED_HOVER() };
                            ui.painter().text(r.center(), Align2::CENTER_CENTER, G_STAR, icons(17.0), c);
                            if resp.clicked() {
                                b.rating = v;
                                b.apply[4] = true;
                            }
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new(format!("{}/10", b.rating)).font(mono(12.0)).color(TEXT()));
                    });
                    ui.end_row();
                    check(ui, &mut b.apply[5], t!("Priorité (0-10)"));
                    ui.spacing_mut().slider_width = 210.0;
                    if ui.add(egui::Slider::new(&mut b.weight, 0..=10)).changed() {
                        b.apply[5] = true;
                    }
                    ui.end_row();
                    check(ui, &mut b.apply[7], t!("Rotation Hits"));
                    ui.horizontal(|ui| {
                        if check(ui, &mut b.hitlist, t!("Dans la Rotation Hits")).changed() {
                            b.apply[7] = true;
                        }
                        if b.hitlist {
                            let mut days = if b.hit_days > 0 { b.hit_days } else { st.hit_rotation_days.max(1) };
                            if ui.add(egui::DragValue::new(&mut days).range(1..=365).suffix(" j")).changed() {
                                b.hit_days = days;
                                b.apply[7] = true;
                            }
                        }
                    });
                    ui.end_row();
                    check(ui, &mut b.apply[8], t!("Statut"));
                    if check(ui, &mut b.enabled, t!("Active (diffusable)")).changed() {
                        b.apply[8] = true;
                    }
                    ui.end_row();
                    check(ui, &mut b.apply[9], t!("Année"));
                    let was = b.year;
                    year_edit(ui, &mut b.year, 80.0);
                    b.apply[9] |= b.year != was;
                    ui.end_row();
                    check(ui, &mut b.apply[10], "BPM");
                    let was = b.bpm;
                    bpm_edit(ui, &mut b.bpm, 80.0);
                    b.apply[10] |= b.bpm != was;
                    ui.end_row();
                    check(ui, &mut b.apply[11], t!("Fade out"));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().slider_width = 140.0;
                        if ui.add(egui::Slider::new(&mut b.fade_out, 0.0..=15.0).step_by(0.1).suffix(" s")).changed() {
                            b.apply[11] = true;
                        }
                        if btn(ui, Look::Ghost, t!("Prédéfini"), vec2(0.0, 26.0), true).clicked() {
                            b.fade_out = st.default_fade;
                            b.apply[11] = true;
                        }
                    });
                    ui.end_row();
                    check(ui, &mut b.apply[12], t!("Actif depuis"));
                    let was = b.active_from.clone();
                    date_edit(ui, "bulk_from", &mut b.active_from, 140.0, t!("AAAA-MM-JJ"));
                    b.apply[12] |= b.active_from != was;
                    ui.end_row();
                    check(ui, &mut b.apply[13], t!("Expiration"));
                    let was = b.expiration.clone();
                    date_edit(ui, "bulk_until", &mut b.expiration, 140.0, t!("Jamais"));
                    b.apply[13] |= b.expiration != was;
                    ui.end_row();
                    check(ui, &mut b.apply[0], t!("Commentaire"));
                    let was = b.comment.clone();
                    field(ui, &mut b.comment, 270.0, "", false);
                    b.apply[0] |= b.comment != was;
                    ui.end_row();
                });
                ui.add_space(8.0);
                heading(ui, t!("Restrictions de diffusion"));
                b.when.edit(ui, 456.0);
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if btn(ui, Look::Ghost, t!("Tout décocher"), vec2(0.0, 34.0), true).clicked() {
                    b.apply = [false; 14];
                    b.when.on = [false; 3];
                }
                right(ui, |ui| {
                    let any = b.apply.contains(&true) || b.when.on.contains(&true);
                    apply = btn(ui, Look::Primary, t!("Appliquer les modifications"), vec2(230.0, 34.0), any).clicked();
                });
            });
        });
        if apply {
            Some(true)
        } else {
            (!open).then_some(false)
        }
    }
}
