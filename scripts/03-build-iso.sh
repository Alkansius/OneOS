#!/usr/bin/env bash
# Stage 03: OneOS Hybrid Live ISO Packaging (Custom SquashFS + OverlayFS initramfs,
# Limine BIOS/UEFI hybrid boot, xorriso).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
source "${SCRIPT_DIR}/lib/common.sh"

require_root "$@"

ISO_OUT="${OUT_DIR}/OneOS.iso"

# ---------------------------------------------------------------------------
# 1. Install Custom Live Overlay initramfs Hook & Rebuild initramfs
# ---------------------------------------------------------------------------
step "03.1: Installing custom live SquashFS + OverlayFS initramfs hook"

mkdir -p "${ROOTFS}/usr/share/mkinitfs" "${ROOTFS}/etc/mkinitfs/features.d"

cat > "${ROOTFS}/usr/share/mkinitfs/initramfs-oneos-live" <<'EOF'
#!/bin/sh
# OneOS Live Overlay initramfs init (POSIX sh for Alpine busybox ash)

export PATH=/usr/sbin:/usr/bin:/sbin:/bin

rescue_shell() {
    /usr/bin/plymouth quit 2>/dev/null || true
    if [ "${UDEVD_RUNNING:-0}" -eq 1 ] && [ -x /bin/udevadm ]; then
        /bin/udevadm control --exit 2>/dev/null || true
    fi
    printf '\033[?25h' > /dev/tty1 2>/dev/null || true
    echo ""
    echo "[oneos-initramfs] ERROR: $*"
    echo "[oneos-initramfs] Dropping to emergency shell."
    exec /bin/busybox sh
}

/bin/busybox mkdir -p /usr/bin /usr/sbin /proc /sys /dev /dev/pts /run /tmp /sysroot /mnt/iso /mnt/ro /mnt/rw
/bin/busybox --install -s

[ -c /dev/null ] || mknod -m 666 /dev/null c 1 3
mount -t proc -o nosuid,noexec,nodev proc /proc
echo "0 0 0 0" > /proc/sys/kernel/printk 2>/dev/null || true
mount -t sysfs -o nosuid,noexec,nodev sysfs /sys
mount -t devtmpfs -o exec,nosuid,mode=0755 devtmpfs /dev 2>/dev/null \
    || mount -t tmpfs -o exec,nosuid,mode=0755 tmpfs /dev
[ -c /dev/null ] || mknod -m 666 /dev/null c 1 3
[ -c /dev/console ] || mknod -m 600 /dev/console c 5 1
[ -c /dev/ptmx ] || mknod -m 666 /dev/ptmx c 5 2
printf '\033[?25l\033[2J\033[H' > /dev/tty1 2>/dev/null || true
mkdir -p /dev/pts
mount -t devpts -o gid=5,mode=0620 devpts /dev/pts
mount -t tmpfs -o mode=0755,nosuid,nodev tmpfs /run

LABEL="ONEOS"
SPLASH=0
VERBOSE=0
for arg in $(cat /proc/cmdline); do
    case "$arg" in
        oneos.label=*) LABEL="${arg#oneos.label=}" ;;
        eon.label=*)   LABEL="${arg#eon.label=}" ;;
        splash)        SPLASH=1 ;;
        oneos.verbose|eon.verbose) VERBOSE=1 ;;
    esac
done

if [ "$VERBOSE" -eq 1 ]; then
    echo "4 4 1 7" > /proc/sys/kernel/printk 2>/dev/null || true
fi

UDEVD_RUNNING=0
if [ -x /sbin/udevd ] && [ -x /bin/udevadm ]; then
    [ -e /proc/sys/kernel/hotplug ] && echo "" > /proc/sys/kernel/hotplug 2>/dev/null || true
    mkdir -p /run/udev
    if /sbin/udevd --daemon --resolve-names=never 2>/dev/null; then
        UDEVD_RUNNING=1
        /bin/udevadm trigger --type=subsystems --action=add 2>/dev/null || true
        /bin/udevadm trigger --type=devices --action=add 2>/dev/null || true
    fi
fi

for _pass in 1 2; do
    find /sys/devices -name modalias -exec cat {} + 2>/dev/null | sort -u | xargs -r modprobe -abq 2>/dev/null || true
done
for mod in \
    loop squashfs overlay isofs vfat fat nls_cp437 nls_iso8859-1 \
    cdrom sr_mod sd_mod usb_storage uas xhci_hcd ehci_hcd uhci_hcd ohci_hcd \
    ahci libahci nvme mmc_block virtio_pci virtio_blk virtio_scsi \
    simpledrm i915 xe amdgpu radeon virtio_gpu vmwgfx vboxvideo bochs qxl; do
    modprobe -q "$mod" 2>/dev/null || true
done

if [ "$UDEVD_RUNNING" -eq 1 ]; then
    /bin/udevadm trigger --subsystem-match=drm --subsystem-match=graphics --subsystem-match=input --action=add 2>/dev/null || true
    /bin/udevadm settle --timeout=5 2>/dev/null || true
elif [ -x /sbin/mdev ]; then
    echo /sbin/mdev > /proc/sys/kernel/hotplug 2>/dev/null || true
    mdev -s 2>/dev/null || true
fi

PLYMOUTH_ACTIVE=0
if [ "$SPLASH" -eq 1 ] && [ "$VERBOSE" -eq 0 ] && [ -x /usr/sbin/plymouthd ]; then
    i=0
    while ! ls /dev/dri/card* >/dev/null 2>&1 && [ ! -e /dev/fb0 ] && [ "$i" -lt 20 ]; do
        sleep 0.1
        [ "$UDEVD_RUNNING" -eq 0 ] && mdev -s 2>/dev/null || true
        i=$((i + 1))
    done
    if [ "$UDEVD_RUNNING" -eq 1 ]; then
        /bin/udevadm settle --timeout=3 2>/dev/null || true
    fi
    mkdir -p /run/plymouth
    if /usr/sbin/plymouthd --mode=boot --pid-file=/run/plymouth/pid --attach-to-session --ignore-serial-consoles --no-boot-log 2>/dev/null; then
        /usr/bin/plymouth show-splash 2>/dev/null || true
        PLYMOUTH_ACTIVE=1
    fi
fi

BOOT_DEV=""
tries=0
while [ -z "$BOOT_DEV" ] && [ "$tries" -lt 30 ]; do
    BOOT_DEV="$(blkid -L "$LABEL" 2>/dev/null || true)"
    if [ -z "$BOOT_DEV" ]; then
        for dev in /dev/sr* /dev/sd* /dev/nvme* /dev/vd* /dev/mmcblk*; do
            [ -b "$dev" ] || continue
            dev_lbl="$(blkid -o value -s LABEL "$dev" 2>/dev/null || true)"
            if [ "$dev_lbl" = "$LABEL" ]; then
                BOOT_DEV="$dev"
                break
            fi
        done
    fi
    if [ -z "$BOOT_DEV" ]; then
        sleep 0.5
        if [ "$UDEVD_RUNNING" -eq 1 ]; then
            /bin/udevadm settle --timeout=1 2>/dev/null || true
        else
            mdev -s 2>/dev/null || true
        fi
        tries=$((tries + 1))
    fi
done

[ -n "$BOOT_DEV" ] || rescue_shell "Boot medium with label '${LABEL}' not found after 15s."

mount -o ro "$BOOT_DEV" /mnt/iso || rescue_shell "Failed to mount boot device ${BOOT_DEV}."
[ -f /mnt/iso/live/rootfs.squashfs ] || rescue_shell "Missing /live/rootfs.squashfs on ${BOOT_DEV}."

mount -t squashfs -o ro,loop /mnt/iso/live/rootfs.squashfs /mnt/ro \
    || rescue_shell "Failed to mount /mnt/iso/live/rootfs.squashfs."

mount -t tmpfs -o mode=0755,size=75% tmpfs /mnt/rw \
    || rescue_shell "Failed to mount writable tmpfs overlay layer."
mkdir -p /mnt/rw/upper /mnt/rw/work

mount -t overlay -o "lowerdir=/mnt/ro,upperdir=/mnt/rw/upper,workdir=/mnt/rw/work" overlay /sysroot \
    || rescue_shell "Failed to mount root overlayfs at /sysroot."

if [ "$UDEVD_RUNNING" -eq 1 ]; then
    /bin/udevadm control --exit 2>/dev/null || true
    UDEVD_RUNNING=0
fi

mkdir -p /sysroot/proc /sysroot/sys /sysroot/dev /sysroot/run /run/eon-live/ro
mount --move /mnt/ro /run/eon-live/ro 2>/dev/null || true
mount --move /run /sysroot/run
mount --move /dev /sysroot/dev
mount --move /proc /sysroot/proc
mount --move /sys /sysroot/sys

if [ "$PLYMOUTH_ACTIVE" -eq 1 ]; then
    /usr/bin/plymouth --newroot=/sysroot 2>/dev/null || true
fi

exec switch_root /sysroot /sbin/init
EOF
chmod 0755 "${ROOTFS}/usr/share/mkinitfs/initramfs-oneos-live"

cat > "${ROOTFS}/etc/mkinitfs/features.d/live.files" <<'EOF'
/sbin/blkid
EOF

cat > "${ROOTFS}/etc/mkinitfs/mkinitfs.conf" <<'EOF'
features="ata base cdrom kms live mmc nvme overlay plymouth scsi squashfs usb vfat virtio"
EOF

KVER="$(detect_kernel_version "$ROOTFS")"
log "Building live overlay initramfs for kernel ${KVER}"
chroot_exec mkinitfs -C zstd \
    -c /etc/mkinitfs/mkinitfs.conf \
    -i /usr/share/mkinitfs/initramfs-oneos-live \
    -o /boot/initramfs-lts \
    "$KVER"

# ---------------------------------------------------------------------------
# 2. Clean Rootfs Caches & Unmount Chroot Before SquashFS
# ---------------------------------------------------------------------------
step "03.2: Cleaning transient caches and unmounting chroot"

rm -rf "${ROOTFS}/var/cache/apk/"* "${ROOTFS}/tmp/"*
unmount_chroot "$ROOTFS"

# ---------------------------------------------------------------------------
# 3. Stage ISO Tree & Compress Rootfs into SquashFS
# ---------------------------------------------------------------------------
step "03.3: Compressing rootfs into SquashFS and staging Limine ISO files"

rm -rf "$ISO_STAGE"
mkdir -p "${ISO_STAGE}/boot/limine" "${ISO_STAGE}/EFI/BOOT" "${ISO_STAGE}/live" "$OUT_DIR"

mksquashfs "$ROOTFS" "${ISO_STAGE}/live/rootfs.squashfs" \
    -comp zstd -Xcompression-level 15 -b 1M -noappend \
    -wildcards -e "proc/*" "sys/*" "dev/*" "run/*" "tmp/*" "var/cache/apk/*"

[ -f "${ROOTFS}/boot/vmlinuz-lts" ] || die "Missing kernel image: ${ROOTFS}/boot/vmlinuz-lts"
[ -f "${ROOTFS}/boot/initramfs-lts" ] || die "Missing initramfs image: ${ROOTFS}/boot/initramfs-lts"
[ -f "${ROOTFS}/boot/limine/limine.conf" ] || die "Missing Limine config: ${ROOTFS}/boot/limine/limine.conf"

cp "${ROOTFS}/boot/vmlinuz-lts" "${ISO_STAGE}/boot/vmlinuz-lts"
cp "${ROOTFS}/boot/initramfs-lts" "${ISO_STAGE}/boot/initramfs-lts"
chmod 0644 "${ISO_STAGE}/boot/initramfs-lts"
if [ -f "${ROOTFS}/boot/amd-ucode.img" ]; then
    cp "${ROOTFS}/boot/amd-ucode.img" "${ISO_STAGE}/boot/amd-ucode.img"
    chmod 0644 "${ISO_STAGE}/boot/amd-ucode.img"
fi
if [ -f "${ROOTFS}/boot/intel-ucode.img" ]; then
    cp "${ROOTFS}/boot/intel-ucode.img" "${ISO_STAGE}/boot/intel-ucode.img"
    chmod 0644 "${ISO_STAGE}/boot/intel-ucode.img"
fi
cp "${ROOTFS}/boot/limine/limine.conf" "${ISO_STAGE}/boot/limine/limine.conf"

LIMINE_SHARE="${ROOTFS}/usr/share/limine"
for f in limine-bios.sys limine-bios-cd.bin limine-uefi-cd.bin BOOTX64.EFI; do
    [ -f "${LIMINE_SHARE}/${f}" ] || die "Missing Limine binary: ${LIMINE_SHARE}/${f}"
done

cp "${LIMINE_SHARE}/limine-bios.sys" "${ISO_STAGE}/boot/limine/"
cp "${LIMINE_SHARE}/limine-bios-cd.bin" "${ISO_STAGE}/boot/limine/"
cp "${LIMINE_SHARE}/limine-uefi-cd.bin" "${ISO_STAGE}/boot/limine/"
cp "${LIMINE_SHARE}/BOOTX64.EFI" "${ISO_STAGE}/EFI/BOOT/BOOTX64.EFI"

# ---------------------------------------------------------------------------
# 4. Build Hybrid BIOS/UEFI ISO & Install Limine BIOS Stage
# ---------------------------------------------------------------------------
step "03.4: Generating hybrid UEFI/BIOS ISO (${ISO_OUT}) with xorriso & Limine"

rm -f "$ISO_OUT" "${ISO_OUT}.sha256"

xorriso -as mkisofs \
    -R -r -J \
    -V "$ISO_LABEL" \
    -b boot/limine/limine-bios-cd.bin \
    -no-emul-boot -boot-load-size 4 -boot-info-table \
    --efi-boot boot/limine/limine-uefi-cd.bin \
    -efi-boot-part --efi-boot-image --protective-msdos-label \
    "$ISO_STAGE" \
    -o "$ISO_OUT"

if command -v limine >/dev/null 2>&1; then
    limine bios-install "$ISO_OUT"
elif [ -x "${ROOTFS}/usr/bin/limine" ] && [ -x "${ROOTFS}/lib/ld-musl-x86_64.so.1" ]; then
    "${ROOTFS}/lib/ld-musl-x86_64.so.1" \
        --library-path "${ROOTFS}/usr/lib:${ROOTFS}/lib" \
        "${ROOTFS}/usr/bin/limine" bios-install "$ISO_OUT"
else
    die "Unable to run 'limine bios-install' (neither host limine nor chroot musl limine binary found)."
fi

(
    cd "$OUT_DIR"
    sha256sum "$(basename "$ISO_OUT")" > "${ISO_OUT}.sha256"
)

if [ -n "${SUDO_USER:-}" ] && [ "${SUDO_USER}" != "root" ]; then
    chown -R "${SUDO_USER}:${SUDO_USER}" "$OUT_DIR" 2>/dev/null || true
fi

log "Stage 03 complete: ${ISO_OUT}"
