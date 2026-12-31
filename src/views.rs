//! Le dessin de la fenêtre principale, sur le modèle de RT One mais avec de grandes touches.

use crate::app::{App, Confirm, ContactDraft, View};
use crate::cfg_view::CfgPage;
use crate::config::{Contact, Record};
use crate::i18n::{show, tr};
use crate::model::{clean_number, hms, number_has, pretty, same_number, tag_name, LineState, PhoneLine, QUICK_TAGS};
use crate::sip::Reg;
use crate::theme::*;
use chrono::{Datelike, Local};
use egui::{pos2, vec2, Align2, Color32, Context, Frame, Margin, Rect, RichText, ScrollArea, Sense, Stroke, Ui};

fn bar_frame() -> Frame {
    Frame::none().fill(PANEL()).inner_margin(Margin::symmetric(16.0, 0.0))
}

pub fn app_logo(ui: &mut Ui, size: f32) {
    let ctx = ui.ctx().clone();
    let id = egui::Id::new("rt_voip_logo");
    // L'image se charge hors de `data_mut` : les deux prennent le même verrou.
    let cached = ctx.data(|d| d.get_temp::<Option<egui::TextureHandle>>(id));
    let tex = cached.unwrap_or_else(|| {
        let loaded = eframe::icon_data::from_png_bytes(include_bytes!("../assets/logo_top.png")).ok().map(|i| {
            let img = egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
            ctx.load_texture("rt_voip_logo", img, egui::TextureOptions::LINEAR)
        });
        ctx.data_mut(|d| d.insert_temp(id, loaded.clone()));
        loaded
    });
    if let Some(tex) = tex {
        let round = egui::Rounding::same(size * (109.0 / 474.0));
        let r = ui.add(egui::Image::new(&tex).fit_to_exact_size(vec2(size, size)).rounding(round)).rect;
        ui.painter().rect_stroke(r.shrink(0.5), round, Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 110)));
    }
}

pub fn state_color(s: LineState) -> Color32 {
    match s {
        LineState::Idle => FAINT(),
        LineState::Ringing | LineState::Hold => CAUTION(),
        LineState::Dialing => K_SONG(),
        LineState::OffAir => ACCENT_TEXT(),
        LineState::OnAir => REC_HOVER(),
    }
}

pub fn reg_color(r: Reg) -> Color32 {
    match r {
        Reg::Ok => OK(),
        Reg::Trying => CAUTION(),
        Reg::Error => BAD(),
        Reg::Off => FAINT(),
    }
}

fn long_date() -> String {
    const D: [&str; 7] = [k!("Lundi"), k!("Mardi"), k!("Mercredi"), k!("Jeudi"), k!("Vendredi"), k!("Samedi"), k!("Dimanche")];
    const M: [&str; 12] = [k!("janvier"), k!("février"), k!("mars"), k!("avril"), k!("mai"), k!("juin"), k!("juillet"), k!("août"), k!("septembre"), k!("octobre"), k!("novembre"), k!("décembre")];
    let n = Local::now();
    let (jour, d, mois, y) = (tr(D[n.weekday().num_days_from_monday() as usize]), n.day(), tr(M[n.month0() as usize]), n.year());
    tf!("{jour} {d} {mois} {y}")
}

/// Dessine dans un cadre déjà réservé, sans déplacer la suite.
fn inside(ui: &mut Ui, id: impl std::hash::Hash, r: Rect, add: impl FnOnce(&mut Ui)) {
    add(&mut ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(r).layout(egui::Layout::top_down(egui::Align::Min))));
}

type Text = std::sync::Arc<egui::Galley>;

/// Toute la fiche d'un appel, renvoyée à la ligne dans la largeur `w` : les textes, l'étiquette, la hauteur.
fn card_text(ui: &Ui, l: &PhoneLine, w: f32) -> (Vec<(f32, Text)>, Option<(f32, Text, Color32)>, f32) {
    let p = ui.painter();
    let who = &l.caller;
    let title = p.layout(who.title(), bold(16.0), TEXT(), w);
    let mut y = title.size().y + 3.0;
    let mut out = vec![(0.0, title)];
    let tag = (!who.tag.is_empty()).then(|| {
        let c = if who.tag == QUICK_TAGS[0] { OK() } else { ACCENT_TEXT() };
        (y, p.layout_no_wrap(tag_name(&who.tag).into(), bold(10.5), c), c)
    });
    // Le titre porte déjà le numéro quand le nom manque, et la ville quand le nom est là.
    let sub = match (who.name.trim().is_empty(), who.number.is_empty()) {
        (true, _) => who.city.trim().to_string(),
        (false, true) => t!("Numéro masqué").into(),
        (false, false) => pretty(&who.number),
    };
    let room = w - tag.as_ref().map_or(0.0, |t| t.1.size().x + 24.0);
    let mut high = tag.as_ref().map_or(0.0, |t| t.1.size().y + 4.0);
    if !sub.is_empty() {
        let g = p.layout(sub, reg(12.5), MUTED(), room);
        high = high.max(g.size().y);
        out.push((y, g));
    }
    if high > 0.0 {
        y += high + 4.0;
    }
    for (name, value, rows) in [(t!("Sujet"), who.topic.trim(), usize::MAX), (t!("Notes"), who.notes.trim(), 6)] {
        if value.is_empty() {
            continue;
        }
        let mut job = egui::text::LayoutJob::default();
        job.append(&format!("{name}  "), 0.0, egui::TextFormat::simple(reg(12.5), MUTED()));
        job.append(value, 0.0, egui::TextFormat::simple(reg(12.5), if rows > 6 { TEXT() } else { SOFT() }));
        (job.wrap.max_width, job.wrap.max_rows) = (w, rows);
        let g = p.layout_job(job);
        let h = g.size().y;
        out.push((y, g));
        y += h + 3.0;
    }
    (out, tag, y)
}

/// La hauteur qu'il faut à une ligne pour montrer toute sa fiche.
fn card_height(ui: &Ui, l: &PhoneLine, w: f32) -> f32 {
    if l.state == LineState::Idle {
        return 124.0;
    }
    // Marges, en-tête, vu-mètre et boutons autour du texte.
    (24.0 + 36.0 + card_text(ui, l, w - 24.0).2 + 18.0 + 52.0).ceil()
}

/// Partage `room` entre les rangées : aucune sous son besoin, les autres à égalité, 260 au plus.
fn share(need: &[f32], room: f32) -> Vec<f32> {
    let (mut low, mut high) = (0.0f32, 260.0f32);
    for _ in 0..20 {
        let level = (low + high) / 2.0;
        if need.iter().map(|n| n.max(level)).sum::<f32>() <= room {
            low = level;
        } else {
            high = level;
        }
    }
    need.iter().map(|n| n.max(low).floor()).collect()
}

/// Étiquette arrondie, posée à la suite.
fn pill(ui: &mut Ui, s: &str, c: Color32) {
    let g = ui.painter().layout_no_wrap(s.into(), bold(10.5), c);
    let (r, _) = ui.allocate_exact_size(g.size() + vec2(16.0, 6.0), Sense::hover());
    ui.painter().rect(r, 10.0, c.gamma_multiply(0.14), Stroke::new(1.0_f32, c.gamma_multiply(0.6)));
    ui.painter().galley(r.center() - g.size() / 2.0, g, c);
}

impl App {
    pub fn draw(&mut self, ctx: &Context) {
        self.top_bar(ctx);
        self.status_bar(ctx);
        self.nav(ctx);
        self.band(ctx);
        let frame = Frame::none().fill(BG()).inner_margin(Margin { left: 12.0, right: 16.0, top: 12.0, bottom: 12.0 });
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| match self.view {
            View::Standard => self.standard(ui),
            View::Dial => self.dial_view(ui),
            View::Contacts => self.contacts_view(ui),
            View::Journal => self.journal_view(ui),
            View::Config => self.config_view(ui),
        });
        if !self.ringing().is_empty() && self.cfg.flash_border_on_ring {
            let k = 0.5 + 0.5 * (self.start.elapsed().as_secs_f32() * 6.5).sin();
            let c = CAUTION().gamma_multiply(0.25 + 0.75 * k);
            ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, "ring".into())).rect_stroke(ctx.screen_rect().shrink(3.0), 4.0, Stroke::new(6.0_f32, c));
        }
        self.confirm_box(ctx);
        self.update_box(ctx);
    }

    /// Une question attend sa réponse : le clavier est pour elle.
    fn asking(&self) -> bool {
        self.confirm.is_some() || (self.update_notice.is_some() && !self.busy())
    }

    fn top_bar(&mut self, ctx: &Context) {
        egui::TopBottomPanel::top("top").exact_height(56.0).show_separator_line(false).frame(bar_frame()).show(ctx, |ui| {
            let full = ui.max_rect();
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                app_logo(ui, 36.0);
                ui.add_space(4.0);
                ui.label(RichText::new("RT").font(bold(14.5)).color(TEXT()));
                ui.label(RichText::new("Voip").font(reg(14.5)).color(ACCENT_TEXT()));
                ui.add_space(18.0);
                let accounts: Vec<_> = self.cfg.accounts.iter().filter(|a| a.usable()).map(|a| (a.id, a.label())).collect();
                if accounts.is_empty() {
                    ui.label(RichText::new(t!("Aucun compte VoIP actif")).font(reg(12.0)).color(CAUTION()));
                }
                for (id, name) in accounts {
                    let (r, why) = self.reg(id);
                    let g = ui.painter().layout_no_wrap(name, reg(12.0), SOFT());
                    let (b, resp) = ui.allocate_exact_size(vec2(g.size().x + 34.0, 34.0), Sense::click());
                    ui.painter().rect_filled(b, 7.0, if resp.hovered() { RAISED() } else { CARD() });
                    ui.painter().circle_filled(pos2(b.left() + 14.0, b.center().y), 4.5, reg_color(r));
                    ui.painter().galley(pos2(b.left() + 24.0, b.center().y - g.size().y / 2.0), g, SOFT());
                    if resp.on_hover_text(why).clicked() {
                        (self.view, self.page, self.account_open) = (View::Config, CfgPage::Accounts, Some(id));
                    }
                }
                right(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if icon_btn(ui, Look::Neutral, G_GEAR, t!("Configuration")) {
                        self.view = View::Config;
                    }
                    let on = self.cfg.audio.ringtone_enabled;
                    let (look, g, tip) = if on { (Look::Neutral, G_BELL, t!("Couper la sonnerie")) } else { (Look::Danger, G_BELL_OFF, t!("Sonnerie coupée : la remettre")) };
                    if icon_btn(ui, look, g, tip) {
                        self.toggle_ring();
                    }
                });
            });
            ui.painter().line_segment([pos2(0.0, full.bottom()), pos2(full.right() + 16.0, full.bottom())], Stroke::new(1.0_f32, LINE()));
        });
    }

    fn status_bar(&mut self, ctx: &Context) {
        egui::TopBottomPanel::bottom("status").exact_height(30.0).show_separator_line(false).frame(bar_frame()).show(ctx, |ui| {
            right(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let n = |s| self.lines.iter().filter(|l| l.state == s).count();
                let errors = lock_errors(self);
                let total = self.cfg.accounts.iter().filter(|a| a.usable()).count();
                let up = self.cfg.accounts.iter().filter(|a| a.usable() && self.reg(a.id).0 == Reg::Ok).count();
                let free = n(LineState::Idle);
                let unsaved = self.dirty() && self.view != View::Config;
                let mut open = None;
                for (page, label, value, c, tip) in [
                    (Some(CfgPage::Audio), t!("Audio"), if errors.is_empty() { "OK".to_string() } else { t!("à vérifier").into() }, if errors.is_empty() { OK() } else { BAD() }, errors.join("\n")),
                    (Some(CfgPage::Accounts), t!("Comptes"), format!("{up}/{total}"), if up < total { BAD() } else if up > 0 { OK() } else { SOFT() }, String::new()),
                    (None, t!("Lignes libres"), format!("{free}/{}", self.lines.len()), if free == 0 { CAUTION() } else { SOFT() }, String::new()),
                    (Some(self.page), t!("Réglages"), t!("non sauvés").into(), WARN(), t!("Des réglages modifiés dans la Configuration s'entendent déjà, mais ne sont pas sauvés.").into()),
                ].into_iter().take(if unsaved { 4 } else { 3 }) {
                    let v = ui.add(egui::Label::new(RichText::new(value).font(mono(11.0)).color(c)).sense(if page.is_some() { Sense::click() } else { Sense::hover() }));
                    if v.clicked() {
                        open = page;
                    }
                    if !tip.is_empty() {
                        v.on_hover_text(tip);
                    }
                    ui.label(RichText::new(label).font(reg(11.0)).color(MUTED()));
                    ui.add_space(10.0);
                }
                if let Some(p) = open {
                    (self.view, self.page) = (View::Config, p);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let c = if self.status_bad { BAD() } else { SOFT() };
                    ui.add(egui::Label::new(RichText::new(&self.status).font(reg(11.5)).color(c)).truncate()).on_hover_text(&self.status);
                });
            });
        });
    }

    // ------------------------------------------------------------ bandeau d'antenne
    fn band(&mut self, ctx: &Context) {
        let frame = Frame::none().fill(BG()).inner_margin(Margin { left: 12.0, right: 16.0, top: 12.0, bottom: 0.0 });
        egui::TopBottomPanel::top("band").exact_height(144.0).show_separator_line(false).frame(frame).show(ctx, |ui| {
            let full = ui.max_rect();
            let p = ui.painter().clone();
            let wide = full.width() >= 1100.0;
            let mut right = full.right();
            let mut column = |w: f32| {
                let r = Rect::from_min_max(pos2(right - w, full.top()), pos2(right, full.bottom()));
                right -= w + 8.0;
                r
            };
            let c = column(if wide { 200.0 } else { 172.0 });
            p.rect_filled(c, 10.0, PANEL());
            let line = |a: f32, b: f32| Rect::from_x_y_ranges(c.x_range(), (c.top() + a)..=(c.top() + b));
            center(&p, line(12.0, 30.0), if self.cfg.station.trim().is_empty() { "RT Voip" } else { self.cfg.station.trim() }, bold(12.5), TEXT());
            p.text(pos2(c.center().x, c.top() + 66.0), Align2::CENTER_CENTER, Local::now().format("%H:%M:%S").to_string(), mono(if wide { 32.0 } else { 27.0 }), TEXT());
            // La date la plus longue, en espagnol, s'écrit plus petit plutôt que coupée.
            let date = long_date();
            let wide_date = p.layout_no_wrap(date.clone(), reg(11.0), MUTED()).size().x;
            center(&p, line(98.0, 116.0), &date, reg((11.0 * (c.width() - 20.0) / wide_date).min(11.0)), MUTED());

            let v = column(if wide { 320.0 } else { 250.0 });
            p.rect_filled(v, 10.0, PANEL());
            let half = v.height() / 2.0;
            let second = if self.cfg.audio.off_air_enabled { (t!("Sortie hors antenne"), &self.vus.off_air) } else { (t!("Retour antenne (N-1)"), &self.vus.on_air_in) };
            for (k, (name, vu)) in [(t!("Sortie antenne"), &self.vus.on_air), second].into_iter().enumerate() {
                let r = Rect::from_min_size(v.min + vec2(0.0, half * k as f32), vec2(v.width(), half));
                meter(&p, r.shrink2(vec2(12.0, 5.0)), name, vu);
            }

            let on: Vec<usize> = (0..self.lines.len()).filter(|i| self.lines[*i].state == LineState::OnAir).collect();
            let holds = self.lines.iter().filter(|l| l.state == LineState::Hold).count();
            let w = column(if wide { 112.0 } else { 88.0 });
            p.rect_filled(w, 10.0, PANEL());
            center(&p, Rect::from_min_size(w.min + vec2(0.0, 9.0), vec2(w.width(), 16.0)), t!("En attente"), reg(11.0), MUTED());
            p.text(w.center() + vec2(0.0, 8.0), Align2::CENTER_CENTER, holds.to_string(), mono(40.0), if holds > 0 { CAUTION() } else { FAINT() });

            let r = Rect::from_min_max(full.min, pos2(right, full.bottom()));
            let calls = self.ringing();
            if let Some(i) = calls.first().copied() {
                return self.ring_band(ui, r, i, calls.len(), &on);
            }
            p.rect_filled(r, 10.0, PANEL());
            let at = |a: f32, b: f32| Rect::from_x_y_ranges((r.left() + 128.0)..=(r.right() - 8.0), (r.top() + a)..=(r.top() + b));
            let tile = Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(108.0, 108.0));
            p.rect_filled(tile, 8.0, if on.is_empty() { CARD() } else { REC() });
            icon(&p, tile.center(), G_BROADCAST, 46.0, if on.is_empty() { FAINT() } else { Color32::WHITE });
            if on.is_empty() {
                left(&p, at(16.0, 36.0), t!("Personne à l'antenne"), bold(11.5), MUTED());
                let msg = if holds > 0 { t!("Un auditeur attend : touchez ANTENNE sur sa ligne") } else { t!("Prêt") };
                left(&p, at(40.0, 72.0), msg, bold(17.0), FAINT());
                return;
            }
            let now = on.iter().map(|i| self.lines[*i].state_sec()).max().unwrap_or(0);
            left(&p, at(12.0, 32.0), &tf!("{G_BROADCAST}  À l'antenne depuis {}", hms(now)), bold(11.5), REC_HOVER());
            let names: Vec<String> = on.iter().map(|i| self.lines[*i].caller.title()).collect();
            left(&p, at(34.0, 68.0), &names.join("  +  "), bold(20.0), TEXT());
            let l = &self.lines[on[0]];
            let sub = if on.len() > 1 { tf!("{} auditeurs ensemble", on.len()) } else { l.caller.topic.clone() };
            left(&p, at(70.0, 90.0), &sub, reg(13.0), SOFT());
            let b = at(98.0, 114.0);
            for (k, i) in on.iter().enumerate() {
                let w = (b.width() - 12.0) / on.len() as f32;
                bar(&p, Rect::from_min_size(pos2(b.left() + 6.0 + w * k as f32, b.top()), vec2(w - 6.0, 10.0)), &self.vus.lines[*i]);
            }
        });
    }

    /// Le bandeau devient l'appel qui sonne, avec ses réponses.
    fn ring_band(&mut self, ui: &mut Ui, r: Rect, i: usize, count: usize, on: &[usize]) {
        let k = 0.5 + 0.5 * (self.start.elapsed().as_secs_f32() * 6.5).sin();
        let p = ui.painter().clone();
        p.rect(r.shrink(1.0), 10.0, blend(PANEL(), CAUTION(), 0.12 + 0.22 * k), Stroke::new(2.0_f32, CAUTION()));
        // L'auditeur à l'antenne reste affiché, sur une ligne, avec son temps.
        let up = if on.is_empty() { 0.0 } else { 24.0 };
        if let Some(first) = on.first() {
            let z = r.shrink(1.0).with_max_y(r.top() + 26.0);
            p.rect_filled(z, egui::Rounding { nw: 10.0, ne: 10.0, sw: 0.0, se: 0.0 }, REC());
            let now = on.iter().map(|i| self.lines[*i].state_sec()).max().unwrap_or(0);
            let names: Vec<String> = on.iter().map(|i| self.lines[*i].caller.title()).collect();
            let topic = if on.len() > 1 { "" } else { self.lines[*first].caller.topic.trim() };
            let text = [tf!("{G_BROADCAST}  À l'antenne depuis {}", hms(now)), names.join("  +  "), topic.into()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("   ·   ");
            left(&p, z.with_min_x(z.left() + 6.0), &text, bold(12.0), Color32::WHITE);
        }
        icon(&p, pos2(r.left() + 40.0, r.top() + 36.0 + up * 0.55), G_PHONE_IN, if on.is_empty() { 34.0 } else { 28.0 }, CAUTION());
        let l = &self.lines[i];
        let at = |a: f32, b: f32| Rect::from_x_y_ranges((r.left() + 70.0)..=(r.right() - 10.0), (r.top() + a)..=(r.top() + b));
        let more = if count > 1 { tf!("   (+ {} en plus)", count - 1) } else { String::new() };
        left(&p, at(8.0 + up * 0.9, 26.0 + up * 0.8), &tf!("Appel entrant, ligne {}{}{more}", i + 1, self.via(i)), bold(12.0), CAUTION());
        let number = if l.caller.name.is_empty() { String::new() } else { format!("     {}", pretty(&l.caller.number)) };
        left(&p, at(28.0 + up * 0.7, 58.0 + up * 0.5), &format!("{}{number}", l.caller.title()), bold(18.0 - up / 12.0), TEXT());
        let b = Rect::from_min_max(pos2(r.left() + 12.0, r.bottom() - 64.0 + up / 2.0), r.max - vec2(12.0, 12.0 - up / 6.0));
        inside(ui, "repondre", b, |ui| self.answer_row(ui, i, b.size()));
    }

    /// Où envoyer un auditeur qui est dans l'état `from`.
    pub fn moves(&self, from: LineState) -> Vec<(Look, &'static str, &'static str, LineState)> {
        let mut v = vec![(Look::Primary, G_HEADPHONES, t!("Hors antenne"), LineState::OffAir), (Look::Caution, G_PAUSE, t!("Attente"), LineState::Hold), (Look::Danger, G_BROADCAST, t!("ANTENNE"), LineState::OnAir)];
        v.retain(|x| x.3 != from && (x.3 != LineState::OffAir || self.cfg.audio.off_air_enabled));
        v
    }

    /// Un auditeur qui sonne est d'abord décroché.
    pub fn send_to(&mut self, i: usize, to: LineState) {
        match to {
            LineState::OffAir => self.off_air(i),
            LineState::Hold => self.hold(i),
            LineState::OnAir => self.on_air(i),
            _ => self.hangup(i),
        }
    }

    pub fn answer_row(&mut self, ui: &mut Ui, i: usize, size: egui::Vec2) {
        let mut v = self.moves(LineState::Ringing);
        let gap = 8.0;
        // Case étroite : « Refuser » devient une icône, pour que les autres mots restent lisibles.
        let (n, narrow) = (v.len() as f32, size.x / (v.len() as f32 + 1.0) < 130.0);
        v.push((Look::Neutral, G_PHONE_DOWN, t!("Refuser"), LineState::Idle));
        let w = if narrow { (size.x - 52.0 - gap * n) / n } else { (size.x - gap * n) / (n + 1.0) };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (look, g, label, to) in v {
                let hit = if to == LineState::Idle && narrow { face(ui, look, g, "", vec2(52.0, size.y), 13.5, true).on_hover_text(label).clicked() } else { big(ui, look, g, label, vec2(w, size.y), true) };
                if hit {
                    self.send_to(i, to);
                }
            }
        });
    }

    /// Le compte d'un appel, quand il y en a plusieurs.
    pub fn via(&self, i: usize) -> String {
        if self.is_test(i) {
            return t!("  ·  essai").into();
        }
        if self.cfg.accounts.iter().filter(|a| a.usable()).count() < 2 {
            return String::new();
        }
        self.cfg.account(self.lines[i].account).map_or_else(String::new, |a| format!("  ·  {}", a.label()))
    }

    // ------------------------------------------------------------ navigation
    fn nav(&mut self, ctx: &Context) {
        egui::SidePanel::left("nav")
            .exact_width(if ctx.screen_rect().width() >= 1200.0 { 184.0 } else { 72.0 })
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::none().fill(PANEL()).inner_margin(Margin::symmetric(8.0, 12.0)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let ring = self.ringing().len();
                let on = self.lines.iter().filter(|l| l.state == LineState::OnAir).count();
                let live = if ring > 0 { Some((ring, CAUTION())) } else { (on > 0).then_some((on, REC())) };
                for (v, label, g, badge) in [
                    (View::Standard, t!("Standard"), G_HEADPHONES, live),
                    (View::Dial, t!("Clavier"), G_KEYPAD, None),
                    (View::Contacts, t!("Annuaire"), G_BOOK, None),
                    (View::Journal, t!("Journal"), G_HISTORY, (self.missed > 0).then_some((self.missed, REC()))),
                    (View::Config, t!("Configuration"), G_GEAR, self.dirty().then_some((0, WARN()))),
                ] {
                    if v == View::Config {
                        ui.add_space(4.0);
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                        ui.painter().rect_filled(r, 0.0, LINE());
                        ui.add_space(4.0);
                    }
                    if nav_row(ui, g, label, self.view == v, badge, 52.0) {
                        self.view = v;
                        if v == View::Journal {
                            self.missed = 0;
                        }
                    }
                }
            });
    }

    // ------------------------------------------------------------ standard
    fn standard(&mut self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        let side = (area.width() * 0.31).clamp(300.0, 400.0);
        let grid = area.with_max_x(area.right() - side - 12.0);
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("grid").max_rect(grid), |ui| {
            let n = self.lines.len();
            let cols = if grid.width() < 520.0 || n == 1 { 1 } else { 2 };
            let rows = n.div_ceil(cols);
            let gap = 10.0;
            let w = ((grid.width() - gap * (cols as f32 - 1.0)) / cols as f32).floor();
            // Chaque rangée a la hauteur de sa fiche la plus remplie ; la place qui reste va aux plus petites.
            let need: Vec<f32> = self.lines.chunks(cols).map(|c| c.iter().map(|l| card_height(ui, l, w)).fold(0.0, f32::max)).collect();
            let highs = share(&need, grid.height() - gap * (rows as f32 - 1.0));
            ScrollArea::vertical().id_salt("lines").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(gap, gap);
                for r in 0..rows {
                    ui.horizontal(|ui| {
                        for i in (r * cols)..((r + 1) * cols).min(n) {
                            self.line_card(ui, i, vec2(w, highs[r]));
                        }
                    });
                }
            });
        });
        let r = area.with_min_x(area.right() - side);
        ui.painter().rect_filled(r, 10.0, PANEL());
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("side").max_rect(r.shrink(14.0)), |ui| self.sheet(ui));
    }

    fn line_card(&mut self, ui: &mut Ui, i: usize, size: egui::Vec2) {
        let (r, resp) = ui.allocate_exact_size(size, Sense::click());
        if resp.clicked() {
            self.selected = i;
        }
        let l = self.lines[i].clone();
        let c = state_color(l.state);
        let p = ui.painter().clone();
        let k = 0.5 + 0.5 * (self.start.elapsed().as_secs_f32() * 6.5).sin();
        let fill = match l.state {
            LineState::Ringing => blend(PANEL(), CAUTION(), 0.08 + 0.16 * k),
            LineState::OnAir => blend(PANEL(), REC(), 0.22),
            _ if resp.hovered() && self.selected != i => blend(PANEL(), CARD(), 0.6),
            _ => PANEL(),
        };
        p.rect_filled(r, 10.0, fill);
        if self.selected == i {
            p.rect_stroke(r.shrink(0.75), 10.0, Stroke::new(1.5_f32, ACCENT_TEXT()));
        } else if l.state != LineState::Idle {
            p.rect_stroke(r.shrink(0.5), 10.0, Stroke::new(1.0_f32, c.gamma_multiply(0.7)));
        }
        let q = r.shrink(12.0);
        let num = Rect::from_min_size(q.min, vec2(34.0, 30.0));
        p.rect_filled(num, 7.0, if l.state == LineState::Idle { RAISED() } else if l.state == LineState::OffAir { ACCENT() } else { c });
        let ink = match l.state {
            LineState::Idle => SOFT(),
            LineState::OnAir | LineState::OffAir => Color32::WHITE,
            _ => INK(),
        };
        center(&p, num, &(i + 1).to_string(), bold(14.0), ink);
        let row = Rect::from_min_max(pos2(num.right() + 4.0, q.top()), pos2(q.right(), num.bottom()));
        left(&p, row.with_max_x(q.right() - 80.0), &format!("{}{}", l.state.label(), if l.state == LineState::Idle { String::new() } else { self.via(i) }), bold(12.5), if l.state == LineState::Idle { MUTED() } else { c });
        let bh = 52.0;
        let buttons = q.with_min_y(q.bottom() - bh);
        if l.state == LineState::Idle {
            inside(ui, ("b", i), buttons, |ui| {
                if big(ui, Look::Neutral, G_PHONE_OUT, t!("Appeler"), buttons.size(), true) {
                    (self.dial_line, self.view) = (Some(i), View::Dial);
                }
            });
            return;
        }
        p.text(pos2(q.right(), num.center().y), Align2::RIGHT_CENTER, hms(l.talk_sec()), mono(15.0), TEXT());
        let (text, tag, _) = card_text(ui, &l, q.width());
        let top = num.bottom() + 6.0;
        for (y, g) in text {
            p.galley(pos2(q.left(), top + y), g, TEXT());
        }
        if let Some((y, g, c)) = tag {
            let t = Rect::from_min_size(pos2(q.right() - g.size().x - 16.0, top + y), g.size() + vec2(16.0, 4.0));
            p.rect_filled(t, 9.0, blend(PANEL(), c, 0.18));
            p.galley(t.center() - g.size() / 2.0, g, c);
        }
        if l.state.is_connected() {
            bar(&p, Rect::from_min_max(pos2(q.left(), buttons.top() - 13.0), pos2(q.right(), buttons.top() - 7.0)), &self.vus.lines[i]);
        }
        inside(ui, ("b", i), buttons, |ui| {
            if l.state == LineState::Ringing {
                return self.answer_row(ui, i, buttons.size());
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if l.state == LineState::Dialing {
                    if big(ui, Look::Danger, G_PHONE_DOWN, t!("Annuler l'appel"), buttons.size(), true) {
                        self.hangup(i);
                    }
                    return;
                }
                let small = 52.0;
                let v = self.moves(l.state);
                let n = v.len() as f32;
                let w = (buttons.width() - 2.0 * small - 6.0 * (n + 1.0)) / n;
                for (look, g, label, to) in v {
                    if big(ui, look, g, label, vec2(w, bh), true) {
                        self.send_to(i, to);
                    }
                }
                if big_tip(ui, if l.muted { Look::Danger } else { Look::Neutral }, if l.muted { G_MIC_OFF } else { G_MIC }, vec2(small, bh), if l.muted { t!("Remettre le son de l'auditeur") } else { t!("Couper le son de l'auditeur") }) {
                    self.mute(i);
                }
                if big_tip(ui, Look::Neutral, G_PHONE_DOWN, vec2(small, bh), t!("Raccrocher")) {
                    self.hangup(i);
                }
            });
        });
    }

    /// Colonne de droite : la fiche de l'auditeur, ou les derniers appels.
    fn sheet(&mut self, ui: &mut Ui) {
        let i = self.selected;
        let l = &self.lines[i];
        if l.state == LineState::Idle {
            return self.recent(ui);
        }
        let connected = l.state.is_connected();
        let call = l.call;
        let keys = self.keys_open == Some(call);
        let w = ui.available_width();
        ui.horizontal(|ui| {
            heading(ui, &tf!("Fiche de l'auditeur, ligne {}", i + 1));
            if connected && !self.is_test(i) {
                right(ui, |ui| {
                    if icon_btn(ui, if keys { Look::Primary } else { Look::Neutral }, G_KEYPAD, t!("Envoyer des touches pendant l'appel")) {
                        self.keys_open = (!keys).then_some(call);
                    }
                });
            }
        });
        if keys && connected && !self.is_test(i) {
            note(ui, t!("Chaque touche part aussitôt dans l'appel. Le clavier de l'ordinateur marche aussi."));
            ui.add_space(4.0);
            let hit = keypad(ui, w, ((ui.available_height() - 90.0) / 4.0).clamp(44.0, 72.0));
            let more = if self.asking() { String::new() } else { typed(ui).0 };
            // Un appel n'a pas de touche « + » : l'appui long sur le zéro y vaut un zéro.
            let hit = hit.map(|k| if k == '+' { '0' } else { k });
            hit.into_iter().chain(more.chars().filter(|k| *k != '+')).for_each(|k| self.press(i, k));
            let sent = &self.lines[i].keys;
            if !sent.is_empty() {
                ui.add_space(4.0);
                let from = sent.len().saturating_sub(40);
                ui.label(RichText::new(tf!("Envoyé : {}", &sent[from..])).font(mono(14.0)).color(TEXT()));
            }
            return;
        }
        ScrollArea::vertical().id_salt("sheet").auto_shrink([false, false]).show(ui, |ui| {
            let known = self.contacts.find(&self.lines[i].caller.number).is_some();
            let c = &mut self.lines[i].caller;
            let w = ui.available_width() - 2.0;
            ui.label(RichText::new(if c.number.is_empty() { t!("Numéro masqué").into() } else { pretty(&c.number) }).font(mono(20.0)).color(TEXT()));
            form(ui, t!("Nom"), |ui| field(ui, &mut c.name, w, t!("Nom"), false));
            form(ui, t!("Ville"), |ui| field(ui, &mut c.city, w, t!("Ville"), false));
            form(ui, t!("Sujet"), |ui| field(ui, &mut c.topic, w, t!("Ce que l'auditeur veut dire"), false));
            form(ui, t!("Étiquette"), |ui| tags(ui, &mut c.tag));
            form(ui, t!("Notes"), |ui| {
                ui.add(egui::TextEdit::multiline(&mut c.notes).desired_rows(3).desired_width(w - 20.0).font(reg(12.5)).margin(Margin::symmetric(10.0, 7.0)));
            });
            let number = !c.number.is_empty();
            ui.add_space(4.0);
            if big(ui, Look::Neutral, if known { G_SAVE } else { G_USER_ADD }, if known { t!("Mettre à jour l'annuaire") } else { t!("Garder dans l'annuaire") }, vec2(w, 46.0), number) {
                self.keep_caller(i);
            }
        });
    }

    fn recent(&mut self, ui: &mut Ui) {
        heading(ui, t!("Derniers appels"));
        if self.journal.is_empty() {
            ui.add_space(4.0);
            return note(ui, t!("Aucun appel pour l'instant. Touchez une ligne occupée pour voir la fiche de l'auditeur."));
        }
        let mut call = None;
        ScrollArea::vertical().id_salt("recent").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for r in self.journal.iter().take(30) {
                let (b, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 2.0, 52.0), Sense::click());
                let p = ui.painter();
                p.rect_filled(b, 8.0, if resp.hovered() { RAISED() } else { CARD() });
                let (g, c) = record_icon(r);
                icon(p, pos2(b.left() + 22.0, b.center().y), g, 19.0, c);
                let t = b.with_min_x(b.left() + 38.0);
                left(p, Rect::from_min_max(t.min + vec2(0.0, 6.0), pos2(t.right() - 60.0, b.center().y + 1.0)), &record_title(r), bold(12.5), TEXT());
                left(p, Rect::from_min_max(pos2(t.left(), b.center().y), t.max - vec2(0.0, 5.0)), &record_sub(r), reg(11.0), MUTED());
                p.text(pos2(b.right() - 10.0, b.top() + 15.0), Align2::RIGHT_CENTER, day_or_time(r), mono(11.0), MUTED());
                if !r.number.is_empty() && resp.on_hover_text([t!("Rappeler"), &r.notes].join("\n").trim_end()).clicked() {
                    call = Some(r.number.clone());
                }
            }
        });
        if let Some(n) = call {
            (self.number, self.view) = (n, View::Dial);
        }
    }

    // ------------------------------------------------------------ clavier
    fn dial_view(&mut self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        let w = (area.width() * 0.52).clamp(360.0, 560.0);
        let l = area.with_max_x(area.left() + w);
        ui.painter().rect_filled(l, 10.0, PANEL());
        let mut go = false;
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("pad").max_rect(l.shrink(16.0)), |ui| {
            let w = ui.available_width();
            // Le clavier de l'ordinateur sert partout sur cette page, sans cliquer nulle part.
            let (text, erase, clear, enter) = if self.asking() { Default::default() } else { typed(ui) };
            self.number.push_str(&text);
            if clear {
                self.number.clear();
            } else if erase {
                self.number.pop();
            }
            go |= enter;
            // Aucun numéro n'est plus long : c'est un collage malheureux.
            if let Some((at, _)) = self.number.char_indices().nth(32) {
                self.number.truncate(at);
            }

            let several: Vec<_> = self.cfg.accounts.iter().filter(|a| a.usable()).map(|a| (a.id, a.label())).collect();
            if several.len() > 1 {
                small_label(ui, t!("Appeler avec"));
                let mut cur = self.from_account().unwrap_or(0);
                let items: Vec<(u64, &str)> = several.iter().map(|(i, n)| (*i, n.as_str())).collect();
                if segmented(ui, &items, &mut cur, w) {
                    self.dial_account = Some(cur);
                }
                ui.add_space(4.0);
            }
            let (r, _) = ui.allocate_exact_size(vec2(w, 76.0), Sense::hover());
            let p = ui.painter().clone();
            p.rect_filled(r, 10.0, FIELD());
            let shown = if self.number.is_empty() { t!("Composez un numéro").into() } else { spaced(&self.number) };
            let (c, big_font) = if self.number.is_empty() { (FAINT(), 18.0) } else { (TEXT(), 30.0) };
            let known = self.contacts.find(&self.number).map(|x| x.1.name.clone()).filter(|n| !n.is_empty());
            let zone = Rect::from_min_max(r.min + vec2(10.0, 0.0), r.max - vec2(80.0, 0.0));
            let g = p.layout_no_wrap(shown.clone(), if self.number.is_empty() { reg(big_font) } else { mono(big_font) }, c);
            let size = (big_font * (zone.width() - 12.0) / g.size().x.max(1.0)).min(big_font);
            let line = if known.is_some() { zone.with_max_y(zone.bottom() - 20.0) } else { zone };
            left(&p, line, &shown, if self.number.is_empty() { reg(size) } else { mono(size) }, c);
            if let Some(n) = known {
                left(&p, zone.with_min_y(zone.bottom() - 28.0), &n, bold(12.5), ACCENT_TEXT());
            }
            if !self.number.is_empty() {
                let e = Rect::from_min_size(pos2(r.right() - 72.0, r.top() + 8.0), vec2(64.0, 60.0));
                inside(ui, "efface", e, |ui| {
                    let b = btn(ui, Look::Ghost, "", e.size(), true).on_hover_text(t!("Effacer (appui long : tout)"));
                    icon(ui.painter(), e.center(), G_ERASE, 30.0, SOFT());
                    if b.clicked() {
                        self.number.pop();
                    }
                    if b.long_touched() || b.is_pointer_button_down_on() && ui.input(|i| i.pointer.press_start_time().is_some_and(|t| i.time - t > 0.7)) {
                        self.number.clear();
                    }
                });
            }
            ui.add_space(6.0);
            let key = ((ui.available_height() - 72.0 - 4.0 * 8.0) / 4.0).clamp(44.0, 96.0);
            if let Some(k) = keypad(ui, w, key) {
                self.number.push(k);
            }
            ui.add_space(2.0);
            let line = self.free_line();
            let label = line.map_or(t!("Toutes les lignes sont occupées").into(), |i| tf!("Appeler sur la ligne {}", i + 1));
            go |= big(ui, Look::Go, G_PHONE, &label, vec2(w, 62.0), line.is_some() && !self.number.is_empty());
        });
        let r = area.with_min_x(l.right() + 12.0);
        if r.width() > 180.0 {
            ui.painter().rect_filled(r, 10.0, PANEL());
            ui.allocate_new_ui(egui::UiBuilder::new().id_salt("dial_side").max_rect(r.shrink(14.0)), |ui| {
                heading(ui, t!("Annuaire"));
                let mut pick = None;
                ScrollArea::vertical().id_salt("dial_book").auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let want = clean_number(&self.number);
                    let list = self.contacts.entries.iter().filter(|(n, _)| want.is_empty() || number_has(n, &want));
                    let mut none = true;
                    for (n, c) in list.take(200) {
                        none = false;
                        if contact_row(ui, n, c, G_PHONE) {
                            pick = Some(n.clone());
                        }
                    }
                    if none {
                        note(ui, if self.contacts.entries.is_empty() { t!("L'annuaire est vide. Un auditeur s'y ajoute depuis sa fiche, pendant l'appel.") } else { t!("Aucun numéro de l'annuaire ne correspond.") });
                    }
                });
                if let Some(n) = pick {
                    self.number = clean_number(&n);
                }
            });
        }
        if go {
            let n = self.number.clone();
            self.dial(&n);
        }
    }

    // ------------------------------------------------------------ annuaire
    fn contacts_view(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            title(ui, t!("Annuaire"));
            small_label(ui, &tf!("{} fiche(s)", self.contacts.entries.len()));
            right(ui, |ui| {
                if btn(ui, Look::Primary, t!("Nouvelle fiche"), vec2(150.0, 40.0), true).clicked() {
                    self.editing = Some(ContactDraft::default());
                }
                field(ui, &mut self.search, 300.0, t!("Chercher un nom, une ville, un numéro"), false);
            });
        });
        ui.add_space(6.0);
        let mut call = None;
        let area = ui.available_rect_before_wrap();
        let edit_w = if self.editing.is_some() { 360.0 } else { 0.0 };
        let l = area.with_max_x(area.right() - if edit_w > 0.0 { edit_w + 12.0 } else { 0.0 });
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("book").max_rect(l), |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            self.sort_book();
            let list = &self.book_list.1;
            ScrollArea::vertical().id_salt("book").auto_shrink([false, false]).show_rows(ui, 60.0, list.len().max(1), |ui, range| {
                if list.is_empty() {
                    note(ui, if self.contacts.entries.is_empty() { t!("L'annuaire est vide. Une fiche s'ajoute ici, ou depuis un appel.") } else { t!("Aucune fiche ne correspond.") });
                }
                for n in list.get(range).unwrap_or_default() {
                    let Some(c) = self.contacts.entries.get(n) else { continue };
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 4.0, 60.0), Sense::click());
                    let open = self.editing.as_ref().is_some_and(|e| e.from == *n);
                    ui.painter().rect_filled(r, 9.0, if open { SEL_ROW() } else if resp.hovered() { CARD() } else { PANEL() });
                    contact_text(ui, r, n, c);
                    let b = Rect::from_min_size(pos2(r.right() - 130.0, r.top() + 8.0), vec2(120.0, 44.0));
                    inside(ui, n, b, |ui| {
                        if big(ui, Look::Go, G_PHONE, t!("Appeler"), b.size(), true) {
                            call = Some(n.clone());
                        }
                    });
                    if resp.clicked() {
                        self.editing = Some(ContactDraft { from: n.clone(), number: n.clone(), c: c.clone() });
                    }
                }
            });
        });
        if let Some(mut e) = self.editing.take() {
            let r = area.with_min_x(area.right() - edit_w);
            ui.painter().rect_filled(r, 10.0, PANEL());
            let mut keep = true;
            ui.allocate_new_ui(egui::UiBuilder::new().id_salt("edit").max_rect(r.shrink(14.0)), |ui| {
                let w = ui.available_width();
                heading(ui, if e.from.is_empty() { t!("Nouvelle fiche") } else { t!("Fiche") });
                form(ui, t!("Numéro"), |ui| field(ui, &mut e.number, w, "06 12 34 56 78", false));
                form(ui, t!("Nom"), |ui| field(ui, &mut e.c.name, w, t!("Nom de la fiche"), false));
                form(ui, t!("Ville"), |ui| field(ui, &mut e.c.city, w, t!("Ville de la fiche"), false));
                form(ui, t!("Étiquette"), |ui| tags(ui, &mut e.c.tag));
                form(ui, t!("Notes"), |ui| ui.add(egui::TextEdit::multiline(&mut e.c.notes).desired_rows(4).desired_width(w - 20.0).font(reg(12.5)).margin(Margin::symmetric(10.0, 7.0))));
                ui.add_space(6.0);
                let number = clean_number(&e.number);
                let twin = !number.is_empty() && self.contacts.entries.keys().any(|n| *n != e.from && same_number(n, &number));
                if twin {
                    ui.colored_label(BAD(), t!("Une autre fiche porte déjà ce numéro."));
                }
                ui.horizontal(|ui| {
                    if btn(ui, Look::Primary, t!("Sauver la fiche"), vec2(140.0, 44.0), !number.is_empty() && !twin).clicked() {
                        self.contacts.entries.remove(&e.from);
                        self.contacts.entries.insert(e.number.trim().into(), e.c.clone());
                        self.save_contacts();
                        self.say(t!("Fiche sauvée"), false);
                        keep = false;
                    }
                    if btn(ui, Look::Neutral, t!("Fermer"), vec2(80.0, 44.0), true).clicked() {
                        keep = false;
                    }
                    if !e.from.is_empty() && icon_btn(ui, Look::Ghost, G_TRASH, t!("Supprimer cette fiche")) {
                        self.confirm = Some(Confirm::DropContact(e.from.clone()));
                    }
                });
            });
            if keep {
                self.editing = Some(e);
            }
        }
        if let Some(n) = call {
            self.dial(&n);
        }
    }

    /// L'annuaire filtré et trié, refait seulement quand il change ou que la recherche change.
    fn sort_book(&mut self) {
        let key = format!("{} {} {}", self.book_rev, crate::i18n::code(), self.search);
        if self.book_list.0 == key {
            return;
        }
        let q = self.search.to_lowercase();
        let d = clean_number(&self.search);
        let hit = |n: &str, c: &Contact| q.is_empty() || [c.name.as_str(), &c.city, tag_name(&c.tag), &c.notes].iter().any(|s| s.to_lowercase().contains(&q)) || number_has(n, &d);
        let mut list: Vec<_> = self.contacts.entries.iter().filter(|(n, c)| hit(n, c)).collect();
        list.sort_by_cached_key(|(_, c)| c.name.to_lowercase());
        self.book_list = (key, list.into_iter().map(|(n, _)| n.clone()).collect());
    }

    /// Les appels du journal à montrer, de la même façon.
    fn sort_journal(&mut self) {
        let kind = self.journal_kind;
        let key = format!("{} {} {kind} {}", self.journal_rev, crate::i18n::code(), self.journal_search);
        if self.journal_list.0 == key {
            return;
        }
        let q = self.journal_search.to_lowercase();
        let d = clean_number(&self.journal_search);
        let hit = |r: &Record| {
            (match kind {
                1 => r.incoming,
                2 => !r.incoming,
                3 => r.incoming && !r.answered,
                4 => r.on_air_sec > 0,
                _ => true,
            }) && (q.is_empty() || [r.name.as_str(), &r.city, &r.topic, tag_name(&r.tag), &r.account, &r.notes].iter().any(|s| s.to_lowercase().contains(&q)) || number_has(&r.number, &d))
        };
        self.journal_list = (key, (0..self.journal.len()).filter(|i| hit(&self.journal[*i])).collect());
    }

    // ------------------------------------------------------------ journal
    fn journal_view(&mut self, ui: &mut Ui) {
        self.missed = 0;
        ui.horizontal(|ui| {
            title(ui, t!("Journal des appels"));
            let keep = if self.cfg.log.days == 0 { t!("sans limite de durée").into() } else { tf!("gardés {} jours", self.cfg.log.days) };
            small_label(ui, &if self.cfg.log.enabled { tf!("{} appel(s), {keep}", self.journal.len()) } else { t!("désactivé dans la Configuration").into() });
            right(ui, |ui| {
                if btn(ui, Look::Neutral, t!("Vider"), vec2(80.0, 40.0), !self.journal.is_empty()).clicked() {
                    self.confirm = Some(Confirm::ClearJournal);
                }
                if btn(ui, Look::Neutral, t!("Exporter (CSV)"), vec2(130.0, 40.0), !self.journal.is_empty()).clicked() {
                    let text = crate::config::csv(&self.journal);
                    let name = tf!("RT Voip appels {}.csv", Local::now().format("%Y-%m-%d"));
                    let f = rfd::AsyncFileDialog::new().set_file_name(name).add_filter("CSV", &["csv"]).save_file();
                    self.aside(move || {
                        let p = crate::pick::wait(f)?.path().to_path_buf();
                        Some(crate::app::Done::Export(std::fs::write(&p, text).map(|_| p).map_err(|e| e.to_string())))
                    });
                }
            });
        });
        ui.horizontal(|ui| {
            segmented(ui, &[(0, t!("Tous")), (1, t!("Entrants")), (2, t!("Sortants")), (3, t!("Manqués")), (4, t!("À l'antenne"))], &mut self.journal_kind, 460.0);
            right(ui, |ui| {
                let w = ui.available_width().min(320.0);
                field(ui, &mut self.journal_search, w, t!("Chercher dans le journal"), false);
            });
        });
        ui.add_space(4.0);
        self.sort_journal();
        let list = &self.journal_list.1;
        if list.is_empty() {
            return note(ui, t!("Aucun appel à montrer."));
        }
        let mut call = None;
        ScrollArea::vertical().id_salt("journal").auto_shrink([false, false]).show_rows(ui, 54.0, list.len(), |ui, range| {
            for (row, r) in list[range].iter().filter_map(|i| Some((*i, self.journal.get(*i)?))) {
                let (b, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 4.0, 54.0 - ui.spacing().item_spacing.y + 5.0), Sense::hover());
                let p = ui.painter().clone();
                p.rect_filled(b, 8.0, if resp.hovered() { CARD() } else { PANEL() });
                let (g, c) = record_icon(r);
                icon(&p, pos2(b.left() + 24.0, b.center().y), g, 20.0, c);
                let t = r.time();
                let when = if r.at == 0 { t!("date inconnue").into() } else { t.format("%d/%m/%Y").to_string() };
                left(&p, Rect::from_min_size(pos2(b.left() + 42.0, b.top() + 5.0), vec2(100.0, 20.0)), &when, mono(12.0), SOFT());
                left(&p, Rect::from_min_size(pos2(b.left() + 42.0, b.top() + 25.0), vec2(100.0, 20.0)), &if r.at == 0 { String::new() } else { t.format("%H:%M:%S").to_string() }, mono(12.0), MUTED());
                let end = b.right() - 56.0;
                let x = b.left() + 146.0;
                let split = x + (end - x) * 0.45;
                left(&p, Rect::from_min_max(pos2(x, b.top() + 4.0), pos2(split, b.top() + 26.0)), &record_title(r), bold(13.0), TEXT());
                left(&p, Rect::from_min_max(pos2(x, b.top() + 25.0), pos2(split, b.bottom() - 3.0)), &pretty(&r.number), mono(12.0), MUTED());
                let notes = r.notes.replace('\n', " ");
                if !r.notes.is_empty() {
                    resp.on_hover_text(&r.notes);
                }
                let more = [tag_name(&r.tag), r.topic.as_str(), &notes].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ");
                left(&p, Rect::from_min_max(pos2(split, b.top() + 4.0), pos2(end, b.top() + 26.0)), &more, reg(12.0), SOFT());
                left(&p, Rect::from_min_max(pos2(split, b.top() + 25.0), pos2(end, b.bottom() - 3.0)), &record_facts(r), reg(11.5), MUTED());
                if !r.number.is_empty() {
                    let h = b.height() - 8.0;
                    let z = Rect::from_min_size(pos2(b.right() - 52.0, b.top() + 4.0), vec2(48.0, h));
                    inside(ui, ("j", row), z, |ui| {
                        if big_tip(ui, Look::Neutral, G_PHONE, z.size(), t!("Rappeler")) {
                            call = Some(r.number.clone());
                        }
                    });
                }
            }
        });
        if let Some(n) = call {
            (self.number, self.view) = (n, View::Dial);
        }
    }

    // ------------------------------------------------------------ questions
    /// Annonce d'une nouvelle version. Un appel ou une question en cours passe avant : elle revient ensuite.
    fn update_box(&mut self, ctx: &Context) {
        use crate::updater::{display_version, CURRENT_VERSION};
        let Some(info) = self.update_notice.clone().filter(|_| self.confirm.is_none() && !self.busy()) else { return };
        veil(ctx);
        let (mut get, mut later) = (false, false);
        egui::Area::new("maj".into()).order(egui::Order::Foreground).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            window_frame().show(ui, |ui| {
                ui.set_width(440.0);
                title(ui, &tf!("RT Voip {} est disponible", display_version(&info.version)));
                ui.add_space(4.0);
                note(ui, &tf!("Version actuelle : {}   •   Nouvelle version : {}", display_version(CURRENT_VERSION), display_version(&info.version)));
                small_label(ui, &info.details());
                info.print(ui);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    get = btn(ui, Look::Primary, t!("Télécharger"), vec2(180.0, 48.0), true).clicked();
                    later = btn(ui, Look::Neutral, t!("Plus tard"), vec2(130.0, 48.0), true).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
        });
        if get {
            crate::updater::open_download(&info.url);
        }
        if get || later {
            self.update_notice = None;
        }
    }

    fn confirm_box(&mut self, ctx: &Context) {
        let Some(c) = self.confirm.clone() else { return };
        let (head, text, yes, look) = match &c {
            Confirm::DropContact(n) => (t!("Supprimer cette fiche ?"), tf!("{} sera retiré de l'annuaire. Le journal des appels ne change pas.", self.contacts.entries.get(n).map_or(n.as_str(), |c| c.name.as_str())), t!("Supprimer"), Look::Danger),
            Confirm::ClearJournal => (t!("Vider le journal ?"), tf!("Les {} appels du journal seront effacés. Ils restent dans les sauvegardes déjà faites.", self.journal.len()), t!("Vider le journal"), Look::Danger),
            Confirm::DropAccount(id) => (t!("Retirer ce compte ?"), tf!("« {} » sera retiré quand vous sauverez la Configuration.", self.draft.account(*id).map_or_else(String::new, |a| a.label())), t!("Retirer"), Look::Danger),
            Confirm::Restore(p) => (t!("Restaurer cette sauvegarde ?"), tf!("{}\n\nLes réglages, l'annuaire et le journal actuels seront remplacés. Ils sont d'abord sauvegardés à part, dans « Avant restauration ».", p.file_name().unwrap_or_default().to_string_lossy()), t!("Restaurer"), Look::Primary),
            Confirm::Quit => {
                let n = self.lines.iter().filter(|l| l.state != LineState::Idle).count();
                let mut t = vec![];
                if n > 0 {
                    t.push(tf!("{n} appel(s) en cours seront coupés."));
                }
                if self.dirty() {
                    t.push(t!("Les changements non sauvés de la Configuration seront perdus.").into());
                }
                (t!("Quitter RT Voip ?"), t.join("\n"), t!("Quitter"), Look::Danger)
            }
        };
        veil(ctx);
        let mut answer = None;
        egui::Area::new("confirm".into()).order(egui::Order::Foreground).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            window_frame().show(ui, |ui| {
                ui.set_width(440.0);
                title(ui, head);
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(text).font(reg(13.0)).color(SOFT())).wrap());
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if btn(ui, look, yes, vec2(180.0, 48.0), true).clicked() {
                        answer = Some(true);
                    }
                    if btn(ui, Look::Neutral, t!("Annuler"), vec2(130.0, 48.0), true).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        answer = Some(false);
                    }
                });
            });
        });
        let Some(yes) = answer else { return };
        self.confirm = None;
        if !yes {
            return;
        }
        match c {
            Confirm::DropContact(n) => {
                self.contacts.entries.remove(&n);
                self.editing = None;
                self.save_contacts();
            }
            Confirm::ClearJournal => {
                self.journal.clear();
                self.journal_rev += 1;
                if let Err(e) = self.store.save_journal(&self.journal) {
                    self.say(e, true);
                }
            }
            Confirm::DropAccount(id) => {
                self.draft.accounts.retain(|a| a.id != id);
                self.draft.tidy();
            }
            Confirm::Restore(p) => self.restore(&p, ctx),
            Confirm::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

/// Assombrit la fenêtre derrière une question, et prend tous les clics qui ne sont pas pour elle.
fn veil(ctx: &Context) {
    egui::Area::new("veil".into()).order(egui::Order::Middle).fixed_pos(pos2(0.0, 0.0)).show(ctx, |ui| {
        let (r, _) = ui.allocate_exact_size(ctx.screen_rect().size(), Sense::click_and_drag());
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(140));
    });
}

/// Les cartes son en défaut.
pub fn lock_errors(a: &App) -> Vec<String> {
    let third = if a.cfg.audio.off_air_enabled { t!("Sortie hors antenne") } else { t!("Sortie de la sonnerie") };
    let names = [t!("Sortie antenne"), t!("Retour antenne (N-1)"), third, t!("Micro hors antenne")];
    crate::media::lock(&a.audio.status).errors.iter().map(|(i, e)| format!("{} : {}", names[*i], show(e))).collect()
}

/// Une ligne de navigation : icône, libellé, pastille (zéro : un simple point).
pub fn nav_row(ui: &mut Ui, g: &str, label: &str, sel: bool, badge: Option<(usize, Color32)>, h: f32) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let p = ui.painter();
    if sel || resp.hovered() {
        p.rect_filled(r, 7.0, if sel { RAISED() } else { CARD() });
    }
    let slim = r.width() < 80.0;
    let x = if slim { r.center().x } else { r.left() + 22.0 };
    icon(p, pos2(x, r.center().y), g, if h > 46.0 { 21.0 } else { 17.0 }, if sel { ACCENT_TEXT() } else { MUTED() });
    let text = if slim { r.with_max_x(r.left()) } else { r.with_min_x(r.left() + 38.0) };
    left(p, text, label, if sel { bold(13.0) } else { reg(13.0) }, if sel { TEXT() } else { SOFT() });
    if let Some((n, c)) = badge {
        let at = if slim { pos2(r.right() - 11.0, r.top() + 12.0) } else { pos2(r.right() - 16.0, r.center().y) };
        if n == 0 {
            p.circle_filled(at, 4.5, c);
        } else {
            p.circle_filled(at, 11.0, c);
            p.text(at, Align2::CENTER_CENTER, n.min(99).to_string(), bold(10.5), if c == CAUTION() { INK() } else { Color32::WHITE });
        }
    }
    #[cfg(test)]
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(("bouton", label.to_string())), r));
    if slim { resp.on_hover_text(label).clicked() } else { resp.clicked() }
}

fn tags(ui: &mut Ui, tag: &mut String) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for t in QUICK_TAGS {
            let on = tag == t;
            if btn(ui, if on { Look::Primary } else { Look::Neutral }, tr(t), vec2(0.0, 36.0), true).clicked() {
                *tag = if on { String::new() } else { t.into() };
            }
        }
    });
}

/// Les douze touches. Rend celle qui vient d'être touchée.
pub fn keypad(ui: &mut Ui, w: f32, h: f32) -> Option<char> {
    const KEYS: [(char, &str); 12] = [('1', ""), ('2', "ABC"), ('3', "DEF"), ('4', "GHI"), ('5', "JKL"), ('6', "MNO"), ('7', "PQRS"), ('8', "TUV"), ('9', "WXYZ"), ('*', ""), ('0', "+"), ('#', "")];
    let gap = 8.0;
    let mut hit = None;
    let kw = (w - 2.0 * gap) / 3.0;
    let (all, _) = ui.allocate_exact_size(vec2(w, 4.0 * h + 3.0 * gap), Sense::hover());
    for (i, (k, sub)) in KEYS.into_iter().enumerate() {
        let at = all.min + vec2((i % 3) as f32 * (kw + gap), (i / 3) as f32 * (h + gap));
        let r = Rect::from_min_size(at, vec2(kw, h));
        let resp = ui.interact(r, ui.id().with(("touche", k)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, k.to_string()));
        #[cfg(test)]
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(("bouton", k.to_string())), r));
        let p = ui.painter();
        p.rect_filled(r, 10.0, if resp.is_pointer_button_down_on() { ACCENT() } else if resp.hovered() { RAISED_HOVER() } else { RAISED() });
        let up = if sub.is_empty() || h < 52.0 { 0.0 } else { h * 0.09 };
        p.text(r.center() - vec2(0.0, up), Align2::CENTER_CENTER, k, bold((h * 0.36).min(26.0)), TEXT());
        if up > 0.0 {
            p.text(r.center() + vec2(0.0, h * 0.26), Align2::CENTER_CENTER, sub, reg(10.5), MUTED());
        }
        if resp.clicked() {
            hit = Some(k);
        }
        // Appui long sur le zéro : le « + » des numéros internationaux, une fois, et sans zéro au relâchement.
        if k == '0' {
            let id = ui.id().with("plus");
            let done = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
            if resp.is_pointer_button_down_on() {
                let long = ui.input(|i| i.pointer.press_start_time().is_some_and(|t| i.time - t > 0.6));
                if long && !done {
                    hit = Some('+');
                }
                ui.data_mut(|d| d.insert_temp(id, long));
            } else if done && resp.clicked() {
                hit = None;
            }
        }
    }
    hit
}

/// Ce qui est tapé au clavier de l'ordinateur, sauf dans un champ de texte : (touches, effacer, tout effacer, valider).
fn typed(ui: &Ui) -> (String, bool, bool, bool) {
    if ui.ctx().wants_keyboard_input() {
        return Default::default();
    }
    ui.input(|i| {
        let mut o = (String::new(), false, false, false);
        for e in &i.events {
            match e {
                egui::Event::Text(t) => o.0.extend(t.chars().filter(|c| c.is_ascii_digit() || "+*#".contains(*c))),
                egui::Event::Paste(t) => o.0 += &clean_number(t),
                egui::Event::Key { key, pressed: true, .. } => match key {
                    egui::Key::Backspace => o.1 = true,
                    egui::Key::Escape | egui::Key::Delete => o.2 = true,
                    egui::Key::Enter => o.3 = true,
                    _ => {}
                },
                _ => {}
            }
        }
        o
    })
}

/// Un numéro en cours de frappe, par paires dès qu'il commence comme un numéro français.
fn spaced(n: &str) -> String {
    if n.starts_with('0') && !n.starts_with("00") && n.len() <= 10 && n.chars().all(|c| c.is_ascii_digit()) {
        n.as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ")
    } else {
        n.into()
    }
}

fn contact_text(ui: &Ui, r: Rect, n: &str, c: &Contact) {
    let p = ui.painter();
    icon(p, pos2(r.left() + 26.0, r.center().y), G_USERS, 20.0, MUTED());
    let x = r.with_min_x(r.left() + 44.0).with_max_x(r.right() - 140.0);
    let name = if c.name.is_empty() { pretty(n) } else { c.name.clone() };
    left(p, x.with_max_y(r.center().y + 3.0), &name, bold(13.5), TEXT());
    let sub = [pretty(n), c.city.clone(), tag_name(&c.tag).into(), c.notes.replace('\n', " ")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ");
    left(p, x.with_min_y(r.center().y), &sub, reg(11.5), MUTED());
}

fn contact_row(ui: &mut Ui, n: &str, c: &Contact, g: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 2.0, 52.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(r, 8.0, if resp.hovered() { RAISED() } else { CARD() });
    icon(p, pos2(r.left() + 22.0, r.center().y), g, 17.0, MUTED());
    let x = r.with_min_x(r.left() + 38.0);
    let name = if c.name.is_empty() { pretty(n) } else { c.name.clone() };
    left(p, x.with_max_y(r.center().y + 3.0), &name, bold(12.5), TEXT());
    left(p, x.with_min_y(r.center().y - 1.0), &format!("{}  {}", pretty(n), c.city), reg(11.0), MUTED());
    resp.clicked()
}

fn record_icon(r: &Record) -> (&'static str, Color32) {
    match (r.incoming, r.answered) {
        _ if r.on_air_sec > 0 => (G_BROADCAST, REC_HOVER()),
        (true, true) => (G_PHONE_IN, OK()),
        (true, false) => (G_PHONE_MISSED, BAD()),
        (false, true) => (G_PHONE_OUT, ACCENT_TEXT()),
        (false, false) => (G_PHONE_OUT, FAINT()),
    }
}

fn record_title(r: &Record) -> String {
    crate::model::CallerInfo { number: r.number.clone(), name: r.name.clone(), city: r.city.clone(), ..Default::default() }.title()
}

fn record_sub(r: &Record) -> String {
    if r.topic.is_empty() { record_facts(r) } else { r.topic.clone() }
}

fn record_facts(r: &Record) -> String {
    let mut v = vec![];
    match (r.answered, r.incoming) {
        (true, _) => v.push(tf!("durée {}", hms(r.talk_sec))),
        (false, true) if r.end == "refusé" => v.push(t!("refusé").into()),
        (false, true) => v.push(t!("manqué").into()),
        (false, false) => v.push(t!("sans réponse").into()),
    }
    if r.on_air_sec > 0 {
        v.push(tf!("à l'antenne {}", hms(r.on_air_sec)));
    }
    if !r.account.is_empty() {
        v.push(r.account.clone());
    }
    if !r.answered && !r.end.is_empty() && !v.contains(&show(&r.end)) {
        v.push(show(&r.end));
    }
    v.join("  ·  ")
}

fn day_or_time(r: &Record) -> String {
    let t = r.time();
    if t.date_naive() == Local::now().date_naive() { t.format("%H:%M").to_string() } else { t.format("%d/%m").to_string() }
}

/// Pastille d'état d'un compte, pour la Configuration.
pub fn reg_pill(ui: &mut Ui, r: Reg, text: &str) {
    pill(ui, text, reg_color(r));
}

#[cfg(test)]
mod tests {
    use super::share;

    #[test]
    fn partage_des_rangees() {
        assert!(share(&[124.0; 3], 600.0).iter().all(|h| (198.0..=200.0).contains(h)));
        let h = share(&[250.0, 190.0, 124.0], 600.0);
        assert!(h[0] == 250.0 && h[1] == 190.0 && (158.0..=160.0).contains(&h[2]), "{h:?}");
        assert_eq!(share(&[250.0, 250.0], 300.0), [250.0, 250.0], "trop de texte : on défile");
        assert!(share(&[124.0], 900.0)[0] <= 260.0);
    }
}
