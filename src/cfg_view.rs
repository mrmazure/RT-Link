//! Configuration, disposée comme celle de RT One : pages à gauche, réglages au milieu, Annuler et Sauver en bas.

use crate::app::{App, Confirm, Done};
use crate::audio::{from_gain_db, gain_db, Ask, MAX_LINES};
use crate::config::{Account, AlertWhen, DEFAULT_DEVICE, NONE_DEVICE};
use crate::dsp::{eq_curve, DspConfig, Strength};
use crate::i18n::{tr, LANGS};
use crate::media::lock;
use crate::secret;
use crate::sip::Reg;
use crate::theme::*;
use crate::updater::{display_version, UpdateState, CURRENT_VERSION};
use crate::views::{app_logo, reg_color, reg_pill};
use egui::{pos2, vec2, Rect, RichText, ScrollArea, Sense, Stroke, Ui};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CfgPage {
    General,
    Accounts,
    Audio,
    Dsp,
    Alert,
    Log,
    Backup,
    Sip,
    About,
}

pub const PAGES: [(CfgPage, &str, &str); 9] = [
    (CfgPage::General, k!("Général"), G_GEAR),
    (CfgPage::Accounts, k!("Comptes VoIP"), G_PHONE),
    (CfgPage::Audio, k!("Audio"), G_HEADPHONES),
    (CfgPage::Dsp, k!("Traitement antenne"), G_SLIDERS),
    (CfgPage::Alert, k!("Alertes d'appel"), G_BELL),
    (CfgPage::Log, k!("Journal des appels"), G_HISTORY),
    (CfgPage::Backup, k!("Sauvegarde"), G_SAVE),
    (CfgPage::Sip, k!("Diagnostic SIP"), G_LIST),
    (CfgPage::About, k!("À propos"), G_INFO),
];

const DAYS: [(u32, &str); 8] = [(7, k!("7 jours")), (30, k!("30 jours")), (90, k!("3 mois")), (180, k!("6 mois")), (365, k!("1 an")), (730, k!("2 ans")), (1825, k!("5 ans")), (0, k!("Sans limite"))];
const EVERY: [(u32, &str); 7] = [(1, k!("Toutes les heures")), (6, k!("Toutes les 6 heures")), (12, k!("Toutes les 12 heures")), (24, k!("Tous les jours")), (72, k!("Tous les 3 jours")), (168, k!("Toutes les semaines")), (720, k!("Tous les mois"))];

/// Liste de choix ; une valeur écrite à la main dans le fichier reste affichée telle quelle.
fn combo(ui: &mut Ui, id: &str, items: &[(u32, &'static str)], cur: &mut u32, unit: &str) {
    let own = format!("{cur} {unit}");
    let text = items.iter().find(|x| x.0 == *cur).map_or(own.as_str(), |x| tr(x.1));
    egui::ComboBox::from_id_salt(id).selected_text(text).width(260.0).show_ui(ui, |ui| {
        for (v, l) in items {
            ui.selectable_value(cur, *v, tr(l));
        }
    });
}

fn slider(ui: &mut Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, unit: &str, digits: usize) {
    form(ui, label, |ui| {
        ui.spacing_mut().slider_width = 260.0;
        ui.add(egui::Slider::new(v, range).suffix(format!(" {unit}")).max_decimals(digits).min_decimals(digits))
    });
}

fn gain(ui: &mut Ui, label: &str, v: &mut f32) {
    let mut d = gain_db(*v);
    let before = d;
    form(ui, label, |ui| {
        ui.spacing_mut().slider_width = 260.0;
        ui.add(egui::Slider::new(&mut d, -40.0..=12.0).custom_formatter(|x, _| if x <= -40.0 { t!("coupé").into() } else { format!("{x:+.1} dB") }).custom_parser(|s| s.trim().trim_end_matches("dB").trim().replace(',', ".").parse().ok()));
    });
    // Réécrit seulement si on y touche : l'arrondi ne doit pas passer pour un changement.
    if d != before {
        *v = from_gain_db(d);
    }
}

impl App {
    pub fn config_view(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            title(ui, t!("Configuration"));
            small_label(ui, PAGES.iter().find(|p| p.0 == self.page).map_or("", |p| tr(p.1)));
        });
        ui.add_space(6.0);
        let area = ui.available_rect_before_wrap();
        let nav = Rect::from_min_size(area.min, vec2(220.0, area.height()));
        let page = Rect::from_min_max(pos2(nav.right(), area.top()), area.max);
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("cfg_nav").max_rect(nav), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.set_width(208.0);
            ScrollArea::vertical().id_salt("cfg_nav").auto_shrink([false, false]).show(ui, |ui| {
                for (p, l, g) in PAGES {
                    let bad = p == CfgPage::Accounts && self.cfg.accounts.iter().any(|a| a.usable() && self.reg(a.id).0 == Reg::Error);
                    if crate::views::nav_row(ui, g, tr(l), self.page == p, bad.then_some((0, BAD())), 42.0) {
                        self.page = p;
                    }
                }
            });
        });
        let foot = 60.0;
        let before = (self.draft.theme.clone(), self.draft.lang.clone(), self.draft.audio.clone(), self.draft.dsp.clone());
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("cfg_page").max_rect(page.with_max_y(page.bottom() - foot)), |ui| {
            ScrollArea::vertical().id_salt(("cfg", self.page as u8)).auto_shrink([false, false]).show(ui, |ui| {
                card().show(ui, |ui| {
                    let w = (page.width() - 44.0).min(760.0);
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing.y = 9.0;
                    match self.page {
                        CfgPage::General => self.page_general(ui),
                        CfgPage::Accounts => self.page_accounts(ui, w),
                        CfgPage::Audio => self.page_audio(ui, w),
                        CfgPage::Dsp => self.page_dsp(ui, w),
                        CfgPage::Alert => self.page_alert(ui),
                        CfgPage::Log => self.page_log(ui),
                        CfgPage::Backup => self.page_backup(ui, w),
                        CfgPage::Sip => self.page_sip(ui, w),
                        CfgPage::About => self.page_about(ui),
                    }
                });
            });
        });
        // S'entend et se voit tout de suite, avant même « Sauver ».
        if before != (self.draft.theme.clone(), self.draft.lang.clone(), self.draft.audio.clone(), self.draft.dsp.clone()) {
            self.preview(ui.ctx());
        }
        let bar = page.with_min_y(page.bottom() - foot + 8.0);
        ui.painter().rect_filled(bar, 10.0, PANEL());
        let dirty = self.dirty();
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("cfg_foot").max_rect(bar.shrink2(vec2(12.0, 5.0))), |ui| {
            ui.horizontal_centered(|ui| {
                let (msg, col) = if dirty { (t!("●  Changements non sauvés"), WARN()) } else { (t!("Tout est sauvé"), FAINT()) };
                ui.label(RichText::new(msg).font(reg(12.0)).color(col));
                right(ui, |ui| {
                    if btn(ui, Look::Primary, t!("Sauver"), vec2(130.0, 40.0), dirty).clicked() {
                        self.save_draft(ui.ctx());
                    }
                    if btn(ui, Look::Neutral, t!("Annuler"), vec2(110.0, 40.0), dirty).on_hover_text(t!("Revient aux réglages du dernier « Sauver »")).clicked() {
                        self.cancel_draft(ui.ctx());
                    }
                });
            });
        });
    }

    fn page_general(&mut self, ui: &mut Ui) {
        let d = &mut self.draft;
        // Dans les deux langues : on doit pouvoir la retrouver sans comprendre celle qui est choisie.
        form(ui, "Langue / Language", |ui| {
            let now = LANGS.iter().find(|l| l.0 == d.lang).unwrap_or(&LANGS[0]);
            egui::ComboBox::from_id_salt("lang").selected_text(now.1).width(220.0).show_ui(ui, |ui| {
                for (code, name, _) in LANGS {
                    if ui.selectable_label(now.0 == code, name).clicked() {
                        d.lang = code.into();
                    }
                }
            });
        });
        form(ui, t!("Couleurs de l'interface"), |ui| theme_picker(ui, &mut d.theme));
        ui.separator();
        form(ui, t!("Nom de la station"), |ui| field(ui, &mut d.station, 360.0, t!("Affiché au-dessus de l'horloge"), false));
        form(ui, t!("Nombre de lignes"), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for n in 1..=MAX_LINES {
                    if btn(ui, if d.line_count == n { Look::Primary } else { Look::Neutral }, &n.to_string(), vec2(44.0, 40.0), true).clicked() {
                        d.line_count = n;
                    }
                }
            });
        });
        note(ui, t!("Combien d'appels le standard peut prendre en même temps. Vérifiez que votre abonnement VoIP en permet autant."));
        ui.separator();
        if d.audio.off_air_enabled {
            check(ui, &mut d.auto_hold_previous_off_air, t!("Mettre en attente l'auditeur précédent quand je parle à un autre hors antenne"));
        }
        check(ui, &mut d.flash_border_on_ring, t!("Faire clignoter le bord de la fenêtre quand un appel sonne"));
        ui.separator();
        heading(ui, t!("S'exercer"));
        note(ui, t!("Fait arriver un faux auditeur, sans téléphone ni compte. Il parle d'une voix de synthèse et n'entre pas dans le journal."));
        if btn(ui, Look::Neutral, t!("Lancer un appel d'essai"), vec2(0.0, 40.0), true).clicked() {
            self.test_call();
        }
        ui.separator();
        form(ui, t!("Statistiques d'utilisation"), |ui| check(ui, &mut self.draft.usage_stats, t!("Compter cet ordinateur parmi les utilisateurs")));
        note(ui, t!("C'est juste pour savoir combien de personnes utilisent le programme, rien de plus. Une fois par jour, il envoie son nom, sa version, le système (Windows, Mac ou Linux) et si c'est la première fois du mois. Aucun nom de personne, aucun identifiant, rien sur votre radio."));
    }

    fn page_accounts(&mut self, ui: &mut Ui, w: f32) {
        heading(ui, t!("Comptes utilisés par défaut"));
        if self.draft.accounts.is_empty() {
            note(ui, t!("Ajoutez un compte VoIP pour recevoir et passer des appels. Votre opérateur donne le serveur, l'identifiant et le mot de passe."));
        } else {
            let names: Vec<(u64, String)> = self.draft.accounts.iter().map(|a| (a.id, a.label())).collect();
            let pick = |ui: &mut Ui, id: &str, cur: &mut Option<u64>, none: &str| {
                let text = cur.and_then(|c| names.iter().find(|n| n.0 == c)).map_or(none, |n| n.1.as_str());
                egui::ComboBox::from_id_salt(id).selected_text(text).width(w / 2.0 - 24.0).show_ui(ui, |ui| {
                    ui.selectable_value(cur, None, none);
                    for (i, n) in &names {
                        ui.selectable_value(cur, Some(*i), n);
                    }
                });
            };
            let d = &mut self.draft;
            ui.horizontal(|ui| {
                form(ui, t!("Appels entrants"), |ui| pick(ui, "in", &mut d.incoming, t!("Tous les comptes")));
                ui.add_space(12.0);
                form(ui, t!("Appels sortants"), |ui| pick(ui, "out", &mut d.outgoing, t!("Le premier compte actif")));
            });
            match d.incoming {
                Some(_) if names.len() > 1 => note(ui, t!("Seul ce compte fait sonner le standard. Les appels vers les autres comptes entendent « occupé ».")),
                _ => note(ui, t!("Pour appeler, un autre compte peut toujours être choisi sur la page Clavier.")),
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            heading(ui, t!("Comptes"));
            right(ui, |ui| {
                if btn(ui, Look::Neutral, t!("Ajouter un compte"), vec2(0.0, 38.0), true).clicked() {
                    let id = self.draft.accounts.iter().chain(&self.cfg.accounts).map(|a| a.id).max().unwrap_or(0) + 1;
                    let n = self.draft.accounts.len() as u16;
                    // Chacun ses ports : deux comptes ouverts ensemble ne se gênent pas.
                    self.draft.accounts.push(Account { id, local_port: 5062 + 10 * n, rtp_port_start: 16_000 + 200 * n, ..Default::default() });
                    self.account_open = Some(id);
                    self.show_password = false;
                }
            });
        });
        let mut drop = None;
        for k in 0..self.draft.accounts.len() {
            let id = self.draft.accounts[k].id;
            let (state, why) = self.reg(id);
            // L'état affiché est celui des réglages sauvés.
            let saved = self.cfg.account(id).is_some_and(|a| a.usable());
            let open = self.account_open == Some(id);
            let (r, resp) = ui.allocate_exact_size(vec2(w, 52.0), Sense::click());
            let a = &mut self.draft.accounts[k];
            let p = ui.painter().clone();
            p.rect_filled(r, 8.0, if resp.hovered() || open { RAISED() } else { CARD() });
            p.circle_filled(pos2(r.left() + 18.0, r.center().y), 5.0, if saved { reg_color(state) } else { FAINT() });
            left(&p, Rect::from_min_max(r.min + vec2(30.0, 6.0), pos2(r.right() - 40.0, r.center().y + 2.0)), &a.label(), bold(13.0), TEXT());
            let sub = if a.server.is_empty() { t!("à remplir").to_string() } else { tf!("{} chez {}", a.username, a.server) };
            left(&p, Rect::from_min_max(pos2(r.left() + 30.0, r.center().y), r.max - vec2(40.0, 5.0)), &sub, reg(11.5), MUTED());
            p.text(pos2(r.right() - 20.0, r.center().y), egui::Align2::CENTER_CENTER, if open { "\u{e13c}" } else { "\u{e136}" }, reg(14.0), MUTED());
            if resp.clicked() {
                self.account_open = if open { None } else { Some(id) };
                self.show_password = false;
            }
            if !open {
                continue;
            }
            egui::Frame::none().fill(CARD()).rounding(8.0).inner_margin(egui::Margin::same(14.0)).show(ui, |ui| {
                let w = w - 28.0;
                let half = (w - 12.0) / 2.0;
                ui.set_width(w);
                ui.horizontal(|ui| {
                    check(ui, &mut a.enabled, t!("Compte actif"));
                    right(ui, |ui| if saved { reg_pill(ui, state, &why) });
                });
                let two = |ui: &mut Ui, a: &mut dyn FnMut(&mut Ui), b: &mut dyn FnMut(&mut Ui)| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        a(ui);
                        b(ui);
                    });
                };
                form(ui, t!("Nom du compte dans RT Voip"), |ui| field(ui, &mut a.name, w, t!("Ligne antenne"), false));
                form(ui, t!("Serveur SIP"), |ui| field(ui, &mut a.server, w, t!("sip.operateur.fr"), false));
                two(ui, &mut |ui| drop_in(form(ui, t!("Identifiant"), |ui| field(ui, &mut a.username, half, t!("Numéro ou nom d'utilisateur"), false))), &mut |ui| {
                    form(ui, t!("Mot de passe"), |ui| {
                        // Chiffré par un autre ordinateur : rien à montrer, il faut l'entrer de nouveau.
                        if a.password.starts_with(secret::MARK) {
                            let mut new = String::new();
                            if field(ui, &mut new, half, t!("À entrer de nouveau"), true).changed() {
                                a.password = new;
                            }
                        } else {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                field(ui, &mut a.password, half - 74.0, t!("Mot de passe"), !self.show_password);
                                if btn(ui, Look::Ghost, if self.show_password { t!("Cacher") } else { t!("Voir") }, vec2(70.0, 32.0), true).clicked() {
                                    self.show_password = !self.show_password;
                                }
                            });
                        }
                    });
                });
                two(ui, &mut |ui| drop_in(form(ui, t!("Identifiant de connexion, s'il est différent"), |ui| field(ui, &mut a.auth_user, half, t!("Laisser vide en général"), false))), &mut |ui| {
                    drop_in(form(ui, t!("Nom affiché chez la personne appelée"), |ui| field(ui, &mut a.display_name, half, t!("Studio Radio"), false)))
                });
                egui::CollapsingHeader::new(RichText::new(t!("Réglages avancés")).font(reg(12.5)).color(SOFT())).id_salt(("adv", id)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 9.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        form(ui, t!("Port du serveur"), |ui| ui.add(egui::DragValue::new(&mut a.port).range(1..=65_535)));
                        form(ui, t!("Port local"), |ui| ui.add(egui::DragValue::new(&mut a.local_port).range(1024..=65_000)));
                        form(ui, t!("Premier port du son"), |ui| ui.add(egui::DragValue::new(&mut a.rtp_port_start).range(1024..=64_000)));
                        form(ui, t!("Renouveler la connexion"), |ui| ui.add(egui::DragValue::new(&mut a.register_expires).range(60..=3600).suffix(" s")));
                    });
                    form(ui, t!("Codec préféré"), |ui| {
                        let mut mu = a.codec == "PCMU";
                        if segmented(ui, &[(false, t!("G.711 A (Europe)")), (true, t!("G.711 µ (Amérique, Japon)"))], &mut mu, 400.0) {
                            a.codec = if mu { "PCMU" } else { "PCMA" }.into();
                        }
                    });
                    check(ui, &mut a.public_contact, t!("Annoncer l'adresse publique de la box"));
                    note(ui, t!("À essayer seulement si le compte est connecté mais que les appels n'arrivent pas, ou restent muets."));
                    check(ui, &mut a.any_source, t!("Accepter les appels qui ne viennent pas du serveur de l'opérateur"));
                    note(ui, t!("À cocher seulement si RT Voip signale des appels ignorés qui étaient vrais. Sinon, n'importe qui sur internet pourrait faire sonner le standard."));
                });
                ui.horizontal(|ui| {
                    if btn(ui, Look::Ghost, t!("Retirer ce compte"), vec2(0.0, 36.0), true).clicked() {
                        drop = Some(id);
                    }
                });
            });
        }
        if let Some(id) = drop {
            self.confirm = Some(Confirm::DropAccount(id));
        }
        ui.add_space(2.0);
        if !secret::available() {
            ui.colored_label(WARN(), t!("Le coffre de mots de passe du système est indisponible : les mots de passe sont écrits en clair sur ce PC et dans les sauvegardes."));
        } else {
            note(ui, t!("Les mots de passe sont chiffrés, avec une clé gardée par le système de cet ordinateur. Ils ne se lisent que sur cet ordinateur."));
        }
    }

    fn page_audio(&mut self, ui: &mut Ui, w: f32) {
        let st = lock(&self.audio.status).clone();
        if !st.listed {
            // Une seule demande : la liste arrive un instant plus tard.
            let asked = egui::Id::new("cartes_demandees");
            if !ui.data(|d| d.get_temp::<bool>(asked)).unwrap_or(false) {
                ui.data_mut(|d| d.insert_temp(asked, true));
                self.audio.ask(Ask::List);
            }
        }
        heading(ui, t!("Hors antenne"));
        check(ui, &mut self.draft.audio.off_air_enabled, t!("Parler aux auditeurs hors antenne"));
        note(ui, t!("À décocher si personne ne prend les appels hors antenne : un appel se met alors en attente ou passe à l'antenne, et le micro du standard reste fermé."));
        ui.separator();
        ui.horizontal(|ui| {
            heading(ui, t!("Cartes son"));
            right(ui, |ui| {
                if btn(ui, Look::Neutral, t!("Rafraîchir les cartes"), vec2(0.0, 34.0), true).clicked() {
                    self.audio.ask(Ask::List);
                }
            });
        });
        for e in crate::views::lock_errors(self) {
            ui.colored_label(BAD(), e);
        }
        let changed = (&self.cfg.audio.on_air_out, &self.cfg.audio.on_air_in, &self.cfg.audio.off_air_out, &self.cfg.audio.off_air_in)
            != (&self.draft.audio.on_air_out, &self.draft.audio.on_air_in, &self.draft.audio.off_air_out, &self.draft.audio.off_air_in);
        if changed {
            ui.colored_label(WARN(), t!("Les nouvelles cartes s'ouvrent au moment de « Sauver »."));
        }
        let a = &mut self.draft.audio;
        let off = a.off_air_enabled;
        let (name, about) = if off { (t!("Sortie hors antenne"), t!("Casque ou haut-parleur du standard, avec la sonnerie")) } else { (t!("Sortie de la sonnerie"), t!("Haut-parleur du standard : sonnerie et tonalité")) };
        for (id, label, about, val, vol, devs, vu) in [
            ("d0", t!("Sortie antenne"), t!("Vers la console : la voix des auditeurs à l'antenne"), &mut a.on_air_out, &mut a.on_air_out_gain, &st.outputs, &self.vus.on_air),
            ("d1", t!("Retour antenne (N-1)"), t!("Depuis la console : ce qu'entendent les auditeurs à l'antenne et en attente"), &mut a.on_air_in, &mut a.on_air_in_gain, &st.inputs, &self.vus.on_air_in),
            ("d2", name, about, &mut a.off_air_out, &mut a.off_air_out_gain, &st.outputs, &self.vus.off_air),
            ("d3", t!("Micro hors antenne"), t!("Micro du standard"), &mut a.off_air_in, &mut a.off_air_in_gain, &st.inputs, &self.vus.off_air_in),
        ] {
            if id == "d3" && !off {
                continue;
            }
            form(ui, &format!("{label}  ·  {about}"), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let cw = (w - 252.0).max(180.0);
                    ui.vertical(|ui| {
                        egui::ComboBox::from_id_salt(id).selected_text(device_name(val)).wrap_mode(egui::TextWrapMode::Truncate).width(cw).show_ui(ui, |ui| {
                            for d in [DEFAULT_DEVICE, NONE_DEVICE].into_iter().chain(devs.iter().map(String::as_str)) {
                                ui.selectable_value(val, d.to_string(), device_name(d));
                            }
                        });
                        gain(ui, t!("Niveau"), vol);
                    });
                    let (mr, _) = ui.allocate_exact_size(vec2(236.0, 66.0), Sense::hover());
                    ui.painter().rect_filled(mr, 8.0, BG());
                    meter(ui.painter(), mr.shrink2(vec2(10.0, 5.0)), "", vu);
                });
            });
        }
        note(ui, t!("Le retour antenne doit être un N-1 : tout le son de l'antenne sauf le téléphone. Sinon l'auditeur s'entend lui-même."));
        ui.separator();
        heading(ui, t!("Attente et sonnerie"));
        gain(ui, t!("Son de l'antenne pendant l'attente"), &mut a.hold_feed_gain);
        check(ui, &mut a.ringtone_enabled, if off { t!("Sonnerie dans la sortie hors antenne") } else { t!("Faire sonner les appels entrants") });
        gain(ui, t!("Volume de la sonnerie"), &mut a.ringtone_volume);
        if btn(ui, Look::Neutral, t!("Écouter la sonnerie"), vec2(0.0, 36.0), true).clicked() {
            self.audio.bus.test_ring();
        }
    }

    fn page_dsp(&mut self, ui: &mut Ui, w: f32) {
        let red = self.vus.reduction;
        let d = &mut self.draft.dsp;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(w - 262.0);
                heading(ui, t!("Son des auditeurs à l'antenne"));
                note(ui, t!("Les réglages s'entendent tout de suite, même pendant un appel. « Annuler » revient en arrière."));
                if btn(ui, Look::Neutral, t!("Valeurs conseillées"), vec2(0.0, 36.0), true).clicked() {
                    *d = DspConfig { also_off_air: d.also_off_air, ..Default::default() };
                }
            });
            let (mr, _) = ui.allocate_exact_size(vec2(246.0, 66.0), Sense::hover());
            ui.painter().rect_filled(mr, 8.0, BG());
            meter(ui.painter(), mr.shrink2(vec2(10.0, 5.0)), t!("Sortie antenne"), &self.vus.on_air);
        });
        ui.separator();
        check(ui, &mut d.echo_on, t!("Anti-retour"));
        note(ui, t!("Retire de la voix de l'auditeur le son de l'antenne que son téléphone nous renvoie : haut-parleur, radio allumée tout près. Il apprend l'écho pendant les premières secondes de l'appel, donc il est prêt avant le passage à l'antenne."));
        ui.add_enabled_ui(d.echo_on, |ui| {
            form(ui, t!("Force"), |ui| segmented(ui, &[(Strength::Light, t!("Légère")), (Strength::Normal, t!("Normale")), (Strength::Strong, t!("Forte"))], &mut d.echo_strength, 360.0));
        });
        note(ui, t!("Forte : le retour disparaît presque, mais l'auditeur est un peu baissé quand tout le monde parle en même temps."));
        check(ui, &mut d.anti_howl, t!("Anti-sifflement (décale la voix de 5 Hz)"));
        note(ui, t!("Utile seulement si le studio écoute les auditeurs sur haut-parleurs et que ça siffle."));
        ui.separator();
        check(ui, &mut d.eq_on, t!("Égaliseur"));
        ui.add_enabled_ui(d.eq_on, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(w - 262.0);
                    slider(ui, t!("Coupe-bas"), &mut d.low_cut, 60.0..=500.0, "Hz", 0);
                    slider(ui, t!("Graves (300 Hz)"), &mut d.low_db, -12.0..=12.0, "dB", 1);
                    slider(ui, t!("Médiums (1 kHz)"), &mut d.mid_db, -12.0..=12.0, "dB", 1);
                    slider(ui, t!("Aigus (2,3 kHz)"), &mut d.high_db, -12.0..=12.0, "dB", 1);
                });
                let (r, _) = ui.allocate_exact_size(vec2(246.0, 180.0), Sense::hover());
                curve(ui, r, d);
            });
        });
        ui.separator();
        check(ui, &mut d.comp_on, t!("Compresseur"));
        note(ui, t!("Rapproche les voix faibles et les voix fortes. Un limiteur empêche toujours de dépasser -1 dB."));
        ui.add_enabled_ui(d.comp_on, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(w - 262.0);
                    slider(ui, t!("Seuil"), &mut d.threshold_db, -50.0..=0.0, "dB", 0);
                    slider(ui, t!("Taux"), &mut d.ratio, 1.0..=12.0, ": 1", 1);
                    slider(ui, t!("Attaque"), &mut d.attack_ms, 1.0..=80.0, "ms", 0);
                    slider(ui, t!("Relâchement"), &mut d.release_ms, 30.0..=1000.0, "ms", 0);
                    slider(ui, t!("Gain de sortie"), &mut d.makeup_db, 0.0..=20.0, "dB", 1);
                });
                ui.vertical(|ui| {
                    small_label(ui, t!("Réduction en cours"));
                    let (r, _) = ui.allocate_exact_size(vec2(246.0, 14.0), Sense::hover());
                    let p = ui.painter();
                    p.rect(r, 3.0, FIELD(), Stroke::new(1.0_f32, RAISED()));
                    let k = (red / 20.0).clamp(0.0, 1.0);
                    // Part de la droite, comme sur un compresseur de studio.
                    p.rect_filled(r.with_min_x(r.right() - r.width() * k), 3.0, CAUTION());
                    ui.label(RichText::new(format!("{:.0} dB", -red)).font(mono(18.0)).color(TEXT()));
                });
            });
        });
        if self.draft.audio.off_air_enabled {
            ui.separator();
            check(ui, &mut self.draft.dsp.also_off_air, t!("Le même traitement dans la sortie hors antenne"));
            note(ui, t!("Pour entendre au casque l'auditeur tel qu'il passera à l'antenne."));
        }
    }

    fn page_alert(&mut self, ui: &mut Ui) {
        let a = &mut self.draft.alert;
        heading(ui, t!("Fenêtre d'alerte"));
        note(ui, t!("Une grande fenêtre de couleur s'ouvre par-dessus tous les programmes quand un appel arrive. On peut y répondre directement."));
        form(ui, t!("Quand"), |ui| segmented(ui, &[(AlertWhen::Reduced, t!("RT Voip est réduit")), (AlertWhen::Behind, t!("Réduit, ou derrière un autre")), (AlertWhen::Never, t!("Jamais"))], &mut a.when, 600.0));
        form(ui, t!("Taille"), |ui| segmented(ui, &[(false, t!("Grande fenêtre")), (true, t!("Tout l'écran"))], &mut a.full_screen, 360.0));
        check(ui, &mut a.blink, t!("Clignoter (ambre et rouge)"));
        ui.separator();
        heading(ui, t!("Essayer"));
        note(ui, t!("Fait arriver un appel d'essai dans 5 secondes, le temps de réduire la fenêtre. Sauvez d'abord les changements."));
        let left = self.trial.map(|t| t.saturating_duration_since(Instant::now()).as_secs() + 1);
        let label = left.map_or(t!("Appel d'essai dans 5 secondes").into(), |s| tf!("Appel dans {s} s : réduisez la fenêtre"));
        if btn(ui, Look::Neutral, &label, vec2(0.0, 40.0), left.is_none()).clicked() {
            self.trial = Some(Instant::now() + Duration::from_secs(5));
        }
    }

    fn page_log(&mut self, ui: &mut Ui) {
        let l = &mut self.draft.log;
        check(ui, &mut l.enabled, t!("Garder un journal des appels"));
        note(ui, t!("Date, sens, numéro, nom, sujet, notes, durée et temps d'antenne de chaque appel. Se lit et s'exporte dans la vue Journal."));
        ui.add_enabled_ui(l.enabled, |ui| {
            form(ui, t!("Garder les appels pendant"), |ui| {
                ui.horizontal(|ui| {
                    combo(ui, "days", &DAYS, &mut l.days, t!("jours"));
                    if l.days > 0 {
                        ui.add(egui::DragValue::new(&mut l.days).range(1..=36_500).suffix(t!(" jours")));
                    }
                });
            });
        });
        if l.days > 0 {
            note(ui, t!("Les appels plus anciens s'effacent tout seuls. Des numéros de téléphone sont des données personnelles : ne les gardez pas plus longtemps que nécessaire."));
        }
        let gone = if l.days > 0 { self.journal.iter().filter(|r| r.at > 0 && r.at < chrono::Local::now().timestamp() - l.days as i64 * 86_400).count() } else { 0 };
        if gone > 0 {
            ui.colored_label(WARN(), tf!("{gone} appel(s) plus anciens seront effacés en sauvant."));
        }
        small_label(ui, &tf!("{} appel(s) dans le journal", self.journal.len()));
    }

    fn page_backup(&mut self, ui: &mut Ui, w: f32) {
        let dir = crate::backup::folder(&self.draft.backup, &self.store.dir);
        let b = &mut self.draft.backup;
        heading(ui, t!("Sauvegarde automatique des données"));
        note(ui, t!("Archive les réglages, l'annuaire et le journal des appels dans un fichier zip."));
        check(ui, &mut b.enabled, t!("Sauvegarder automatiquement"));
        ui.add_enabled_ui(b.enabled, |ui| {
            ui.horizontal(|ui| {
                form(ui, t!("Fréquence"), |ui| combo(ui, "every", &EVERY, &mut b.every_hours, t!("heures")));
                ui.add_space(12.0);
                form(ui, t!("Conserver pendant"), |ui| {
                    ui.horizontal(|ui| {
                        combo(ui, "keep", &DAYS, &mut b.keep_days, t!("jours"));
                        if b.keep_days > 0 {
                            ui.add(egui::DragValue::new(&mut b.keep_days).range(1..=36_500).suffix(t!(" jours")));
                        }
                    });
                });
            });
        });
        note(ui, t!("Les archives plus anciennes sont supprimées après chaque nouvelle sauvegarde réussie. Si RT Voip est fermé au moment prévu, la sauvegarde se fait au lancement suivant."));
        form(ui, t!("Dossier"), |ui| {
            ui.horizontal(|ui| {
                let (r, resp) = ui.allocate_exact_size(vec2(w - 270.0, 36.0), Sense::hover());
                ui.painter().rect_filled(r, 7.0, FIELD());
                let s = dir.to_string_lossy().into_owned();
                left(ui.painter(), r, &s, reg(12.0), SOFT());
                resp.on_hover_text(&s);
                if push(ui, t!("Choisir...")) {
                    let f = rfd::AsyncFileDialog::new().set_directory(&dir).pick_folder();
                    let tx = self.done_tx.clone();
                    std::thread::spawn(move || {
                        if let Some(p) = crate::pick::wait(f) {
                            let _ = tx.send(Done::BackupFolder(p.path().into()));
                        }
                    });
                }
                if !b.folder.is_empty() && push(ui, t!("Par défaut")) {
                    b.folder.clear();
                }
            });
        });
        ui.horizontal(|ui| {
            if btn(ui, Look::Primary, if self.backup_busy { t!("Sauvegarde en cours...") } else { t!("Sauvegarder maintenant") }, vec2(0.0, 40.0), !self.backup_busy).clicked() {
                self.backup_now();
            }
            if btn(ui, Look::Neutral, t!("Ouvrir le dossier"), vec2(0.0, 40.0), true).clicked() {
                let _ = std::fs::create_dir_all(&dir);
                if dir.is_dir() {
                    open_folder(&dir);
                }
            }
        });
        match self.backup_last {
            _ if self.new_folder() => small_label(ui, t!("Nouveau dossier : les sauvegardes automatiques y iront après « Sauver ».")),
            Some(d) => small_label(ui, &tf!("Dernière sauvegarde : {}  ·  {} archive(s)", d.format("%d/%m/%Y %H:%M"), self.backup_count)),
            None => small_label(ui, t!("Aucune sauvegarde pour l'instant : la première se fait une minute après le lancement.")),
        }
        if !self.backup_error.is_empty() {
            ui.colored_label(BAD(), tf!("Dernière tentative en échec : {}", self.backup_error));
        }
        ui.separator();
        heading(ui, t!("Restaurer"));
        note(ui, t!("Remet les réglages, l'annuaire et le journal d'une archive. Sur un autre ordinateur, les mots de passe des comptes sont à entrer de nouveau."));
        let calm = !self.busy();
        if btn(ui, Look::Neutral, t!("Restaurer une sauvegarde..."), vec2(0.0, 40.0), calm).clicked() {
            let f = rfd::AsyncFileDialog::new().set_directory(dir).add_filter(t!("Sauvegarde"), &["zip"]).pick_file();
            self.aside(move || crate::pick::wait(f).map(|p| Done::RestoreFile(p.path().into())));
        }
        if !calm {
            note(ui, t!("Possible quand aucun appel n'est en cours."));
        }
    }

    fn page_sip(&mut self, ui: &mut Ui, w: f32) {
        ui.horizontal(|ui| {
            heading(ui, t!("Échanges avec l'opérateur"));
            right(ui, |ui| {
                if btn(ui, Look::Neutral, t!("Copier"), vec2(90.0, 34.0), !self.sip_log.is_empty()).clicked() {
                    ui.ctx().copy_text(self.sip_log.join("\n"));
                }
                if btn(ui, Look::Neutral, t!("Vider"), vec2(80.0, 34.0), !self.sip_log.is_empty()).clicked() {
                    self.sip_log.clear();
                }
            });
        });
        note(ui, t!("À envoyer à votre opérateur si un compte ne se connecte pas. Les mots de passe n'y figurent pas, mais les numéros oui."));
        egui::Frame::none().fill(FIELD()).rounding(8.0).inner_margin(egui::Margin::same(10.0)).show(ui, |ui| {
            ui.set_width(w - 20.0);
            ScrollArea::vertical().id_salt("siplog").max_height(420.0).auto_shrink([false, false]).stick_to_bottom(true).show_rows(ui, 15.0, self.sip_log.len(), |ui, rows| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for l in &self.sip_log[rows] {
                    ui.add(egui::Label::new(RichText::new(l).font(mono(11.0)).color(SOFT())).truncate());
                }
            });
        });
    }

    fn page_about(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            app_logo(ui, 72.0);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.add_space(8.0);
                title(ui, "RT Voip");
                small_label(ui, &tf!("Version {}", display_version(CURRENT_VERSION)));
                note(ui, t!("Standard téléphonique pour la radio, de la même famille que RT One et RT Link."));
            });
        });
        ui.separator();
        heading(ui, t!("Mises à jour"));
        note(ui, t!("RT Voip vérifie automatiquement au démarrage si une version plus récente est disponible sur le serveur. Vous pouvez également lancer une recherche ici."));
        let busy = self.updater.running();
        if btn(ui, Look::Primary, if busy { t!("Recherche en cours…") } else { t!("Rechercher une mise à jour") }, vec2(0.0, 40.0), !busy).clicked() {
            self.updater.check(true);
        }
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
                if btn(ui, Look::Primary, t!("Télécharger la mise à jour"), vec2(0.0, 40.0), true).clicked() {
                    crate::updater::open_download(&info.url);
                }
            }
            UpdateState::Error(e) => _ = ui.colored_label(BAD(), tf!("Impossible de vérifier les mises à jour : {e}")),
        }
        ui.separator();
        note(ui, t!("Polices Barlow, IBM Plex Mono et Noto Sans JP (licence OFL), icônes Phosphor (licence MIT)."));
    }
}

/// Les deux choix du programme sont gardés en français ; les vraies cartes ont leur propre nom.
fn device_name(d: &str) -> &str {
    [DEFAULT_DEVICE, NONE_DEVICE].into_iter().find(|x| *x == d).map_or(d, |x| tr(x))
}

fn drop_in<T>(_: T) {}

fn curve(ui: &Ui, r: Rect, d: &DspConfig) {
    let p = ui.painter().with_clip_rect(r);
    p.rect_filled(r, 8.0, BG());
    let y = |db: f32| r.center().y - db / 18.0 * r.height() / 2.0;
    let x = |f: f32| r.left() + (f / 60.0).ln() / (4000.0f32 / 60.0).ln() * r.width();
    for db in [-12.0, 0.0, 12.0] {
        p.line_segment([pos2(r.left(), y(db)), pos2(r.right(), y(db))], Stroke::new(1.0_f32, if db == 0.0 { EDGE() } else { LINE() }));
        p.text(pos2(r.left() + 4.0, y(db) - 6.0), egui::Align2::LEFT_CENTER, format!("{db:+.0}"), mono(9.0), FAINT());
    }
    for (f, l) in [(300.0, "300"), (1000.0, "1k"), (3000.0, "3k")] {
        p.line_segment([pos2(x(f), r.top()), pos2(x(f), r.bottom())], Stroke::new(1.0_f32, LINE()));
        p.text(pos2(x(f) + 3.0, r.bottom() - 8.0), egui::Align2::LEFT_CENTER, l, mono(9.0), FAINT());
    }
    let pts: Vec<_> = (0..=120).map(|i| 60.0 * (3950.0f32 / 60.0).powf(i as f32 / 120.0)).map(|f| pos2(x(f), y(eq_curve(d, f)))).collect();
    p.add(egui::Shape::line(pts, Stroke::new(2.0_f32, if d.eq_on { ACCENT_TEXT() } else { FAINT() })));
}

fn open_folder(p: &std::path::Path) {
    let tool = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = std::process::Command::new(tool).arg(p).spawn();
}
