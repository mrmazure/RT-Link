//! Éléments dessinés de RT One, partagés avec ses fenêtres (`one/src/widgets.rs`).

pub use rt_bricks::widgets::*;

/// Icône d'une ligne d'après son type, écrit comme dans le JSON de RT One.
pub fn kind_icon(kind: &str) -> (&'static str, egui::Color32) {
    use rt_bricks::model::ItemKind;
    rt_bricks::widgets::kind_icon(serde_json::from_value(kind.into()).unwrap_or(ItemKind::Song))
}
