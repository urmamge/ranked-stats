//! System tray icon, closing to the tray, starting with Windows, and one copy at a time.
//!
//! The window is shown and hidden with Win32 directly: once eframe's window is hidden it stops
//! running frames, so a viewport command could never bring it back.
//!
//! Linux: the tray icon (StatusNotifier, shown by KDE's system tray) runs on its own GTK
//! thread, as tray-icon needs a GTK main loop there. The app runs under XWayland (see main) so
//! hiding really hides the window; with RS_WAYLAND=1 it can only minimise. Start at login is a
//! file in ~/.config/autostart.

use std::sync::Arc;

use eframe::egui;

const TITLE: &str = "Ranked Stats";
#[cfg(windows)]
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
        #[cfg(not(windows))]
        {
            c.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            c.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            c.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        c.request_repaint();
    }
}

pub fn hide() {
    #[cfg(windows)]
    win::hide();
    #[cfg(not(windows))]
    if let Some(c) = CTX.get() {
        // X11 (see main): really hide it, so it leaves the taskbar; the tray brings it back.
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            c.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        } else {
            c.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }
}

/// Keeps the tray icon alive (dropping it removes the icon).
pub struct Tray {
    #[cfg(windows)]
    _icon: tray_icon::TrayIcon,
}

/// The tray icon. Click it to open the window; right-click for Open / Quit.
#[cfg(windows)]
pub fn create(ctx: &egui::Context, names: Arc<crate::names::Names>) -> Option<Tray> {
    let _ = CTX.set(ctx.clone());
    build(names).map(|icon| Tray { _icon: icon })
}

/// Linux: the icon lives on a GTK thread for the whole run.
#[cfg(not(windows))]
pub fn create(ctx: &egui::Context, names: Arc<crate::names::Names>) -> Option<Tray> {
    let _ = CTX.set(ctx.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || {
            if gtk::init().is_err() {
                let _ = tx.send(false);
                return;
            }
            match build(names) {
                Some(_icon) => {
                    let _ = tx.send(true);
                    gtk::main();
                }
                None => {
                    let _ = tx.send(false);
                }
            }
        })
        .ok()?;
    rx.recv_timeout(std::time::Duration::from_secs(5)).ok()?.then_some(Tray {})
}

fn build(names: Arc<crate::names::Names>) -> Option<tray_icon::TrayIcon> {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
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

#[cfg(windows)]
fn reg() -> std::process::Command {
    std::process::Command::new(crate::platform::windows_program(r"System32\reg.exe"))
}

/// Adds or removes the login entry (HKCU Run key, no admin), pointing at this exe.
#[cfg(windows)]
pub fn set_autostart(on: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = reg();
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
#[cfg(windows)]
pub fn autostart_on() -> bool {
    use std::os::windows::process::CommandExt;
    reg()
        .args(["query", RUN_KEY, "/v", TITLE])
        .creation_flags(0x0800_0000)
        .output()
        .is_ok_and(|o| o.status.success())
}

#[cfg(not(windows))]
fn autostart_file() -> Option<std::path::PathBuf> {
    Some(dirs::config_dir()?.join("autostart").join("ranked-stats.desktop"))
}

/// Linux: ~/.config/autostart/ranked-stats.desktop, started with --minimised.
#[cfg(not(windows))]
pub fn set_autostart(on: bool) -> Result<(), String> {
    let file = autostart_file().ok_or("no config folder")?;
    if !on {
        let _ = std::fs::remove_file(&file);
        return Ok(());
    }
    // an AppImage runs from a new mount point each time: point at the AppImage file itself
    let exe = match std::env::var_os("APPIMAGE") {
        Some(a) => std::path::PathBuf::from(a),
        None => std::env::current_exe().map_err(|e| e.to_string())?,
    };
    std::fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    let entry = format!(
        "[Desktop Entry]
Type=Application
Name={TITLE}
Exec=\"{}\" --minimised
Icon=ranked-stats
Terminal=false
X-GNOME-Autostart-enabled=true
",
        exe.display()
    );
    std::fs::write(&file, entry).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
pub fn autostart_on() -> bool {
    autostart_file().is_some_and(|f| f.exists())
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
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn run_key_round_trip() {
        use std::os::windows::process::CommandExt;
        let name = "Ranked Stats self-test";
        let exe = std::env::current_exe().unwrap();
        let add = super::reg()
            .args(["add", super::RUN_KEY, "/v", name, "/t", "REG_SZ", "/d", &format!("\"{}\" --minimised", exe.display()), "/f"])
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        assert!(add.status.success());
        let q = super::reg().args(["query", super::RUN_KEY, "/v", name]).output().unwrap();
        let text = String::from_utf8_lossy(&q.stdout).to_string();
        let del = super::reg().args(["delete", super::RUN_KEY, "/v", name, "/f"]).output().unwrap();
        assert!(del.status.success());
        assert!(text.contains(&format!("\"{}\" --minimised", exe.display())), "{text}");
    }
}
