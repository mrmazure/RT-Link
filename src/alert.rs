//! Fenêtre d'alerte, par-dessus tous les autres programmes, quand un appel arrive et que RT Voip est réduit.

use crate::app::App;
use crate::config::AlertWhen;
use crate::model::{pretty, LineState};
use crate::theme::*;
use egui::{pos2, vec2, Color32, Context, Frame, Margin, RichText, ViewportBuilder, ViewportCommand, ViewportId, WindowLevel};

const SIZE: egui::Vec2 = vec2(860.0, 400.0);

#[derive(PartialEq)]
enum Act {
    /// Répondre, ou refuser avec `Idle`.
    Send(LineState),
    /// Montrer la fenêtre principale ; l'appel sonne toujours.
    Open,
    /// Fermer l'alerte ; l'appel sonne toujours.
    Hush,
}

impl App {
    fn alert_wanted(&self) -> bool {
        match self.cfg.alert.when {
            AlertWhen::Never => false,
            AlertWhen::Reduced => self.minimized,
            AlertWhen::Behind => self.minimized || !self.focused,
        }
    }

    pub fn alert(&mut self, ctx: &Context) {
        let shown = egui::Id::new("alerte_ouverte");
        let was = ctx.data(|d| d.get_temp::<bool>(shown)).unwrap_or(false);
        let calls: Vec<usize> = self.ringing().into_iter().filter(|i| !self.hushed.contains(&self.lines[*i].call)).collect();
        // Déjà ouverte, elle reste jusqu'à la réponse : cliquer dessus change le programme qui est devant.
        let open = !calls.is_empty() && (was || self.alert_wanted());
        ctx.data_mut(|d| d.insert_temp(shown, open));
        if !open {
            return;
        }
        let mut b = ViewportBuilder::default()
            .with_title(t!("Appel entrant"))
            .with_app_id("rt-voip")
            .with_icon(crate::icon())
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            // Ce qui est en train d'être tapé ailleurs ne part pas dans l'alerte.
            .with_active(false);
        if self.cfg.alert.full_screen {
            b = b.with_fullscreen(true);
        } else {
            b = b.with_inner_size(SIZE);
            if let Some(m) = ctx.input(|i| i.viewport().monitor_size).filter(|m| m.x > SIZE.x && m.y > SIZE.y) {
                b = b.with_position(pos2((m.x - SIZE.x) / 2.0, (m.y - SIZE.y) / 2.0));
            }
        }
        ctx.show_viewport_immediate(ViewportId::from_hash_of("alerte"), b, |ctx, _| self.alert_view(ctx, &calls));
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }

    fn alert_view(&mut self, ctx: &Context, calls: &[usize]) {
        let t = self.start.elapsed().as_secs_f32();
        // Deux couleurs franches qui s'échangent deux fois par seconde : visible du coin de l'œil, sans être plus rapide.
        let flip = self.cfg.alert.blink && (t * 4.0) as u32 % 2 == 1;
        let amber = Color32::from_rgb(0xff, 0xb8, 0x1f);
        let (back, ink) = if flip { (Color32::from_rgb(0xd1, 0x22, 0x2a), Color32::WHITE) } else { (amber, Color32::from_rgb(0x1b, 0x14, 0x05)) };
        let mut act = None;
        egui::CentralPanel::default().frame(Frame::none().fill(back).inner_margin(Margin::same(26.0))).show(ctx, |ui| {
            let i = calls[0];
            let l = &self.lines[i];
            let big_screen = ui.available_height() > 600.0;
            if big_screen {
                ui.add_space(ui.available_height() * 0.2);
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(G_PHONE_IN).font(icons(44.0)).color(ink));
                ui.label(RichText::new(t!("APPEL ENTRANT")).font(bold(34.0)).color(ink));
                right(ui, |ui| {
                    ui.label(RichText::new(crate::model::hms(l.state_sec())).font(mono(30.0)).color(ink));
                });
            });
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(l.caller.title()).font(bold(44.0)).color(ink)).truncate());
            let mut sub = vec![tf!("Ligne {}{}", i + 1, self.via(i))];
            if !l.caller.name.is_empty() && !l.caller.number.is_empty() {
                sub.insert(0, pretty(&l.caller.number));
            }
            if calls.len() > 1 {
                let more: Vec<String> = calls[1..].iter().map(|k| self.lines[*k].caller.title()).collect();
                sub.push(tf!("aussi : {}", more.join(", ")));
            }
            ui.add(egui::Label::new(RichText::new(sub.join("   ·   ")).font(reg(18.0)).color(ink)).truncate());
            ui.add_space(20.0);
            // Boutons sur un fond fixe : ils restent lisibles pendant que l'alerte clignote.
            Frame::none().fill(PANEL()).rounding(14.0).inner_margin(Margin::same(14.0)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let mut v = self.moves(LineState::Ringing);
                    v.push((Look::Neutral, G_PHONE_DOWN, t!("Refuser"), LineState::Idle));
                    let n = v.len() as f32;
                    let w = (ui.available_width() - 10.0 * (n - 1.0)) / n;
                    for (look, g, label, to) in v {
                        if big(ui, look, g, label, vec2(w, 84.0), true) {
                            act = Some(Act::Send(to));
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let w = (ui.available_width() - 10.0) / 2.0;
                    if big(ui, Look::Neutral, G_WINDOW, t!("Ouvrir RT Voip"), vec2(w, 48.0), true) {
                        act = Some(Act::Open);
                    }
                    if big(ui, Look::Neutral, G_BELL_OFF, t!("Fermer l'alerte, l'appel sonne toujours"), vec2(w, 48.0), true) {
                        act = Some(Act::Hush);
                    }
                });
            });
            if ui.input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape)) {
                act = Some(Act::Hush);
            }
        });
        let front = |ctx: &Context| {
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
        };
        match act {
            Some(Act::Send(to)) => {
                self.send_to(calls[0], to);
                if to.is_connected() {
                    // RT Voip passe devant : les autres appels y sonnent toujours.
                    self.hushed.extend(calls[1..].iter().map(|i| self.lines[*i].call));
                    front(ctx);
                }
            }
            Some(k) => {
                self.hushed.extend(calls.iter().map(|i| self.lines[*i].call));
                if k == Act::Open {
                    front(ctx);
                }
            }
            None => {}
        }
    }
}
