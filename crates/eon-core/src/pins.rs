//! Shared persistent dock pins store (`$XDG_CONFIG_HOME/eon-de/dock-pins.conf`)
//! plus `.desktop` <-> Wayland `app_id` matching & launching helpers.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use gtk4::gio;
use gtk4::gio::prelude::AppInfoExt;

pub const DEFAULT_PINS: &[&str] = &[
    "chromium.desktop",
    "org.gnome.Nautilus.desktop",
    "org.gnome.Ptyxis.desktop",
];

fn pins_file_path() -> PathBuf {
    if let Ok(cfg) = std::env::var("XDG_CONFIG_HOME")
        && !cfg.trim().is_empty()
    {
        return PathBuf::from(cfg).join("eon-de").join("dock-pins.conf");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home)
            .join(".config")
            .join("eon-de")
            .join("dock-pins.conf");
    }
    PathBuf::from("/tmp/eon-de-dock-pins.conf")
}

pub fn normalize_id(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.ends_with(".desktop") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.desktop")
    }
}

pub fn stem(id: &str) -> String {
    let lower = id.trim().to_ascii_lowercase();
    lower.strip_suffix(".desktop").unwrap_or(&lower).to_string()
}

pub fn load_pins() -> Vec<String> {
    let path = pins_file_path();
    let Ok(content) = fs::read_to_string(&path) else {
        return DEFAULT_PINS.iter().map(|s| (*s).to_string()).collect();
    };
    let mut pins = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let norm = normalize_id(trimmed);
        if !pins.iter().any(|p: &String| stem(p) == stem(&norm)) {
            pins.push(norm);
        }
    }
    pins
}

pub fn save_pins(pins: &[String]) {
    let path = pins_file_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut out = String::from("# EON-DE pinned dock applications (one .desktop ID per line)\n");
    for id in pins {
        out.push_str(id.trim());
        out.push('\n');
    }
    let tmp = path.with_extension("conf.tmp");
    if fs::write(&tmp, &out).is_ok() {
        let _ = fs::rename(&tmp, &path);
    } else {
        let _ = fs::write(&path, &out);
    }
}

pub fn is_pinned(pins: &[String], desktop_id: &str) -> bool {
    let target = stem(desktop_id);
    if target.is_empty() {
        return false;
    }
    pins.iter().any(|p| stem(p) == target)
}

pub fn pin(desktop_id: &str) -> bool {
    let norm = normalize_id(desktop_id);
    let mut pins = load_pins();
    if is_pinned(&pins, &norm) {
        return false;
    }
    pins.push(norm);
    save_pins(&pins);
    true
}

pub fn unpin(desktop_id: &str) -> bool {
    let target = stem(desktop_id);
    let mut pins = load_pins();
    let before = pins.len();
    pins.retain(|p| stem(p) != target);
    if pins.len() == before {
        return false;
    }
    save_pins(&pins);
    true
}

pub fn find_app_info(desktop_id: &str) -> Option<gio::AppInfo> {
    let target = stem(desktop_id);
    if target.is_empty() {
        return None;
    }
    for info in gio::AppInfo::all() {
        if let Some(id) = info.id() {
            let s = stem(id.as_str());
            if s == target {
                return Some(info);
            }
        }
    }
    for info in gio::AppInfo::all() {
        if let Some(id) = info.id() {
            let s = stem(id.as_str());
            if s.ends_with(&format!(".{target}")) || target.ends_with(&format!(".{s}")) {
                return Some(info);
            }
        }
    }
    None
}

pub fn resolve_desktop_id_for_app_id(app_id: &str) -> Option<String> {
    let lower = stem(app_id);
    if lower.is_empty() {
        return None;
    }
    let last_seg = lower.rsplit('.').next().unwrap_or(&lower);
    let all = gio::AppInfo::all();

    // 1. Exact stem match on desktop ID
    for info in &all {
        if let Some(id) = info.id()
            && stem(id.as_str()) == lower
        {
            return Some(id.to_string());
        }
    }
    // 2. Suffix match (e.g. `nautilus` -> `org.gnome.Nautilus.desktop`)
    for info in &all {
        if let Some(id) = info.id() {
            let s = stem(id.as_str());
            if s.ends_with(&format!(".{lower}")) || s.ends_with(&format!(".{last_seg}")) {
                return Some(id.to_string());
            }
        }
    }
    // 3. Executable basename match
    for info in &all {
        let exec_match = info
            .executable()
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .is_some_and(|ex| ex == lower || ex == last_seg);
        if exec_match && let Some(id) = info.id() {
            return Some(id.to_string());
        }
    }
    None
}

pub fn matches_desktop_id(desktop_id: &str, app_id: &str) -> bool {
    let a = stem(app_id);
    let d = stem(desktop_id);
    if a.is_empty() || d.is_empty() {
        return false;
    }
    if a == d {
        return true;
    }
    let a_last = a.rsplit('.').next().unwrap_or(&a);
    let d_last = d.rsplit('.').next().unwrap_or(&d);
    if a_last == d_last && a_last.len() >= 3 {
        return true;
    }
    if let Some(info) = find_app_info(desktop_id) {
        let exec_match = info
            .executable()
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .is_some_and(|ex| ex == a || ex == a_last);
        if exec_match {
            return true;
        }
    }
    false
}

pub fn launch_desktop_id(desktop_id: &str) -> bool {
    if let Some(info) = find_app_info(desktop_id) {
        if info.launch(&[], None::<&gio::AppLaunchContext>).is_ok() {
            return true;
        }
        if let Some(exec) = info.executable()
            && Command::new(exec)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok()
        {
            return true;
        }
    }
    let s = stem(desktop_id);
    let fallback = s.rsplit('.').next().unwrap_or(&s);
    if !fallback.is_empty()
        && Command::new(fallback)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    {
        return true;
    }
    eprintln!("[eon-pins] failed to launch desktop id: {desktop_id}");
    false
}
