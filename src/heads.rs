//! Minecraft skin heads (face + hat layer) by player UUID, cut from the player's skin as
//! Mojang serves it (minotar.net as a backup; mc-heads.net served stale default skins).
//! Downloaded once and kept on disk (refreshed after a week, so skin changes show up).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use eframe::egui;

const MAX_AGE: Duration = Duration::from_secs(7 * 86400);

enum State {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

pub struct Heads {
    dir: PathBuf,
    states: HashMap<String, State>,
    tx: Sender<(String, Option<egui::ColorImage>)>,
    rx: Receiver<(String, Option<egui::ColorImage>)>,
    agent: ureq::Agent,
}

fn decode(bytes: &[u8]) -> Option<egui::ColorImage> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

impl Heads {
    pub fn new(dir: PathBuf) -> Heads {
        let (tx, rx) = channel();
        let agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_global(Some(Duration::from_secs(10)))
            .user_agent("RankedStats/0.1 (personal stats viewer)")
            .build()
            .into();
        Heads { dir, states: HashMap::new(), tx, rx, agent }
    }

    /// The head for this UUID, or None while it loads (or if it couldn't be fetched).
    pub fn get(&mut self, ctx: &egui::Context, uuid: &str) -> Option<egui::TextureHandle> {
        while let Ok((id, img)) = self.rx.try_recv() {
            let state = match img {
                Some(img) => State::Ready(ctx.load_texture(format!("head-{id}"), img, egui::TextureOptions::NEAREST)),
                None => State::Failed,
            };
            self.states.insert(id, state);
        }
        if uuid.is_empty() || !uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            return None;
        }
        match self.states.get(uuid) {
            Some(State::Ready(t)) => return Some(t.clone()),
            Some(_) => return None,
            None => {}
        }
        self.states.insert(uuid.to_string(), State::Loading);
        let (tx, dir, agent, id, ctx) = (self.tx.clone(), self.dir.clone(), self.agent.clone(), uuid.to_string(), ctx.clone());
        std::thread::spawn(move || {
            let path = dir.join(format!("{id}.png"));
            let fresh = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age < MAX_AGE);
            let cached = std::fs::read(&path).ok();
            let bytes = match (fresh, &cached) {
                (true, Some(b)) => Some(b.clone()),
                _ => from_mojang(&agent, &id)
                    .or_else(|| get_bytes(&agent, &format!("https://minotar.net/helm/{id}/32.png")))
                    .filter(|b| decode(b).is_some())
                    .inspect(|b| {
                        std::fs::create_dir_all(&dir).ok();
                        let _ = std::fs::write(&path, b);
                    })
                    // offline: an old head beats none
                    .or(cached),
            };
            let _ = tx.send((id, bytes.as_deref().and_then(decode)));
            ctx.request_repaint();
        });
        None
    }

    /// Heads still downloading (screenshot runs wait for these).
    #[cfg(debug_assertions)]
    pub fn loading(&self) -> usize {
        self.states.values().filter(|s| matches!(s, State::Loading)).count()
    }

    /// Draws a head (or a grey square while it loads) at the given size.
    pub fn show(&mut self, ui: &mut egui::Ui, uuid: &str, size: f32) -> egui::Response {
        match self.get(ui.ctx(), uuid) {
            Some(t) => ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(size, size)).corner_radius(3)),
            None => {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                ui.painter().rect_filled(rect, 3.0, crate::theme::CARD);
                resp
            }
        }
    }
}

fn get_bytes(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
    let mut r = agent.get(url).call().ok()?;
    if r.status().as_u16() != 200 {
        return None;
    }
    r.body_mut().read_to_vec().ok()
}

/// Face (8x8 at 8,8) with the hat layer (40,8) on top, from the skin Mojang has on file.
fn from_mojang(agent: &ureq::Agent, id: &str) -> Option<Vec<u8>> {
    let profile = get_bytes(agent, &format!("https://sessionserver.mojang.com/session/minecraft/profile/{id}"))?;
    let profile: serde_json::Value = serde_json::from_slice(&profile).ok()?;
    let value = profile["properties"].as_array()?.iter().find(|p| p["name"] == "textures")?["value"].as_str()?;
    let textures: serde_json::Value = serde_json::from_slice(&base64(value)?).ok()?;
    let url = textures["textures"]["SKIN"]["url"].as_str()?.replacen("http://", "https://", 1);
    let skin = image::load_from_memory(&get_bytes(agent, &url)?).ok()?.to_rgba8();
    if skin.width() < 64 || skin.height() < 32 {
        return None;
    }
    let mut head = image::RgbaImage::new(8, 8);
    for y in 0..8 {
        for x in 0..8 {
            let face = *skin.get_pixel(8 + x, 8 + y);
            let hat = *skin.get_pixel(40 + x, 8 + y);
            let px = if hat[3] > 0 { blend(face, hat) } else { face };
            head.put_pixel(x, y, image::Rgba([px[0], px[1], px[2], 255]));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(head).write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn blend(under: image::Rgba<u8>, over: image::Rgba<u8>) -> image::Rgba<u8> {
    let a = over[3] as u32;
    let mix = |u: u8, o: u8| ((o as u32 * a + u as u32 * (255 - a)) / 255) as u8;
    image::Rgba([mix(under[0], over[0]), mix(under[1], over[1]), mix(under[2], over[2]), 255])
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut buf, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        buf = (buf << 6) | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore] // network
    fn anjouu_head() {
        let h = super::Heads::new(std::env::temp_dir());
        let id = "625146b684804a29af2eaeb483a59ddf";
        let m = super::from_mojang(&h.agent, id);
        eprintln!("mojang: {:?}", m.as_ref().map(|b| b.len()));
        let t = super::get_bytes(&h.agent, &format!("https://minotar.net/helm/{id}/32.png"));
        eprintln!("minotar: {:?}", t.as_ref().map(|b| b.len()));
        assert!(m.is_some());
    }

    #[test]
    fn base64_decodes() {
        assert_eq!(super::base64("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
    }
}
