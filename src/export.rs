//! Export: what to include (`ExportOptions`), the document built from it (`Doc`) and the three
//! outputs. Text is plain columns (optionally in a Discord code block); PNG and PDF share one
//! layout (`layout`), drawn with tiny-skia + Segoe UI for PNG and written by hand for PDF
//! (Helvetica, no extra crates), so the two look the same.

use serde::{Deserialize, Serialize};

// ---------- options ----------

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Pdf,
    Png,
    Txt,
}

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Pdf => "pdf",
            Format::Png => "png",
            Format::Txt => "txt",
        }
    }
}

/// Columns of a split-style table (splits, overworld types, bastion types).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct TableCols {
    pub mean: bool,
    pub median: bool,
    pub best: bool,
    pub runs: bool,
    pub compare: bool,
    pub them: bool,
    pub diff: bool,
    pub faster_than: bool,
    pub deaths: bool,
    pub died_in: bool,
    pub them_died: bool,
    pub deaths_diff: bool,
}

impl Default for TableCols {
    fn default() -> Self {
        TableCols {
            mean: true,
            median: false,
            best: false,
            runs: false,
            compare: true,
            them: true,
            diff: true,
            faster_than: false,
            deaths: false,
            died_in: true,
            them_died: true,
            deaths_diff: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct ExportOptions {
    pub format: Format,
    /// Text: wrap in a Discord code block.
    pub discord: bool,
    /// PDF: US Letter instead of A4.
    pub letter: bool,
    /// PDF/PNG: light page instead of dark.
    pub light: bool,
    /// PNG: 1600 px wide instead of 1080.
    pub wide: bool,

    pub header: bool,
    pub h_rank: bool,
    pub h_period: bool,

    /// Individual runs picked from the match list (the picks themselves aren't saved).
    pub runs: bool,
    pub r_time: bool,
    pub r_entered: bool,
    pub r_avg: bool,
    pub r_deaths: bool,
    pub r_opp: bool,

    pub overview: bool,
    /// Overview stats left out, as "group/label".
    pub overview_off: Vec<String>,
    /// Comparing with a player: their numbers beside yours.
    pub overview_them: bool,

    pub splits: bool,
    /// The split table's rows: the 7 splits with "Fortress → Blind" at 5.
    pub split_on: [bool; 8],
    pub split_cols: TableCols,

    pub steps: bool,
    pub step_on: [bool; 7],
    pub step_them: bool,
    pub step_diff: bool,
    pub step_since: bool,
    pub step_share: bool,
    pub step_occasional: bool,

    pub types: bool,
    pub ow: bool,
    pub ow_on: [bool; 5],
    pub bastion: bool,
    pub bastion_on: [bool; 4],
    pub type_cols: TableCols,

    pub matches: bool,
    pub match_count: usize,
    pub m_date: bool,
    pub m_opp: bool,
    pub m_result: bool,
    pub m_time: bool,
    pub m_elo: bool,
    pub m_deaths: bool,
    pub m_seed: bool,

    pub graphs: bool,
    pub g_elo: bool,
    pub g_finish: bool,
    pub g_split: [bool; 7],
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            format: Format::Txt,
            discord: true,
            letter: false,
            light: false,
            wide: false,
            header: true,
            h_rank: true,
            h_period: true,
            runs: false,
            r_time: true,
            r_entered: false,
            r_avg: true,
            r_deaths: true,
            r_opp: true,
            overview: false,
            overview_off: vec![],
            overview_them: true,
            splits: true,
            split_on: [true, true, true, true, true, false, true, true],
            split_cols: TableCols::default(),
            steps: false,
            step_on: [true, false, false, false, false, false, false],
            step_them: true,
            step_diff: true,
            step_since: false,
            step_share: false,
            step_occasional: false,
            types: false,
            ow: true,
            ow_on: [true; 5],
            bastion: true,
            bastion_on: [true; 4],
            type_cols: TableCols { compare: false, ..TableCols::default() },
            matches: false,
            match_count: 10,
            m_date: true,
            m_opp: true,
            m_result: true,
            m_time: true,
            m_elo: true,
            m_deaths: false,
            m_seed: false,
            graphs: false,
            g_elo: true,
            g_finish: false,
            g_split: [false; 7],
        }
    }
}

// ---------- document ----------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    Normal,
    Strong,
    Dim,
    Good,
    Bad,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Cell {
    pub text: String,
    pub tone: Tone,
}

impl Cell {
    pub fn new(t: impl Into<String>) -> Cell {
        Cell { text: t.into(), tone: Tone::Normal }
    }
    pub fn tone(t: impl Into<String>, tone: Tone) -> Cell {
        Cell { text: t.into(), tone }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Block {
    /// `left`: columns after the first that are words (left-aligned); numbers are right-aligned.
    Table { title: String, note: Option<String>, head: Vec<String>, rows: Vec<Vec<Cell>>, left: Vec<usize> },
    /// Each match as a dot plus the rolling average as a line. `time`: values are ms.
    Graph { title: String, time: bool, points: Vec<(i64, f64)>, avg: Vec<(i64, f64)> },
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Doc {
    pub title: String,
    pub sub: Vec<String>,
    pub blocks: Vec<Block>,
}

// ---------- text ----------

pub fn to_text(doc: &Doc, discord: bool) -> String {
    let mut lines: Vec<String> = Vec::new();
    if !doc.title.is_empty() {
        lines.push(doc.title.clone());
    }
    lines.extend(doc.sub.iter().cloned());
    if !lines.is_empty() {
        lines.push(String::new());
    }
    for b in &doc.blocks {
        let Block::Table { title, note, head, rows, left } = b else { continue };
        lines.push(title.clone());
        let mut all: Vec<Vec<&str>> = Vec::new();
        if !head.is_empty() {
            all.push(head.iter().map(|s| s.as_str()).collect());
        }
        for r in rows {
            all.push(r.iter().map(|c| c.text.as_str()).collect());
        }
        let cols = all.iter().map(|r| r.len()).max().unwrap_or(0);
        let mut w = vec![0usize; cols];
        for r in &all {
            for (i, c) in r.iter().enumerate() {
                w[i] = w[i].max(c.chars().count());
            }
        }
        for r in &all {
            let mut line = String::new();
            for (i, c) in r.iter().enumerate() {
                let n = c.chars().count();
                if i == 0 || left.contains(&i) {
                    if i > 0 {
                        line.push_str("  ");
                    }
                    line.push_str(c);
                    line.push_str(&" ".repeat(w[i] - n));
                } else {
                    line.push_str(&" ".repeat(w[i] - n + 2));
                    line.push_str(c);
                }
            }
            lines.push(line.trim_end().to_string());
        }
        if let Some(n) = note {
            lines.push(format!("({n})"));
        }
        lines.push(String::new());
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let body = lines.join("\n");
    if discord { format!("```\n{body}\n```") } else { body }
}

// ---------- layout (PNG + PDF) ----------

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub struct Palette {
    pub bg: Rgb,
    pub text: Rgb,
    pub dim: Rgb,
    pub stripe: Rgb,
    pub line: Rgb,
    pub good: Rgb,
    pub bad: Rgb,
    pub accent: Rgb,
}

impl Palette {
    pub fn new(light: bool) -> Palette {
        if light {
            Palette {
                bg: Rgb(255, 255, 255),
                text: Rgb(26, 24, 32),
                dim: Rgb(104, 98, 118),
                stripe: Rgb(244, 242, 247),
                line: Rgb(220, 216, 226),
                good: Rgb(27, 122, 58),
                bad: Rgb(180, 35, 35),
                accent: Rgb(98, 72, 196),
            }
        } else {
            Palette {
                bg: Rgb(30, 27, 37),
                text: Rgb(232, 228, 238),
                dim: Rgb(150, 142, 164),
                stripe: Rgb(38, 34, 48),
                line: Rgb(58, 52, 70),
                good: Rgb(98, 214, 132),
                bad: Rgb(255, 112, 112),
                accent: Rgb(170, 140, 255),
            }
        }
    }
    fn tone(&self, t: Tone) -> Rgb {
        match t {
            Tone::Normal | Tone::Strong => self.text,
            Tone::Dim => self.dim,
            Tone::Good => self.good,
            Tone::Bad => self.bad,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Op {
    /// `y` is the baseline. `right`: `x` is the right edge.
    Text { x: f32, y: f32, size: f32, bold: bool, c: Rgb, s: String, right: bool },
    Rect { x: f32, y: f32, w: f32, h: f32, c: Rgb },
    Line { pts: Vec<(f32, f32)>, w: f32, c: Rgb },
    Dot { x: f32, y: f32, r: f32, c: Rgb },
}

impl Op {
    fn right_by(mut self, dx: f32) -> Op {
        match &mut self {
            Op::Text { x, .. } | Op::Rect { x, .. } | Op::Dot { x, .. } => *x += dx,
            Op::Line { pts, .. } => pts.iter_mut().for_each(|q| q.0 += dx),
        }
        self
    }
}

pub struct Page {
    pub w: f32,
    pub h: f32,
    pub ops: Vec<Op>,
}

const MARGIN: f32 = 36.0;

/// Helvetica widths (1/1000 em) for ' '..='~'; PDF uses Helvetica and Segoe UI is close enough
/// for sizing columns (the PNG measures its own text when right-aligning).
const HELV: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667,
    667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500,
    556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
const HELV_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722,
    722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556,
    611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];

pub fn measure(s: &str, size: f32, bold: bool) -> f32 {
    let t = if bold { &HELV_BOLD } else { &HELV };
    s.chars()
        .map(|c| {
            let i = c as u32;
            if (32..127).contains(&i) { t[(i - 32) as usize] as f32 } else { 556.0 }
        })
        .sum::<f32>()
        * size
        / 1000.0
}

struct Pager {
    pages: Vec<Page>,
    ops: Vec<Op>,
    y: f32,
    w: f32,
    page_h: Option<f32>,
    /// The least of the width a table takes up.
    fill: f32,
}

impl Pager {
    /// Starts a new page if `h` more doesn't fit on this one.
    fn need(&mut self, h: f32) {
        if let Some(ph) = self.page_h
            && self.y + h > ph - MARGIN
            && self.y > MARGIN + 1.0
        {
            self.pages.push(Page { w: self.w, h: ph, ops: std::mem::take(&mut self.ops) });
            self.y = MARGIN;
        }
    }
    fn text(&mut self, x: f32, y: f32, size: f32, bold: bool, c: Rgb, s: &str, right: bool) {
        self.ops.push(Op::Text { x, y, size, bold, c, s: s.to_string(), right });
    }
    fn wrap(&mut self, s: &str, size: f32, c: Rgb) {
        // images use the system font, which can be a bit wider than Helvetica
        let slack = if self.page_h.is_none() { 1.1 } else { 1.0 };
        let max = (self.w - 2.0 * MARGIN) / slack;
        let mut line = String::new();
        let mut out = Vec::new();
        for word in s.split_whitespace() {
            let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if measure(&next, size, false) > max && !line.is_empty() {
                out.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = next;
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
        for l in out {
            self.need(size * 1.4);
            self.y += size * 1.4;
            let y = self.y;
            self.text(MARGIN, y, size, false, c, &l, false);
        }
    }
}

/// Lays the document out on pages `w` wide; `page_h` None = one page as tall as it needs.
pub fn layout(doc: &Doc, w: f32, page_h: Option<f32>, pal: &Palette) -> Vec<Page> {
    let mut p = Pager { pages: vec![], ops: vec![], y: MARGIN, w, page_h, fill: 0.55 };

    if !doc.title.is_empty() || !doc.sub.is_empty() {
        if !doc.title.is_empty() {
            p.y += 18.0;
            let y = p.y;
            p.text(MARGIN, y, 20.0, true, pal.text, &doc.title, false);
            p.y += 6.0;
        }
        for s in &doc.sub {
            p.y += 14.0;
            let y = p.y;
            p.text(MARGIN, y, 10.0, false, pal.dim, s, false);
        }
        p.y += 12.0;
        let y = p.y;
        p.ops.push(Op::Line { pts: vec![(MARGIN, y), (w - MARGIN, y)], w: 1.0, c: pal.line });
        p.y += 10.0;
    }

    if page_h.is_none() && w >= TWO_COLUMNS {
        two_columns(&mut p, &doc.blocks, pal);
    } else {
        for b in &doc.blocks {
            block(&mut p, b, pal);
        }
    }

    p.y += 10.0;
    // in the bottom margin of a PDF page, so it never gets a page to itself
    let y = page_h.map_or(p.y, |ph| ph - MARGIN / 2.0);
    p.text(MARGIN, y, 7.5, false, pal.dim, &format!("Ranked Stats · {}", crate::fmt::full_date(crate::fmt::now())), false);
    p.y += MARGIN;
    let h = page_h.unwrap_or(p.y);
    p.pages.push(Page { w, h, ops: std::mem::take(&mut p.ops) });
    p.pages
}

/// Images at least this wide put narrow tables side by side.
const TWO_COLUMNS: f32 = 700.0;
const COLUMN_GAP: f32 = 24.0;

/// Narrow tables go in whichever column is shorter. Graphs, wide tables and a table with nothing
/// to sit next to get the full width.
fn two_columns(p: &mut Pager, blocks: &[Block], pal: &Palette) {
    let col = (p.w - 2.0 * MARGIN - COLUMN_GAP) / 2.0;
    p.fill = 1.0;
    for group in blocks.chunk_by(|a, b| narrow(a, col) && narrow(b, col)) {
        if let [b] = group {
            block(p, b, pal);
            continue;
        }
        let mut ys = [p.y; 2];
        for (n, b) in group.iter().enumerate() {
            let i = usize::from(ys[1] < ys[0]);
            let mut c = Pager { pages: vec![], ops: vec![], y: ys[i], w: col + 2.0 * MARGIN, page_h: None, fill: 1.0 };
            block(&mut c, b, pal);
            // the last one shouldn't hang far below the other column
            if n >= 2 && n + 1 == group.len() && c.y - ys[1 - i] > 100.0 {
                p.y = ys[0].max(ys[1]);
                block(p, b, pal);
                ys = [p.y; 2];
                break;
            }
            ys[i] = c.y;
            let dx = i as f32 * (col + COLUMN_GAP);
            p.ops.extend(c.ops.into_iter().map(|o| o.right_by(dx)));
        }
        p.y = ys[0].max(ys[1]);
    }
}

/// Whether a table fits in `w` without its text getting much smaller. A long one would leave
/// nothing but empty space beside it.
fn narrow(b: &Block, w: f32) -> bool {
    match b {
        Block::Table { head, rows, .. } => rows.len() <= 15 && column_widths(head, rows, 8.5).iter().sum::<f32>() * 1.04 <= w,
        Block::Graph { .. } => false,
    }
}

fn column_widths(head: &[String], rows: &[Vec<Cell>], fs: f32) -> Vec<f32> {
    let cols = rows.iter().map(|r| r.len()).chain([head.len()]).max().unwrap_or(0);
    let mut wv = vec![0f32; cols];
    for (i, h) in head.iter().enumerate() {
        wv[i] = wv[i].max(measure(h, fs - 1.0, true));
    }
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            wv[i] = wv[i].max(measure(&c.text, fs, c.tone == Tone::Strong || i == 0));
        }
    }
    wv.iter().map(|x| x + fs * 1.6).collect()
}

fn block(p: &mut Pager, b: &Block, pal: &Palette) {
    let avail = p.w - 2.0 * MARGIN;
    match b {
        Block::Table { title, note, head, rows, left } => {
            let cols = rows.iter().map(|r| r.len()).chain([head.len()]).max().unwrap_or(0);
            if cols == 0 {
                return;
            }
            let mut fs = 9.5f32;
            let widths = |fs: f32| column_widths(head, rows, fs);
            // a little slack: the PNG's Segoe UI isn't exactly Helvetica
            let mut wv = widths(fs);
            while wv.iter().sum::<f32>() * 1.04 > avail && fs > 5.5 {
                fs -= 0.25;
                wv = widths(fs);
            }
            let table_w = wv.iter().sum::<f32>().min(avail).max(avail * p.fill);
            // spare width goes to the first column so numbers stay together on the right
            let spare = table_w - wv.iter().sum::<f32>();
            // (unless that leaves a huge gap: then every column gets some)
            if p.fill == 1.0 && spare > avail * 0.3 {
                wv.iter_mut().for_each(|x| *x += spare / cols as f32);
            } else if spare > 0.0 {
                wv[0] += spare;
            }
            let rh = fs * 1.85;
            p.need(22.0 + rh * (2.0 + (rows.len().min(3) as f32)));
            p.y += 16.0;
            let y = p.y;
            p.text(MARGIN, y, 11.5, true, pal.accent, title, false);
            p.y += 6.0;
            let row_at = |p: &mut Pager, cells: &[(String, Rgb, bool)], size: f32| {
                let base = p.y + rh * 0.68;
                let mut x = MARGIN;
                for (i, (s, c, bold)) in cells.iter().enumerate() {
                    if i == 0 || left.contains(&i) {
                        p.text(x + 4.0, base, size, *bold, *c, s, false);
                    } else {
                        p.text(x + wv[i] - 4.0, base, size, *bold, *c, s, true);
                    }
                    x += wv[i];
                }
            };
            if !head.is_empty() {
                p.need(rh);
                let cells: Vec<(String, Rgb, bool)> = head.iter().map(|h| (h.clone(), pal.dim, true)).collect();
                row_at(p, &cells, fs - 1.0);
                p.y += rh;
                let y = p.y;
                p.ops.push(Op::Line { pts: vec![(MARGIN, y), (MARGIN + table_w, y)], w: 0.8, c: pal.line });
            }
            for (ri, r) in rows.iter().enumerate() {
                p.need(rh);
                if ri % 2 == 1 {
                    let y = p.y;
                    p.ops.push(Op::Rect { x: MARGIN, y, w: table_w, h: rh, c: pal.stripe });
                }
                let cells: Vec<(String, Rgb, bool)> =
                    r.iter().enumerate().map(|(i, c)| (c.text.clone(), pal.tone(c.tone), c.tone == Tone::Strong || i == 0)).collect();
                row_at(p, &cells, fs);
                p.y += rh;
            }
            if let Some(n) = note {
                p.y += 2.0;
                p.wrap(n, 7.5, pal.dim);
            }
            p.y += 8.0;
        }
        Block::Graph { title, time, points, avg } => {
            let gh = 140.0;
            p.need(26.0 + gh + 30.0);
            p.y += 16.0;
            let y = p.y;
            p.text(MARGIN, y, 11.5, true, pal.accent, title, false);
            p.y += 8.0;
            let (x0, y0, gw) = (MARGIN, p.y, avail);
            p.ops.push(Op::Rect { x: x0, y: y0, w: gw, h: gh, c: pal.stripe });
            if points.len() >= 2 {
                let (tmin, tmax) = (points.first().unwrap().0, points.last().unwrap().0);
                let lo = points.iter().map(|q| q.1).fold(f64::MAX, f64::min);
                let hi = points.iter().map(|q| q.1).fold(f64::MIN, f64::max);
                let padv = ((hi - lo) * 0.08).max(1.0);
                let (lo, hi) = (lo - padv, hi + padv);
                let left = 46.0;
                let sx = |t: i64| x0 + left + (gw - left - 10.0) * ((t - tmin) as f32 / (tmax - tmin).max(1) as f32);
                let sy = |v: f64| y0 + 8.0 + (gh - 16.0) * (1.0 - ((v - lo) / (hi - lo)) as f32);
                let lab = |v: f64| if *time { crate::fmt::time_short(v.max(0.0) as u64) } else { format!("{}", v.round() as i64) };
                for v in [hi - padv, (hi + lo) / 2.0, lo + padv] {
                    let yy = sy(v);
                    p.ops.push(Op::Line { pts: vec![(x0 + left, yy), (x0 + gw - 10.0, yy)], w: 0.5, c: pal.line });
                    p.text(x0 + left - 6.0, yy + 3.0, 7.5, false, pal.dim, &lab(v), true);
                }
                for q in points {
                    p.ops.push(Op::Dot { x: sx(q.0), y: sy(q.1), r: 1.6, c: pal.dim });
                }
                if avg.len() >= 2 {
                    p.ops.push(Op::Line { pts: avg.iter().map(|q| (sx(q.0), sy(q.1))).collect(), w: 1.8, c: pal.accent });
                }
                let yb = y0 + gh + 11.0;
                p.text(x0 + left, yb, 7.5, false, pal.dim, &crate::fmt::date(tmin), false);
                p.text(x0 + gw - 10.0, yb, 7.5, false, pal.dim, &crate::fmt::date(tmax), true);
            } else {
                p.text(x0 + 12.0, y0 + gh / 2.0, 9.0, false, pal.dim, "Not enough matches for a graph", false);
            }
            p.y += gh + 16.0;
            p.wrap("Dots: each match. Line: average of the last 10.", 7.5, pal.dim);
            p.y += 8.0;
        }
    }
}

// ---------- PNG ----------

pub struct Fonts {
    regular: ab_glyph::FontVec,
    bold: ab_glyph::FontVec,
}

impl Fonts {
    /// Segoe UI from the Windows fonts folder (Arial if it's missing); Linux: the system sans-serif.
    pub fn load() -> Option<Fonts> {
        use crate::platform::{Font, font};
        let read = |k: Font| font(k).and_then(|b| ab_glyph::FontVec::try_from_vec(b).ok());
        Some(Fonts { regular: read(Font::Regular)?, bold: read(Font::Bold).or_else(|| read(Font::Regular))? })
    }

    fn width(&self, s: &str, px: f32, bold: bool) -> f32 {
        use ab_glyph::{Font, ScaleFont};
        let f = if bold { &self.bold } else { &self.regular };
        let Some(scale) = em_scale(f, px) else { return 0.0 };
        let sf = f.as_scaled(scale);
        let mut w = 0.0;
        let mut prev = None;
        for c in s.chars() {
            let id = f.glyph_id(c);
            if let Some(p) = prev {
                w += sf.kern(p, id);
            }
            w += sf.h_advance(id);
            prev = Some(id);
        }
        w
    }

    fn draw(&self, pm: &mut tiny_skia::Pixmap, s: &str, x: f32, y: f32, px: f32, bold: bool, c: Rgb) {
        use ab_glyph::{Font, ScaleFont, point};
        let f = if bold { &self.bold } else { &self.regular };
        let Some(scale) = em_scale(f, px) else { return };
        let sf = f.as_scaled(scale);
        let (pw, ph) = (pm.width() as i32, pm.height() as i32);
        let data = pm.data_mut();
        let mut pen = x;
        let mut prev = None;
        for ch in s.chars() {
            let id = f.glyph_id(ch);
            if let Some(p) = prev {
                pen += sf.kern(p, id);
            }
            let g = id.with_scale_and_position(scale, point(pen, y));
            if let Some(o) = f.outline_glyph(g) {
                let b = o.px_bounds();
                o.draw(|gx, gy, cov| {
                    let (xx, yy) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                    if xx < 0 || yy < 0 || xx >= pw || yy >= ph {
                        return;
                    }
                    let i = ((yy * pw + xx) * 4) as usize;
                    let a = cov.clamp(0.0, 1.0);
                    for (k, v) in [c.0, c.1, c.2].into_iter().enumerate() {
                        data[i + k] = (data[i + k] as f32 * (1.0 - a) + v as f32 * a).round() as u8;
                    }
                    data[i + 3] = 255;
                });
            }
            pen += sf.h_advance(id);
            prev = Some(id);
        }
    }
}

/// The scale that makes one em `px` pixels (ab_glyph's own scale is the line height).
fn em_scale(f: &ab_glyph::FontVec, px: f32) -> Option<ab_glyph::PxScale> {
    use ab_glyph::Font;
    let upem = f.units_per_em()?;
    Some(ab_glyph::PxScale::from(px * f.height_unscaled() / upem))
}

/// Draws one laid-out page at `scale` pixels per point.
pub fn render_png(page: &Page, scale: f32, fonts: Option<&Fonts>, pal: &Palette) -> Option<tiny_skia::Pixmap> {
    use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};
    let mut pm = Pixmap::new((page.w * scale).round() as u32, (page.h * scale).round() as u32)?;
    pm.fill(tiny_skia::Color::from_rgba8(pal.bg.0, pal.bg.1, pal.bg.2, 255));
    let paint = |c: Rgb| {
        let mut p = Paint::default();
        p.set_color_rgba8(c.0, c.1, c.2, 255);
        p.anti_alias = true;
        p
    };
    for op in &page.ops {
        match op {
            Op::Rect { x, y, w, h, c } => {
                if let Some(r) = Rect::from_xywh(x * scale, y * scale, w * scale, h * scale) {
                    pm.fill_rect(r, &paint(*c), Transform::identity(), None);
                }
            }
            Op::Line { pts, w, c } => {
                let mut pb = PathBuilder::new();
                for (i, (x, y)) in pts.iter().enumerate() {
                    if i == 0 { pb.move_to(x * scale, y * scale) } else { pb.line_to(x * scale, y * scale) }
                }
                if let Some(path) = pb.finish() {
                    let st = Stroke { width: w * scale, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
                    pm.stroke_path(&path, &paint(*c), &st, Transform::identity(), None);
                }
            }
            Op::Dot { x, y, r, c } => {
                if let Some(path) = PathBuilder::from_circle(x * scale, y * scale, r * scale) {
                    pm.fill_path(&path, &paint(*c), FillRule::Winding, Transform::identity(), None);
                }
            }
            Op::Text { .. } => {}
        }
    }
    // text last, straight onto the (opaque) pixels
    if let Some(f) = fonts {
        for op in &page.ops {
            if let Op::Text { x, y, size, bold, c, s, right } = op {
                let px = size * scale;
                let xx = if *right { x * scale - f.width(s, px, *bold) } else { x * scale };
                f.draw(&mut pm, s, xx, y * scale, px, *bold, *c);
            }
        }
    }
    Some(pm)
}

// ---------- PDF ----------

/// Text in the standard fonts' WinAnsi encoding (anything else becomes '?').
fn win_ansi(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| match c {
            ' '..='~' => c as u8,
            '–' => 0x96,
            '—' => 0x97,
            '−' => b'-',
            '’' => 0x92,
            '…' => 0x85,
            '→' => b'>',
            c if (0xA0..=0xFF).contains(&(c as u32)) => c as u8,
            _ => b'?',
        })
        .collect()
}

pub fn render_pdf(pages: &[Page], pal: &Palette) -> Vec<u8> {
    use std::fmt::Write;
    let col = |c: Rgb| format!("{:.3} {:.3} {:.3}", c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0);
    let mut objs: Vec<Vec<u8>> = Vec::new();
    // 1 catalog, 2 pages, 3 Helvetica, 4 Helvetica-Bold, then (page, content) pairs
    let n = pages.len();
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 5 + i * 2)).collect();
    objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objs.push(format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")).into_bytes());
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec());
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>".to_vec());
    for (i, pg) in pages.iter().enumerate() {
        let h = pg.h;
        let mut c: Vec<u8> = Vec::new();
        let mut s = String::new();
        let _ = writeln!(s, "{} rg 0 0 {:.2} {:.2} re f", col(pal.bg), pg.w, pg.h);
        for op in &pg.ops {
            match op {
                Op::Rect { x, y, w, h: rh, c: cc } => {
                    let _ = writeln!(s, "{} rg {:.2} {:.2} {:.2} {:.2} re f", col(*cc), x, h - y - rh, w, rh);
                }
                Op::Line { pts, w, c: cc } => {
                    let _ = write!(s, "{} RG {:.2} w 1 J 1 j", col(*cc), w);
                    for (k, (x, y)) in pts.iter().enumerate() {
                        let _ = write!(s, " {:.2} {:.2} {}", x, h - y, if k == 0 { "m" } else { "l" });
                    }
                    let _ = writeln!(s, " S");
                }
                Op::Dot { x, y, r, c: cc } => {
                    let _ = writeln!(s, "{} RG {:.2} w 1 J {:.2} {:.2} m {:.2} {:.2} l S", col(*cc), r * 2.0, x, h - y, x, h - y);
                }
                Op::Text { x, y, size, bold, c: cc, s: t, right } => {
                    let xx = if *right { x - measure(t, *size, *bold) } else { *x };
                    let hex: String = win_ansi(t).iter().map(|b| format!("{b:02X}")).collect();
                    let _ = writeln!(s, "BT /{} {:.2} Tf {} rg {:.2} {:.2} Td <{}> Tj ET", if *bold { "F2" } else { "F1" }, size, col(*cc), xx, h - y, hex);
                }
            }
        }
        c.extend_from_slice(s.as_bytes());
        let _ = i;
        objs.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>",
                pg.w,
                pg.h,
                objs.len() + 2
            )
            .into_bytes(),
        );
        let mut stream = format!("<< /Length {} >>\nstream\n", c.len()).into_bytes();
        stream.extend_from_slice(&c);
        stream.extend_from_slice(b"\nendstream");
        objs.push(stream);
    }
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    let mut x = format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
    for o in offsets {
        x.push_str(&format!("{o:010} 00000 n \n"));
    }
    x.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1));
    out.extend_from_slice(x.as_bytes());
    out
}

/// Page size in points for the format.
pub fn page_size(o: &ExportOptions) -> (f32, Option<f32>) {
    match o.format {
        Format::Pdf if o.letter => (612.0, Some(792.0)),
        Format::Pdf => (595.0, Some(842.0)),
        // PNG: 2 px per point at 1080 wide; the wide one gets more room rather than bigger text
        _ => (if o.wide { 800.0 } else { 540.0 }, None),
    }
}

/// PNG pixels per point.
pub fn png_scale(o: &ExportOptions) -> f32 {
    if o.wide { 1600.0 / 800.0 } else { 1080.0 / 540.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Doc {
        Doc {
            title: "lady_slayer".into(),
            sub: vec!["Ranked matches · This season".into()],
            blocks: vec![Block::Table {
                title: "Split times".into(),
                note: Some("A note".into()),
                head: vec!["Split".into(), "You".into(), "Them".into()],
                rows: vec![vec![Cell::new("Overworld"), Cell::new("3:58.1"), Cell::tone("-0:12", Tone::Good)], vec![Cell::new("End"), Cell::new("1:24.0"), Cell::new("–")]],
                left: vec![],
            }],
        }
    }

    #[test]
    fn text_columns_line_up() {
        let t = to_text(&doc(), true);
        assert!(t.starts_with("```\nlady_slayer\n"));
        assert!(t.ends_with("\n```"));
        let rows: Vec<&str> = t.lines().filter(|l| l.starts_with("Overworld") || l.starts_with("End")).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].chars().count(), rows[1].chars().count());
    }

    #[test]
    fn pdf_is_well_formed() {
        let pal = Palette::new(true);
        let pages = layout(&doc(), 595.0, Some(842.0), &pal);
        let pdf = render_pdf(&pages, &pal);
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.starts_with("%PDF-1.4"));
        assert!(s.contains("/Count 1"));
        // every xref offset points at its "N 0 obj"
        let xref_at: usize = s.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        let table = &s[xref_at..];
        for (i, line) in table.lines().skip(3).take_while(|l| l.ends_with(" n ")).enumerate() {
            let off: usize = line[..10].parse().unwrap();
            assert!(s[off..].starts_with(&format!("{} 0 obj", i + 1)));
        }
    }

    #[test]
    fn wide_images_use_both_columns() {
        let table = |n: usize| Block::Table { title: "T".into(), note: None, head: vec![], rows: vec![vec![Cell::new("Row"), Cell::new("1:00.0")]; n], left: vec![] };
        let d = Doc { title: String::new(), sub: vec![], blocks: vec![table(8), table(3), table(3)] };
        let titles = |w: f32| -> Vec<(f32, f32)> {
            let p = layout(&d, w, None, &Palette::new(false)).remove(0);
            assert!(p.ops.iter().all(|o| !matches!(o, Op::Rect { x, w: rw, .. } if x + rw > w - MARGIN + 0.1)));
            p.ops.iter().filter_map(|o| if let Op::Text { x, y, s, .. } = o && s == "T" { Some((*x, *y)) } else { None }).collect()
        };
        let t = titles(800.0);
        assert_eq!(t[0].1, t[1].1);
        assert!(t[1].0 > 400.0 && t[2].0 == t[1].0 && t[2].1 > t[1].1);
        assert!(titles(540.0).iter().all(|q| q.0 == MARGIN));
        for blocks in [vec![table(3), table(50)], vec![table(3), table(3), table(12)]] {
            let d = Doc { title: String::new(), sub: vec![], blocks };
            assert!(layout(&d, 800.0, None, &Palette::new(false))[0].ops.iter().any(|o| matches!(o, Op::Rect { w, .. } if *w > 700.0)));
        }
    }

    #[test]
    fn long_documents_get_more_pages() {
        let mut d = doc();
        let rows = (0..200).map(|i| vec![Cell::new(format!("Row {i}")), Cell::new("1:00.0")]).collect();
        d.blocks.push(Block::Table { title: "Many".into(), note: None, head: vec![], rows, left: vec![] });
        let pal = Palette::new(false);
        assert!(layout(&d, 595.0, Some(842.0), &pal).len() >= 3);
        assert_eq!(layout(&d, 540.0, None, &pal).len(), 1);
    }
}
