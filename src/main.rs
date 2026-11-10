#![windows_subsystem = "windows"]

mod api;
mod app;
mod baseline;
mod charts;
mod config;
mod fmt;
mod heads;
mod loader;
mod model;
mod names;
#[cfg(debug_assertions)]
mod selftest;
mod splits;
mod stats;
mod theme;

use eframe::egui;

fn window_icon() -> egui::IconData {
    match image::load_from_memory(include_bytes!("../assets/icon-256.png")) {
        Ok(img) => {
            let img = img.to_rgba8();
            egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() }
        }
        Err(_) => egui::IconData::default(),
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Ranked Stats")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([760.0, 480.0])
            .with_icon(std::sync::Arc::new(window_icon())),
        renderer: eframe::Renderer::Glow,
        persist_window: true,
        ..Default::default()
    };
    eframe::run_native("Ranked Stats", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
