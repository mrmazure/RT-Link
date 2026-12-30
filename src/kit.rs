//! Champs, menus et fenêtres de RT One, repris de `app/src/windows.rs` et `app/src/editors.rs`.

use crate::i18n::tr;
use crate::theme::*;
use crate::widgets::{compact_menu, menu_row, tinted, Icon, MENU_H};
use egui::{pos2, vec2, RichText, Sense, Stroke, Ui, Vec2};

pub const DAYS_SHORT: [&str; 7] = [k!("Lun"), k!("Mar"), k!("Mer"), k!("Jeu"), k!("Ven"), k!("Sam"), k!("Dim")];

pub use rt_bricks::windows::time_edit;

/// Date de fin d'une playlist ou d'un événement qui n'en a pas (la même dans RT One).
pub const NO_END: &str = "9999-12-31";

/// Date de fin : vide à l'écran quand la diffusion n'a pas de fin.
pub fn end_edit(ui: &mut Ui, id_salt: &str, date: &mut String, width: f32, placeholder: &str) {
    let mut shown = if date == NO_END { String::new() } else { date.clone() };
    date_edit(ui, id_salt, &mut shown, width, placeholder);
    if date != NO_END || !shown.is_empty() {
        *date = shown;
    }
}

/// Date de début sans date de fin : ce jour-là, ou à partir de ce jour ? Le choix n'apparaît que dans ce cas.
pub fn lone_date(ui: &mut Ui, from: &str, to: &mut String, width: f32) {
    if from.trim().is_empty() {
        if to == NO_END {
            to.clear();
        }
        return;
    }
    if to.trim().is_empty() || to == NO_END {
        let was = to == NO_END;
        let mut open = was;
        segmented(ui, &[(false, t!("Ce jour seulement")), (true, t!("À partir de ce jour"))], &mut open, width, 2);
        if open != was {
            *to = if open { NO_END.into() } else { String::new() };
        }
    }
}

pub fn date_edit(ui: &mut Ui, id_salt: &str, date: &mut String, width: f32, placeholder: &str) {
    use chrono::Datelike;
    const MONTHS: [&str; 12] = [
        k!("Janvier"), k!("Février"), k!("Mars"), k!("Avril"), k!("Mai"), k!("Juin"),
        k!("Juillet"), k!("Août"), k!("Septembre"), k!("Octobre"), k!("Novembre"), k!("Décembre"),
    ];
    let cal_id = ui.id().with(("cal_view", id_salt));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let fw = (width - 34.0).max(110.0);
        rt_bricks::windows::date_field(ui, date, fw, placeholder);
        let btn_lbl = RichText::new(G_CALENDAR).font(icons(16.0)).color(ACCENT_TEXT());
        ui.menu_button(btn_lbl, |ui| {
            ui.set_width(238.0);
            let today = rt_bricks::windows::today();
            let parsed = chrono::NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d").ok();
            let (mut yr, mut mo) = ui
                .data_mut(|d| d.get_temp::<(i32, u32)>(cal_id))
                .unwrap_or_else(|| {
                    let base = parsed.unwrap_or(today);
                    (base.year(), base.month())
                });
            // Navigation mois
            ui.horizontal(|ui| {
                if ui.small_button("‹").clicked() {
                    if mo == 1 {
                        mo = 12;
                        yr -= 1;
                    } else {
                        mo -= 1;
                    }
                }
                ui.with_layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                    ui.label(RichText::new(format!("{} {yr}", tr(MONTHS[(mo - 1) as usize]))).font(bold(12.5)).color(TEXT()));
                });
                if ui.small_button("›").clicked() {
                    if mo == 12 {
                        mo = 1;
                        yr += 1;
                    } else {
                        mo += 1;
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(cal_id, (yr, mo)));
            ui.add_space(4.0);
            // Jours de la semaine
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for wd in [t!("Lu"), t!("Ma"), t!("Me"), t!("Je"), t!("Ve"), t!("Sa"), t!("Di")] {
                    let (r, _) = ui.allocate_exact_size(vec2(32.0, 18.0), Sense::hover());
                    center(ui.painter(), r, wd, bold(10.5), MUTED());
                }
            });
            // Grille des jours
            let first = chrono::NaiveDate::from_ymd_opt(yr, mo, 1).unwrap_or(today);
            let lead = first.weekday().num_days_from_monday() as i32;
            let days_in_month = if mo == 12 {
                chrono::NaiveDate::from_ymd_opt(yr + 1, 1, 1)
            } else {
                chrono::NaiveDate::from_ymd_opt(yr, mo + 1, 1)
            }
            .unwrap_or(today)
            .signed_duration_since(first)
            .num_days() as i32;
            for week in 0..6 {
                if week * 7 - lead >= days_in_month {
                    break;
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for col in 0..7 {
                        let dnum = week * 7 + col - lead + 1;
                        let (r, resp) = ui.allocate_exact_size(vec2(32.0, 26.0), if dnum >= 1 && dnum <= days_in_month { Sense::click() } else { Sense::hover() });
                        if dnum >= 1 && dnum <= days_in_month {
                            let cur_date = chrono::NaiveDate::from_ymd_opt(yr, mo, dnum as u32);
                            let is_sel = cur_date == parsed;
                            let is_today = cur_date == Some(today);
                            let fill = if is_sel {
                                ACCENT()
                            } else if resp.hovered() {
                                RAISED_HOVER()
                            } else if is_today {
                                SEL_ROW()
                            } else {
                                CARD()
                            };
                            ui.painter().rect_filled(r, 4.0, fill);
                            if is_today && !is_sel {
                                ui.painter().rect_stroke(r.shrink(0.5), 4.0, Stroke::new(1.0_f32, ACCENT_TEXT()));
                            }
                            let tc = if is_sel { ON_ACCENT() } else { TEXT() };
                            center(ui.painter(), r, &dnum.to_string(), reg(12.0), tc);
                            if resp.clicked() {
                                if let Some(cd) = cur_date {
                                    *date = cd.format("%Y-%m-%d").to_string();
                                }
                                ui.close_menu();
                            }
                        }
                    }
                });
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.small_button(t!("Aujourd'hui")).clicked() {
                    *date = today.format("%Y-%m-%d").to_string();
                    ui.data_mut(|d| d.insert_temp(cal_id, (today.year(), today.month())));
                    ui.close_menu();
                }
                if ui.small_button(t!("Effacer")).clicked() {
                    date.clear();
                    ui.close_menu();
                }
            });
        });
    });
}

pub fn days_edit(ui: &mut Ui, days: &mut Vec<bool>) {
    if days.len() != 7 {
        *days = vec![true; 7];
    }
    let w = ((ui.available_width() - 6.0 * 4.0) / 7.0).clamp(26.0, 44.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (i, d) in DAYS_SHORT.iter().map(|d| tr(d)).enumerate() {
            if chip(ui, &d.chars().take(2).collect::<String>(), days[i], vec2(w, 28.0)) {
                days[i] = !days[i];
            }
        }
    });
}

pub fn days_label(days: &[bool]) -> String {
    if days.iter().all(|d| *d) {
        return t!("Tous les jours").into();
    }
    if days.len() == 7 && days[..5].iter().all(|d| *d) && !days[5] && !days[6] {
        return t!("Jours ouvrables").into();
    }
    if !days.contains(&true) {
        return t!("Aucun jour").into();
    }
    days.iter().zip(DAYS_SHORT.iter()).filter(|(d, _)| **d).map(|(_, n)| tr(n)).collect::<Vec<_>>().join(" ")
}

fn normalize_label(s: &str) -> String {
    let mut chars = s.trim().chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().collect::<String>() + chars.as_str())
}

/// Déduplique des libellés sans tenir compte de la casse, triés alphabétiquement.
pub fn dedup_ci(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut map: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for raw in items {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        let key = t.to_lowercase();
        map.entry(key).or_insert_with(|| normalize_label(t));
    }
    map.into_values().collect()
}

pub fn combo_str(ui: &mut Ui, id: &str, value: &mut String, options: &[String], width: f32) {
    let label = |s: &String| if s.is_empty() { t!("N'importe").to_string() } else { s.clone() };
    egui::ComboBox::from_id_salt(id).selected_text(label(value)).width(width).truncate().show_ui(ui, |ui| {
        for o in options {
            ui.selectable_value(value, o.clone(), label(o));
        }
    });
}

/// Champ de texte réservé aux chiffres. Rend le texte quand il vient de changer ; pendant la frappe,
/// il garde ce qui est tapé, même si le nombre n'est pas encore complet.
pub fn digits_edit(ui: &mut Ui, shown: String, w: f32, max: usize, decimal: bool) -> Option<String> {
    let id = ui.next_auto_id().with("digits");
    let typing = ui.memory(|m| m.has_focus(id));
    let mut text = if typing { ui.data(|d| d.get_temp::<String>(id)).unwrap_or(shown) } else { shown };
    let resp = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .desired_width(w - 16.0)
            .char_limit(max)
            .text_color(TEXT())
            .font(reg(12.5))
            .hint_text(RichText::new("--").color(FAINT()))
            .margin(egui::Margin::symmetric(8.0, 5.0)),
    );
    if resp.changed() {
        text = text.replace(',', ".");
        text.retain(|c| c.is_ascii_digit() || (decimal && c == '.'));
    }
    ui.data_mut(|d| d.insert_temp(id, text.clone()));
    resp.changed().then_some(text)
}

/// Année tapée au clavier ; vide = 0, non précisée.
pub fn year_edit(ui: &mut Ui, v: &mut i32, w: f32) {
    let shown = if *v == 0 { String::new() } else { v.to_string() };
    if let Some(t) = digits_edit(ui, shown, w, 4, false) {
        // Une année à moitié tapée n'est pas retenue.
        if t.is_empty() {
            *v = 0;
        } else if t.len() == 4 {
            *v = t.parse().unwrap_or(*v);
        }
    }
}

pub fn action(ui: &mut Ui, look: Look, glyph: &str, label: &str, enabled: bool) -> bool {
    btn(ui, look, &format!("{glyph}  {label}"), vec2(0.0, 34.0), enabled).clicked()
}

pub fn right<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add).inner
}

pub fn fmt_date(s: &str) -> String {
    // AAAA-MM-JJ -> JJ-MM-AA
    let p: Vec<&str> = s.split('-').collect();
    if p.len() == 3 && p[0].len() == 4 {
        format!("{}-{}-{}", p[2], p[1], p[0].get(2..).unwrap_or(p[0]))
    } else {
        s.to_string()
    }
}

pub fn fmt_hms(secs_of_day: i64) -> String {
    let s = secs_of_day.rem_euclid(86400);
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// « 15:00:00 », ou « xx:00:00 » pour toutes les heures.
pub fn fmt_at(hourly: bool, at: u32) -> String {
    let t = fmt_hms(at as i64);
    if hourly { format!("xx{}", &t[t.len() - 6..]) } else { t }
}

pub fn fmt_dec1(v: f64) -> String {
    let s = format!("{:.1}", v);
    s.trim_end_matches(".0").replace('.', ",")
}

/// Petit menu en liste, ouvert sous la souris. Chaque ligne porte le numéro de son action ;
/// `None` trace un séparateur. Rend l'action choisie, et vrai si le menu est refermé sans choix
/// (clic à côté ou Échap).
pub fn popup_list(ctx: &egui::Context, id: &str, title: &str, items: &[Option<(usize, &str, Icon)>], disabled: &[usize], tied: &[usize]) -> (Option<usize>, bool) {
    const W: f32 = 200.0;
    const PAD: f32 = 5.0;
    const SEP: f32 = 7.0;
    let key = egui::Id::new(("popup_list", id));
    let now = ctx.cumulative_pass_nr();
    // Position retenue à l'ouverture ; elle ne vaut que si le menu était affiché juste avant.
    let shown = ctx.data(|d| d.get_temp::<(egui::Pos2, u64)>(key)).filter(|(_, seen)| now.saturating_sub(*seen) <= 1);
    let pos = shown.map(|(p, _)| p).unwrap_or_else(|| {
        let screen = ctx.screen_rect();
        let h = 2.0 * PAD + MENU_H + items.iter().map(|i| if i.is_some() { MENU_H } else { SEP }).sum::<f32>();
        let m = ctx.input(|i| i.pointer.latest_pos()).unwrap_or(screen.center());
        // Près d'un bord, le menu recule pour rester entier à l'écran.
        pos2(m.x.min(screen.right() - W - 2.0 * PAD - 8.0).max(8.0), m.y.min(screen.bottom() - h - 8.0).max(8.0))
    });
    let mut pick = None;
    let area = egui::Area::new(key).order(egui::Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
        window_frame().rounding(8.0).inner_margin(egui::Margin::same(PAD)).show(ui, |ui| {
            compact_menu(ui, W);
            let (r, _) = ui.allocate_exact_size(vec2(W, MENU_H), Sense::hover());
            left(ui.painter(), r, title, bold(11.0), ACCENT_TEXT());
            // Lignes de `tied` : reliées par un trait, comme un fond sonore et ce qui passe dessus.
            let mut ends: Option<(f32, f32)> = None;
            for item in items {
                match item {
                    Some((action, label, ic)) => {
                        let y = ui.cursor().top() + MENU_H / 2.0;
                        if tied.contains(action) {
                            ends = Some((ends.map_or(y, |e| e.0), y));
                        }
                        if menu_row(ui, tinted(*ic), label, !disabled.contains(action)) {
                            pick = Some(*action);
                        }
                    }
                    None => {
                        let (r, _) = ui.allocate_exact_size(vec2(W, SEP), Sense::hover());
                        ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0_f32, LINE()));
                    }
                }
            }
            if let Some((a, b)) = ends.filter(|e| e.1 > e.0) {
                let (x, stroke) = (ui.min_rect().left(), Stroke::new(2.0_f32, K_AUDIO()));
                ui.painter().vline(x, a - 1.0..=b + 1.0, stroke);
                for y in [a, b] {
                    ui.painter().hline(x..=x + 5.0, y, stroke);
                }
            }
        });
    });
    let rect = area.response.rect;
    let closed = shown.is_some()
        && pick.is_none()
        && ctx.input(|i| i.key_pressed(egui::Key::Escape) || (i.pointer.any_pressed() && i.pointer.latest_pos().is_some_and(|p| !rect.contains(p))));
    if closed || pick.is_some() {
        ctx.data_mut(|d| d.remove::<(egui::Pos2, u64)>(key));
    } else {
        ctx.data_mut(|d| d.insert_temp(key, (pos, now)));
    }
    (pick, closed)
}

/// Fenêtre de réglage, au centre et dans le style de RT One. Faux quand elle vient d'être fermée.
pub fn dialog(ctx: &egui::Context, title: &str, size: Vec2, mut add: impl FnMut(&mut Ui)) -> bool {
    // Le reste s'assombrit et ne reçoit plus les clics.
    let screen = ctx.screen_rect();
    // Deux fenêtres peuvent être ouvertes ensemble (une question par-dessus une autre) : chacune a son rang, et seule
    // celle du dessus, dessinée en dernier, répond à Échap.
    let (pass, book) = (ctx.cumulative_pass_nr(), egui::Id::new("dialogs"));
    let (rank, last) = ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_default::<(u64, usize, usize)>(book);
        if s.0 != pass {
            *s = (pass, 0, if s.0 + 1 == pass { s.1 } else { 0 });
        }
        s.1 += 1;
        (s.1 - 1, s.2)
    });
    let shade = egui::Area::new(egui::Id::new(("dialog_shade", rank))).order(if rank == 0 { egui::Order::Middle } else { egui::Order::Foreground }).fixed_pos(screen.min).show(ctx, |ui| {
        let r = ui.allocate_rect(screen, Sense::click_and_drag());
        ui.painter().rect_filled(screen, 0.0, egui::Color32::from_black_alpha(120));
        r.is_pointer_button_down_on() || r.clicked() || r.drag_stopped()
    });
    let mut open = true;
    let win = egui::Window::new(RichText::new(title).font(bold(14.0)))
        .id(egui::Id::new(("dialog", rank)))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .movable(false)
        .frame(window_frame())
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .fixed_size(size)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.set_width(size.x);
            add(ui);
        });
    // Un clic à côté fait passer le voile devant : la fenêtre revient par-dessus.
    if let Some(w) = win.filter(|_| rank > 0 && (shade.inner || rank >= last)) {
        ctx.move_to_top(w.response.layer_id);
    }
    open && !(rank + 1 >= last && ctx.input(|i| i.key_pressed(egui::Key::Escape)))
}

/// Une fenêtre de `dialog` est-elle ouverte ? Les raccourcis de la page derrière elle ne répondent plus.
pub fn covered(ctx: &egui::Context) -> bool {
    let now = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64, usize, usize)>(egui::Id::new("dialogs"))).is_some_and(|s| s.0 + 1 >= now && s.1 > 0)
}

/// Texte à chercher : sans casse, sans chasse ni accents. « Édith » se trouve en tapant « edith ».
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in rt_bricks::width::fold(s).chars() {
        out.push(match c {
            '\u{300}'..='\u{36f}' => continue,
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' | 'ĉ' => 'c',
            'ď' | 'đ' | 'ð' => 'd',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
            'ğ' | 'ģ' => 'g',
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => 'i',
            'ł' | 'ľ' | 'ļ' => 'l',
            'ñ' | 'ń' | 'ň' | 'ņ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
            'ř' => 'r',
            'ś' | 'š' | 'ş' | 'ș' => 's',
            'ť' | 'ţ' | 'ț' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            'œ' | 'æ' | 'ß' => {
                out.push_str(match c { 'œ' => "oe", 'æ' => "ae", _ => "ss" });
                continue;
            }
            c => c,
        });
    }
    out
}

#[cfg(test)]
mod dialog_tests {
    use super::*;

    /// Une question par-dessus une autre fenêtre : Échap ne ferme que celle du dessus.
    #[test]
    fn echap_ferme_la_fenetre_du_dessus() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let pass = |two: bool, esc: bool| {
            let mut input = egui::RawInput::default();
            if esc {
                input.events.push(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() });
            }
            let mut open = (true, true);
            let _ = ctx.run(input, |ctx| {
                open.0 = dialog(ctx, "Dessous", vec2(300.0, 100.0), |_| {});
                if two {
                    open.1 = dialog(ctx, "Dessus", vec2(300.0, 100.0), |_| {});
                }
            });
            open
        };
        assert!(!covered(&ctx));
        assert_eq!((pass(true, false), pass(true, false)), ((true, true), (true, true)));
        assert!(covered(&ctx));
        assert_eq!(pass(true, true), (true, false));
        // Celle du dessus fermée, l'autre répond à son tour.
        assert_eq!((pass(false, false), pass(false, true)), ((true, true), (false, true)));
        for _ in 0..2 {
            let _ = ctx.run(Default::default(), |_| {});
        }
        assert!(!covered(&ctx));
    }
}
