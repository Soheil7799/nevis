# What installing nevis over an older nevis takes, shared by app/install.sh and a release's
# install.sh (app/package.sh copies this file in). The caller sets bindir and apps.
config="${XDG_CONFIG_HOME:-$HOME/.config}"
units="$config/systemd/user"
mimeapps="$config/mimeapps.list"

# Succeeds when a GTK nevis (0.3.0 or older) unit is installed: it had nevis's names.
gtk_nevis_installed() {
    [[ -f "$units/nevis.service" ]] && grep -q -- '--gapplication-service' "$units/nevis.service"
}

# Stops the install while replacing GTK nevis would leave its drafts behind unseen.
check_older_nevis() {
    if grep -qs -- '--gapplication-service' /usr/lib/systemd/user/nevis.service; then
        echo "GTK nevis is installed as a system package (/usr/bin/nevis-app). Remove it first" >&2
        echo "(on Arch: sudo pacman -R nevis), then run this again." >&2
        exit 1
    fi
    if gtk_nevis_installed && [[ "${NEVIS_REPLACE_GTK:-0}" != 1 ]]; then
        cat >&2 <<'GTK'
GTK nevis (0.3.0 or older) is installed, and this nevis takes its place. Its open tabs and
unsaved drafts stay in ~/.local/state/nevis, which this nevis does not read. Open GTK nevis,
save what you need, then run this again with NEVIS_REPLACE_GTK=1.
GTK
        exit 1
    fi
}

# nevis 0.4.0 was installed as nevis-gpui: its service, programs and entry go, and a default
# app it was moves to nevis. Succeeds when it was installed.
leave_nevis_gpui() {
    local was=1
    if [[ -e "$units/nevis-gpui.service" || -e "$bindir/nevis-gpui" ]]; then
        was=0
    fi
    # Called as a condition, where set -e is off: failures stop the install themselves.
    systemctl --user disable --now nevis-gpui.service 2>/dev/null || true
    rm -f "$bindir/nevis-gpui" "$bindir/nevis-gpui-launch" "$units/nevis-gpui.service" \
        "$apps/dev.shirvani.NevisGpui.desktop" || { echo "could not remove nevis-gpui" >&2; exit 1; }
    if [[ -f $mimeapps ]] && grep -q 'dev\.shirvani\.NevisGpui\.desktop' "$mimeapps"; then
        sed -i --follow-symlinks 's/dev\.shirvani\.NevisGpui\.desktop/dev.shirvani.Nevis.desktop/g' "$mimeapps" \
            || { echo "could not update $mimeapps" >&2; exit 1; }
    fi
    return $was
}

# On uninstall: nevis out of the default-app lists (a line left empty goes).
forget_defaults() {
    if [[ -f $mimeapps ]] && grep -q 'dev\.shirvani\.Nevis\.desktop' "$mimeapps"; then
        sed -i --follow-symlinks '/dev\.shirvani\.Nevis\.desktop/{s/dev\.shirvani\.Nevis\.desktop;\?//g; /=$/d}' "$mimeapps"
    fi
}
