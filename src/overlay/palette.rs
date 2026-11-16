//! Overlay colours: the default black, three mixes made from the player's skin colours, or the
//! user's own.

use super::{Colours, Mix};

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Scheme {
    pub bg: [u8; 3],
    pub text: String,
    pub dim: String,
    pub label: String,
    pub line: String,
    pub good: String,
    pub bad: String,
    pub hi: String,
}

pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn to_hsl(c: [u8; 3]) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|v| v as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> [u8; 3] {
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    if s == 0.0 {
        let v = (l * 255.0).round() as u8;
        return [v, v, v];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).round() as u8
    };
    [f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0)]
}

fn shade(c: [u8; 3], l: f32, max_s: f32) -> [u8; 3] {
    let (h, s, _) = to_hsl(c);
    from_hsl(h, s.min(max_s), l)
}

/// The main colours of an image (the skin head), most used first.
pub fn colours(png: &[u8]) -> Vec<[u8; 3]> {
    let Ok(img) = image::load_from_memory(png) else { return vec![] };
    let px: Vec<[f32; 3]> = img.to_rgba8().pixels().filter(|p| p.0[3] > 128).map(|p| [p.0[0] as f32, p.0[1] as f32, p.0[2] as f32]).collect();
    if px.is_empty() {
        return vec![];
    }
    // k-means from evenly spread starting points (deterministic)
    let k = 5.min(px.len());
    let mut cent: Vec<[f32; 3]> = (0..k).map(|i| px[i * px.len() / k]).collect();
    let mut counts = vec![0usize; k];
    for _ in 0..15 {
        let mut sums = vec![[0f32; 3]; k];
        counts = vec![0; k];
        for p in &px {
            let i = (0..k)
                .min_by(|&a, &b| {
                    let d = |c: &[f32; 3]| (0..3).map(|j| (p[j] - c[j]).powi(2)).sum::<f32>();
                    d(&cent[a]).total_cmp(&d(&cent[b]))
                })
                .unwrap();
            counts[i] += 1;
            (0..3).for_each(|j| sums[i][j] += p[j]);
        }
        for i in 0..k {
            if counts[i] > 0 {
                cent[i] = sums[i].map(|v| v / counts[i] as f32);
            }
        }
    }
    let mut out: Vec<([u8; 3], usize)> = cent.iter().zip(counts).filter(|(_, n)| *n > 0).map(|(c, n)| (c.map(|v| v.round() as u8), n)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1));
    out.dedup_by(|a, b| a.0 == b.0);
    out.into_iter().map(|x| x.0).collect()
}

pub fn default_scheme() -> Scheme {
    Scheme {
        bg: [0, 0, 0],
        text: "#ffffff".into(),
        dim: "#a4a4a9".into(),
        label: "#a4a4a9".into(),
        line: "#2c2c30".into(),
        good: "#62d684".into(),
        bad: "#ff7070".into(),
        hi: "#1b1b1f".into(),
    }
}

/// A mix made from the skin's colours.
pub fn skin_scheme(cols: &[[u8; 3]], mix: Mix) -> Scheme {
    if cols.is_empty() {
        return default_scheme();
    }
    let sat = |c: &[u8; 3]| {
        let (_, s, l) = to_hsl(*c);
        // a colour, not near-white or near-black
        s * (1.0 - (l - 0.5).abs() * 1.6).max(0.0)
    };
    let accent = *cols.iter().max_by(|a, b| sat(a).total_cmp(&sat(b))).unwrap();
    let muted = *cols.iter().filter(|c| **c != accent).min_by(|a, b| to_hsl(**a).1.total_cmp(&to_hsl(**b).1)).unwrap_or(&accent);
    let lightest = *cols.iter().max_by(|a, b| to_hsl(**a).2.total_cmp(&to_hsl(**b).2)).unwrap();
    match mix {
        Mix::Bold => Scheme {
            bg: shade(accent, 0.11, 0.6),
            text: "#ffffff".into(),
            dim: hex(shade(accent, 0.80, 0.4)),
            label: hex(shade(accent, 0.72, 0.8)),
            line: hex(shade(accent, 0.22, 0.4)),
            good: "#7be08f".into(),
            bad: "#ff9a8a".into(),
            hi: hex(shade(accent, 0.16, 0.5)),
        },
        Mix::Muted => Scheme {
            bg: shade(muted, 0.12, 0.25),
            text: "#ffffff".into(),
            dim: hex(shade(muted, 0.78, 0.3)),
            label: hex(shade(accent, 0.65, 0.8)),
            line: hex(shade(muted, 0.24, 0.2)),
            good: "#62d684".into(),
            bad: "#ff7a7a".into(),
            hi: hex(shade(muted, 0.17, 0.25)),
        },
        Mix::Light => {
            let bg = shade(lightest, 0.93_f32.max(to_hsl(lightest).2.min(0.96)), 0.35);
            Scheme {
                bg,
                text: "#1a1416".into(),
                dim: hex(shade(muted, 0.36, 0.2)),
                label: hex(shade(accent, 0.40, 0.8)),
                line: hex(shade(bg, 0.83, 0.2)),
                good: "#1b7a3a".into(),
                bad: "#b8302f".into(),
                hi: hex(shade(bg, 0.88, 0.2)),
            }
        }
    }
}

pub fn scheme(c: Colours, skin: &[[u8; 3]]) -> Scheme {
    match c {
        Colours::Default => default_scheme(),
        Colours::Skin(m) => skin_scheme(skin, m),
        Colours::Custom { bg, text, label } => Scheme {
            bg,
            text: hex(text),
            dim: hex(text),
            label: hex(label),
            line: "rgba(255,255,255,0.15)".into(),
            good: "#62d684".into(),
            bad: "#ff7070".into(),
            hi: "rgba(255,255,255,0.07)".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_round_trips() {
        for c in [[216, 63, 64], [241, 238, 233], [10, 200, 30], [0, 0, 0]] {
            let (h, s, l) = to_hsl(c);
            let back = from_hsl(h, s, l);
            for i in 0..3 {
                assert!((back[i] as i32 - c[i] as i32).abs() <= 1, "{c:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn red_skin_gives_a_dark_red_bold_mix() {
        let cols = vec![[216, 63, 64], [241, 238, 233], [184, 192, 208], [155, 158, 166]];
        let s = skin_scheme(&cols, Mix::Bold);
        assert!(s.bg[0] > s.bg[1] && s.bg[0] < 60, "{:?}", s.bg);
        let light = skin_scheme(&cols, Mix::Light);
        assert!(light.bg.iter().all(|v| *v > 220));
    }
}
