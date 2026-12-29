#!/usr/bin/env bash
# Launch OneOS (EON Frame + oneos-home) nested inside your current Wayland desktop.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if [ ! -f /etc/alpine-release ]; then
    exec "${SCRIPT_DIR}/dev-shell.sh" /workspace/scripts/run-nested.sh "$@"
fi

FRAME_BIN="/workspace/build/bin/eon-frame"
[ -x "${FRAME_BIN}" ] || FRAME_BIN="/workspace/build/bin/labwc"
if [ ! -x "${FRAME_BIN}" ]; then
    echo "[oneos] ERROR: ${FRAME_BIN} not found. Copy labwc from EON-DE/build/bin/ or build EON Frame." >&2
    exit 1
fi

for mod in oneos-home eon-settings eon-phone; do
    if [ ! -x "/workspace/build/bin/${mod}" ]; then
        echo "[oneos] ${mod} not built yet; building workspace..."
        /workspace/scripts/build-shell.sh
        break
    fi
done

if [ ! -f /workspace/build/share/icons/Fluent-dark/index.theme ] || [ ! -d /workspace/build/share/icons/Fluent-dark/scalable/apps ]; then
    echo "[oneos] Installing Fluent icon theme into build/share/icons..."
    /workspace/scripts/install-icons.sh
fi

if [ -f /workspace/scripts/debrand-apps.py ] && command -v python3 >/dev/null 2>&1; then
    mkdir -p /workspace/build/share/applications
    rm -f /workspace/build/share/applications/*.desktop
    python3 /workspace/scripts/debrand-apps.py /usr/share/applications /workspace/build/share/applications >/dev/null 2>&1 || true
fi

export XDG_RUNTIME_DIR="/tmp/oneos-runtime"
mkdir -p -m 700 "${XDG_RUNTIME_DIR}"
export PATH="/workspace/build/bin:/workspace/scripts:${PATH}"
export ONEOS_DEV=1
export XDG_SESSION_TYPE="wayland"
export XDG_CURRENT_DESKTOP="OneOS:wlroots"
export XDG_CONFIG_HOME="/workspace/config"
export XDG_DATA_DIRS="/workspace/share:/workspace/build/share:/usr/local/share:/usr/share"
export GSK_RENDERER="${GSK_RENDERER:-ngl}"
unset GTK_THEME
export MOZ_ENABLE_WAYLAND=1
if [ -z "${TZ:-}" ]; then
    if [ -f /usr/share/zoneinfo/Europe/Kyiv ]; then
        export TZ="Europe/Kyiv"
    else
        export TZ="EET-2EEST,M3.5.0/3,M10.5.0/4"
    fi
fi
export XKB_DEFAULT_LAYOUT="${XKB_DEFAULT_LAYOUT:-us,ua}"
export XKB_DEFAULT_OPTIONS="${XKB_DEFAULT_OPTIONS:-grp:win_space_toggle}"
export WLR_BACKENDS="${WLR_BACKENDS:-wayland}"
export WLR_WL_OUTPUTS="${WLR_WL_OUTPUTS:-1}"

if [ ! -S /run/dbus/system_bus_socket ] && [ -z "${DBUS_SYSTEM_BUS_ADDRESS:-}" ] \
    && command -v dbus-daemon >/dev/null 2>&1; then
    DEV_SYS_SOCK="${XDG_RUNTIME_DIR}/oneos-dev-system.sock"
    rm -f "${DEV_SYS_SOCK}"
    dbus-daemon --session --address="unix:path=${DEV_SYS_SOCK}" --fork >/dev/null 2>&1 || true
    export DBUS_SYSTEM_BUS_ADDRESS="unix:path=${DEV_SYS_SOCK}"
fi

if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ] && command -v dbus-run-session >/dev/null 2>&1; then
    exec dbus-run-session -- "${FRAME_BIN}" -C /workspace/config/labwc -t "OneOS (nested)" "$@"
fi

exec "${FRAME_BIN}" -C /workspace/config/labwc -t "OneOS (nested)" "$@"
