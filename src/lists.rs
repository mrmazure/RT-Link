//! Jingles, publicité, événements et flux externes.

use crate::i18n::tr;
use crate::app::{empty, App};
use crate::editor::target_note;
use crate::item;
use crate::kit::*;
use crate::library::Picks;
use crate::theme::*;
use crate::widgets::{col_widths, compact_menu, cut_tip, double_click, glyph, grid_row, header_row, menu_row, tinted, Cell, Icon, ROW_H};
use eframe::egui::{self, vec2, Color32, Ui};
use serde_json::Value;

#[derive(Default)]
pub struct Lists {
    jingles: Picks,
    jingle_find: String,
    jingle_group: String,
    streams: Picks,
    stream_find: String,
    event_find: String,
    ad_find: String,
    /// Colonne du tri et son sens ; aucune : l'ordre de RT One.
    jingle_sort: Option<(usize, bool)>,
    stream_sort: Option<(usize, bool)>,
}

/// Clic sur un titre de colonne : croissant, puis décroissant, puis l'ordre de RT One.
fn sort_click(sort: &mut Option<(usize, bool)>, col: Option<usize>) {
    if let Some(c) = col.filter(|c| *c > 0) {
        *sort = match *sort {
            Some((k, true)) if k == c => Some((c, false)),
            Some((k, false)) if k == c => None,
            _ => Some((c, true)),
        };
    }
}

const OFFLINE: &str = k!("Connectez-vous à RT One pour voir cette liste.");

impl App {
    pub fn jingles_view(&mut self, ui: &mut Ui) {
        let cat = self.cat.clone();
        let nsel = self.lists.jingles.ids.len();
        let (mut send, mut double) = (None, None);
        // Fiche à ouvrir, et à écouter aussitôt ou non.
        let mut sheet: Option<(u64, bool)> = None;
        ui.horizontal(|ui| {
            title(ui, t!("Jingles / Habillage"));
            small_label(ui, &tf!("{} fichiers", cat.jingles.len()));
            self.destination(ui);
        });
        ui.horizontal(|ui| {
            send = self.send_buttons(ui, nsel);
            if action(ui, Look::Ghost, G_HEADPHONES, t!("Pré-écouter"), nsel == 1 && self.connected) {
                sheet = self.lists.jingles.ids.first().map(|id| (*id, true));
            }
            if action(ui, Look::Ghost, G_PROPS, t!("Propriétés"), nsel == 1 && self.connected) {
                sheet = self.lists.jingles.ids.first().map(|id| (*id, false));
            }
            small_label(ui, &tf!("{nsel} sélectionné(s)"));
            right(ui, |ui| {
                let groups: Vec<String> = std::iter::once(String::new()).chain(dedup_ci(cat.jingles.iter().map(|j| j.group.clone()))).collect();
                combo_str(ui, "jf_grp", &mut self.lists.jingle_group, &groups, 160.0);
                field(ui, &mut self.lists.jingle_find, 220.0, t!("Rechercher..."), false);
            });
        });
        target_note(ui, t!("un jingle"), self.lib.target, self.lib.over, self.lib.bed);
        ui.add_space(6.0);
        if cat.jingles.is_empty() {
            return empty(ui, Icon::Cart, if self.connected { t!("Aucun fichier d'habillage dans RT One.") } else { tr(OFFLINE) });
        }
        let q = plain(self.lists.jingle_find.trim());
        let g = self.lists.jingle_group.to_lowercase();
        let mut rows: Vec<_> = cat
            .jingles
            .iter()
            .filter(|j| (g.is_empty() || j.group.to_lowercase() == g) && (q.is_empty() || [&j.title, &j.family, &j.group, &j.path].iter().any(|t| plain(t).contains(&q))))
            .collect();
        let len = |v: f64| (v * 1000.0) as i64;
        if let Some((c, up)) = self.lists.jingle_sort {
            match c {
                4 => rows.sort_by_key(|j| len(j.duration)),
                5 => rows.sort_by_key(|j| len(j.marks.intro_len())),
                6 => rows.sort_by_key(|j| len(j.marks.outro_len())),
                _ => rows.sort_by_cached_key(|j| plain([&j.title, &j.title, &j.family, &j.group, &j.title, &j.title, &j.title, &j.path][c.min(7)])),
            }
            if !up {
                rows.reverse();
            }
        }
        let ids: Vec<u64> = rows.iter().map(|j| j.id).collect();
        self.lists.jingles.keep(&ids);
        let free = !self.under_window(ui.ctx());
        self.lists.jingles.all_key(ui, &ids, free);
        let widths = col_widths(&[30.0, -1.5, 130.0, 130.0, 64.0, 56.0, 56.0, -1.0], ui.available_width() - 14.0);
        let col = header_row(ui, &["", t!("Titre"), t!("Famille"), t!("Groupe"), t!("^Durée"), t!("^Intro"), t!("^Outro"), t!("Fichier")], &widths, Some(self.lists.jingle_sort.unwrap_or((usize::MAX, true))));
        sort_click(&mut self.lists.jingle_sort, col);
        if rows.is_empty() {
            note(ui, t!("Aucun résultat."));
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().id_salt("jingle_grid").auto_shrink([false, false]).show_rows(ui, ROW_H, rows.len(), |ui, range| {
            for j in &rows[range] {
                let c = |col: Color32| if j.enabled { col } else { FAINT() };
                let cells = [
                    Cell::icon((glyph(Icon::Cart), c(K_JINGLE()))),
                    Cell::new(j.title.clone()).bold().fg(c(TEXT())),
                    Cell::new(j.family.clone()).fg(c(SOFT())),
                    Cell::new(j.group.clone()).fg(c(SOFT())),
                    Cell::num(dur(j.duration)).fg(c(TEXT())).center(),
                    Cell::badge(j.marks.intro_len(), INTRO()),
                    Cell::badge(j.marks.outro_len(), OUTRO()),
                    Cell::new(j.path.clone()).fg(c(MUTED())),
                ];
                let resp = grid_row(ui, &cells, &widths, self.lists.jingles.ids.contains(&j.id), ui.id().with(("jng", j.id)));
                if resp.clicked() {
                    self.lists.jingles.click(ui, j.id, &ids);
                }
                if double_click(ui, &resp) {
                    double = Some(j.id);
                }
                resp.context_menu(|ui| {
                    compact_menu(ui, 210.0);
                    self.lists.jingles.aim(j.id);
                    send = self.send_menu(ui, self.lists.jingles.ids.len()).or(send);
                    ui.separator();
                    if menu_row(ui, tinted(Icon::Headphones), t!("Pré-écouter"), self.connected) {
                        sheet = Some((j.id, true));
                        ui.close_menu();
                    }
                    if menu_row(ui, tinted(Icon::Props), t!("Propriétés / Points de mix"), self.connected) {
                        sheet = Some((j.id, false));
                        ui.close_menu();
                    }
                });
            }
        });
        let make = |ids: &[u64]| -> Vec<Value> { ids.iter().filter_map(|id| cat.jingles.iter().find(|j| j.id == *id)).map(item::jingle).collect() };
        if let Some(how) = send {
            self.send(make(&self.lists.jingles.ordered(&ids)), how);
        } else if let Some(id) = double {
            self.send(make(&[id]), self.double_send());
        }
        if let Some((id, play)) = sheet {
            self.open_sheet_in(true, id, play, ids);
        }
    }

    pub fn streams_view(&mut self, ui: &mut Ui) {
        let cat = self.cat.clone();
        let nsel = self.lists.streams.ids.len();
        let (mut send, mut double) = (None, None);
        ui.horizontal(|ui| {
            title(ui, t!("Stream externe"));
            small_label(ui, &tf!("{} flux", cat.ext_streams.len()));
            self.destination(ui);
        });
        ui.horizontal(|ui| {
            send = self.send_buttons(ui, nsel);
            small_label(ui, &tf!("{nsel} sélectionné(s)"));
            right(ui, |ui| field(ui, &mut self.lists.stream_find, 220.0, t!("Rechercher..."), false));
        });
        target_note(ui, t!("un flux"), self.lib.target, false, false);
        ui.add_space(6.0);
        if cat.ext_streams.is_empty() {
            return empty(ui, Icon::Stream, if self.connected { t!("Aucun flux externe dans RT One.") } else { tr(OFFLINE) });
        }
        let q = plain(self.lists.stream_find.trim());
        let mut rows: Vec<_> = cat.ext_streams.iter().filter(|s| q.is_empty() || [&s.name, &s.group, &s.url].iter().any(|t| plain(t).contains(&q))).collect();
        if let Some((c, up)) = self.lists.stream_sort {
            match c {
                3 => rows.sort_by_key(|s| s.max_min),
                _ => rows.sort_by_cached_key(|s| plain(&match c { 2 => s.group.clone(), 4 => s.stop_on.join(", "), 5 => s.url.clone(), _ => s.name.clone() })),
            }
            if !up {
                rows.reverse();
            }
        }
        let ids: Vec<u64> = rows.iter().map(|s| s.id).collect();
        self.lists.streams.keep(&ids);
        let free = !self.under_window(ui.ctx());
        self.lists.streams.all_key(ui, &ids, free);
        let widths = col_widths(&[30.0, -1.0, 130.0, 70.0, -0.8, -1.2], ui.available_width() - 14.0);
        let col = header_row(ui, &["", t!("Nom"), t!("Groupe"), t!("^Durée"), t!("Arrêt sur le titre"), t!("Adresse")], &widths, Some(self.lists.stream_sort.unwrap_or((usize::MAX, true))));
        sort_click(&mut self.lists.stream_sort, col);
        if rows.is_empty() {
            note(ui, t!("Aucun résultat."));
        }
        egui::ScrollArea::vertical().id_salt("stream_grid").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for s in rows {
                let cells = [
                    Cell::icon(tinted(Icon::Stream)),
                    Cell::new(if s.name.trim().is_empty() { t!("(sans nom)") } else { &s.name }).bold(),
                    Cell::new(s.group.clone()),
                    Cell::num(if s.max_min == 0 { t!("LIVE").into() } else { dur(s.max_min as f64 * 60.0) }).fg(TEXT()).center(),
                    Cell::new(s.stop_on.join(", ")),
                    Cell::new(s.url.clone()).fg(MUTED()),
                ];
                let resp = grid_row(ui, &cells, &widths, self.lists.streams.ids.contains(&s.id), ui.id().with(("stream", s.id)));
                if resp.clicked() {
                    self.lists.streams.click(ui, s.id, &ids);
                }
                if double_click(ui, &resp) {
                    double = Some(s.id);
                }
                resp.context_menu(|ui| {
                    compact_menu(ui, 210.0);
                    self.lists.streams.aim(s.id);
                    send = self.send_menu(ui, self.lists.streams.ids.len()).or(send);
                });
            }
        });
        let make = |ids: &[u64]| -> Vec<Value> { ids.iter().filter_map(|id| cat.ext_streams.iter().find(|s| s.id == *id)).map(item::stream).collect() };
        if let Some(how) = send {
            self.send(make(&self.lists.streams.ordered(&ids)), how);
        } else if let Some(id) = double {
            self.send(make(&[id]), self.double_send());
        }
    }

    pub fn ads_view(&mut self, ui: &mut Ui) {
        let cat = self.cat.clone();
        ui.horizontal(|ui| {
            title(ui, t!("Publicité"));
            small_label(ui, &tf!("{} séquence(s)", cat.sequences.len()));
            right(ui, |ui| field(ui, &mut self.lists.ad_find, 220.0, t!("Rechercher..."), false));
        });
        note(ui, t!("Consultation seule : les séquences se règlent dans RT One. Durée et spots sont ceux d'aujourd'hui."));
        ui.add_space(6.0);
        if cat.sequences.is_empty() {
            return empty(ui, Icon::Spot, if self.connected { t!("Aucune séquence publicitaire dans RT One.") } else { tr(OFFLINE) });
        }
        let widths = col_widths(&[34.0, 80.0, -1.1, -1.0, -0.9, 84.0, 84.0, 64.0, 58.0, 110.0], ui.available_width() - 14.0);
        header_row(ui, &["", t!("Horaire"), t!("Titre"), t!("Commentaire"), t!("Semaine"), t!("^Début"), t!("^Fin"), t!("^Durée"), t!("^Spots"), t!("État")], &widths, None);
        let q = plain(self.lists.ad_find.trim());
        let rows: Vec<_> = cat.sequences.iter().filter(|s| q.is_empty() || plain(&format!("{} {}", s.title, s.comment)).contains(&q) || s.content.iter().any(|(who, title, ..)| plain(&format!("{who} {title}")).contains(&q))).collect();
        if rows.is_empty() {
            note(ui, t!("Aucun résultat."));
        }
        egui::ScrollArea::vertical().id_salt("seqs").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            for s in rows {
                let c = |c: Color32| if s.enabled { c } else { FAINT() };
                let cells = [
                    Cell::icon((glyph(Icon::Spot), c(WARN()))),
                    Cell::num(fmt_hms(s.time as i64)).fg(c(TEXT())),
                    Cell::new(s.title.clone()).bold().fg(c(TEXT())),
                    Cell::new(s.comment.clone()).fg(c(MUTED())),
                    Cell::new(days_label(&s.days)).fg(c(SOFT())),
                    Cell::num(fmt_date(&s.start_date)).fg(c(MUTED())).center(),
                    Cell::num(fmt_date(&s.end_date)).fg(c(MUTED())).center(),
                    Cell::num(dur(s.duration)).fg(c(TEXT())).center(),
                    Cell::num(s.spots.to_string()).fg(c(ACCENT_TEXT())).center(),
                    Cell::new(if !s.enabled { t!("Désactivée") } else if s.forced { t!("Forcée") } else { t!("Active") }).fg(c(OK())),
                ];
                let resp = grid_row(ui, &cells, &widths, false, ui.id().with(("seq", s.id)));
                if !s.content.is_empty() {
                    resp.on_hover_ui_at_pointer(|ui| {
                        for (who, title, secs, _) in s.content.iter().take(30) {
                            ui.label(format!("{}  ·  {}", dur(*secs), [who.as_str(), title.as_str()].into_iter().filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join(" - ")));
                        }
                    });
                }
            }
        });
    }

    pub fn events_view(&mut self, ui: &mut Ui) {
        let cat = self.cat.clone();
        ui.horizontal(|ui| {
            title(ui, t!("Événements à horaire précis"));
            small_label(ui, &tf!("{} événement(s)", cat.events.len()));
            right(ui, |ui| field(ui, &mut self.lists.event_find, 220.0, t!("Rechercher..."), false));
        });
        note(ui, t!("Consultation seule : les événements se règlent dans RT One."));
        ui.add_space(6.0);
        if cat.events.is_empty() {
            return empty(ui, Icon::Event, if self.connected { t!("Aucun événement dans RT One.") } else { tr(OFFLINE) });
        }
        let widths = col_widths(&[34.0, 80.0, -1.1, -1.0, -1.3, -0.9, 190.0], ui.available_width() - 14.0);
        header_row(ui, &["", t!("Horaire"), t!("Titre"), t!("Commentaire"), t!("Action"), t!("Jours / Période"), t!("Mode")], &widths, None);
        let q = plain(self.lists.event_find.trim());
        let found = |t: &str| plain(t).contains(&q);
        let mut evs: Vec<_> = cat.events.iter().filter(|e| found(&format!("{} - {}", e.name, e.comment)) || found(&fmt_at(e.hourly, e.time)) || found(&e.action)).collect();
        if evs.is_empty() {
            note(ui, t!("Aucun résultat."));
        }
        // Ceux de chaque heure ensemble, à leur minute : l'heure qu'ils gardent en plus ne compte pas.
        evs.sort_by_key(|e| (!e.hourly, if e.hourly { e.time % 3600 } else { e.time }));
        egui::ScrollArea::vertical().id_salt("evs").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            for e in evs {
                let c = |c: Color32| if e.enabled { c } else { FAINT() };
                let days = days_label(&e.days);
                let period = match (e.date_from.trim(), e.date_to.trim()) {
                    ("", "") => days,
                    (f, "") => tf!("Le {}", fmt_date(f)),
                    (f, NO_END) => tf!("{} · dès {}", days, fmt_date(f)),
                    ("", t) => tf!("{days} · jusqu'au {}", fmt_date(t)),
                    (f, t) => format!("{days} · {} → {}", fmt_date(f), fmt_date(t)),
                };
                let cells = [
                    Cell::icon((glyph(Icon::Event), c(K_EVENT()))),
                    Cell::num(fmt_at(e.hourly, e.time)).fg(c(TEXT())),
                    Cell::new(e.name.clone()).bold().fg(c(TEXT())),
                    Cell::new(e.comment.clone()).fg(c(MUTED())),
                    Cell::new(e.action.clone()).fg(c(SOFT())),
                    Cell::new(period).fg(c(SOFT())),
                    Cell::new(e.mode.clone()).fg(c(MUTED())),
                ];
                let resp = grid_row(ui, &cells, &widths, false, ui.id().with(("ev", e.id)));
                cut_tip(ui, &resp, &cells, &widths);
            }
        });
    }
}
