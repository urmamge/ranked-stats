//! Hand-drawn charts (egui painter).

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::splits::{DEATH_EVENT, DEATH_RESET_EVENT, RESET_EVENT, Split, SplitKind};
use crate::theme;

/// Percentile bar: how much of the comparison group is slower than you.
pub fn percentile_bar(ui: &mut Ui, p: Option<f64>, width: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 14.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, theme::CARD);
    if let Some(p) = p {
        let mut fill = rect;
        fill.set_width((rect.width() * p as f32).max(2.0));
        painter.rect_filled(fill, 4.0, theme::percentile_colour(p));
        let mid = rect.left() + rect.width() * 0.5;
        painter.line_segment([pos2(mid, rect.top()), pos2(mid, rect.bottom())], Stroke::new(1.0, theme::BG));
    }
    resp
}

/// Ranked Cards-style polygon: one spoke per split, further out = faster than more players.
pub fn radar(ui: &mut Ui, labels: &[String], values: &[Option<f64>], theirs: Option<&[Option<f64>]>, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size + 220.0, size + 70.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let c = rect.center();
    let r = size / 2.0;
    let n = labels.len();
    let angle = |i: usize| -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / n as f32;
    let at = |i: usize, f: f32| c + vec2(angle(i).cos(), angle(i).sin()) * r * f;
    for ring in [0.25, 0.5, 0.75, 1.0] {
        let pts: Vec<Pos2> = (0..n).map(|i| at(i, ring)).collect();
        painter.add(Shape::closed_line(
            pts,
            Stroke::new(if ring == 1.0 { 2.0 } else { 1.0 }, if ring == 0.5 { theme::DIM } else { theme::BORDER }),
        ));
    }
    for i in 0..n {
        painter.line_segment([c, at(i, 1.0)], Stroke::new(1.0, theme::BORDER));
    }
    if let Some(t) = theirs {
        let pts: Vec<Pos2> = (0..n).map(|i| at(i, t[i].unwrap_or(0.0).max(0.02) as f32)).collect();
        painter.add(Shape::closed_line(pts.clone(), Stroke::new(2.5, theme::THEM)));
        for p in &pts {
            painter.circle_filled(*p, 3.5, theme::THEM);
        }
    }
    let pts: Vec<Pos2> = (0..n).map(|i| at(i, values[i].unwrap_or(0.0).max(0.02) as f32)).collect();
    painter.add(Shape::convex_polygon(pts.clone(), theme::ACCENT.gamma_multiply(0.25), Stroke::NONE));
    painter.add(Shape::closed_line(pts.clone(), Stroke::new(2.5, theme::ACCENT)));
    for (i, p) in pts.iter().enumerate() {
        let col = values[i].map(theme::percentile_colour).unwrap_or(theme::DIM);
        painter.circle_filled(*p, 4.0, col);
    }
    for i in 0..n {
        let p = at(i, 1.18);
        let a = angle(i).cos();
        let align = if a > 0.3 {
            Align2::LEFT_CENTER
        } else if a < -0.3 {
            Align2::RIGHT_CENTER
        } else {
            Align2::CENTER_CENTER
        };
        let pct = values[i].map(|v| format!("{:.0}%", v * 100.0)).unwrap_or_else(|| "–".into());
        painter.text(p, align, &labels[i], FontId::proportional(14.0), theme::TEXT);
        painter.text(
            p + vec2(0.0, 15.0),
            align,
            pct,
            FontId::proportional(12.0),
            values[i].map(theme::percentile_colour).unwrap_or(theme::DIM),
        );
    }
}

pub struct Series<'a> {
    pub points: &'a [(f64, f64)],
    pub colour: Color32,
    pub dots: bool,
}

/// Line chart (x and y formatted by the callers). Hover shows the nearest point.
pub fn line_chart(
    ui: &mut Ui,
    series: &[Series],
    height: f32,
    fmt_y: &dyn Fn(f64) -> String,
    fmt_x: &dyn Fn(f64) -> String,
    fmt_x_long: &dyn Fn(f64) -> String,
    invert: bool,
) {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 8.0, theme::PANEL);
    let all: Vec<(f64, f64)> = series.iter().flat_map(|s| s.points.iter().copied()).collect();
    if all.is_empty() {
        painter.text(rect.center(), Align2::CENTER_CENTER, "No data", FontId::proportional(14.0), theme::DIM);
        return;
    }
    let plot = Rect::from_min_max(rect.min + vec2(70.0, 14.0), rect.max - vec2(16.0, 28.0));
    let (mut x0, mut x1) = (f64::MAX, f64::MIN);
    let (mut y0, mut y1) = (f64::MAX, f64::MIN);
    for &(x, y) in &all {
        x0 = x0.min(x);
        x1 = x1.max(x);
        y0 = y0.min(y);
        y1 = y1.max(y);
    }
    if x1 - x0 < 1.0 {
        x0 -= 1.0;
        x1 += 1.0;
    }
    let pad = ((y1 - y0) * 0.08).max(1.0);
    y0 = if y0 >= 0.0 { (y0 - pad).max(0.0) } else { y0 - pad };
    y1 += pad;
    let to_screen = |x: f64, y: f64| {
        let fx = ((x - x0) / (x1 - x0)) as f32;
        let mut fy = ((y - y0) / (y1 - y0)) as f32;
        if invert {
            fy = 1.0 - fy;
        }
        pos2(plot.left() + fx * plot.width(), plot.bottom() - fy * plot.height())
    };
    for i in 0..=4 {
        let y = y0 + (y1 - y0) * i as f64 / 4.0;
        let p = to_screen(x0, y);
        painter.line_segment([pos2(plot.left(), p.y), pos2(plot.right(), p.y)], Stroke::new(1.0, theme::BORDER));
        painter.text(pos2(plot.left() - 8.0, p.y), Align2::RIGHT_CENTER, fmt_y(y), FontId::proportional(12.0), theme::DIM);
    }
    for i in 0..=4 {
        let x = x0 + (x1 - x0) * i as f64 / 4.0;
        let p = to_screen(x, y0);
        let align = match i {
            0 => Align2::LEFT_TOP,
            4 => Align2::RIGHT_TOP,
            _ => Align2::CENTER_TOP,
        };
        painter.text(pos2(p.x, plot.bottom() + 6.0), align, fmt_x(x), FontId::proportional(12.0), theme::DIM);
    }
    for s in series {
        let pts: Vec<Pos2> = s.points.iter().map(|&(x, y)| to_screen(x, y)).collect();
        if s.dots {
            for p in &pts {
                painter.circle_filled(*p, 3.0, s.colour);
            }
        } else if pts.len() > 1 {
            painter.add(Shape::line(pts, Stroke::new(2.0, s.colour)));
        }
    }
    if let Some(hover) = resp.hover_pos() {
        let mut best: Option<(f32, f64, f64)> = None;
        for &(x, y) in series.first().map(|s| s.points).unwrap_or(&[]) {
            let d = to_screen(x, y).distance(hover);
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, x, y));
            }
        }
        if let Some((d, x, y)) = best
            && d < 40.0
        {
            let p = to_screen(x, y);
            painter.circle_stroke(p, 6.0, Stroke::new(2.0, theme::TEXT));
            let text = format!("{}  {}", fmt_y(y), fmt_x_long(x));
            let galley = painter.layout_no_wrap(text, FontId::proportional(13.0), theme::TEXT);
            let mut at = p + vec2(10.0, -26.0);
            if at.x + galley.size().x > rect.right() {
                at.x = p.x - 10.0 - galley.size().x;
            }
            let bg = Rect::from_min_size(at, galley.size()).expand(4.0);
            painter.rect_filled(bg, 4.0, theme::BG);
            painter.galley(at, galley, theme::TEXT);
        }
    }
}

pub struct Lane<'a> {
    pub name: &'a str,
    pub splits: &'a [Split],
    /// (time, event type) for this player, for death and reset markers.
    pub events: Vec<(u64, &'a str)>,
    pub finish: Option<u64>,
}

/// One row per player: coloured blocks per split, red dots for deaths, hollow dots for death
/// resets, white ticks for seed resets.
pub fn match_lanes(ui: &mut Ui, lanes: &[Lane], end_ms: u64) {
    let width = ui.available_width();
    let lane_h = 30.0;
    // wide enough for the longest name
    let label_w = lanes
        .iter()
        .map(|l| ui.painter().layout_no_wrap(l.name.to_string(), FontId::proportional(14.0), theme::TEXT).size().x)
        .fold(60.0f32, f32::max)
        + 14.0;
    let height = lanes.len() as f32 * (lane_h + 10.0) + 24.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter_at(rect);
    let track = Rect::from_min_max(rect.min + vec2(label_w, 0.0), pos2(rect.right() - 8.0, rect.bottom() - 24.0));
    let end = end_ms.max(1) as f32;
    let x_at = |ms: u64| track.left() + track.width() * (ms as f32 / end).min(1.0);
    let mut tooltip = None;
    for (li, lane) in lanes.iter().enumerate() {
        let top = rect.top() + li as f32 * (lane_h + 10.0);
        painter.text(pos2(rect.left(), top + lane_h / 2.0), Align2::LEFT_CENTER, lane.name, FontId::proportional(14.0), theme::TEXT);
        for s in lane.splits {
            let r = Rect::from_min_max(pos2(x_at(s.start_ms), top), pos2(x_at(s.end_ms), top + lane_h));
            let col = theme::split_colour(s.kind.index());
            let col = if s.finished { col } else { col.gamma_multiply(0.45) };
            painter.rect_filled(r.shrink2(vec2(0.5, 0.0)), 3.0, col);
            if r.width() > 46.0 {
                painter.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    short(s.kind),
                    FontId::proportional(12.0),
                    Color32::from_rgb(20, 18, 24),
                );
            }
            if let Some(h) = resp.hover_pos()
                && r.contains(h)
            {
                let state = if s.finished { "" } else { " (didn't finish)" };
                let mut deaths = String::new();
                if s.deaths > 0 {
                    deaths.push_str(&format!(", {} death{}", s.deaths, if s.deaths > 1 { "s" } else { "" }));
                }
                if s.death_resets > 0 {
                    deaths.push_str(&format!(", {} death reset{}", s.death_resets, if s.death_resets > 1 { "s" } else { "" }));
                }
                tooltip = Some(format!(
                    "{} {}{}{}\n{} → {}",
                    s.kind.name(),
                    crate::fmt::time(s.duration()),
                    state,
                    deaths,
                    crate::fmt::time(s.start_ms),
                    crate::fmt::time(s.end_ms)
                ));
            }
        }
        for (t, kind) in &lane.events {
            let x = x_at(*t);
            if *kind == DEATH_EVENT {
                painter.circle_filled(pos2(x, top + lane_h / 2.0), 5.0, theme::BAD);
                painter.circle_stroke(pos2(x, top + lane_h / 2.0), 5.0, Stroke::new(1.5, theme::BG));
            } else if *kind == DEATH_RESET_EVENT {
                painter.circle_filled(pos2(x, top + lane_h / 2.0), 5.0, theme::BG);
                painter.circle_stroke(pos2(x, top + lane_h / 2.0), 4.5, Stroke::new(2.0, theme::TEXT));
            } else if *kind == RESET_EVENT {
                painter.line_segment([pos2(x, top - 3.0), pos2(x, top + lane_h + 3.0)], Stroke::new(3.0, theme::TEXT));
            }
        }
        if let Some(f) = lane.finish {
            let x = x_at(f);
            painter.line_segment([pos2(x, top - 4.0), pos2(x, top + lane_h + 4.0)], Stroke::new(3.0, theme::WARN));
        }
    }
    let ticks = 6;
    for i in 0..=ticks {
        let ms = end_ms * i / ticks;
        let x = x_at(ms);
        let align = match i {
            0 => Align2::LEFT_TOP,
            i if i == ticks => Align2::RIGHT_TOP,
            _ => Align2::CENTER_TOP,
        };
        painter.text(pos2(x, track.bottom() + 6.0), align, crate::fmt::time_short(ms), FontId::proportional(12.0), theme::DIM);
    }
    painter.rect_stroke(track.expand2(vec2(0.0, 2.0)), 0.0, Stroke::NONE, StrokeKind::Inside);
    if let Some(t) = tooltip {
        resp.on_hover_text(t);
    }
}

fn short(k: SplitKind) -> &'static str {
    match k {
        SplitKind::Overworld => "OW",
        SplitKind::Nether => "Nether",
        SplitKind::Bastion => "Bastion",
        SplitKind::Fortress => "Fort",
        SplitKind::Blind => "Blind",
        SplitKind::Stronghold => "SH",
        SplitKind::End => "End",
    }
}
