//! Extrait de RT One.

use crate::model::hash_str;
use crate::theme::*;
use egui::{Color32, Rect, Stroke};

/// Pochette dessinée : un disque dont l'étiquette prend une teinte tirée du titre.
pub fn draw_cover(p: &egui::Painter, r: Rect, title: Option<&str>) {
    p.rect_filled(r, 8.0, CARD());
    let c = r.center();
    let rad = r.width() * 0.42;
    p.circle_filled(c, rad, FIELD());
    for k in 1..6 {
        p.circle_stroke(c, rad * (0.42 + 0.1 * k as f32), Stroke::new(1.0_f32, PANEL()));
    }
    let label: Color32 = match title {
        Some(t) => egui::ecolor::Hsva::new((hash_str(t) % 360) as f32 / 360.0, 0.45, 0.8, 1.0).into(),
        None => RAISED(),
    };
    p.circle_filled(c, rad * 0.38, label);
    p.circle_filled(c, rad * 0.07, FIELD());
}
