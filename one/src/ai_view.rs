//! Réponses des recherches par IA : ce qu'elles contiennent, leur affichage, et ce que RT One et RT Link s'échangent.
//! Fichier identique dans RT One et dans RT Link (`one/src`).

use crate::theme::*;
use chrono::Local;
use egui::{vec2, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const G_AI: &str = "\u{e6a2}";

/// Une réponse gardée.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Answer {
    pub id: u64,
    pub key: String,
    pub title: String,
    pub asked: String,
    pub at: i64,
    pub by: String,
    pub text: String,
    pub sources: Vec<(String, String)>,
    pub queries: Vec<String>,
    /// Demandée avec la recherche sur le web. `None` : réponse d'avant cette note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<bool>,
    /// La réponse s'arrête avant sa fin.
    pub cut: bool,
    /// En dollars, si le tarif du modèle est connu.
    pub cost: Option<f64>,
    pub seen: bool,
    /// Compte de RT Link qui l'a demandée ; vide : le studio.
    pub who: String,
}

/// Ce que RT Link demande à RT One de chercher.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "what")]
pub enum Wish {
    /// Chanson de la base, ou à défaut « interprète - titre ».
    Song {
        #[serde(default)]
        id: Option<u64>,
        title: String,
    },
    Air,
    Next,
    Prompt { id: u64 },
    Question { text: String, web: bool },
    /// Refaire une recherche de l'historique.
    Again { id: u64 },
}

impl Answer {
    pub fn entry(&self) -> Entry {
        Entry { id: self.id, title: self.title.clone(), at: self.at, who: self.who.clone() }
    }
}

/// Une ligne de l'historique.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Entry {
    pub id: u64,
    pub title: String,
    pub at: i64,
    pub who: String,
}

impl Entry {
    /// Date, et compte de RT Link qui a demandé.
    pub fn sub(&self) -> String {
        let at = chrono::DateTime::from_timestamp(self.at, 0).map(|d| d.with_timezone(&Local).format("%d/%m/%Y %H:%M").to_string()).unwrap_or_default();
        if self.who.is_empty() { at } else { tf!("{at}  ·  {} (RT Link)", self.who) }
    }
}

/// L'historique de RT One, tel que RT Link le reçoit.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Listing {
    /// Un service est choisi et sa clé est là.
    pub ready: bool,
    pub prompts: Vec<(u64, String)>,
    pub busy: Vec<Entry>,
    /// Change avec l'historique.
    pub rev: u64,
    /// Les plus récentes d'abord. Absent : rien de neuf depuis `rev`.
    pub done: Option<Vec<Entry>>,
}

/// Où en est une recherche. Ni réponse ni erreur : elle est en cours.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Progress {
    pub id: u64,
    pub title: String,
    pub answer: Option<Answer>,
    pub error: Option<String>,
}

/// Enregistre une réponse dans un fichier texte lisible partout (Bloc-notes compris).
pub fn write_text(path: &Path, a: &Answer) -> std::io::Result<()> {
    let mut t = format!("{}\n\n{}\n", a.title, plain(&a.text));
    if !a.sources.is_empty() {
        t.push_str(&format!("\n{}\n", t!("Sources")));
        a.sources.iter().for_each(|(n, u)| t.push_str(&format!("- {n} : {u}\n")));
    }
    std::fs::write(path, format!("\u{feff}{}", t.replace('\n', "\r\n")))
}

/// Un bout de ligne, en gras ou non.
pub type Run = (String, bool);

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Head(String),
    Item(Vec<Run>),
    Text(Vec<Run>),
    Gap,
}

/// Remplace [texte](adresse) par le texte.
fn no_links(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some(i) = rest.find("](") {
        let (Some(a), Some(b)) = (rest[..i].rfind('['), rest[i..].find(')')) else { break };
        out.push_str(&rest[..a]);
        out.push_str(&rest[a + 1..i]);
        rest = &rest[i + b + 1..];
    }
    out + rest
}

/// Découpe une ligne : `**mots**`, `*mots*` et `***mots***` sont en gras, sans leurs étoiles.
/// Une étoile seule, ou dans un mot (« 5 * 3 », « M*A*S*H »), reste du texte.
fn runs(s: &str) -> Vec<Run> {
    let s: Vec<char> = no_links(s).chars().collect();
    // Étoiles rencontrées : (position, longueur, gras ouvert ou fermé une fois la paire trouvée).
    let mut marks: Vec<(usize, usize, i32)> = vec![];
    let (mut one, mut two): (Option<usize>, Option<usize>) = (None, None);
    let mut i = 0;
    while i < s.len() {
        let n = s[i..].iter().take_while(|c| **c == '*').count();
        if n == 0 {
            i += 1;
            continue;
        }
        let (prev, next) = (i.checked_sub(1).map(|p| s[p]), s.get(i + n).copied());
        let space = |c: Option<char>| c.map_or(true, char::is_whitespace);
        let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let parts: &[usize] = match n {
            1 => &[1],
            2 => &[2],
            3 if one.is_some() => &[1, 2],
            3 => &[2, 1],
            _ => &[],
        };
        let mut at = i;
        for &len in parts {
            marks.push((at, len, 0));
            let (here, open) = (marks.len() - 1, if len == 1 { &mut one } else { &mut two });
            let closes = len == 2 || (!space(prev) && !letter(next));
            match open.take_if(|_| closes) {
                Some(o) => {
                    marks[o].2 = 1;
                    marks[here].2 = -1;
                }
                None if len == 2 || (!space(next) && !letter(prev)) => *open = Some(here),
                None => {}
            }
            at += len;
        }
        i += n;
    }
    let mut out: Vec<Run> = vec![];
    let mut add = |part: &[char], strong: bool| match out.last_mut() {
        _ if part.is_empty() => {}
        Some(l) if l.1 == strong => l.0.extend(part),
        _ => out.push((part.iter().collect(), strong)),
    };
    let (mut from, mut depth) = (0, 0);
    for (at, len, turn) in marks.into_iter().filter(|m| m.2 != 0) {
        add(&s[from..at], depth > 0);
        depth += turn;
        from = at + len;
    }
    add(&s[from..], depth > 0);
    out
}

fn words(r: Vec<Run>) -> String {
    r.into_iter().map(|x| x.0).collect()
}

/// Mise en forme simple des réponses : titres, listes, gras.
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = vec![];
    for l in text.lines() {
        let t = l.trim();
        let dash = |t: &str| ["- ", "* ", "• "].iter().find_map(|m| t.strip_prefix(m).map(|x| x.trim().to_string()));
        let b = if t.is_empty() || t.chars().all(|c| "-*_".contains(c)) {
            Block::Gap
        } else if t.starts_with('#') {
            Block::Head(words(runs(t.trim_start_matches('#').trim())))
        } else if let Some(i) = dash(t) {
            Block::Item(runs(&i))
        } else {
            Block::Text(runs(t))
        };
        if b != Block::Gap || out.last().is_some_and(|l| *l != Block::Gap) {
            out.push(b);
        }
    }
    out
}

/// Le texte sans aucun signe de mise en forme.
pub fn plain(text: &str) -> String {
    let lines = blocks(text).into_iter().map(|b| match b {
        Block::Head(t) => t,
        Block::Item(r) => format!("- {}", words(r)),
        Block::Text(r) => words(r),
        Block::Gap => String::new(),
    });
    lines.collect::<Vec<_>>().join("\n").trim().to_string()
}

/// Prix lisible : au centième, ou au millième s'il est petit.
pub fn money(v: f64) -> String {
    (if v >= 0.1 { format!("{v:.2} $") } else { format!("{v:.3} $") }).replace('.', ",")
}

/// Ouvre une page web dans le navigateur.
pub fn open_link(ui: &Ui, url: &str) {
    if url.starts_with("https://") || url.starts_with("http://") {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

fn link(ui: &mut Ui, text: &str, url: &str) {
    let r = ui.add(egui::Label::new(RichText::new(text).font(reg(12.0)).color(ACCENT_TEXT())).truncate().sense(egui::Sense::click()));
    if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(url).clicked() {
        open_link(ui, url);
    }
}

/// Texte d'une réponse, avec ses titres, ses listes et ses mots en gras.
fn show_text(ui: &mut Ui, text: &str) {
    let line = |ui: &mut Ui, runs: &[Run]| {
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = ui.available_width();
        for (t, strong) in runs {
            let font = if *strong { bold(14.0) } else { reg(14.0) };
            job.append(t, 0.0, egui::TextFormat { font_id: font, color: TEXT(), line_height: Some(20.0), ..Default::default() });
        }
        ui.add(egui::Label::new(job).selectable(true));
    };
    for b in blocks(text) {
        match b {
            Block::Gap => ui.add_space(4.0),
            Block::Head(t) => {
                ui.add_space(2.0);
                ui.add(egui::Label::new(RichText::new(t).font(bold(15.5)).color(ACCENT_TEXT())).wrap().selectable(true));
            }
            Block::Text(r) => line(ui, &r),
            Block::Item(r) => {
                ui.horizontal_top(|ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new("•").font(bold(14.0)).color(ACCENT_TEXT()));
                    ui.vertical(|ui| line(ui, &r));
                });
            }
        }
    }
}

/// Ce que l'on a cliqué sous le titre d'une réponse.
pub enum Click {
    Again,
    Remove,
    /// À dire dans la barre d'état.
    Said(String),
}

/// Une réponse entière. `ready` : elle peut être cherchée de nouveau ; `remove` : supprimée d'ici.
pub fn show(ui: &mut Ui, w: f32, a: &Answer, ready: bool, remove: bool) -> Option<Click> {
    let mut out = None;
    ui.add(egui::Label::new(RichText::new(&a.title).font(bold(17.0)).color(TEXT())).wrap());
    let price = a.cost.map(|c| tf!("  ·  environ {}", money(c))).unwrap_or_default();
    let who = if a.who.is_empty() { String::new() } else { tf!("  ·  demandé par {} (RT Link)", a.who) };
    small_label(ui, &format!("{}{price}{who}", a.by));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if btn(ui, Look::Neutral, &tf!("{G_COPY}  Copier"), vec2(0.0, 30.0), true).clicked() {
            let t = plain(&a.text);
            ui.output_mut(|o| o.copied_text = t);
            out = Some(Click::Said(t!("Réponse copiée").into()));
        }
        if btn(ui, Look::Neutral, &tf!("{G_SAVE}  Enregistrer"), vec2(0.0, 30.0), true).clicked() {
            let name: String = a.title.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) || c.is_control() { '_' } else { c }).take(80).collect();
            let a = a.clone();
            crate::pick::new("ai").add_filter(t!("Texte"), &["txt"]).set_file_name(format!("{name}.txt")).write(move |p| match write_text(p, &a) {
                Ok(()) => tf!("Enregistré : {}", p.display()),
                Err(e) => tf!("Enregistrement impossible : {e}"),
            });
        }
        if btn(ui, Look::Neutral, &tf!("{G_REFRESH}  Chercher de nouveau"), vec2(0.0, 30.0), ready).on_hover_text(t!("Nouvelle recherche, payante")).clicked() {
            out = Some(Click::Again);
        }
        if remove && btn(ui, Look::Ghost, G_TRASH, vec2(30.0, 30.0), true).on_hover_text(t!("Supprimer cette réponse")).clicked() {
            out = Some(Click::Remove);
        }
    });
    if a.cut {
        ui.label(RichText::new(t!("Réponse coupée avant la fin.")).font(bold(12.0)).color(WARN()));
    }
    ui.separator();
    egui::ScrollArea::vertical().id_salt(("ai_text", a.id)).auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(w - 16.0);
        ui.spacing_mut().item_spacing.y = 5.0;
        show_text(ui, &a.text);
        ui.add_space(10.0);
        if a.sources.is_empty() {
            ui.label(RichText::new(t!("Aucune source web citée : à vérifier avant l'antenne.")).font(bold(12.0)).color(WARN()));
        } else {
            heading(ui, t!("Sources"));
            for (n, u) in &a.sources {
                link(ui, n, u);
            }
        }
        if !a.queries.is_empty() {
            ui.add_space(6.0);
            heading(ui, t!("Recherches Google"));
            for q in &a.queries {
                link(ui, q, &format!("https://www.google.com/search?q={}", crate::cuert::url_encode(q)));
            }
        }
    });
    out
}

/// Une ligne de la liste des réponses. Vrai si cliquée.
pub fn row(ui: &mut Ui, w: f32, sel: bool, title: &str, sub: &str, fresh: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 42.0), egui::Sense::click());
    if sel || resp.hovered() {
        ui.painter().rect_filled(r, 7.0, if sel { SEL_ROW() } else { CARD() });
    }
    let text = r.shrink2(vec2(10.0, 4.0));
    let half = text.height() / 2.0;
    cell(ui.painter(), text.with_max_y(text.top() + half), title, if fresh { bold(12.5) } else { reg(12.5) }, if fresh { ACCENT_TEXT() } else { TEXT() }, egui::Align2::LEFT_CENTER);
    cell(ui.painter(), text.with_min_y(text.top() + half), sub, reg(10.5), MUTED(), egui::Align2::LEFT_CENTER);
    resp.on_hover_text(title).clicked()
}
