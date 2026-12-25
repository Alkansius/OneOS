#!/usr/bin/env bash
# OneOS Master Build Orchestrator (Alpine Linux 3.25 minirootfs -> Live ISO)

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
source "${SCRIPT_DIR}/lib/common.sh"

CLEAN_ROOTFS=0
SKIP_ISO=0
ISO_ONLY=0

usage() {
    cat <<EOF
Usage: sudo $0 [OPTIONS]

Build the OneOS Live ISO based on Alpine Linux 3.25 minirootfs.

Options:
  --edition=<name>   Desktop edition to build (default: oneos)
  --clean            Wipe and re-extract ${ROOTFS_TARBALL} into ${ROOTFS}
  --skip-iso         Build base + edition rootfs only; skip ISO packaging
  --iso-only         Skip stages 01 & 02; rebuild initramfs and ISO from existing ${ROOTFS}
  -h, --help         Show this help message and exit

Environment overrides:
  ONEOS_USER_PASS    Password for default 'one' user (default: one)
  ONEOS_ROOT_PASS    Password for 'root' recovery account (default: one)
  ISO_LABEL          ISO9660 volume label (default: ONEOS)
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --edition=*)
            EDITION="${1#*=}"
            ;;
        --edition)
            shift
            [ "$#" -gt 0 ] || die "--edition requires a value"
            EDITION="$1"
            ;;
        --clean)
            CLEAN_ROOTFS=1
            ;;
        --skip-iso)
            SKIP_ISO=1
            ;;
        --iso-only)
            ISO_ONLY=1
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            die "Unknown argument: $1 (see --help)"
            ;;
    esac
    shift
done

export EDITION

if [ "$ISO_ONLY" -eq 1 ] && [ "$CLEAN_ROOTFS" -eq 1 ]; then
    die "--iso-only cannot be combined with --clean"
fi
if [ "$ISO_ONLY" -eq 1 ] && [ "$SKIP_ISO" -eq 1 ]; then
    die "--iso-only cannot be combined with --skip-iso"
fi

require_root "$@"

EDITION_SCRIPT="${SCRIPTS_DIR}/02-edition-${EDITION}.sh"
BASE_SCRIPT="${SCRIPTS_DIR}/01-base-core.sh"
ISO_SCRIPT="${SCRIPTS_DIR}/03-build-iso.sh"

[ -f "$BASE_SCRIPT" ] || die "Base build script not found: ${BASE_SCRIPT}"
[ -f "$EDITION_SCRIPT" ] || die "Edition build script not found for '--edition=${EDITION}': ${EDITION_SCRIPT}"
if [ "$SKIP_ISO" -eq 0 ]; then
    [ -f "$ISO_SCRIPT" ] || die "ISO packaging script not found: ${ISO_SCRIPT}"
fi

validate_host_dependencies() {
    local missing=()
    local cmd

    for cmd in tar chroot mount umount mountpoint find awk sed sha256sum; do
        command -v "$cmd" >/dev/null 2>&1 || missing+=("$cmd")
    done

    if [ "$SKIP_ISO" -eq 0 ]; then
        for cmd in mksquashfs xorriso; do
            command -v "$cmd" >/dev/null 2>&1 || missing+=("$cmd")
        done
    fi

    if [ "${#missing[@]}" -gt 0 ]; then
        die "Missing required host tools: ${missing[*]}. On Debian/Ubuntu install with: sudo apt install -y squashfs-tools xorriso"
    fi

    if [ "$SKIP_ISO" -eq 0 ] && ! command -v limine >/dev/null 2>&1; then
        log "Host 'limine' binary not found; stage 03 will use the chroot's Alpine Limine binary via musl loader."
    fi
}

validate_assets() {
    [ -f "${PROJECT_DIR}/Logo.png" ] || die "Missing splash logo: ${PROJECT_DIR}/Logo.png"
    [ -f "${PROJECT_DIR}/Logo.svg" ] || die "Missing system & installer logo: ${PROJECT_DIR}/Logo.svg"
    [ -f "${PROJECT_DIR}/eon-os-logo.png" ] || die "Missing OS logo: ${PROJECT_DIR}/eon-os-logo.png"
    [ -f "${PROJECT_DIR}/ascii.png" ] || die "Missing ASCII branding asset: ${PROJECT_DIR}/ascii.png"
    [ -d "${PROJECT_DIR}/wallpapers" ] || die "Missing wallpapers directory: ${PROJECT_DIR}/wallpapers"

    local wp_count
    wp_count="$(find "${PROJECT_DIR}/wallpapers" -maxdepth 1 -type f \( \
        -iname '*.png' -o -iname '*.jpg' -o -iname '*.jpeg' -o -iname '*.webp' -o -iname '*.svg' \
    \) | wc -l)"
    [ "$wp_count" -gt 0 ] || die "No wallpaper image files found in ${PROJECT_DIR}/wallpapers"
}

prepare_workspace() {
    if [ "$CLEAN_ROOTFS" -eq 1 ] || [ ! -f "${ROOTFS}/etc/alpine-release" ]; then
        [ -f "$ROOTFS_TARBALL" ] || die "Minirootfs archive not found: ${ROOTFS_TARBALL}"
        step "Preparing clean Alpine 3.25 minirootfs in ${ROOTFS}"
        unmount_chroot "$ROOTFS"
        rm -rf "$ROOTFS" "$ISO_STAGE"
        mkdir -p "$ROOTFS"
        tar --numeric-owner -xzf "$ROOTFS_TARBALL" -C "$ROOTFS"
    else
        step "Reusing existing extracted rootfs in ${ROOTFS}"
    fi
}

cleanup() {
    local rc=$?
    unmount_chroot "$ROOTFS"
    if [ "$rc" -ne 0 ]; then
        warn "Build aborted with exit code ${rc}"
    fi
    exit "$rc"
}

trap cleanup EXIT INT TERM

step "Validating host dependencies and OneOS assets (edition=${EDITION})"
validate_host_dependencies
if [ "$ISO_ONLY" -eq 1 ]; then
    [ -f "${ROOTFS}/etc/alpine-release" ] || die "Existing rootfs not found in ${ROOTFS}; run without --iso-only first."
    step "Using existing rootfs in ${ROOTFS} (--iso-only)"
else
    validate_assets
    prepare_workspace
fi

step "Mounting chroot virtual filesystems"
mount_chroot "$ROOTFS"

if [ "$ISO_ONLY" -eq 0 ]; then
    step "Stage 01: Running base core layer (${BASE_SCRIPT})"
    bash "$BASE_SCRIPT"

    step "Stage 02: Running edition layer (${EDITION_SCRIPT})"
    bash "$EDITION_SCRIPT"
fi

if [ "$SKIP_ISO" -eq 0 ]; then
    step "Stage 03: Running hybrid Live ISO packaging (${ISO_SCRIPT})"
    bash "$ISO_SCRIPT"

    ISO_OUT="${OUT_DIR}/OneOS.iso"
    step "OneOS build complete"
    if [ -f "$ISO_OUT" ]; then
        ISO_SIZE="$(du -h "$ISO_OUT" | awk '{print $1}')"
        ISO_SHA="$(awk '{print $1}' "${ISO_OUT}.sha256" 2>/dev/null || sha256sum "$ISO_OUT" | awk '{print $1}')"
        log "ISO Image : ${ISO_OUT} (${ISO_SIZE})"
        log "SHA256    : ${ISO_SHA}"
        log "BIOS test : qemu-system-x86_64 -enable-kvm -m 4096 -smp 4 -vga virtio -display gtk,gl=on -cdrom ${ISO_OUT} -boot d"
        log "UEFI test : qemu-system-x86_64 -enable-kvm -m 4096 -smp 4 -bios /usr/share/ovmf/OVMF.fd -vga virtio -display gtk,gl=on -cdrom ${ISO_OUT} -boot d"
    fi
else
    step "OneOS rootfs build complete (--skip-iso)"
    log "Rootfs location: ${ROOTFS}"
fi
