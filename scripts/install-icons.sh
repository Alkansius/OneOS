#!/usr/bin/env bash
# Install Fluent (including Fluent-dark & monochrome symbolic icons) into build/share/icons.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC_DIR="${ROOT_DIR}/icons/Fluent-icon-Eon-OS"
DEST_DIR="${1:-${ROOT_DIR}/build/share/icons}"
ICONS_REPO="https://github.com/Alkansius/Fluent-icon-Eon-OS.git"

if [ ! -x "${SRC_DIR}/install.sh" ]; then
    echo "[eon-de] Cloning Fluent-icon-Eon-OS..."
    mkdir -p "$(dirname "${SRC_DIR}")"
    rm -rf "${SRC_DIR}"
    git clone --depth 1 "${ICONS_REPO}" "${SRC_DIR}"
fi

mkdir -p "${DEST_DIR}"
echo "[eon-de] Installing Fluent icon theme into ${DEST_DIR}..."
(cd "${SRC_DIR}" && bash ./install.sh -d "${DEST_DIR}" -n Fluent)

if command -v gtk4-update-icon-cache >/dev/null 2>&1; then
    for d in "${DEST_DIR}"/Fluent*; do
        [ -f "${d}/index.theme" ] && gtk4-update-icon-cache -f -t "${d}" 2>/dev/null || true
    done
elif command -v gtk-update-icon-cache >/dev/null 2>&1; then
    for d in "${DEST_DIR}"/Fluent*; do
        [ -f "${d}/index.theme" ] && gtk-update-icon-cache -f -t "${d}" 2>/dev/null || true
    done
fi

echo "[eon-de] Installed icon themes:"
ls -1 "${DEST_DIR}" | grep '^Fluent'
