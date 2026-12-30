//! « Récupérer CueRT » pour une sélection : RT One cherche, lui qui a les fichiers, et change ses fiches.
//! Ici, on le demande, on suit l'avancement et on reprend les fiches changées.

use crate::app::App;
use crate::client::Res;
use crate::protocol::CueReply;
use crate::theme::*;
use eframe::egui::{self, vec2, RichText, Ui};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Cue {
    /// Demande partie, réponse attendue.
    asking: bool,
    /// Chansons à confirmer, et combien ont déjà des points.
    confirm: Option<(Vec<u64>, usize)>,
    /// Recherche suivie : dernier état reçu.
    run: Option<CueReply>,
    busy: bool,
    last: Option<Instant>,
}

impl Cue {
    /// Une recherche avance dans RT One.
    pub fn running(&self) -> bool {
        self.run.is_some()
    }
}

impl App {
    pub fn cue_button(&mut self, ui: &mut Ui) {
        let ids = &self.lib.picks.ids;
        let working = self.cue.asking || self.cue.run.is_some();
        let on = !ids.is_empty() && !working && self.can_edit_songs();
        let tip = if self.connected && !self.me.songs.edit {
            t!("Votre compte n'a pas le droit « Modifier les fiches » (RT One, Configuration > Contrôle à distance)")
        } else {
            t!("Récupérer les points de mix à partir de la base collaborative CueRT pour la sélection")
        };
        if btn(ui, Look::Neutral, if working { "CueRT..." } else { t!("Récupérer CueRT") }, vec2(0.0, 34.0), on).on_hover_text(tip).clicked() {
            let ids = ids.iter().copied().collect();
            self.ask_cue(ids, false);
        }
    }

    fn ask_cue(&mut self, ids: Vec<u64>, sure: bool) {
        self.cue.asking = true;
        self.say(t!("Recherche CueRT..."));
        self.api.ask_cuert(ids, sure);
    }

    pub fn cue_asked(&mut self, ids: Vec<u64>, res: Res<CueReply>) {
        (self.cue.asking, self.cue.confirm) = (false, None);
        match res {
            // Rien n'est encore lancé : des points seraient remplacés.
            Ok(r) if r.run == 0 && r.existing == 0 => self.fail(if r.message.is_empty() { t!("CueRT : aucune de ces chansons ne peut être recherchée").to_string() } else { r.message }),
            Ok(r) if r.run == 0 => {
                self.say("");
                self.cue.confirm = Some((ids, r.existing));
            }
            Ok(r) => (self.cue.run, self.cue.last) = (Some(r), Some(Instant::now())),
            Err(e) => self.fail(tf!("CueRT : {}", e.msg)),
        }
    }

    pub fn tick_cue(&mut self) {
        let c = &mut self.cue;
        if let Some(r) = c.run.as_ref().filter(|_| self.connected && !c.busy && c.last.is_none_or(|t| t.elapsed() > Duration::from_millis(1500))) {
            (c.busy, c.last) = (true, Some(Instant::now()));
            self.api.follow_cuert(r.next);
        }
    }

    pub fn cue_news(&mut self, res: Res<CueReply>) {
        self.cue.busy = false;
        let Some(old) = &self.cue.run else { return };
        let mut r = match res {
            Ok(r) => r,
            // Liaison coupée : RT One continue, on redemandera.
            Err(e) if e.code == 0 => return,
            Err(e) => {
                self.cue.run = None;
                return self.fail(tf!("CueRT : {}", e.msg));
            }
        };
        if r.run != old.run {
            self.cue.run = None;
            return self.fail(t!("CueRT : la recherche n'est plus suivie, RT One a redémarré ou en a commencé une autre"));
        }
        let songs = std::mem::take(&mut r.songs);
        if !songs.is_empty() {
            self.stale = self.stale || self.cat_busy;
            self.put_songs(songs);
        }
        // Finie, et toutes les fiches changées sont arrivées.
        if !r.busy && r.next >= r.found {
            self.cue.run = None;
            return self.say(if r.total == 1 && !r.message.is_empty() { r.message } else { tf!("CueRT terminé : {}/{} chanson(s) mise(s) à jour", r.found, r.total) });
        }
        self.cue.run = Some(r);
    }

    pub fn cue_bar(&mut self, ui: &mut Ui) {
        let Some(r) = &self.cue.run else { return };
        let text = tf!("CueRT : {}/{} analysée(s), {} trouvée(s)", r.done, r.total, r.found);
        ui.add(egui::ProgressBar::new(r.done as f32 / r.total.max(1) as f32).desired_width(420.0).desired_height(18.0).fill(ACCENT()).text(RichText::new(text).font(reg(11.5)).color(TEXT())));
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }

    pub fn cue_window(&mut self, ctx: &egui::Context) {
        let Some((ids, existing)) = self.cue.confirm.take().filter(|_| self.can_edit_songs()) else { return };
        let name = self.cat.songs.iter().find(|s| ids[..] == [s.id]).map(|s| crate::bridge::song_of(s).display());
        match rt_bricks::dupes_ui::cuert_dialog(ctx, ids.len(), existing, name.as_deref()) {
            None => self.cue.confirm = Some((ids, existing)),
            Some(true) => self.ask_cue(ids, true),
            Some(false) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Shot;
    use crate::client::ApiErr;
    use crate::protocol::RemoteCatalog;
    use rt_bricks::model::Song;

    #[test]
    fn cuert_suivi_a_distance() {
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-ajout"));
        let mut a = App::new(egui::Context::default(), Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        let song = |id, intro| {
            let mut s = Song { id, title: format!("t{id}"), duration: 200.0, ..Default::default() };
            s.marks.intro = intro;
            s
        };
        let intro = |a: &App, id| a.cat.songs.iter().find(|s| s.id == id).unwrap().marks.intro;
        a.set_catalog(RemoteCatalog { songs: [1, 2].map(|i| crate::bridge::remote_song(song(i, 1.0))).into(), ..Default::default() });
        let no = |code| Err(ApiErr { code, msg: "non".into(), ..Default::default() });

        // Des points existent : une question, et rien n'est suivi.
        a.cue_asked(vec![1, 2], Ok(CueReply { existing: 2, ..Default::default() }));
        assert!(a.cue.confirm == Some((vec![1, 2], 2)) && a.cue.run.is_none());
        a.cue_asked(vec![1, 2], no(409));
        assert!(a.msg_bad && a.cue.run.is_none());

        let r = |busy, done, found, songs, next| Ok(CueReply { run: 9, busy, total: 2, done, found, songs, next, ..Default::default() });
        a.cue_asked(vec![1, 2], r(true, 0, 0, vec![], 0));
        a.cue_news(r(true, 1, 1, vec![song(1, 12.0)], 1));
        assert_eq!((intro(&a, 1), intro(&a, 2)), (12.0, 1.0));
        // Une coupure ne fait rien perdre ; la fin attend la dernière fiche.
        a.cue_news(no(0));
        a.cue_news(r(false, 2, 2, vec![], 1));
        assert_eq!(a.cue.run.as_ref().unwrap().next, 1);
        a.cue_news(r(false, 2, 2, vec![song(2, 15.0)], 2));
        assert!(a.cue.run.is_none() && intro(&a, 2) == 15.0 && a.msg.contains("2/2"));

        // Droit retiré pendant la recherche : le bouton redevient libre.
        a.cue_asked(vec![1], r(true, 0, 0, vec![], 0));
        a.cue_news(no(403));
        assert!(a.cue.run.is_none() && a.msg_bad);
        // Rien à chercher : pas de question sur des points qui n'existent pas.
        a.cue_asked(vec![1], Ok(CueReply::default()));
        assert!(a.cue.confirm.is_none() && a.msg_bad);

        // RT One a redémarré : on n'attend pas pour rien.
        a.cue_asked(vec![1], r(true, 0, 0, vec![], 0));
        a.cue_news(Ok(CueReply::default()));
        assert!(a.cue.run.is_none() && a.msg_bad);
    }
}
