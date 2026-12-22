//! Updates from the GitHub releases. Checks on launch and then once a day, downloads the new
//! build next to the running one, checks its minisign signature, then swaps it in.
//!
//! Linux can rename over a running binary. Windows can't overwrite a running exe but can rename
//! it, so the old one becomes `.old` and is deleted on the next start. The new copy is started
//! with `--updated`, which makes it wait for the old one to free the overlay port first.
//!
//! When the app sits somewhere it can't write to (a package manager's install under /usr), it
//! only says there's an update.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const REPO: &str = "urmamge/ranked-stats";
/// The release key's public half. Its secret half signs the release files in release.yml.
const PUBLIC_KEY: &str = "RWQ0F0Lkt6jXahxVShthImfB28YklKZNZGqcN2sSNNljJc0M4Yg1cagT";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const UPDATED_ARG: &str = "--updated";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// What's new: the release text above its `---` line.
    pub notes: String,
    asset: Option<Asset>,
}

#[derive(Clone, Debug, PartialEq)]
struct Asset {
    url: String,
    sig_url: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    CheckFailed(String),
    Available(Release),
    Downloading { release: Release, got: u64, total: u64 },
    DownloadFailed(String),
    /// Downloaded and checked, waiting next to the app for a restart.
    Ready(Release),
}

pub struct Updater {
    pub status: Mutex<Status>,
    /// When the last check finished (unix seconds).
    pub checked_at: Mutex<Option<i64>>,
    /// The file to replace: the exe, or the AppImage. None when it can't be written to.
    target: Option<PathBuf>,
    cancel: AtomicBool,
    /// From the settings, kept up to date by the app.
    pub auto: AtomicBool,
    pub on_start: AtomicBool,
    /// GitHub's latest release, or RS_UPDATE_URL for a test release (the signature check
    /// still applies).
    url: String,
    /// PUBLIC_KEY, except in the tests.
    key: &'static str,
    agent: ureq::Agent,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Updater {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Updater {
        let url = std::env::var("RS_UPDATE_URL").unwrap_or_else(|_| format!("https://api.github.com/repos/{REPO}/releases/latest"));
        Updater::with(target().filter(|t| writable(t)), url, PUBLIC_KEY, wake)
    }

    fn with(target: Option<PathBuf>, url: String, key: &'static str, wake: impl Fn() + Send + Sync + 'static) -> Updater {
        let agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_connect(Some(Duration::from_secs(15)))
            .http_status_as_error(false)
            .user_agent(concat!("RankedStats/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Updater {
            status: Mutex::new(Status::Idle),
            checked_at: Mutex::new(None),
            target,
            cancel: AtomicBool::new(false),
            auto: AtomicBool::new(false),
            on_start: AtomicBool::new(false),
            url,
            key,
            agent,
            wake: Box::new(wake),
        }
    }

    /// The background thread: a check soon after launch, then once a day (an hour after a
    /// failed one). With "install the next time it starts", new versions download straight away.
    pub fn run(self: std::sync::Arc<Self>) {
        std::thread::sleep(Duration::from_secs(5));
        loop {
            if self.auto.load(Ordering::Relaxed) {
                let wait = if matches!(self.status(), Status::CheckFailed(_)) { 3600 } else { 86400 };
                let last = *self.checked_at.lock().unwrap();
                if last.is_none_or(|t| crate::fmt::now() - t >= wait) {
                    self.check();
                }
            }
            if self.on_start.load(Ordering::Relaxed)
                && self.can_install()
                && let Status::Available(r) = self.status()
            {
                self.download(r);
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    /// Can it install updates itself, or only say there's one?
    pub fn can_install(&self) -> bool {
        self.target.is_some()
    }

    fn set(&self, s: Status) {
        *self.status.lock().unwrap() = s;
        (self.wake)();
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    /// Asks GitHub for the latest release. Leaves a download or a waiting update alone.
    pub fn check(&self) {
        if matches!(self.status(), Status::Downloading { .. } | Status::Ready(_)) {
            return;
        }
        self.set(Status::Checking);
        let s = match self.latest() {
            Ok(Some(r)) if newer(&r.version, VERSION) => Status::Available(r),
            Ok(_) => Status::UpToDate,
            Err(e) => Status::CheckFailed(e),
        };
        *self.checked_at.lock().unwrap() = Some(crate::fmt::now());
        self.set(s);
    }

    fn latest(&self) -> Result<Option<Release>, String> {
        let mut resp = self.agent.get(&self.url).header("Accept", "application/vnd.github+json").call().map_err(|e| format!("couldn't reach GitHub ({e})"))?;
        match resp.status().as_u16() {
            // no published release yet
            404 => return Ok(None),
            200 => {}
            s => return Err(format!("GitHub returned {s}")),
        }
        let v: serde_json::Value = resp.body_mut().read_json().map_err(|e| e.to_string())?;
        let tag = v["tag_name"].as_str().ok_or("the release has no version")?;
        let name = asset_name(self.target.as_deref());
        let url_of = |n: &str| v["assets"].as_array()?.iter().find(|a| a["name"] == n)?["browser_download_url"].as_str().map(str::to_string);
        let asset = match (url_of(name), url_of(&format!("{name}.minisig"))) {
            (Some(url), Some(sig_url)) => Some(Asset { url, sig_url }),
            _ => None,
        };
        Ok(Some(Release {
            version: tag.trim_start_matches('v').to_string(),
            notes: notes(v["body"].as_str().unwrap_or("")),
            asset,
        }))
    }

    /// Downloads and checks the release, then leaves it next to the app as `<name>.update`.
    pub fn download(&self, r: Release) {
        let (Some(target), Some(asset)) = (self.target.clone(), r.asset.clone()) else {
            return self.set(Status::DownloadFailed("this release has no download for this system".into()));
        };
        self.cancel.store(false, Ordering::Relaxed);
        self.set(Status::Downloading { release: r.clone(), got: 0, total: 0 });
        let res = (|| -> Result<(), String> {
            let sig = self.agent.get(&asset.sig_url).call().map_err(|e| e.to_string())?.body_mut().read_to_string().map_err(|e| e.to_string())?;
            let mut resp = self.agent.get(&asset.url).call().map_err(|e| format!("couldn't download it ({e})"))?;
            if resp.status() != 200 {
                return Err(format!("GitHub returned {}", resp.status().as_u16()));
            }
            let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0);
            let mut body = resp.body_mut().with_config().limit(200 * 1024 * 1024).reader();
            let mut bytes = Vec::with_capacity(total as usize);
            let mut buf = [0u8; 64 * 1024];
            let mut last = std::time::Instant::now();
            loop {
                if self.cancel.load(Ordering::Relaxed) {
                    return Err("cancelled".into());
                }
                let n = body.read(&mut buf).map_err(|e| format!("download stopped ({e})"))?;
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&buf[..n]);
                if last.elapsed() > Duration::from_millis(150) {
                    last = std::time::Instant::now();
                    self.set(Status::Downloading { release: r.clone(), got: bytes.len() as u64, total });
                }
            }
            verify(self.key, &bytes, &sig, &r.version, asset_name(Some(&target)))?;
            let staged = beside(&target, ".update");
            std::fs::write(beside(&target, ".update.minisig"), &sig).map_err(|e| format!("couldn't save it ({e})"))?;
            std::fs::write(&staged, &bytes).map_err(|e| format!("couldn't save it ({e})"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        match res {
            Ok(()) => self.set(Status::Ready(r)),
            Err(e) if e == "cancelled" => self.set(Status::Available(r)),
            Err(e) => self.set(Status::DownloadFailed(e)),
        }
    }

    /// Back to nothing to show (a failed download that was closed).
    pub fn dismiss(&self) {
        self.set(Status::Idle);
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Puts the downloaded update in place and starts it, then this copy quits.
    pub fn restart(&self) -> bool {
        let Some(target) = self.target.as_ref() else { return false };
        match swap(target, self.key).and_then(|()| start(target)) {
            Ok(()) => true,
            Err(e) => {
                self.set(Status::DownloadFailed(e));
                false
            }
        }
    }
}

/// The file an update replaces: the AppImage when running from one, otherwise the exe.
fn target() -> Option<PathBuf> {
    if cfg!(debug_assertions) && std::env::var_os("RS_UPDATE_URL").is_none() {
        // a dev build in target/ shouldn't replace itself with a release
        return None;
    }
    #[cfg(not(windows))]
    if let Some(a) = std::env::var_os("APPIMAGE") {
        return Some(PathBuf::from(a));
    }
    std::env::current_exe().ok()
}

/// Can files be made next to it? (Not under /usr, where a package manager put it.)
fn writable(target: &Path) -> bool {
    if !cfg!(windows) && (target.starts_with("/usr") || target.starts_with("/opt")) {
        return false;
    }
    let Some(dir) = target.parent() else { return false };
    let probe = dir.join(".ranked-stats-write-test");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// The release file for this kind of install.
fn asset_name(target: Option<&Path>) -> &'static str {
    if cfg!(windows) {
        "ranked-stats.exe"
    } else if target.and_then(|t| t.extension()).is_some_and(|e| e.eq_ignore_ascii_case("AppImage")) {
        "ranked-stats-x86_64.AppImage"
    } else {
        "ranked-stats-linux-x64"
    }
}

/// A file next to the app, with its name plus `ending`.
fn beside(target: &Path, ending: &str) -> PathBuf {
    let mut p = target.as_os_str().to_owned();
    p.push(ending);
    PathBuf::from(p)
}

/// The signature has to be from the release key, and its trusted comment has to name this
/// version and file, so an older release or another platform's file can't be passed off.
fn verify(key: &str, bytes: &[u8], sig: &str, version: &str, name: &str) -> Result<(), String> {
    use minisign_verify::{PublicKey, Signature};
    let pk = PublicKey::from_base64(key).map_err(|e| e.to_string())?;
    let sig = Signature::decode(sig).map_err(|_| "the signature file is broken".to_string())?;
    pk.verify(bytes, &sig, false).map_err(|_| "the download's signature doesn't match, so it wasn't installed".to_string())?;
    if sig.trusted_comment() != format!("ranked-stats v{version} {name}") {
        return Err("the signature is for a different release, so it wasn't installed".into());
    }
    Ok(())
}

/// Is the waiting update signed, and newer than `current`? When the app is kept in Downloads, a
/// website can put a file with the same name there, so this can't rely on the check from when it
/// was downloaded.
fn check_waiting(target: &Path, key: &str, current: &str) -> Result<(), String> {
    let bytes = std::fs::read(beside(target, ".update")).map_err(|_| "the update isn't downloaded")?;
    let sig = std::fs::read_to_string(beside(target, ".update.minisig")).map_err(|_| "the update has no signature, so it wasn't installed")?;
    let comment = minisign_verify::Signature::decode(&sig).map_err(|_| "the signature file is broken")?.trusted_comment().to_string();
    let version = comment.strip_prefix("ranked-stats v").and_then(|c| c.split_once(' ')).map_or("", |(v, _)| v);
    verify(key, &bytes, &sig, version, asset_name(Some(target)))?;
    if !newer(version, current) {
        return Err("the update isn't newer than this version, so it wasn't installed".into());
    }
    Ok(())
}

fn swap(target: &Path, key: &str) -> Result<(), String> {
    let (staged, sig) = (beside(target, ".update"), beside(target, ".update.minisig"));
    if let Err(e) = check_waiting(target, key, VERSION) {
        let _ = std::fs::remove_file(&staged);
        let _ = std::fs::remove_file(&sig);
        return Err(e);
    }
    if cfg!(windows) {
        let old = beside(target, ".old");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(target, &old).map_err(|e| format!("couldn't move the old version ({e})"))?;
        if let Err(e) = std::fs::rename(&staged, target) {
            let _ = std::fs::rename(&old, target);
            return Err(format!("couldn't put the new version in place ({e})"));
        }
    } else {
        std::fs::rename(&staged, target).map_err(|e| format!("couldn't put the new version in place ({e})"))?;
    }
    let _ = std::fs::remove_file(&sig);
    Ok(())
}

/// Starts the new version with this one's arguments plus `--updated`.
fn start(target: &Path) -> Result<(), String> {
    let mut args: Vec<String> = std::env::args().skip(1).filter(|a| a != UPDATED_ARG).collect();
    args.push(UPDATED_ARG.into());
    #[cfg(windows)]
    let mut cmd = std::process::Command::new(target);
    #[cfg(not(windows))]
    let mut cmd = crate::platform::system_command(target);
    cmd.args(args).spawn().map_err(|e| format!("couldn't start the new version ({e})"))?;
    Ok(())
}

/// At startup: an update downloaded last time ("install the next time it starts") goes in now.
/// True when the new version was started and this one should just exit.
pub fn install_waiting() -> bool {
    let Some(target) = target() else { return false };
    if !beside(&target, ".update").exists() {
        return false;
    }
    swap(&target, PUBLIC_KEY).is_ok() && start(&target).is_ok()
}

/// At startup: tidies up after an update.
pub fn clean_up() {
    if let Some(t) = target() {
        let _ = std::fs::remove_file(beside(&t, ".old"));
    }
}

/// Started by an update: wait (up to 15s) for the old copy to let go of the overlay port, so the
/// one-copy-at-a-time check doesn't send us straight back to it.
pub fn wait_for_old(port: u16) {
    if !std::env::args().any(|a| a == UPDATED_ARG) {
        return;
    }
    let addr = (std::net::Ipv4Addr::LOCALHOST, port).into();
    for _ in 0..75 {
        if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// "1.10.0" > "1.9.2". Anything that isn't a plain version is never newer.
fn newer(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> Option<Vec<u32>> { s.split('.').map(|p| p.parse().ok()).collect() };
    match (parse(a), parse(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// The release text above its `---` line (below it is the download table), without HTML
/// comments or markdown heading marks.
fn notes(body: &str) -> String {
    let mut out = Vec::new();
    for line in body.lines() {
        let t = line.trim();
        if t == "---" {
            break;
        }
        if t.starts_with("<!--") {
            continue;
        }
        out.push(t.trim_start_matches('#').trim_start().to_string());
    }
    out.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_KEY: &str = include_str!("../fixtures/update/test.pub");

    #[test]
    fn versions() {
        assert!(newer("0.2.0", "0.1.0"));
        assert!(newer("1.10.0", "1.9.2"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0", "0.2.0"));
        assert!(!newer("0.2.0-beta", "0.1.0"));
    }

    #[test]
    fn release_notes() {
        let body = "<!-- written by hand -->\n## Changes\n- 2026 Recap\n- Updates\n\n---\n| | Download |\n|---|---|";
        assert_eq!(notes(body), "Changes\n- 2026 Recap\n- Updates");
    }

    /// fixtures/update: a file signed the way release.yml signs builds, but with a test key.
    #[test]
    fn signature() {
        let bytes = std::fs::read("fixtures/update/ranked-stats.exe").unwrap();
        let sig = std::fs::read_to_string("fixtures/update/ranked-stats.exe.minisig").unwrap();
        let check = |bytes: &[u8], version, name| verify(TEST_KEY.trim(), bytes, &sig, version, name);
        assert_eq!(check(&bytes, "99.0.0", "ranked-stats.exe"), Ok(()));
        assert!(check(&bytes, "99.0.1", "ranked-stats.exe").is_err());
        assert!(check(&bytes, "99.0.0", "ranked-stats-x86_64.AppImage").is_err());
        assert!(check(b"something else", "99.0.0", "ranked-stats.exe").is_err());
        // the test key is no good for a real update
        assert!(verify(PUBLIC_KEY, &bytes, &sig, "99.0.0", "ranked-stats.exe").is_err());
    }

    /// Serves a release like GitHub's from fixtures/update on a local port.
    fn fake_github() -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let b = base.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                let _ = reader.read_line(&mut line);
                // read the rest of the request so the client isn't cut off mid-send
                let mut h = String::new();
                while reader.read_line(&mut h).is_ok_and(|n| n > 2) {
                    h.clear();
                }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let body = if path == "/latest" {
                    let n = asset_name(None);
                    serde_json::json!({
                        "tag_name": "v99.0.0",
                        "body": "- Fixes\n\n---\n| | Download |",
                        "assets": [
                            { "name": n, "browser_download_url": format!("{b}/{n}") },
                            { "name": format!("{n}.minisig"), "browser_download_url": format!("{b}/{n}.minisig") },
                        ],
                    })
                    .to_string()
                    .into_bytes()
                } else {
                    std::fs::read(format!("fixtures/update{path}")).unwrap_or_default()
                };
                let mut s = &stream;
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        format!("{base}/latest")
    }

    /// Check, download, verify and swap, the same as a real update but against fake_github.
    #[test]
    fn update_from_local_release() {
        let (dir, target) = test_install("update");
        let u = Updater::with(Some(target.clone()), fake_github(), TEST_KEY.trim(), || {});

        u.check();
        let Status::Available(r) = u.status() else { panic!("{:?}", u.status()) };
        assert_eq!((r.version.as_str(), r.notes.as_str()), ("99.0.0", "- Fixes"));
        u.download(r);
        assert!(matches!(u.status(), Status::Ready(_)), "{:?}", u.status());
        swap(&target, TEST_KEY.trim()).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), std::fs::read(format!("fixtures/update/{}", asset_name(None))).unwrap());
        assert!(!beside(&target, ".update").exists() && !beside(&target, ".update.minisig").exists());
        if cfg!(windows) {
            assert_eq!(std::fs::read_to_string(beside(&target, ".old")).unwrap(), "old version");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder with an app in it that says "old version".
    fn test_install(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rs-{name}-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join(asset_name(None));
        std::fs::write(&target, "old version").unwrap();
        (dir, target)
    }

    #[test]
    fn waiting_update() {
        let (dir, target) = test_install("waiting");
        let (staged, staged_sig) = (beside(&target, ".update"), beside(&target, ".update.minisig"));
        let file = format!("fixtures/update/{}", asset_name(None));
        let (good, sig) = (std::fs::read(&file).unwrap(), std::fs::read_to_string(format!("{file}.minisig")).unwrap());
        // no signature, a broken one, and another file with the right one
        for (bytes, sig) in [(&good[..], None), (&good[..], Some("rubbish")), (&b"something else"[..], Some(sig.as_str()))] {
            std::fs::write(&staged, bytes).unwrap();
            if let Some(s) = sig {
                std::fs::write(&staged_sig, s).unwrap();
            }
            assert!(swap(&target, TEST_KEY.trim()).is_err());
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "old version");
            assert!(!staged.exists() && !staged_sig.exists());
        }
        std::fs::write(&staged, &good).unwrap();
        std::fs::write(&staged_sig, &sig).unwrap();
        assert!(check_waiting(&target, PUBLIC_KEY, "1.0.0").is_err());
        assert!(check_waiting(&target, TEST_KEY.trim(), "99.0.0").is_err());
        assert_eq!(check_waiting(&target, TEST_KEY.trim(), "98.9.9"), Ok(()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_signature() {
        let sig = "untrusted comment: x\nRUQ0F0Lkt6jXahxVShthImfB28YklKZNZGqcN2sSNNljJc0M4Yg1cagT\ntrusted comment: ranked-stats v0.2.0 ranked-stats.exe\nAAAA";
        assert!(verify(PUBLIC_KEY, b"hello", sig, "0.2.0", "ranked-stats.exe").is_err());
    }
}
