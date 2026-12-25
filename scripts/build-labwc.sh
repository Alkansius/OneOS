#!/usr/bin/env bash
# Build the cloned labwc compositor against Alpine 3.25 musl + wlroots 0.20.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"

if [ ! -f /etc/alpine-release ]; then
    exec "${SCRIPT_DIR}/dev-shell.sh" /workspace/scripts/build-labwc.sh "$@"
fi

LABWC_SRC="/workspace/labwc"
LABWC_BUILD="/workspace/build/labwc"
BIN_DIR="/workspace/build/bin"
LABWC_REPO="https://github.com/labwc/labwc.git"
LABWC_COMMIT="873a614cfe0556724131538b0377ba0c1da1711a"
LABWC_PATCH="/workspace/patches/eon-frame-labwc.patch"

if [ ! -f "${LABWC_SRC}/meson.build" ]; then
    echo "[oneos] Cloning upstream labwc (${LABWC_COMMIT:0:7}) and applying EON Frame patch..."
    rm -rf "${LABWC_SRC}"
    git clone --depth 1 --revision "${LABWC_COMMIT}" "${LABWC_REPO}" "${LABWC_SRC}" 2>/dev/null || {
        git clone "${LABWC_REPO}" "${LABWC_SRC}"
        git -C "${LABWC_SRC}" checkout "${LABWC_COMMIT}"
    }
    if [ -f "${LABWC_PATCH}" ]; then
        git -C "${LABWC_SRC}" apply "${LABWC_PATCH}"
    fi
fi

mkdir -p "${BIN_DIR}"

if [ ! -f "${LABWC_BUILD}/build.ninja" ] || [ "${1:-}" = "--reconfigure" ]; then
    meson setup "${LABWC_BUILD}" "${LABWC_SRC}" \
        --buildtype=release \
        -Db_lto=true \
        -Dstrip=true \
        --prefix=/usr \
        -Dman-pages=disabled \
        -Dxwayland=enabled \
        ${1:+--reconfigure}
fi

meson compile -C "${LABWC_BUILD}"
cp -f "${LABWC_BUILD}/labwc" "${BIN_DIR}/labwc"
strip --strip-unneeded "${BIN_DIR}/labwc" 2>/dev/null || true
ln -sfn labwc "${BIN_DIR}/eon-frame"
echo "[oneos] Built: ${BIN_DIR}/eon-frame (-> labwc)"
