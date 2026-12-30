//! L'antenne reste dans RT One : `decks` ne contient que l'objet qui y passe, quand RT Link travaille sur sa file.

use crate::model::PlaylistItem;
use std::time::Instant;

pub struct Deck {
    pub item: PlaylistItem,
    pub current: bool,
    pub ends_at: f64,
    /// Position reçue de RT One, et son instant de réception (`None` : en pause).
    pub at: (f64, Option<Instant>),
}

impl Deck {
    pub fn pos(&self) -> f64 {
        self.at.0 + self.at.1.map_or(0.0, |t| t.elapsed().as_secs_f64())
    }
}

#[derive(Default)]
pub struct Engine {
    pub block: bool,
    pub decks: Vec<Deck>,
    /// Fond sonore à l'antenne, sous l'objet en cours.
    pub bed: Option<PlaylistItem>,
}

impl Engine {
    pub fn music_bed(&self) -> Option<&PlaylistItem> {
        self.bed.as_ref()
    }
    pub fn current(&self) -> Option<&Deck> {
        self.decks.iter().find(|d| d.current)
    }
}
