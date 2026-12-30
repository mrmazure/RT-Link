//! Fenêtre « Action » : ce qu'un objet commande à son démarrage et à sa fin, et quand l'éliminer.
//! Sert aussi à insérer une action autonome, qui s'exécute sans rien diffuser.

use crate::app::App;
use crate::dialog::dialog;
use crate::action_list::*;
use crate::command::auto_title;
use crate::ffmpeg::Codecs;
use crate::model::*;
use crate::theme::*;
use egui::{vec2, Ui};

/// Il manque un réglage à l'une de ces actions.
fn lacks(list: &[Command]) -> bool {
    list.iter().any(|c| c.lack().is_some())
}

pub struct ActState {
    at: usize,
    to_editor: bool,
    /// Objet modifié ; `None` : nouvelle action à insérer.
    uid: Option<u64>,
    /// L'action est remplacée : son ancien titre ne vaut plus.
    anew: bool,
    /// Action autonome : un seul moment, pas de condition.
    alone: bool,
    title: String,
    start: Vec<Command>,
    end: Vec<Command>,
    ls: ListState,
    le: ListState,
    skip: SkipIf,
    at_end: bool,
    /// Ce qui s'exécute avant cet objet : dit quel enregistreur tournera encore à ce moment.
    before: Vec<Command>,
    /// Enregistreurs démarrés sous un simple nom par une action, où qu'elle soit.
    named: Vec<String>,
}

fn all_commands(it: &PlaylistItem) -> impl Iterator<Item = &Command> {
    it.command.iter().chain(&it.on_start).chain(&it.on_end)
}

fn skip_edit(ui: &mut Ui, s: &mut SkipIf, w: f32) {
    heading(ui, t!("Éliminer cet objet s'il est…"));
    ui.horizontal_top(|ui| {
        for (label, n) in [(t!("Précédé par"), &mut s.after), (t!("Suivi par"), &mut s.before)] {
            ui.allocate_ui(vec2((w - 10.0) / 2.0, 100.0), |ui| {
                ui.vertical(|ui| {
                    ui.set_width((w - 10.0) / 2.0);
                    small_label(ui, label);
                    check(ui, &mut n.ad, t!("une séquence publicitaire"));
                    check(ui, &mut n.event, t!("un événement"));
                    check(ui, &mut n.random, t!("un fichier aléatoire"));
                });
            });
        }
    });
    if *s != SkipIf::default() {
        note(ui, t!("Un objet éliminé n'est pas diffusé et ses actions ne sont pas exécutées."));
    }
}

impl App {
    /// Ouvre les actions d'un objet de la playlist à l'antenne ou de l'éditeur.
    pub fn open_actions(&mut self, at: usize, to_editor: bool) {
        let list = if to_editor { &self.w.ple.edit.items } else { &self.db.queue };
        let Some(it) = list.get(at) else { return };
        let alone = it.kind == ItemKind::Command;
        let (artist, title) = names(&it.title);
        let (before, named) = self.rec_context(at, to_editor);
        self.w.actions = Some(ActState {
            at,
            to_editor,
            uid: Some(it.uid),
            anew: false,
            alone,
            title: if artist.is_empty() { title } else { format!("{artist} - {title}") },
            start: if alone { it.commands() } else { it.on_start.clone() },
            end: it.on_end.clone(),
            ls: ListState::default(),
            le: ListState::default(),
            skip: it.skip_if,
            at_end: it.on_start.is_empty() && !it.on_end.is_empty(),
            before,
            named,
        });
    }

    /// Repart d'une liste vide, pour remplacer l'action ouverte.
    pub fn actions_anew(&mut self) {
        if let Some(st) = &mut self.w.actions {
            st.start.clear();
            st.anew = true;
        }
    }

    /// Ouvre la fenêtre pour insérer une action autonome.
    pub fn new_action(&mut self, at: usize, to_editor: bool) {
        let (before, named) = self.rec_context(at, to_editor);
        self.w.actions = Some(ActState {
            at,
            to_editor,
            uid: None,
            anew: false,
            alone: true,
            title: String::new(),
            start: vec![],
            end: vec![],
            ls: ListState::default(),
            le: ListState::default(),
            skip: SkipIf::default(),
            at_end: false,
            before,
            named,
        });
    }

    /// Pour les captures d'écran.
    pub fn sample_actions(&mut self) {
        let Some(st) = &mut self.w.actions else { return };
        st.start = vec![
            Command::Wait { hourly: false, at: 8 * 3600, max_min: 30, bed: String::new() },
            Command::Load { id: 0, name: String::new(), at: crate::command::Place::Here },
        ];
        st.ls.open = Some(0);
    }

    /// Commandes exécutées avant la ligne `at`, et noms des enregistreurs démarrés par une action.
    fn rec_context(&self, at: usize, to_editor: bool) -> (Vec<Command>, Vec<String>) {
        let mut before: Vec<Command> = self.engine.decks.iter().filter(|_| !to_editor).flat_map(|d| d.item.on_end.iter().cloned()).collect();
        let list = if to_editor { &self.w.ple.edit.items } else { &self.db.queue };
        before.extend(list.iter().take(at).flat_map(all_commands).cloned());

        let mut named: Vec<String> = vec![];
        add_names(&mut named, &before);
        let saved = self.db.playlists.iter().flat_map(|p| p.items.iter().chain(&p.template_items));
        add_names(&mut named, self.w.ple.edit.items.iter().chain(&self.db.queue).chain(saved).flat_map(all_commands));
        named.sort_by_key(|n| n.to_lowercase());
        (before, named)
    }

    pub fn actions_window(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.w.actions.take() else { return };
        let recs = self.recs.clone();
        // L'enregistrement se fait dans RT One : son ffmpeg et ses dossiers ne sont pas ceux d'ici.
        let place = RecPlace { like: t!("Comme la Pige").into(), codecs: Codecs::Unknown, hint: t!("Défaut : dossier de la Pige"), local: false };
        let (playlists, sheets) = self.playlist_choices();
        let lists = self.lists.clone();
        let (mut open, mut ok, mut cancel) = (true, false, false);
        let title = if st.anew { t!("Remplacer") } else if st.uid.is_none() { t!("Insérer une action") } else { t!("Action") };
        // Les noms saisis dans cette fenêtre sont proposés aussi.
        let mut named = st.named.clone();
        add_names(&mut named, st.start.iter().chain(&st.end));
        let old = (st.start.clone(), st.end.clone());
        dialog(title, vec2(600.0, 640.0)).id(egui::Id::new("actions_dlg")).resizable(vec2(560.0, 420.0)).open(&mut open).show(ctx, |ui| {
            let foot = 40.0;
            let w = ui.available_width();
            if st.alone {
                note(ui, t!("S'exécute dès que la playlist arrive dessus, sans rien diffuser."));
            } else {
                ui.add(egui::Label::new(egui::RichText::new(&st.title).font(bold(13.0)).color(ACCENT_TEXT())).truncate());
                let count = |l: &[Command]| if l.is_empty() { String::new() } else { format!(" ({})", l.len()) };
                let (a, b) = (tf!("Au démarrage{}", count(&st.start)), tf!("À la fin{}", count(&st.end)));
                segmented(ui, &[(false, a.as_str()), (true, b.as_str())], &mut st.at_end, w, 2);
            }
            ui.add_space(4.0);
            let room = (ui.available_height() - foot).max(120.0);
            egui::ScrollArea::vertical().id_salt(("actions_scroll", st.at_end)).auto_shrink([false, false]).max_height(room).show(ui, |ui| {
                // La barre de défilement ne passe pas sur les boutons.
                let w = w - 14.0;
                ui.set_width(w);
                let at_end = st.at_end && !st.alone;
                let before: Vec<Command> = st.before.iter().chain(st.start.iter().filter(|_| at_end)).cloned().collect();
                let cx = Around { recs: &recs, named: &named, before: &before, place: &place, playlists: &playlists, sheets: &sheets, lists: &lists };
                if at_end {
                    list_edit(ui, "e", &mut st.end, &mut st.le, &cx, w);
                } else {
                    list_edit(ui, "s", &mut st.start, &mut st.ls, &cx, w);
                }
                if !st.alone {
                    ui.add_space(6.0);
                    ui.separator();
                    skip_edit(ui, &mut st.skip, w);
                }
            });
            ui.add_space(6.0);
            let lack = lacks(&st.start) || lacks(&st.end);
            let ready = !lack && (!st.alone || !st.start.is_empty());
            ui.allocate_ui_with_layout(vec2(w, 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if st.anew { t!("Remplacer") } else if st.uid.is_none() { t!("Insérer") } else { t!("Enregistrer") };
                ok |= btn(ui, Look::Primary, label, vec2(120.0, 32.0), ready).clicked();
                cancel |= btn(ui, Look::Neutral, t!("Annuler"), vec2(100.0, 32.0), true).clicked();
                if lack {
                    ui.label(egui::RichText::new(t!("Une action est à compléter.")).font(reg(11.5)).color(WARN()));
                }
            });
        });
        // Un arrêt suit l'enregistreur du démarrage si on change son nom.
        let started = st.start.clone();
        follow_names(&old.0, &started, &mut st.start);
        follow_names(&old.0, &started, &mut st.end);
        let ended = st.end.clone();
        follow_names(&old.1, &ended, &mut st.end);
        if ok {
            self.save_actions(st);
        } else if open && !cancel {
            self.w.actions = Some(st);
        }
    }

    /// Playlists et modèles qu'une action peut charger, puis les seules playlists programmées.
    fn playlist_choices(&self) -> (Vec<(u64, String)>, Vec<(u64, String)>) {
        let all = |f: &dyn Fn(&SavedPlaylist) -> bool| {
            let mut l: Vec<_> = self.db.playlists.iter().filter(|p| f(p)).map(|p| (p.id, p.title.clone())).collect();
            l.sort_by_key(|x| x.1.to_lowercase());
            l
        };
        (all(&|p| p.kind != PlaylistKind::Trashed), all(&|p| p.kind == PlaylistKind::Scheduled))
    }

    fn save_actions(&mut self, st: ActState) {
        let id = self.db.new_id();
        let list = if st.to_editor { &mut self.w.ple.edit.items } else { &mut self.db.queue };
        // La playlist a pu avancer pendant que la fenêtre était ouverte.
        let at = match st.uid {
            None => {
                let at = st.at.min(list.len());
                let marks = Marks { end: 0.0, ..Default::default() };
                list.insert(at, PlaylistItem { uid: id, kind: ItemKind::Command, title: t!("Action").into(), marks, ..Default::default() });
                *(if st.to_editor { &mut self.w.ple.sel } else { &mut self.sel }) = Some(at);
                Some(at)
            }
            Some(uid) if list.get(st.at).is_some_and(|i| i.uid == uid) => Some(st.at),
            Some(uid) => list.iter().position(|i| i.uid == uid),
        };
        let Some(it) = at.and_then(|at| list.get_mut(at)) else {
            self.status = t!("Action non enregistrée : l'objet n'est plus dans la playlist").into();
            return;
        };
        if st.alone {
            let named = !st.anew && it.title != "Action" && it.title != t!("Action") && it.title != "DELAY" && it.title != auto_title(&it.commands());
            let mut cmds = st.start;
            if !named {
                it.title = auto_title(&cmds);
            }
            // La première reste dans `command`, où l'éditeur de mix cherche l'arrêt du fond sonore.
            it.command = (!cmds.is_empty()).then(|| cmds.remove(0));
            it.on_start = cmds;
        } else {
            it.on_start = st.start;
            it.on_end = st.end;
            it.skip_if = st.skip;
        }
        self.status = if st.uid.is_none() { t!("Action insérée").into() } else { t!("Action enregistrée").into() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_fenetre_garde_toutes_les_actions() {
        let nom = RecRef { name: "Matinale".into(), ..Default::default() };
        let list = vec![
            Command::StopBed,
            Command::Playlists(false),
            Command::StopRec(nom),
            Command::StartRec(RecRef { id: Some(4), name: "Débat".into(), ..Default::default() }),
        ];
        assert!(!lacks(&list));
        assert!(lacks(&[Command::StartRec(RecRef::default())]));
        assert_eq!(auto_title(&list[1..2]), "Désactiver les playlists");
        assert_eq!(auto_title(&list[1..3]), "Désactiver les playlists (+1)");
        // Enregistrées dans la playlist, puis relues.
        let it = PlaylistItem { on_start: list.clone(), on_end: vec![Command::Refrain(false)], ..Default::default() };
        let lu: PlaylistItem = serde_json::from_str(&serde_json::to_string(&it).unwrap()).unwrap();
        assert_eq!((lu.on_start, lu.on_end), (it.on_start, it.on_end));
    }
}
