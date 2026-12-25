#!/usr/bin/env bash
# Build EON Music (standalone sibling ../EON-music project; fallback to /workspace/amberol)
# inside Alpine 3.25 musl and stage binary, gresource, and custom icon into build/ and share/.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if [ ! -f /etc/alpine-release ]; then
    exec "${SCRIPT_DIR}/dev-shell.sh" /workspace/scripts/build-amberol.sh "$@"
fi

if [ -f "/eon-music/meson.build" ]; then
    SRC_DIR="/eon-music"
else
    SRC_DIR="/workspace/amberol"
fi

BUILD_DIR="/workspace/build/amberol"
BIN_DIR="/workspace/build/bin"
RES_DIR="/workspace/build/share/amberol"
ICON_DIR="/workspace/share/icons/hicolor/scalable/apps"
PATCH_FILE="/workspace/patches/eon-music-amberol.patch"

if [ ! -f "${SRC_DIR}/meson.build" ]; then
    echo "[eon-de] Standalone /eon-music not found; cloning upstream Amberol 2026.1 and applying patch..."
    rm -rf "${SRC_DIR}"
    git clone --depth 1 --branch 2026.1 https://gitlab.gnome.org/World/amberol.git "${SRC_DIR}"
    if [ -f "${PATCH_FILE}" ]; then
        git -C "${SRC_DIR}" apply "${PATCH_FILE}"
    fi
fi

mkdir -p "${BIN_DIR}" "${RES_DIR}" "${ICON_DIR}"

# Reconfigure if switching source directory (e.g. from /workspace/amberol -> /eon-music)
NEED_SETUP=0
if [ ! -f "${BUILD_DIR}/build.ninja" ] || [ "${1:-}" = "--reconfigure" ]; then
    NEED_SETUP=1
elif ! grep -q " ${SRC_DIR}" "${BUILD_DIR}/build.ninja" 2>/dev/null; then
    rm -rf "${BUILD_DIR}"
    NEED_SETUP=1
fi

if [ "${NEED_SETUP}" -eq 1 ]; then
    meson setup "${BUILD_DIR}" "${SRC_DIR}" \
        --buildtype=release \
        --prefix=/usr \
        -Dprofile=default \
        ${1:+--reconfigure}
fi

# Always recompile Blueprint templates + gresource so UI/CSS edits never go stale
mkdir -p "${BUILD_DIR}/src/gtk"
rm -f "${BUILD_DIR}/src/gtk/"*.ui "${BUILD_DIR}/src/amberol.gresource"
blueprint-compiler batch-compile "${BUILD_DIR}/src/gtk" "${SRC_DIR}/src/gtk" "${SRC_DIR}/src/gtk/"*.blp

meson compile -C "${BUILD_DIR}"
cp -f "${BUILD_DIR}/src/amberol" "${BIN_DIR}/eon-music"
strip --strip-unneeded "${BIN_DIR}/eon-music" 2>/dev/null || true
ln -sfn eon-music "${BIN_DIR}/amberol"
cp -f "${BUILD_DIR}/src/amberol.gresource" "${RES_DIR}/amberol.gresource"

# Sync custom EON Music icons from standalone project
for ico in eon-music.svg io.bassi.Amberol.svg; do
    if [ -f "${SRC_DIR}/data/icons/hicolor/scalable/apps/${ico}" ]; then
        cp -f "${SRC_DIR}/data/icons/hicolor/scalable/apps/${ico}" "${ICON_DIR}/${ico}"
    fi
done

echo "[eon-de] Built EON Music from ${SRC_DIR}:"
echo "  Binary:   ${BIN_DIR}/eon-music (-> amberol)"
echo "  Resource: ${RES_DIR}/amberol.gresource"
echo "  Icons:    ${ICON_DIR}/eon-music.svg"
