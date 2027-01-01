#!/bin/sh
# Builds Rayon and installs the binary and the login manager session file.
set -eu

PREFIX="${PREFIX:-/usr/local}"
SESSION_DIR="${SESSION_DIR:-/usr/share/wayland-sessions}"

cd "$(dirname "$0")"

echo "==> Building"
cargo build --release --no-default-features

echo "==> Installing rayon to $PREFIX/bin"
sudo install -Dm755 target/release/rayon "$PREFIX/bin/rayon"

echo "==> Installing session file to $SESSION_DIR"
sudo install -Dm644 rayon.desktop "$SESSION_DIR/rayon.desktop"

# Programs used by the default startup commands and keybindings.
missing=""
for tool in Xwayland foot footclient fuzzel thunar swaybg swaylock mako gammastep \
    pactl brightnessctl screenshot; do
    command -v "$tool" >/dev/null 2>&1 || missing="$missing $tool"
done
if [ -n "$missing" ]; then
    echo "==> Warning: not found on PATH:$missing"
    echo "    Related keybindings and startup commands will not work until they are installed."
fi

echo "==> Done. Pick \"Rayon\" in your login manager, or run \`rayon\` from a TTY."
