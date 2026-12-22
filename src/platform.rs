//! Small helpers that differ between Windows and Linux: opening things, fonts.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The full path of a program that comes with Windows. With only the name, Windows looks next to
/// the app first, and that can be the Downloads folder.
#[cfg(windows)]
pub fn windows_program(file: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(file)
}

/// Open a link in the browser, or a file/folder with its default app.
pub fn open(target: impl AsRef<std::ffi::OsStr>) {
    #[cfg(windows)]
    let _ = Command::new(windows_program("explorer.exe")).arg(target).spawn();
    #[cfg(not(windows))]
    let _ = system_command("xdg-open").arg(target).spawn();
}

/// WAYLAND_DISPLAY before main() took it away, for the programs started from here.
#[cfg(not(windows))]
pub static WAYLAND: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// A command for a program outside the app. An AppImage sets GTK_PATH, XDG_DATA_DIRS and others
/// to its own copies, which break other GTK programs if they inherit them.
#[cfg(not(windows))]
pub fn system_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    if let Some(w) = WAYLAND.get() {
        c.env("WAYLAND_DISPLAY", w);
    }
    if let Ok(dir) = std::env::var("APPDIR") {
        for (k, v) in std::env::vars_os() {
            match without_appdir(&v.to_string_lossy(), &dir) {
                Some(rest) if rest.is_empty() => c.env_remove(k),
                Some(rest) => c.env(k, rest),
                None => &mut c,
            };
        }
        for k in ["GDK_BACKEND", "GTK_THEME", "APPIMAGE", "ARGV0", "OWD"] {
            c.env_remove(k);
        }
    }
    c
}

/// A variable's value without the paths inside `dir`, or None if it has none.
#[cfg(not(windows))]
fn without_appdir(value: &str, dir: &str) -> Option<String> {
    value.contains(dir).then(|| value.split(':').filter(|p| !p.is_empty() && !p.starts_with(dir)).collect::<Vec<_>>().join(":"))
}

/// Asks the shell directly, as `explorer /select` sometimes opens the folder with nothing selected.
#[cfg(windows)]
fn select_in_explorer(file: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    let path: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        if CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return false;
        }
        let item = ILCreateFromPathW(path.as_ptr());
        let ok = !item.is_null() && SHOpenFolderAndSelectItems(item, 0, std::ptr::null(), 0) >= 0;
        if !item.is_null() {
            ILFree(item);
        }
        CoUninitialize();
        ok
    }
}

/// Open the file's folder in the file manager with the file selected.
pub fn show_in_folder(file: &Path) {
    #[cfg(windows)]
    {
        let file = file.to_path_buf();
        // its own thread, as it needs COM and can take a moment
        std::thread::spawn(move || {
            if !select_in_explorer(&file) {
                use std::os::windows::process::CommandExt;
                // only the path in quotes: with the whole argument quoted, Explorer opens Documents
                let _ = Command::new(windows_program("explorer.exe")).raw_arg(format!("/select,\"{}\"", file.display())).spawn();
            }
        });
    }
    #[cfg(not(windows))]
    {
        // Dolphin (and other file managers) select the file through this D-Bus call.
        let ok = system_command("dbus-send")
            .args([
                "--session",
                "--print-reply",
                "--dest=org.freedesktop.FileManager1",
                "--type=method_call",
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1.ShowItems",
                &format!("array:string:{}", file_uri(file)),
                "string:",
            ])
            .output()
            .is_ok_and(|o| o.status.success());
        if !ok && let Some(dir) = file.parent() {
            open(dir);
        }
    }
}

#[cfg(not(windows))]
fn file_uri(file: &Path) -> String {
    let mut s = String::from("file://");
    for b in file.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// For when there's no window to show an error in.
#[cfg(windows)]
pub fn error_box(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("Ranked Stats").as_ptr(), MB_OK | MB_ICONERROR) };
}

#[derive(Clone, Copy)]
pub enum Font {
    Regular,
    SemiBold,
    Bold,
    /// ★ ☆ ✕ and other symbols the text font may lack.
    Symbols,
}

/// The UI / export font file. Windows: Segoe UI (Arial if missing). Linux: whatever
/// fontconfig picks for sans-serif (Noto Sans on KDE), plus a few common paths.
pub fn font(kind: Font) -> Option<Vec<u8>> {
    font_paths(kind).into_iter().find_map(|p| std::fs::read(p).ok())
}

#[cfg(windows)]
fn font_paths(kind: Font) -> Vec<PathBuf> {
    let dir = PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into())).join("Fonts");
    let names: &[&str] = match kind {
        Font::Regular => &["segoeui.ttf", "arial.ttf"],
        Font::SemiBold => &["seguisb.ttf"],
        Font::Bold => &["seguisb.ttf", "arialbd.ttf", "segoeui.ttf"],
        Font::Symbols => &["seguisym.ttf"],
    };
    names.iter().map(|n| dir.join(n)).collect()
}

#[cfg(not(windows))]
fn font_paths(kind: Font) -> Vec<PathBuf> {
    let (pattern, fallbacks): (&str, &[&str]) = match kind {
        Font::Regular => ("sans-serif:weight=regular", &["/usr/share/fonts/noto/NotoSans-Regular.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf"]),
        Font::SemiBold => ("sans-serif:weight=semibold", &["/usr/share/fonts/noto/NotoSans-SemiBold.ttf"]),
        Font::Bold => ("sans-serif:weight=bold", &["/usr/share/fonts/noto/NotoSans-Bold.ttf", "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"]),
        Font::Symbols => ("Noto Sans Symbols 2", &["/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf"]),
    };
    let mut out = Vec::new();
    if let Ok(o) = Command::new("fc-match").args(["-f", "%{file}", pattern]).output() {
        let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
        // egui and ab_glyph read TrueType/OpenType, not Type 1 or bitmap fonts
        if o.status.success() && (p.ends_with(".ttf") || p.ends_with(".otf")) {
            out.push(PathBuf::from(p));
        }
    }
    out.extend(fallbacks.iter().map(PathBuf::from));
    out
}

/// Where Minecraft launchers keep instances: (game folder, launchers' data folder).
/// Windows: %APPDATA%\.minecraft and %APPDATA%\PrismLauncher. Linux: ~/.minecraft and
/// ~/.local/share/PrismLauncher, plus the Flatpak Prism.
pub fn launcher_roots() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut games = Vec::new();
    let mut data = Vec::new();
    if let Some(d) = dirs::data_dir() {
        if cfg!(windows) {
            games.push(d.join(".minecraft"));
        }
        data.push(d);
    }
    if !cfg!(windows) && let Some(home) = dirs::home_dir() {
        games.push(home.join(".minecraft"));
        data.push(home.join(".var/app/org.prismlauncher.PrismLauncher/data"));
    }
    (games, data)
}

#[cfg(all(test, not(windows)))]
mod tests {
    #[test]
    fn appimage_paths_are_taken_out() {
        let strip = |v| super::without_appdir(v, "/tmp/.mount_x");
        assert_eq!(strip("/tmp/.mount_x/usr/share:/usr/share:"), Some("/usr/share".into()));
        assert_eq!(strip("/tmp/.mount_x//usr/lib/gtk-3.0"), Some(String::new()));
        assert_eq!(strip("/usr/bin:/bin"), None);
    }
}
