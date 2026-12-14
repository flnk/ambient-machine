#!/usr/bin/env bash
# Build and install Ambient for the current user (Fedora / KDE Plasma tested layout).
#   ./install.sh            build + install
#   ./install.sh uninstall  remove
set -euo pipefail
cd "$(dirname "$0")"

BIN="$HOME/.local/bin/ambient"
ICON="$HOME/.local/share/icons/hicolor/scalable/apps/ambient.svg"
DESK="$HOME/.local/share/applications/ambient.desktop"

if [ "${1:-}" = "uninstall" ]; then
  rm -f "$BIN" "$ICON" "$DESK"
  command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
  echo "Ambient removed (settings stay in ~/.config/ambient)."
  exit 0
fi

if ! command -v cargo >/dev/null; then
  echo "Rust is not installed. Run:"
  echo "  sudo dnf install cargo gcc pkgconf-pkg-config alsa-lib-devel"
  exit 1
fi
if ! pkg-config --exists alsa 2>/dev/null; then
  echo "ALSA headers are missing. Run:"
  echo "  sudo dnf install gcc pkgconf-pkg-config alsa-lib-devel"
  exit 1
fi

cargo build --release
install -Dm755 target/release/ambient "$BIN"
install -Dm644 packaging/ambient.svg "$ICON"
mkdir -p "$(dirname "$DESK")"
cat > "$DESK" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Ambient
GenericName=Generative ambient music
Comment=Endless generative ambient music
Exec=$BIN
Icon=ambient
Terminal=false
Categories=AudioVideo;Audio;Player;
Keywords=ambient;music;relax;sleep;focus;
StartupWMClass=ambient
DESKTOP
command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
echo "Done. Launch 'Ambient' from the app menu, or run: ambient"
echo "Make sure ~/.local/bin is in your PATH for the command line."
