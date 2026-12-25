#!/usr/bin/env python3
"""Generate native EON-DE .desktop overrides (debranding GNOME/Ptyxis/Firefox/etc.)."""
import sys
from pathlib import Path

OVERRIDES = {
    "org.gnome.Ptyxis.desktop": ("Terminal", "Термінал", "Command line terminal"),
    "org.gnome.Nautilus.desktop": ("Files", "Файли", "Browse and organize files"),
    "chromium.desktop": ("Browser", "Браузер", "Browse the web"),
    "firefox.desktop": ("Browser", "Браузер", "Browse the web"),
    "org.gnome.TextEditor.desktop": ("Text Editor", "Текстовий редактор", "Edit text files"),
    "org.gnome.Calendar.desktop": ("Calendar", "Календар", "Manage schedule and events"),
    "org.gnome.clocks.desktop": ("Clocks", "Годинник", "World clocks, alarms, stopwatch and timers"),
    "org.gnome.DiskUtility.desktop": ("Disks", "Диски", "Manage drives and storage media"),
    "org.gnome.baobab.desktop": ("Disk Usage", "Аналізатор диска", "Inspect folder and disk usage"),
    "org.gnome.FileRoller.desktop": ("Archives", "Архіви", "Create and extract archives"),
    "org.gnome.Software.desktop": ("Store", "Магазин програм", "Install and update Flatpak applications"),
    "io.bassi.Amberol.desktop": ("Music", "Музика", "Play music and audio files"),
    "org.gnome.Showtime.desktop": ("Videos", "Відео", "Watch movies and videos"),
    "org.gnome.Loupe.desktop": ("Photos", "Зображення", "View images and photos"),
    "org.gnome.Papers.desktop": ("Documents", "Документи", "View PDF and document files"),
    "org.gnome.Snapshot.desktop": ("Camera", "Камера", "Take photos and record videos"),
}

ICON_OVERRIDES = {
    "io.bassi.Amberol.desktop": "eon-music",
    "chromium.desktop": "org.gnome.Epiphany",
    "firefox.desktop": "org.gnome.Epiphany",
}

HIDDEN_APPS = (
    "org.gnome.FileRoller.desktop",
    "org.gnome.Snapshot.desktop",
    "org.gnome.baobab.desktop",
    "org.gnome.DiskUtility.desktop",
    "org.gnome.TextEditor.desktop",
    "org.gnome.Settings.desktop",
    "org.eonos.Screenshot.desktop",
    "org.eonos.Phone.desktop",
    "thunar.desktop",
    "thunar-bulk-rename.desktop",
    "thunar-settings.desktop",
    "thunar-volman-settings.desktop",
    "foot.desktop",
    "foot-server.desktop",
    "footclient.desktop",
    "com.gabm.satty.desktop",
    "satty.desktop",
    "org.freedesktop.IBus.Setup.desktop",
    "nm-connection-editor.desktop",
    "org.freedesktop.MalcontentControl.desktop",
)


def hide_desktop(src: Path, dst: Path) -> None:
    lines = src.read_text(encoding="utf-8", errors="replace").splitlines()
    out = []
    in_entry = False
    injected = False

    for line in lines:
        stripped = line.strip()
        if stripped.startswith("[") and stripped.endswith("]"):
            if in_entry and not injected:
                out.append("NoDisplay=true")
                injected = True
            in_entry = stripped == "[Desktop Entry]"
            out.append(line)
            continue
        if in_entry and "=" in line and not stripped.startswith("#"):
            key = line.split("=", 1)[0].strip()
            if key == "NoDisplay":
                if not injected:
                    out.append("NoDisplay=true")
                    injected = True
                continue
        out.append(line)

    if in_entry and not injected:
        out.append("NoDisplay=true")

    dst.parent.mkdir(parents=True, exist_ok=True)
    dst.write_text("\n".join(out) + "\n", encoding="utf-8")


def rewrite_desktop(
    src: Path,
    dst: Path,
    name_en: str,
    name_uk: str,
    comment_en: str,
    force_gnome_env: bool = False,
    icon_override: str | None = None,
) -> None:
    lines = src.read_text(encoding="utf-8", errors="replace").splitlines()
    out = []
    in_entry = False
    injected = False
    icon_written = False

    for line in lines:
        stripped = line.strip()
        if stripped.startswith("[") and stripped.endswith("]"):
            if in_entry and not injected:
                out.append(f"Name={name_en}")
                out.append(f"Name[uk]={name_uk}")
                out.append(f"Comment={comment_en}")
                injected = True
            if in_entry and icon_override and not icon_written:
                out.append(f"Icon={icon_override}")
                icon_written = True
            in_entry = stripped == "[Desktop Entry]"
            out.append(line)
            continue

        if in_entry and "=" in line and not stripped.startswith("#"):
            key, val = line.split("=", 1)
            key = key.strip()
            base = key.split("[", 1)[0]
            if base in ("Name", "GenericName", "Comment"):
                if not injected:
                    out.append(f"Name={name_en}")
                    out.append(f"Name[uk]={name_uk}")
                    out.append(f"Comment={comment_en}")
                    injected = True
                continue
            if icon_override and key == "Icon":
                if not icon_written:
                    out.append(f"Icon={icon_override}")
                    icon_written = True
                continue
            if force_gnome_env:
                if key in ("OnlyShowIn", "NotShowIn"):
                    continue
                if key == "DBusActivatable":
                    out.append("DBusActivatable=false")
                    continue
                if key == "Exec":
                    val = val.strip()
                    if "XDG_CURRENT_DESKTOP=" not in val:
                        out.append(f"Exec=env XDG_CURRENT_DESKTOP=GNOME {val}")
                    else:
                        out.append(line)
                    continue
        out.append(line)

    if in_entry and not injected:
        out.append(f"Name={name_en}")
        out.append(f"Name[uk]={name_uk}")
        out.append(f"Comment={comment_en}")
    if in_entry and icon_override and not icon_written:
        out.append(f"Icon={icon_override}")

    dst.parent.mkdir(parents=True, exist_ok=True)
    dst.write_text("\n".join(out) + "\n", encoding="utf-8")


def main() -> int:
    if len(sys.argv) != 3:
        print(f"Usage: {sys.argv[0]} <src_applications_dir> <dst_applications_dir>", file=sys.stderr)
        return 1
    src_dir = Path(sys.argv[1])
    dst_dir = Path(sys.argv[2])
    count = 0
    for filename, (name_en, name_uk, comment_en) in OVERRIDES.items():
        src = src_dir / filename
        if not src.is_file():
            continue
        rewrite_desktop(
            src,
            dst_dir / filename,
            name_en,
            name_uk,
            comment_en,
            force_gnome_env=(filename == "org.gnome.Settings.desktop"),
            icon_override=ICON_OVERRIDES.get(filename),
        )
        count += 1
    hidden = 0
    for filename in HIDDEN_APPS:
        src = src_dir / filename
        if not src.is_file():
            continue
        hide_desktop(src, dst_dir / filename)
        hidden += 1
    print(f"[eon-de] Debranded {count} native desktop entries, hid {hidden} entries -> {dst_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
