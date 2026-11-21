#!/usr/bin/env bash
# Builds a release and installs it for the current user: binary in ~/.local/bin, icon and
# app menu entry in ~/.local/share. "Start at login" (Settings) adds ~/.config/autostart.
#
# Needs: sudo pacman -S --needed rust gtk3 libappindicator-gtk3
#   gtk3 + libappindicator-gtk3 = the tray icon
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release
pkill -x ranked-stats 2>/dev/null || true
install -Dm755 target/release/ranked-stats "$HOME/.local/bin/ranked-stats"
install -Dm644 assets/icon-256.png "$HOME/.local/share/icons/hicolor/256x256/apps/ranked-stats.png"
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
