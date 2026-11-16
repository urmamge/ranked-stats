//! System tray icon, closing to the tray, starting with Windows, and one copy at a time.
//!
//! The window is shown and hidden with Win32 directly: once eframe's window is hidden it stops
//! running frames, so a viewport command could never bring it back.

use std::sync::Arc;

use eframe::egui;

const TITLE: &str = "Ranked Stats";
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

/// Started by Windows at login: stay in the tray.
pub fn started_minimised() -> bool {
    std::env::args().any(|a| a == "--minimised")
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow};

    /// This process's main window (found by title, as eframe doesn't say).
    pub fn own_window() -> Option<HWND> {
        unsafe extern "system" fn each(h: HWND, out: LPARAM) -> i32 {
            unsafe {
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, &mut pid);
                if pid != std::process::id() {
                    return 1;
                }
                let mut buf = [0u16; 64];
                let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
                if String::from_utf16_lossy(&buf[..n.max(0) as usize]) == super::TITLE {
                    *(out as *mut HWND) = h;
                    return 0;
                }
                1
            }
        }
        let mut found: HWND = std::ptr::null_mut();
        unsafe {
            EnumWindows(Some(each), &mut found as *mut HWND as LPARAM);
        }
        (!found.is_null()).then_some(found)
    }

    pub fn show() {
        if let Some(h) = own_window() {
            unsafe {
                ShowWindow(h, SW_SHOW);
                if IsIconic(h) != 0 {
                    ShowWindow(h, SW_RESTORE);
                }
                SetForegroundWindow(h);
            }
        }
    }

    pub fn hide() {
        if let Some(h) = own_window() {
            unsafe {
                ShowWindow(h, SW_HIDE);
            }
        }
    }
}

static CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

/// Brings the window back (tray click, a second copy being opened, ...).
pub fn show() {
    #[cfg(windows)]
    win::show();
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

pub fn hide() {
    #[cfg(windows)]
    win::hide();
}

/// The tray icon (keep it alive: dropping it removes the icon). Click it to open the window;
/// right-click for Open / Quit.
pub fn create(ctx: &egui::Context, names: Arc<crate::names::Names>) -> Option<tray_icon::TrayIcon> {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    let _ = CTX.set(ctx.clone());
    let img = image::load_from_memory(include_bytes!("../assets/icon-256.png")).ok()?.to_rgba8();
    let small = image::imageops::resize(&img, 32, 32, image::imageops::FilterType::Lanczos3);
    let icon = tray_icon::Icon::from_rgba(small.into_raw(), 32, 32).ok()?;
    let menu = Menu::new();
    let open = MenuItem::new("Open Ranked Stats", true, None);
    let quit = MenuItem::new("Quit (overlays stop too)", true, None);
    menu.append(&open).ok()?;
    menu.append(&quit).ok()?;
    let (open_id, quit_id) = (open.id().clone(), quit.id().clone());
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        if e.id == open_id {
            show();
        } else if e.id == quit_id {
            names.save_if_dirty();
            std::process::exit(0);
        }
    }));
    TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| match e {
        TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => show(),
        _ => {}
    }));
    TrayIconBuilder::new().with_tooltip(TITLE).with_icon(icon).with_menu(Box::new(menu)).with_menu_on_left_click(false).build().ok()
}

/// Adds or removes the login entry (HKCU Run key, no admin), pointing at this exe.
pub fn set_autostart(on: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new("reg");
    if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        cmd.args(["add", RUN_KEY, "/v", TITLE, "/t", "REG_SZ", "/d", &format!("\"{}\" --minimised", exe.display()), "/f"]);
    } else {
        cmd.args(["delete", RUN_KEY, "/v", TITLE, "/f"]);
    }
    let out = cmd.creation_flags(NO_WINDOW).output().map_err(|e| e.to_string())?;
    // deleting an entry that isn't there is fine
    if out.status.success() || !on { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// Is the login entry there?
pub fn autostart_on() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("reg")
        .args(["query", RUN_KEY, "/v", TITLE])
        .creation_flags(0x0800_0000)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// If a copy is already running (its overlay server answers), ask it to show itself (unless
/// this one was started at login) and say so.
pub fn already_running(port: u16) -> bool {
    use std::io::{Read, Write};
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&(std::net::Ipv4Addr::LOCALHOST, port).into(), std::time::Duration::from_millis(300)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let path = if started_minimised() { "/app/ping" } else { "/app/show" };
    if s.write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").as_bytes()).is_err() {
        return false;
    }
    let mut body = String::new();
    let _ = s.read_to_string(&mut body);
    body.contains("ranked-stats")
}

#[cfg(test)]
mod tests {
    /// Same command as `set_autostart`, under a throwaway name, read back, then removed.
    #[test]
    #[ignore]
    fn run_key_round_trip() {
        use std::os::windows::process::CommandExt;
        let name = "Ranked Stats self-test";
        let exe = std::env::current_exe().unwrap();
        let add = std::process::Command::new("reg")
            .args(["add", super::RUN_KEY, "/v", name, "/t", "REG_SZ", "/d", &format!("\"{}\" --minimised", exe.display()), "/f"])
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        assert!(add.status.success());
        let q = std::process::Command::new("reg").args(["query", super::RUN_KEY, "/v", name]).output().unwrap();
        let text = String::from_utf8_lossy(&q.stdout).to_string();
        let del = std::process::Command::new("reg").args(["delete", super::RUN_KEY, "/v", name, "/f"]).output().unwrap();
        assert!(del.status.success());
        assert!(text.contains(&format!("\"{}\" --minimised", exe.display())), "{text}");
    }
}
