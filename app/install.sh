#!/usr/bin/env bash
# Install nevis from this checkout for the current user: ~/.local/bin/nevis (the command) and
# nevis-app, its desktop entry, and the systemd user service nevis.service that keeps it
# running (over GTK nevis 0.3.0 or older, which had the same names; a release's nevis-gpui
# names from 0.4.0 are removed). It makes nevis the default app for .txt and .md files (NEVIS_DEFAULT=0 leaves them
# alone; `xdg-mime default dev.shirvani.Nevis.desktop text/plain text/markdown` goes back).
set -euo pipefail
cd "$(dirname "$0")/.."

bindir="$HOME/.local/bin"
apps="$HOME/.local/share/applications"
icons="$HOME/.local/share/icons/hicolor"
units="$HOME/.config/systemd/user"

# Capped parallelism: an all-core build overheats this laptop.
cargo build --release -p nevis -j "${JOBS:-6}"
built=target/release

# nevis 0.4.0 was installed as nevis-gpui: its service, programs and entry go first.
systemctl --user disable --now nevis-gpui.service 2>/dev/null || true
rm -f "$bindir/nevis-gpui" "$bindir/nevis-gpui-launch" "$units/nevis-gpui.service" \
    "$apps/dev.shirvani.NevisGpui.desktop"

install -Dm755 "$built/nevis" "$bindir/nevis"
install -Dm755 "$built/nevis-app" "$bindir/nevis-app"
mkdir -p "$apps" "$units"
first_install=true
[[ -e "$units/nevis.service" ]] && first_install=false
sed "s|@BINDIR@|$bindir|" data/dev.shirvani.Nevis.desktop.in > "$apps/dev.shirvani.Nevis.desktop"
sed "s|@BINDIR@|$bindir|" data/nevis.service.in > "$units/nevis.service"
install -Dm644 data/dev.shirvani.Nevis.svg "$icons/scalable/apps/dev.shirvani.Nevis.svg"
update-desktop-database -q "$apps" || true
if [[ "${NEVIS_DEFAULT:-1}" == 1 ]]; then
    xdg-mime default dev.shirvani.Nevis.desktop text/plain text/markdown text/x-markdown
fi

systemctl --user daemon-reload
# The service is only switched on by the first install; later installs leave it as it is.
if $first_install; then
    systemctl --user enable --now nevis.service
elif systemctl --user is-active --quiet nevis.service; then
    echo "nevis is running the previous build. To switch (its tabs come back next time):"
    echo "    systemctl --user restart nevis.service"
fi
echo "Installed $bindir/nevis"
