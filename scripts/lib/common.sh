#!/usr/bin/env bash
# Shared constants and helpers for the OneOS modular build pipeline.

if [ -n "${_ONEOS_COMMON_SH_LOADED:-}" ]; then
    return 0
fi
readonly _ONEOS_COMMON_SH_LOADED=1

set -euo pipefail

_COMMON_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="${PROJECT_DIR:-$(cd "${_COMMON_DIR}/../.." && pwd)}"
SCRIPTS_DIR="${SCRIPTS_DIR:-${PROJECT_DIR}/scripts}"
BUILD_DIR="${BUILD_DIR:-${PROJECT_DIR}/build}"
ROOTFS="${ROOTFS:-${BUILD_DIR}/rootfs}"
ISO_STAGE="${ISO_STAGE:-${BUILD_DIR}/iso-stage}"
OUT_DIR="${OUT_DIR:-${PROJECT_DIR}/out}"
ROOTFS_TARBALL="${ROOTFS_TARBALL:-${PROJECT_DIR}/alpine-minirootfs-3.25.0-x86_64.tar.gz}"
ISO_LABEL="${ISO_LABEL:-ONEOS}"
EDITION="${EDITION:-oneos}"

export PROJECT_DIR SCRIPTS_DIR BUILD_DIR ROOTFS ISO_STAGE OUT_DIR ROOTFS_TARBALL ISO_LABEL EDITION

log() {
    printf '[oneos-build] %s\n' "$*"
}

step() {
    printf '\n[oneos-build] ==> %s\n' "$*"
}

warn() {
    printf '[oneos-build] WARNING: %s\n' "$*" >&2
}

die() {
    printf '[oneos-build] ERROR: %s\n' "$*" >&2
    exit 1
}

require_root() {
    if [ "${EUID:-$(id -u)}" -ne 0 ]; then
        die "This build pipeline requires root privileges for chroot/mount/ownership operations. Re-run with: sudo $0 $*"
    fi
}

mount_chroot() {
    local rootfs="${1:-$ROOTFS}"

    mkdir -p "${rootfs}/dev" "${rootfs}/dev/pts" "${rootfs}/proc" "${rootfs}/sys" "${rootfs}/run" "${rootfs}/etc" "${rootfs}/tmp"
    chmod 1777 "${rootfs}/tmp"

    if ! mountpoint -q "${rootfs}/dev"; then
        mount --bind /dev "${rootfs}/dev"
    fi
    if ! mountpoint -q "${rootfs}/dev/pts"; then
        mount --bind /dev/pts "${rootfs}/dev/pts"
    fi
    if ! mountpoint -q "${rootfs}/proc"; then
        mount -t proc proc "${rootfs}/proc"
    fi
    if ! mountpoint -q "${rootfs}/sys"; then
        mount -t sysfs sysfs "${rootfs}/sys"
    fi
    if ! mountpoint -q "${rootfs}/run"; then
        mount -t tmpfs -o mode=0755,nosuid,nodev tmpfs "${rootfs}/run"
    fi

    if [ -L "${rootfs}/etc/resolv.conf" ] || [ -e "${rootfs}/etc/resolv.conf" ]; then
        rm -f "${rootfs}/etc/resolv.conf"
    fi
    if [ -r /etc/resolv.conf ]; then
        cp -L /etc/resolv.conf "${rootfs}/etc/resolv.conf"
        chmod 0644 "${rootfs}/etc/resolv.conf"
    fi
}

unmount_chroot() {
    local rootfs="${1:-$ROOTFS}"
    local target

    [ -d "$rootfs" ] || return 0

    for target in "${rootfs}/run" "${rootfs}/sys" "${rootfs}/proc" "${rootfs}/dev/pts" "${rootfs}/dev"; do
        if mountpoint -q "$target" 2>/dev/null; then
            umount "$target" 2>/dev/null || umount -l "$target" 2>/dev/null || true
        fi
    done
}

chroot_exec() {
    env -i \
        HOME=/root \
        TERM="${TERM:-xterm-256color}" \
        PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
        chroot "$ROOTFS" "$@"
}

detect_kernel_version() {
    local rootfs="${1:-$ROOTFS}"
    local kdir=""
    local candidate

    if [ -d "${rootfs}/lib/modules" ]; then
        for candidate in "${rootfs}/lib/modules"/*; do
            [ -d "$candidate" ] || continue
            kdir="$(basename "$candidate")"
            break
        done
    fi

    [ -n "$kdir" ] || die "Could not detect installed kernel version under ${rootfs}/lib/modules"
    printf '%s\n' "$kdir"
}
