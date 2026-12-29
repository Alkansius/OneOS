#!/bin/sh
# OneOS System & GitHub OTA Updater.
# Syncs OneOS configs, scripts, themes, greeter, Plymouth splash logo, and
# verified prebuilt Alpine 3.25 (musl) binaries from GitHub (ota-latest), and
# upgrades Alpine system packages via locked /sbin/apk (rebuilding disk
# initramfs automatically on kernel or splash changes).

set -eu

REPO_SLUG="Alkansius/OneOS"
CONNECT_REPO_SLUG="Alkansius/EON-Connect"
MUSIC_REPO_SLUG="Alkansius/EON-Music"
BRANCH="main"
STATE_DIR="/var/lib/oneos-update"
STATE_FILE="${STATE_DIR}/state"
LOG_FILE="/var/log/oneos-update.log"
LOCK_FILE="/run/oneos-update.lock"
APK_BIN="/sbin/apk"

AUTO_MODE=0
CHECK_ONLY=0
SKIP_APK=0
SKIP_FLATPAK=0
SKIP_BINS=0
NO_RESTART=0
FORCE=0
PAUSE_END=0
FROM_DIR=""

usage() {
    cat <<'EOF'
Usage: oneos-update [OPTIONS]

Check for and install OneOS updates from GitHub (configs, scripts, prebuilt
musl binaries) and Alpine Linux system packages (/sbin/apk).

Options:
  --check            Check for available updates without installing
  --auto             Background OTA mode (disk-installed systems only)
  --from-dir <DIR>   Install prebuilt musl binaries from local directory DIR
  --no-apk           Skip Alpine /sbin/apk system package upgrade
  --no-flatpak       Legacy no-op (Flatpak has been removed from OneOS)
  --no-bins          Skip updating OneOS / EON Connect / EON Music binaries
  --no-restart       Do not reload oneos-home / eon-connect after updating
  --pause            Wait for Enter before exiting (used by Settings / shortcut)
  --force            Re-sync GitHub snapshot even if commit matches state,
                     and bypass /etc/alpine-release check
  -h, --help         Show this help message and exit
EOF
}

log() {
    msg="[oneos-update] $(date '+%Y-%m-%d %H:%M:%S' 2>/dev/null || echo 'now') $*"
    printf '%s\n' "$msg"
    if [ "$AUTO_MODE" -eq 1 ] && [ -w "$(dirname "$LOG_FILE")" ] 2>/dev/null; then
        printf '%s\n' "$msg" >> "$LOG_FILE" 2>/dev/null || true
    fi
}

die() {
    printf '[oneos-update] ERROR: %s\n' "$*" >&2
    exit 1
}

while [ $# -gt 0 ]; do
    case "$1" in
        --check)
            CHECK_ONLY=1
            shift
            ;;
        --auto)
            AUTO_MODE=1
            shift
            ;;
        --from-dir|--applets-from-dir)
            [ $# -ge 2 ] || die "$1 requires a directory path"
            FROM_DIR="$2"
            shift 2
            ;;
        --no-apk)
            SKIP_APK=1
            shift
            ;;
        --no-flatpak)
            SKIP_FLATPAK=1
            shift
            ;;
        --no-bins|--no-applets)
            SKIP_BINS=1
            shift
            ;;
        --no-restart)
            NO_RESTART=1
            shift
            ;;
        --pause)
            PAUSE_END=1
            shift
            ;;
        --force)
            FORCE=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            die "Unknown option: $1 (use --help for usage)"
            ;;
    esac
done

pause_if_requested() {
    if [ "$PAUSE_END" -eq 1 ]; then
        printf '\nPress Enter to close...'
        read -r _dummy || true
    fi
}

if [ "$FORCE" -ne 1 ] && [ ! -f /etc/alpine-release ]; then
    die "This updater targets installed OneOS / Alpine Linux systems (/etc/alpine-release not found)."
fi

is_installed_system() {
    if [ -f /etc/eon-installed ]; then
        return 0
    fi
    if [ -f /etc/alpine-release ] && [ ! -f /usr/share/applications/eon-installer.desktop ]; then
        return 0
    fi
    return 1
}

if [ "$AUTO_MODE" -eq 1 ] && [ "$FORCE" -ne 1 ]; then
    if ! is_installed_system; then
        exit 0
    fi
fi

if [ "$(id -u)" -eq 0 ]; then
    SUDO=""
elif command -v doas >/dev/null 2>&1; then
    SUDO="doas"
elif command -v sudo >/dev/null 2>&1; then
    SUDO="sudo"
else
    [ "$CHECK_ONLY" -eq 1 ] && SUDO="" || die "Root privileges required (doas or sudo)."
fi

if [ "$CHECK_ONLY" -eq 0 ] && [ "$FORCE" -ne 1 ] && [ "$(id -u)" -ne 0 ]; then
    set --
    [ "$AUTO_MODE" -eq 1 ] && set -- "$@" --auto
    [ "$SKIP_APK" -eq 1 ] && set -- "$@" --no-apk
    [ "$SKIP_FLATPAK" -eq 1 ] && set -- "$@" --no-flatpak
    [ "$SKIP_BINS" -eq 1 ] && set -- "$@" --no-bins
    [ "$NO_RESTART" -eq 1 ] && set -- "$@" --no-restart
    [ "$PAUSE_END" -eq 1 ] && set -- "$@" --pause
    [ -n "$FROM_DIR" ] && set -- "$@" --from-dir "$FROM_DIR"
    exec "$SUDO" "$0" "$@"
fi

load_state() {
    ONEOS_REPO_SHA=""
    ONEOS_SHELL_HASH=""
    ONEOS_WANTED_SHELL_HASH=""
    EON_CONNECT_SHA=""
    EON_MUSIC_SHA=""
    ONEOS_LOGO_HASH=""
    ONEOS_LAST_SYNC=""
    EON_LAST_SYNC=""
    if [ -f "$STATE_FILE" ]; then
        # shellcheck disable=SC1090
        . "$STATE_FILE" 2>/dev/null || true
    fi
}

save_state() {
    now_utc="$(date -u '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null || echo unknown)"
    mkdir -p "$STATE_DIR"
    cat > "${STATE_FILE}.tmp" <<EOF
ONEOS_REPO_SHA='${ONEOS_REPO_SHA}'
ONEOS_SHELL_HASH='${ONEOS_SHELL_HASH}'
ONEOS_WANTED_SHELL_HASH='${ONEOS_WANTED_SHELL_HASH}'
EON_CONNECT_SHA='${EON_CONNECT_SHA}'
EON_MUSIC_SHA='${EON_MUSIC_SHA}'
ONEOS_LOGO_HASH='${ONEOS_LOGO_HASH}'
ONEOS_LAST_SYNC='${now_utc}'
EON_LAST_SYNC='${now_utc}'
EOF
    chmod 0644 "${STATE_FILE}.tmp"
    mv "${STATE_FILE}.tmp" "$STATE_FILE"
}

fetch_repo_sha() {
    slug="$1"
    url="https://github.com/${slug}.git"
    sha=""
    if command -v curl >/dev/null 2>&1; then
        sha="$(curl -fsSL --connect-timeout 6 --max-time 15 \
            -H 'Accept: application/vnd.github.sha' \
            -H 'User-Agent: oneos-update' \
            "https://api.github.com/repos/${slug}/commits/${BRANCH}" 2>/dev/null | tr -dc '0-9a-fA-F' | cut -c1-40 || true)"
    fi
    if [ "${#sha}" -ne 40 ] && command -v git >/dev/null 2>&1; then
        sha="$(git ls-remote "$url" "refs/heads/${BRANCH}" 2>/dev/null | awk 'NR==1{print $1}' | cut -c1-40 || true)"
    fi
    if [ "${#sha}" -eq 40 ]; then
        printf '%s\n' "$sha"
        return 0
    fi
    return 1
}

check_not_glibc_binary() {
    bin_path="$1"
    if LC_ALL=C tr -cd '\n -~' < "$bin_path" | grep -Fq 'ld-linux-x86-64.so.2'; then
        return 1
    fi
    return 0
}

atomic_install_bin() {
    src_bin="$1"
    dst_bin="$2"
    [ -f "$src_bin" ] || return 1
    if ! check_not_glibc_binary "$src_bin"; then
        log "Rejected non-musl binary: $(basename "$src_bin")"
        return 1
    fi
    mkdir -p "$(dirname "$dst_bin")"
    cp -f "$src_bin" "${dst_bin}.new"
    chmod 0755 "${dst_bin}.new"
    mv -f "${dst_bin}.new" "$dst_bin"
}

compute_shell_src_hash() {
    root_dir="$1"
    if [ -d "${root_dir}/crates" ]; then
        (
            cd "$root_dir"
            {
                find crates -path '*/target' -prune -o -type f -print
                [ -f Cargo.toml ] && printf '%s\n' Cargo.toml
                [ -f Cargo.lock ] && printf '%s\n' Cargo.lock
                [ -f patches/eon-frame-labwc.patch ] && printf '%s\n' patches/eon-frame-labwc.patch
            } | LC_ALL=C sort | xargs sha256sum | sha256sum | awk '{print $1}'
        )
    fi
}

notify_desktop() {
    title="$1"
    body="$2"
    command -v notify-send >/dev/null 2>&1 || return 0
    for bus in /run/user/*/bus; do
        [ -S "$bus" ] || continue
        uid="$(basename "$(dirname "$bus")")"
        user_name="$(awk -F: -v u="$uid" '$3 == u { print $1; exit }' /etc/passwd 2>/dev/null || true)"
        [ -n "$user_name" ] || continue
        env ONEOS_N_TITLE="$title" ONEOS_N_BODY="$body" \
            su -s /bin/sh "$user_name" -c \
            "DBUS_SESSION_BUS_ADDRESS='unix:path=${bus}' notify-send -a 'OneOS' -i system-software-update -- \"\$ONEOS_N_TITLE\" \"\$ONEOS_N_BODY\"" \
            >/dev/null 2>&1 || true
    done
}

download_verified_ota_bundle() {
    slug="$1"
    tarball_name="$2"
    dest_dir="$3"
    mkdir -p "$dest_dir"
    base_dl="https://github.com/${slug}/releases/download/ota-latest"

    curl -fsSL --connect-timeout 8 --max-time 180 \
        "${base_dl}/${tarball_name}" -o "${dest_dir}/bundle.tar.gz" 2>/dev/null || return 1
    curl -fsSL --connect-timeout 8 --max-time 30 \
        "${base_dl}/${tarball_name}.sha256" -o "${dest_dir}/bundle.sha256" 2>/dev/null || return 1

    exp_sha="$(awk 'NR==1{print $1}' "${dest_dir}/bundle.sha256")"
    act_sha="$(sha256sum "${dest_dir}/bundle.tar.gz" | awk '{print $1}')"
    if [ -z "$exp_sha" ] || [ "$exp_sha" != "$act_sha" ]; then
        log "SHA-256 verification failed for ${tarball_name}."
        return 1
    fi
    mkdir -p "${dest_dir}/unpack"
    tar -xzf "${dest_dir}/bundle.tar.gz" -C "${dest_dir}/unpack" || return 1
    return 0
}

install_oneos_bins_from_dir() {
    dir="$1"
    installed_any=0
    if [ -f "${dir}/eon-frame" ] || [ -f "${dir}/labwc" ]; then
        fsrc="${dir}/eon-frame"
        [ -f "$fsrc" ] || fsrc="${dir}/labwc"
        if atomic_install_bin "$fsrc" /usr/bin/eon-frame; then
            ln -sfn eon-frame /usr/bin/labwc
            NEED_REBOOT=1
            installed_any=1
        fi
    fi
    if [ -f "${dir}/oneos-home" ]; then
        if atomic_install_bin "${dir}/oneos-home" /usr/bin/oneos-home; then
            NEED_SHELL_RELOAD=1
            installed_any=1
        fi
    fi
    for b in eon-settings eon-phone; do
        if [ -f "${dir}/${b}" ]; then
            if atomic_install_bin "${dir}/${b}" "/usr/bin/${b}"; then
                installed_any=1
            fi
        fi
    done
    if [ -f "${dir}/eon-connect" ]; then
        if atomic_install_bin "${dir}/eon-connect" /usr/bin/eon-connect; then
            NEED_SHELL_RELOAD=1
            installed_any=1
        fi
    fi
    if [ -f "${dir}/eon-music" ]; then
        if atomic_install_bin "${dir}/eon-music" /usr/bin/eon-music; then
            ln -sfn eon-music /usr/bin/amberol
            installed_any=1
        fi
    fi
    if [ -f "${dir}/amberol.gresource" ]; then
        mkdir -p /usr/share/amberol
        install -m 0644 "${dir}/amberol.gresource" /usr/share/amberol/amberol.gresource
        installed_any=1
    fi
    [ "$installed_any" -eq 1 ]
}

sync_oneos_files_from_repo() {
    src="$1"
    mkdir -p \
        /usr/bin \
        /usr/libexec \
        /usr/share/applications \
        /usr/share/icons/hicolor/scalable/apps \
        /usr/share/themes/EON-Dark/labwc \
        /usr/share/eon-greeter \
        /usr/share/xdg-desktop-portal \
        /etc/wireplumber/wireplumber.conf.d

    # Self-update updater script and keep eon-update compatibility symlink
    if [ -f "${src}/scripts/oneos-update.sh" ]; then
        cp -f "${src}/scripts/oneos-update.sh" /usr/bin/oneos-update.new
        chmod 0755 /usr/bin/oneos-update.new
        mv -f /usr/bin/oneos-update.new /usr/bin/oneos-update
        ln -sfn oneos-update /usr/bin/eon-update
    fi

    # Helper scripts & session wrappers
    for s in eon-screenshot eon-idle-apply eon-auto-scale eon-lock-screen; do
        [ -f "${src}/scripts/${s}" ] && install -m 0755 "${src}/scripts/${s}" "/usr/bin/${s}"
    done
    ln -sfn /usr/bin/eon-lock-screen /usr/libexec/eon-lock-screen

    if [ -f "${src}/scripts/oneos-start" ]; then
        install -m 0755 "${src}/scripts/oneos-start" /usr/libexec/oneos-start
    fi
    if [ -f "${src}/scripts/eon-greeter-start" ]; then
        install -m 0755 "${src}/scripts/eon-greeter-start" /usr/libexec/eon-greeter-start
        sed -i 's|/usr/libexec/eon-start-de|/usr/libexec/oneos-start|g' /usr/libexec/eon-greeter-start 2>/dev/null || true
    fi

    # Greeter & login/lock screen theme
    if [ -d "${src}/greeter" ]; then
        [ -f "${src}/greeter/eon-greeter" ] && install -m 0755 "${src}/greeter/eon-greeter" /usr/libexec/eon-greeter
        [ -f "${src}/greeter/style.css" ] && install -m 0644 "${src}/greeter/style.css" /usr/share/eon-greeter/style.css
    fi

    # Theme, desktop entries & icons
    [ -d "${src}/share/themes/EON-Dark/labwc" ] && cp -af "${src}/share/themes/EON-Dark/labwc/." /usr/share/themes/EON-Dark/labwc/
    for d in "${src}/share/applications/"*.desktop; do
        [ -f "$d" ] || continue
        install -m 0644 "$d" "/usr/share/applications/$(basename "$d")"
    done
    for ic in "${src}/share/icons/hicolor/scalable/apps/"*.svg; do
        [ -f "$ic" ] || continue
        install -m 0644 "$ic" "/usr/share/icons/hicolor/scalable/apps/$(basename "$ic")"
    done

    # Firefox defaults (Native Wayland + VA-API + low-RAM tuning for old/weak hardware)
    if [ -d "${src}/config/firefox" ]; then
        mkdir -p /usr/lib/firefox/distribution /usr/lib/firefox/browser/defaults/preferences
        [ -f "${src}/config/firefox/policies.json" ] && install -m 0644 "${src}/config/firefox/policies.json" /usr/lib/firefox/distribution/policies.json
        [ -f "${src}/config/firefox/oneos-prefs.js" ] && install -m 0644 "${src}/config/firefox/oneos-prefs.js" /usr/lib/firefox/browser/defaults/preferences/oneos.js
    fi

    # Remove stale Flatpak & Chromium policy files on upgraded systems
    rm -f /etc/polkit-1/rules.d/50-flatpak.rules /etc/chromium/policies/managed/oneos.json
    if [ -f /etc/environment ]; then
        sed -i 's|/var/lib/flatpak/exports/share:||g' /etc/environment 2>/dev/null || true
    fi

    # Keep /usr/local/bin/apk guard wrapper aligned with pure native Alpine OTA policy
    mkdir -p /usr/local/bin
    cat > /usr/local/bin/apk <<'EOF_APK_GUARD'
#!/bin/sh
echo "OneOS: Direct user package installs via apk are disabled." >&2
echo "OneOS uses a curated native Alpine app set managed via OTA updates." >&2
echo "To update the system, run:" >&2
echo "  doas oneos-update" >&2
echo "or open Settings -> System -> Update System." >&2
exit 1
EOF_APK_GUARD
    chmod 0755 /usr/local/bin/apk

    # Portals & WirePlumber Bluetooth HFP defaults
    if [ -f "${src}/config/xdg-desktop-portal/portals.conf" ]; then
        install -m 0644 "${src}/config/xdg-desktop-portal/portals.conf" /usr/share/xdg-desktop-portal/oneos-portals.conf
        install -m 0644 "${src}/config/xdg-desktop-portal/portals.conf" /usr/share/xdg-desktop-portal/portals.conf
    fi
    if [ -f "${src}/config/wireplumber/wireplumber.conf.d/51-eon-bluetooth-hfp.conf" ]; then
        install -m 0644 "${src}/config/wireplumber/wireplumber.conf.d/51-eon-bluetooth-hfp.conf" /etc/wireplumber/wireplumber.conf.d/51-eon-bluetooth-hfp.conf
    fi
    if [ -d "${src}/config/bluetooth" ]; then
        mkdir -p /etc/bluetooth
        bt_cfg_changed=0
        for bcfg in main.conf input.conf; do
            [ -f "${src}/config/bluetooth/${bcfg}" ] || continue
            if [ ! -f "/etc/bluetooth/${bcfg}" ] || ! cmp -s "${src}/config/bluetooth/${bcfg}" "/etc/bluetooth/${bcfg}"; then
                install -m 0644 "${src}/config/bluetooth/${bcfg}" "/etc/bluetooth/${bcfg}"
                bt_cfg_changed=1
            fi
        done
        if [ "$bt_cfg_changed" -eq 1 ] && [ -x /etc/init.d/bluetooth ] && command -v rc-service >/dev/null 2>&1; then
            rc-service bluetooth status >/dev/null 2>&1 && rc-service bluetooth restart >/dev/null 2>&1 || true
        fi
    fi
    if [ -f /etc/modules ]; then
        for bt_mod in uhid hidp rfcomm bnep; do
            grep -qx "$bt_mod" /etc/modules 2>/dev/null || printf '%s\n' "$bt_mod" >> /etc/modules
            command -v modprobe >/dev/null 2>&1 && modprobe -q "$bt_mod" 2>/dev/null || true
        done
    fi

    # Time/timezone D-Bus service
    if [ -f "${src}/services/eon-timedated/eon-timedated" ]; then
        mkdir -p /usr/share/dbus-1/system.d /usr/share/dbus-1/system-services /usr/share/polkit-1/actions /etc/init.d
        install -m 0755 "${src}/services/eon-timedated/eon-timedated" /usr/libexec/eon-timedated
        install -m 0644 "${src}/services/eon-timedated/org.freedesktop.timedate1.conf" /usr/share/dbus-1/system.d/org.freedesktop.timedate1.conf
        install -m 0644 "${src}/services/eon-timedated/org.freedesktop.timedate1.service" /usr/share/dbus-1/system-services/org.freedesktop.timedate1.service
        install -m 0644 "${src}/services/eon-timedated/org.freedesktop.timedate1.policy" /usr/share/polkit-1/actions/org.freedesktop.timedate1.policy
        install -m 0755 "${src}/services/eon-timedated/eon-timedated.initd" /etc/init.d/eon-timedated
    fi

    # Wallpapers
    if [ -d "${src}/wallpapers" ]; then
        mkdir -p /usr/share/backgrounds/eon /usr/share/backgrounds/oneos
        cp -af "${src}/wallpapers/." /usr/share/backgrounds/eon/
        if [ -f /usr/share/backgrounds/eon/1.png ]; then
            ln -sfn /usr/share/backgrounds/eon/1.png /usr/share/backgrounds/oneos/default.png
        fi
    fi

    # Plymouth boot/shutdown splash Logo.png (rebuild disk initramfs if changed)
    if [ -f "${src}/Logo.png" ] && [ -d /usr/share/plymouth/themes/eon-splash ]; then
        new_logo_hash="$(sha256sum "${src}/Logo.png" | awk '{print $1}')"
        if [ "$FORCE" -eq 1 ] || [ "$new_logo_hash" != "$ONEOS_LOGO_HASH" ]; then
            install -m 0644 "${src}/Logo.png" /usr/share/plymouth/themes/eon-splash/Logo.png
            ONEOS_LOGO_HASH="$new_logo_hash"
            NEED_INITRAMFS=1
            UPDATED_ITEMS="${UPDATED_ITEMS} boot-splash"
        fi
    fi

    # Sync safe system configs to /etc/skel and active home directories
    # (never overwrite user wallpaper, accent color, or display layouts).
    for cfg_root in /etc/skel/.config /home/*/.config; do
        [ -d "$cfg_root" ] || continue
        mkdir -p "${cfg_root}/labwc" "${cfg_root}/gtk-3.0" "${cfg_root}/gtk-4.0" "${cfg_root}/xdg-desktop-portal" "${cfg_root}/eon-de"
        [ -f "${src}/config/labwc/rc.xml" ] && install -m 0644 "${src}/config/labwc/rc.xml" "${cfg_root}/labwc/rc.xml"
        [ -f "${src}/config/labwc/autostart" ] && install -m 0755 "${src}/config/labwc/autostart" "${cfg_root}/labwc/autostart"
        [ -f "${src}/config/labwc/themerc-override" ] && install -m 0644 "${src}/config/labwc/themerc-override" "${cfg_root}/labwc/themerc-override"
        [ -f "${src}/config/gtk-3.0/gtk.css" ] && install -m 0644 "${src}/config/gtk-3.0/gtk.css" "${cfg_root}/gtk-3.0/gtk.css"
        [ -f "${src}/config/gtk-4.0/gtk.css" ] && install -m 0644 "${src}/config/gtk-4.0/gtk.css" "${cfg_root}/gtk-4.0/gtk.css"
        [ -f "${src}/config/xdg-desktop-portal/portals.conf" ] && install -m 0644 "${src}/config/xdg-desktop-portal/portals.conf" "${cfg_root}/xdg-desktop-portal/portals.conf"
        if [ "$cfg_root" = "/etc/skel/.config" ]; then
            [ -f "${src}/config/gtk-4.0/accent.css" ] && install -m 0644 "${src}/config/gtk-4.0/accent.css" "${cfg_root}/gtk-4.0/accent.css"
            [ -f "${src}/config/mimeapps.list" ] && install -m 0644 "${src}/config/mimeapps.list" "${cfg_root}/mimeapps.list"
            if [ -f "${src}/config/org.gnome.Ptyxis/session.gvariant" ]; then
                mkdir -p "${cfg_root}/org.gnome.Ptyxis"
                install -m 0644 "${src}/config/org.gnome.Ptyxis/session.gvariant" "${cfg_root}/org.gnome.Ptyxis/session.gvariant"
            fi
        else
            u="$(basename "$(dirname "$cfg_root")")"
            chown -R "${u}:${u}" "${cfg_root}/labwc" "${cfg_root}/gtk-3.0" "${cfg_root}/gtk-4.0" "${cfg_root}/xdg-desktop-portal" "${cfg_root}/eon-de" 2>/dev/null || true
        fi
    done

    # Migrate existing installs to pure native Alpine (drop Flatpak/GNOME Software/Chromium, ensure Firefox & legacy firmware).
    if [ -x "$APK_BIN" ]; then
        remove_pkgs=""
        for old_pkg in gnome-software-plugin-flatpak gnome-software flatpak chromium; do
            "$APK_BIN" info -e "$old_pkg" >/dev/null 2>&1 && remove_pkgs="${remove_pkgs} ${old_pkg}"
        done
        if [ -n "$remove_pkgs" ]; then
            log "Removing deprecated packages:${remove_pkgs}"
            # shellcheck disable=SC2086
            "$APK_BIN" del $remove_pkgs >/dev/null 2>&1 || true
        fi
        missing_pkgs=""
        for pkg in firefox linux-firmware-nvidia linux-firmware-ath9k_htc glycin-thumbnailer glycin-heif glycin-jxl ffmpegthumbnailer bubblewrap gnome-online-accounts gnome-control-center evolution-data-server htop bluez-btmon bluez-hid2hci pipewire-spa-bluez pulseaudio-utils; do
            "$APK_BIN" info -e "$pkg" >/dev/null 2>&1 || missing_pkgs="${missing_pkgs} ${pkg}"
        done
        if [ -n "$missing_pkgs" ]; then
            log "Installing missing native OneOS packages:${missing_pkgs}"
            # shellcheck disable=SC2086
            "$APK_BIN" add --no-cache $missing_pkgs >/dev/null 2>&1 || true
        fi
        chown 0:0 "$APK_BIN" 2>/dev/null || true
        chmod 0700 "$APK_BIN" 2>/dev/null || true
    fi

    if [ -f "${src}/scripts/debrand-apps.py" ] && command -v python3 >/dev/null 2>&1; then
        python3 "${src}/scripts/debrand-apps.py" /usr/share/applications /usr/share/applications >/dev/null 2>&1 || true
    fi

    # Migrate Chromium MIME associations to Firefox and ensure Google OAuth2 callback handlers stay mapped.
    for mfile in /etc/skel/.config/mimeapps.list /home/*/.config/mimeapps.list; do
        [ -f "$mfile" ] || continue
        sed -i 's/chromium\.desktop/firefox.desktop/g' "$mfile" 2>/dev/null || true
        for mline in \
            'x-scheme-handler/goa-oauth2=org.gnome.OnlineAccounts.OAuth2.desktop' \
            'x-scheme-handler/com.googleusercontent.apps.44438659992-7kgjeitenc16ssihbtdjbgguch7ju55s=org.gnome.OnlineAccounts.OAuth2.desktop'; do
            grep -qxF "$mline" "$mfile" 2>/dev/null || printf '%s\n' "$mline" >> "$mfile"
        done
        if [ "$mfile" != "/etc/skel/.config/mimeapps.list" ]; then
            u="$(basename "$(dirname "$(dirname "$mfile")")")"
            chown "${u}:${u}" "$mfile" 2>/dev/null || true
        fi
    done

    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
    command -v gtk4-update-icon-cache >/dev/null 2>&1 && gtk4-update-icon-cache -q -t -f /usr/share/icons/hicolor >/dev/null 2>&1 || true
    command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true

    # Ensure background hourly + NetworkManager online OTA triggers stay installed on disk systems.
    if is_installed_system; then
        mkdir -p /etc/periodic/hourly /etc/NetworkManager/dispatcher.d
        cat > /etc/periodic/hourly/oneos-ota-sync <<'EOF_CRON'
#!/bin/sh
[ -x /usr/bin/oneos-update ] || exit 0
exec /usr/bin/oneos-update --auto
EOF_CRON
        chmod 0755 /etc/periodic/hourly/oneos-ota-sync

        cat > /etc/NetworkManager/dispatcher.d/90-oneos-ota <<'EOF_NM'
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
EOF_NM
        chmod 0755 /etc/NetworkManager/dispatcher.d/90-oneos-ota

        if [ -x /etc/init.d/crond ] && command -v rc-update >/dev/null 2>&1; then
            rc-update add crond default >/dev/null 2>&1 || true
            rc-service crond status >/dev/null 2>&1 || rc-service crond start >/dev/null 2>&1 || true
        fi
    fi
}

reload_oneos_sessions() {
    command -v pgrep >/dev/null 2>&1 || return 0
    for rdir in /run/user/*; do
        [ -d "$rdir" ] || continue
        uid="$(basename "$rdir")"
        uname="$(awk -F: -v u="$uid" '$3 == u { print $1; exit }' /etc/passwd 2>/dev/null || true)"
        [ -n "$uname" ] || continue
        wsock=""
        for cand in "${rdir}"/wayland-*; do
            case "$cand" in *.lock) continue ;; esac
            if [ -S "$cand" ]; then
                wsock="$(basename "$cand")"
                break
            fi
        done
        [ -n "$wsock" ] || continue
        for comp in eon-frame labwc; do
            if pgrep -u "$uname" -x "$comp" >/dev/null 2>&1; then
                # Reload updated labwc rc.xml / theme live without closing windows.
                pkill -HUP -u "$uname" -x "$comp" >/dev/null 2>&1 || true
            fi
        done
        for svc in oneos-home eon-connect; do
            if pgrep -u "$uname" -x "$svc" >/dev/null 2>&1; then
                # Terminate cleanly; config/labwc/autostart respawns updated instance automatically.
                pkill -u "$uname" -x "$svc" >/dev/null 2>&1 || true
            fi
        done
    done
}

load_state

if [ "$CHECK_ONLY" -eq 1 ]; then
    printf 'OneOS edition             : OneOS (Alpine 3.25 / Wayland)\n'
    printf 'Installed OneOS commit    : %s\n' "${ONEOS_REPO_SHA:-none}"
    if r_os="$(fetch_repo_sha "$REPO_SLUG")"; then
        printf 'GitHub OneOS commit       : %s (%s)\n' "$r_os" "$([ "$r_os" != "$ONEOS_REPO_SHA" ] && echo 'UPDATE AVAILABLE' || echo 'up to date')"
    else
        printf 'GitHub OneOS commit       : unreachable (offline)\n'
    fi
    printf 'Installed EON Connect     : %s\n' "${EON_CONNECT_SHA:-none}"
    if r_co="$(fetch_repo_sha "$CONNECT_REPO_SLUG")"; then
        printf 'GitHub EON Connect        : %s (%s)\n' "$r_co" "$([ "$r_co" != "$EON_CONNECT_SHA" ] && echo 'UPDATE AVAILABLE' || echo 'up to date')"
    fi
    printf 'Installed EON Music       : %s\n' "${EON_MUSIC_SHA:-none}"
    if r_mu="$(fetch_repo_sha "$MUSIC_REPO_SLUG")"; then
        printf 'GitHub EON Music          : %s (%s)\n' "$r_mu" "$([ "$r_mu" != "$EON_MUSIC_SHA" ] && echo 'UPDATE AVAILABLE' || echo 'up to date')"
    fi
    if [ "$SKIP_APK" -eq 0 ]; then
        if [ "$(id -u)" -eq 0 ] && [ -x "$APK_BIN" ]; then
            printf '\nAlpine system pending updates:\n'
            "$APK_BIN" upgrade --simulate --available 2>/dev/null || true
        else
            printf '\nAlpine system updates: checked automatically with root privileges during Update System.\n'
        fi
    fi
    pause_if_requested
    exit 0
fi

mkdir -p /run "$STATE_DIR"
exec 9>"$LOCK_FILE"
if ! flock -n 9; then
    log "Another oneos-update instance is already running; exiting."
    exit 0
fi

WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT INT TERM

UPDATED_ITEMS=""
NEED_SHELL_RELOAD=0
NEED_INITRAMFS=0
NEED_REBOOT=0

# 1. Optional local prebuilt directory override
if [ -n "$FROM_DIR" ]; then
    log "Installing local OneOS binaries from ${FROM_DIR}..."
    if install_oneos_bins_from_dir "$FROM_DIR"; then
        UPDATED_ITEMS="${UPDATED_ITEMS} oneos(local)"
    fi
fi

# 2. Sync OneOS repository configs, scripts, themes, greeter & splash logo
if r_os="$(fetch_repo_sha "$REPO_SLUG")"; then
    if [ "$FORCE" -eq 1 ] || [ "$r_os" != "$ONEOS_REPO_SHA" ]; then
        log "Fetching OneOS snapshot (${r_os})..."
        if curl -fsSL --connect-timeout 8 --max-time 120 "https://codeload.github.com/${REPO_SLUG}/tar.gz/${r_os}" -o "${WORK_DIR}/oneos.tar.gz"; then
            mkdir -p "${WORK_DIR}/oneos-src"
            tar -xzf "${WORK_DIR}/oneos.tar.gz" -C "${WORK_DIR}/oneos-src" --strip-components=1
            sync_oneos_files_from_repo "${WORK_DIR}/oneos-src"
            ONEOS_WANTED_SHELL_HASH="$(compute_shell_src_hash "${WORK_DIR}/oneos-src")"
            ONEOS_REPO_SHA="$r_os"
            NEED_SHELL_RELOAD=1
            UPDATED_ITEMS="${UPDATED_ITEMS} configs"
            save_state
        else
            log "Failed to download OneOS snapshot; continuing with remaining checks."
        fi
    else
        log "OneOS configs already at latest commit (${r_os})."
    fi

    # 3. Sync prebuilt OneOS musl OTA bundle (oneos-home, eon-settings, eon-phone, eon-frame)
    if [ "$SKIP_BINS" -eq 0 ] && [ -z "$FROM_DIR" ]; then
        if [ "$FORCE" -eq 1 ] || [ -z "$ONEOS_SHELL_HASH" ] || [ "$ONEOS_WANTED_SHELL_HASH" != "$ONEOS_SHELL_HASH" ]; then
            log "Checking prebuilt OneOS OTA bundle (ota-latest)..."
            if download_verified_ota_bundle "$REPO_SLUG" "oneos-shell-x86_64-musl.tar.gz" "${WORK_DIR}/ota-oneos"; then
                b_hash="$(tr -d '[:space:]' < "${WORK_DIR}/ota-oneos/unpack/oneos-src.sha256" 2>/dev/null || true)"
                if [ -z "$ONEOS_WANTED_SHELL_HASH" ] || [ -z "$b_hash" ] || [ "$b_hash" = "$ONEOS_WANTED_SHELL_HASH" ] || [ "$FORCE" -eq 1 ]; then
                    if install_oneos_bins_from_dir "${WORK_DIR}/ota-oneos/unpack"; then
                        ONEOS_SHELL_HASH="${b_hash:-$ONEOS_WANTED_SHELL_HASH}"
                        UPDATED_ITEMS="${UPDATED_ITEMS} oneos-shell"
                        save_state
                    fi
                else
                    log "OneOS OTA bundle still building on GitHub Actions; will retry automatically."
                fi
            else
                log "Prebuilt OneOS OTA bundle not yet available (ota-latest)."
            fi
        fi
    fi
else
    log "GitHub unreachable (offline); skipping OneOS repo sync."
fi

# 4. Sync optional companion prebuilt musl OTA bundles (EON Connect & EON Music)
if [ "$SKIP_BINS" -eq 0 ] && [ -z "$FROM_DIR" ]; then
    if r_co="$(fetch_repo_sha "$CONNECT_REPO_SLUG")"; then
        if [ "$FORCE" -eq 1 ] || [ "$r_co" != "$EON_CONNECT_SHA" ]; then
            log "Checking prebuilt EON Connect OTA bundle (ota-latest)..."
            if download_verified_ota_bundle "$CONNECT_REPO_SLUG" "eon-connect-x86_64-musl.tar.gz" "${WORK_DIR}/ota-connect"; then
                co_commit="$(tr -d '[:space:]' < "${WORK_DIR}/ota-connect/unpack/bundle-commit.txt" 2>/dev/null || true)"
                if [ "$FORCE" -eq 1 ] || [ -z "$co_commit" ] || [ "$co_commit" = "$r_co" ]; then
                    if install_oneos_bins_from_dir "${WORK_DIR}/ota-connect/unpack"; then
                        EON_CONNECT_SHA="$r_co"
                        UPDATED_ITEMS="${UPDATED_ITEMS} eon-connect"
                        save_state
                    fi
                else
                    log "EON Connect OTA bundle still building on GitHub Actions; will retry automatically."
                fi
            fi
        fi
    fi
    if r_mu="$(fetch_repo_sha "$MUSIC_REPO_SLUG")"; then
        if [ "$FORCE" -eq 1 ] || [ "$r_mu" != "$EON_MUSIC_SHA" ]; then
            log "Checking prebuilt EON Music OTA bundle (ota-latest)..."
            if download_verified_ota_bundle "$MUSIC_REPO_SLUG" "eon-music-x86_64-musl.tar.gz" "${WORK_DIR}/ota-music"; then
                mu_commit="$(tr -d '[:space:]' < "${WORK_DIR}/ota-music/unpack/bundle-commit.txt" 2>/dev/null || true)"
                if [ "$FORCE" -eq 1 ] || [ -z "$mu_commit" ] || [ "$mu_commit" = "$r_mu" ]; then
                    if install_oneos_bins_from_dir "${WORK_DIR}/ota-music/unpack"; then
                        EON_MUSIC_SHA="$r_mu"
                        UPDATED_ITEMS="${UPDATED_ITEMS} eon-music"
                        save_state
                    fi
                else
                    log "EON Music OTA bundle still building on GitHub Actions; will retry automatically."
                fi
            fi
        fi
    fi
fi

# 5. Alpine Linux /sbin/apk system package upgrade + initramfs rebuild on kernel/splash updates
if [ "$SKIP_APK" -eq 0 ] && [ -x "$APK_BIN" ]; then
    # Keep `labwc` pinned to 0.20.3 (matching patched EON Frame commit 873a614 / wlroots0.20).
    if [ -f /etc/apk/world ] && grep -qx 'labwc' /etc/apk/world; then
        sed -i 's/^labwc$/labwc~0.20.3/' /etc/apk/world
    fi
    kmods_before="$(ls -1 /lib/modules 2>/dev/null | sort | tr '\n' ' ' || true)"
    log "Checking Alpine system updates..."
    if "$APK_BIN" update >/dev/null 2>&1; then
        apk_sim="$("$APK_BIN" upgrade --simulate --available 2>/dev/null || true)"
        if printf '%s\n' "$apk_sim" | grep -qE 'Upgrading|Installing|Replacing'; then
            log "Upgrading Alpine system packages..."
            "$APK_BIN" upgrade --available
            UPDATED_ITEMS="${UPDATED_ITEMS} apk-packages"
            kmods_after="$(ls -1 /lib/modules 2>/dev/null | sort | tr '\n' ' ' || true)"
            if [ "$kmods_before" != "$kmods_after" ]; then
                NEED_INITRAMFS=1
            fi
        else
            log "Alpine packages are up to date."
        fi
    fi
    # Ensure stock labwc never overwrites patched eon-frame symlink, and keep /sbin/apk locked down.
    if [ -x /usr/bin/eon-frame ]; then
        ln -sfn eon-frame /usr/bin/labwc
    fi
    chown 0:0 "$APK_BIN" 2>/dev/null || true
    chmod 0700 "$APK_BIN" 2>/dev/null || true
fi

if [ "$NEED_INITRAMFS" -eq 1 ] && [ -x /usr/share/mkinitfs/initramfs-eon-disk ] && command -v mkinitfs >/dev/null 2>&1; then
    latest_kver="$(ls -1t /lib/modules 2>/dev/null | head -n 1 || true)"
    if [ -n "$latest_kver" ]; then
        log "Regenerating /boot/initramfs-lts for ${latest_kver}..."
        mkinitfs -C zstd \
            -c /etc/mkinitfs/mkinitfs.conf \
            -i /usr/share/mkinitfs/initramfs-eon-disk \
            -o /boot/initramfs-lts \
            "$latest_kver"
        NEED_REBOOT=1
    fi
fi

# 6. Hot-reload updated session daemons
if [ "$NEED_SHELL_RELOAD" -eq 1 ] && [ "$NO_RESTART" -eq 0 ]; then
    log "Reloading OneOS session daemons..."
    reload_oneos_sessions
fi

if [ -n "$UPDATED_ITEMS" ]; then
    log "Updated:${UPDATED_ITEMS}"
    if [ "$NEED_REBOOT" -eq 1 ]; then
        notify_desktop "OneOS оновлено" "Оновлено систему (${UPDATED_ITEMS}). Перезавантажте ПК для застосування змін ядра, заставки або композитора."
    else
        notify_desktop "OneOS оновлено" "Встановлено оновлення:${UPDATED_ITEMS}."
    fi
else
    log "Everything is up to date."
fi

pause_if_requested
exit 0
