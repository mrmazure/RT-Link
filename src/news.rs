//! Agenda / News : les agendas et flashs d'informations de RT One, réglés d'ici. RT One garde tout ; chaque geste lui est
//! demandé un par un (`POST /api/news`), et la liste est relue ensuite. Une info ouverte se change dans un brouillon,
//! envoyé tout seul dès qu'on arrête d'y toucher.

use crate::i18n::tr;
use crate::app::{empty, App, Confirm, Next, View, PICK};
use crate::client::{new_key, ApiErr, Res};
use crate::item;
use crate::kit::*;
use crate::protocol::*;
use crate::theme::*;
use crate::widgets::{self, col_widths, compact_menu, grid_row, header_row, kind_icon, menu_row, Cell, Icon, ROW_H};
use chrono::{Duration, Local, NaiveDateTime};
use eframe::egui::{self, vec2, RichText, Ui};
use rt_bricks::app::NewsPlace;
use rt_bricks::automix::Points;
use rt_bricks::model::{Marks, PlaylistItem};
use rt_bricks::pick::{self, Kind};
use rt_bricks::story::{self, dates_form, state, when, Story};
use serde_json::{json, Value};
use std::rc::Rc;
use std::time::Instant;

const EVERY: std::time::Duration = std::time::Duration::from_secs(2);
/// Temps sans changement avant l'envoi ; plus long pour une date en train d'être tapée.
const CALM: std::time::Duration = std::time::Duration::from_millis(600);
const CALM_DATE: std::time::Duration = std::time::Duration::from_secs(3);
/// Nouvel essai quand RT One n'a pas répondu, et attente la plus longue avant de fermer.
const RETRY: std::time::Duration = std::time::Duration::from_secs(5);
const CLOSING: std::time::Duration = std::time::Duration::from_secs(6);
/// La même demande refaite dans ce délai, si la première est restée sans réponse, n'est comptée qu'une fois par RT One.
const AGAIN: std::time::Duration = std::time::Duration::from_secs(120);
/// Un double clic sur « Supprimer » ne confirme pas.
const SURE: std::time::Duration = std::time::Duration::from_millis(500);
/// Les trois listes d'un habillage, dans l'ordre de `NewsPlace::Row`.
const SLOTS: [(&str, &str); 3] = [
    (k!("Intro"), k!("Joué avant la première info. Un fond sonore placé ici continue sous les voix.")),
    (k!("Entre chaque info"), k!("Jingle, virgule ou effet sonore joué entre deux infos.")),
    (k!("Outro"), k!("Joué après la dernière info.")),
];

/// Suite d'une demande, quand RT One a répondu.
pub enum Then {
    Say(String),
    /// Ouvre l'agenda qui vient d'être créé.
    Open(String),
    /// Cette version de l'info ouverte est enregistrée.
    Saved(Box<Story>),
    /// Cet agenda porte ce nom.
    Named(u64, String),
    /// Ce son est à sa place.
    Placed(u64),
}

struct Draft {
    news: u64,
    /// Version de RT One sur laquelle il se base.
    rev: u64,
    base: Story,
    story: Story,
    /// Version que RT One a refusée, et pourquoi : elle ne repart pas tant qu'elle n'a pas changé.
    refused: Option<(Story, String)>,
}

/// Nom d'agenda tapé ici, et celui de RT One quand la frappe a commencé.
struct Name {
    id: u64,
    text: String,
    base: String,
}

impl Name {
    /// Comme RT One le gardera.
    fn clean(&self) -> String {
        self.text.trim().chars().take(200).collect()
    }
    fn dirty(&self) -> bool {
        let t = self.clean();
        !t.is_empty() && t != self.base
    }
}

/// Ce qui se règle dans la fiche ; les points, eux, se règlent à part.
fn same(a: &Story, b: &Story) -> bool {
    (&a.title, a.enabled, a.shuffle, &a.from_date, a.from_time, &a.to_date, a.to_time, &a.days) == (&b.title, b.enabled, b.shuffle, &b.from_date, b.from_time, &b.to_date, b.to_time, &b.days)
}

impl Draft {
    fn of(news: u64, s: &NewsStory) -> Self {
        Draft { news, rev: s.rev, base: s.story.clone(), story: s.story.clone(), refused: None }
    }
    fn dirty(&self) -> bool {
        !same(&self.base, &self.story)
    }
    fn redated(&self) -> bool {
        let (a, b) = (&self.base, &self.story);
        (&a.from_date, a.from_time, &a.to_date, a.to_time) != (&b.from_date, b.from_time, &b.to_date, b.to_time)
    }
    fn why_not(&self) -> Option<&str> {
        self.refused.as_ref().filter(|r| same(&r.0, &self.story)).map(|r| r.1.as_str())
    }
    /// À envoyer. Une date de fin déjà passée ferait disparaître l'info : elle attend d'être corrigée.
    fn sendable(&self, now: NaiveDateTime) -> bool {
        self.dirty() && !self.story.over(now) && self.why_not().is_none()
    }
    /// On quitte cette info : une date de fin déjà passée est oubliée. Vrai si c'est le cas.
    fn leave(&mut self, now: NaiveDateTime) -> bool {
        let late = self.dirty() && self.story.over(now);
        if late {
            (self.story.to_date, self.story.to_time) = (self.base.to_date.clone(), self.base.to_time);
        }
        late
    }
    /// Nouvelle version dans RT One : ce qui a été réglé ici reste, le reste suit. Rend ce qui a changé des deux côtés :
    /// la version d'ici y remplacera l'autre.
    fn follow(&mut self, s: &NewsStory) -> Vec<&'static str> {
        let mut both = vec![];
        if s.rev != self.rev {
            let (new, base, mine) = (&s.story, &self.base, &mut self.story);
            macro_rules! keep {
                ($($f:ident $name:expr),*) => { $(if mine.$f == base.$f {
                    mine.$f = new.$f.clone();
                } else if new.$f != base.$f && new.$f != mine.$f && !both.contains(&$name) {
                    both.push($name);
                })* };
            }
            let (from, to) = (t!("date de début"), t!("date de fin"));
            keep!(title t!("titre"), enabled t!("mise en service"), shuffle t!("ordre de passage"), from_date from, from_time from, to_date to, to_time to, days t!("jours"));
            (self.rev, self.base) = (s.rev, new.clone());
        }
        self.take_sound(&s.story);
        // Une espace qu'on vient de taper à la fin du nom reste, même si RT One ne la garde pas.
        if !self.dirty() || self.story.title.trim() == s.story.title {
            let typed = std::mem::take(&mut self.story.title);
            self.story.title = if typed.trim() == s.story.title { typed } else { s.story.title.clone() };
            self.base.title.clone_from(&self.story.title);
        }
        both
    }
    /// Le son et ses points viennent toujours de RT One.
    fn take_sound(&mut self, s: &Story) {
        for d in [&mut self.base, &mut self.story] {
            (d.path, d.duration, d.marks, d.fade_out, d.points) = (s.path.clone(), s.duration, s.marks.clone(), s.fade_out, s.points);
        }
    }
}

/// Où va un son de ce PC.
#[derive(Clone)]
enum Dest {
    /// `story` : l'info dont c'est le nouveau son. `voice` : début et fin de la parole, déjà connus.
    Story { news: u64, story: Option<u64>, title: String, voice: Option<(f64, f64)> },
    Row { news: u64, slot: usize, kind: &'static str },
}

enum Step {
    Waiting,
    Sending,
    /// Arrivé : la ligne que RT One en a faite.
    There(Value),
    Placing(Value),
    Failed(String, Option<Value>),
}

struct Up {
    no: u64,
    /// Sa mise en place, redemandée après une coupure, ne se fait qu'une fois.
    key: String,
    local: String,
    to: Dest,
    step: Step,
}

/// Suppression qui attend une confirmation.
#[derive(Clone, Copy, PartialEq)]
enum Gone {
    News(u64),
    Story(u64),
}

struct Pick {
    news: u64,
    slot: usize,
    find: String,
    group: String,
    bed: bool,
}

#[derive(Default)]
pub struct News {
    list: Rc<Vec<NewsBlock>>,
    rev: u64,
    known: bool,
    busy: bool,
    last: Option<Instant>,
    /// La liste en route date d'avant un changement : elle ne compte pas.
    skip: bool,
    /// Demandes sans réponse, et vrai si la liste affichée tient compte de toutes.
    doing: usize,
    fresh: bool,
    /// Avance de l'horloge de RT One sur celle-ci.
    ahead: Duration,
    sel: Option<u64>,
    dress: bool,
    search: String,
    /// Noms d'agendas en cours de frappe, ou pas encore enregistrés.
    names: Vec<Name>,
    draft: Option<Draft>,
    /// Infos quittées dont les changements partent encore.
    out: Vec<Draft>,
    /// Ce qui est tapé, et depuis quand cela n'a pas bougé.
    typed: Option<(Story, String, Instant)>,
    typing: bool,
    /// Pas de réponse de RT One : prochain essai.
    hold: Option<Instant>,
    /// Demandes à faire une fois les changements enregistrés.
    next: Vec<(Value, Then)>,
    /// Points réglés pendant qu'un autre changement partait : sur une liste à jour, ils passeront.
    later: Vec<(NewsPlace, String, Marks, f64)>,
    /// Changé ici et dans RT One en même temps : le nom, et ce que la version d'ici remplace. À dire.
    both: Vec<(String, Vec<&'static str>)>,
    /// À faire une fois les changements enregistrés, et depuis quand.
    closing: Option<(Next, Instant)>,
    /// Info à ouvrir dès que la liste l'aura.
    want: Option<u64>,
    gone: Option<(Gone, Instant)>,
    /// Dernière demande, sa clé et son heure, tant que RT One n'y a pas répondu.
    unanswered: Option<(Value, String, Instant)>,
    ups: Vec<Up>,
    next_up: u64,
    pick: Option<Pick>,
    error: Option<String>,
}

impl News {
    /// Nouvelle liaison : les réponses en route ne viendront plus. Le brouillon et les sons à envoyer restent.
    /// Vrai si « Insérer maintenant » est perdu.
    pub fn relink(&mut self) -> bool {
        let sent = self.doing > 0 && self.unanswered.as_ref().is_some_and(|u| u.0["op"] == "now");
        (self.busy, self.skip, self.doing, self.fresh, self.rev, self.last, self.hold) = (false, false, 0, false, 0, None, None);
        let dropped = self.drop_next();
        for u in &mut self.ups {
            u.step = match std::mem::replace(&mut u.step, Step::Waiting) {
                Step::There(v) | Step::Placing(v) => Step::There(v),
                s @ Step::Failed(..) => s,
                _ => Step::Waiting,
            };
        }
        dropped || sent
    }
    /// Oublie ce qui attendait. Vrai si « Insérer maintenant » en était.
    fn drop_next(&mut self) -> bool {
        std::mem::take(&mut self.next).iter().any(|(op, _)| op["op"] == "now")
    }
    /// Confirmation demandée pour cette suppression ; vrai si elle peut être donnée.
    fn sure(&self, what: Gone, ui: &Ui) -> Option<bool> {
        let (_, since) = self.gone.filter(|g| g.0 == what)?;
        let left = SURE.saturating_sub(since.elapsed());
        if !left.is_zero() {
            ui.ctx().request_repaint_after(left);
        }
        Some(left.is_zero())
    }
    fn block(&self, id: u64) -> Option<&NewsBlock> {
        self.list.iter().find(|b| b.id == id)
    }
    fn dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::dirty)
    }
    /// Des changements tapés ne sont pas encore dans RT One.
    fn pending(&self) -> bool {
        self.dirty() || !self.out.is_empty() || self.names.iter().any(Name::dirty)
    }
    pub fn unsaved(&self) -> bool {
        self.pending() || !self.ups.is_empty() || !self.later.is_empty()
    }
    /// Au moins un de ces changements peut partir : attendre sa réponse a un sens.
    fn can_go(&self) -> bool {
        let now = self.now();
        self.doing > 0 || !self.later.is_empty() || self.draft.iter().chain(&self.out).any(|d| d.sendable(now)) || self.names.iter().any(Name::dirty)
    }
    /// Les derniers changements partent, avant de quitter cette radio ou le programme.
    pub fn closing(&self) -> bool {
        self.closing.is_some()
    }
    pub fn forget_unsaved(&mut self) {
        (self.draft, self.closing) = (None, None);
        self.out.clear();
        self.names.clear();
        self.next.clear();
        self.later.clear();
        self.ups.clear();
    }
    /// L'info ouverte est quittée : ses changements partent sans elle.
    fn stash(&mut self) {
        let now = self.now();
        let Some(mut d) = self.draft.take() else { return };
        d.leave(now);
        if d.sendable(now) {
            self.out.push(d);
        }
    }
    /// Vrai si ce qui est tapé n'a plus bougé depuis assez longtemps pour partir.
    fn calm(&mut self) -> bool {
        let names: String = self.names.iter().filter(|n| n.dirty()).map(|n| format!("{}{}\n", n.id, n.text)).collect();
        let story = self.draft.as_ref().filter(|d| d.dirty()).map(|d| d.story.clone()).unwrap_or_default();
        let date = self.typing && self.draft.as_ref().is_some_and(Draft::redated);
        match &self.typed {
            Some((s, n, t)) if same(s, &story) && s.id == story.id && *n == names => t.elapsed() >= if date { CALM_DATE } else { CALM },
            _ => {
                self.typed = Some((story, names, Instant::now()));
                false
            }
        }
    }
    fn now(&self) -> NaiveDateTime {
        Local::now().naive_local() + self.ahead
    }
    /// Infos de cet agenda à montrer pour la recherche en cours ; `None` : rien ne convient.
    fn found(&self, b: &NewsBlock) -> Option<Vec<usize>> {
        story::search(&story::query(&self.search), &b.name, b.stories.iter().map(|s| &s.story))
    }
    /// La recherche a changé : ce qui est ouvert reste s'il convient ; sinon les premiers trouvés s'ouvrent.
    fn searched(&mut self) {
        let list = self.list.clone();
        let here = self.sel.and_then(|id| list.iter().find(|b| b.id == id)).filter(|b| self.found(b).is_some());
        let Some(b) = here.or(list.iter().find(|b| self.found(b).is_some())) else { return };
        let seen = self.found(b).unwrap_or_default();
        let open = self.draft.as_ref().map(|d| d.story.id);
        if self.sel != Some(b.id) || !seen.iter().any(|i| Some(b.stories[*i].story.id) == open) {
            self.open((b.id, None));
        }
    }
    /// Ouvre un agenda, et l'une de ses infos : la première s'il n'est pas dit laquelle.
    fn open(&mut self, (news, story): (u64, Option<u64>)) {
        let list = self.list.clone();
        let Some(b) = list.iter().find(|b| b.id == news) else { return };
        self.stash();
        let first = self.found(b).unwrap_or_default().first().map(|i| &b.stories[*i]);
        let s = b.stories.iter().find(|s| Some(s.story.id) == story).or(first).or(b.stories.first());
        // Quittée puis rouverte aussitôt : ses changements en route sont toujours là.
        let back = s.and_then(|s| self.out.iter().position(|d| d.story.id == s.story.id)).map(|i| self.out.remove(i));
        (self.sel, self.draft, self.gone) = (Some(news), back.or(s.map(|s| Draft::of(news, s))), None);
    }
    /// Après une nouvelle liste. Rend l'info perdue avec ses changements.
    fn settle(&mut self) -> Option<String> {
        let list = self.list.clone();
        if !self.sel.is_some_and(|id| self.block(id).is_some()) {
            self.sel = list.first().map(|b| b.id);
        }
        let there = |d: &Draft| list.iter().find(|b| b.id == d.news).and_then(|b| b.stories.iter().find(|s| s.story.id == d.story.id));
        let mut lost = None;
        let mut both = vec![];
        for mut d in std::mem::take(&mut self.out) {
            match there(&d) {
                Some(s) => both.push((d.story.title.clone(), d.follow(s))),
                None => {
                    lost = Some(d.story.title);
                    continue;
                }
            }
            if d.dirty() {
                self.out.push(d);
            }
        }
        if let Some(mut d) = self.draft.take() {
            match there(&d) {
                Some(s) => {
                    both.push((d.story.title.clone(), d.follow(s)));
                    self.draft = Some(d);
                }
                None if d.dirty() => lost = Some(d.story.title),
                None => {}
            }
        }
        self.names.retain_mut(|n| {
            let Some(b) = list.iter().find(|b| b.id == n.id) else { return false };
            // Renommé dans RT One, et pas ici : le nouveau nom s'affiche.
            if n.base != b.name && !n.dirty() {
                return false;
            }
            if n.base != b.name && n.clean() != b.name {
                both.push((b.name.clone(), vec![t!("nom")]));
            }
            n.base.clone_from(&b.name);
            true
        });
        self.both.extend(both.into_iter().filter(|b| !b.1.is_empty()));
        let want = self.want.take_if(|w| list.iter().any(|b| b.stories.iter().any(|s| s.story.id == *w)));
        if let Some(sel) = self.sel.filter(|_| !self.dirty() && (want.is_some() || self.draft.is_none())) {
            // Une info ajoutée dans un autre agenda que celui affiché ne le change pas.
            let here = want.filter(|w| self.block(sel).is_some_and(|b| b.stories.iter().any(|s| s.story.id == *w)));
            if here.is_some() || self.draft.is_none() {
                self.open((sel, here));
            }
        }
        lost
    }
}

impl App {
    fn can_news(&self) -> Perm {
        self.me.news.unwrap_or_default()
    }
    /// Une demande à la fois, sur une liste à jour.
    fn news_ready(&self) -> bool {
        self.connected && self.news.doing == 0 && self.news.fresh
    }

    pub fn tick_news(&mut self) {
        if !self.connected || self.me.news.is_none() || !self.me.reads.news {
            return;
        }
        let n = &mut self.news;
        let wanted = self.view == View::News || (!n.fresh && (n.known || !n.ups.is_empty()));
        if wanted && !n.busy && n.doing == 0 && n.last.is_none_or(|t| t.elapsed() >= EVERY) {
            (n.busy, n.last) = (true, Some(Instant::now()));
            self.api.news_list(n.rev);
        }
        self.save_typed();
        if self.news_ready() && !self.news.later.is_empty() {
            let (at, path, marks, fade) = self.news.later.remove(0);
            self.news_marks(at, path, marks, fade);
        }
        self.push_ups();
    }

    /// Enregistre dans RT One ce qui a été tapé ici, une demande à la fois ; puis fait ce qui attendait.
    fn save_typed(&mut self) {
        let (ready, edit) = (self.news_ready(), self.can_news().edit);
        let n = &mut self.news;
        let calm = n.calm() || !n.next.is_empty() || n.closing.is_some();
        if !ready || n.hold.is_some_and(|t| t.elapsed() < RETRY) {
            return;
        }
        let now = n.now();
        if n.closing.is_some() {
            if let Some(d) = &mut n.draft {
                d.leave(now);
            }
        }
        if edit {
            n.out.retain(|d| d.sendable(now));
            if let Some(d) = n.out.first().or(n.draft.as_ref().filter(|d| calm && d.sendable(now))) {
                let op = json!({ "op": "story", "news": d.news, "rev": d.rev, "story": d.story });
                let sent = Box::new(d.story.clone());
                return self.news_do(op, Then::Saved(sent));
            }
            if let Some(x) = n.names.iter().find(|x| calm && x.dirty()) {
                let (id, name) = (x.id, x.clean());
                return self.news_do(json!({ "op": "rename", "id": id, "name": name }), Then::Named(id, name));
            }
        }
        if !n.next.is_empty() {
            let (op, then) = n.next.remove(0);
            self.news_do(op, then);
        }
    }

    /// Comme `news_do`, mais après les changements tapés : RT One doit les avoir pour copier ou diffuser.
    fn news_then(&mut self, op: Value, then: Then) {
        self.news.next.push((op, then));
        self.save_typed();
    }

    /// Avant de fermer ou de se déconnecter : enregistre ce qui vient d'être tapé, puis le fait. Faux s'il faut demander.
    pub fn news_flush(&mut self, next: Next) -> bool {
        let n = &mut self.news;
        let now = n.now();
        if let Some(d) = n.draft.as_mut().filter(|d| d.dirty() && d.story.over(now)) {
            // Une date de fin passée effacerait l'info : l'ancienne revient, et on reste pour le voir.
            d.leave(now);
            let t = d.story.title.clone();
            self.view = View::News;
            self.fail(tf!("« {t} » : la date de fin choisie est déjà passée, elle n'a pas été changée"));
            return true;
        }
        // Refusé par RT One : inutile d'attendre, la question se pose tout de suite.
        let ok = self.connected && n.ups.is_empty() && n.can_go();
        if ok && n.closing.is_none() {
            (n.closing, n.hold) = (Some((next, Instant::now())), None);
        }
        ok
    }

    /// Demande un changement à RT One.
    fn news_do(&mut self, op: Value, then: Then) {
        let n = &mut self.news;
        n.doing += 1;
        (n.fresh, n.skip, n.gone) = (false, n.busy, None);
        let up = if let Then::Placed(no) = &then { n.ups.iter().find(|u| u.no == *no) } else { None };
        let old = n.unanswered.take().filter(|u| u.0 == op && u.2.elapsed() < AGAIN);
        let key = up.map(|u| u.key.clone()).or(old.map(|u| u.1)).unwrap_or_else(new_key);
        n.unanswered = Some((op.clone(), key.clone(), Instant::now()));
        self.api.news_do(op, &key, then);
    }

    pub fn news_listed(&mut self, res: Res<NewsList>) {
        let n = &mut self.news;
        n.busy = false;
        if std::mem::take(&mut n.skip) || n.doing > 0 {
            n.last = None;
            return;
        }
        match res {
            Ok(l) => {
                if let Ok(t) = NaiveDateTime::parse_from_str(&l.now, "%Y-%m-%dT%H:%M:%S") {
                    let d = t - Local::now().naive_local();
                    n.ahead = if d.num_seconds().abs() < 5 { Duration::zero() } else { d };
                    rt_bricks::windows::set_today_shift(n.ahead.num_seconds());
                }
                n.rev = l.rev;
                if let Some(list) = l.news {
                    n.list = Rc::new(list);
                }
                (n.fresh, n.known, n.error) = (true, true, None);
                let lost = n.settle();
                for (t, what) in std::mem::take(&mut n.both) {
                    let what = what.join(", ");
                    self.fail(tf!("« {t} » vient aussi d'être changé dans RT One. Votre version y remplace : {what}"));
                }
                if let Some(t) = lost {
                    self.fail(tf!("« {t} » a été supprimée dans RT One : vos changements n'ont pas pu être enregistrés"));
                }
            }
            Err(e) => n.error = Some(e.msg),
        }
    }

    pub fn news_done(&mut self, then: Then, res: Res<Value>) {
        let n = &mut self.news;
        n.doing = n.doing.saturating_sub(1);
        n.last = None;
        if !matches!(&res, Err(e) if e.code == 0) {
            n.unanswered = None;
        }
        // Une insertion à l'antenne qui n'aura pas lieu doit se savoir.
        let told = |n: &mut News, why: String| if n.drop_next() { tf!("{why}\n« Insérer maintenant » n'a donc pas été fait.") } else { why };
        match (then, res) {
            (Then::Say(t), Ok(_)) => self.say(t),
            (Then::Open(t), Ok(v)) => {
                n.stash();
                (n.sel, n.dress) = (v["id"].as_u64(), false);
                self.say(t);
            }
            (Then::Saved(s), Ok(v)) => {
                n.hold = None;
                for d in n.draft.iter_mut().chain(&mut n.out).filter(|d| d.story.id == s.id) {
                    (d.rev, d.base, d.refused) = (v["rev"].as_u64().unwrap_or(d.rev), (*s).clone(), None);
                }
                n.out.retain(Draft::dirty);
                self.say(t!("Info enregistrée dans RT One"));
            }
            (Then::Named(id, name), Ok(_)) => {
                n.hold = None;
                if let Some(x) = n.names.iter_mut().find(|x| x.id == id) {
                    x.base.clone_from(&name);
                }
                self.say(tf!("Renommé en « {name} »"));
            }
            // Changée ou supprimée ailleurs : la liste qui arrive dira quoi faire.
            (Then::Saved(_) | Then::Named(..), Err(e)) if matches!(e.code, 404 | 409) => {}
            (Then::Saved(_) | Then::Named(..), Err(e)) if e.code == 0 || e.code >= 500 => {
                n.hold = Some(Instant::now());
                let t = told(n, e.msg);
                self.fail(t);
            }
            (Then::Saved(s), Err(e)) => {
                let t = told(n, tf!("« {} » n'a pas pu être enregistrée : {}", s.title, e.msg));
                if let Some(d) = n.draft.as_mut().filter(|d| d.story.id == s.id) {
                    d.refused = Some((*s.clone(), e.msg.clone()));
                }
                n.out.retain(|d| d.story.id != s.id);
                self.fail(t);
            }
            (Then::Named(id, _), Err(e)) => {
                n.names.retain(|x| x.id != id);
                let t = told(n, e.msg);
                self.fail(t);
            }
            (Then::Placed(no), Ok(v)) => {
                let Some(i) = n.ups.iter().position(|u| u.no == no) else { return };
                let u = n.ups.remove(i);
                if let Dest::Story { story, .. } = u.to {
                    n.want = v["id"].as_u64();
                    // Un son remplacé pendant que la fiche est modifiée : ses autres changements restent à enregistrer.
                    for d in n.draft.iter_mut().chain(&mut n.out).filter(|d| Some(d.story.id) == story) {
                        d.rev = v["rev"].as_u64().unwrap_or(d.rev);
                    }
                }
                self.say(tf!("« {} » est dans RT One", crate::bridge::file_name(&u.local)));
            }
            (Then::Placed(no), Err(e)) => self.up_failed(no, e.msg),
            (_, Err(e)) => self.fail(e.msg),
        }
    }

    // ------------------------------------------------------------ sons de ce PC
    fn add_up(&mut self, local: String, to: Dest) {
        // Une nouvelle info doit se voir.
        if matches!(to, Dest::Story { story: None, .. }) {
            self.news.search.clear();
        }
        rt_bricks::remote::add_local(&local);
        let n = &mut self.news;
        n.next_up += 1;
        n.ups.push(Up { no: n.next_up, key: new_key(), local, to, step: Step::Waiting });
    }

    /// Un son à la fois, dans l'ordre : envoyé, puis mis à sa place.
    fn push_ups(&mut self) {
        let ready = self.news_ready();
        let Some(u) = self.news.ups.iter_mut().find(|u| !matches!(u.step, Step::Failed(..))) else { return };
        match std::mem::replace(&mut u.step, Step::Sending) {
            Step::Waiting => {
                let kind = if let Dest::Row { kind, .. } = u.to { kind } else { "VoiceTrack" };
                self.api.news_sound(u.no, u.local.clone(), kind);
            }
            Step::There(v) if ready => {
                u.step = Step::Placing(v.clone());
                let (no, local, to) = (u.no, u.local.clone(), u.to.clone());
                self.place(no, &local, to, v);
            }
            s => u.step = s,
        }
    }

    fn place(&mut self, no: u64, local: &str, to: Dest, mut row: Value) {
        match to {
            Dest::Row { news, slot, .. } => {
                row["uid"] = json!(0);
                self.change_pack(news, Then::Placed(no), move |l| l[slot].push(row));
            }
            Dest::Story { news, story, title, voice } => {
                let old = self.news.block(news).and_then(|b| b.stories.iter().find(|s| Some(s.story.id) == story));
                if story.is_some() && old.is_none() {
                    return self.up_failed(no, t!("cette info n'est plus dans RT One").into());
                }
                let rev = old.map_or(0, |s| s.rev);
                let today = self.news.now().format("%Y-%m-%d").to_string();
                let mut s = old.map_or_else(|| Story { title, from_date: today, ..Default::default() }, |s| s.story.clone());
                s.path = item::text(&row, "path").into();
                s.duration = rt_bricks::audio::quick_duration(local).or(row["marks"]["end"].as_f64()).unwrap_or(0.0);
                // Sans voix enregistrée ici, RT One cherche lui-même le début et la fin de la parole.
                (s.marks, s.fade_out, s.points) = (Marks::default(), 0.0, Points::Todo);
                if let Some((start, end)) = voice {
                    (s.marks, s.points) = (Marks { start, end, ..Default::default() }, Points::Done);
                }
                self.news_do(json!({ "op": "story", "news": news, "rev": rev, "story": s }), Then::Placed(no));
            }
        }
    }

    pub fn news_sound_sent(&mut self, no: u64, res: Res<UploadReply>) {
        match res {
            Ok(r) => {
                let Some(u) = self.news.ups.iter_mut().find(|u| u.no == no) else { return };
                let there = item::text(&r.item, "path").to_string();
                rt_bricks::remote::alias(&there, &u.local);
                self.br.is_there(&there);
                u.step = Step::There(r.item);
            }
            Err(e) => self.up_failed(no, e.msg),
        }
    }

    fn up_failed(&mut self, no: u64, why: String) {
        let Some(u) = self.news.ups.iter_mut().find(|u| u.no == no) else { return };
        let row = if let Step::Placing(v) | Step::There(v) = std::mem::replace(&mut u.step, Step::Waiting) { Some(v) } else { None };
        u.step = Step::Failed(why.clone(), row);
        let t = tf!("{} n'a pas pu être ajouté : {why}", crate::bridge::file_name(&u.local));
        self.fail(t);
    }

    /// Voix gardée dans l'enregistreur. Hors liaison, elle attend.
    pub fn news_voice(&mut self, news: u64, story: Option<u64>, voice: &PlaylistItem) {
        let n = self.news.block(news).map_or(0, |b| b.stories.len()) + 1;
        self.add_up(voice.path.clone(), Dest::Story { news, story, title: tf!("Info {n}"), voice: Some((voice.marks.start, voice.marks.end)) });
        self.say(t!("Envoi de la voix à RT One..."));
    }

    /// Points réglés dans la fenêtre « Points de mix ».
    pub fn news_marks(&mut self, at: NewsPlace, path: String, marks: Marks, fade: f64) {
        if !self.news_ready() {
            return self.news.later.push((at, path, marks, fade));
        }
        let then = Then::Say(t!("Points de mix enregistrés dans RT One").into());
        match at {
            NewsPlace::Story { news, story } => self.news_do(json!({ "op": "points", "news": news, "story": story, "path": path, "marks": marks, "fade_out": fade }), then),
            NewsPlace::Row { news, slot, uid } => self.change_pack(news, then, move |l| {
                if let Some(r) = l[slot].iter_mut().find(|r| r["uid"] == uid) {
                    (r["marks"], r["fade_out"], r["points"]) = (json!(marks), json!(fade), json!("Done"));
                }
            }),
        }
    }

    /// Change l'intro, l'entre-deux ou l'outro. Les lignes que RT Link ne connaît pas repartent intactes.
    fn change_pack(&mut self, news: u64, then: Then, f: impl FnOnce(&mut [Vec<Value>; 3])) {
        let Some(b) = self.news.block(news) else {
            let e = ApiErr { code: 404, msg: t!("Cet agenda n'est plus dans RT One").into(), deleted: true, ..Default::default() };
            self.news.doing += 1;
            return self.news_done(then, Err(e));
        };
        let mut l = [b.before.clone(), b.between.clone(), b.after.clone()];
        f(&mut l);
        let op = json!({ "op": "pack", "news": news, "rev": b.pack_rev, "before": l[0], "between": l[1], "after": l[2] });
        self.news_do(op, then);
    }

    // ------------------------------------------------------------ écran
    pub fn news_view(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            title(ui, t!("Agenda / News"));
            if let Some(e) = &self.news.error {
                ui.label(RichText::new(e).font(reg(12.0)).color(BAD()));
            }
            right(ui, |ui| {
                if field(ui, &mut self.news.search, 220.0, t!("Rechercher..."), false).changed() {
                    self.news.searched();
                }
            });
        });
        ui.add_space(2.0);
        if self.connected && self.me.news.is_none() {
            return empty(ui, Icon::News, t!("RT One doit être mis à jour pour régler Agenda / News d'ici."));
        }
        if self.connected && !self.me.reads.news {
            return empty(ui, Icon::News, t!("Votre compte RT One ne permet pas de consulter cette rubrique."));
        }
        if !self.news.known {
            return empty(ui, Icon::News, if self.connected { t!("Lecture dans RT One...") } else { t!("Connectez-vous à RT One pour voir cette liste.") });
        }
        let area = ui.available_rect_before_wrap();
        let left_w = if area.width() > 1150.0 { 260.0 } else { 200.0 };
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("news_list").max_rect(area.with_max_x(area.left() + left_w)), |ui| self.news_blocks(ui));
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("news_main").max_rect(area.with_min_x(area.left() + left_w + 14.0)), |ui| {
            match self.news.sel.and_then(|id| self.news.block(id)).cloned() {
                Some(b) => self.news_edit(ui, &b),
                None => note(ui, t!("Créez un agenda ou un flash info, puis ajoutez-lui des infos : chacune a son nom, son enregistrement et ses dates. À l'antenne, seules les infos du moment passent.")),
            }
        });
    }

    fn news_blocks(&mut self, ui: &mut Ui) {
        let w = ui.available_width();
        let can = self.news_ready() && self.can_news().add;
        for (label, name) in [(t!("Nouveau flash info"), t!("Flash info")), (t!("Nouvel agenda"), t!("Agenda"))] {
            if btn(ui, Look::Primary, &format!("{G_PLUS}  {label}"), vec2(w, 32.0), can).clicked() {
                self.news.search.clear();
                self.news_do(json!({ "op": "create", "name": name }), Then::Open(tf!("{name} créé dans RT One")));
            }
        }
        ui.add_space(4.0);
        let (now, list) = (self.news.now(), self.news.list.clone());
        let mut open = None;
        egui::ScrollArea::vertical().id_salt("news_scroll").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let found: Vec<&NewsBlock> = list.iter().filter(|b| self.news.found(b).is_some()).collect();
            if found.is_empty() && !list.is_empty() {
                note(ui, t!("Aucun résultat."));
            }
            for b in found {
                let on: Vec<f64> = b.stories.iter().filter(|s| s.story.open(now)).map(|s| s.story.length()).collect();
                let sub = tf!("{} sur {} en ce moment", on.len(), b.stories.len());
                let sel = self.news.sel == Some(b.id);
                if widgets::list_row(ui, ui.id().with(("news", b.id)), sel, Some(widgets::tinted(Icon::News)), ("", &b.name), &sub, &dur(on.iter().sum())).clicked() && !sel {
                    open = Some(b.id);
                }
            }
        });
        if let Some(id) = open {
            self.leave_story((id, None));
        }
    }

    /// Ouvre autre chose. Les changements partent quand même, sauf une date de fin déjà passée.
    fn leave_story(&mut self, to: (u64, Option<u64>)) {
        let now = self.news.now();
        if let Some(d) = self.news.draft.as_ref().filter(|d| d.dirty() && d.story.over(now)) {
            let t = d.story.title.clone();
            self.fail(tf!("« {t} » : la date de fin choisie est déjà passée, elle n'a pas été changée"));
        }
        self.news.open(to);
    }

    fn news_edit(&mut self, ui: &mut Ui, b: &NewsBlock) {
        let (p, ready) = (self.can_news(), self.news_ready());
        let now = self.news.now();
        ui.horizontal_wrapped(|ui| {
            let names = &mut self.news.names;
            let at = names.iter().position(|n| n.id == b.id);
            let mut name = at.map_or(b.name.clone(), |i| names[i].text.clone());
            let r = ui.add_enabled_ui(p.edit, |ui| field(ui, &mut name, 230.0, t!("Nom"), false)).inner;
            match at {
                Some(i) => {
                    names[i].text = name;
                    // Un nom vidé, ou déjà enregistré : celui de RT One revient.
                    if !r.has_focus() && !names[i].dirty() {
                        names.remove(i);
                    }
                }
                None if name != b.name => names.push(Name { id: b.id, text: name, base: b.name.clone() }),
                None => {}
            }
            // Ce qui vient d'être changé à l'écran part juste avant l'insertion.
            let draft = self.news.draft.as_ref().filter(|d| d.refused.is_none()).map(|d| &d.story);
            let open = b.stories.iter().any(|s| draft.filter(|d| d.id == s.story.id).unwrap_or(&s.story).open(now));
            if btn(ui, Look::Neutral, &tf!("{G_BROADCAST}  Insérer maintenant"), vec2(0.0, 34.0), ready && open && self.me.live).on_hover_text(t!("Le place en tête de la playlist à l'antenne")).clicked() {
                self.news_then(json!({ "op": "now", "id": b.id }), Then::Say(tf!("« {} » inséré à l'antenne", b.name)));
            }
            if btn(ui, Look::Ghost, &tf!("{G_COPY}  Dupliquer"), vec2(0.0, 34.0), ready && p.add).clicked() {
                self.news_then(json!({ "op": "copy", "id": b.id }), Then::Open(tf!("« {} » dupliqué", b.name)));
            }
            if let Some(sure) = self.news.sure(Gone::News(b.id), ui) {
                if action(ui, Look::Danger, G_TRASH, t!("Supprimer avec ses infos"), ready && sure) {
                    self.news.draft.take_if(|d| d.news == b.id);
                    self.news.out.retain(|d| d.news != b.id);
                    self.news.names.retain(|n| n.id != b.id);
                    self.news_do(json!({ "op": "delete", "id": b.id, "seen": b.stories.iter().map(|s| s.rev).chain([b.pack_rev]).collect::<Vec<_>>() }), Then::Say(tf!("« {} » supprimé de RT One", b.name)));
                }
                if btn(ui, Look::Ghost, t!("Garder"), vec2(0.0, 34.0), true).clicked() {
                    self.news.gone = None;
                }
            } else if action(ui, Look::Ghost, G_TRASH, t!("Supprimer"), ready && p.delete) {
                self.news.gone = Some((Gone::News(b.id), Instant::now()));
            }
        });
        if !(p.add || p.edit || p.delete) {
            note(ui, t!("Consultation seule : votre compte ne peut pas modifier Agenda / News."));
        }
        self.news_sending(ui);
        segmented(ui, &[(false, &*tf!("Infos ({})", b.stories.len())), (true, t!("Intro, entre les infos, outro"))], &mut self.news.dress, 420.0, 2);
        ui.add_space(4.0);
        if self.news.dress {
            self.news_pack(ui, b);
        } else {
            self.news_stories(ui, b, now);
        }
    }

    /// Sons en route, et ceux qui n'ont pas pu partir.
    fn news_sending(&mut self, ui: &mut Ui) {
        let (mut retry, mut drop) = (None, None);
        for u in &self.news.ups {
            let name = crate::bridge::file_name(&u.local);
            ui.horizontal(|ui| match &u.step {
                Step::Failed(why, _) => {
                    ui.add(egui::Label::new(RichText::new(format!("{G_WARNING}  {name} : {why}")).font(reg(12.0)).color(BAD())).truncate());
                    if btn(ui, Look::Neutral, t!("Réessayer"), vec2(0.0, 26.0), true).clicked() {
                        retry = Some(u.no);
                    }
                    if btn(ui, Look::Ghost, t!("Abandonner"), vec2(0.0, 26.0), true).clicked() {
                        drop = Some(u.no);
                    }
                }
                s => {
                    let part = if matches!(s, Step::Sending) { self.api.part(&u.local).unwrap_or(0.0) } else if matches!(s, Step::Waiting) { 0.0 } else { 1.0 };
                    ui.add(egui::ProgressBar::new(part).desired_width(120.0).desired_height(6.0));
                    small_label(ui, &if matches!(s, Step::Waiting) { tf!("{name} : en attente d'envoi") } else { tf!("Envoi de {name} à RT One...") });
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                }
            });
        }
        if let Some(u) = self.news.ups.iter_mut().find(|u| Some(u.no) == retry) {
            // Déjà arrivé : seule sa place reste à lui donner.
            u.step = if let Step::Failed(_, Some(v)) = std::mem::replace(&mut u.step, Step::Waiting) { Step::There(v) } else { Step::Waiting };
        }
        self.news.ups.retain(|u| Some(u.no) != drop);
    }

    fn news_stories(&mut self, ui: &mut Ui, b: &NewsBlock, now: NaiveDateTime) {
        let (p, ready) = (self.can_news(), self.news_ready());
        let area = ui.available_rect_before_wrap();
        ui.horizontal_wrapped(|ui| {
            if action(ui, Look::Primary, G_PLUS, t!("Ajouter des fichiers"), p.add) {
                let news = b.id;
                self.pick(pick::audio(PICK), Kind::Files, move |app, files| {
                    for f in files {
                        let title = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                        app.add_up(f.to_string_lossy().into(), Dest::Story { news, story: None, title, voice: None });
                    }
                });
            }
            if action(ui, Look::Neutral, G_RECORD, t!("Enregistrer une voix"), p.add) {
                self.br.one.open_rec_news((b.id, None));
            }
        });
        let others: Vec<(u64, String)> = self.news.list.iter().filter(|x| x.id != b.id).map(|b| (b.id, b.name.clone())).collect();
        let (mut open, mut op) = (None, None);
        let mut seen = self.news.found(b).unwrap_or_default();
        // Une info en cours de modification reste dans la liste, même si son nom ne convient plus à la recherche.
        let busy = self.news.draft.as_ref().filter(|d| d.dirty()).and_then(|d| b.stories.iter().position(|s| s.story.id == d.story.id));
        if let Some(i) = busy.filter(|i| !seen.contains(i)) {
            seen.push(i);
            seen.sort_unstable();
        }
        // L'ordre ne se change que si toutes les infos sont montrées.
        let whole = seen.len() == b.stories.len();
        let list_top = ui.cursor().top();
        let side = (area.width() * 0.44).clamp(300.0, 400.0);
        let sel = self.news.draft.as_ref().map(|d| d.story.id);
        let (step, copy) = (
            |s: &NewsStory, to: usize| (json!({ "op": "move_story", "news": b.id, "story": s.story.id, "to": to, "before": b.stories.iter().filter(|x| x.story.id != s.story.id).nth(to).map(|x| x.story.id) }), tf!("« {} » déplacée", s.story.title)),
            |s: &NewsStory, to: &(u64, String)| (json!({ "op": "copy_story", "news": b.id, "story": s.story.id, "to": to.0 }), tf!("« {} » copiée dans « {} »", s.story.title, to.1)),
        );
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("stories").max_rect(area.with_max_x(area.right() - side - 12.0).with_min_y(list_top)), |ui| {
            if b.stories.is_empty() {
                note(ui, t!("Aucune info. Ajoutez un fichier audio ou enregistrez une voix."));
                return;
            }
            if seen.is_empty() {
                note(ui, t!("Aucun résultat."));
                return;
            }
            let wide = ui.available_width() > 520.0;
            // À l'étroit, les dates se lisent dans le panneau de droite.
            let d = if wide { 118.0 } else { 0.01 };
            let widths = col_widths(&[30.0, -1.0, 104.0, d, d, 52.0], ui.available_width() - 14.0);
            let (du, au) = if wide { (t!("^Du"), t!("^Au")) } else { ("", "") };
            header_row(ui, &["", t!("Nom"), t!("^État"), du, au, t!("^Durée")], &widths, None);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            egui::ScrollArea::vertical().id_salt("stories").auto_shrink([false, false]).show_rows(ui, ROW_H, seen.len(), |ui, range| {
                for &i in &seen[range] {
                    let (x, s) = (&b.stories[i], &b.stories[i].story);
                    let (word, color) = state(s, now, false);
                    let [from, to] = if wide { [when(&s.from_date, s.from_time, 0), when(&s.to_date, s.to_time, 86_340)] } else { Default::default() };
                    let cells = [
                        if s.shuffle { Cell::icon(widgets::tinted(Icon::Shuffle)) } else { Cell::num((i + 1).to_string()).fg(MUTED()) },
                        Cell::new(if s.every_day() { s.title.clone() } else { format!("{}  ·  {}", s.title, days_label(&s.days)) }).bold().fg(if s.enabled { TEXT() } else { FAINT() }),
                        Cell::new(word).fg(color).center(),
                        Cell::num(from).center(),
                        Cell::num(to).center(),
                        Cell::num(dur(s.length())).center(),
                    ];
                    let resp = grid_row(ui, &cells, &widths, sel == Some(s.id), ui.id().with(("story", s.id)));
                    if (resp.clicked() || resp.secondary_clicked()) && sel != Some(s.id) {
                        open = Some(s.id);
                    }
                    resp.context_menu(|ui| {
                        compact_menu(ui, 230.0);
                        if menu_row(ui, (G_UP, TEXT()), t!("Monter"), whole && i > 0 && ready && p.edit) {
                            op = Some(step(x, i - 1));
                            ui.close_menu();
                        }
                        if menu_row(ui, (G_DOWN, TEXT()), t!("Descendre"), whole && i + 1 < b.stories.len() && ready && p.edit) {
                            op = Some(step(x, i + 1));
                            ui.close_menu();
                        }
                        for o in &others {
                            if menu_row(ui, (G_COPY, TEXT()), &tf!("Copier dans « {} »", o.1), ready && p.add) {
                                op = Some(copy(x, o));
                                ui.close_menu();
                            }
                        }
                    });
                }
            });
        });
        if let Some(s) = open {
            self.leave_story((b.id, Some(s)));
        }

        let panel = area.with_min_x(area.right() - side);
        ui.painter().rect_filled(panel, 10.0, PANEL());
        let (mut undo, mut listen, mut record, mut file) = (false, false, None, false);
        let mut draft = self.news.draft.take();
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("story_edit").max_rect(panel.shrink(14.0)), |ui| {
            egui::ScrollArea::vertical().id_salt("story_edit").auto_shrink([false, false]).show(ui, |ui| {
                let w = side - 40.0;
                ui.set_max_width(w);
                let at = draft.as_ref().and_then(|d| b.stories.iter().position(|s| s.story.id == d.story.id));
                let Some((d, i)) = draft.as_mut().zip(at) else {
                    note(ui, t!("Choisissez une info dans la liste pour la modifier."));
                    return;
                };
                ui.push_id(d.story.id, |ui| {
                    let id = d.story.id;
                    ui.add_enabled_ui(p.edit, |ui| {
                        let s = &mut d.story;
                        form(ui, t!("Nom de l'info ou de l'événement"), |ui| field(ui, &mut s.title, w, t!("Ex : Marché de Noël"), false));
                        check(ui, &mut s.enabled, t!("Active"));
                        story::shuffle_edit(ui, s);
                    });
                    form(ui, t!("Enregistrement"), |ui| {
                        let name = if d.story.path.is_empty() { t!("Aucun fichier") } else { crate::bridge::file_name(&d.story.path) };
                        ui.add(egui::Label::new(RichText::new(name).font(reg(12.0)).color(SOFT())).truncate()).on_hover_text(&d.story.path);
                        ui.horizontal_wrapped(|ui| {
                            listen = btn(ui, Look::Neutral, &tf!("{G_PLAY}  Écouter / Points"), vec2(0.0, 30.0), !d.story.path.is_empty() && self.connected).clicked();
                            file = btn(ui, Look::Neutral, &tf!("{G_FOLDER}  Remplacer..."), vec2(0.0, 30.0), p.edit).clicked();
                            if btn(ui, Look::Neutral, &tf!("{G_RECORD}  Réenregistrer"), vec2(0.0, 30.0), p.edit).clicked() {
                                record = Some(id);
                            }
                        });
                    });
                    ui.add_enabled_ui(p.edit, |ui| dates_form(ui, &mut d.story, now, t!("Cette date est déjà passée : elle n'est pas envoyée à RT One. Choisissez-en une autre.")));
                    ui.add_space(6.0);
                    if let Some(why) = d.why_not().filter(|_| d.dirty()) {
                        ui.add(egui::Label::new(RichText::new(tf!("{G_WARNING}  RT One a refusé ce changement : {why}")).font(bold(12.0)).color(CAUTION())).wrap());
                        undo = btn(ui, Look::Neutral, t!("Reprendre celle de RT One"), vec2(0.0, 30.0), true).clicked();
                    } else if p.edit {
                        small_label(ui, if d.dirty() && !d.story.over(now) { if self.connected { t!("Enregistrement dans RT One...") } else { t!("Sera enregistré dès le retour de la liaison.") } } else { t!("Les changements s'enregistrent tout seuls.") });
                    }
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let x = &b.stories[i];
                        if btn(ui, Look::Ghost, G_UP, vec2(32.0, 30.0), whole && i > 0 && ready && p.edit).on_hover_text(t!("Monter")).clicked() {
                            op = Some(step(x, i - 1));
                        }
                        if btn(ui, Look::Ghost, G_DOWN, vec2(32.0, 30.0), whole && i + 1 < b.stories.len() && ready && p.edit).on_hover_text(t!("Descendre")).clicked() {
                            op = Some(step(x, i + 1));
                        }
                        if !others.is_empty() && p.add && ready {
                            ui.menu_button(t!("Copier dans..."), |ui| {
                                for o in &others {
                                    if ui.button(&o.1).clicked() {
                                        op = Some(copy(x, o));
                                        ui.close_menu();
                                    }
                                }
                            });
                        }
                        let gone = self.news.sure(Gone::Story(id), ui);
                        let sure = gone.is_some();
                        if btn(ui, if sure { Look::Danger } else { Look::Ghost }, &format!("{G_TRASH}  {}", if sure { t!("Retirer vraiment") } else { t!("Retirer") }), vec2(0.0, 30.0), ready && p.delete && gone != Some(false)).clicked() {
                            if sure {
                                op = Some((json!({ "op": "drop_story", "news": b.id, "story": id, "rev": x.rev }), tf!("« {} » retirée", x.story.title)));
                            } else {
                                self.news.gone = Some((Gone::Story(id), Instant::now()));
                            }
                        }
                        if sure && btn(ui, Look::Ghost, t!("Garder"), vec2(0.0, 30.0), true).clicked() {
                            self.news.gone = None;
                        }
                    });
                });
            });
        });
        if let Some(d) = &mut draft {
            let there = b.stories.iter().find(|s| s.story.id == d.story.id);
            if let Some(s) = there.filter(|_| undo) {
                *d = Draft::of(b.id, s);
            }
            if listen {
                self.open_news_sound(NewsPlace::Story { news: b.id, story: d.story.id }, &d.story.item(&b.name), true);
            }
            if file {
                let (news, story) = (b.id, Some(d.story.id));
                self.pick(pick::audio(PICK), Kind::File, move |app, v| {
                    if let Some(f) = v.first() {
                        app.add_up(f.to_string_lossy().into(), Dest::Story { news, story, title: String::new(), voice: None });
                    }
                });
            }
        }
        if op.as_ref().is_some_and(|(o, _)| o["op"] == "drop_story") {
            draft = None;
        }
        self.news.draft = draft;
        if let Some(id) = record {
            self.br.one.open_rec_news((b.id, Some(id)));
        }
        if let Some((o, t)) = op {
            if o["op"] == "copy_story" {
                self.news_then(o, Then::Say(t));
            } else {
                self.news_do(o, Then::Say(t));
            }
        }
    }

    fn news_pack(&mut self, ui: &mut Ui, b: &NewsBlock) {
        let can = self.news_ready() && self.can_news().edit;
        let (mut change, mut listen): (Option<(usize, usize, Option<usize>)>, _) = (None, None);
        egui::ScrollArea::vertical().id_salt("news_pack").auto_shrink([false, false]).show(ui, |ui| {
            for (slot, (name, desc)) in SLOTS.into_iter().enumerate() {
                let (name, desc) = (tr(name), tr(desc));
                let list = [&b.before, &b.between, &b.after][slot];
                rt_bricks::theme::card().show(ui, |ui| {
                    ui.set_width((ui.available_width() - 8.0).max(320.0));
                    ui.horizontal(|ui| {
                        heading(ui, name);
                        right(ui, |ui| {
                            ui.add_enabled_ui(can, |ui| {
                                ui.menu_button(RichText::new(tf!("{G_PLUS}  Insérer")).font(bold(12.5)), |ui| {
                                    if ui.button(t!("Jingle / Habillage...")).clicked() {
                                        self.news.pick = Some(Pick { news: b.id, slot, find: String::new(), group: String::new(), bed: false });
                                        ui.close_menu();
                                    }
                                    for (label, kind) in [(t!("Fichier audio de ce PC..."), "File"), (t!("Fond sonore de ce PC..."), "Bed")] {
                                        if ui.button(label).clicked() {
                                            let news = b.id;
                                            self.pick(pick::audio(PICK), Kind::File, move |app, v| {
                                                if let Some(f) = v.first() {
                                                    app.add_up(f.to_string_lossy().into(), Dest::Row { news, slot, kind });
                                                }
                                            });
                                            ui.close_menu();
                                        }
                                    }
                                });
                            });
                        });
                    });
                    small_label(ui, desc);
                    ui.add_space(4.0);
                    if list.is_empty() {
                        small_label(ui, t!("Aucun élément."));
                    }
                    for (i, it) in list.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(20.0, 24.0), egui::Sense::hover());
                            widgets::draw_glyph(ui.painter(), r, kind_icon(item::kind(it)), 14.0);
                            ui.label(RichText::new(item::text(it, "title")).font(bold(12.5)).color(TEXT()));
                            if item::length(it) > 0.0 {
                                ui.label(RichText::new(dur(item::length(it))).font(mono(11.5)).color(SOFT()));
                            }
                            small_label(ui, &item::properties(it));
                            right(ui, |ui| {
                                for (glyph, tip, on, to) in [(G_TRASH, t!("Retirer"), true, None), (G_DOWN, t!("Descendre"), i + 1 < list.len(), Some(i + 1)), (G_UP, t!("Monter"), i > 0, Some(i.wrapping_sub(1)))] {
                                    if btn(ui, Look::Ghost, glyph, vec2(28.0, 26.0), can && on).on_hover_text(tip).clicked() {
                                        change = Some((slot, i, to));
                                    }
                                }
                                let sound = !item::text(it, "path").is_empty() && item::kind(it) != "Stream";
                                if btn(ui, Look::Ghost, G_PLAY, vec2(28.0, 26.0), sound && self.connected).on_hover_text(t!("Écouter / Points de mix")).clicked() {
                                    listen = Some((slot, it.clone()));
                                }
                            });
                        });
                    }
                });
                ui.add_space(6.0);
            }
        });
        if let Some((slot, i, to)) = change {
            let then = Then::Say(tf!("{} : modifié dans RT One", tr(SLOTS[slot].0)));
            self.change_pack(b.id, then, |l| match to {
                Some(k) => l[slot].swap(i, k),
                None => _ = l[slot].remove(i),
            });
        }
        if let Some((slot, it)) = listen {
            if let Ok(row) = serde_json::from_value::<PlaylistItem>(it) {
                self.open_news_sound(NewsPlace::Row { news: b.id, slot, uid: row.uid }, &row, true);
            }
        }
    }

    /// Questions et choix de cette rubrique.
    pub fn news_windows(&mut self, ctx: &egui::Context) {
        self.news.typing = self.view == View::News && ctx.wants_keyboard_input();
        if let Some((next, since)) = self.news.closing.clone() {
            if !self.news.pending() && self.news.later.is_empty() && self.news.doing == 0 {
                self.news.closing = None;
                if next == Next::Quit {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    self.ask(next);
                }
            } else if !self.connected || self.news.hold.is_some() || since.elapsed() > CLOSING {
                self.news.closing = None;
                self.confirm = Some(Confirm::News(next));
            }
        }
        let Some(mut p) = self.news.pick.take() else { return };
        let cat = self.cat.clone();
        let ready = self.news_ready();
        let (mut add, mut cancel) = (None, false);
        let open = dialog(ctx, &tf!("{} : insérer un jingle", tr(SLOTS[p.slot].0)), vec2(560.0, 460.0), |ui| {
            let groups: Vec<String> = std::iter::once(String::new()).chain(dedup_ci(cat.jingles.iter().map(|j| j.group.clone()))).collect();
            ui.horizontal(|ui| {
                field(ui, &mut p.find, 300.0, t!("Rechercher..."), false);
                combo_str(ui, "np_grp", &mut p.group, &groups, 180.0);
            });
            check(ui, &mut p.bed, t!("Comme fond sonore, sous les voix"));
            ui.add_space(4.0);
            let q = p.find.trim().to_lowercase();
            egui::ScrollArea::vertical().id_salt("np_list").auto_shrink([false, false]).max_height(300.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for j in cat.jingles.iter().filter(|j| (p.group.is_empty() || j.group.to_lowercase() == p.group.to_lowercase()) && (q.is_empty() || [&j.title, &j.family, &j.group].iter().any(|t| t.to_lowercase().contains(&q)))) {
                    if widgets::list_row(ui, ui.id().with(("npj", j.id)), false, Some(widgets::tinted(Icon::Cart)), ("", &j.title), "", &dur(j.duration)).clicked() && ready {
                        add = Some(item::jingle(j));
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if btn(ui, Look::Neutral, &tf!("{G_DICE}  Un jingle au hasard"), vec2(0.0, 32.0), ready && !p.bed && !cat.jingles.is_empty()).on_hover_text(t!("Tiré au sort à chaque passage, dans le groupe choisi")).clicked() {
                    add = Some(item::random_jingle(&p.group));
                }
                right(ui, |ui| cancel = btn(ui, Look::Neutral, t!("Annuler"), vec2(100.0, 32.0), true).clicked());
            });
        });
        if let Some(mut it) = add {
            item::complete(&mut it);
            if p.bed {
                it["kind"] = json!("Bed");
            }
            let slot = p.slot;
            let then = Then::Say(tf!("« {} » ajouté dans RT One", item::text(&it, "title")));
            self.change_pack(p.news, then, move |l| l[slot].push(it));
        } else if open && !cancel {
            self.news.pick = Some(p);
        }
    }

    /// Pour les captures : l'onglet de l'habillage.
    pub fn show_news_pack(&mut self) {
        self.news.dress = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Shot;

    fn block(rev: u64, title: &str) -> Vec<NewsBlock> {
        let s = |id, rev, title: &str| NewsStory { rev, story: Story { id, title: title.into(), path: "C:/a.mp3".into(), ..Default::default() } };
        vec![NewsBlock { id: 1, name: "Agenda".into(), stories: vec![s(10, rev, title), s(11, 5, "B")], ..Default::default() }]
    }

    fn app() -> App {
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-news"));
        let mut a = App::new(egui::Context::default(), Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        (a.connected, a.me.news) = (true, Some(Perm::ALL));
        a
    }

    fn got(a: &mut App, rev: u64, news: Vec<NewsBlock>) {
        a.news_listed(Ok(NewsList { rev, news: Some(news), ..Default::default() }));
    }

    fn refused(code: u16) -> ApiErr {
        ApiErr { code, msg: "non".into(), ..Default::default() }
    }

    #[test]
    fn une_info_changee_des_deux_cotes() {
        let mut a = app();
        got(&mut a, 1, block(3, "A"));
        let title = |a: &App| a.news.draft.as_ref().unwrap().story.title.clone();
        assert!(title(&a) == "A" && !a.news.dirty() && a.news_ready());
        // Sans changement ici, la fiche suit RT One.
        got(&mut a, 2, block(4, "A2"));
        assert_eq!(title(&a), "A2");
        // Changée des deux côtés : ce qui a été réglé ici reste, le reste suit RT One.
        a.news.draft.as_mut().unwrap().story.title = "Moi".into();
        let mut l = block(6, "A3");
        l[0].stories[0].story.shuffle = true;
        got(&mut a, 3, l);
        let d = a.news.draft.as_ref().unwrap();
        assert!(title(&a) == "Moi" && d.story.shuffle && d.rev == 6 && a.news.unsaved());
        assert!(a.msg.contains("titre") && !a.msg.contains("ordre"), "seul ce qui sera remplacé est dit : {}", a.msg);
        // Supprimée là-bas : dit, et la suivante s'ouvre.
        let mut l = block(6, "A3");
        l[0].stories.remove(0);
        got(&mut a, 4, l);
        assert!(title(&a) == "B" && a.msg_bad && a.msg.contains("Moi"));
    }

    #[test]
    fn recherche_dans_les_agendas() {
        let mut a = app();
        let mut l = block(3, "Marché");
        let mut flash = block(3, "Travaux").remove(0);
        (flash.id, flash.name, flash.stories[0].story.id, flash.stories[1].story.id) = (2, "Flash".into(), 20, 21);
        l.push(flash);
        got(&mut a, 1, l);
        let open = |a: &App| (a.news.sel.unwrap(), a.news.draft.as_ref().unwrap().story.id);
        let find = |a: &mut App, q: &str| {
            a.news.search = q.into();
            a.news.searched();
        };
        find(&mut a, "travaux");
        assert_eq!(open(&a), (2, 20));
        // Ce qui convient encore reste ouvert ; rien de trouvé ne ferme rien.
        find(&mut a, "flash");
        find(&mut a, "zzz");
        assert_eq!(open(&a), (2, 20));
        // Quittée par une recherche, une info modifiée s'enregistre quand même.
        a.news.draft.as_mut().unwrap().story.title = "Moi".into();
        find(&mut a, "marché");
        assert!(open(&a) == (1, 10) && a.news.out[0].story.title == "Moi");
    }

    /// Comme si plus rien n'avait été touché depuis un moment.
    fn wait(a: &mut App) {
        a.save_typed();
        if let Some(t) = &mut a.news.typed {
            t.2 -= CALM;
        }
        a.save_typed();
    }

    #[test]
    fn les_changements_s_enregistrent_tout_seuls() {
        let mut a = app();
        got(&mut a, 1, block(3, "A"));
        wait(&mut a);
        assert_eq!(a.news.doing, 0, "rien à enregistrer");
        a.news.draft.as_mut().unwrap().story.title = "Marché ".into();
        a.save_typed();
        assert_eq!(a.news.doing, 0, "pas pendant la frappe");
        wait(&mut a);
        assert!(a.news.doing == 1 && !a.news_ready(), "une demande à la fois");
        let sent = Box::new(a.news.draft.as_ref().unwrap().story.clone());
        // Une liste partie avant l'enregistrement ne remet pas l'ancienne version.
        got(&mut a, 1, block(3, "A"));
        assert!(a.news.dirty());
        a.news_done(Then::Saved(sent), Ok(json!({ "id": 10, "rev": 9 })));
        got(&mut a, 2, block(9, "Marché"));
        assert!(!a.news.unsaved() && a.news.draft.as_ref().unwrap().story.title == "Marché ", "l'espace tapée reste");

        // Aller voir une autre info ne demande rien, et n'oublie rien.
        a.news.draft.as_mut().unwrap().story.days[6] = false;
        a.leave_story((1, Some(11)));
        assert!(a.news.draft.as_ref().unwrap().story.id == 11 && a.news.out.len() == 1);
        a.save_typed();
        let sent = Box::new(a.news.out[0].story.clone());
        assert_eq!(a.news.doing, 1);
        // Changée ailleurs : repart sur la nouvelle version.
        a.news_done(Then::Saved(sent), Err(refused(409)));
        got(&mut a, 3, block(12, "Marché"));
        a.save_typed();
        assert!(a.news.doing == 1 && a.news.out[0].rev == 12);
        let sent = Box::new(a.news.out[0].story.clone());
        a.news_done(Then::Saved(sent), Ok(json!({ "id": 10, "rev": 13 })));
        assert!(!a.news.unsaved());
    }

    #[test]
    fn date_passee_refus_et_nom() {
        let mut a = app();
        got(&mut a, 1, block(3, "A"));
        // Une date de fin passée ne part pas ; en quittant l'info, le reste part.
        let d = a.news.draft.as_mut().unwrap();
        (d.story.to_date, d.story.enabled) = ("2001-01-01".into(), false);
        wait(&mut a);
        assert_eq!(a.news.doing, 0);
        a.leave_story((1, Some(11)));
        assert!(a.news.out[0].story.to_date.is_empty() && !a.news.out[0].story.enabled && a.msg_bad);
        a.news.forget_unsaved();
        a.news.open((1, Some(10)));

        // Refusé : pas renvoyé en boucle, mais bien après un autre changement.
        a.news.draft.as_mut().unwrap().story.enabled = false;
        wait(&mut a);
        let sent = Box::new(a.news.draft.as_ref().unwrap().story.clone());
        a.news_done(Then::Saved(sent), Err(refused(403)));
        got(&mut a, 2, block(3, "A"));
        wait(&mut a);
        assert!(a.news.doing == 0 && a.news.dirty());
        a.news.draft.as_mut().unwrap().story.shuffle = true;
        wait(&mut a);
        assert_eq!(a.news.doing, 1);
        a.news.forget_unsaved();
        a.news.doing = 0;
        got(&mut a, 3, block(3, "A"));

        // Dupliquer passe après le nom tapé juste avant.
        a.news.names.push(Name { id: 1, text: "Sorties".into(), base: "Agenda".into() });
        a.news_then(json!({ "op": "copy", "id": 1 }), Then::Open(String::new()));
        assert!(a.news.doing == 1 && a.news.next.len() == 1);
        a.news_done(Then::Named(1, "Sorties".into()), Ok(json!({})));
        let mut l = block(3, "A");
        l[0].name = "Sorties".into();
        got(&mut a, 4, l);
        a.save_typed();
        assert!(a.news.doing == 1 && a.news.next.is_empty() && !a.news.unsaved());
    }

    #[test]
    fn fermer_enregistre_d_abord() {
        let mut a = app();
        got(&mut a, 1, block(3, "A"));
        a.news.draft.as_mut().unwrap().story.title = "Moi".into();
        assert!(a.news_flush(Next::Quit));
        a.save_typed();
        assert_eq!(a.news.doing, 1, "sans attendre");
        // Hors liaison, ou un son en route : il faut demander.
        a.connected = false;
        assert!(!a.news_flush(Next::Quit));

        // Refusé par RT One : la question se pose sans attendre.
        a.connected = true;
        a.news.forget_unsaved();
        a.news.doing = 0;
        got(&mut a, 2, block(3, "A"));
        a.news.draft.as_mut().unwrap().story.title = "Moi".into();
        let sent = Box::new(a.news.draft.as_ref().unwrap().story.clone());
        a.news_done(Then::Saved(sent), Err(refused(403)));
        assert!(!a.news_flush(Next::Quit) && !a.news.closing());
        // Une date de fin passée : elle est rendue, dite, et le programme reste ouvert.
        a.news.forget_unsaved();
        got(&mut a, 3, block(3, "A"));
        a.news.draft.as_mut().unwrap().story.to_date = "2001-01-01".into();
        a.view = View::Songs;
        assert!(a.news_flush(Next::Quit) && !a.news.closing());
        assert!(a.view == View::News && a.msg_bad && !a.news.unsaved());
    }

    /// Des points réglés pendant qu'un changement part attendent une liste à jour.
    #[test]
    fn points_apres_le_changement_en_cours() {
        let mut a = app();
        got(&mut a, 1, block(3, "A"));
        a.news.doing = 1;
        a.news_marks(NewsPlace::Story { news: 1, story: 10 }, "C:/a.mp3".into(), Marks::default(), 1.0);
        assert!(a.news.doing == 1 && a.news.later.len() == 1 && a.news.unsaved());
        a.news_done(Then::Say(String::new()), Ok(json!({})));
        a.news.fresh = true;
        a.tick_news();
        assert!(a.news.doing == 1 && a.news.later.is_empty());
    }

    /// Sans réponse, la même demande garde sa clé ; une insertion à l'antenne perdue se dit.
    #[test]
    fn demande_refaite_apres_une_coupure() {
        let mut a = app();
        got(&mut a, 1, block(3, "A"));
        let ask = |a: &mut App, op: &str, code: Option<u16>| {
            a.news_do(json!({ "op": op }), Then::Say(String::new()));
            let key = a.news.unanswered.as_ref().unwrap().1.clone();
            a.news_done(Then::Say(String::new()), code.map_or(Ok(json!({})), |c| Err(refused(c))));
            key
        };
        let first = ask(&mut a, "create", Some(0));
        assert_eq!(ask(&mut a, "create", None), first, "la même");
        let third = ask(&mut a, "create", Some(0));
        assert_ne!(third, first, "une autre création");
        assert_ne!(ask(&mut a, "copy", Some(409)), third);
        assert!(a.news.unanswered.is_none());

        a.news.names.push(Name { id: 1, text: "Sorties".into(), base: "Agenda".into() });
        a.news.fresh = true;
        a.news_then(json!({ "op": "now", "id": 1 }), Then::Say(String::new()));
        a.news_done(Then::Named(1, "Sorties".into()), Err(refused(0)));
        assert!(a.news.next.is_empty() && a.msg.contains("Insérer"), "{}", a.msg);
        a.news_do(json!({ "op": "now", "id": 1 }), Then::Say(String::new()));
        assert!(a.news.relink() && !a.news.relink());
    }

    /// Serveur : dans RT One/app, `cargo test serveur_demo -- --ignored`.
    #[test]
    #[ignore = "demande le serveur de démonstration de RT One"]
    fn agenda_et_serveur() {
        let dir = std::env::temp_dir().join("rtlink-agenda");
        std::fs::create_dir_all(dir.join("RT Link")).unwrap();
        std::env::set_var("APPDATA", &dir);
        std::fs::write(dir.join("RT Link/config.json"), r#"{"host":"127.0.0.1","port":39420,"token":"essai","user":"Patron"}"#).unwrap();
        let ctx = egui::Context::default();
        rt_bricks::theme::install(&ctx);
        let link = || {
            let mut a = App::new(ctx.clone(), Shot { path: Some(String::new()), ..Default::default() });
            a.view = View::News;
            a
        };
        let until = |a: &mut App, what: &str, ok: &dyn Fn(&App) -> bool| {
            let t = Instant::now();
            while !ok(a) {
                assert!(t.elapsed().as_secs() < 20, "{what} : {}", a.msg);
                a.tick();
                let _ = ctx.run(Default::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| a.news_view(ui));
                    a.news_windows(ctx);
                });
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let (mut a, mut b) = (link(), link());
        for x in [&mut a, &mut b] {
            until(x, "liste", &|a| a.news.fresh && a.news.draft.is_some());
        }
        let title = |a: &App, i: usize| a.news.list[0].stories[i].story.title.clone();
        let tag = format!("Essai {}", std::process::id());
        let (one, two) = (a.news.list[0].stories[0].story.id, a.news.list[0].stories[1].story.id);
        // Tapé, et rien d'autre. L'autre poste règle la même info au même moment : les deux changements restent.
        a.news.draft.as_mut().unwrap().story.title = tag.clone();
        let mixed = !b.news.draft.as_ref().unwrap().story.shuffle;
        b.news.draft.as_mut().unwrap().story.shuffle = mixed;
        until(&mut a, "nom", &|a| !a.news.unsaved() && a.news.fresh && title(a, 0) == tag);
        until(&mut b, "l'autre poste", &|b| !b.news.unsaved() && b.news.fresh && title(b, 0) == tag && b.news.list[0].stories[0].story.shuffle == mixed);
        // Changée puis quittée aussitôt.
        a.leave_story((a.news.sel.unwrap(), Some(two)));
        a.news.draft.as_mut().unwrap().story.title = format!("{tag} bis");
        a.leave_story((a.news.sel.unwrap(), Some(one)));
        until(&mut a, "quittée", &|a| !a.news.unsaved() && a.news.fresh && title(a, 1) == format!("{tag} bis"));
        // Agenda renommé puis copié : la copie a le nouveau nom.
        let (id, base, n) = (a.news.list[0].id, a.news.list[0].name.clone(), a.news.list.len());
        a.news.names.push(Name { id, text: tag.clone(), base });
        a.news_then(json!({ "op": "copy", "id": id }), Then::Open(String::new()));
        until(&mut a, "copie", &|a| a.news.fresh && a.news.list.len() > n && a.news.list[0].name == tag);
        assert_eq!(a.news.list.iter().filter(|b| b.name.starts_with(&tag)).count(), 2);
        // Se déconnecter enregistre d'abord.
        until(&mut a, "copie ouverte", &|a| a.news.draft.is_some());
        a.news.open((id, Some(one)));
        a.news.draft.as_mut().unwrap().story.title = "Au revoir".into();
        a.ask(Next::Disconnect);
        assert!(a.connected && a.confirm.is_none());
        until(&mut a, "déconnexion", &|a| !a.connected);
        until(&mut b, "dernier changement", &|b| title(b, 0) == "Au revoir");
    }

    #[test]
    fn sons_envoyes_un_par_un() {
        let mut a = app();
        got(&mut a, 1, block(3, "A"));
        for f in ["un.mp3", "deux.mp3"] {
            a.add_up(f.into(), Dest::Story { news: 1, story: None, title: f.into(), voice: Some((0.2, 4.0)) });
        }
        a.push_ups();
        a.push_ups();
        assert!(matches!(a.news.ups[0].step, Step::Sending) && matches!(a.news.ups[1].step, Step::Waiting));
        let there = || UploadReply { item: json!({ "path": "D:/voix/un.mp3", "marks": { "end": 4.0 } }), ..Default::default() };
        a.news_sound_sent(1, Ok(there()));
        a.push_ups();
        assert!(matches!(a.news.ups[0].step, Step::Placing(_)) && a.news.doing == 1);
        // Refusé : il reste, le suivant part.
        a.news_done(Then::Placed(1), Err(refused(403)));
        a.push_ups();
        assert!(matches!(a.news.ups[0].step, Step::Failed(_, Some(_))) && matches!(a.news.ups[1].step, Step::Sending));
        // Liaison refaite : l'envoi perdu recommence, l'arrivé ne repart pas.
        a.news_sound_sent(2, Err(refused(0)));
        a.news.ups[1].step = Step::Sending;
        a.news.relink();
        assert!(matches!(a.news.ups[1].step, Step::Waiting) && matches!(a.news.ups[0].step, Step::Failed(..)));
    }
}
