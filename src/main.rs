#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! RT Voip : standard téléphonique pour la radio (suite RT).

// En premier : ses macros servent partout.
#[macro_use]
mod i18n;
#[macro_use]
extern crate rt_macros;

mod alert;
mod app;
mod audio;
mod backup;
mod cfg_view;
mod config;
mod dsp;
mod media;
mod model;
mod pick;
mod ping;
#[cfg(target_os = "macos")]
mod quit_mac;
mod secret;
mod sip;
mod sip_msg;
mod theme;
mod updater;
mod views;

#[cfg(test)]
mod ui_tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// L'icône des fenêtres.
pub fn icon() -> Arc<egui::IconData> {
    static I: std::sync::OnceLock<Arc<egui::IconData>> = std::sync::OnceLock::new();
    I.get_or_init(|| Arc::new(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default())).clone()
}

/// Un seul RT Voip à la fois : deux se disputeraient le compte et les fichiers. Rend `None` si un autre est ouvert.
fn alone(dir: &std::path::Path) -> Option<Option<std::fs::File>> {
    let show = dir.join("montrer");
    let Ok(f) = std::fs::File::options().create(true).truncate(false).write(true).open(dir.join("ouvert.lock")) else { return Some(None) };
    let end = Instant::now() + Duration::from_secs(3);
    let mut told = false;
    loop {
        match f.try_lock() {
            // L'autre a vu la demande et se montre. S'il est en train de se fermer, on attend sa place.
            Err(std::fs::TryLockError::WouldBlock) if told && !show.exists() || Instant::now() > end => return None,
            Err(std::fs::TryLockError::WouldBlock) => {
                if !told {
                    told = std::fs::write(&show, "").is_ok();
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = std::fs::remove_file(show);
                return Some(Some(f));
            }
        }
    }
}

struct Shell {
    app: app::App,
    shot: Option<Shot>,
    look: Instant,
    drawn: Instant,
}

/// Soixante images par seconde au plus : sans synchronisation à l'écran, une souris qui bouge en demanderait mille.
const PACE: Duration = Duration::from_millis(15);

/// Capture d'écran pour vérifier le dessin : `--capture image.png --vue standard --taille 1380x860 --essais 4`.
struct Shot {
    file: PathBuf,
    frames: u32,
}

impl eframe::App for Shell {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        std::thread::sleep(PACE.saturating_sub(self.drawn.elapsed()));
        self.drawn = Instant::now();
        if self.look.elapsed() > Duration::from_millis(250) {
            self.look = Instant::now();
            if std::fs::remove_file(self.app.store.dir.join("montrer")).is_ok() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        self.app.tick(ctx);
        self.app.draw(ctx);
        self.app.alert(ctx);
        if let Some(s) = &mut self.shot {
            ctx.request_repaint();
            s.frames += 1;
            if s.frames == 60 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
            }
            let got = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
            if let Some(m) = got {
                let rgba: Vec<u8> = m.pixels.iter().flat_map(|c| c.to_array()).collect();
                if let Err(e) = image::save_buffer(&s.file, &rgba, m.width() as u32, m.height() as u32, image::ColorType::Rgba8) {
                    eprintln!("capture : {e}");
                }
                self.app.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.app.leave();
    }
}

fn main() -> eframe::Result<()> {
    let store = config::Store::open();
    let Some(_lock) = alone(&store.dir) else { return Ok(()) };
    let args: Vec<String> = std::env::args().collect();
    let arg = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned();
    let size = arg("--taille").and_then(|s| s.split_once('x').and_then(|(a, b)| Some([a.parse().ok()?, b.parse().ok()?]))).unwrap_or([1380.0f32, 860.0]);
    let viewport = egui::ViewportBuilder::default().with_app_id("rt-voip").with_title("RT Voip").with_icon(icon()).with_inner_size(size).with_min_inner_size([1024.0, 640.0]);
    // Sans synchronisation à l'écran : réduite, la fenêtre continue de recevoir les appels.
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, vsync: false, ..Default::default() };
    // Wayland ne dit pas à un programme qu'il est réduit, et ne le laisse pas passer devant les autres : l'alerte
    // d'appel n'y marcherait pas. Tous les bureaux Wayland courants acceptent aussi X11.
    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()) {
        use winit::platform::x11::EventLoopBuilderExtX11;
        options.event_loop_builder = Some(Box::new(|b| {
            b.with_x11();
        }));
    }
    let shot = arg("--capture").map(|f| Shot { file: f.into(), frames: 0 });
    let (view, trials, theme) = (arg("--vue"), arg("--essais").and_then(|n| n.parse().ok()).unwrap_or(0), arg("--theme"));
    eframe::run_native(
        "RT Voip",
        options,
        Box::new(move |cc| {
            theme::install(&cc.egui_ctx);
            #[cfg(target_os = "macos")]
            if shot.is_none() && !quit_mac::install(&cc.egui_ctx) {
                eprintln!("Pomme+Q : fermeture normale impossible à brancher");
            }
            let mut app = app::App::new(&cc.egui_ctx, store);
            if args.iter().any(|a| a == "--essai-alerte") {
                app.trial = Some(Instant::now() + Duration::from_secs(4));
            }
            if shot.is_none() {
                ping::start("rtvoip", app.store.dir.clone(), app.cfg.usage_stats);
                app.updater.check(false);
            } else {
                app.stage(&cc.egui_ctx, view.as_deref().unwrap_or(""), trials, theme.as_deref());
            }
            Ok(Box::new(Shell { app, shot, look: Instant::now(), drawn: Instant::now() }))
        }),
    )
}
