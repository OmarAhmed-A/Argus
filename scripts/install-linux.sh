#!/bin/sh
# Builds Argus for Linux and installs it for the current user (no root):
#   ~/.local/bin/argus, a desktop entry and an icon.
# Uninstall: sh scripts/install-linux.sh --uninstall
set -eu

BIN="$HOME/.local/bin/argus"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICONS="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
# Named after the window's app id, so the dock matches the window to this entry.
ID=dev.argus.taskmanager
DESKTOP="$APPS/$ID.desktop"
ICON="$ICONS/$ID.svg"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$BIN" "$DESKTOP" "$ICON" "$APPS/argus.desktop" "$ICONS/argus.svg"
    echo "Removed Argus. Settings stay in ${XDG_CONFIG_HOME:-$HOME/.config}/dev.argus.taskmanager"
    exit 0
fi

cd "$(dirname "$0")/.."
command -v cargo >/dev/null || { echo "cargo not found: install Rust from https://rustup.rs" >&2; exit 1; }
# The workspace needs Rust 1.100 or newer.
rustup toolchain install stable --profile minimal >/dev/null 2>&1 || true
cargo +stable build --release -p argus --bin argus

mkdir -p "$(dirname "$BIN")" "$APPS" "$ICONS"
install -m 755 target/release/argus "$BIN"
install -m 644 resources/logo.svg "$ICON"
# Entries from earlier installs used another name.
rm -f "$APPS/argus.desktop" "$ICONS/argus.svg"
cat > "$DESKTOP" <<EOF
[Desktop Entry]
Type=Application
Name=Argus
GenericName=Task Manager
Comment=Processes, performance and hardware at a glance
Exec=$BIN
Icon=$ID
StartupWMClass=$ID
Terminal=false
Categories=System;Monitor;
Keywords=task;process;monitor;cpu;memory;
EOF
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" >/dev/null 2>&1 || true
echo "Installed: $BIN (also in your app launcher as Argus)"
