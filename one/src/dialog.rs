//! Fenêtres de dialogue : de vraies fenêtres du système, déplaçables hors du programme.
//!
//! Elles restent au-dessus de la fenêtre principale et se réduisent avec elle.

use crate::theme::{bold, window_frame, PANEL};
use egui::{pos2, vec2, Id, Pos2, Rect, RichText, Ui, Vec2, ViewportBuilder, ViewportId};
use std::sync::{Arc, Mutex, OnceLock};

/// Titre de la fenêtre principale ; sert aussi à la retrouver pour lui rattacher les dialogues.
pub const MAIN_TITLE: &str = "RT Link";

static CURRENT_MAIN_TITLE: OnceLock<Mutex<String>> = OnceLock::new();

/// Mémorise le titre courant de la fenêtre principale (pour `owner::attach`).
pub fn set_main_title(title: &str) {
    let lock = CURRENT_MAIN_TITLE.get_or_init(|| Mutex::new(MAIN_TITLE.to_owned()));
    if let Ok(mut g) = lock.lock() {
        *g = title.to_owned();
    }
}

fn current_main_title() -> String {
    CURRENT_MAIN_TITLE
        .get()
        .and_then(|m| m.lock().ok().map(|s| s.clone()))
        .unwrap_or_else(|| MAIN_TITLE.to_owned())
}

const MARGIN: f32 = 16.0;

pub struct Dialog<'a> {
    id: Id,
    title: String,
    size: Vec2,
    /// Taille minimale si l'utilisateur peut redimensionner ; sinon la fenêtre suit son contenu.
    min: Option<Vec2>,
    /// Fenêtre indépendante visible dans la barre des tâches (avec bouton réduire).
    standalone: bool,
    /// Devant tous les programmes, sans prendre le clavier ni bouton fermer.
    alert: bool,
    quiet: bool,
    open: Option<&'a mut bool>,
}

/// Placement d'une fenêtre, gardé pendant la session pour la rouvrir au même endroit.
#[derive(Clone, Copy)]
struct Place {
    /// Position et taille demandées au système.
    pos: Option<Pos2>,
    size: Vec2,
    /// Position et taille constatées.
    at: Option<Pos2>,
    now: Vec2,
    /// Demandes répétées tant que la taille voulue n'est pas obtenue (Linux).
    tries: u8,
    /// Dernier passage où la fenêtre était affichée.
    seen: u64,
}

pub fn dialog<'a>(title: &str, size: Vec2) -> Dialog<'a> {
    Dialog { id: Id::new(("dialog", title)), title: title.to_owned(), size, min: None, standalone: false, alert: false, quiet: false, open: None }
}

impl<'a> Dialog<'a> {
    pub fn id(mut self, id: Id) -> Self {
        self.id = id;
        self
    }
    pub fn open(mut self, open: &'a mut bool) -> Self {
        self.open = Some(open);
        self
    }
    /// L'utilisateur peut changer la taille ; le contenu occupe alors la place disponible.
    pub fn resizable(mut self, min: Vec2) -> Self {
        self.min = Some(min);
        self
    }
    /// Ouvre une fenêtre indépendante dans la barre des tâches, non rattachée à la fenêtre principale.
    pub fn standalone(mut self) -> Self {
        self.standalone = true;
        self
    }

    /// Fenêtre qui demande une réponse, visible par-dessus tout le reste.
    pub fn alert(mut self) -> Self {
        (self.standalone, self.alert) = (true, true);
        self
    }

    /// Fenêtre ouverte toute seule : visible, mais le clavier reste où il était. Ne pas changer d'avis
    /// tant qu'elle est ouverte, elle serait recréée.
    pub fn quiet(mut self, quiet: bool) -> Self {
        self.quiet = quiet;
        self
    }

    pub fn show(self, ctx: &egui::Context, mut add: impl FnMut(&mut Ui)) {
        let Dialog { id, title, size, min, standalone, alert, quiet, open } = self;
        let mut stay = true;

        // Mode capture d'écran : tout reste dans la fenêtre principale.
        if ctx.embed_viewports() {
            let c = ctx.screen_rect().center() - size / 2.0;
            egui::Window::new(RichText::new(&title).font(bold(14.0)))
                .id(id)
                .collapsible(false)
                .resizable(min.is_some())
                .default_size(size - Vec2::splat(2.0 * MARGIN))
                .frame(window_frame())
                .default_pos(pos2(c.x.max(8.0), c.y.max(8.0)))
                .open(&mut stay)
                .show(ctx, |ui| {
                    if min.is_some() {
                        return add(ui);
                    }
                    // Même place que dans la vraie fenêtre, pour voir aussi les défauts de hauteur.
                    let room = Rect::from_min_size(ui.max_rect().min, vec2(size.x - 2.0 * MARGIN, 4000.0));
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(room), |ui| add(ui));
                });
            if let (false, Some(open)) = (stay, open) {
                *open = false;
            }
            return;
        }

        let key = id.with("place");
        let pass = ctx.cumulative_pass_nr();
        let known = ctx.data(|d| d.get_temp::<Place>(key));
        let shown = known.filter(|p| pass.saturating_sub(p.seen) <= 1);
        let fresh = shown.is_none();
        let mut place = shown.unwrap_or_else(|| {
            let (main, monitor) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().monitor_size));
            let mut size = known.map_or(size, |p| if min.is_some() { p.now } else { p.size });
            if let (Some(min), Some(m)) = (min, monitor) {
                size = size.min(m - vec2(60.0, 110.0)).max(min);
            }
            // À la première ouverture, au centre de la fenêtre principale.
            let centered = || {
                main.map(|r| {
                    let p = r.center() - size / 2.0 - vec2(0.0, 16.0);
                    pos2(p.x.max(r.left() + 8.0), p.y.max(r.top() + 8.0))
                })
            };
            Place { pos: known.and_then(|p| p.at).or_else(centered), size, at: None, now: size, tries: 0, seen: pass }
        });
        place.seen = pass;

        let asked = place.size;
        let mut builder = ViewportBuilder::default()
            .with_title(title.as_str())
            .with_inner_size(asked)
            .with_resizable(min.is_some())
            .with_maximize_button(min.is_some())
            .with_minimize_button(standalone)
            .with_taskbar(standalone || !owner::SUPPORTED)
            .with_icon(icon());
        if alert {
            builder = builder.with_always_on_top().with_active(false).with_close_button(false).with_minimize_button(false);
        }
        if quiet {
            builder = builder.with_active(false);
        }
        if let Some(m) = min {
            builder = builder.with_min_inner_size(m);
        }
        if let Some(p) = place.pos {
            builder = builder.with_position(p);
        }
        ctx.show_viewport_immediate(ViewportId::from_hash_of(id), builder, |ctx, _| {
            if fresh && !standalone {
                owner::attach(&title);
            }
            if fresh && quiet {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            }
            ctx.input(|i| {
                let v = i.viewport();
                if v.close_requested() {
                    stay = false;
                }
                if let Some(r) = v.outer_rect {
                    place.at = Some(r.min);
                }
            });
            let frame = egui::Frame::none().fill(PANEL()).inner_margin(egui::Margin::same(MARGIN));
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                if min.is_some() {
                    place.now = ctx.screen_rect().size();
                    add(ui);
                    return;
                }
                // Le contenu est posé sans limite de hauteur, puis la fenêtre s'ajuste à lui.
                let room = Rect::from_min_size(ui.max_rect().min, vec2(size.x - 2.0 * MARGIN, 4000.0));
                let used = ui.allocate_new_ui(egui::UiBuilder::new().max_rect(room), |ui| add(ui)).response.rect;
                let want = (used.size() + Vec2::splat(2.0 * MARGIN)).ceil();
                let gap = (want - asked).abs();
                place.size = if gap.x.max(gap.y) > 1.0 { want } else { asked };
                if cfg!(target_os = "linux") {
                    insist(ctx, &mut place, asked);
                }
            });
        });
        ctx.data_mut(|d| d.insert_temp(key, place));
        if let (false, Some(open)) = (stay, open) {
            *open = false;
        }
    }
}

/// Fermer sans garder ce qui a été changé ? `Some(true)` : oui, `Some(false)` : on continue.
pub fn ask_discard(ctx: &egui::Context, id: &str, text: &str) -> Option<bool> {
    use crate::theme::{btn, note, Look};
    let (mut open, mut out) = (true, None);
    dialog(t!("Fermer sans enregistrer ?"), vec2(440.0, 150.0)).id(Id::new((id, "discard"))).open(&mut open).show(ctx, |ui| {
        ui.set_width(408.0);
        note(ui, text);
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if btn(ui, Look::Danger, t!("Fermer sans enregistrer"), vec2(0.0, 34.0), true).clicked() {
                out = Some(true);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn(ui, Look::Primary, t!("Continuer"), vec2(120.0, 34.0), true).clicked() {
                    out = Some(false);
                }
            });
        });
    });
    out.or((!open).then_some(false))
}

/// GNOME (Wayland) prend la taille d'ouverture d'une fenêtre fixe comme limite, barre de titre comprise :
/// il la rabote de la hauteur de cette barre puis refuse de l'agrandir, et les boutons du bas sont coupés.
/// Redonner les limites avec la taille, une fois la barre en place, règle les deux.
fn insist(ctx: &egui::Context, place: &mut Place, asked: Vec2) {
    use egui::ViewportCommand as Cmd;
    let want = place.size;
    let gap = (ctx.screen_rect().size() - want).abs();
    if want != asked {
        place.tries = 0;
    } else if gap.x.max(gap.y) <= 1.0 {
        return;
    }
    // Un gestionnaire de fenêtres peut imposer sa taille : ne pas insister sans fin.
    if place.tries < 60 {
        place.tries += 1;
        for cmd in [Cmd::InnerSize(want), Cmd::MinInnerSize(want), Cmd::MaxInnerSize(want)] {
            ctx.send_viewport_cmd(cmd);
        }
        ctx.request_repaint();
    }
}

fn icon() -> Arc<egui::IconData> {
    static ICON: OnceLock<Arc<egui::IconData>> = OnceLock::new();
    ICON.get_or_init(|| Arc::new(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default())).clone()
}

/// Rattache un dialogue à la fenêtre principale : il reste devant elle sans passer devant les
/// autres programmes. egui ne propose pas ce réglage, d'où l'appel direct à Windows.
#[cfg(all(windows, target_pointer_width = "64"))]
mod owner {
    pub const SUPPORTED: bool = true;
    const GWLP_HWNDPARENT: i32 = -8;

    #[link(name = "user32")]
    extern "system" {
        fn EnumThreadWindows(thread: u32, each: unsafe extern "system" fn(isize, isize) -> i32, param: isize) -> i32;
        fn GetWindowTextW(hwnd: isize, text: *mut u16, max: i32) -> i32;
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    unsafe extern "system" fn collect(hwnd: isize, list: isize) -> i32 {
        // SAFETY: `list` est l'adresse du Vec passé par `attach`, vivant pendant tout l'appel.
        unsafe { (*(list as *mut Vec<isize>)).push(hwnd) };
        1
    }

    pub fn attach(title: &str) {
        let mut all: Vec<isize> = vec![];
        // SAFETY: `collect` n'est appelée que pendant EnumThreadWindows, sur ce même fil.
        unsafe { EnumThreadWindows(GetCurrentThreadId(), collect, &mut all as *mut Vec<isize> as isize) };
        let find = |name: &str| {
            all.iter().copied().find(|h| {
                let mut buf = [0u16; 256];
                // SAFETY: le tampon et sa taille correspondent.
                let n = unsafe { GetWindowTextW(*h, buf.as_mut_ptr(), buf.len() as i32) };
                String::from_utf16_lossy(&buf[..n.max(0) as usize]) == name
            })
        };
        let main_title = super::current_main_title();
        if let (Some(main), Some(child)) = (find(&main_title), find(title)) {
            // SAFETY: deux fenêtres de ce programme, créées par ce fil.
            unsafe { SetWindowLongPtrW(child, GWLP_HWNDPARENT, main) };
        }
    }
}

#[cfg(not(all(windows, target_pointer_width = "64")))]
mod owner {
    pub const SUPPORTED: bool = false;
    pub fn attach(_title: &str) {}
}
