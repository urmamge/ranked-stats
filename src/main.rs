#![windows_subsystem = "windows"]

mod api;
mod app;
mod baseline;
mod charts;
mod config;
mod export;
mod fmt;
mod heads;
mod loader;
mod model;
mod names;
mod platform;
mod recap;
mod overlay;
#[cfg(debug_assertions)]
mod selftest;
mod splits;
mod stats;
mod theme;
mod tray;
mod update;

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
    // Linux: Wayland doesn't let an app hide its own window (closing to the tray could only
    // minimise, leaving it in the taskbar). Under XWayland hiding works, so use X11.
    #[cfg(target_os = "linux")]
    if std::env::var_os("RS_WAYLAND").is_none() {
        if let Some(w) = std::env::var_os("WAYLAND_DISPLAY") {
            let _ = platform::WAYLAND.set(w);
        }
        // Safe: nothing else is running yet. Set RS_WAYLAND=1 to stay on Wayland.
        unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
    }
    let port = config::Settings::load().overlay_port;
    update::wait_for_old(port);
    // one copy at a time: a second one just brings the first back
    if tray::already_running(port) {
        return Ok(());
    }
    if update::install_waiting() {
        return Ok(());
    }
    update::clean_up();
    let run = |renderer| eframe::run_native("Ranked Stats", options(renderer), Box::new(|cc| Ok(Box::new(app::App::new(cc)))));
    let res = run(eframe::Renderer::Glow);
    // no OpenGL 2 (remote desktop, virtual machines, missing graphics drivers): Direct3D can run
    // in software there
    #[cfg(windows)]
    let res = res.or_else(|_| run(eframe::Renderer::Wgpu)).inspect_err(|e| {
        platform::error_box(&format!("Ranked Stats couldn't open its window. Updating your graphics driver may help.\n\n{e}"));
    });
    res
}

fn options(renderer: eframe::Renderer) -> eframe::NativeOptions {
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Ranked Stats")
            // Linux: starts shown and minimises itself a few frames in (see App::hide_in); a
            // hidden window there couldn't be brought back.
            .with_visible(!(cfg!(windows) && tray::started_minimised()))
            .with_app_id("ranked-stats")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([760.0, 480.0])
            .with_icon(std::sync::Arc::new(window_icon())),
        renderer,
        persist_window: true,
        ..Default::default()
    };
    // screenshot runs can pick the window size (RS_WINDOW=800x500)
    #[cfg(debug_assertions)]
    if let Some((w, h)) = std::env::var("RS_WINDOW").ok().and_then(|v| {
        let (w, h) = v.split_once('x')?;
        Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
    }) {
        options.viewport = options.viewport.with_inner_size([w, h]).with_min_inner_size([w, h]);
        options.persist_window = false;
        // and never the real app's saved window state
        options.persistence_path = std::env::var_os("RS_SHOT_DIR").map(|d| std::path::PathBuf::from(d).join("eframe"));
    }
    options
}
