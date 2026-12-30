//! Configuration de RT Link. Rien ne change avant « Sauver » : les pages travaillent sur une copie des réglages.

use crate::app::{App, Next};
use crate::bug_report::BugState;
use crate::client::{ConnCfg, Radio};
use crate::kit::*;
use crate::live::{output_devices, same_device, DEFAULT_OUT};
use crate::theme::*;
use crate::updater::{display_version, UpdateState, CURRENT_VERSION};
use crate::widgets::{db_pos, db_pos_input, glyph, meter, Icon};
use chrono::Local;
use eframe::egui::{self, pos2, vec2, Align2, Rect, RichText, Sense, Ui};
use rt_bricks::i18n::{tr, LANGS};
use rt_bricks::logger;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    General,
    #[default]
    Link,
    Sound,
    Log,
    Bug,
    About,
}

/// Les réglages de ces pages.
#[derive(Clone, PartialEq)]
pub struct Form {
    pub radios: Vec<Radio>,
    /// La radio choisie, dans `radios`.
    pub radio: usize,
    auto: bool,
    live_out: String,
    preview_out: String,
    pub mic: String,
    pub mic_stereo: bool,
    log: bool,
    usage_stats: bool,
    pub theme: String,
    pub lang: String,
    keep_logs: u32,
    keep_voices: u32,
    /// Certificats acceptés : « serveur:port EMPREINTE ».
    pub certs: Vec<String>,
}

impl Form {
    pub fn of(c: &ConnCfg) -> Self {
        Form {
            radios: c.all_radios(),
            radio: c.radio,
            auto: c.auto,
            live_out: c.live_out.clone(),
            preview_out: c.preview_out.clone(),
            mic: c.rec.mic.clone(),
            mic_stereo: c.mic_stereo,
            log: c.log,
            usage_stats: c.usage_stats,
            theme: c.theme.clone(),
            lang: c.lang.clone(),
            keep_logs: c.keep_logs,
            keep_voices: c.keep_voices,
            certs: c.certs.clone(),
        }
    }
    fn put(&self, c: &mut ConnCfg) {
        let f = self.clone();
        c.choose(f.radios, f.radio);
        c.auto = f.auto;
        c.usage_stats = f.usage_stats;
        (c.live_out, c.preview_out, c.rec.mic, c.mic_stereo, c.log) = (f.live_out, f.preview_out, f.mic, f.mic_stereo, f.log);
        (c.theme, c.lang) = (f.theme, f.lang);
        (c.keep_logs, c.keep_voices, c.certs) = (f.keep_logs, f.keep_voices, f.certs);
    }
    pub fn chosen(&self) -> &Radio {
        &self.radios[self.radio]
    }
}

/// Nom affiché d'une carte : celle du système se dit dans la langue choisie.
fn device_name(d: &str) -> &str {
    match d {
        DEFAULT_OUT => tr(DEFAULT_OUT),
        crate::mic::DEFAULT_MIC => tr(crate::mic::DEFAULT_MIC),
        _ => d,
    }
}

/// Durée de conservation, en jours. 0 : sans limite.
fn keep_days(ui: &mut Ui, label: &str, days: &mut u32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).font(reg(12.5)).color(TEXT()));
        ui.add(egui::DragValue::new(days).range(0..=3650).custom_formatter(|v, _| if v < 1.0 { t!("Toujours").into() } else { tf!("{v} jour(s)") }).custom_parser(|t| t.split_whitespace().next().and_then(|n| n.parse().ok())));
    });
}

/// Une carte son et son vumètre, comme dans RT One. La sortie par défaut est gardée vide.
fn device_row(ui: &mut Ui, id: &str, label: &str, cur: &mut String, all: &[String], stereo: [f32; 2]) {
    form(ui, label, |ui| {
        let (meter_w, gap) = (240.0_f32, 12.0_f32);
        let cw = (ui.available_width() - meter_w - gap).max(180.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(vec2(cw, 34.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_max_width(cw);
                let shown = if cur.trim().is_empty() { tr(DEFAULT_OUT) } else { device_name(cur) };
                egui::ComboBox::from_id_salt(id).selected_text(shown).wrap_mode(egui::TextWrapMode::Truncate).width(cw).show_ui(ui, |ui| {
                    for d in all {
                        ui.selectable_value(cur, if d == DEFAULT_OUT { String::new() } else { d.clone() }, device_name(d));
                    }
                });
            });
            ui.add_space(gap);
            let (mr, _) = ui.allocate_exact_size(vec2(meter_w, 54.0), Sense::hover());
            ui.painter().rect_filled(mr, 8.0, PANEL());
            meter(ui.painter(), mr.shrink2(vec2(10.0, 6.0)), "", stereo, [0.0; 2]);
        });
    });
    ui.add_space(4.0);
}

impl App {
    pub fn form_dirty(&self) -> bool {
        self.form != Form::of(&self.cfg)
    }
    pub fn reset_form(&mut self) {
        self.form = Form::of(&self.cfg);
    }

    /// La configuration affichée choisit-elle un autre RT One, ou un autre compte ?
    pub fn moves(&self) -> bool {
        !self.form.chosen().same_link(Form::of(&self.cfg).chosen())
    }

    /// Du travail de cette radio serait perdu en la quittant.
    pub fn busy_here(&self) -> bool {
        self.ple.dirty() || self.news.unsaved() || self.adding.left() > 0 || self.br.one.is_open() || self.live.wanted()
    }

    /// Une autre radio, d'un clic : les autres réglages en cours de modification sont sauvés avec.
    pub fn go_radio(&mut self, at: usize) {
        self.form.radio = at.min(self.form.radios.len() - 1);
        self.save_config(true);
    }

    /// Le changement de radio n'a pas eu lieu : la radio choisie reste celle d'avant.
    pub fn stay_here(&mut self) {
        let now = Form::of(&self.cfg);
        if let Some(i) = self.form.radios.iter().position(|r| r.same_link(now.chosen())) {
            self.form.radio = i;
        }
        // Son adresse ou son compte a été changé : le nouveau réglage attend dans la configuration.
        self.settings_later = self.form_dirty();
    }

    /// Enregistre et applique les réglages. `connect` : (re)connecter dans tous les cas. Faux : rien n'a été fait.
    /// Une autre radio attend que tout ce qui est ouvert ici soit sauvé ou abandonné.
    pub fn save_config(&mut self, connect: bool) -> bool {
        if self.moves() {
            self.ask(Next::Radio(connect || self.want));
            return true;
        }
        self.apply_config(connect)
    }

    /// `save_config`, sans question : plus rien d'ouvert ne dépend de la radio d'avant.
    pub fn apply_config(&mut self, connect: bool) -> bool {
        let old = Form::of(&self.cfg);
        let new = self.form.clone();
        if new.mic != old.mic && self.br.one.recording() {
            self.fail(t!("Terminez l'enregistrement en cours avant de changer de carte d'entrée"));
            return false;
        }
        new.put(&mut self.cfg);
        self.form = Form::of(&self.cfg);
        self.live.follow(&self.cfg);
        self.cfg.rec.apply(&mut self.br.one.db.settings);
        self.br.one.set_monitor(&new.preview_out);
        if new.mic != old.mic {
            self.live.set_mic(&new.mic);
        }
        if new.mic_stereo != old.mic_stereo {
            self.live.set_mic_stereo(new.mic_stereo);
            logger::log("INFO", &format!("Mode Direct : {}", if new.mic_stereo { "Stéréo" } else { "Mono" }));
        }
        if new.live_out != old.live_out {
            self.live.apply_output_device(&new.live_out);
        }
        logger::set_enabled(new.log);
        crate::ping::set_enabled(new.usage_stats && !self.live.muted);
        for (what, a, b) in [(t!("Entrée"), &old.mic, &new.mic), (t!("Sortie"), &old.live_out, &new.live_out), (t!("Pré-écoute"), &old.preview_out, &new.preview_out)] {
            if a != b {
                logger::log("INFO", &format!("{what} choisie : {}", if b.is_empty() { DEFAULT_OUT } else { b }));
            }
        }
        match self.cfg.save() {
            Ok(()) => self.say(t!("Configuration sauvée")),
            Err(e) => self.fail(tf!("Réglages non enregistrés : {e}")),
        }
        // Un certificat retiré ne vaut plus, même pour la liaison en cours.
        if connect || (self.want && new.certs != old.certs) {
            self.connect();
        }
        true
    }

    fn account_card(&self, ui: &mut Ui) {
        heading(ui, &tf!("Votre compte : {}", self.me.username));
        if self.me.is_admin {
            note(ui, t!("Connecté avec le jeton d'accès général : tous les droits."));
            return;
        }
        ui.add_space(4.0);
        egui::Grid::new("rights").num_columns(5).spacing(vec2(26.0, 6.0)).show(ui, |ui| {
            for (name, seen, p, labels) in [
                (t!("Playlists"), self.me.reads.playlists, self.me.playlists, [t!("Créer des playlists"), t!("Les modifier"), t!("Les supprimer")]),
                (t!("Base de chansons"), self.me.reads.songs, self.me.songs, [t!("Ajouter à la base"), t!("Modifier les fiches"), t!("Supprimer de la base")]),
                (t!("Publicités"), self.me.reads.ads, self.me.ads, [t!("Ajouter"), t!("Modifier"), t!("Supprimer")]),
                (t!("Agenda / News"), self.me.reads.news, self.me.news.unwrap_or_default(), [t!("Ajouter"), t!("Modifier"), t!("Supprimer")]),
            ] {
                ui.label(RichText::new(name).font(bold(12.5)).color(SOFT()));
                for (on, t) in [(seen, t!("Consulter"))].into_iter().chain([p.add, p.edit, p.delete].into_iter().map(|on| on && seen).zip(labels)) {
                    let (g, c) = if on { (G_CHECK, OK()) } else { (G_X, FAINT()) };
                    ui.label(RichText::new(format!("{g}  {t}")).font(reg(12.0)).color(c));
                }
                ui.end_row();
            }
            for (name, on, what) in [(t!("Direct"), self.me.live, t!("Prise d'antenne")), (t!("Recherches IA"), self.me.ai, t!("Faire des recherches"))] {
                ui.label(RichText::new(name).font(bold(12.5)).color(SOFT()));
                let (g, c) = if on { (G_CHECK, OK()) } else { (G_X, FAINT()) };
                ui.label(RichText::new(format!("{g}  {what}")).font(reg(12.0)).color(c));
                ui.end_row();
            }
        });
        if !self.me.only.is_empty() {
            let names: Vec<&str> = self.cat.playlists.iter().filter(|p| self.me.only.contains(&p.id)).map(|p| p.title.as_str()).collect();
            note(ui, &tf!("Playlists et modèles que vous pouvez modifier ou supprimer : {}", names.join(", ")));
        }
        ui.add_space(4.0);
        note(ui, t!("Ces droits se règlent dans RT One et s'appliquent aussitôt. Sans « Modifier les fiches », leurs propriétés s'ouvrent pour écouter et voir les points de mix."));
    }

    pub fn config_view(&mut self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        let side_w = 196.0;
        let side_rect = area.with_max_x(area.left() + side_w);
        let body_rect = Rect::from_min_max(pos2(side_rect.right() + 14.0, area.top()), area.max);

        ui.painter().rect_filled(side_rect, 10.0, PANEL());
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("cfg_nav").max_rect(side_rect.shrink(10.0)), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            small_label(ui, t!("CONFIGURATION"));
            ui.add_space(4.0);
            for (tab, ic, label) in [
                (Tab::General, G_GEAR, t!("Général")),
                (Tab::Link, glyph(Icon::Antenna), t!("Connexion")),
                (Tab::Sound, glyph(Icon::Headphones), t!("Cartes son")),
                (Tab::Log, glyph(Icon::Props), t!("Log")),
                (Tab::Bug, G_WARNING, t!("Signaler un bug")),
                (Tab::About, G_STAR, t!("À propos")),
            ] {
                let sel = self.cfg_tab == tab;
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                let p = ui.painter();
                if sel || resp.hovered() {
                    p.rect_filled(r, 7.0, if sel { RAISED() } else { CARD() });
                }
                p.text(pos2(r.left() + 18.0, r.center().y), Align2::CENTER_CENTER, ic, icons(16.0), if sel { ACCENT_TEXT() } else { MUTED() });
                left(p, r.with_min_x(r.left() + 34.0), label, if sel { bold(12.5) } else { reg(12.5) }, if sel { TEXT() } else { SOFT() });
                if resp.clicked() {
                    self.cfg_tab = tab;
                }
            }
        });

        let dirty = self.form_dirty();
        let foot = if dirty || matches!(self.cfg_tab, Tab::General | Tab::Link | Tab::Sound | Tab::Log) { 52.0 } else { 0.0 };
        let pages = body_rect.with_max_y(body_rect.bottom() - foot);
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("cfg_body").max_rect(pages), |ui| {
            egui::ScrollArea::vertical().id_salt(("cfg_scroll", self.cfg_tab as u8)).auto_shrink([false, false]).show(ui, |ui| {
                let w = (body_rect.width() - 40.0).clamp(420.0, 620.0);
                let wide = (body_rect.width() - 40.0).clamp(420.0, 760.0);
                match self.cfg_tab {
                    Tab::Link => self.link_page(ui, w),
                    Tab::Sound => self.sound_page(ui, wide),
                    Tab::General => self.general_page(ui, w),
                    Tab::Log => self.log_page(ui, (body_rect.width() - 40.0).clamp(420.0, 980.0)),
                    Tab::Bug => self.bug_page(ui, w),
                    Tab::About => self.about_page(ui, w),
                }
            });
        });
        if foot > 0.0 {
            let bar = body_rect.with_min_y(body_rect.bottom() - foot + 8.0);
            ui.painter().rect_filled(bar, 10.0, PANEL());
            // Relu ici : un clic plus haut a pu tout changer.
            let dirty = self.form_dirty();
            ui.allocate_new_ui(egui::UiBuilder::new().id_salt("cfg_foot").max_rect(bar.shrink2(vec2(12.0, 5.0))), |ui| {
                ui.horizontal_centered(|ui| {
                    let (t, c) = if dirty { (t!("●  Changements non sauvés"), CAUTION()) } else { (t!("Tout est sauvé"), FAINT()) };
                    ui.label(RichText::new(t).font(reg(12.0)).color(c));
                    right(ui, |ui| {
                        if btn(ui, Look::Primary, t!("Sauver"), vec2(120.0, 32.0), dirty).clicked() {
                            self.save_config(false);
                        }
                        if btn(ui, Look::Neutral, t!("Annuler"), vec2(100.0, 32.0), dirty).clicked() {
                            self.reset_form();
                        }
                    });
                });
            });
        }
    }

    fn general_page(&mut self, ui: &mut Ui, w: f32) {
        title(ui, t!("Général"));
        note(ui, t!("L'aperçu est immédiat ; « Sauver » garde ce choix."));
        ui.add_space(8.0);
        let f = &mut self.form;
        card().show(ui, |ui| {
            ui.set_width(w);
            // Dans les deux langues : on doit pouvoir la retrouver sans comprendre celle qui est choisie.
            form(ui, "Langue / Language", |ui| {
                let now = LANGS.iter().find(|l| l.0 == f.lang).unwrap_or(&LANGS[0]);
                egui::ComboBox::from_id_salt("lang").selected_text(now.1).width(220.0).show_ui(ui, |ui| {
                    for (code, name, _) in LANGS {
                        if ui.selectable_label(now.0 == code, name).clicked() {
                            f.lang = code.into();
                        }
                    }
                });
            });
            ui.add_space(8.0);
            form(ui, t!("Couleurs de l'interface"), |ui| theme_picker(ui, &mut f.theme));
            ui.add_space(8.0);
            ui.separator();
            form(ui, t!("Statistiques d'utilisation"), |ui| check(ui, &mut f.usage_stats, t!("Compter cet ordinateur parmi les utilisateurs")));
            note(ui, t!("C'est juste pour savoir combien de personnes utilisent le programme, rien de plus. Une fois par jour, il envoie son nom, sa version, le système (Windows, Mac ou Linux) et si c'est la première fois du mois. Aucun nom de personne, aucun identifiant, rien sur votre radio."));
        });
    }

    fn sound_page(&mut self, ui: &mut Ui, w: f32) {
        title(ui, t!("Cartes son"));
        let mut again = self.live.mic_devices.is_empty();
        // L'entrée choisie s'écoute tout de suite, même avant « Sauver », pour vérifier que c'est la bonne.
        let mic = self.form.mic.clone();
        let (input, bad) = match self.live.mic_vu(&mic) {
            Some(v) => (v, None),
            None => {
                let bad = self.br.one.watch_input(&mic);
                self.mic_watched = true;
                (self.br.one.input_vu(), bad)
            }
        };
        let (back, preview) = (self.live.vu.get().map(db_pos), self.br.one.monitor_vu().map(db_pos));
        card().show(ui, |ui| {
            ui.set_width(w);
            ui.horizontal(|ui| {
                heading(ui, t!("Cartes son de sortie"));
                right(ui, |ui| again |= btn(ui, Look::Neutral, t!("Rafraîchir les cartes"), vec2(0.0, 28.0), true).clicked());
            });
            if again {
                self.live.mic_devices = rt_bricks::audio::input_devices();
                self.live.out_devices = output_devices();
                self.br.one.w.cached_ins.clear();
            }
            let f = &mut self.form;
            device_row(ui, "cfg_live_out", t!("Audio principal (retour Direct N-1)"), &mut f.live_out, &self.live.out_devices, back);
            device_row(ui, "cfg_prev_out", t!("Pré-écoute"), &mut f.preview_out, &self.live.out_devices, preview);
            if same_device(&f.live_out, &f.preview_out) {
                note(ui, t!("Audio principal et pré-écoute utilisent la même carte son : le retour du Direct se coupe automatiquement pendant une pré-écoute, puis revient dès qu'elle s'arrête (s'il était activé)."));
            } else {
                note(ui, t!("Sorties séparées : le retour du Direct et la pré-écoute jouent indépendamment."));
            }
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);
            heading(ui, t!("Cartes d'acquisition (entrées)"));
            device_row(ui, "cfg_mic_in", t!("Micro Direct / enregistreur"), &mut f.mic, &self.live.mic_devices, input.map(db_pos_input));
            form(ui, t!("Mode d'envoi Direct (48 kHz)"), |ui| {
                segmented(ui, &[(false, t!("Mono")), (true, t!("Stéréo"))], &mut f.mic_stereo, 240.0, 2);
            });
            note(ui, t!("Mono : recommandé pour une voix (96 Ko/s). Stéréo : pour une source musicale ou une console externe (192 Ko/s)."));
            if let Some(e) = &bad {
                ui.colored_label(BAD(), e);
            }
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    }

    /// Les radios enregistrées. Un clic sur une ligne montre son compte dessous, « Se connecter » y va.
    fn radio_list(&mut self, ui: &mut Ui, w: f32) -> Option<usize> {
        let (mut go, mut del, mut show) = (None, None, None);
        let now = Form::of(&self.cfg);
        card().show(ui, |ui| {
            ui.set_width(w);
            ui.horizontal(|ui| {
                heading(ui, t!("Mes radios"));
                right(ui, |ui| {
                    if btn(ui, Look::Neutral, &tf!("{G_PLUS}  Ajouter une radio"), vec2(0.0, 28.0), true).clicked() {
                        let user = self.form.radios[self.cfg_radio].user.clone();
                        self.form.radios.push(Radio { user, ..Default::default() });
                        show = Some(self.form.radios.len() - 1);
                    }
                });
            });
            note(ui, t!("Si vous travaillez pour plusieurs radios, enregistrez l'adresse et le compte de chacune, puis passez de l'une à l'autre d'un clic, ici ou en haut à droite."));
            ui.add_space(4.0);
            for (i, r) in self.form.radios.iter().enumerate() {
                let (row, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
                let (sel, active) = (i == self.cfg_radio, i == self.form.radio);
                let linked = active && r.same_link(now.chosen());
                let p = ui.painter();
                p.rect_filled(row, 7.0, if sel { RAISED() } else if resp.hovered() { PANEL() } else { FIELD() });
                let dot = if linked && self.connected { OK() } else if linked && self.want { CAUTION() } else { FAINT() };
                p.circle_filled(pos2(row.left() + 14.0, row.center().y), 4.0, dot);
                let text = row.with_min_x(row.left() + 28.0).with_max_x(row.right() - 170.0);
                let half = row.center().y;
                left(p, text.with_max_y(half + 3.0), r.label(), if sel { bold(12.5) } else { reg(12.5) }, TEXT());
                let to = if r.host.trim().is_empty() { t!("Adresse à remplir").to_string() } else { format!("{}  ·  {}", r.user, crate::client::without_password(&ConnCfg { host: r.host.clone(), port: r.port, ..Default::default() }.base_url()).trim_start_matches("https://")) };
                left(p, text.with_min_y(half - 1.0), &to, reg(11.0), MUTED());
                let tools = row.with_min_x(row.right() - 164.0).shrink2(vec2(6.0, 5.0));
                ui.allocate_new_ui(egui::UiBuilder::new().id_salt(("radio", i)).max_rect(tools), |ui| {
                    right(ui, |ui| {
                        // La radio en cours reste : la supprimer couperait le travail sans prévenir.
                        let tip = if active { t!("La radio en cours ne se supprime pas : connectez-vous d'abord à une autre") } else { t!("Supprimer cette radio de la liste") };
                        if btn(ui, Look::Ghost, G_TRASH, vec2(28.0, 28.0), !active && self.form.radios.len() > 1).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
                            del = Some(i);
                        }
                        let ready = [&r.host, &r.user, &r.token].iter().all(|t| !t.trim().is_empty());
                        if linked && self.connected {
                            ui.label(RichText::new(t!("Connectée")).font(reg(11.5)).color(OK()));
                        } else if btn(ui, Look::Neutral, t!("Se connecter"), vec2(0.0, 28.0), ready).clicked() {
                            go = Some(i);
                        }
                    });
                });
                if resp.clicked() {
                    show = Some(i);
                }
            }
        });
        if let Some(i) = del {
            let f = &mut self.form;
            f.radios.remove(i);
            f.radio -= (f.radio > i) as usize;
            self.cfg_radio -= (self.cfg_radio > i || self.cfg_radio >= f.radios.len()) as usize;
        }
        if let Some(i) = show {
            self.cfg_radio = i;
        }
        go
    }

    fn link_page(&mut self, ui: &mut Ui, w: f32) {
        title(ui, t!("Connexion"));
        note(ui, t!("Dans RT One, ouvrez Configuration > Contrôle à distance, activez le serveur et créez un utilisateur, puis recopiez ici l'adresse, le nom et le mot de passe."));
        ui.add_space(8.0);
        self.cfg_radio = self.cfg_radio.min(self.form.radios.len() - 1);
        let mut go = self.radio_list(ui, w);
        ui.add_space(10.0);
        let dirty = self.form_dirty();
        let mut test = false;
        let at = self.cfg_radio;
        card().show(ui, |ui| {
            ui.set_width(w);
            let r = &mut self.form.radios[at];
            heading(ui, &tf!("Connexion à {}", r.label()));
            ui.add_space(4.0);
            form(ui, t!("Nom de la radio (facultatif)"), |ui| field(ui, &mut r.name, w, t!("Ex. Radio Exemple"), false));
            ui.horizontal(|ui| {
                form(ui, t!("Adresse (LAN, Tailscale ou nom de domaine)"), |ui| field(ui, &mut r.host, w - 110.0, "192.168.1.10", false));
                form(ui, t!("Port"), |ui| ui.add_sized(vec2(90.0, 28.0), egui::DragValue::new(&mut r.port).range(1..=65535)));
            });
            if (ConnCfg { host: r.host.clone(), port: r.port, ..Default::default() }).exposed() {
                ui.colored_label(CAUTION(), t!("Avec « http:// », rien n'est chiffré : le mot de passe et la voix circulent en clair. Retirez-le, ou passez par Tailscale."));
            }
            form(ui, t!("Nom d'utilisateur"), |ui| field(ui, &mut r.user, w, t!("Celui de votre compte dans RT One"), false));
            let enter = form(ui, t!("Mot de passe"), |ui| field(ui, &mut r.token, w, "", true)).lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = ![&r.host, &r.token, &r.user].iter().any(|t| t.trim().is_empty());
            let host = !r.host.trim().is_empty();
            small_label(ui, t!("Le responsable de RT One peut aussi mettre son nom et le jeton d'accès général : il a alors tous les droits."));
            if crate::secret::in_clear() {
                ui.colored_label(CAUTION(), t!("Le coffre de mots de passe de ce système ne répond pas : ce mot de passe est gardé en clair dans les réglages de RT Link."));
            }
            ui.add_space(8.0);
            let here = self.want && at == self.form.radio && !self.moves();
            ui.horizontal(|ui| {
                let label = match (dirty, here) {
                    (true, _) => t!("Sauver et se connecter"),
                    (_, true) => t!("Se reconnecter"),
                    _ => t!("Se connecter"),
                };
                if (btn(ui, Look::Primary, label, vec2(if dirty { 180.0 } else { 130.0 }, 34.0), ready).clicked() || enter) && ready {
                    go = Some(at);
                }
                test = btn(ui, Look::Neutral, t!("Tester l'adresse"), vec2(130.0, 34.0), host).clicked();
                if here && btn(ui, Look::Ghost, t!("Se déconnecter"), vec2(0.0, 34.0), true).clicked() {
                    self.ask(Next::Disconnect);
                }
            });
            if self.msg_bad {
                ui.add_space(4.0);
                ui.label(RichText::new(&self.msg).font(reg(12.0)).color(BAD()));
            }
        });
        ui.add_space(10.0);
        card().show(ui, |ui| {
            ui.set_width(w);
            check(ui, &mut self.form.auto, t!("Se connecter à l'ouverture du programme, à la dernière radio utilisée"));
        });
        ui.add_space(10.0);
        if self.connected {
            card().show(ui, |ui| {
                ui.set_width(w);
                self.account_card(ui);
            });
            ui.add_space(10.0);
        }
        card().show(ui, |ui| {
            ui.set_width(w);
            heading(ui, t!("Depuis l'extérieur"));
            note(ui, t!("Par Internet, chiffrez la liaison : écrivez l'adresse avec « https:// » et le port de RT One (ex. https://maradio.be:9420), ou passez par Tailscale ou WireGuard. Sans cela, le mot de passe et la voix circulent en clair. Si « Certificat reconnu » est activé dans RT One, écrivez seulement « https:// » et son adresse IP publique, sans port."));
        });
        if !self.form.certs.is_empty() {
            ui.add_space(10.0);
            card().show(ui, |ui| {
                ui.set_width(w);
                heading(ui, t!("Certificats acceptés"));
                note(ui, t!("Ceux que RT One a fabriqués lui-même, chacun pour sa radio. Un certificat retiré sera de nouveau demandé à la prochaine connexion."));
                let mut gone = None;
                for (i, c) in self.form.certs.iter().enumerate() {
                    let (at, print) = c.split_once(' ').unwrap_or(("", c));
                    ui.horizontal(|ui| {
                        if btn(ui, Look::Ghost, G_TRASH, vec2(28.0, 28.0), true).on_hover_text(t!("Ne plus accepter ce certificat")).clicked() {
                            gone = Some(i);
                        }
                        ui.label(RichText::new(at).font(bold(12.0)).color(TEXT()));
                        let short: String = print.chars().take(23).collect();
                        ui.label(RichText::new(format!("{short}…")).font(mono(11.0)).color(MUTED())).on_hover_text(print);
                    });
                }
                if let Some(i) = gone {
                    self.form.certs.remove(i);
                }
            });
        }
        if let Some(i) = go {
            self.go_radio(i);
        } else if test {
            self.say(t!("Essai de l'adresse..."));
            let r = self.form.radios[at].clone();
            self.api.ping(&ConnCfg { host: r.host, port: r.port, ..self.cfg.clone() });
        }
    }

    fn log_page(&mut self, ui: &mut Ui, w: f32) {
        title(ui, t!("Log"));
        card().show(ui, |ui| {
            ui.set_width(w);
            heading(ui, t!("Journal de diagnostic (logs)"));
            check(ui, &mut self.form.log, t!("Enregistrer un fichier de log par journée"));
            note(ui, t!("Connexions, demandes à RT One, envois, direct, cartes son et plantages y sont notés avec l'heure. Les erreurs sont toujours gardées. Votre mot de passe n'y figure jamais."));
            ui.add_space(4.0);
            keep_days(ui, t!("Garder les journaux"), &mut self.form.keep_logs);
            keep_days(ui, t!("Garder les voix enregistrées sur ce PC"), &mut self.form.keep_voices);
            note(ui, t!("Les fichiers plus anciens sont supprimés à l'ouverture de RT Link. Une voix qui attend encore son envoi reste."));
            ui.add_space(4.0);
            small_label(ui, &tf!("Dossier : {}", logger::logs_dir().display()));
        });
        ui.add_space(10.0);

        let (file_id, cat_id) = (egui::Id::new("cfg_log_file"), egui::Id::new("cfg_log_cat"));
        let mut file: String = ui.data(|d| d.get_temp(file_id).unwrap_or_default());
        let mut cat: String = ui.data(|d| d.get_temp(cat_id).unwrap_or_default());
        let name = |f: &str| f.rsplit(['/', '\\']).next().unwrap_or(f).to_string();
        card().show(ui, |ui| {
            ui.set_width(w);
            heading(ui, t!("Journal d'erreurs"));
            let entries = if file.is_empty() {
                logger::displayed_errors()
            } else {
                // Relu au plus toutes les deux secondes : la page se redessine en continu.
                type Read = (String, f64, std::sync::Arc<Vec<logger::ErrorEntry>>);
                let (id, now) = (egui::Id::new("cfg_log_read"), ui.input(|i| i.time));
                let kept = ui.data(|d| d.get_temp::<Read>(id)).filter(|(f, t, _)| *f == file && now - t < 2.0);
                let read = kept.map(|k| k.2).unwrap_or_else(|| {
                    let l = std::sync::Arc::new(logger::read_error_log_file(std::path::Path::new(&file)));
                    ui.data_mut(|d| d.insert_temp::<Read>(id, (file.clone(), now, l.clone())));
                    l
                });
                read.to_vec()
            };
            let shown: Vec<_> = entries.iter().filter(|e| cat.is_empty() || e.category.eq_ignore_ascii_case(&cat)).collect();
            ui.horizontal_wrapped(|ui| {
                const NOW: &str = k!("En direct (affichage)");
                egui::ComboBox::from_id_salt("cfg_log_file_combo").selected_text(if file.is_empty() { tr(NOW).into() } else { name(&file) }).width(230.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut file, String::new(), tr(NOW));
                    for f in logger::error_log_files() {
                        let f = f.to_string_lossy().to_string();
                        let n = name(&f);
                        ui.selectable_value(&mut file, f, n);
                    }
                });
                const ALL: &str = k!("Toutes les catégories");
                egui::ComboBox::from_id_salt("cfg_log_cat_combo").selected_text(if cat.is_empty() { tr(ALL) } else { &cat }.to_string()).width(150.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut cat, String::new(), tr(ALL));
                    for c in ["ERROR", "WARN"] {
                        ui.selectable_value(&mut cat, c.to_string(), c);
                    }
                });
                if btn(ui, Look::Ghost, &tf!("{G_BROOM}  Purger l'affichage"), vec2(0.0, 30.0), file.is_empty() && !entries.is_empty())
                    .on_hover_text(t!("Vide uniquement la liste affichée. Le fichier enregistré sur le disque n'est pas supprimé."))
                    .clicked()
                {
                    logger::clear_displayed_errors();
                }
                if btn(ui, Look::Neutral, &tf!("{G_FOLDER}  Ouvrir le dossier"), vec2(0.0, 30.0), true).clicked() {
                    crate::bug_report::open_logs_folder();
                }
                if btn(ui, Look::Neutral, &tf!("{G_IMPORT}  Exporter..."), vec2(0.0, 30.0), !shown.is_empty()).clicked() {
                    let out: String = shown.iter().map(|e| format!("[{} {}] [{}] {}\n", e.date, e.time, e.category, e.message)).collect();
                    rt_bricks::pick::new("log").add_filter(t!("Log"), &["log", "txt"]).set_file_name("rt-link-errors-export.log").write(move |p| match std::fs::write(p, out) {
                        Ok(()) => tf!("Log exporté : {}", p.display()),
                        Err(e) => tf!("Erreur d'export : {e}"),
                    });
                }
            });
            ui.add_space(4.0);
            small_label(ui, &tf!("{} entrée(s) affichée(s)", shown.len()));
            ui.add_space(4.0);
            egui::Frame::none().fill(FIELD()).rounding(8.0).inner_margin(egui::Margin::same(10.0)).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("cfg_log_scroll").max_height(320.0).auto_shrink([false, false]).show(ui, |ui| {
                    if shown.is_empty() {
                        note(ui, t!("Aucune erreur à afficher."));
                    }
                    // Les plus récentes en haut.
                    for e in shown.iter().rev() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(RichText::new(format!("{} {}", e.date, e.time)).font(mono(11.0)).color(MUTED()));
                            ui.label(RichText::new(&e.category).font(bold(11.0)).color(if e.category == "ERROR" { BAD() } else { CAUTION() }));
                            ui.label(RichText::new(&e.message).font(reg(12.0)).color(TEXT()));
                        });
                    }
                });
            });
        });
        ui.data_mut(|d| {
            d.insert_temp(file_id, file);
            d.insert_temp(cat_id, cat);
        });
    }

    fn bug_page(&mut self, ui: &mut Ui, w: f32) {
        title(ui, t!("Signaler un bug / Contacter"));
        note(ui, t!("Décrivez le problème rencontré et choisissez le jour où il s'est produit. RT Link peut joindre les journaux de diagnostic de ce jour-là, et d'aucun autre, pour faciliter l'analyse."));
        ui.add_space(8.0);
        let logging = self.cfg.log;
        let br = &mut self.bug;
        let busy = br.sending();
        card().show(ui, |ui| {
            ui.set_width(w);
            form(ui, t!("Votre nom ou radio (optionnel)"), |ui| field(ui, &mut br.name, 380.0, t!("Ex. Radio Exemple"), false));
            form(ui, t!("E-mail pour vous répondre (optionnel)"), |ui| field(ui, &mut br.email, 380.0, t!("Ex. contact@maradio.fr"), false));
            form(ui, t!("Jour du problème (obligatoire)"), |ui| {
                ui.horizontal(|ui| {
                    date_edit(ui, "bug_day", &mut br.day, 170.0, t!("AAAA-MM-JJ"));
                    let today = Local::now().date_naive();
                    for (label, day) in [(t!("Aujourd'hui"), Some(today)), (t!("Hier"), today.pred_opt())] {
                        if push(ui, label) {
                            br.day = day.unwrap_or(today).to_string();
                        }
                    }
                });
            });
            form(ui, t!("Heure approximative (optionnelle)"), |ui| {
                field(ui, &mut br.time, 110.0, "HH:MM", false);
            });
            ui.add_space(4.0);
            small_label(ui, t!("Description du problème"));
            ui.add_enabled(
                !busy,
                egui::TextEdit::multiline(&mut br.description)
                    .desired_width(w - 16.0)
                    .desired_rows(6)
                    .hint_text(t!("Expliquez ce qui s'est passé, ce que vous faisiez juste avant et si le problème se reproduit…")),
            );
            ui.add_space(6.0);
            let logs = br.picked().map(|d| (d.format("%d/%m/%Y"), crate::bug_report::log_files_seen(d)));
            let label = match &logs {
                Some((day, (count, bytes))) if *count > 0 => tf!("Joindre les journaux de diagnostic du {} (.zip) — {} fichier(s), {}", day, count, crate::updater::format_size(*bytes)),
                _ => t!("Joindre les journaux de diagnostic de ce jour-là (.zip)").to_string(),
            };
            check(ui, &mut br.include_logs, &label);
            if br.include_logs && logs.is_some_and(|l| l.1 .0 == 0) {
                ui.colored_label(CAUTION(), t!("Aucun journal pour ce jour : le rapport partira sans."));
            }
            ui.horizontal(|ui| {
                if push(ui, &tf!("{G_FOLDER}  Ouvrir le dossier des logs")) {
                    crate::bug_report::open_logs_folder();
                }
                if !logging {
                    small_label(ui, t!("(Journalisation actuellement désactivée dans Log)"));
                }
            });
            ui.add_space(10.0);
            let label = if busy { t!("Envoi en cours…").to_string() } else { tf!("{G_CHECK}  Envoyer le rapport") };
            if btn(ui, Look::Primary, &label, vec2(0.0, 36.0), !busy).clicked() {
                br.send();
            }
            match &br.state {
                BugState::Idle => {}
                BugState::Sending => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        small_label(ui, t!("Compression des logs et envoi vers radiotools.be…"));
                    });
                }
                BugState::Sent(m) => _ = ui.colored_label(OK(), format!("{G_CHECK}  {m}")),
                BugState::Error(e) => _ = ui.colored_label(BAD(), e),
            }
        });
    }

    fn about_page(&mut self, ui: &mut Ui, w: f32) {
        title(ui, t!("À propos de RT Link"));
        card().show(ui, |ui| {
            ui.set_width(w);
            let big = |ui: &mut Ui, t: &str| _ = ui.label(RichText::new(t).font(bold(13.5)).color(TEXT()));
            form(ui, t!("Application"), |ui| big(ui, "RT Link"));
            form(ui, t!("Version installée"), |ui| big(ui, &display_version(CURRENT_VERSION)));
            form(ui, t!("Auteur"), |ui| big(ui, t!("Projet réalisé par Mr Mazure")));
        });
        ui.add_space(10.0);
        card().show(ui, |ui| {
            ui.set_width(w);
            heading(ui, t!("Remerciements"));
            note(ui, t!("Merci à Cédric Rocky."));
        });
        ui.add_space(10.0);
        card().show(ui, |ui| {
            ui.set_width(w);
            heading(ui, t!("Composants et dépendances"));
            note(ui, t!("RT Link s'appuie sur les outils et bibliothèques open-source suivants :"));
            ui.add_space(4.0);
            for (cat, list) in [
                (t!("Langage & interface"), "Rust  ·  egui  ·  eframe"),
                (t!("Audio & formats"), "FFmpeg  ·  rodio  ·  Signalsmith Stretch (via rt-bricks)"),
                (t!("Réseau & données"), "ureq  ·  rustls  ·  keyring  ·  serde  ·  serde_json  ·  zip  ·  chrono  ·  image  ·  rfd"),
                (t!("Polices & icônes"), "Barlow  ·  IBM Plex Mono  ·  Phosphor Icons"),
            ] {
                form(ui, cat, |ui| {
                    ui.label(RichText::new(list).font(reg(12.0)).color(SOFT()));
                });
            }
        });
        ui.add_space(10.0);
        card().show(ui, |ui| {
            ui.set_width(w);
            heading(ui, t!("Mises à jour"));
            note(ui, t!("RT Link vérifie automatiquement au démarrage si une version plus récente est disponible sur le serveur. Vous pouvez également lancer une recherche ici."));
            ui.add_space(6.0);
            let busy = self.updater.running();
            let label = if busy { t!("Recherche en cours…") } else { t!("Rechercher une mise à jour") };
            if btn(ui, Look::Primary, &format!("{G_REFRESH}  {label}"), vec2(0.0, 34.0), !busy).clicked() {
                self.updater.check(true);
            }
            ui.add_space(8.0);
            match &self.updater.state {
                UpdateState::Idle => small_label(ui, t!("Aucune vérification effectuée pour le moment.")),
                UpdateState::Checking => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        small_label(ui, t!("Consultation du serveur radiotools.be…"));
                    });
                }
                UpdateState::UpToDate { checked_at } => _ = ui.colored_label(OK(), tf!("{G_CHECK}  Vous utilisez la dernière version (vérifié à {checked_at}).")),
                UpdateState::Available { info, checked_at } => {
                    ui.colored_label(ACCENT_TEXT(), tf!("Nouvelle version disponible : {} (vérifié à {checked_at})", display_version(&info.version)));
                    small_label(ui, &info.details());
                    info.print(ui);
                    ui.add_space(4.0);
                    if btn(ui, Look::Primary, t!("Télécharger la mise à jour"), vec2(0.0, 34.0), true).clicked() {
                        crate::updater::open_download(&info.url);
                    }
                }
                UpdateState::Error(e) => _ = ui.colored_label(BAD(), tf!("Impossible de vérifier les mises à jour : {e}")),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Shot;

    /// Rien ne s'applique avant « Sauver » ; la carte choisie tient ensuite, partout.
    #[test]
    fn cartes_sauvees_par_le_bouton() {
        // Le même dossier d'essai que celui du chat : ces essais tournent en même temps.
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-chat"));
        let mut a = App::new(egui::Context::default(), Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        // Pas ceux laissés par un essai précédent.
        a.cfg = ConnCfg::default();
        a.reset_form();
        a.form.mic = "Carte 2".into();
        a.form.preview_out = "Casque".into();
        assert!(a.form_dirty() && a.cfg.rec.mic != "Carte 2");
        a.reset_form();
        assert!(!a.form_dirty());
        a.form.mic = "Carte 2".into();
        assert!(a.save_config(false));
        // Les fenêtres reprises de RT One remettaient leur propre réglage à l'image suivante.
        let _ = a.api.ctx().clone().run(Default::default(), |ctx| a.brick_windows(ctx));
        assert_eq!(a.cfg.rec.mic, "Carte 2");
        assert_eq!(a.live.mic_device, "Carte 2");
        assert_eq!(a.br.one.db.settings.input_device, "Carte 2");
        assert!(!a.form_dirty() && !a.want);
    }
    /// Changer de radio ne laisse rien partir chez la mauvaise : ce qui est ouvert demande d'abord, et rien de l'ancienne ne reste.
    #[test]
    fn autre_radio() {
        std::env::set_var("APPDATA", std::env::temp_dir().join("rtlink-chat"));
        let mut a = App::new(egui::Context::default(), Shot { path: Some(String::new()), ..Default::default() });
        a.disconnect();
        let radio = |n: &str, port| Radio { name: n.into(), host: "127.0.0.1".into(), port, user: "Léa".into(), token: "x".into(), ..Default::default() };
        a.cfg = ConnCfg::default();
        a.cfg.choose(vec![radio("Un", 1), radio("Deux", 2)], 0);
        a.reset_form();
        a.want = true;
        // Remplir une autre fiche ne change pas de radio.
        a.form.radios[1].name = "Deux FM".into();
        assert!(a.save_config(false) && a.cfg.port == 1 && a.cfg.radios[1].name == "Deux FM");
        // Une playlist ouverte et modifiée : la question d'abord ; « Annuler » ne change rien.
        a.ple.new_list("Scheduled");
        a.ple.edit.as_mut().unwrap()["title"] = "En cours".into();
        assert!(a.ple.dirty());
        a.go_radio(1);
        assert!(matches!(a.confirm, Some(crate::app::Confirm::Discard(Next::Radio(_)))) && a.cfg.port == 1 && a.ple.dirty());
        a.confirm = None;
        a.stay_here();
        assert!(!a.form_dirty() && a.form.radio == 0);
        // L'adresse de celle-ci corrigée, puis « Annuler » : la question ne revient pas en boucle.
        a.form.radios[0].port = 7;
        assert!(a.save_config(false) && a.confirm.is_some());
        a.confirm = None;
        a.stay_here();
        assert!(a.settings_later && a.form.radios[0].port == 7 && a.cfg.port == 1);
        a.reset_form();
        // Abandonnée : l'autre radio, sans playlist ni choix de la première.
        a.lib.picks.ids.insert(12);
        a.go_radio(1);
        a.confirm = None;
        a.run(Next::Radio(true));
        assert!(a.want && a.cfg.port == 2 && a.cfg.radio == 1 && a.ple.edit.is_none() && a.lib.picks.ids.is_empty() && !a.form_dirty());
        assert_eq!(ConnCfg::load().0.port, 2);
        a.disconnect();
    }
}
