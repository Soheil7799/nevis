#!/usr/bin/env bash
# Packs nevis as a release, no Rust needed on the user's side:
# dist/nevis-<version>-x86_64-linux.tar.gz (+ .sha256) holding the two programs, the
# desktop entry, the systemd user service, the icon, the licences and an install.sh.
# Built in an Ubuntu 24.04 container (podman) with this machine's rustup toolchain, so it runs
# on Ubuntu 24.04 (glibc 2.39) and anything newer. LOCAL=1 builds on this machine instead (the
# release workflow does, on its Ubuntu 24.04 runner): it then needs this machine's glibc or newer.
# The apt packages here and in .github/workflows/release.yml change together.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' app/Cargo.toml | head -1)
name="nevis-$version-x86_64-linux"
out="dist/$name"
jobs="${JOBS:-4}"

command -v python3 >/dev/null || { echo "package.sh needs python3 (it reads cargo metadata)" >&2; exit 1; }
# gpui and the cosmic-text patch must come from the same libnevis tag (Cargo.toml): with two,
# new GPUI would run on old right-to-left fixes and still compile.
cargo metadata --format-version 1 --locked | python3 -c 'import json, sys
src = {p["name"]: (p["source"] or "").split("#")[0] for p in json.load(sys.stdin)["packages"]}
if src["gpui"] != src["cosmic-text"]:
    sys.exit("gpui (%s) and cosmic-text (%s) come from different places" % (src["gpui"], src["cosmic-text"]))'

if [[ "${LOCAL:-0}" == 1 ]]; then
    # Paths of this machine (the home folder) are left out of the programs.
    RUSTFLAGS="${RUSTFLAGS:---remap-path-prefix=$HOME=~ --remap-path-prefix=$PWD=.}" \
        cargo build --release --locked -p nevis -j "$jobs"
    built=target/release
else
    toolchain=$(rustup toolchain list | awk '/default/ {print $1}')
    podman run --rm \
        -v "$PWD:/src:Z" \
        -v "$HOME/.rustup/toolchains/$toolchain:/opt/rust:ro,Z" \
        -v "$HOME/.cargo/registry:/cargo/registry:Z" \
        -v "$HOME/.cargo/git:/cargo/git:Z" \
        -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/src/target/ubuntu-24.04 \
        -e RUSTFLAGS="--remap-path-prefix=/src=. --remap-path-prefix=/cargo=~/.cargo" \
        -w /src docker.io/library/ubuntu:24.04 bash -c "
            set -e
            apt-get update -qq
            DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
                build-essential pkg-config ca-certificates libxkbcommon-dev libxkbcommon-x11-dev \
                libwayland-dev libx11-xcb-dev libxcb1-dev libfontconfig-dev libfreetype-dev >/dev/null
            export PATH=/opt/rust/bin:\$PATH
            cargo build --release --locked -p nevis -j $jobs"
    built=target/ubuntu-24.04/release
fi

rm -rf "$out" "dist/$name.tar.gz" "dist/$name.tar.gz.sha256"
mkdir -p "$out/data" "$out/licenses"
install -m755 "$built/nevis-app" "$built/nevis" "$out/"
install -m644 data/dev.shirvani.Nevis.desktop.in data/nevis.service.in \
    data/dev.shirvani.Nevis.svg "$out/data/"
install -m644 LICENSE "$out/licenses/LICENSE-nevis"
# GPUI, cosmic-text and the fonts come from the libnevis repository, in cargo's checkout of it.
lib=$(cargo metadata --format-version 1 --locked | python3 -c 'import json, sys, os
pkgs = json.load(sys.stdin)["packages"]
print(os.path.dirname(os.path.dirname(next(p["manifest_path"] for p in pkgs if p["name"] == "libnevis"))))')
install -m644 "$lib/vendor/zed/LICENSE-APACHE" "$out/licenses/LICENSE-APACHE-gpui"
install -m644 "$lib/vendor/cosmic-text/LICENSE-MIT" "$out/licenses/LICENSE-MIT-cosmic-text"
install -m644 "$lib/libnevis/fonts/OFL-Onest.txt" "$lib/libnevis/fonts/OFL-Vazirmatn.txt" "$out/licenses/"

cat > "$out/install.sh" <<'EOF'
#!/usr/bin/env bash
# Installs nevis for the current user: ~/.local/bin/nevis (the command) and nevis-app, the
# desktop entry and the user service that keeps it ready. Makes it the default app for .txt
# and .md files unless NEVIS_DEFAULT=0. To remove it: ./install.sh --uninstall
set -euo pipefail
cd "$(dirname "$0")"
bindir="$HOME/.local/bin"
apps="$HOME/.local/share/applications"
icons="$HOME/.local/share/icons/hicolor"
units="$HOME/.config/systemd/user"
mimeapps="${XDG_CONFIG_HOME:-$HOME/.config}/mimeapps.list"

# nevis 0.4.0 was installed as nevis-gpui: its service, programs and entry go first.
leave_nevis_gpui() {
    systemctl --user disable --now nevis-gpui.service 2>/dev/null || true
    rm -f "$bindir/nevis-gpui" "$bindir/nevis-gpui-launch" "$units/nevis-gpui.service" \
        "$apps/dev.shirvani.NevisGpui.desktop"
    if [[ -f $mimeapps ]]; then
        sed -i '/=dev\.shirvani\.NevisGpui\.desktop;\?$/d' "$mimeapps"
    fi
}

if [[ "${1:-}" == --uninstall ]]; then
    systemctl --user disable --now nevis.service 2>/dev/null || true
    rm -f "$bindir/nevis-app" "$bindir/nevis" "$units/nevis.service" \
        "$apps/dev.shirvani.Nevis.desktop"
    leave_nevis_gpui
    systemctl --user daemon-reload 2>/dev/null || true
    # Its default-app lines point at the desktop entry just removed.
    if [[ -f $mimeapps ]]; then
        sed -i '/=dev\.shirvani\.Nevis\.desktop;\?$/d' "$mimeapps"
    fi
    update-desktop-database -q "$apps" 2>/dev/null || true
    echo "Removed nevis. Your notes, settings (~/.config/nevis) and drafts are left as they were."
    exit 0
fi

leave_nevis_gpui
# Over GTK nevis (0.3.0 or older), which had the same names: this one takes its place.
install -Dm755 nevis-app "$bindir/nevis-app"
install -Dm755 nevis "$bindir/nevis"
mkdir -p "$apps" "$units"
sed "s|@BINDIR@|$bindir|" data/dev.shirvani.Nevis.desktop.in > "$apps/dev.shirvani.Nevis.desktop"
sed "s|@BINDIR@|$bindir|" data/nevis.service.in > "$units/nevis.service"
install -Dm644 data/dev.shirvani.Nevis.svg "$icons/scalable/apps/dev.shirvani.Nevis.svg"
update-desktop-database -q "$apps" 2>/dev/null || true
if [[ "${NEVIS_DEFAULT:-1}" == 1 ]]; then
    xdg-mime default dev.shirvani.Nevis.desktop text/plain text/markdown text/x-markdown \
        || echo "xdg-mime is missing: nevis is not the default app for .txt and .md files."
fi
if systemctl --user daemon-reload 2>/dev/null; then
    systemctl --user enable nevis.service
    # Started now only inside a desktop session; otherwise at the next login.
    if [[ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]]; then
        systemctl --user restart nevis.service
    fi
else
    echo "No user systemd here: nevis starts when you open a file with it."
fi
echo "Installed nevis. Open a file with: nevis notes.md (or from your file manager)."
EOF
chmod 755 "$out/install.sh"

cat > "$out/README.txt" <<EOF
nevis $version

A fast text and Markdown editor (Live Preview, Persian and right-to-left text, themes).

Needs: Linux x86_64 with Wayland or X11, a Vulkan driver (Mesa is fine), and glibc 2.39
or newer (Ubuntu 24.04, Debian 13, Fedora 40, Arch…), libxkbcommon and libxcb (every
desktop has them). Optional: Hunspell dictionaries for spell checking.

Install:    ./install.sh          (NEVIS_DEFAULT=0 ./install.sh keeps your default editor)
Open:       nevis notes.md   or   nevis ~/Notes
Keys:       F1 lists every shortcut, Ctrl+Shift+P finds any command, Ctrl+, opens Settings.
Uninstall:  ./install.sh --uninstall

Licences are in licenses/: nevis is MIT; GPUI (Zed) is Apache-2.0; cosmic-text is MIT;
the Onest and Vazirmatn fonts are under the SIL Open Font License.
EOF

tar -C dist -czf "dist/$name.tar.gz" "$name"
(cd dist && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
echo "Packed dist/$name.tar.gz"
