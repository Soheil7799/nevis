#!/usr/bin/env bash
# Install nevis-gpui for the current user, beside GTK nevis (which install.sh installs and this
# leaves alone): ~/.local/bin/nevis-gpui-launch (the launcher) and nevis-gpui, its desktop
# entry, and the systemd user service nevis-gpui.service that keeps it running.
# It never makes nevis-gpui the default app for .txt and .md files.
set -euo pipefail
cd "$(dirname "$0")/.."

bindir="$HOME/.local/bin"
apps="$HOME/.local/share/applications"
icons="$HOME/.local/share/icons/hicolor"
units="$HOME/.config/systemd/user"

# Capped parallelism: an all-core build overheats this laptop.
cargo build --release -p nevis-gpui -j "${JOBS:-6}"
built=target/release

install -Dm755 "$built/nevis-gpui-launch" "$bindir/nevis-gpui-launch"
install -Dm755 "$built/nevis-gpui" "$bindir/nevis-gpui"
mkdir -p "$apps" "$units"
first_install=true
[[ -e "$units/nevis-gpui.service" ]] && first_install=false
sed "s|@BINDIR@|$bindir|" data/dev.shirvani.NevisGpui.desktop.in > "$apps/dev.shirvani.NevisGpui.desktop"
sed "s|@BINDIR@|$bindir|" data/nevis-gpui.service.in > "$units/nevis-gpui.service"
install -Dm644 data/dev.shirvani.Nevis.svg "$icons/scalable/apps/dev.shirvani.Nevis.svg"
update-desktop-database -q "$apps" || true

systemctl --user daemon-reload
# The service is only switched on by the first install; later installs leave it as it is.
if $first_install; then
    systemctl --user enable --now nevis-gpui.service
elif systemctl --user is-active --quiet nevis-gpui.service; then
    echo "nevis-gpui is running the previous build. To switch (its tabs come back next time):"
    echo "    systemctl --user restart nevis-gpui.service"
fi
echo "Installed $bindir/nevis-gpui-launch"
