//! Small helpers that differ between Windows and Linux: opening things, fonts.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Open a link in the browser, or a file/folder with its default app.
pub fn open(target: impl AsRef<std::ffi::OsStr>) {
    #[cfg(windows)]
    let _ = Command::new("explorer").arg(target).spawn();
    #[cfg(not(windows))]
    let _ = Command::new("xdg-open").arg(target).spawn();
}

/// Open the file's folder in the file manager with the file selected.
pub fn show_in_folder(file: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // only the path in quotes: with the whole argument quoted, Explorer opens Documents
        let _ = Command::new("explorer").raw_arg(format!("/select,\"{}\"", file.display())).spawn();
    }
    #[cfg(not(windows))]
    {
        // Dolphin (and other file managers) select the file through this D-Bus call.
        let ok = Command::new("dbus-send")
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
