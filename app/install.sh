#!/usr/bin/env bash
# Install nevis from this checkout for the current user: ~/.local/bin/nevis (the command) and
# nevis-app, its desktop entry, and the systemd user service nevis.service that keeps it
# running. Over nevis 0.4.0 (installed as nevis-gpui) it takes that one's place; over GTK
# nevis (0.3.0 or older, the same names) only with NEVIS_REPLACE_GTK=1 (install-lib.sh).
# It makes nevis the default app for .txt and .md files (NEVIS_DEFAULT=0 leaves them alone;
# a default nevis-gpui had moves to nevis either way).
set -euo pipefail
cd "$(dirname "$0")/.."

bindir="$HOME/.local/bin"
apps="$HOME/.local/share/applications"
icons="$HOME/.local/share/icons/hicolor"
source app/install-lib.sh
check_older_nevis

# Capped parallelism: an all-core build overheats this laptop.
cargo build --release -p nevis -j "${JOBS:-6}"
built=target/release

# Started below when nothing ran it before, or when what ran was nevis-gpui or GTK nevis.
start=false
[[ -e "$units/nevis.service" ]] || start=true
gtk_nevis_installed && start=true
leave_nevis_gpui && start=true

install -Dm755 "$built/nevis" "$bindir/nevis"
install -Dm755 "$built/nevis-app" "$bindir/nevis-app"
mkdir -p "$apps" "$units"
sed "s|@BINDIR@|$bindir|" data/dev.shirvani.Nevis.desktop.in > "$apps/dev.shirvani.Nevis.desktop"
sed "s|@BINDIR@|$bindir|" data/nevis.service.in > "$units/nevis.service"
install -Dm644 data/dev.shirvani.Nevis.svg "$icons/scalable/apps/dev.shirvani.Nevis.svg"
update-desktop-database -q "$apps" || true
if [[ "${NEVIS_DEFAULT:-1}" == 1 ]]; then
    xdg-mime default dev.shirvani.Nevis.desktop text/plain text/markdown text/x-markdown
fi

systemctl --user daemon-reload
# A later install of the same nevis leaves the service as it is.
if $start; then
    systemctl --user enable nevis.service
    # Started now only inside a desktop session; otherwise at the next login.
    if [[ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]]; then
        systemctl --user restart nevis.service
    fi
elif systemctl --user is-active --quiet nevis.service; then
    echo "nevis is running the previous build. To switch (its tabs come back next time):"
    echo "    systemctl --user restart nevis.service"
fi
echo "Installed $bindir/nevis"
