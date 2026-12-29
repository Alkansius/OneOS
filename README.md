# OneOS

Minimalist Alpine Linux 3.25 (`musl`) Wayland operating system forked from **EONos** and **EON-DE**, built for **Ubuntu Frame-like visual purity** with an **iPhone-style desktop home screen** and **zero panels, zero docks, zero status bars, and zero floating windows**.

## Architecture

- **Base OS:** Alpine Linux 3.25 `minirootfs` (`musl`), OpenRC, `elogind`, PipeWire + WirePlumber, NetworkManager, ZRAM (`zstd`), Limine + Plymouth, Mesa/Vulkan/VA-API tuning inherited from `EONos`.
- **Compositor (`build/bin/eon-frame`):** Patched `labwc 0.20.3` with the `EON-Dark` Obsidian+Cyan theme and animations. Every normal window opens **edge-to-edge Fullscreen** and can only switch between **Fullscreen**, **2-way Split Screen**, and **4-way Split Screen** (`fixedPosition="yes"`, dragging/floating disabled).
- **Home Shell (`crates/oneos-home`):** Single lightweight Rust/GTK4/`gtk4-layer-shell` daemon on `Layer::Background`:
  - Fullscreen wallpaper + live `GSettings` → `labwc` sync bridge (`libinput`, XKB, cursor, accent color, Ambience blur).
  - Centered iPhone SpringBoard-style app grid populated live from native Alpine `.desktop` entries and browser web apps (`~/.local/share/applications` via `gio::AppInfoMonitor` & `gio::FileMonitor`).
  - Bottom Spotlight search pill (live filter, `Enter` to launch, `Esc` to clear).
- **Pure Native Alpine (No Flatpak):** Flatpak and GNOME Software are removed to minimize RAM, disk, and runtime overhead on weak and legacy hardware. `/sbin/apk` stays locked (`0700 root:root`) and `doas` denies `:wheel` direct `apk` access — system updates run strictly via OTA (`doas oneos-update` or Settings → System → Update System).
- **Old & Weak Hardware Tuning:** Automatic `GSK_RENDERER=ngl` (with `cairo` + `WLR_RENDERER=pixman` fallback when no DRM render node exists), on-demand screen locker (saves ~80–120 MB idle RAM), ZRAM (`zstd`), legacy NVIDIA/Atheros firmware, `vm.dirty_ratio=10`, and capped Firefox process/disk cache footprint.
- **Icons:** **Fluent icon pack only** (`Fluent-dark`).
- **Curated Native Alpine Apps:**
  - **Firefox** (browser, native Wayland + VA-API + low-RAM defaults), **Nautilus** (Files), **Ptyxis** (Terminal), **Text Editor**
  - **Calendar**, **Clocks**, **EON Music** (`eon-music` / Amberol fork), **Showtime** (Videos), **Loupe** (Photos), **Papers** (Documents)
  - **EON Settings**, **EON Phone** (`eon-phone` for EON Connect)
- **Weather Widget (`crates/oneos-home/src/weather.rs`):** Default fallback inside the right frosted desktop frame when there are no active notifications or MPRIS playback (free keyless Open-Meteo API + IP geolocation). Override location via `~/.config/oneos/weather.conf`:
  ```ini
  city=Kyiv
  lat=50.4501
  lon=30.5234
  ```

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Super` | Toggle Home Screen (`ToggleShowDesktop`) |
| `Super + F` / `Super + Up` | Fullscreen (1 window) |
| `Super + Left` / `Super + Right` | 2-way Split Screen (Left / Right) |
| `Super + 1` / `2` / `3` / `4` | 4-way Split Screen (TL / TR / BL / BR) |
| `Alt + Tab` / `Alt + Shift + Tab` | Switch windows (thumbnail OSD) |
| `Super + Return` | Open Ptyxis terminal |
| `Super + E` | Open Nautilus file manager |
| `Super + B` | Open Firefox browser |
| `Super + Q` | Close focused window |
| `Super + Down` | Minimize focused window |
| `Super + L` / `Super + Esc` | Lock screen |
| `Super + Shift + R` | Reconfigure `labwc` |
| `Super + Shift + E` | Exit session |
| `Print` / `Shift + Print` | Area / full screenshot |

## Building & Previewing

Build Rust binaries inside Alpine 3.25 (`musl`):

```bash
./scripts/build-shell.sh --release
```

Preview nested inside your current Wayland session:

```bash
./scripts/run-nested.sh
```

Build the hybrid BIOS/UEFI Live ISO (`out/OneOS.iso`, default user `one` / password `one`):

```bash
sudo ./scripts/build.sh --clean
```

Test in QEMU:

```bash
qemu-system-x86_64 -enable-kvm -m 4096 -smp 4 -vga virtio -display gtk,gl=on -cdrom out/OneOS.iso -boot d
```

## Signing & Verifying the ISO

Sign `out/OneOS.iso` as your regular user (not `sudo`) using the GPG release key:

```bash
./scripts/sign-iso.sh
```

If an older `out/` directory is owned by `root`, run `sudo chown -R "$USER:$USER" out` first.

- **Key ID:** `44112BC76C978871`
- **Fingerprint:** `414C1CED1AFD8F22A46A5F4844112BC76C978871`
- **UID:** `EON OS Release <alkansius@gmail.com>`

Verify a downloaded release:

```bash
gpg --import oneos-release.asc
gpg --verify SHA256SUMS.asc SHA256SUMS
sha256sum -c SHA256SUMS --ignore-missing
```
