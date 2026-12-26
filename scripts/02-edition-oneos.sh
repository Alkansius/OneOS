#!/usr/bin/env bash
# Stage 02: OneOS Edition Layer
#   - EON Frame (patched labwc 0.20.3) — Fullscreen + 2-way/4-way split screen ONLY, zero floating windows
#   - oneos-home (Rust/GTK4/gtk4-layer-shell) — iPhone-style desktop app grid, Spotlight search & wallpaper
#   - ZERO panels, ZERO docks, ZERO status bars (Ubuntu Frame visual purity)
#   - Stock apps: Chromium, Nautilus (Files), Ptyxis (Terminal), EON Settings, Software (Flatpak)
#   - Flatpak-only user apps: /sbin/apk locked to 0700 root:root, doas denies :wheel apk, guard wrapper

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
source "${SCRIPT_DIR}/lib/common.sh"

require_root "$@"

for req_bin in eon-frame oneos-home eon-settings eon-phone; do
    [ -x "${PROJECT_DIR}/build/bin/${req_bin}" ] || die \
        "Missing built OneOS binary: ${PROJECT_DIR}/build/bin/${req_bin}. Build first with ./scripts/build-shell.sh --release"
done

add_rc_service() {
    local svc="$1"
    local runlevel="$2"
    if [ -x "${ROOTFS}/etc/init.d/${svc}" ]; then
        chroot_exec rc-update add "$svc" "$runlevel" >/dev/null 2>&1 || chroot_exec rc-update add "$svc" "$runlevel"
    else
        warn "OpenRC service '${svc}' not present in /etc/init.d; skipping runlevel '${runlevel}'"
    fi
}

del_rc_service() {
    local svc="$1"
    local rl
    for rl in sysinit boot default shutdown nonetwork; do
        chroot_exec rc-update del "$svc" "$rl" >/dev/null 2>&1 || true
    done
}

# ---------------------------------------------------------------------------
# 1. Install Minimal OneOS Wayland/GTK4 Runtime, Chromium, Nautilus, Ptyxis & Flatpak
# ---------------------------------------------------------------------------
step "02.1: Installing OneOS runtime dependencies, Chromium, Nautilus, Ptyxis, and Flatpak Store"

for old_pkg in \
    gdm gdm-openrc gnome-shell gnome-session \
    thunar thunar-volman thunar-archive-plugin tumbler foot epiphany \
    cosmic-session cosmic-greeter cosmic-greeter-openrc cosmic-comp \
    seatd seatd-openrc; do
    if chroot_exec apk info -e "$old_pkg" >/dev/null 2>&1; then
        chroot_exec apk del "$old_pkg"
    fi
done

chroot_exec apk add --no-cache \
    'labwc~0.20.3' \
    xwayland \
    greetd \
    cage \
    gtk4.0 \
    libadwaita \
    gtk4-layer-shell \
    py3-gobject3 \
    dbus-x11 \
    openrc-settingsd \
    openrc-settingsd-openrc \
    xdg-desktop-portal \
    xdg-desktop-portal-gtk \
    xdg-desktop-portal-wlr \
    network-manager-applet \
    polkit-gnome \
    gnome-keyring \
    gnome-keyring-pam \
    xdg-user-dirs \
    xdg-utils \
    desktop-file-utils \
    openssh-client \
    wl-clipboard \
    clipman \
    grim \
    slurp \
    libnotify \
    sound-theme-freedesktop \
    swayidle \
    wlopm \
    brightnessctl \
    breeze-cursors \
    font-inter \
    font-dejavu \
    font-jetbrains-mono \
    ca-certificates \
    gsettings-desktop-schemas \
    wlr-randr \
    power-profiles-daemon \
    accountsservice \
    chromium \
    libva \
    libva-utils \
    intel-media-driver \
    libva-intel-driver \
    mesa-va-gallium \
    ffmpeg-libs \
    nautilus \
    file-roller \
    glycin-thumbnailer \
    glycin-heif \
    glycin-jxl \
    ffmpegthumbnailer \
    bubblewrap \
    gnome-online-accounts \
    gnome-control-center \
    evolution-data-server \
    gvfs \
    gvfs-fuse \
    gvfs-mtp \
    gvfs-gphoto2 \
    gvfs-afc \
    gvfs-smb \
    udisks2 \
    udiskie \
    ntfs-3g \
    ntfs-3g-progs \
    exfatprogs \
    dosfstools \
    e2fsprogs \
    e2fsprogs-extra \
    btrfs-progs \
    xfsprogs \
    cryptsetup \
    gptfdisk \
    smartmontools \
    fuse3 \
    ptyxis \
    gnome-text-editor \
    gnome-calendar \
    gnome-clocks \
    gnome-disk-utility \
    baobab \
    showtime \
    loupe \
    papers \
    snapshot \
    satty \
    curl \
    amberol \
    gst-plugins-good \
    gst-plugins-bad \
    gst-plugins-ugly \
    gst-libav \
    flatpak \
    gnome-software \
    gnome-software-plugin-flatpak

# Keep only English and supported European/Eurasian locale trees to keep the ISO lean.
if [ -d "${ROOTFS}/usr/share/locale" ]; then
    for loc_dir in "${ROOTFS}/usr/share/locale"/*; do
        [ -d "$loc_dir" ] || continue
        loc_name="$(basename "$loc_dir")"
        case "$loc_name" in
            C|en|en_*|uk|uk_*|pl|pl_*|cs|cs_*|de|de_*|fr|fr_*|nl|nl_*|nb|nb_*|nn|nn_*|no|no_*|sv|sv_*|fi|fi_*|ro|ro_*|mo|mo_*|hu|hu_*|ka|ka_*|hy|hy_*|kk|kk_*)
                ;;
            *)
                rm -rf "$loc_dir"
                ;;
        esac
    done
fi

# ---------------------------------------------------------------------------
# 2. Install EON Frame, oneos-home, eon-settings, EON-Dark Theme & Greeter
# ---------------------------------------------------------------------------
step "02.2: Installing EON Frame, oneos-home, eon-settings, EON-Dark theme, and Greeter"

mkdir -p \
    "${ROOTFS}/usr/bin" \
    "${ROOTFS}/usr/libexec" \
    "${ROOTFS}/usr/share/themes/EON-Dark/labwc" \
    "${ROOTFS}/usr/share/eon-greeter" \
    "${ROOTFS}/usr/share/wayland-sessions" \
    "${ROOTFS}/usr/share/applications" \
    "${ROOTFS}/usr/share/icons/hicolor/scalable/apps" \
    "${ROOTFS}/etc/greetd" \
    "${ROOTFS}/etc/pam.d" \
    "${ROOTFS}/etc/init.d" \
    "${ROOTFS}/etc/conf.d"

# Patched EON Frame compositor
install -m 0755 "${PROJECT_DIR}/build/bin/eon-frame" "${ROOTFS}/usr/bin/eon-frame"
ln -sfn eon-frame "${ROOTFS}/usr/bin/labwc"

# OneOS Home, Settings, Phone & optional EON Connect
install -m 0755 "${PROJECT_DIR}/build/bin/oneos-home" "${ROOTFS}/usr/bin/oneos-home"
install -m 0755 "${PROJECT_DIR}/build/bin/eon-settings" "${ROOTFS}/usr/bin/eon-settings"
install -m 0755 "${PROJECT_DIR}/build/bin/eon-phone" "${ROOTFS}/usr/bin/eon-phone"
if [ -x "${PROJECT_DIR}/build/bin/eon-connect" ]; then
    install -m 0755 "${PROJECT_DIR}/build/bin/eon-connect" "${ROOTFS}/usr/bin/eon-connect"
fi

# EON Music (custom Amberol fork)
if [ -x "${PROJECT_DIR}/build/bin/eon-music" ] && [ -f "${PROJECT_DIR}/build/share/amberol/amberol.gresource" ]; then
    install -m 0755 "${PROJECT_DIR}/build/bin/eon-music" "${ROOTFS}/usr/bin/eon-music"
    ln -sfn eon-music "${ROOTFS}/usr/bin/amberol"
    mkdir -p "${ROOTFS}/usr/share/amberol"
    install -m 0644 "${PROJECT_DIR}/build/share/amberol/amberol.gresource" \
        "${ROOTFS}/usr/share/amberol/amberol.gresource"
fi

# Desktop entries & helpers
install -m 0644 "${PROJECT_DIR}/share/applications/org.eonos.Settings.desktop" \
    "${ROOTFS}/usr/share/applications/org.eonos.Settings.desktop"
install -m 0644 "${PROJECT_DIR}/share/applications/org.eonos.Phone.desktop" \
    "${ROOTFS}/usr/share/applications/org.eonos.Phone.desktop"
install -m 0644 "${PROJECT_DIR}/share/applications/org.eonos.Screenshot.desktop" \
    "${ROOTFS}/usr/share/applications/org.eonos.Screenshot.desktop"
install -m 0644 "${PROJECT_DIR}/share/applications/org.oneos.Update.desktop" \
    "${ROOTFS}/usr/share/applications/org.oneos.Update.desktop"
install -m 0755 "${PROJECT_DIR}/scripts/eon-screenshot" "${ROOTFS}/usr/bin/eon-screenshot"
install -m 0755 "${PROJECT_DIR}/scripts/eon-idle-apply" "${ROOTFS}/usr/bin/eon-idle-apply"
install -m 0755 "${PROJECT_DIR}/scripts/eon-auto-scale" "${ROOTFS}/usr/bin/eon-auto-scale"
install -m 0755 "${PROJECT_DIR}/scripts/oneos-update.sh" "${ROOTFS}/usr/bin/oneos-update"
ln -sfn oneos-update "${ROOTFS}/usr/bin/eon-update"

for svg_icon in "${PROJECT_DIR}/share/icons/hicolor/scalable/apps/"*.svg; do
    [ -f "$svg_icon" ] || continue
    install -m 0644 "$svg_icon" \
        "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/$(basename "$svg_icon")"
done
chroot_exec gtk4-update-icon-cache -q -t -f /usr/share/icons/hicolor 2>/dev/null || true

# Chromium defaults (Native Wayland + VA-API hardware decode + PipeWire)
mkdir -p "${ROOTFS}/etc/chromium/policies/managed"
install -m 0644 "${PROJECT_DIR}/config/chromium/chromium.conf" "${ROOTFS}/etc/chromium/chromium.conf"
install -m 0644 "${PROJECT_DIR}/config/chromium/policies.json" "${ROOTFS}/etc/chromium/policies/managed/oneos.json"

# EON-Dark labwc theme (exact EON OS Obsidian + Cyan look)
cp -a "${PROJECT_DIR}/share/themes/EON-Dark/labwc/." "${ROOTFS}/usr/share/themes/EON-Dark/labwc/"
chmod 0644 "${ROOTFS}/usr/share/themes/EON-Dark/labwc/"*

# Greeter, session wrapper & lock-screen trigger
install -m 0755 "${PROJECT_DIR}/greeter/eon-greeter" "${ROOTFS}/usr/libexec/eon-greeter"
install -m 0644 "${PROJECT_DIR}/greeter/style.css" "${ROOTFS}/usr/share/eon-greeter/style.css"
install -m 0755 "${PROJECT_DIR}/scripts/eon-greeter-start" "${ROOTFS}/usr/libexec/eon-greeter-start"
install -m 0755 "${PROJECT_DIR}/scripts/oneos-start" "${ROOTFS}/usr/libexec/oneos-start"
install -m 0755 "${PROJECT_DIR}/scripts/eon-lock-screen" "${ROOTFS}/usr/bin/eon-lock-screen"
ln -sfn /usr/bin/eon-lock-screen "${ROOTFS}/usr/libexec/eon-lock-screen"
install -m 0644 "${PROJECT_DIR}/share/wayland-sessions/oneos.desktop" \
    "${ROOTFS}/usr/share/wayland-sessions/oneos.desktop"

# Dedicated unprivileged eon-greeter user + greetd + PAM + OpenRC
if ! chroot_exec id -u eon-greeter >/dev/null 2>&1; then
    chroot_exec adduser -D -H -h /var/lib/eon-greeter -s /sbin/nologin eon-greeter
fi
chroot_exec usermod -a -G video,input eon-greeter
if chroot_exec getent group render >/dev/null 2>&1; then
    chroot_exec usermod -a -G render eon-greeter
fi
mkdir -p "${ROOTFS}/var/lib/eon-greeter"
chroot_exec chown -R eon-greeter:eon-greeter /var/lib/eon-greeter

install -m 0644 "${PROJECT_DIR}/config/greetd/eon-greeter.toml" "${ROOTFS}/etc/greetd/eon-greeter.toml"
sed -i 's|/usr/libexec/eon-start-de|/usr/libexec/oneos-start|g' "${ROOTFS}/etc/greetd/eon-greeter.toml" 2>/dev/null || true
sed -i 's|/usr/libexec/eon-start-de|/usr/libexec/oneos-start|g' "${ROOTFS}/usr/libexec/eon-greeter-start" 2>/dev/null || true
install -m 0644 "${PROJECT_DIR}/config/pam.d/eon-greeter" "${ROOTFS}/etc/pam.d/eon-greeter"
install -m 0755 "${PROJECT_DIR}/config/openrc/eon-greeter" "${ROOTFS}/etc/init.d/eon-greeter"

cat > "${ROOTFS}/etc/conf.d/eon-greeter" <<'EOF'
# OneOS Greeter (greetd): strict OpenRC ordering & fast cgroup teardown.
rc_need="dbus elogind polkit udev"
rc_after="plymouth-quit"
rc_cgroup_cleanup="YES"
rc_timeout_stopsec="5"
export LIBSEAT_BACKEND="logind"
EOF
chmod 0644 "${ROOTFS}/etc/conf.d/eon-greeter"

del_rc_service gdm
del_rc_service greetd
del_rc_service seatd
del_rc_service cosmic-greeter
del_rc_service cosmic-greeter-daemon

add_rc_service openrc-settingsd default
add_rc_service eon-greeter default
add_rc_service crond default

# Install automatic background GitHub OTA updater (active only on disk-installed systems).
mkdir -p "${ROOTFS}/etc/periodic/hourly" "${ROOTFS}/etc/NetworkManager/dispatcher.d" "${ROOTFS}/var/lib/oneos-update"
cat > "${ROOTFS}/etc/periodic/hourly/oneos-ota-sync" <<'EOF'
#!/bin/sh
[ -x /usr/bin/oneos-update ] || exit 0
exec /usr/bin/oneos-update --auto
EOF
chmod 0755 "${ROOTFS}/etc/periodic/hourly/oneos-ota-sync"

cat > "${ROOTFS}/etc/NetworkManager/dispatcher.d/90-oneos-ota" <<'EOF'
#!/bin/sh
case "${2:-}" in
    up|connectivity-change)
        [ -x /usr/bin/oneos-update ] || exit 0
        (
            sleep 5
            exec /usr/bin/oneos-update --auto
        ) >/dev/null 2>&1 &
        ;;
esac
EOF
chmod 0755 "${ROOTFS}/etc/NetworkManager/dispatcher.d/90-oneos-ota"

# Seed initial OTA commit & source-hash baseline so installed systems know their ISO version.
_oneos_sha="$(git -C "${PROJECT_DIR}" rev-parse HEAD 2>/dev/null || true)"
_oneos_shell_hash="$(
    cd "${PROJECT_DIR}" && {
        find crates -path '*/target' -prune -o -type f -print
        [ -f Cargo.toml ] && printf '%s\n' Cargo.toml
        [ -f Cargo.lock ] && printf '%s\n' Cargo.lock
        [ -f patches/eon-frame-labwc.patch ] && printf '%s\n' patches/eon-frame-labwc.patch
    } | LC_ALL=C sort | xargs sha256sum | sha256sum | awk '{print $1}'
)"
_oneos_logo_hash="$(sha256sum "${PROJECT_DIR}/Logo.png" 2>/dev/null | awk '{print $1}' || true)"
_eon_connect_sha="$(git -C "${PROJECT_DIR}/../EON-connect" rev-parse HEAD 2>/dev/null || true)"
_eon_music_sha="$(git -C "${PROJECT_DIR}/../EON-music" rev-parse HEAD 2>/dev/null || true)"
_oneos_sync_ts="$(date -u '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null || echo initial)"
cat > "${ROOTFS}/var/lib/oneos-update/state" <<EOF
ONEOS_REPO_SHA='${_oneos_sha}'
ONEOS_SHELL_HASH='${_oneos_shell_hash}'
ONEOS_WANTED_SHELL_HASH='${_oneos_shell_hash}'
EON_CONNECT_SHA='${_eon_connect_sha}'
EON_MUSIC_SHA='${_eon_music_sha}'
ONEOS_LOGO_HASH='${_oneos_logo_hash}'
ONEOS_LAST_SYNC='${_oneos_sync_ts}'
EON_LAST_SYNC='${_oneos_sync_ts}'
EOF
chmod 0644 "${ROOTFS}/var/lib/oneos-update/state"

# ---------------------------------------------------------------------------
# 3. Wallpapers & Default OneOS User Configurations (/etc/skel & /home/one)
# ---------------------------------------------------------------------------
step "02.3: Installing OneOS wallpapers and seeding default user configs"

mkdir -p \
    "${ROOTFS}/usr/share/backgrounds/oneos" \
    "${ROOTFS}/usr/share/backgrounds/eon" \
    "${ROOTFS}/usr/share/gnome-background-properties"
cp -a "${PROJECT_DIR}/wallpapers/." "${ROOTFS}/usr/share/backgrounds/eon/"
if [ -f "${ROOTFS}/usr/share/backgrounds/eon/1.png" ]; then
    ln -sfn /usr/share/backgrounds/eon/1.png "${ROOTFS}/usr/share/backgrounds/oneos/default.png"
elif [ -f "${PROJECT_DIR}/assets/wallpapers/default.png" ]; then
    install -m 0644 "${PROJECT_DIR}/assets/wallpapers/default.png" "${ROOTFS}/usr/share/backgrounds/oneos/default.png"
fi

seed_oneos_config() {
    local cfg_root="$1"
    mkdir -p \
        "${cfg_root}/labwc" \
        "${cfg_root}/gtk-3.0" \
        "${cfg_root}/gtk-4.0" \
        "${cfg_root}/org.gnome.Ptyxis" \
        "${cfg_root}/xdg-desktop-portal" \
        "${cfg_root}/eon-de"

    install -m 0644 "${PROJECT_DIR}/config/labwc/rc.xml" "${cfg_root}/labwc/rc.xml"
    install -m 0755 "${PROJECT_DIR}/config/labwc/autostart" "${cfg_root}/labwc/autostart"
    install -m 0644 "${PROJECT_DIR}/config/labwc/themerc-override" "${cfg_root}/labwc/themerc-override"
    install -m 0644 "${PROJECT_DIR}/config/gtk-3.0/settings.ini" "${cfg_root}/gtk-3.0/settings.ini"
    install -m 0644 "${PROJECT_DIR}/config/gtk-3.0/gtk.css" "${cfg_root}/gtk-3.0/gtk.css"
    install -m 0644 "${PROJECT_DIR}/config/gtk-4.0/settings.ini" "${cfg_root}/gtk-4.0/settings.ini"
    install -m 0644 "${PROJECT_DIR}/config/gtk-4.0/gtk.css" "${cfg_root}/gtk-4.0/gtk.css"
    install -m 0644 "${PROJECT_DIR}/config/gtk-4.0/accent.css" "${cfg_root}/gtk-4.0/accent.css"
    if [ -f "${PROJECT_DIR}/config/org.gnome.Ptyxis/session.gvariant" ]; then
        install -m 0644 "${PROJECT_DIR}/config/org.gnome.Ptyxis/session.gvariant" \
            "${cfg_root}/org.gnome.Ptyxis/session.gvariant"
    fi
    install -m 0644 "${PROJECT_DIR}/config/xdg-desktop-portal/portals.conf" \
        "${cfg_root}/xdg-desktop-portal/portals.conf"
    install -m 0644 "${PROJECT_DIR}/config/mimeapps.list" "${cfg_root}/mimeapps.list"
}

seed_oneos_config "${ROOTFS}/etc/skel/.config"
cat > "${ROOTFS}/etc/skel/.config/user-dirs.dirs" <<'EOF'
XDG_DESKTOP_DIR="$HOME/Desktop"
XDG_DOWNLOAD_DIR="$HOME/Downloads"
XDG_TEMPLATES_DIR="$HOME/Templates"
XDG_PUBLICSHARE_DIR="$HOME/Public"
XDG_DOCUMENTS_DIR="$HOME/Documents"
XDG_MUSIC_DIR="$HOME/Music"
XDG_PICTURES_DIR="$HOME/Pictures"
XDG_VIDEOS_DIR="$HOME/Videos"
EOF
chmod 0644 "${ROOTFS}/etc/skel/.config/user-dirs.dirs"
touch "${ROOTFS}/etc/skel/.hushlogin"

if [ -d "${ROOTFS}/home/one" ]; then
    seed_oneos_config "${ROOTFS}/home/one/.config"
    cp "${ROOTFS}/etc/skel/.config/user-dirs.dirs" "${ROOTFS}/home/one/.config/user-dirs.dirs"
    touch "${ROOTFS}/home/one/.hushlogin"
    chroot_exec chown -R one:one /home/one/.config /home/one/.hushlogin
    chroot_exec su -s /bin/sh one -c 'HOME=/home/one xdg-user-dirs-update' >/dev/null 2>&1 || true
fi

mkdir -p "${ROOTFS}/usr/share/xdg-desktop-portal" "${ROOTFS}/etc/wireplumber/wireplumber.conf.d"
install -m 0644 "${PROJECT_DIR}/config/xdg-desktop-portal/portals.conf" \
    "${ROOTFS}/usr/share/xdg-desktop-portal/oneos-portals.conf"
install -m 0644 "${PROJECT_DIR}/config/xdg-desktop-portal/portals.conf" \
    "${ROOTFS}/usr/share/xdg-desktop-portal/portals.conf"
install -m 0644 "${PROJECT_DIR}/config/wireplumber/wireplumber.conf.d/51-eon-bluetooth-hfp.conf" \
    "${ROOTFS}/etc/wireplumber/wireplumber.conf.d/51-eon-bluetooth-hfp.conf"

touch "${ROOTFS}/etc/environment"
sed -i '/^GTK_THEME=/d' "${ROOTFS}/etc/environment"
for kv in \
    'XDG_SESSION_TYPE=wayland' \
    'XDG_CURRENT_DESKTOP=OneOS:wlroots' \
    'XDG_DATA_DIRS=/var/lib/flatpak/exports/share:/usr/local/share:/usr/share' \
    'MOZ_ENABLE_WAYLAND=1' \
    'XCURSOR_THEME=breeze_cursors' \
    'XCURSOR_SIZE=20' \
    'LIBSEAT_BACKEND=logind' \
    'AMD_VULKAN_ICD=RADV' \
    'RUST_MIN_STACK=8388608'; do
    key="${kv%%=*}"
    if grep -q "^${key}=" "${ROOTFS}/etc/environment"; then
        sed -i "s|^${key}=.*|${kv}|" "${ROOTFS}/etc/environment"
    else
        printf '%s\n' "$kv" >> "${ROOTFS}/etc/environment"
    fi
done

# ---------------------------------------------------------------------------
# 4. Installer, App Debranding, OS Identity & Flathub Setup
# ---------------------------------------------------------------------------
step "02.4: Installing OneOS installer, Flathub remote, and /etc/os-release"

INSTALLER_SRC="${PROJECT_DIR}/installer"
if [ -d "$INSTALLER_SRC" ]; then
    mkdir -p \
        "${ROOTFS}/usr/share/eon-installer" \
        "${ROOTFS}/usr/share/polkit-1/actions" \
        "${ROOTFS}/etc/polkit-1/rules.d" \
        "${ROOTFS}/usr/share/applications"

    install -m 0755 "${INSTALLER_SRC}/eon-installer" "${ROOTFS}/usr/bin/eon-installer"
    install -m 0755 "${INSTALLER_SRC}/eon-install-backend" "${ROOTFS}/usr/libexec/eon-install-backend"
    install -m 0644 "${INSTALLER_SRC}/style.css" "${ROOTFS}/usr/share/eon-installer/style.css"
    install -m 0644 "${INSTALLER_SRC}/org.eonos.installer.policy" "${ROOTFS}/usr/share/polkit-1/actions/org.eonos.installer.policy"
    install -m 0644 "${INSTALLER_SRC}/52-eon-installer.rules" "${ROOTFS}/etc/polkit-1/rules.d/52-eon-installer.rules"
    install -m 0644 "${INSTALLER_SRC}/eon-installer.desktop" "${ROOTFS}/usr/share/applications/eon-installer.desktop"
fi

if chroot_exec command -v flatpak >/dev/null 2>&1; then
    chroot_exec dbus-run-session -- \
        flatpak remote-add --if-not-exists --system flathub https://dl.flathub.org/repo/flathub.flatpakrepo >/dev/null 2>&1 || true
fi

if [ -f "${PROJECT_DIR}/scripts/debrand-apps.py" ] && command -v python3 >/dev/null 2>&1; then
    python3 "${PROJECT_DIR}/scripts/debrand-apps.py" \
        "${ROOTFS}/usr/share/applications" \
        "${ROOTFS}/usr/share/applications"
fi

if chroot_exec command -v update-desktop-database >/dev/null 2>&1; then
    chroot_exec update-desktop-database /usr/share/applications || true
fi
chroot_exec gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true

for ff_cfg in "${ROOTFS}/etc/xdg/fastfetch/config.jsonc" "${ROOTFS}/etc/fastfetch/config.jsonc"; do
    [ -f "$ff_cfg" ] || continue
    sed -i 's|^[[:space:]]*"de",[[:space:]]*$|    {"type": "de", "format": "OneOS Home"},|' "$ff_cfg"
    sed -i 's|^[[:space:]]*"wm",[[:space:]]*$|    {"type": "wm", "format": "EON Frame (Wayland)"},|' "$ff_cfg"
done

rm -f "${ROOTFS}/etc/os-release"
cat > "${ROOTFS}/etc/os-release" <<'EOF'
NAME="OneOS"
PRETTY_NAME="OneOS"
ID=oneos
ID_LIKE=alpine
VERSION_ID=1.0
VARIANT="OneOS Shell"
VARIANT_ID=oneos
LOGO=eon-os-logo
EOF
chmod 0644 "${ROOTFS}/etc/os-release"

# ---------------------------------------------------------------------------
# 5. Lock Down apk (Flatpak-Only User Applications Policy)
# ---------------------------------------------------------------------------
step "02.5: Enforcing Flatpak-only user app policy (locking /sbin/apk)"

if [ -f "${ROOTFS}/sbin/apk" ]; then
    chown 0:0 "${ROOTFS}/sbin/apk"
    chmod 0700 "${ROOTFS}/sbin/apk"
fi

mkdir -p "${ROOTFS}/etc/doas.d"
touch "${ROOTFS}/etc/doas.d/doas.conf"
chmod 0600 "${ROOTFS}/etc/doas.d/doas.conf"
grep -vE '^deny :wheel cmd (/sbin/)?apk$' "${ROOTFS}/etc/doas.d/doas.conf" > "${ROOTFS}/etc/doas.d/doas.conf.tmp" || true
{
    cat "${ROOTFS}/etc/doas.d/doas.conf.tmp"
    printf 'deny :wheel cmd apk\n'
    printf 'deny :wheel cmd /sbin/apk\n'
} > "${ROOTFS}/etc/doas.d/doas.conf"
rm -f "${ROOTFS}/etc/doas.d/doas.conf.tmp"
chmod 0400 "${ROOTFS}/etc/doas.d/doas.conf"
chroot_exec doas -C /etc/doas.d/doas.conf

mkdir -p "${ROOTFS}/usr/local/bin"
cat > "${ROOTFS}/usr/local/bin/apk" <<'EOF'
#!/bin/sh
echo "OneOS: User package installs via apk are disabled." >&2
echo "Please install apps via Flatpak instead:" >&2
echo "  flatpak install flathub <app-id>" >&2
echo "or open Software (Flatpak Store) from the home screen." >&2
exit 1
EOF
chmod 0755 "${ROOTFS}/usr/local/bin/apk"

log "Stage 02 (OneOS edition) complete."
