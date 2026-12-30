//! Recherches par IA : RT One les fait, avec sa clé, et garde les réponses. RT Link les demande et les affiche.

use crate::app::App;
use crate::client::Res;
use crate::kit::*;
use crate::theme::*;
use eframe::egui::{self, vec2, RichText, Ui};
use rt_bricks::ai_view::{row, show, Answer, Click, Entry, Listing, Progress, Wish, G_AI};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(2);

pub struct Ai {
    pub open: bool,
    list: Listing,
    done: Vec<Entry>,
    /// L'historique est arrivé au moins une fois.
    known: bool,
    list_busy: bool,
    last_list: Option<Instant>,
    /// Menu ou fenêtre affichés à cet instant : l'historique est tenu à jour.
    watched: Option<Instant>,
    /// Recherches demandées d'ici, encore sans réponse.
    waiting: Vec<(u64, Instant)>,
    /// Demandes « où en est-elle ? » parties.
    looking: Vec<u64>,
    last_look: Option<Instant>,
    /// Une demande vient de partir : pas de second clic.
    asking: bool,
    got: HashMap<u64, Answer>,
    sel: Option<u64>,
    /// Réponses arrivées fenêtre fermée.
    fresh: Vec<u64>,
    question: String,
    web: bool,
    focus: bool,
    error: Option<String>,
    /// L'historique n'a pas pu être lu : s'efface dès qu'il revient.
    cut: Option<String>,
    /// Question partie, avec son numéro une fois connu : rendue si elle n'a pas de réponse.
    asked: Option<(Option<u64>, String)>,
}

impl Default for Ai {
    fn default() -> Self {
        Ai { open: false, list: Listing::default(), done: vec![], known: false, list_busy: false, last_list: None, watched: None, waiting: vec![], looking: vec![], last_look: None, asking: false, got: HashMap::new(), sel: None, fresh: vec![], question: String::new(), web: true, focus: false, error: None, cut: None, asked: None }
    }
}

impl Ai {
    /// Nouvelle liaison : les réponses en route ne viendront plus. La question en cours de frappe reste.
    pub fn reset(&mut self) {
        *self = Ai { open: self.open, question: std::mem::take(&mut self.question), web: self.web, ..Default::default() };
    }
}

impl App {
    fn can_ai(&self) -> bool {
        self.connected && self.me.ai
    }

    /// Une seule chanson à la fois, et RT One prêt à chercher.
    pub fn ai_ready(&self) -> bool {
        self.can_ai() && self.ai.list.ready && !self.ai.asking
    }

    pub fn tick_ai(&mut self) {
        if !self.can_ai() {
            return;
        }
        let due = |t: Option<Instant>| t.is_none_or(|t| t.elapsed() >= EVERY);
        let watched = self.ai.watched.is_some_and(|t| t.elapsed() < Duration::from_secs(1));
        // Sans regarder l'historique, une lecture par minute suffit : la clé ou les prompts ont pu changer.
        let old = self.ai.last_list.is_none_or(|t| t.elapsed() >= Duration::from_secs(60));
        if !self.ai.list_busy && due(self.ai.last_list) && (watched || old) {
            self.ai.list_busy = true;
            self.ai.last_list = Some(Instant::now());
            self.api.ai_list(self.ai.list.rev);
        }
        if !self.ai.waiting.is_empty() && self.ai.looking.is_empty() && due(self.ai.last_look) {
            self.ai.last_look = Some(Instant::now());
            for (id, _) in self.ai.waiting.clone() {
                self.look_ai(id);
            }
        }
    }

    fn look_ai(&mut self, id: u64) {
        if !self.ai.looking.contains(&id) {
            self.ai.looking.push(id);
            self.api.ai_look(id);
        }
    }

    /// Demande une recherche à RT One, et ouvre la fenêtre.
    pub fn ask_ai(&mut self, w: Wish) {
        (self.ai.open, self.ai.asking, self.ai.error, self.ai.sel) = (true, true, None, None);
        if let Wish::Question { text, .. } = &w {
            self.ai.asked = Some((None, text.clone()));
        }
        self.api.ai_ask(w);
    }

    pub fn ai_listed(&mut self, res: Res<Listing>) {
        self.ai.list_busy = false;
        match res {
            Ok(mut l) => {
                if let Some(d) = l.done.take() {
                    self.ai.done = d;
                }
                (self.ai.list, self.ai.known, self.ai.cut) = (l, true, None);
            }
            Err(e) => self.ai.cut = Some(e.msg),
        }
    }

    pub fn ai_asked(&mut self, res: Res<Progress>) {
        self.ai.asking = false;
        self.ai.last_list = None;
        match res {
            Ok(p) => {
                // Partie : la case se vide, sauf si une autre question y a été commencée.
                if let Some(a) = self.ai.asked.as_mut().filter(|a| a.0.is_none()) {
                    a.0 = Some(p.id);
                    if self.ai.question == a.1 {
                        self.ai.question.clear();
                    }
                }
                self.ai.sel = Some(p.id);
                self.ai.waiting.retain(|w| w.0 != p.id);
                self.ai.waiting.push((p.id, Instant::now()));
                self.ai_progress(p);
            }
            Err(e) => {
                self.ai.asked = None;
                self.ai.error = Some(e.msg.clone());
                self.fail(tf!("Recherche IA impossible : {}", e.msg));
            }
        }
    }

    pub fn ai_looked(&mut self, id: u64, res: Res<Progress>) {
        self.ai.looking.retain(|x| *x != id);
        match res {
            Ok(p) => self.ai_progress(p),
            // Supprimée dans RT One, ou perdue à son arrêt. Une simple coupure de la liaison, elle, se rattrape.
            Err(e) if e.code == 404 || e.code == 403 => {
                self.ai.waiting.retain(|w| w.0 != id);
                if self.ai.sel == Some(id) {
                    (self.ai.sel, self.ai.error) = (None, Some(e.msg));
                }
            }
            Err(e) => {
                // Une ancienne réponse demandée d'un clic : elle se redemande d'un clic.
                if self.ai.sel == Some(id) && !self.ai.waiting.iter().any(|w| w.0 == id) {
                    (self.ai.sel, self.ai.error) = (None, Some(e.msg));
                }
            }
        }
    }

    fn ai_progress(&mut self, p: Progress) {
        let mine = self.ai.waiting.iter().any(|w| w.0 == p.id);
        if let Some(a) = p.answer {
            self.ai.asked.take_if(|a| a.0 == Some(p.id));
            self.ai.waiting.retain(|w| w.0 != p.id);
            self.ai.got.insert(p.id, a);
            if mine {
                self.say(tf!("Recherche IA terminée : {}", p.title));
                self.ai.last_list = None;
                if !(self.ai.open && self.ai.sel == Some(p.id)) {
                    self.ai.fresh.push(p.id);
                }
            }
        } else if let Some(why) = p.error {
            if let Some((_, text)) = self.ai.asked.take_if(|a| a.0 == Some(p.id)) {
                if self.ai.question.trim().is_empty() {
                    self.ai.question = text;
                }
            }
            self.ai.waiting.retain(|w| w.0 != p.id);
            let m = tf!("Recherche IA « {} » impossible : {why}", p.title);
            if self.ai.sel == Some(p.id) {
                self.ai.sel = None;
            }
            self.ai.error = Some(m.clone());
            self.fail(m);
        } else if !mine {
            // Une recherche du studio, ou d'un autre poste, choisie pendant qu'elle tourne.
            self.ai.waiting.push((p.id, Instant::now()));
        }
    }

    /// Ce qui empêche de chercher, à dire dans le menu et dans la fenêtre.
    fn ai_why(&self) -> Option<&'static str> {
        if !self.connected {
            Some(t!("Connectez-vous à RT One pour faire une recherche."))
        } else if !self.me.ai {
            Some(t!("Votre compte n'a pas le droit de faire des recherches par IA (RT One, Configuration > Contrôle à distance), ou RT One doit être mis à jour."))
        } else if self.ai.known && !self.ai.list.ready {
            Some(t!("Aucun service d'IA n'est réglé dans RT One (Configuration > Intelligence artificielle)."))
        } else {
            None
        }
    }

    /// Menu « IA » de la barre du haut, comme dans RT One.
    pub fn ai_menu(&mut self, ui: &mut Ui) {
        let (n, busy) = (self.ai.fresh.len(), !self.ai.waiting.is_empty() || self.ai.asking);
        let label = if busy { t!("IA ...").into() } else if n > 0 { tf!("IA ({n})") } else { t!("IA").to_string() };
        let ink = if n > 0 || busy { ACCENT_TEXT() } else { SOFT() };
        ui.menu_button(RichText::new(format!("{G_AI} {label}")).font(reg(12.5)).color(ink), |ui| {
            ui.set_min_width(270.0);
            self.ai.watched = Some(Instant::now());
            if let Some(why) = self.ai_why() {
                note(ui, why);
            }
            let on = self.ai_ready();
            let mut wish = None;
            for (label, w) in [(t!("Chanson à l'antenne"), Wish::Air), (t!("Chanson suivante"), Wish::Next)] {
                if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                    wish = Some(w);
                }
            }
            ui.separator();
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (id, name) in &self.ai.list.prompts {
                    if ui.add_enabled(on, egui::Button::new(name)).clicked() {
                        wish = Some(Wish::Prompt { id: *id });
                    }
                }
            });
            if self.ai.known && self.ai.list.prompts.is_empty() {
                note(ui, t!("Aucun prompt personnalisé. Ils se préparent dans RT One."));
            }
            ui.separator();
            let past = ui.add_enabled(self.can_ai(), egui::Button::new(if n > 0 { tf!("Historique ({n} nouvelle(s))") } else { t!("Historique").into() })).on_hover_text(t!("Toutes les recherches faites dans RT One et depuis RT Link")).clicked();
            let ask = ui.add_enabled(self.can_ai(), egui::Button::new(t!("Question libre..."))).clicked();
            if past || ask {
                (self.ai.open, self.ai.focus) = (true, ask);
                if let Some(id) = self.ai.fresh.pop().or(self.ai.sel).or(self.ai.done.first().map(|e| e.id)) {
                    self.pick_ai(id);
                }
                ui.close_menu();
            }
            if let Some(w) = wish {
                self.ask_ai(w);
                ui.close_menu();
            }
        });
    }

    fn pick_ai(&mut self, id: u64) {
        (self.ai.sel, self.ai.error) = (Some(id), None);
        self.ai.fresh.retain(|x| *x != id);
        if !self.ai.got.contains_key(&id) {
            self.look_ai(id);
        }
    }

    pub fn ai_window(&mut self, ctx: &egui::Context) {
        if !self.ai.open {
            return;
        }
        self.ai.watched = Some(Instant::now());
        let (why, on) = (self.ai_why(), self.ai_ready());
        let mut ai = std::mem::take(&mut self.ai);
        let (mut open, mut pick, mut wish, mut said) = (true, None, None, None);
        rt_bricks::dialog::dialog(t!("Recherches IA"), vec2(960.0, 660.0)).id(egui::Id::new("rtlink_ai_win")).resizable(vec2(720.0, 420.0)).standalone().open(&mut open).show(ctx, |ui| {
            let (h, full, side) = (ui.available_height() - 62.0, ui.available_width(), 250.0);
            ui.horizontal_top(|ui| {
                ui.set_height(h);
                ui.spacing_mut().item_spacing.x = 14.0;
                ui.vertical(|ui| {
                    ui.set_width(side);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    heading(ui, t!("Historique"));
                    egui::ScrollArea::vertical().id_salt("ai_list").auto_shrink([false, false]).show(ui, |ui| {
                        for e in &ai.list.busy {
                            let sub = if e.who.is_empty() { t!("En cours  ·  studio").to_string() } else { tf!("En cours  ·  {}", e.who) };
                            if row(ui, side - 14.0, ai.sel == Some(e.id), &e.title, &sub, true) {
                                pick = Some(e.id);
                            }
                        }
                        for e in &ai.done {
                            if row(ui, side - 14.0, ai.sel == Some(e.id), &e.title, &e.sub(), ai.fresh.contains(&e.id)) {
                                pick = Some(e.id);
                            }
                        }
                        if ai.list.busy.is_empty() && ai.done.is_empty() {
                            note(ui, t!("Aucune réponse pour l'instant."));
                        }
                    });
                });
                ui.vertical(|ui| {
                    let w = full - side - 14.0;
                    ui.set_width(w);
                    if let Some(e) = ai.error.as_ref().or(ai.cut.as_ref()) {
                        ui.add(egui::Label::new(RichText::new(format!("{G_WARNING}  {e}")).font(bold(12.5)).color(BAD())).wrap());
                    }
                    if let Some(t) = why {
                        note(ui, t);
                    }
                    if let Some(a) = ai.sel.and_then(|id| ai.got.get(&id)) {
                        match show(ui, w, a, on, false) {
                            Some(Click::Again) => wish = Some(Wish::Again { id: a.id }),
                            Some(Click::Said(s)) => said = Some(s),
                            _ => {}
                        }
                        return;
                    }
                    if ai.asking || ai.sel.is_some() {
                        let wait = ai.waiting.iter().find(|w| Some(w.0) == ai.sel);
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(18.0).color(ACCENT_TEXT()));
                            let t = wait.map_or(t!("Lecture dans RT One...").to_string(), |w| tf!("RT One cherche et vérifie les sources... {} s", w.1.elapsed().as_secs()));
                            ui.label(RichText::new(t).font(reg(13.0)).color(SOFT()));
                        });
                        if wait.is_some() {
                            note(ui, t!("Une à deux minutes en général. Vous pouvez fermer cette fenêtre : la réponse sera gardée dans RT One."));
                        }
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let r = field(ui, &mut ai.question, full - 330.0, t!("Question libre, avec ou sans balises : {{artiste}}, {{titre}}..."), false);
                if std::mem::take(&mut ai.focus) {
                    r.request_focus();
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.allocate_ui(vec2(190.0, 28.0), |ui| check(ui, &mut ai.web, t!("Chercher sur le web")));
                let ok = on && !ai.question.trim().is_empty();
                right(ui, |ui| {
                    if (btn(ui, Look::Primary, t!("Envoyer"), vec2(110.0, 32.0), ok).clicked() || enter) && ok {
                        wish = Some(Wish::Question { text: ai.question.clone(), web: ai.web });
                    }
                });
            });
        });
        ai.open = open;
        self.ai = ai;
        if let Some(s) = said {
            self.say(s);
        }
        if let Some(id) = pick {
            self.pick_ai(id);
        }
        if let Some(w) = wish {
            self.ask_ai(w);
        }
    }

    /// Exemple pour les captures d'écran.
    pub fn sample_ai(&mut self) {
        let a = Answer { id: 3, title: "Artiste A - Chanson d'exemple".into(), at: 1_798_000_000, by: "gemini-exemple".into(), who: "Zoé".into(), text: "## Exemple de fiche\n\nTexte **fictif** qui montre la mise en page.\n\n- Première ligne\n- Seconde ligne".into(), sources: vec![("Exemple".into(), "https://example.org/".into())], cost: Some(0.02), ..Default::default() };
        self.ai.done = vec![a.entry(), Entry { id: 2, title: t!("Agenda culturel").into(), at: 1_797_990_000, who: String::new() }];
        self.ai.list.busy = vec![Entry { id: 4, title: "Artiste B - Autre chanson".into(), at: 0, who: "Léa".into() }];
        (self.ai.open, self.ai.sel) = (true, Some(3));
        self.ai.got.insert(3, a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Shot;
    use crate::client::ApiErr;

    #[test]
    fn suivi_d_une_recherche() {
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-ia"));
        let mut a = App::new(egui::Context::default(), Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        let p = |id, text: Option<&str>, error: Option<&str>| Progress { id, title: "A - B".into(), answer: text.map(|t| Answer { id, text: t.into(), ..Default::default() }), error: error.map(Into::into) };
        let lost = |code| ApiErr { code, msg: "x".into(), ..Default::default() };
        // Demandée, en cours, puis prête alors que la fenêtre est fermée : signalée.
        a.ai_asked(Ok(p(5, None, None)));
        assert!(a.ai.waiting.len() == 1 && a.ai.sel == Some(5));
        a.ai_looked(5, Err(lost(0)));
        assert_eq!(a.ai.waiting.len(), 1, "une coupure ne perd rien");
        a.ai.open = false;
        a.ai_looked(5, Ok(p(5, Some("Fiche"), None)));
        assert!(a.ai.waiting.is_empty() && a.ai.fresh == [5] && a.ai.got[&5].text == "Fiche");
        // Déjà dans l'historique : affichée tout de suite.
        a.ai.open = true;
        a.ai_asked(Ok(p(4, Some("Ancienne"), None)));
        assert!(a.ai.waiting.is_empty() && a.ai.sel == Some(4) && a.ai.fresh == [5]);
        // Ratée, ou perdue par un arrêt de RT One.
        a.ai_asked(Ok(p(6, None, None)));
        a.ai_looked(6, Ok(p(6, None, Some("quota"))));
        assert!(a.ai.waiting.is_empty() && a.ai.error.as_ref().unwrap().contains("quota"));
        a.ai_asked(Ok(p(7, None, None)));
        a.ai_looked(7, Err(lost(404)));
        assert!(a.ai.waiting.is_empty() && a.ai.sel.is_none());
        // La question reste jusqu'à son départ, et revient si elle n'a pas de réponse.
        a.ai.question = "Qui chante ?".into();
        a.ask_ai(Wish::Question { text: "Qui chante ?".into(), web: false });
        a.ai_asked(Err(lost(0)));
        assert_eq!(a.ai.question, "Qui chante ?");
        a.ask_ai(Wish::Question { text: "Qui chante ?".into(), web: false });
        a.ai_asked(Ok(p(8, None, None)));
        assert!(a.ai.question.is_empty());
        a.ai_looked(8, Ok(p(8, None, Some("quota"))));
        assert_eq!(a.ai.question, "Qui chante ?");
        // Une coupure s'efface au retour de la liaison, pas la raison d'un échec.
        a.ai_listed(Err(lost(0)));
        assert!(a.ai.cut.is_some());
        a.ai_listed(Ok(Listing::default()));
        assert!(a.ai.cut.is_none() && a.ai.error.is_some());
        // L'historique reste quand RT One répond « rien de neuf ».
        a.ai_listed(Ok(Listing { rev: 1, done: Some(vec![Entry { id: 5, ..Default::default() }]), ..Default::default() }));
        a.ai_listed(Ok(Listing { rev: 1, ready: true, ..Default::default() }));
        assert!(a.ai.done.len() == 1 && a.ai.list.ready);
    }
}
