//! A tiny web server on 127.0.0.1 for OBS browser sources:
//! `/overlay/<id>` is the page, `/data/<id>` its numbers (the page asks twice a second),
//! `/head/<uuid>.png` the skin head. Only this PC can reach it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use super::engine::Engine;

/// Changing the port in Settings starts a second one. The old port keeps working until the app
/// is closed.
pub fn start(engine: Arc<Engine>, port: u16) {
    std::thread::spawn(move || {
        // changed back to a port it's still listening on
        if engine.ports.lock().unwrap().contains(&port) {
            engine.status.lock().unwrap().server = Some(Ok(port));
            return;
        }
        let listener = match TcpListener::bind(("127.0.0.1", port)) {
            Ok(l) => {
                engine.ports.lock().unwrap().push(port);
                engine.status.lock().unwrap().server = Some(Ok(port));
                l
            }
            Err(e) => {
                engine.status.lock().unwrap().server = Some(Err(format!("Couldn't use port {port} ({e}). Pick another one in Settings.")));
                return;
            }
        };
        for stream in listener.incoming().flatten() {
            let e = engine.clone();
            std::thread::spawn(move || {
                let _ = handle(stream, &e);
            });
        }
    });
}

fn handle(mut s: TcpStream, e: &Engine) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new((&s).take(64 << 10));
    let mut head = Vec::new();
    // as far as the blank line after the headers
    while !head.ends_with(b"\r\n\r\n") {
        if reader.read_until(b'\n', &mut head)? == 0 {
            return Ok(());
        }
    }
    let head = String::from_utf8_lossy(&head);
    let full = head.split_whitespace().nth(1).unwrap_or("/");
    let (path, query) = full.split_once('?').unwrap_or((full, ""));
    let (status, ctype, body): (&str, &str, Vec<u8>) = if !allowed(&head, path) {
        ("403 Forbidden", "text/plain", b"not allowed".to_vec())
    } else if let Some(id) = path.strip_prefix("/overlay/") {
        match id.parse::<u32>() {
            Ok(_) => ("200 OK", "text/html; charset=utf-8", PAGE.replace("__PAGE_VERSION__", &page_version()).into_bytes()),
            Err(_) => not_found(),
        }
    } else if let Some(id) = path.strip_prefix("/data/") {
        let p = id.parse::<u32>().ok().and_then(|i| e.out.lock().unwrap().get(&i).cloned());
        // `page` lets an open page notice the app has a newer one and reload itself
        let mut v = match p {
            Some(p) => serde_json::to_value(&p).unwrap_or_default(),
            None => serde_json::json!({ "visible": false }),
        };
        v["page"] = serde_json::Value::String(page_version());
        let json = serde_json::to_vec(&v).unwrap_or_default();
        ("200 OK", "application/json", json)
    } else if let Some(f) = path.strip_prefix("/head/") {
        let uuid = f.trim_end_matches(".png");
        match (uuid.len() == 32 && uuid.chars().all(|c| c.is_ascii_hexdigit())).then(|| std::fs::read(e.heads_dir.join(format!("{uuid}.png"))).ok()).flatten() {
            Some(b) => ("200 OK", "image/png", b),
            None => not_found(),
        }
    } else if let Some(id) = path.strip_prefix("/measured/") {
        // the page says how big it really is, so the app can say what size to make the source
        let num = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(k)?.strip_prefix('=')?.parse::<u32>().ok());
        if let (Ok(id), Some(w), Some(h)) = (id.parse::<u32>(), num("w"), num("h")) {
            // the biggest it's been (a running match is wider than between matches)
            let mut m = e.measured.lock().unwrap();
            let old = m.get(&id).copied().unwrap_or((0, 0));
            m.insert(id, (old.0.max(w.min(4000)), old.1.max(h.min(4000))));
        }
        ("200 OK", "text/plain", b"ok".to_vec())
    } else if path == "/app/show" || path == "/app/ping" {
        if path == "/app/show" {
            crate::tray::show();
        }
        ("200 OK", "text/plain", b"ranked-stats".to_vec())
    } else if path == "/" {
        let cfg = e.cfg.lock().unwrap().clone();
        let links: String = cfg.overlays.iter().map(|o| format!("<li><a href=\"/overlay/{0}\">{1}</a> /overlay/{0}</li>", o.id, html_escape(&o.name))).collect();
        ("200 OK", "text/html; charset=utf-8", format!("<!doctype html><meta charset=utf-8><title>Ranked Stats overlays</title><body style=\"font-family:sans-serif\"><h1>Ranked Stats overlays</h1><ul>{links}</ul>").into_bytes())
    } else {
        not_found()
    };
    write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    s.write_all(&body)
}

/// Any website can send requests to this PC, or point its own address here to read the answers, so
/// only the app and its own pages get one. Browsers say where a request came from in
/// Sec-Fetch-Site. The overlay page has no numbers in it, so it can be put inside another page.
fn allowed(head: &str, path: &str) -> bool {
    let header = |name: &str| head.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim());
    let host = header("Host").unwrap_or("");
    let host = host.rsplit_once(':').map_or(host, |(h, _)| h);
    (host.eq_ignore_ascii_case("localhost") || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback()))
        && (path.starts_with("/overlay/") || matches!(header("Sec-Fetch-Site"), None | Some("same-origin" | "none")))
}

/// Changes whenever the page itself changes.
fn page_version() -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    PAGE.hash(&mut h);
    format!("{:x}", h.finish())
}

fn not_found() -> (&'static str, &'static str, Vec<u8>) {
    ("404 Not Found", "text/plain", b"not found".to_vec())
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const PAGE: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Ranked Stats overlay</title>
<link rel="preconnect" href="https://fonts.googleapis.com">
<link href="https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600;700&display=swap" rel="stylesheet">
<style>
/* The overlay is enlarged with a transform, which doesn't make the page any taller, and both this
   page and OBS's default CSS clip the body: so the body fills the whole source, never just the
   overlay's unscaled size. */
html,body{margin:0;padding:0;background:transparent;overflow:hidden;width:100%;height:100%}
body{min-height:100vh;min-width:100vw}
body{font-family:Inter,'Segoe UI',system-ui,sans-serif;font-variant-numeric:tabular-nums}
/* --fs: font size setting (text and head grow, the box grows round them); --wv: number weight */
#root{display:inline-block;padding:4px;transform-origin:top left;transition:opacity .4s;--fs:1;--wv:600}
#root>div{flex-shrink:0}
img{image-rendering:pixelated;display:block;flex-shrink:0}
.pill{display:flex;align-items:center;gap:calc(12px * var(--fs));min-height:64px;box-sizing:border-box;padding:6px 18px 6px 12px;border-radius:999px;white-space:nowrap}
.pill.nohead{padding-left:20px}
.pill img{width:calc(40px * var(--fs));height:calc(40px * var(--fs));border-radius:calc(8px * var(--fs))}
.cell{display:flex;flex-direction:column;gap:1px}
.cell.big{min-width:calc(58px * var(--fs))}
.lab{font-size:calc(10px * var(--fs));font-weight:600;letter-spacing:.06em}
.val{font-size:calc(16px * var(--fs));line-height:1.25;font-weight:var(--wv)}
.big .val{font-size:calc(24px * var(--fs));line-height:1.1}
.sub{font-size:calc(11px * var(--fs))}
.line{width:1px;align-self:stretch;margin:8px 0}
.list{min-width:240px;box-sizing:border-box;padding:10px 10px 8px;border-radius:16px;display:flex;flex-direction:column;gap:2px}
.hdr{display:flex;align-items:center;gap:8px;padding:0 6px 6px}
.list .hdr img{width:calc(24px * var(--fs));height:calc(24px * var(--fs));border-radius:calc(5px * var(--fs))}
.ttl{font-size:calc(15px * var(--fs));font-weight:var(--wv)}
.grow{flex-grow:1}
.row{display:flex;align-items:center;gap:7px;padding:3px 6px;font-size:calc(12.5px * var(--fs));border-radius:8px;white-space:nowrap}
.row.cur{padding:5px 6px;font-weight:600}
.dot{width:calc(6px * var(--fs));height:calc(6px * var(--fs));border-radius:50%;flex-shrink:0}
.nm{flex-grow:1}
.dl{font-size:calc(11px * var(--fs))}
.vv{display:flex;flex-direction:column;align-items:flex-end}
.v{min-width:calc(34px * var(--fs));text-align:right;font-weight:var(--wv)}
.row.cur .v{font-size:calc(15px * var(--fs))}
.vv .sub{font-size:calc(10px * var(--fs));font-weight:400}
.strip{display:flex;align-items:center;gap:calc(8px * var(--fs));min-height:34px;box-sizing:border-box;padding:3px 14px 3px 8px;border-radius:999px;white-space:nowrap}
.strip.nohead{padding-left:14px}
.strip img{width:calc(20px * var(--fs));height:calc(20px * var(--fs));border-radius:calc(4px * var(--fs))}
.slab{font-size:calc(12px * var(--fs))}
.sval{font-size:calc(14px * var(--fs));font-weight:var(--wv)}
.sline{width:1px;align-self:stretch;margin:6px 0}
</style>
</head>
<body>
<div id="root" style="opacity:0"></div>
<link id="gfont" rel="stylesheet">
<style id="custom"></style>
<script>
const ID = location.pathname.split('/').filter(Boolean).pop();
const PAGE = '__PAGE_VERSION__';
let data = null, last = '', lastSize = '';
const esc = s => String(s ?? '').replace(/[&<>"]/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));
function mss(ms) {
  const s = Math.floor(ms / 1000);
  if (s >= 3600) return Math.floor(s / 3600) + ':' + String(Math.floor(s / 60) % 60).padStart(2, '0') + ':' + String(s % 60).padStart(2, '0');
  return Math.floor(s / 60) + ':' + String(s % 60).padStart(2, '0');
}
function val(c) {
  if (!c.tick) return esc(c.value);
  return `<span class="tick" data-base="${c.tick.base}" data-at="${c.tick.at}" data-avg="${c.tick.avg ?? ''}" data-c="${esc(c.colour)}"></span>`;
}
function render() {
  const root = document.getElementById('root');
  if (!data || !data.visible) { root.style.opacity = 0; return; }
  root.style.opacity = 1;
  // font, sizes, the user's own CSS
  root.style.fontFamily = data.font || '';
  root.style.setProperty('--fs', data.font_scale || 1);
  root.style.setProperty('--wv', data.weight || 600);
  const gf = data.google ? `https://fonts.googleapis.com/css2?family=${data.google}&display=swap` : '';
  const link = document.getElementById('gfont');
  if (link.getAttribute('href') !== gf) { if (gf) link.setAttribute('href', gf); else link.removeAttribute('href'); if (document.fonts) document.fonts.ready.then(fit); }
  const custom = document.getElementById('custom');
  if (custom.textContent !== (data.css || '')) custom.textContent = data.css || '';
  const sc = data.scheme;
  const bg = `rgba(${sc.bg[0]},${sc.bg[1]},${sc.bg[2]},${data.opacity})`;
  const head = () => data.head ? `<img src="${data.head}" alt="">` : '';
  const nohead = data.head ? '' : ' nohead';
  let html = '';
  if (data.layout === 'pill') {
    html = `<div class="pill${nohead}" style="background:${bg}">${head()}` + data.cells.map((c, i) =>
      `${i ? `<div class="line" style="background:${sc.line}"></div>` : ''}<div class="cell${i == 0 ? ' big' : ''}"><div class="lab" style="color:${sc.label}">${esc(data.caps === false ? c.name : c.label)}</div><div class="val" style="color:${esc(c.colour)}">${val(c)}</div>${c.sub ? `<div class="sub" style="color:${sc.dim}">${esc(c.sub)}</div>` : ''}</div>`
    ).join('') + '</div>';
  } else if (data.layout === 'list') {
    html = `<div class="list" style="background:${bg}"><div class="hdr">${head()}<span class="ttl" style="color:${sc.text}">${esc(data.name)}</span><span class="grow"></span><span class="sub" style="color:${sc.dim}">${esc(data.span)}</span></div>` + data.rows.map(r =>
      `<div class="row${r.current ? ' cur' : ''}" style="${r.current ? 'background:' + sc.hi : ''}">${r.dot ? `<span class="dot" style="background:${r.dot}"></span>` : ''}<span class="nm" style="color:${esc(r.name_colour || sc.dim)}">${esc(r.name)}</span>${r.delta ? `<span class="dl" style="color:${esc(r.delta_colour)}">${esc(r.delta)}</span>` : ''}<span class="vv"><span class="v" style="color:${esc(r.colour)}">${val(r)}</span>${r.sub ? `<span class="sub" style="color:${sc.dim}">${esc(r.sub)}</span>` : ''}</span></div>`
    ).join('') + '</div>';
  } else {
    html = `<div class="strip${nohead}" style="background:${bg}">${head()}` + data.cells.map((c, i) =>
      `${i ? `<span class="sline" style="background:${sc.line}"></span>` : ''}<span class="slab" style="color:${sc.label}">${esc(c.short)}</span><span class="sval" style="color:${esc(c.colour)}">${val(c)}</span>${c.sub && c.tick ? `<span class="sub" style="color:${sc.dim}">${esc(c.sub)}</span>` : ''}`
    ).join('') + '</div>';
  }
  if (html !== last) { root.innerHTML = html; last = html; }
  fit();
  ticks();
}
// Size setting, but never bigger than the browser source: shrink to fit so nothing is cut off.
// Also tell the app the real size, so it can say what to set the source to.
function fit() {
  const root = document.getElementById('root');
  const inner = root.firstElementChild;
  if (!inner || !data) return;
  const w = inner.offsetWidth + 8, h = inner.offsetHeight + 8;
  const want = data.size || 1;
  const s = Math.min(want, window.innerWidth / w, window.innerHeight / h);
  root.style.transform = `scale(${s})`;
  const size = Math.ceil(w * want) + 'x' + Math.ceil(h * want);
  if (size !== lastSize) {
    lastSize = size;
    fetch(`/measured/${ID}?w=${Math.ceil(w * want)}&h=${Math.ceil(h * want)}`).catch(() => {});
  }
}
window.addEventListener('resize', fit);
if (document.fonts) document.fonts.ready.then(fit);
function ticks() {
  if (!data || !data.scheme) return;
  for (const el of document.querySelectorAll('.tick')) {
    const v = +el.dataset.base + Math.max(0, Date.now() - +el.dataset.at);
    el.textContent = mss(v);
    const avg = el.dataset.avg;
    el.style.color = (avg !== '' && v > +avg) ? data.scheme.bad : el.dataset.c;
  }
}
async function poll() {
  try {
    const r = await fetch('/data/' + ID, { cache: 'no-store' });
    if (r.ok) {
      data = await r.json();
      // the app has a newer version of this page (after an update): load it
      if (data.page && data.page !== PAGE) { location.reload(); return; }
      render();
    }
  } catch (e) {
    data = null; render();
  }
  setTimeout(poll, 500);
}
setInterval(ticks, 200);
poll();
</script>
</body>
</html>
"##;

#[cfg(test)]
mod tests {
    use super::allowed;

    #[test]
    fn who_gets_an_answer() {
        let ask = |path: &str, host: &str, from: &str| allowed(&format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nSec-Fetch-Site: {from}\r\n\r\n"), path);
        // OBS opening the overlay, the overlay asking for its numbers, and a second copy of the app
        assert!(ask("/overlay/1", "localhost:47923", "none"));
        assert!(ask("/data/1", "127.0.0.1:47923", "same-origin"));
        assert!(allowed("GET /app/show HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n", "/app/show"));
        // an overlay inside another page
        assert!(ask("/overlay/1", "localhost:47923", "cross-site"));
        // another website, something else on this PC, and a website whose address points here
        for path in ["/app/show", "/head/0.png", "/data/1", "/measured/1", "/"] {
            assert!(!ask(path, "localhost:47923", "cross-site"));
            assert!(!ask(path, "localhost:47923", "same-site"));
            assert!(!ask(path, "example.com:47923", "same-origin"));
        }
        // browsers don't send Sec-Fetch-Site to this one, and it reaches this PC on Linux
        assert!(!allowed("GET /app/show HTTP/1.1\r\nHost: 0.0.0.0:47923\r\n\r\n", "/app/show"));
    }
}
