#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! RT Link : prépare playlists, modèles et voice tracks d'un RT One à distance.

#[macro_use]
extern crate rt_bricks;
#[macro_use]
extern crate rt_macros;

mod adding;
mod ai;
mod air;
mod app;
mod batch;
mod bridge;
mod bug_report;
mod client;
mod config;
mod cue;
mod draft;
mod editor;
mod i18n;
mod item;
mod kit;
mod library;
mod lists;
mod live;
mod load;
mod mic;
mod monitor;
mod news;
mod ping;
mod protocol;
mod relay;
mod rotation;
mod secret;
#[cfg(target_os = "macos")]
mod quit_mac;
mod theme;
mod tls;
mod updater;
mod widgets;

use eframe::egui;

fn main() -> eframe::Result<()> {
    // Options de capture d'écran, comme dans RT One : --screenshot fichier.png --open vue --click x,y --size LxH
    let args: Vec<String> = std::env::args().collect();
    let mut shot = app::Shot::default();
    let mut size = [1440.0, 860.0];
    let xy = |s: &str, sep| s.split_once(sep).and_then(|(a, b)| Some((a.parse::<f32>().ok()?, b.parse::<f32>().ok()?)));
    for w in args.windows(2) {
        match w[0].as_str() {
            "--screenshot" => shot.path = Some(w[1].clone()),
            "--open" => shot.open = w[1].clone(),
            "--click" => shot.clicks.extend(xy(&w[1], ',').map(|(x, y)| (egui::pos2(x, y), egui::PointerButton::Primary))),
            "--rclick" => shot.clicks.extend(xy(&w[1], ',').map(|(x, y)| (egui::pos2(x, y), egui::PointerButton::Secondary))),
            "--size" => size = xy(&w[1], 'x').map_or(size, |(a, b)| [a, b]),
            _ => {}
        }
    }
    rt_bricks::logger::init(client::ConnCfg::folder().join("logs"));
    // Un plantage laisse au journal l'endroit exact du programme.
    let shown = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        rt_bricks::logger::log("ERROR", &format!("Plantage : {}", p.to_string().replace('\n', " ")));
        shown(p);
    }));
    let mut viewport = egui::ViewportBuilder::default().with_app_id("rt-link").with_title("RT Link").with_inner_size(size).with_min_inner_size([1100.0, 680.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    if shot.path.is_some() {
        viewport = viewport.with_active(false).with_window_level(egui::WindowLevel::AlwaysOnBottom);
    }
    let res = eframe::run_native("RT Link", eframe::NativeOptions { viewport, ..Default::default() }, Box::new(move |cc| {
        theme::install(&cc.egui_ctx);
        #[cfg(target_os = "macos")]
        if shot.path.is_none() && !quit_mac::install(&cc.egui_ctx) {
            rt_bricks::logger::log("ERROR", "Pomme+Q : fermeture normale impossible à brancher");
        }
        Ok(Box::new(app::App::new(cc.egui_ctx.clone(), shot)))
    }));
    if let Err(e) = &res {
        rt_bricks::logger::log("ERROR", &format!("Fenêtre impossible à ouvrir : {e}"));
    }
    res
}
