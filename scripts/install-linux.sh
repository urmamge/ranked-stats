#!/usr/bin/env bash
# Installs Ranked Stats for the current user: binary in ~/.local/bin, icon and app menu entry
# in ~/.local/share. "Start at login" (Settings) adds ~/.config/autostart.
#
# Works two ways:
#   - from the release download (ranked-stats-linux-x64.tar.gz): installs the binary next to it
#   - from a clone of the repo (scripts/install-linux.sh): builds a release first
#
# Runtime needs GTK 3, libxdo and an appindicator library for the tray icon:
#   Arch:          sudo pacman -S --needed gtk3 xdotool libappindicator-gtk3
#   Debian/Ubuntu: sudo apt install libgtk-3-0 libxdo3 libayatana-appindicator3-1
#   Fedora:        sudo dnf install gtk3 libxdo libappindicator-gtk3
# Building also needs Rust (and the -dev packages on Debian/Ubuntu).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"

if [ -f "$here/../Cargo.toml" ]; then
    cd "$here/.."
    cargo build --release
    bin=target/release/ranked-stats
    icon=assets/icon-256.png
else
    bin="$here/ranked-stats"
    icon="$here/ranked-stats.png"
fi

pkill -x ranked-stats 2>/dev/null || true
install -Dm755 "$bin" "$HOME/.local/bin/ranked-stats"
install -Dm644 "$icon" "$HOME/.local/share/icons/hicolor/256x256/apps/ranked-stats.png"
install -Dm644 /dev/stdin "$HOME/.local/share/applications/ranked-stats.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Ranked Stats
Comment=MCSR Ranked stats
Exec=$HOME/.local/bin/ranked-stats
Icon=ranked-stats
Terminal=false
Categories=Game;Utility;
StartupWMClass=ranked-stats
DESKTOP
echo "Installed: $HOME/.local/bin/ranked-stats (Ranked Stats is in the app menu)"
