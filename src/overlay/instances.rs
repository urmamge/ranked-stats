//! Is MCSR Ranked open? A Minecraft folder counts as an MCSR Ranked instance when its mods
//! folder has the mcsrranked jar. The Hermes mod (part of the ranked pack) writes
//! `hermes/instances/<pid>.json` for each game it runs in; the instance is open when one of
//! those processes is still running and is Java. Old files are left behind when the game
//! closes, which is why the process itself is checked.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RankedStatus {
    /// Instances found (game folders).
    pub dirs: Vec<PathBuf>,
    /// The open one, if any.
    pub open: Option<PathBuf>,
    /// When its game started (unix seconds).
    pub started: Option<i64>,
    /// Found instances without the Hermes mod (can't tell whether those are open).
    pub no_hermes: Vec<PathBuf>,
}

/// Instance name for showing: "MCSRRanked" for ...\instances\MCSRRanked\minecraft.
pub fn name(dir: &Path) -> String {
    let last = dir.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    if last == "minecraft" || last == ".minecraft" {
        if let Some(parent) = dir.parent().and_then(|p| p.file_name()) {
            let p = parent.to_string_lossy().to_string();
            if p != "Roaming" {
                return p;
            }
        }
    }
    last
}

fn is_ranked(dir: &Path) -> bool {
    std::fs::read_dir(dir.join("mods")).is_ok_and(|rd| {
        rd.flatten().any(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.starts_with("mcsrranked") && n.ends_with(".jar")
        })
    })
}

/// Prism Launcher / MultiMC instances and the official launcher's folder, plus `extra`.
pub fn find(extra: &[String]) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = extra.iter().filter(|s| !s.trim().is_empty()).map(PathBuf::from).collect();
    let (games, roots) = crate::platform::launcher_roots();
    candidates.extend(games);
    for appdata in roots {
        for launcher in ["PrismLauncher", "MultiMC", "PolyMC"] {
            if let Ok(rd) = std::fs::read_dir(appdata.join(launcher).join("instances")) {
                for e in rd.flatten() {
                    for sub in ["minecraft", ".minecraft"] {
                        candidates.push(e.path().join(sub));
                    }
                }
            }
        }
    }
    let mut out: Vec<PathBuf> = candidates.into_iter().filter(|d| is_ranked(d)).collect();
    out.sort();
    out.dedup();
    out
}

/// Which of `dirs` is running right now.
pub fn check(dirs: &[PathBuf]) -> RankedStatus {
    let mut st = RankedStatus { dirs: dirs.to_vec(), ..Default::default() };
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d.join("hermes").join("instances")) else {
            st.no_hermes.push(d.clone());
            continue;
        };
        for e in rd.flatten() {
            let Some(pid) = e.path().file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<u32>().ok()) else { continue };
            // Windows reuses process numbers: the file must be from this process's lifetime
            let written = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
            if let Some(started) = java_running(pid).filter(|s| written.is_none_or(|w| w + 120 >= *s)) {
                st.open = Some(d.clone());
                st.started = Some(started);
                return st;
            }
        }
    }
    st
}

/// Some(start time) when `pid` is a running java(w).exe.
#[cfg(windows)]
fn java_running(pid: u32) -> Option<i64> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut out = None;
        let mut code = 0u32;
        if GetExitCodeProcess(h, &mut code) != 0 && code == 259 {
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 {
                let path = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
                if path.ends_with("\\java.exe") || path.ends_with("\\javaw.exe") {
                    let mut c: FILETIME = std::mem::zeroed();
                    let (mut x, mut k, mut u): (FILETIME, FILETIME, FILETIME) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
                    let started = if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u) != 0 {
                        let ticks = ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64;
                        (ticks / 10_000_000) as i64 - 11_644_473_600
                    } else {
                        crate::fmt::now()
                    };
                    out = Some(started);
                }
            }
        }
        CloseHandle(h);
        out
    }
}

/// Linux: the process's exe is `java`; its start time comes from /proc (clock ticks after boot).
#[cfg(target_os = "linux")]
fn java_running(pid: u32) -> Option<i64> {
    let proc = PathBuf::from(format!("/proc/{pid}"));
    let exe = std::fs::read_link(proc.join("exe")).ok()?;
    let name = exe.file_name()?.to_string_lossy().to_string();
    if name != "java" && name != "javaw" {
        return None;
    }
    let started = (|| {
        let stat = std::fs::read_to_string(proc.join("stat")).ok()?;
        // fields after the ")" closing the command name; starttime is field 22 overall
        let after = &stat[stat.rfind(')')? + 2..];
        let ticks: u64 = after.split_whitespace().nth(19)?.parse().ok()?;
        let btime: i64 = std::fs::read_to_string("/proc/stat").ok()?.lines().find_map(|l| l.strip_prefix("btime "))?.trim().parse().ok()?;
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        Some(btime + (ticks / hz.max(1) as u64) as i64)
    })();
    Some(started.unwrap_or_else(crate::fmt::now))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn java_running(_: u32) -> Option<i64> {
    None
}

#[cfg(test)]
mod tests {
    // backslash paths only split into folders on Windows
    #[cfg(windows)]
    #[test]
    fn instance_names() {
        use std::path::Path;
        assert_eq!(super::name(Path::new(r"C:\x\PrismLauncher\instances\MCSRRanked\minecraft")), "MCSRRanked");
        assert_eq!(super::name(Path::new(r"C:\Users\a\AppData\Roaming\.minecraft")), ".minecraft");
    }

    #[test]
    fn this_process_is_not_java() {
        assert!(super::java_running(std::process::id()).is_none());
    }
}
