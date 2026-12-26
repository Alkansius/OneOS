#!/usr/bin/env bash
# Stage 01: Eon OS Core Base Layer (Alpine 3.25, Kernel 7.3, OpenRC, GPU/VA-API,
# Performance & Security Tuning, Limine, Plymouth, NetworkManager, PipeWire, Flatpak+Bazaar).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
source "${SCRIPT_DIR}/lib/common.sh"

require_root "$@"

ONEOS_USER_PASS="${ONEOS_USER_PASS:-one}"
ONEOS_ROOT_PASS="${ONEOS_ROOT_PASS:-one}"
FLUENT_ICON_REPO="${FLUENT_ICON_REPO:-https://github.com/Alkansius/Fluent-icon-Eon-OS.git}"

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
# 1. Repositories & Base System / Kernel 7.3 / GPU / VA-API / Codecs
# ---------------------------------------------------------------------------
step "01.1: Configuring Alpine 3.25 repositories and installing base + GPU/VA-API stack"

cat > "${ROOTFS}/etc/apk/repositories" <<'EOF'
https://cdn.alpinelinux.org/v3.25/main
https://cdn.alpinelinux.org/v3.25/community
EOF

chroot_exec apk update
chroot_exec apk upgrade --available

chroot_exec apk add --no-cache \
    alpine-base \
    openrc \
    linux-lts \
    amd-ucode \
    intel-ucode \
    linux-firmware-amd-ucode \
    linux-firmware-amdgpu \
    linux-firmware-radeon \
    linux-firmware-i915 \
    linux-firmware-xe \
    linux-firmware-rtl_nic \
    linux-firmware-rtl_bt \
    linux-firmware-rtlwifi \
    linux-firmware-rtw88 \
    linux-firmware-rtw89 \
    linux-firmware-brcm \
    linux-firmware-ath10k \
    linux-firmware-mediatek \
    linux-firmware-intel \
    mkinitfs \
    zstd \
    eudev \
    eudev-openrc \
    udev-init-scripts \
    udev-init-scripts-openrc \
    zram-init \
    zram-init-openrc \
    util-linux \
    blkid \
    lsblk \
    parted \
    sfdisk \
    efibootmgr \
    rsync \
    py3-gobject3 \
    shadow \
    bash \
    bash-completion \
    tzdata \
    chrony \
    chrony-openrc \
    ca-certificates \
    curl \
    fastfetch \
    htop \
    git \
    unzip \
    jq \
    dosfstools \
    e2fsprogs \
    linux-pam \
    fontconfig \
    font-inter \
    font-dejavu \
    font-noto \
    font-noto-common \
    font-noto-emoji \
    font-noto-georgian \
    font-noto-armenian \
    font-liberation \
    font-liberation-sans-narrow \
    font-carlito \
    font-freefont \
    font-roboto \
    font-opensans \
    font-fira-mono-ttf \
    font-jetbrains-mono \
    font-nerd-fonts-symbols \
    lang \
    musl-locales \
    musl-locales-lang \
    gettext \
    iso-codes \
    iso-codes-lang \
    xkeyboard-config \
    xkeyboard-config-lang \
    hicolor-icon-theme \
    gtk-update-icon-cache \
    mesa-dri-gallium \
    mesa-egl \
    mesa-gbm \
    mesa-gl \
    mesa-vulkan-intel \
    mesa-vulkan-ati \
    mesa-vulkan-swrast \
    libva \
    libva-utils \
    intel-media-driver \
    libva-intel-driver \
    mesa-va-gallium \
    alsa-ucm-conf \
    ffmpeg-libs \
    dav1d \
    gst-plugins-base \
    gst-plugins-good \
    gst-plugins-bad \
    gst-plugins-ugly \
    gst-libav \
    elogind \
    elogind-openrc \
    polkit \
    polkit-openrc \
    polkit-elogind \
    dbus \
    dbus-openrc \
    doas \
    limine \
    plymouth \
    plymouth-drm \
    plymouth-themes \
    plymouth-openrc-plugin \
    brightnessctl \
    brightnessctl-udev \
    eudev-hwids \
    hwdata \
    iw \
    libinput \
    libinput-udev \
    networkmanager \
    networkmanager-openrc \
    networkmanager-cli \
    networkmanager-tui \
    networkmanager-wifi \
    networkmanager-bluetooth \
    networkmanager-dnsmasq \
    pciutils \
    usbutils \
    util-linux-misc \
    wireless-regdb \
    bluez \
    bluez-openrc \
    bluez-firmware \
    bluez-obexd \
    bluez-hid2hci \
    bluez-btmon \
    upower \
    upower-udev \
    power-profiles-daemon \
    accountsservice \
    pipewire \
    pipewire-pulse \
    pipewire-alsa \
    pipewire-spa-bluez \
    wireplumber \
    wireplumber-logind \
    flatpak \
    xdg-desktop-portal \
    xdg-desktop-portal-gtk \
    libnotify

# ---------------------------------------------------------------------------
# 2. PAM / elogind & musl Compatibility Environment
# ---------------------------------------------------------------------------
step "01.2: Configuring elogind PAM integration and musl/Wayland environment"

mkdir -p "${ROOTFS}/etc/pam.d"
if [ ! -f "${ROOTFS}/etc/pam.d/base-session" ] && [ -f "${ROOTFS}/usr/lib/pam.d/base-session" ]; then
    cp "${ROOTFS}/usr/lib/pam.d/base-session" "${ROOTFS}/etc/pam.d/base-session"
fi

if [ -f "${ROOTFS}/etc/pam.d/base-session" ]; then
    # Ensure pam_elogind.so is active and not commented out.
    if grep -Eq '^[#[:space:]]*-?session.*pam_elogind\.so' "${ROOTFS}/etc/pam.d/base-session"; then
        sed -i -E 's/^[#[:space:]]*(-?session[[:space:]]+.*pam_elogind\.so)/\1/' "${ROOTFS}/etc/pam.d/base-session"
    else
        printf '\n-session optional pam_elogind.so\n' >> "${ROOTFS}/etc/pam.d/base-session"
    fi
else
    die "Missing /etc/pam.d/base-session after installing linux-pam"
fi

mkdir -p "${ROOTFS}/etc/elogind"
cat > "${ROOTFS}/etc/elogind/logind.conf" <<'EOF'
# Eon OS elogind configuration: forcefully clean up user session processes on logout/shutdown.
[Login]
KillUserProcesses=yes
KillExcludeUsers=root
InhibitDelayMaxSec=1
UserStopDelaySec=1
EOF
chmod 0644 "${ROOTFS}/etc/elogind/logind.conf"

cat > "${ROOTFS}/etc/environment" <<'EOF'
LANG=en_US.UTF-8
MUSL_LOCPATH=/usr/share/i18n/locales/musl
LIBSEAT_BACKEND=logind
RUST_MIN_STACK=8388608
MESA_SHADER_CACHE_MAX_SIZE=2G
AMD_VULKAN_ICD=RADV
MOZ_ENABLE_WAYLAND=1
ELECTRON_OZONE_PLATFORM_HINT=auto
EOF
chmod 0644 "${ROOTFS}/etc/environment"

mkdir -p "${ROOTFS}/etc/profile.d"
cat > "${ROOTFS}/etc/profile.d/99-eon-env.sh" <<'EOF'
# OneOS global runtime defaults for musl/Wayland/AMD & Intel GPU shader caching & VA-API.
export LANG="${LANG:-en_US.UTF-8}"
export MUSL_LOCPATH=/usr/share/i18n/locales/musl
export LIBSEAT_BACKEND="${LIBSEAT_BACKEND:-logind}"
export RUST_MIN_STACK=8388608
export MESA_SHADER_CACHE_MAX_SIZE=2G
export AMD_VULKAN_ICD=RADV
export MOZ_ENABLE_WAYLAND=1
export ELECTRON_OZONE_PLATFORM_HINT=auto
EOF
chmod 0644 "${ROOTFS}/etc/profile.d/99-eon-env.sh"

# Ensure all supported European/Eurasian UTF-8 locales are discoverable under MUSL_LOCPATH.
MUSL_LOC_DIR="${ROOTFS}/usr/share/i18n/locales/musl"
if [ -f "${MUSL_LOC_DIR}/en_US.UTF-8" ]; then
    for loc in \
        uk_UA.UTF-8 pl_PL.UTF-8 cs_CZ.UTF-8 de_DE.UTF-8 fr_FR.UTF-8 \
        nl_NL.UTF-8 nb_NO.UTF-8 sv_SE.UTF-8 fi_FI.UTF-8 ro_MD.UTF-8 \
        ro_RO.UTF-8 hu_HU.UTF-8 ka_GE.UTF-8 hy_AM.UTF-8 kk_KZ.UTF-8; do
        if [ ! -e "${MUSL_LOC_DIR}/${loc}" ]; then
            ln -s en_US.UTF-8 "${MUSL_LOC_DIR}/${loc}"
        fi
    done
fi

# ---------------------------------------------------------------------------
# 3. Performance, ZRAM, Sysctl, I/O Schedulers & Hardened Security
# ---------------------------------------------------------------------------
step "01.3: Applying performance tuning, ZRAM (zstd), I/O schedulers, and security hardening"

if [ -f "${ROOTFS}/etc/rc.conf" ]; then
    sed -i -E 's/^[#[:space:]]*rc_parallel=.*/rc_parallel="YES"/' "${ROOTFS}/etc/rc.conf"
    sed -i -E 's/^[#[:space:]]*rc_verbose=.*/rc_verbose="no"/' "${ROOTFS}/etc/rc.conf"
    sed -i -E 's/^[#[:space:]]*rc_cgroup_mode=.*/rc_cgroup_mode="unified"/' "${ROOTFS}/etc/rc.conf"
    sed -i -E 's/^[#[:space:]]*unicode=.*/unicode="YES"/' "${ROOTFS}/etc/rc.conf"
    grep -q '^rc_parallel=' "${ROOTFS}/etc/rc.conf" || printf '\nrc_parallel="YES"\n' >> "${ROOTFS}/etc/rc.conf"
    grep -q '^rc_verbose=' "${ROOTFS}/etc/rc.conf" || printf 'rc_verbose="no"\n' >> "${ROOTFS}/etc/rc.conf"
    grep -q '^rc_cgroup_mode=' "${ROOTFS}/etc/rc.conf" || printf 'rc_cgroup_mode="unified"\n' >> "${ROOTFS}/etc/rc.conf"
    grep -q '^unicode=' "${ROOTFS}/etc/rc.conf" || printf 'unicode="YES"\n' >> "${ROOTFS}/etc/rc.conf"
else
    cat > "${ROOTFS}/etc/rc.conf" <<'EOF'
rc_parallel="YES"
rc_verbose="no"
rc_cgroup_mode="unified"
unicode="YES"
EOF
fi

mkdir -p "${ROOTFS}/etc/conf.d"

cat > "${ROOTFS}/etc/conf.d/elogind" <<'EOF'
# Eon OS elogind OpenRC limits: ensure cgroups/dbus ordering and fast shutdown teardown.
rc_need="dbus cgroups"
rc_timeout_stopsec="5"
EOF
chmod 0644 "${ROOTFS}/etc/conf.d/elogind"

cat > "${ROOTFS}/etc/conf.d/polkit" <<'EOF'
# Eon OS Polkit OpenRC limits: ensure dbus/elogind dependency and bounded stop timeout.
rc_need="dbus elogind"
rc_cgroup_cleanup="YES"
rc_timeout_stopsec="5"
EOF
chmod 0644 "${ROOTFS}/etc/conf.d/polkit"

if [ -f "${ROOTFS}/etc/conf.d/dbus" ]; then
    sed -i -E '/^rc_(timeout_stopsec|need)=/d' "${ROOTFS}/etc/conf.d/dbus"
fi
cat >> "${ROOTFS}/etc/conf.d/dbus" <<'EOF'
rc_need="localmount"
rc_timeout_stopsec="5"
EOF
chmod 0644 "${ROOTFS}/etc/conf.d/dbus"

cat > "${ROOTFS}/etc/conf.d/killprocs" <<'EOF'
# Eon OS shutdown process cleanup: immediate SIGTERM followed by SIGKILL without sleep delay.
killall5_opts=""
kill_delay=0
EOF
chmod 0644 "${ROOTFS}/etc/conf.d/killprocs"

cat > "${ROOTFS}/etc/conf.d/zram-init" <<'EOF'
# Eon OS ZRAM swap configuration (zstd at 100% of physical RAM)
load_on_start=yes
unload_on_stop=yes
num_devices=1

type0=swap
algo0=zstd
flag0=100
size0=$(awk '/MemTotal:/ {printf "%d", $2/1024}' /proc/meminfo)
EOF
chmod 0644 "${ROOTFS}/etc/conf.d/zram-init"

mkdir -p "${ROOTFS}/etc/sysctl.d"
cat > "${ROOTFS}/etc/sysctl.d/99-eon-performance.conf" <<'EOF'
# Eon OS responsiveness & ZRAM memory management tuning
vm.swappiness=180
vm.page-cluster=0
vm.vfs_cache_pressure=50
vm.dirty_background_ratio=5
EOF
chmod 0644 "${ROOTFS}/etc/sysctl.d/99-eon-performance.conf"

cat > "${ROOTFS}/etc/sysctl.d/99-eon-security.conf" <<'EOF'
# Eon OS kernel and network hardening
kernel.kptr_restrict=2
kernel.dmesg_restrict=1
kernel.unprivileged_bpf_disabled=1
net.ipv4.conf.all.rp_filter=1
net.ipv4.icmp_echo_ignore_broadcasts=1
EOF
chmod 0644 "${ROOTFS}/etc/sysctl.d/99-eon-security.conf"

cat > "${ROOTFS}/etc/sysctl.d/99-eon-quiet.conf" <<'EOF'
# Suppress runtime kernel console log output over Plymouth and the display manager.
kernel.printk = 0 0 0 0
EOF
chmod 0644 "${ROOTFS}/etc/sysctl.d/99-eon-quiet.conf"

mkdir -p "${ROOTFS}/etc/udev/rules.d"
cat > "${ROOTFS}/etc/udev/rules.d/60-ioschedulers.rules" <<'EOF'
# Set zero-overhead 'none' scheduler for NVMe and 'mq-deadline' for SATA/MMC storage.
ACTION=="add|change", KERNEL=="nvme[0-9]*n[0-9]*", ATTR{queue/scheduler}="none"
ACTION=="add|change", KERNEL=="sd[a-z]*|mmcblk[0-9]*", ATTR{queue/scheduler}="mq-deadline"
EOF
chmod 0644 "${ROOTFS}/etc/udev/rules.d/60-ioschedulers.rules"

cat > "${ROOTFS}/etc/udev/rules.d/85-eon-backlight.rules" <<'EOF'
# Allow desktop session users in the 'video' group to adjust screen backlight via sysfs.
ACTION=="add|change", SUBSYSTEM=="backlight", RUN+="/bin/chgrp video /sys/class/backlight/%k/brightness", RUN+="/bin/chmod 0664 /sys/class/backlight/%k/brightness"
EOF
chmod 0644 "${ROOTFS}/etc/udev/rules.d/85-eon-backlight.rules"

mkdir -p "${ROOTFS}/etc/modprobe.d"
cat > "${ROOTFS}/etc/modprobe.d/eon-drm.conf" <<'EOF'
# Keep DRM connector hotplug polling enabled for universal Intel/AMD external displays.
options drm_kms_helper poll=1
EOF
chmod 0644 "${ROOTFS}/etc/modprobe.d/eon-drm.conf"

cat > "${ROOTFS}/etc/udev/rules.d/86-eon-drm-hotplug.rules" <<'EOF'
# Ensure desktop session users can access DRM cards/render nodes and hotplug external displays.
SUBSYSTEM=="drm", KERNEL=="card[0-9]*", GROUP="video", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="drm", KERNEL=="renderD[0-9]*", GROUP="render", MODE="0666", TAG+="uaccess"
EOF
chmod 0644 "${ROOTFS}/etc/udev/rules.d/86-eon-drm-hotplug.rules"

cat > "${ROOTFS}/etc/modules" <<'EOF'
af_packet
ipv6
i2c-dev
i2c-hid
i2c-hid-acpi
hid-multitouch
elan_i2c
synaptics_i2c
psmouse
uhid
hidp
rfcomm
bnep
EOF
chmod 0644 "${ROOTFS}/etc/modules"

cat > "${ROOTFS}/etc/fstab" <<'EOF'
# <fs>      <mountpoint>  <type>  <opts>                                   <dump> <pass>
tmpfs       /tmp          tmpfs   defaults,noexec,nosuid,nodev,mode=1777   0      0
tmpfs       /dev/shm      tmpfs   defaults,noexec,nosuid,nodev,mode=1777   0      0
EOF
chmod 0644 "${ROOTFS}/etc/fstab"

# ---------------------------------------------------------------------------
# 4. User & Privilege Configuration (eon + doas)
# ---------------------------------------------------------------------------
step "01.4: Configuring user 'one', groups, and doas privileges"

for grp in wheel users netdev video audio input plugdev; do
    chroot_exec sh -c "getent group '${grp}' >/dev/null || addgroup '${grp}'"
done

if ! chroot_exec id -u one >/dev/null 2>&1; then
    chroot_exec useradd -m -s /bin/bash -G wheel,users,netdev,video,audio,input,plugdev -c "OneOS User" one
else
    chroot_exec usermod -s /bin/bash -a -G wheel,users,netdev,video,audio,input,plugdev one
fi

printf 'one:%s\nroot:%s\n' "$ONEOS_USER_PASS" "$ONEOS_ROOT_PASS" | chroot_exec chpasswd

mkdir -p "${ROOTFS}/etc/doas.d"
cat > "${ROOTFS}/etc/doas.d/doas.conf" <<'EOF'
permit persist :wheel
EOF
chmod 0400 "${ROOTFS}/etc/doas.d/doas.conf"
chroot_exec doas -C /etc/doas.d/doas.conf

# ---------------------------------------------------------------------------
# 5. Bootloader (Limine) & Silent Boot Splash (Plymouth)
# ---------------------------------------------------------------------------
step "01.5: Configuring Limine bootloader and custom Plymouth splash"

mkdir -p "${ROOTFS}/boot/limine"
cat > "${ROOTFS}/boot/limine/limine.conf" <<'EOF'
timeout: 0
quiet: yes

/OneOS
    protocol: linux
    path: boot():/boot/vmlinuz-lts
    module_path: boot():/boot/amd-ucode.img
    module_path: boot():/boot/intel-ucode.img
    module_path: boot():/boot/initramfs-lts
    cmdline: oneos.label=ONEOS amdgpu.dc=1 iommu=pt quiet splash loglevel=0 udev.log_level=0 rd.udev.log_level=0 vt.global_cursor_default=0 plymouth.use-simpledrm plymouth.ignore-serial-consoles nowatchdog

/OneOS (Verbose Recovery)
    protocol: linux
    path: boot():/boot/vmlinuz-lts
    module_path: boot():/boot/amd-ucode.img
    module_path: boot():/boot/intel-ucode.img
    module_path: boot():/boot/initramfs-lts
    cmdline: oneos.label=ONEOS amdgpu.dc=1 iommu=pt oneos.verbose loglevel=4
EOF
chmod 0644 "${ROOTFS}/boot/limine/limine.conf"

PLYMOUTH_THEME_DIR="${ROOTFS}/usr/share/plymouth/themes/oneos"
mkdir -p "$PLYMOUTH_THEME_DIR" "${ROOTFS}/etc/plymouth"
install -m 0644 "${PROJECT_DIR}/Logo.png" "${PLYMOUTH_THEME_DIR}/logo.png"

cat > "${PLYMOUTH_THEME_DIR}/oneos.plymouth" <<'EOF'
[Plymouth Theme]
Name=OneOS
Description=OneOS silent boot splash
ModuleName=script

[script]
ImageDir=/usr/share/plymouth/themes/oneos
ScriptFile=/usr/share/plymouth/themes/oneos/oneos.script
EOF
chmod 0644 "${PLYMOUTH_THEME_DIR}/oneos.plymouth"

cat > "${PLYMOUTH_THEME_DIR}/oneos.script" <<'EOF'
Window.SetBackgroundTopColor(0.0, 0.0, 0.0);
Window.SetBackgroundBottomColor(0.0, 0.0, 0.0);

logo.raw = Image("logo.png");
raw_w = logo.raw.GetWidth();
raw_h = logo.raw.GetHeight();
logo.sprite = Sprite();
logo.sprite.SetZ(100);
logo.sprite.SetOpacity(1);

last_w = -1;
last_h = -1;
last_x = -1;
last_y = -1;

fun layout_logo()
{
    cur_w = Window.GetWidth();
    cur_h = Window.GetHeight();
    cur_x = Window.GetX();
    cur_y = Window.GetY();

    if (cur_w <= 0 || cur_h <= 0 || raw_w <= 0 || raw_h <= 0)
        return;

    if (cur_w != last_w || cur_h != last_h || cur_x != last_x || cur_y != last_y)
    {
        # Logo.png is a full-screen 16:9 black canvas with centered ONE logo; scale proportionally to fit.
        scale_w = cur_w / raw_w;
        scale_h = cur_h / raw_h;
        if (scale_w < scale_h)
            scale = scale_w;
        else
            scale = scale_h;

        target_w = Math.Int(raw_w * scale);
        target_h = Math.Int(raw_h * scale);
        if (target_w < 1) target_w = 1;
        if (target_h < 1) target_h = 1;

        logo.img = logo.raw.Scale(target_w, target_h);
        logo.sprite.SetImage(logo.img);
        logo.sprite.SetX(cur_x + Math.Int((cur_w - logo.img.GetWidth()) / 2));
        logo.sprite.SetY(cur_y + Math.Int((cur_h - logo.img.GetHeight()) / 2));
        logo.sprite.SetZ(100);
        logo.sprite.SetOpacity(1);

        last_w = cur_w;
        last_h = cur_h;
        last_x = cur_x;
        last_y = cur_y;
    }
}

layout_logo();

fun refresh_callback()
{
    layout_logo();
}
Plymouth.SetRefreshFunction(refresh_callback);

fun quit_callback()
{
    logo.sprite.SetOpacity(1);
}
Plymouth.SetQuitFunction(quit_callback);
EOF
chmod 0644 "${PLYMOUTH_THEME_DIR}/oneos.script"

cat > "${ROOTFS}/etc/plymouth/plymouthd.conf" <<'EOF'
[Daemon]
Theme=oneos
ShowDelay=0
DeviceTimeout=5
UseSimpledrm=true
EOF
chmod 0644 "${ROOTFS}/etc/plymouth/plymouthd.conf"

chroot_exec plymouth-set-default-theme oneos

# OpenRC service wrappers for Plymouth (since Alpine provides plymouth-openrc-plugin).
mkdir -p "${ROOTFS}/etc/init.d"
cat > "${ROOTFS}/etc/init.d/plymouth" <<'EOF'
#!/sbin/openrc-run

name="plymouth"
description="Plymouth graphical boot splash"

depend() {
    after udev-settle
    before modules
}

start() {
    ebegin "Starting Plymouth boot splash"
    mkdir -p /run/plymouth
    if /usr/bin/plymouth --ping 2>/dev/null; then
        /usr/bin/plymouth update-root-fs --read-write 2>/dev/null || true
    elif grep -qw splash /proc/cmdline; then
        /usr/sbin/plymouthd --mode=boot --pid-file=/run/plymouth/pid --attach-to-session --ignore-serial-consoles --no-boot-log 2>/dev/null || true
        /usr/bin/plymouth show-splash 2>/dev/null || true
    fi
    eend 0
}
EOF
chmod 0755 "${ROOTFS}/etc/init.d/plymouth"

cat > "${ROOTFS}/etc/init.d/plymouth-quit" <<'EOF'
#!/sbin/openrc-run

name="plymouth-quit"
description="Terminate Plymouth cleanly before display manager"

depend() {
    after localmount bootmisc dbus elogind
    before display-manager
}

start() {
    ebegin "Stopping Plymouth boot splash"
    if /usr/bin/plymouth --ping 2>/dev/null; then
        /usr/bin/plymouth quit --retain-splash 2>/dev/null || true
    fi
    eend 0
}
EOF
chmod 0755 "${ROOTFS}/etc/init.d/plymouth-quit"

cat > "${ROOTFS}/etc/init.d/plymouth-shutdown" <<'EOF'
#!/sbin/openrc-run

name="plymouth-shutdown"
description="Show OneOS Plymouth splash during shutdown and reboot"

depend() {
    before killprocs
}

start() {
    ebegin "Starting Plymouth shutdown splash"
    mkdir -p /run/plymouth
    if /usr/bin/plymouth --ping 2>/dev/null; then
        /usr/bin/plymouth change-mode --shutdown 2>/dev/null || true
    else
        /usr/sbin/plymouthd --mode=shutdown --pid-file=/run/plymouth/pid --attach-to-session --ignore-serial-consoles --no-boot-log 2>/dev/null || true
    fi
    /usr/bin/plymouth show-splash 2>/dev/null || true
    eend 0
}
EOF
chmod 0755 "${ROOTFS}/etc/init.d/plymouth-shutdown"

mkdir -p "${ROOTFS}/etc/mkinitfs/features.d"
cat > "${ROOTFS}/etc/mkinitfs/features.d/overlay.modules" <<'EOF'
kernel/fs/overlayfs
EOF

cat > "${ROOTFS}/etc/mkinitfs/features.d/plymouth.files" <<'EOF'
/usr/sbin/plymouthd
/usr/bin/plymouth
/usr/libexec/plymouth/plymouthd-fd-escrow
/usr/lib/plymouth/script.so
/usr/lib/plymouth/text.so
/usr/lib/plymouth/details.so
/usr/lib/plymouth/renderers/drm.so
/usr/lib/plymouth/renderers/frame-buffer.so
/etc/plymouth/plymouthd.conf
/usr/share/plymouth/plymouthd.defaults
/usr/share/plymouth/themes/oneos
/usr/share/plymouth/themes/text
/usr/share/plymouth/themes/details
/sbin/udevd
/bin/udevadm
/etc/udev/udev.conf
/usr/lib/udev/rules.d/50-udev-default.rules
/usr/lib/udev/rules.d/60-drm.rules
/usr/lib/udev/rules.d/60-input-id.rules
/usr/lib/udev/rules.d/71-seat.rules
/usr/lib/udev/rules.d/80-drivers.rules
EOF

cat > "${ROOTFS}/etc/mkinitfs/mkinitfs.conf" <<'EOF'
features="ata base cdrom kms mmc nvme overlay plymouth scsi squashfs usb vfat virtio"
EOF

KVER="$(detect_kernel_version "$ROOTFS")"
log "Rebuilding initramfs for kernel ${KVER} with KMS and Plymouth"
chroot_exec mkinitfs -C zstd "$KVER"

# ---------------------------------------------------------------------------
# 6. Conflict-Free Networking, Bluetooth & OpenRC Runlevels
# ---------------------------------------------------------------------------
step "01.6: Configuring NetworkManager, Bluetooth, and OpenRC runlevels"

printf 'oneos\n' > "${ROOTFS}/etc/hostname"
cat > "${ROOTFS}/etc/hosts" <<'EOF'
127.0.0.1   localhost oneos
::1         localhost oneos ip6-localhost ip6-loopback
EOF
chmod 0644 "${ROOTFS}/etc/hostname" "${ROOTFS}/etc/hosts"

mkdir -p "${ROOTFS}/etc/network"
cat > "${ROOTFS}/etc/network/interfaces" <<'EOF'
auto lo
iface lo inet loopback
EOF
chmod 0644 "${ROOTFS}/etc/network/interfaces"

mkdir -p "${ROOTFS}/etc/NetworkManager/conf.d" "${ROOTFS}/etc/conf.d" "${ROOTFS}/etc/init.d"
cat > "${ROOTFS}/etc/NetworkManager/conf.d/10-eon-network.conf" <<'EOF'
[main]
plugins=keyfile

[ifupdown]
managed=true

[device]
wifi.scan-rand-mac-address=no

[connection]
wifi.powersave=2
EOF
chmod 0644 "${ROOTFS}/etc/NetworkManager/conf.d/10-eon-network.conf"

cat > "${ROOTFS}/etc/conf.d/networkmanager" <<'EOF'
rc_need="dbus"
rc_after="udev-settle hwdrivers modules eon-hw-ready"
EOF
chmod 0644 "${ROOTFS}/etc/conf.d/networkmanager"

cat > "${ROOTFS}/etc/init.d/eon-hw-ready" <<'EOF'
#!/sbin/openrc-run

description="Coldplug input, backlight, and Wi-Fi hardware and normalize runtime permissions"

depend() {
    need sysfs udev
    after modules hwdrivers udev-settle udev-postmount
    before networkmanager cosmic-greeter-daemon cosmic-greeter
}

start() {
    ebegin "Finalizing hardware initialization (input, backlight, Wi-Fi)"
    find /sys/devices -name modalias -type f -print0 2>/dev/null \
        | xargs -0 sort -u \
        | xargs modprobe -b -a 2>/dev/null || true

    if command -v udevadm >/dev/null 2>&1; then
        udevadm trigger --type=subsystems --action=add >/dev/null 2>&1 || true
        udevadm trigger --type=devices --action=change --subsystem-match=input --subsystem-match=backlight --subsystem-match=drm >/dev/null 2>&1 || true
        udevadm trigger --type=devices --action=add --subsystem-match=net >/dev/null 2>&1 || true
        udevadm settle --timeout=5 >/dev/null 2>&1 || true
    fi

    for bl in /sys/class/backlight/*/brightness; do
        [ -e "$bl" ] || continue
        chgrp video "$bl" 2>/dev/null || true
        chmod 0664 "$bl" 2>/dev/null || true
    done

    if command -v rfkill >/dev/null 2>&1; then
        rfkill unblock wifi >/dev/null 2>&1 || true
        rfkill unblock bluetooth >/dev/null 2>&1 || true
    fi
    eend 0
}
EOF
chmod 0755 "${ROOTFS}/etc/init.d/eon-hw-ready"

chroot_exec udevadm hwdb --update >/dev/null 2>&1 || true

# Ensure legacy networking and standalone wpa_supplicant never conflict with NetworkManager.
del_rc_service networking
del_rc_service wpa_supplicant

# sysinit
add_rc_service sysfs sysinit
add_rc_service devfs sysinit
add_rc_service dmesg sysinit
add_rc_service hwdrivers sysinit
add_rc_service cgroups sysinit
add_rc_service udev sysinit
add_rc_service udev-trigger sysinit
add_rc_service udev-settle sysinit
add_rc_service plymouth sysinit

# boot
add_rc_service modules boot
add_rc_service sysctl boot
add_rc_service hostname boot
add_rc_service bootmisc boot
add_rc_service localmount boot
add_rc_service seedrng boot
add_rc_service zram-init boot
add_rc_service udev-postmount boot
add_rc_service eon-hw-ready boot

# Alpine 3.25 ships systemd units (not OpenRC init scripts) for upower and power-profiles-daemon.
# Provide lightweight supervise-daemon services so org.freedesktop.UPower and
# org.freedesktop.UPower.PowerProfiles are active before COSMIC Settings queries them.
if [ -x "${ROOTFS}/usr/libexec/upowerd" ]; then
    cat > "${ROOTFS}/etc/init.d/upower" <<'EOF'
#!/sbin/openrc-run

supervisor=supervise-daemon
name="UPower Daemon"
description="Daemon for power and battery management"
command="/usr/libexec/upowerd"
rc_timeout_stopsec="5"

depend() {
	need dbus localmount udev
	after elogind polkit
}

start_pre() {
	checkpath -d -m 0755 /var/lib/upower
}
EOF
    chmod 0755 "${ROOTFS}/etc/init.d/upower"
fi

if [ -x "${ROOTFS}/usr/libexec/power-profiles-daemon" ]; then
    cat > "${ROOTFS}/etc/init.d/power-profiles-daemon" <<'EOF'
#!/sbin/openrc-run

supervisor=supervise-daemon
name="Power Profiles Daemon"
description="Power profiles backend (org.freedesktop.UPower.PowerProfiles)"
command="/usr/libexec/power-profiles-daemon"
rc_timeout_stopsec="5"

depend() {
	need dbus localmount udev
	after upower elogind polkit
}

start_pre() {
	checkpath -d -m 0755 /var/lib/power-profiles-daemon
}
EOF
    chmod 0755 "${ROOTFS}/etc/init.d/power-profiles-daemon"
fi

if [ -x "${ROOTFS}/usr/libexec/accounts-daemon" ]; then
    cat > "${ROOTFS}/etc/init.d/accounts-daemon" <<'EOF'
#!/sbin/openrc-run

supervisor=supervise-daemon
name="AccountsService Daemon"
description="D-Bus interface for user accounts and profile avatars (org.freedesktop.Accounts)"
command="/usr/libexec/accounts-daemon"
rc_timeout_stopsec="5"

depend() {
	need dbus localmount
	after elogind polkit
	before cosmic-greeter-daemon cosmic-greeter
}

start_pre() {
	checkpath -d -m 0775 /var/lib/AccountsService
	checkpath -d -m 0775 /var/lib/AccountsService/icons
	checkpath -d -m 0700 /var/lib/AccountsService/users
}
EOF
    chmod 0755 "${ROOTFS}/etc/init.d/accounts-daemon"
fi

# Install Eon OS org.freedesktop.timedate1 daemon (timezone + NTP for COSMIC Settings & OpenRC).
TIMEDATED_SRC="${PROJECT_DIR}/services/eon-timedated"
if [ -f "${TIMEDATED_SRC}/eon-timedated" ]; then
    mkdir -p \
        "${ROOTFS}/usr/libexec" \
        "${ROOTFS}/usr/share/dbus-1/system.d" \
        "${ROOTFS}/usr/share/dbus-1/system-services" \
        "${ROOTFS}/usr/share/polkit-1/actions" \
        "${ROOTFS}/etc/init.d"
    install -m 0755 "${TIMEDATED_SRC}/eon-timedated" "${ROOTFS}/usr/libexec/eon-timedated"
    install -m 0644 "${TIMEDATED_SRC}/org.freedesktop.timedate1.conf" "${ROOTFS}/usr/share/dbus-1/system.d/org.freedesktop.timedate1.conf"
    install -m 0644 "${TIMEDATED_SRC}/org.freedesktop.timedate1.service" "${ROOTFS}/usr/share/dbus-1/system-services/org.freedesktop.timedate1.service"
    install -m 0644 "${TIMEDATED_SRC}/org.freedesktop.timedate1.policy" "${ROOTFS}/usr/share/polkit-1/actions/org.freedesktop.timedate1.policy"
    install -m 0755 "${TIMEDATED_SRC}/eon-timedated.initd" "${ROOTFS}/etc/init.d/eon-timedated"
fi

# Install passive session D-Bus notification monitor bridge for eon-applet-hub.
if [ -f "${PROJECT_DIR}/services/eon-notify-bridge/eon-notify-bridge" ]; then
    mkdir -p "${ROOTFS}/usr/libexec"
    install -m 0755 "${PROJECT_DIR}/services/eon-notify-bridge/eon-notify-bridge" "${ROOTFS}/usr/libexec/eon-notify-bridge"
fi

# Set a sensible default timezone for Live ISO (overridden by eon-installer or COSMIC Settings).
if [ ! -e "${ROOTFS}/etc/localtime" ] && [ -f "${ROOTFS}/usr/share/zoneinfo/Europe/Kyiv" ]; then
    ln -sf /usr/share/zoneinfo/Europe/Kyiv "${ROOTFS}/etc/localtime"
    printf 'Europe/Kyiv\n' > "${ROOTFS}/etc/timezone"
    chmod 0644 "${ROOTFS}/etc/timezone"
fi

# default
add_rc_service dbus default
add_rc_service elogind default
add_rc_service polkit default
add_rc_service networkmanager default
add_rc_service bluetooth default
cat > "${ROOTFS}/etc/conf.d/bluetooth" <<'EOF'
rc_need="dbus"
rc_after="udev-settle hwdrivers modules eon-hw-ready"
EOF
chmod 0644 "${ROOTFS}/etc/conf.d/bluetooth"
mkdir -p "${ROOTFS}/etc/bluetooth"
install -m 0644 "${PROJECT_DIR}/config/bluetooth/main.conf" "${ROOTFS}/etc/bluetooth/main.conf"
install -m 0644 "${PROJECT_DIR}/config/bluetooth/input.conf" "${ROOTFS}/etc/bluetooth/input.conf"
add_rc_service plymouth-quit default
if [ -x "${ROOTFS}/etc/init.d/chronyd" ]; then
    add_rc_service chronyd default
fi
if [ -x "${ROOTFS}/etc/init.d/eon-timedated" ]; then
    add_rc_service eon-timedated default
fi
if [ -x "${ROOTFS}/etc/init.d/upower" ]; then
    add_rc_service upower default
fi
if [ -x "${ROOTFS}/etc/init.d/power-profiles-daemon" ]; then
    add_rc_service power-profiles-daemon default
fi
if [ -x "${ROOTFS}/etc/init.d/accounts-daemon" ]; then
    add_rc_service accounts-daemon default
fi

# shutdown
add_rc_service plymouth-shutdown shutdown
add_rc_service killprocs shutdown
add_rc_service savecache shutdown
add_rc_service mount-ro shutdown

# Silence OpenRC console output and keep tty1 clean for Plymouth -> display manager handoff.
mkdir -p "${ROOTFS}/usr/libexec"
cat > "${ROOTFS}/usr/libexec/eon-openrc-quiet" <<'EOF'
#!/bin/sh
# Silence OpenRC boot/shutdown output on tty1 unless eon.verbose is set on kernel cmdline.
if grep -qw 'eon\.verbose' /proc/cmdline 2>/dev/null; then
    exec /sbin/openrc "$@"
fi
mkdir -p /run 2>/dev/null || true
if ( : >> /run/openrc-boot.log ) 2>/dev/null; then
    exec /sbin/openrc "$@" >> /run/openrc-boot.log 2>&1
fi
exec /sbin/openrc "$@" >/dev/null 2>&1
EOF
chmod 0755 "${ROOTFS}/usr/libexec/eon-openrc-quiet"

cat > "${ROOTFS}/etc/inittab" <<'EOF'
# /etc/inittab — OneOS silent boot (OpenRC logged to /run/openrc-boot.log; TTY2-TTY6 for recovery)

::sysinit:/usr/libexec/eon-openrc-quiet sysinit
::sysinit:/usr/libexec/eon-openrc-quiet boot
::wait:/usr/libexec/eon-openrc-quiet default

# Keep tty1 clean for Plymouth and the display manager; recovery shells remain available on Ctrl+Alt+F2..F6.
tty2::respawn:/sbin/getty 38400 tty2
tty3::respawn:/sbin/getty 38400 tty3
tty4::respawn:/sbin/getty 38400 tty4
tty5::respawn:/sbin/getty 38400 tty5
tty6::respawn:/sbin/getty 38400 tty6

::ctrlaltdel:/sbin/reboot
::shutdown:/usr/libexec/eon-openrc-quiet shutdown
EOF
chmod 0644 "${ROOTFS}/etc/inittab"

cat > "${ROOTFS}/etc/issue" <<'EOF'
OneOS 1.0 (\l)

EOF
chmod 0644 "${ROOTFS}/etc/issue"

# ---------------------------------------------------------------------------
# 7. PipeWire + WirePlumber XDG Autostart (Non-systemd Session)
# ---------------------------------------------------------------------------
step "01.7: Configuring ordered PipeWire & WirePlumber XDG autostart"

mkdir -p "${ROOTFS}/usr/libexec" "${ROOTFS}/etc/xdg/autostart"
cat > "${ROOTFS}/usr/libexec/eon-pipewire-start" <<'EOF'
#!/bin/sh
# Ordered PipeWire + pipewire-pulse + WirePlumber startup for OpenRC sessions.

set -eu

if [ -z "${XDG_RUNTIME_DIR:-}" ]; then
    XDG_RUNTIME_DIR="/run/user/$(id -u)"
    export XDG_RUNTIME_DIR
fi
mkdir -p "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"

if ! pgrep -u "$(id -u)" -x pipewire >/dev/null 2>&1; then
    /usr/bin/pipewire >/dev/null 2>&1 &
fi

# Wait up to 3 seconds for the PipeWire socket before starting dependent daemons.
i=0
while [ ! -S "${XDG_RUNTIME_DIR}/pipewire-0" ] && [ "$i" -lt 30 ]; do
    sleep 0.1
    i=$((i + 1))
done

if ! pgrep -u "$(id -u)" -x pipewire-pulse >/dev/null 2>&1; then
    /usr/bin/pipewire-pulse >/dev/null 2>&1 &
fi

if ! pgrep -u "$(id -u)" -x wireplumber >/dev/null 2>&1; then
    /usr/bin/wireplumber >/dev/null 2>&1 &
fi
EOF
chmod 0755 "${ROOTFS}/usr/libexec/eon-pipewire-start"

cat > "${ROOTFS}/etc/xdg/autostart/eon-pipewire.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Eon PipeWire Audio Session
Exec=/usr/libexec/eon-pipewire-start
OnlyShowIn=COSMIC;GNOME;XFCE;KDE;LXQt;MATE;Cinnamon;
X-GNOME-Autostart-Phase=Initialization
X-GNOME-Autostart-enabled=true
NoDisplay=true
EOF
chmod 0644 "${ROOTFS}/etc/xdg/autostart/eon-pipewire.desktop"

# ---------------------------------------------------------------------------
# 8. Flatpak, Flathub Repository & Polkit Rules
# ---------------------------------------------------------------------------
step "01.8: Configuring Flathub repository via dbus-run-session and Polkit rules"

chroot_exec dbus-run-session -- sh -ec '
    flatpak remote-add --if-not-exists --system flathub https://dl.flathub.org/repo/flathub.flatpakrepo
    if flatpak info --system io.github.kolunmi.Bazaar >/dev/null 2>&1; then
        flatpak uninstall --system -y --noninteractive io.github.kolunmi.Bazaar || true
        flatpak uninstall --system --unused -y --noninteractive || true
    fi
    flatpak update --system --appstream -y --noninteractive || true
'

mkdir -p "${ROOTFS}/etc/polkit-1/rules.d"
cat > "${ROOTFS}/etc/polkit-1/rules.d/50-flatpak.rules" <<'EOF'
/* Allow Eon OS desktop users to manage system-wide Flatpak apps without prompts. */
polkit.addRule(function(action, subject) {
    if (action.id.indexOf("org.freedesktop.Flatpak.") === 0 &&
        subject.isInGroup("users")) {
        return polkit.Result.YES;
    }
});
EOF
chmod 0644 "${ROOTFS}/etc/polkit-1/rules.d/50-flatpak.rules"

cat > "${ROOTFS}/etc/polkit-1/rules.d/51-network-power.rules" <<'EOF'
/* Allow Eon OS desktop users and greeter session to manage network, Bluetooth, storage, and power actions seamlessly. */
polkit.addRule(function(action, subject) {
    if ((subject.isInGroup("users") || subject.isInGroup("wheel") || subject.isInGroup("netdev") || subject.isInGroup("plugdev")) && (
        action.id.indexOf("org.freedesktop.NetworkManager.") === 0 ||
        action.id.indexOf("org.freedesktop.login1.") === 0 ||
        action.id.indexOf("org.freedesktop.upower.") === 0 ||
        action.id.indexOf("org.freedesktop.UPower.") === 0 ||
        action.id.indexOf("net.hadess.PowerProfiles.") === 0 ||
        action.id.indexOf("org.bluez.") === 0 ||
        action.id.indexOf("org.freedesktop.rfkill.") === 0 ||
        action.id.indexOf("org.freedesktop.udisks2.") === 0 ||
        action.id.indexOf("org.freedesktop.timedate1.") === 0
    )) {
        return polkit.Result.YES;
    }
    if ((subject.user === "eon-greeter" || subject.user === "cosmic-greeter") && (
        action.id.indexOf("org.freedesktop.login1.power-off") === 0 ||
        action.id.indexOf("org.freedesktop.login1.reboot") === 0 ||
        action.id.indexOf("org.freedesktop.login1.suspend") === 0
    )) {
        return polkit.Result.YES;
    }
});
EOF
chmod 0644 "${ROOTFS}/etc/polkit-1/rules.d/51-network-power.rules"

# ---------------------------------------------------------------------------
# 9. OS Branding, Fluent Icons & Inter Font
# ---------------------------------------------------------------------------
step "01.9: Applying OneOS branding, Fluent icon theme, and font cache"

mkdir -p \
    "${ROOTFS}/usr/share/icons/hicolor/128x128/apps" \
    "${ROOTFS}/usr/share/icons/hicolor/256x256/apps" \
    "${ROOTFS}/usr/share/icons/hicolor/512x512/apps" \
    "${ROOTFS}/usr/share/icons/hicolor/scalable/apps" \
    "${ROOTFS}/usr/share/pixmaps"

# Install Logo.svg as the system About/app icon (scalable SVG + rasterized PNG sizes).
install -m 0644 "${PROJECT_DIR}/Logo.svg" "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/eon-os-logo.svg"
install -m 0644 "${PROJECT_DIR}/Logo.svg" "${ROOTFS}/usr/share/pixmaps/eon-os-logo.svg"

if command -v python3 >/dev/null 2>&1 && python3 -c 'import gi; gi.require_version("Rsvg", "2.0"); gi.require_version("GdkPixbuf", "2.0"); from gi.repository import Rsvg, GdkPixbuf' >/dev/null 2>&1; then
    python3 - "${PROJECT_DIR}/Logo.svg" "${ROOTFS}/usr/share/icons/hicolor" "${ROOTFS}/usr/share/pixmaps/eon-os-logo.png" <<'PYEOF'
import os
import sys
import gi

gi.require_version("Rsvg", "2.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf, Rsvg

src_svg, hicolor_dir, pixmap_png = sys.argv[1], sys.argv[2], sys.argv[3]
handle = Rsvg.Handle.new_from_file(src_svg)
base_pb = handle.get_pixbuf()
for size in (128, 256, 512):
    scaled = base_pb.scale_simple(size, size, GdkPixbuf.InterpType.HYPER)
    out_path = os.path.join(hicolor_dir, f"{size}x{size}", "apps", "eon-os-logo.png")
    scaled.savev(out_path, "png", [], [])
    if size == 256:
        scaled.savev(pixmap_png, "png", [], [])
PYEOF
    chmod 0644 "${ROOTFS}/usr/share/icons/hicolor/"*/apps/eon-os-logo.png "${ROOTFS}/usr/share/pixmaps/eon-os-logo.png"
elif command -v rsvg-convert >/dev/null 2>&1; then
    for size in 128 256 512; do
        rsvg-convert -w "$size" -h "$size" -o "${ROOTFS}/usr/share/icons/hicolor/${size}x${size}/apps/eon-os-logo.png" "${PROJECT_DIR}/Logo.svg"
        chmod 0644 "${ROOTFS}/usr/share/icons/hicolor/${size}x${size}/apps/eon-os-logo.png"
    done
    cp "${ROOTFS}/usr/share/icons/hicolor/256x256/apps/eon-os-logo.png" "${ROOTFS}/usr/share/pixmaps/eon-os-logo.png"
    chmod 0644 "${ROOTFS}/usr/share/pixmaps/eon-os-logo.png"
elif [ -f "${PROJECT_DIR}/EONos.png" ]; then
    install -m 0644 "${PROJECT_DIR}/EONos.png" "${ROOTFS}/usr/share/icons/hicolor/256x256/apps/eon-os-logo.png"
    install -m 0644 "${PROJECT_DIR}/EONos.png" "${ROOTFS}/usr/share/pixmaps/eon-os-logo.png"
fi

install -m 0644 "${PROJECT_DIR}/eon-os-logo.png" "${ROOTFS}/usr/share/pixmaps/eon-os-banner.png"
install -m 0644 "${PROJECT_DIR}/ascii.png" "${ROOTFS}/usr/share/pixmaps/eon-ascii.png"

# Generate crisp 24-bit ANSI gradient ASCII logo matching ascii.png and configure Fastfetch system-wide.
mkdir -p "${ROOTFS}/usr/share/eon" "${ROOTFS}/etc/xdg/fastfetch" "${ROOTFS}/etc/fastfetch"
if command -v python3 >/dev/null 2>&1; then
    python3 - "${ROOTFS}/usr/share/eon/eon-ascii.txt" <<'PYEOF'
import sys

lines = [
    " ██████╗ ███╗   ██╗███████╗   ██████╗ ███████╗",
    "██╔═══██╗████╗  ██║██╔════╝  ██╔═══██╗██╔════╝",
    "██║   ██║██╔██╗ ██║█████╗    ██║   ██║███████╗",
    "██║   ██║██║╚██╗██║██╔══╝    ██║   ██║╚════██║",
    "╚██████╔╝██║ ╚████║███████╗  ╚██████╔╝███████║",
    " ╚═════╝ ╚═╝  ╚═══╝╚══════╝   ╚═════╝ ╚══════╝",
]
start_rgb = (55, 199, 201)
end_rgb = (236, 237, 238)
width = max(len(line) for line in lines)

out_lines = []
for line in lines:
    buf = []
    for idx, ch in enumerate(line):
        if ch == " ":
            buf.append(" ")
        else:
            t = idx / max(1, width - 1)
            r = round(start_rgb[0] + (end_rgb[0] - start_rgb[0]) * t)
            g = round(start_rgb[1] + (end_rgb[1] - start_rgb[1]) * t)
            b = round(start_rgb[2] + (end_rgb[2] - start_rgb[2]) * t)
            buf.append(f"\x1b[38;2;{r};{g};{b}m{ch}")
    buf.append("\x1b[0m")
    out_lines.append("".join(buf))

with open(sys.argv[1], "w", encoding="utf-8") as f:
    f.write("\n".join(out_lines) + "\n")
PYEOF
else
    cat > "${ROOTFS}/usr/share/eon/eon-ascii.txt" <<'EOF'
 ██████╗ ███╗   ██╗███████╗   ██████╗ ███████╗
██╔═══██╗████╗  ██║██╔════╝  ██╔═══██╗██╔════╝
██║   ██║██╔██╗ ██║█████╗    ██║   ██║███████╗
██║   ██║██║╚██╗██║██╔══╝    ██║   ██║╚════██║
╚██████╔╝██║ ╚████║███████╗  ╚██████╔╝███████║
 ╚═════╝ ╚═╝  ╚═══╝╚══════╝   ╚═════╝ ╚══════╝
EOF
fi
chmod 0644 "${ROOTFS}/usr/share/eon/eon-ascii.txt"

cat > "${ROOTFS}/etc/xdg/fastfetch/config.jsonc" <<'EOF'
{
  "$schema": "https://github.com/fastfetch-cli/fastfetch/raw/dev/doc/json_schema.json",
  "logo": {
    "type": "file-raw",
    "source": "/usr/share/eon/eon-ascii.txt",
    "position": "top",
    "padding": {
      "top": 1,
      "left": 1,
      "bottom": 1
    }
  },
  "display": {
    "separator": " ❯ ",
    "color": {
      "keys": "38;2;55;199;201",
      "title": "38;2;130;215;217"
    }
  },
  "modules": [
    "title",
    "separator",
    "os",
    "host",
    "kernel",
    "uptime",
    "packages",
    "shell",
    "de",
    "wm",
    "theme",
    "icons",
    "terminal",
    "cpu",
    "gpu",
    "memory",
    "swap",
    "disk",
    "localip",
    "break",
    "colors"
  ]
}
EOF
chmod 0644 "${ROOTFS}/etc/xdg/fastfetch/config.jsonc"
cp "${ROOTFS}/etc/xdg/fastfetch/config.jsonc" "${ROOTFS}/etc/fastfetch/config.jsonc"
chmod 0644 "${ROOTFS}/etc/fastfetch/config.jsonc"

chroot_exec gtk-update-icon-cache -f -t /usr/share/icons/hicolor

rm -f "${ROOTFS}/etc/os-release"
cat > "${ROOTFS}/etc/os-release" <<'EOF'
NAME="OneOS"
PRETTY_NAME="OneOS"
ID=oneos
ID_LIKE=alpine
VERSION_ID=1.0
LOGO=eon-os-logo
EOF
chmod 0644 "${ROOTFS}/etc/os-release"

# Install Fluent icon theme from Alkansius/Fluent-icon-Eon-OS.git (requires GNU coreutils ln -sr / cp -rT)
if [ -f "${ROOTFS}/usr/share/icons/Fluent-dark/index.theme" ] && [ -d "${ROOTFS}/usr/share/icons/Fluent-dark/scalable/apps" ]; then
    log "Fluent icon theme already installed; reusing existing /usr/share/icons/Fluent-dark"
elif [ -f "${PROJECT_DIR}/build/share/icons/Fluent-dark/index.theme" ] && [ -d "${PROJECT_DIR}/build/share/icons/Fluent-dark/scalable/apps" ] && [ -d "${PROJECT_DIR}/build/share/icons/.Fluent-base" ]; then
    log "Installing pre-staged Fluent icon theme (including .Fluent* base dirs) from build/share/icons/"
    rm -rf "${ROOTFS}/usr/share/icons/Fluent"* "${ROOTFS}/usr/share/icons/.Fluent"*
    cp -a "${PROJECT_DIR}/build/share/icons/Fluent"* "${PROJECT_DIR}/build/share/icons/.Fluent"* "${ROOTFS}/usr/share/icons/"
else
    rm -rf "${ROOTFS}/tmp/fluent-icon-src" "${ROOTFS}/usr/share/icons/Fluent"* "${ROOTFS}/usr/share/icons/.Fluent"*
    chroot_exec apk add --no-cache --virtual .eon-fluent-deps coreutils
    chroot_exec git clone --depth 1 "$FLUENT_ICON_REPO" /tmp/fluent-icon-src
    chroot_exec sh -ec 'cd /tmp/fluent-icon-src && bash ./install.sh -d /usr/share/icons -n Fluent'
    rm -rf "${ROOTFS}/tmp/fluent-icon-src"
    chroot_exec apk del .eon-fluent-deps
fi

[ -f "${ROOTFS}/usr/share/icons/Fluent-dark/index.theme" ] && [ -d "${ROOTFS}/usr/share/icons/Fluent-dark/scalable/apps" ] || die "Fluent icon theme symlinks are broken or missing in /usr/share/icons/Fluent-dark"
for icon_dir in "${ROOTFS}/usr/share/icons/Fluent"*; do
    [ -f "${icon_dir}/index.theme" ] || continue
    chroot_exec gtk-update-icon-cache -f -t "/usr/share/icons/$(basename "$icon_dir")"
done


chroot_exec fc-cache -f

log "Stage 01 complete."
