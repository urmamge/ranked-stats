//! Debug-only screenshots: RS_SHOTS=overview:public,splits:private,... RS_SHOT_DIR=<dir>.
//! Waits for the player to finish loading, shows each page, saves <dir>/<n>-<page>-<mode>.png
//! and closes. Never touches the real mouse or keyboard.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui;

pub struct Shots {
    pub dir: PathBuf,
    pub steps: Vec<(String, String)>,
    pub i: usize,
    pub frames: u32,
    pub pending: Arc<Mutex<Option<bool>>>,
}

impl Shots {
    pub fn from_env() -> Option<Shots> {
        let list = std::env::var("RS_SHOTS").ok()?;
        let dir = PathBuf::from(std::env::var("RS_SHOT_DIR").ok()?);
        std::fs::create_dir_all(&dir).ok();
        let steps = list
            .split(',')
            .filter_map(|s| {
                let (p, m) = s.split_once(':').unwrap_or((s, "public"));
                Some((p.trim().to_string(), m.trim().to_string()))
            })
            .collect();
        Some(Shots { dir, steps, i: 0, frames: 0, pending: Arc::new(Mutex::new(None)) })
    }

    /// Returns the (page, mode) to show this frame, or None when finished.
    pub fn step(&mut self, ctx: &egui::Context, ready: bool) -> Option<(String, String)> {
        ctx.request_repaint();
        let state = *self.pending.lock().unwrap();
        if state == Some(true) {
            // screenshot saved
            *self.pending.lock().unwrap() = None;
            self.i += 1;
            self.frames = 0;
        } else if state == Some(false) {
            return self.steps.get(self.i).cloned(); // waiting for the pixels
        }
        let step = self.steps.get(self.i).cloned()?;
        if !ready {
            return Some(step);
        }
        self.frames += 1;
        if self.frames == 40 {
            *self.pending.lock().unwrap() = Some(false);
            let path = self.dir.join(format!("{}-{}-{}.png", self.i, step.0, step.1));
            let flag = self.pending.clone();
            let ctx2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                let [w, h] = img.size;
                let mut buf = Vec::with_capacity(w * h * 4);
                for p in &img.pixels {
                    buf.extend_from_slice(&p.to_array());
                }
                if let Some(im) = image::RgbaImage::from_raw(w as u32, h as u32, buf) {
                    let _ = im.save(&path);
                }
                *flag.lock().unwrap() = Some(true);
                ctx2.request_repaint();
            });
        }
        Some(step)
    }
}
