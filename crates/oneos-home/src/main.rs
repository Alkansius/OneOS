//! OneOS Home: minimalist desktop home screen with:
//! - Desktop-only top status strip (time, date, layout badge, Wi-Fi/BT/Volume/Battery)
//! - 3:4 frosted EON OS widget frames (left: CPU / RAM / Internet speed; right: open slot)
//! - 7-column circular app grid (native, Flatpak, and Chromium/browser PWAs)
//! - EON OS glowing circular ring indicators for running, minimized, and split-screen apps
//! - Hidden-by-default type-to-search Spotlight pill
//! - Multi-monitor fullscreen wallpaper & live GSettings -> EON Frame (`labwc`) sync bridge
//!
//! Runs solely on `Layer::Background` with `exclusive_zone(0)` — never covers fullscreen/split apps.

mod drives;
mod mpris;
mod notif_dbus;
mod pills;
mod power_menu;
mod resources;
mod right_frame;
mod ring;
mod weather;
mod weather_icons;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eon_core::menu::{ContextMenuItem, show_context_menu};
use eon_core::pins;
use eon_core::telemetry::TelemetrySnapshot;
use eon_core::toplevel::{ToplevelClient, ToplevelCmd, ToplevelInfo, WaylandSnapshot};
use gtk4::gdk::{Key, ModifierType, Monitor};
use gtk4::gio::prelude::{AppInfoExt, FileExt, ListModelExt, SettingsExt};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Button, ContentFit, Entry, EventControllerKey, EventSequenceState, FlowBox,
    FlowBoxChild, GestureClick, Image, Label, Orientation, Overflow, Overlay, Picture,
    PolicyType, PositionType, Revealer, RevealerTransitionType, ScrolledWindow, SelectionMode,
    Window, gio, pango,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use libadwaita as adw;

use drives::DrivesMenuBox;
use pills::QuickPillsBox;
use power_menu::PowerMenuBox;
use resources::ResourceWidgetBox;
use right_frame::RightFrameBox;
use ring::{HOME_RING_SIZE, HomeRingKind, HomeRingOverlay, TileMask};

const APP_ID: &str = "org.oneos.Home";
const HOME_CSS: &str = include_str!("../style.css");

const WALLPAPER_CANDIDATES: &[&str] = &[
    "/workspace/assets/wallpapers/default.png",
    "/usr/share/backgrounds/oneos/default.png",
    "/usr/share/backgrounds/eon-os/default.png",
    "/usr/share/backgrounds/eon/1.png",
];

#[derive(Clone)]
struct PwaSpec {
    id_key: String,
    name: String,
    comment: String,
    wm_class: String,
    exec_args: Vec<String>,
    icon: Option<gio::Icon>,
}

#[derive(Clone)]
enum LaunchTarget {
    Gio(gio::AppInfo),
    Command(Vec<String>),
}

#[derive(Clone)]
struct AppEntry {
    search_key: String,
    desktop_id: String,
    wm_class: String,
    target: LaunchTarget,
    btn: Button,
    ring: HomeRingOverlay,
    tile: FlowBoxChild,
}

#[derive(Clone)]
struct TopStrip {
    container: gtk4::Box,
    time_label: Label,
    date_label: Label,
    layout_label: Label,
    net_icon: Image,
    bt_icon: Image,
    bt_btn: Button,
    drives_btn: Button,
    vol_icon: Image,
    vol_btn: Button,
    bat_icon: Image,
    power_btn: Button,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SplitPickerSide {
    None,
    Left,
    Right,
}

impl SplitPickerSide {
    fn target_region(self) -> Option<&'static str> {
        match self {
            Self::Left => Some("split-left"),
            Self::Right => Some("split-right"),
            Self::None => None,
        }
    }
}

#[derive(Default)]
struct TiledStateSummary {
    masks: HashMap<String, TileMask>,
    has_fullscreen_or_max: bool,
    has_left_half: bool,
    has_right_half: bool,
    has_quad: bool,
}

impl TiledStateSummary {
    fn split_picker_side(&self) -> SplitPickerSide {
        if self.has_fullscreen_or_max || self.has_quad {
            SplitPickerSide::None
        } else if self.has_left_half && !self.has_right_half {
            SplitPickerSide::Right
        } else if self.has_right_half && !self.has_left_half {
            SplitPickerSide::Left
        } else {
            SplitPickerSide::None
        }
    }
}

#[derive(Clone)]
struct HomeGrid {
    flow: FlowBox,
    scroller: ScrolledWindow,
    search: Entry,
    search_revealer: Revealer,
    empty_label: Label,
    entries: Rc<RefCell<Vec<AppEntry>>>,
    resources: ResourceWidgetBox,
    right_frame: RightFrameBox,
    quick_pills: QuickPillsBox,
    drives_menu: DrivesMenuBox,
    power_menu: PowerMenuBox,
    top_strip_box: gtk4::Box,
    dashboard_card: gtk4::Box,
    apps_panel: gtk4::Box,
    split_header_revealer: Revealer,
    stage: gtk4::Box,
    stage_w: i32,
    apps_panel_h: i32,
    split_row: gtk4::Box,
    split_spacer_left: gtk4::Box,
    split_spacer_right: gtk4::Box,
    split_side: Rc<Cell<SplitPickerSide>>,
    window: Window,
    tracker: Option<ToplevelClient>,
    latest_wins: Rc<RefCell<Vec<ToplevelInfo>>>,
}

fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn xdg_data_home() -> PathBuf {
    if let Ok(data) = std::env::var("XDG_DATA_HOME")
        && !data.trim().is_empty()
    {
        return PathBuf::from(data);
    }
    home_dir().join(".local").join("share")
}

fn xdg_config_home() -> PathBuf {
    if let Ok(cfg) = std::env::var("XDG_CONFIG_HOME")
        && !cfg.trim().is_empty()
    {
        return PathBuf::from(cfg);
    }
    home_dir().join(".config")
}

fn user_pwa_app_dirs() -> Vec<PathBuf> {
    let home = home_dir();
    vec![
        xdg_data_home().join("applications"),
        home.join(".var/app/org.chromium.Chromium/data/applications"),
        home.join(".var/app/com.google.Chrome/data/applications"),
        home.join(".var/app/com.brave.Browser/data/applications"),
        home.join(".var/app/com.microsoft.Edge/data/applications"),
    ]
}

fn extra_app_watch_dirs() -> Vec<PathBuf> {
    let mut dirs = user_pwa_app_dirs();
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    dirs.push(xdg_data_home().join("flatpak/exports/share/applications"));
    dirs
}

fn register_icon_search_paths(theme: &gtk4::IconTheme) {
    let home = home_dir();
    let candidates = [
        PathBuf::from("/workspace/build/share/icons"),
        PathBuf::from("/workspace/share/icons"),
        xdg_data_home().join("icons"),
        xdg_data_home().join("flatpak/exports/share/icons"),
        PathBuf::from("/var/lib/flatpak/exports/share/icons"),
        home.join(".var/app/org.chromium.Chromium/data/icons"),
        home.join(".var/app/com.google.Chrome/data/icons"),
        home.join(".var/app/com.brave.Browser/data/icons"),
        home.join(".var/app/com.microsoft.Edge/data/icons"),
    ];
    for dir in candidates {
        if dir.is_dir() {
            theme.add_search_path(&dir);
        }
    }
}

fn is_pwa_desktop_id_or_cmd(id_or_name: &str, wm_class: &str, exec: &str) -> bool {
    let lower_id = id_or_name.to_ascii_lowercase();
    if ["chrome-", "chromium-", "brave-", "msedge-", "vivaldi-"]
        .iter()
        .any(|prefix| lower_id.starts_with(prefix) && lower_id.ends_with(".desktop"))
    {
        return true;
    }

    let lower_wm = wm_class.to_ascii_lowercase();
    if lower_wm.starts_with("crx_")
        || lower_wm.starts_with("chrome-")
        || lower_wm.starts_with("chromium-")
    {
        return true;
    }

    let lower_exec = exec.to_ascii_lowercase();
    lower_exec.contains("--app-id=") || lower_exec.contains("--app=")
}

fn parse_exec_line(exec: &str) -> Vec<String> {
    let Ok(argv) = glib::shell_parse_argv(exec) else {
        return Vec::new();
    };
    argv.into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|arg| !matches!(arg.as_str(), "%u" | "%U" | "%f" | "%F" | "%i" | "%c" | "%k"))
        .collect()
}

fn parse_icon_value(icon_val: &str) -> Option<gio::Icon> {
    let trimmed = icon_val.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = Path::new(trimmed);
    if path.is_absolute() && path.is_file() {
        Some(gio::FileIcon::new(&gio::File::for_path(path)).upcast())
    } else {
        Some(gio::ThemedIcon::new(trimmed).upcast())
    }
}

fn parse_pwa_desktop_file(path: &Path) -> Option<PwaSpec> {
    let content = fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut entry_type = String::new();
    let mut name = String::new();
    let mut comment = String::new();
    let mut exec = String::new();
    let mut icon_val = String::new();
    let mut wm_class = String::new();
    let mut hidden = false;

    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "Type" => entry_type = val.to_string(),
            "Name" if name.is_empty() => name = val.to_string(),
            "Comment" if comment.is_empty() => comment = val.to_string(),
            "Exec" if exec.is_empty() => exec = val.to_string(),
            "Icon" if icon_val.is_empty() => icon_val = val.to_string(),
            "StartupWMClass" if wm_class.is_empty() => wm_class = val.to_string(),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    if hidden || entry_type != "Application" || name.is_empty() || exec.is_empty() {
        return None;
    }

    let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();
    if !is_pwa_desktop_id_or_cmd(file_name, &wm_class, &exec) {
        return None;
    }

    let exec_args = parse_exec_line(&exec);
    if exec_args.is_empty() {
        return None;
    }

    Some(PwaSpec {
        id_key: file_name.to_ascii_lowercase(),
        name,
        comment,
        wm_class,
        exec_args,
        icon: parse_icon_value(&icon_val),
    })
}

fn schema_exists(schema_id: &str) -> bool {
    gio::SettingsSchemaSource::default()
        .and_then(|src| src.lookup(schema_id, true))
        .is_some()
}

fn open_settings(schema_id: &str) -> Option<gio::Settings> {
    if schema_exists(schema_id) {
        Some(gio::Settings::new(schema_id))
    } else {
        None
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return None;
    }
    let raw = trimmed.strip_prefix("file://").unwrap_or(trimmed);
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let decoded = String::from_utf8(out).ok()?;
    let path = PathBuf::from(decoded);
    if path.is_file() { Some(path) } else { None }
}

fn resolve_wallpaper(bg_settings: Option<&gio::Settings>) -> Option<PathBuf> {
    if let Some(gs) = bg_settings {
        for key in ["picture-uri-dark", "picture-uri"] {
            if let Some(path) = decode_file_uri(gs.string(key).as_str()) {
                return Some(path);
            }
        }
    }
    let saved_file = xdg_config_home().join("eon-de").join("wallpaper");
    if let Ok(text) = fs::read_to_string(&saved_file)
        && let Some(path) = decode_file_uri(&text)
    {
        return Some(path);
    }
    if let Ok(env_path) = std::env::var("ONEOS_WALLPAPER") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(env_path) = std::env::var("EON_WALLPAPER") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Some(p);
        }
    }
    WALLPAPER_CANDIDATES
        .iter()
        .map(PathBuf::from)
        .find(|p| Path::new(p).is_file())
}

fn persist_wallpaper_hint(path: &Path) {
    let dest = xdg_config_home().join("eon-de").join("wallpaper");
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(dest, format!("{}\n", path.display()));
}

/// Generate a Sailfish OS Ambience-inspired deeply Gaussian-blurred texture
/// at `$XDG_RUNTIME_DIR/eon-ambience-blur.png` for EON Frame frosted visuals.
fn generate_ambience_blur(path: &Path) {
    let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") else {
        return;
    };
    let Ok(tex) = gtk4::gdk::Texture::from_filename(path) else {
        return;
    };
    let sw = tex.width() as usize;
    let sh = tex.height() as usize;
    if sw == 0 || sh == 0 {
        return;
    }

    let src_stride = sw * 4;
    let mut raw = vec![0u8; src_stride * sh];
    tex.download(&mut raw, src_stride);

    let max_w: usize = 640;
    let (dw, dh) = if sw > max_w {
        let h = ((sh as f64) * (max_w as f64) / (sw as f64))
            .round()
            .max(1.0) as usize;
        (max_w, h)
    } else {
        (sw, sh)
    };

    let mut cur = vec![[0.0f32; 3]; dw * dh];
    for y in 0..dh {
        let y0 = y * sh / dh;
        let y1 = ((y + 1) * sh / dh).max(y0 + 1).min(sh);
        for x in 0..dw {
            let x0 = x * sw / dw;
            let x1 = ((x + 1) * sw / dw).max(x0 + 1).min(sw);
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut cnt = 0.0f32;
            for sy in y0..y1 {
                let row = sy * src_stride;
                for sx in x0..x1 {
                    let idx = row + sx * 4;
                    b += raw[idx] as f32;
                    g += raw[idx + 1] as f32;
                    r += raw[idx + 2] as f32;
                    cnt += 1.0;
                }
            }
            cur[y * dw + x] = [r / cnt, g / cnt, b / cnt];
        }
    }

    let radius: isize = 20;
    let win = (radius * 2 + 1) as f32;
    let mut tmp = vec![[0.0f32; 3]; dw * dh];

    for _ in 0..3 {
        for y in 0..dh {
            let row = y * dw;
            let mut sr = 0.0f32;
            let mut sg = 0.0f32;
            let mut sb = 0.0f32;
            for k in -radius..=radius {
                let cx = k.clamp(0, (dw as isize) - 1) as usize;
                let p = cur[row + cx];
                sr += p[0];
                sg += p[1];
                sb += p[2];
            }
            for x in 0..dw {
                tmp[row + x] = [sr / win, sg / win, sb / win];
                let old_x = ((x as isize) - radius).clamp(0, (dw as isize) - 1) as usize;
                let new_x = ((x as isize) + radius + 1).clamp(0, (dw as isize) - 1) as usize;
                let po = cur[row + old_x];
                let pn = cur[row + new_x];
                sr += pn[0] - po[0];
                sg += pn[1] - po[1];
                sb += pn[2] - po[2];
            }
        }
        for x in 0..dw {
            let mut sr = 0.0f32;
            let mut sg = 0.0f32;
            let mut sb = 0.0f32;
            for k in -radius..=radius {
                let cy = k.clamp(0, (dh as isize) - 1) as usize;
                let p = tmp[cy * dw + x];
                sr += p[0];
                sg += p[1];
                sb += p[2];
            }
            for y in 0..dh {
                cur[y * dw + x] = [sr / win, sg / win, sb / win];
                let old_y = ((y as isize) - radius).clamp(0, (dh as isize) - 1) as usize;
                let new_y = ((y as isize) + radius + 1).clamp(0, (dh as isize) - 1) as usize;
                let po = tmp[old_y * dw + x];
                let pn = tmp[new_y * dw + x];
                sr += pn[0] - po[0];
                sg += pn[1] - po[1];
                sb += pn[2] - po[2];
            }
        }
    }

    let stride = dw * 4;
    let mut data = vec![0u8; stride * dh];
    for y in 0..dh {
        let row = y * stride;
        for x in 0..dw {
            let [r, g, b] = cur[y * dw + x];
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            let sat = 1.18f32;
            let r_s = (luma + (r - luma) * sat).clamp(0.0, 255.0);
            let g_s = (luma + (g - luma) * sat).clamp(0.0, 255.0);
            let b_s = (luma + (b - luma) * sat).clamp(0.0, 255.0);

            let mix = 0.72f32;
            let ro = (r_s * mix + 11.0 * (1.0 - mix)).clamp(0.0, 255.0) as u8;
            let go = (g_s * mix + 16.0 * (1.0 - mix)).clamp(0.0, 255.0) as u8;
            let bo = (b_s * mix + 23.0 * (1.0 - mix)).clamp(0.0, 255.0) as u8;

            let idx = row + x * 4;
            data[idx] = bo;
            data[idx + 1] = go;
            data[idx + 2] = ro;
            data[idx + 3] = 255;
        }
    }

    let bytes = glib::Bytes::from_owned(data);
    let out_tex = gtk4::gdk::MemoryTexture::new(
        dw as i32,
        dh as i32,
        gtk4::gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &bytes,
        stride,
    );
    let tmp_path = Path::new(&runtime).join("eon-ambience-blur.png.tmp");
    let dst_path = Path::new(&runtime).join("eon-ambience-blur.png");
    if out_tex.save_to_png(&tmp_path).is_ok() {
        let _ = fs::rename(&tmp_path, &dst_path);
        reconfigure_eon_frame();
    }
}

fn reconfigure_eon_frame() {
    for bin in ["eon-frame", "labwc", "/workspace/build/bin/eon-frame"] {
        if Command::new(bin)
            .arg("--reconfigure")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            return;
        }
    }
}

fn sync_labwc_libinput(touchpad: Option<&gio::Settings>, mouse: Option<&gio::Settings>) {
    let rc_path = xdg_config_home().join("labwc").join("rc.xml");
    let Ok(xml) = fs::read_to_string(&rc_path) else {
        return;
    };

    let tp_natural = touchpad
        .map(|s| s.boolean("natural-scroll"))
        .unwrap_or(true);
    let tp_tap = touchpad.map(|s| s.boolean("tap-to-click")).unwrap_or(true);
    let tp_speed = touchpad
        .map(|s| s.double("speed").clamp(-1.0, 1.0))
        .unwrap_or(0.0);
    let tp_left = touchpad
        .map(|s| s.string("left-handed").as_str() == "yes")
        .unwrap_or(false);

    let m_natural = mouse.map(|s| s.boolean("natural-scroll")).unwrap_or(false);
    let m_speed = mouse
        .map(|s| s.double("speed").clamp(-1.0, 1.0))
        .unwrap_or(0.0);
    let m_left = mouse.map(|s| s.boolean("left-handed")).unwrap_or(false);

    let yn = |b: bool| if b { "yes" } else { "no" };
    let new_block = format!(
        "<libinput>\n\
         \x20   <device category=\"touchpad\">\n\
         \x20     <naturalScroll>{}</naturalScroll>\n\
         \x20     <tap>{}</tap>\n\
         \x20     <pointerSpeed>{:.2}</pointerSpeed>\n\
         \x20     <leftHanded>{}</leftHanded>\n\
         \x20   </device>\n\
         \x20   <device category=\"non-touch\">\n\
         \x20     <naturalScroll>{}</naturalScroll>\n\
         \x20     <pointerSpeed>{:.2}</pointerSpeed>\n\
         \x20     <leftHanded>{}</leftHanded>\n\
         \x20   </device>\n\
         \x20 </libinput>",
        yn(tp_natural),
        yn(tp_tap),
        tp_speed,
        yn(tp_left),
        yn(m_natural),
        m_speed,
        yn(m_left),
    );

    let updated = if let (Some(start), Some(end_rel)) =
        (xml.find("<libinput>"), xml.find("</libinput>"))
    {
        let end = end_rel + "</libinput>".len();
        format!("{}{}{}", &xml[..start], new_block, &xml[end..])
    } else if let Some(close_idx) = xml.rfind("</labwc_config>") {
        format!("{}  {}\n{}", &xml[..close_idx], new_block, &xml[close_idx..])
    } else {
        return;
    };

    if updated != xml && fs::write(&rc_path, updated).is_ok() {
        reconfigure_eon_frame();
    }
}

fn sync_labwc_environment(
    input_sources: Option<&gio::Settings>,
    interface: Option<&gio::Settings>,
) {
    let env_path = xdg_config_home().join("labwc").join("environment");
    if let Some(parent) = env_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let mut layouts: Vec<String> = Vec::new();
    let mut variants: Vec<String> = Vec::new();
    let mut xkb_opts: Vec<String> = Vec::new();

    if let Some(gs) = input_sources {
        let val = gs.value("sources");
        if let Some(entries) = val.get::<Vec<(String, String)>>() {
            for (kind, id) in entries {
                if kind != "xkb" {
                    continue;
                }
                if let Some((lay, var)) = id.split_once('+') {
                    layouts.push(lay.to_string());
                    variants.push(var.to_string());
                } else {
                    layouts.push(id);
                    variants.push(String::new());
                }
            }
        }
        for opt in gs.strv("xkb-options") {
            let s = opt.trim();
            if !s.is_empty() {
                xkb_opts.push(s.to_string());
            }
        }
    }

    if layouts.is_empty() {
        layouts.push("us".to_string());
        layouts.push("ua".to_string());
        variants.push(String::new());
        variants.push(String::new());
    }
    if xkb_opts.is_empty() {
        xkb_opts.push("grp:win_space_toggle".to_string());
    }

    let cursor_theme = interface
        .map(|s| s.string("cursor-theme").to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "breeze_cursors".to_string());
    let cursor_size = interface
        .map(|s| s.int("cursor-size").clamp(16, 64))
        .unwrap_or(20);

    let mut content = String::from("# Auto-synced by OneOS Home from Settings\n");
    content.push_str(&format!("XKB_DEFAULT_LAYOUT={}\n", layouts.join(",")));
    if variants.iter().any(|v| !v.is_empty()) {
        content.push_str(&format!("XKB_DEFAULT_VARIANT={}\n", variants.join(",")));
    }
    content.push_str(&format!("XKB_DEFAULT_OPTIONS={}\n", xkb_opts.join(",")));
    content.push_str(&format!("XCURSOR_THEME={cursor_theme}\n"));
    content.push_str(&format!("XCURSOR_SIZE={cursor_size}\n"));

    let existing = fs::read_to_string(&env_path).unwrap_or_default();
    if existing != content && fs::write(&env_path, content).is_ok() {
        reconfigure_eon_frame();
    }
}

fn sync_labwc_accent(p: eon_core::accent::AccentPalette) {
    let cfg = xdg_config_home();
    let override_path = cfg.join("labwc").join("themerc-override");
    if let Some(parent) = override_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let content = format!(
        "# Auto-synced by OneOS Home from Settings accent-color ({})\n\
         menu.items.active.bg.color: {}\n\
         osd.window-switcher.style-thumbnail.item.active.border.color: {}\n",
        p.name, p.hover, p.primary
    );
    let existing = fs::read_to_string(&override_path).unwrap_or_default();
    if existing != content && fs::write(&override_path, content).is_ok() {
        reconfigure_eon_frame();
    }

    let gtk4_accent = cfg.join("gtk-4.0").join("accent.css");
    if let Some(parent) = gtk4_accent.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let css = format!(
        "/* Auto-synced by OneOS Home from Settings accent-color ({}) */\n\
         :root {{\n\
             --accent-bg-color: {};\n\
             --accent-fg-color: #ffffff;\n\
         }}\n",
        p.name, p.primary
    );
    let existing_css = fs::read_to_string(&gtk4_accent).unwrap_or_default();
    if existing_css != css {
        let _ = fs::write(&gtk4_accent, css);
    }
}

fn read_tiled_state() -> TiledStateSummary {
    let mut summary = TiledStateSummary::default();
    let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") else {
        return summary;
    };
    let Ok(content) = fs::read_to_string(Path::new(&runtime).join("eon-tiled.state")) else {
        return summary;
    };
    for line in content.lines() {
        let Some((app_id, region_str)) = line.split_once('\t') else {
            continue;
        };
        let state = region_str.trim();
        let app_key = app_id.trim().to_ascii_lowercase();
        let record_mask = |masks: &mut HashMap<String, TileMask>, mask: TileMask| {
            if !app_key.is_empty() && app_key != "-" {
                masks
                    .entry(app_key.clone())
                    .and_modify(|m| *m = m.union(mask))
                    .or_insert(mask);
            }
        };
        match state {
            "fullscreen" | "maximized" => {
                summary.has_fullscreen_or_max = true;
            }
            "split-left" | "left" => {
                summary.has_left_half = true;
                record_mask(&mut summary.masks, TileMask::LEFT);
            }
            "split-right" | "right" => {
                summary.has_right_half = true;
                record_mask(&mut summary.masks, TileMask::RIGHT);
            }
            _ => {
                if let Some(mask) = TileMask::from_name(state) {
                    summary.has_quad = true;
                    record_mask(&mut summary.masks, mask);
                }
            }
        }
    }
    summary
}

fn write_pending_split_region(region: &str) {
    let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") else {
        return;
    };
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let tmp = Path::new(&runtime).join("oneos-pending-region.tmp");
    let dst = Path::new(&runtime).join("oneos-pending-region");
    if fs::write(&tmp, format!("{region}\t{now_ms}\n")).is_ok() {
        let _ = fs::rename(&tmp, &dst);
    }
}

fn window_matches_ids(
    desktop_id: &str,
    wm_class: &str,
    target: &LaunchTarget,
    win_app_id: &str,
) -> bool {
    let w = win_app_id.trim().to_ascii_lowercase();
    if w.is_empty() {
        return false;
    }
    if !wm_class.is_empty() && wm_class.eq_ignore_ascii_case(&w) {
        return true;
    }
    if !desktop_id.is_empty() && pins::matches_desktop_id(desktop_id, &w) {
        return true;
    }
    let w_stem = pins::stem(&w);
    let d_stem = pins::stem(desktop_id);
    if !d_stem.is_empty() && w_stem == d_stem {
        return true;
    }
    if let LaunchTarget::Command(argv) = target {
        for arg in argv {
            if let Some(id) = arg.strip_prefix("--app-id=")
                && !id.is_empty()
                && w.contains(&id.to_ascii_lowercase())
            {
                return true;
            }
        }
    }
    false
}

fn window_matches_entry(entry: &AppEntry, win_app_id: &str) -> bool {
    window_matches_ids(&entry.desktop_id, &entry.wm_class, &entry.target, win_app_id)
}

fn update_entry_ring(
    entry: &AppEntry,
    wins: &[ToplevelInfo],
    tiled: &HashMap<String, TileMask>,
) {
    let matched: Vec<&ToplevelInfo> = wins
        .iter()
        .filter(|w| window_matches_entry(entry, &w.app_id))
        .collect();

    entry.btn.remove_css_class("is-running");
    entry.btn.remove_css_class("is-active");
    entry.btn.remove_css_class("is-minimized");

    if matched.is_empty() {
        entry.ring.set_kind(HomeRingKind::Idle);
        return;
    }

    let any_active = matched.iter().any(|w| w.activated && !w.minimized);
    let all_minimized = matched.iter().all(|w| w.minimized);

    entry.btn.add_css_class("is-running");
    if any_active {
        entry.btn.add_css_class("is-active");
    } else if all_minimized {
        entry.btn.add_css_class("is-minimized");
        entry.ring.set_kind(HomeRingKind::Minimized);
        return;
    }

    let mut mask = TileMask::EMPTY;
    for w in matched.iter().filter(|w| !w.minimized) {
        let key = w.app_id.trim().to_ascii_lowercase();
        if let Some(&m) = tiled.get(&key) {
            mask = mask.union(m);
        }
    }

    let kind = if !mask.is_empty() && !mask.is_full() {
        HomeRingKind::Tiled {
            mask,
            active: any_active,
        }
    } else {
        HomeRingKind::Running { active: any_active }
    };
    entry.ring.set_kind(kind);
}

fn format_layout_title_case(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "En".to_string();
    }
    let mut chars = trimmed.chars();
    match chars.next() {
        Some(first) => {
            let mut s = first.to_uppercase().to_string();
            s.push_str(&chars.as_str().to_lowercase());
            s
        }
        None => "En".to_string(),
    }
}

fn build_top_strip() -> TopStrip {
    let time_label = Label::new(Some("--:--"));
    time_label.add_css_class("oneos-clock-time");
    time_label.set_valign(Align::Center);

    let date_label = Label::new(Some("01.01.2026"));
    date_label.add_css_class("oneos-clock-date");
    date_label.set_valign(Align::Center);

    let left = gtk4::Box::new(Orientation::Horizontal, 0);
    left.set_halign(Align::Start);
    left.set_valign(Align::Center);
    left.append(&time_label);
    left.append(&date_label);

    let layout_label = Label::new(Some("En"));
    layout_label.add_css_class("oneos-layout-badge");
    layout_label.set_valign(Align::Center);
    layout_label.set_xalign(0.5);
    layout_label.set_yalign(0.5);
    layout_label.set_size_request(28, 28);

    let make_icon = |name: &str| {
        let img = Image::from_icon_name(name);
        img.set_pixel_size(16);
        img.add_css_class("oneos-status-icon");
        img.set_valign(Align::Center);
        img
    };

    let net_icon = make_icon("network-wireless-offline-symbolic");
    let bt_icon = make_icon("bluetooth-disabled-symbolic");
    let bt_btn = Button::builder()
        .child(&bt_icon)
        .tooltip_text("Bluetooth")
        .has_frame(false)
        .valign(Align::Center)
        .build();
    bt_btn.add_css_class("oneos-status-btn");
    let drives_icon = make_icon("drive-removable-media-usb-symbolic");
    let drives_btn = Button::builder()
        .child(&drives_icon)
        .tooltip_text("External Drives")
        .has_frame(false)
        .valign(Align::Center)
        .build();
    drives_btn.add_css_class("oneos-status-btn");
    drives_btn.add_css_class("oneos-drives-btn");
    let vol_icon = make_icon("audio-volume-high-symbolic");
    let vol_btn = Button::builder()
        .child(&vol_icon)
        .tooltip_text("Volume & Brightness")
        .has_frame(false)
        .valign(Align::Center)
        .build();
    vol_btn.add_css_class("oneos-status-btn");
    let bat_icon = make_icon("battery-full-symbolic");
    let power_icon = Image::from_icon_name("system-shutdown-symbolic");
    power_icon.set_pixel_size(15);
    power_icon.add_css_class("oneos-status-icon");
    power_icon.set_halign(Align::Center);
    power_icon.set_valign(Align::Center);
    let power_btn = Button::builder()
        .child(&power_icon)
        .tooltip_text("Power")
        .has_frame(false)
        .valign(Align::Center)
        .build();
    power_btn.set_size_request(28, 28);
    power_btn.add_css_class("oneos-status-btn");
    power_btn.add_css_class("oneos-power-btn");

    let right = gtk4::Box::new(Orientation::Horizontal, 10);
    right.set_halign(Align::End);
    right.set_valign(Align::Center);
    right.set_hexpand(true);
    right.append(&layout_label);
    right.append(&net_icon);
    right.append(&bt_btn);
    right.append(&drives_btn);
    right.append(&vol_btn);
    right.append(&bat_icon);
    right.append(&power_btn);

    let container = gtk4::Box::new(Orientation::Horizontal, 12);
    container.add_css_class("oneos-top-strip");
    container.set_hexpand(true);
    container.append(&left);
    container.append(&right);

    let strip = TopStrip {
        container,
        time_label,
        date_label,
        layout_label,
        net_icon,
        bt_icon,
        bt_btn,
        drives_btn,
        vol_icon,
        vol_btn,
        bat_icon,
        power_btn,
    };
    strip.apply(&TelemetrySnapshot::collect());
    strip
}

impl TopStrip {
    fn apply(&self, snap: &TelemetrySnapshot) {
        self.time_label.set_text(&snap.time_str);
        self.date_label.set_text(&snap.date_str);
        self.layout_label
            .set_text(&format_layout_title_case(&snap.layout));

        self.net_icon.set_icon_name(Some(snap.net_icon_name()));
        let net_tip = match snap.net_kind {
            eon_core::telemetry::NetKind::Wifi(bars) => format!("Wi-Fi ({bars}/4)"),
            eon_core::telemetry::NetKind::Ethernet => "Ethernet: connected".to_string(),
            eon_core::telemetry::NetKind::Offline => "Network: offline".to_string(),
        };
        self.net_icon.set_tooltip_text(Some(&net_tip));
        if matches!(snap.net_kind, eon_core::telemetry::NetKind::Offline) {
            self.net_icon.add_css_class("is-muted");
        } else {
            self.net_icon.remove_css_class("is-muted");
        }

        self.bt_icon.set_icon_name(Some(snap.bt_icon_name()));
        let bt_tip = if snap.bt_connected {
            "Bluetooth: connected"
        } else if snap.bt_enabled {
            "Bluetooth: on"
        } else {
            "Bluetooth: off"
        };
        self.bt_icon.set_tooltip_text(Some(bt_tip));
        self.bt_btn.set_tooltip_text(Some(bt_tip));
        if snap.bt_enabled || snap.bt_connected {
            self.bt_icon.remove_css_class("is-muted");
        } else {
            self.bt_icon.add_css_class("is-muted");
        }

        self.vol_icon.set_icon_name(Some(snap.volume_icon_name()));
        if let Some(pct) = snap.battery_pct {
            self.bat_icon.set_icon_name(Some(snap.battery_icon_name()));
            let status = if snap.battery_charging {
                "charging"
            } else {
                "discharging"
            };
            self.bat_icon
                .set_tooltip_text(Some(&format!("Battery: {pct}% ({status})")));
            self.bat_icon.set_visible(true);
        } else {
            self.bat_icon.set_visible(false);
        }
    }
}

fn launch_target(target: &LaunchTarget, name: &str) {
    match target {
        LaunchTarget::Gio(info) => {
            if let Err(err) = info.launch(&[], None::<&gio::AppLaunchContext>) {
                eprintln!("[oneos-home] failed to launch {}: {err}", info.name());
            }
        }
        LaunchTarget::Command(argv) => {
            let Some((prog, args)) = argv.split_first() else {
                return;
            };
            if let Err(err) = Command::new(prog)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                eprintln!("[oneos-home] failed to launch PWA {name}: {err}");
            }
        }
    }
}

impl HomeGrid {
    fn new(
        window: &Window,
        tracker: Option<ToplevelClient>,
        top_strip: &TopStrip,
        stage_w: i32,
        apps_panel_h: i32,
    ) -> Self {
        let flow = FlowBox::builder()
            .homogeneous(true)
            .min_children_per_line(7)
            .max_children_per_line(7)
            .column_spacing(18)
            .row_spacing(22)
            .selection_mode(SelectionMode::None)
            .halign(Align::Fill)
            .valign(Align::Start)
            .build();
        flow.add_css_class("oneos-home-grid");

        let empty_label = Label::new(Some("No matching applications"));
        empty_label.add_css_class("oneos-home-empty");
        empty_label.set_halign(Align::Center);
        empty_label.set_valign(Align::Center);
        empty_label.set_visible(false);

        let search = Entry::builder()
            .placeholder_text("Search apps")
            .xalign(0.5)
            .halign(Align::Center)
            .build();
        search.add_css_class("oneos-spotlight");

        let search_revealer = Revealer::builder()
            .transition_type(RevealerTransitionType::SlideUp)
            .transition_duration(180)
            .reveal_child(false)
            .halign(Align::Center)
            .valign(Align::End)
            .margin_bottom(22)
            .child(&search)
            .build();

        let app_scroll_content = gtk4::Box::new(Orientation::Vertical, 0);
        app_scroll_content.set_hexpand(true);
        app_scroll_content.append(&flow);
        app_scroll_content.append(&empty_label);

        let scroller = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .propagate_natural_height(false)
            .vexpand(true)
            .hexpand(true)
            .valign(Align::Fill)
            .child(&app_scroll_content)
            .build();
        scroller.add_css_class("oneos-home-scroll");
        scroller.set_overflow(Overflow::Hidden);

        let resources = ResourceWidgetBox::new();
        let latest_wins = Rc::new(RefCell::new(Vec::new()));
        let right_frame = RightFrameBox::new(tracker.clone(), Rc::clone(&latest_wins));
        let quick_pills = QuickPillsBox::new();
        let drives_menu = DrivesMenuBox::new();
        let power_menu = PowerMenuBox::new();

        // Unified top frosted dashboard container: left telemetry charts + right nested hero card
        resources.widget().set_hexpand(false);
        right_frame.widget().set_hexpand(true);
        let dashboard_row = gtk4::Box::new(Orientation::Horizontal, 14);
        dashboard_row.set_hexpand(true);
        dashboard_row.set_vexpand(true);
        dashboard_row.set_valign(Align::Fill);
        dashboard_row.append(resources.widget());
        dashboard_row.append(right_frame.widget());

        let dashboard_card = gtk4::Box::new(Orientation::Vertical, 0);
        dashboard_card.add_css_class("oneos-dashboard-card");
        dashboard_card.set_hexpand(true);
        dashboard_card.append(&dashboard_row);

        // Compact header displayed only in split-screen app picker mode
        let split_title = Label::new(Some("Split Screen"));
        split_title.add_css_class("oneos-split-title");
        split_title.set_halign(Align::Start);

        let split_sub = Label::new(Some("Select an app"));
        split_sub.add_css_class("oneos-split-sub");
        split_sub.set_halign(Align::Start);

        let split_titles = gtk4::Box::new(Orientation::Vertical, 2);
        split_titles.set_hexpand(true);
        split_titles.set_valign(Align::Center);
        split_titles.append(&split_title);
        split_titles.append(&split_sub);

        let split_search_btn = Button::from_icon_name("system-search-symbolic");
        split_search_btn.add_css_class("oneos-split-search-btn");
        split_search_btn.set_tooltip_text(Some("Search apps"));
        split_search_btn.set_valign(Align::Center);
        split_search_btn.set_has_frame(false);

        let split_header = gtk4::Box::new(Orientation::Horizontal, 12);
        split_header.add_css_class("oneos-split-header");
        split_header.set_hexpand(true);
        split_header.append(&split_titles);
        split_header.append(&split_search_btn);

        let split_header_revealer = Revealer::builder()
            .transition_type(RevealerTransitionType::SlideDown)
            .transition_duration(220)
            .reveal_child(false)
            .hexpand(true)
            .child(&split_header)
            .build();

        let apps_panel = gtk4::Box::new(Orientation::Vertical, 0);
        apps_panel.add_css_class("oneos-apps-panel");
        apps_panel.set_hexpand(true);
        apps_panel.set_vexpand(false);
        apps_panel.set_size_request(-1, apps_panel_h);
        apps_panel.append(&scroller);

        let stage = gtk4::Box::new(Orientation::Vertical, 0);
        stage.add_css_class("oneos-center-stage");
        stage.set_size_request(stage_w, -1);
        stage.set_halign(Align::Center);
        stage.set_valign(Align::Center);
        stage.set_vexpand(true);
        stage.append(&dashboard_card);
        stage.append(&split_header_revealer);
        stage.append(&apps_panel);

        let stage_slot = gtk4::Box::new(Orientation::Vertical, 0);
        stage_slot.set_hexpand(true);
        stage_slot.set_vexpand(true);
        stage_slot.append(&stage);

        let split_spacer_left = gtk4::Box::new(Orientation::Vertical, 0);
        split_spacer_left.set_hexpand(true);
        split_spacer_left.set_vexpand(true);
        split_spacer_left.set_can_target(false);
        split_spacer_left.set_visible(false);

        let split_spacer_right = gtk4::Box::new(Orientation::Vertical, 0);
        split_spacer_right.set_hexpand(true);
        split_spacer_right.set_vexpand(true);
        split_spacer_right.set_can_target(false);
        split_spacer_right.set_visible(false);

        let split_row = gtk4::Box::new(Orientation::Horizontal, 0);
        split_row.set_hexpand(true);
        split_row.set_vexpand(true);
        split_row.append(&split_spacer_left);
        split_row.append(&stage_slot);
        split_row.append(&split_spacer_right);

        let grid = Self {
            flow,
            scroller,
            search,
            search_revealer,
            empty_label,
            entries: Rc::new(RefCell::new(Vec::new())),
            resources,
            right_frame,
            quick_pills,
            drives_menu,
            power_menu,
            top_strip_box: top_strip.container.clone(),
            dashboard_card,
            apps_panel,
            split_header_revealer,
            stage,
            stage_w,
            apps_panel_h,
            split_row,
            split_spacer_left,
            split_spacer_right,
            split_side: Rc::new(Cell::new(SplitPickerSide::None)),
            window: window.clone(),
            tracker,
            latest_wins,
        };

        let g_split_search = grid.clone();
        split_search_btn.connect_clicked(move |_| {
            g_split_search.reveal_search(None);
        });

        let pills_t = grid.quick_pills.clone();
        let drives_t1 = grid.drives_menu.clone();
        let power_t1 = grid.power_menu.clone();
        top_strip.bt_btn.connect_clicked(move |_| {
            let _ = Command::new("eon-settings")
                .arg("bluetooth")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        });
        let vol_btn_for_click = top_strip.vol_btn.clone();
        top_strip.vol_btn.connect_clicked(move |_| {
            drives_t1.set_revealed(false);
            power_t1.set_revealed(false);
            pills_t.toggle();
        });

        let drives_t = grid.drives_menu.clone();
        let pills_t2 = grid.quick_pills.clone();
        let power_t2 = grid.power_menu.clone();
        let drives_btn_for_click = top_strip.drives_btn.clone();
        top_strip.drives_btn.connect_clicked(move |_| {
            pills_t2.set_revealed(false);
            power_t2.set_revealed(false);
            drives_t.toggle();
        });

        let power_t = grid.power_menu.clone();
        let pills_t3 = grid.quick_pills.clone();
        let drives_t3 = grid.drives_menu.clone();
        let power_btn_for_click = top_strip.power_btn.clone();
        let layout_for_align = top_strip.layout_label.clone();
        let power_for_align = top_strip.power_btn.clone();
        let win_for_align = window.clone();
        top_strip.power_btn.connect_clicked(move |_| {
            if let (Some(lb), Some(rb)) = (
                layout_for_align.compute_bounds(&win_for_align),
                power_for_align.compute_bounds(&win_for_align),
            ) {
                let cluster_w = (rb.x() + rb.width() - lb.x()).round().max(120.0) as i32;
                let right_margin =
                    (win_for_align.width() as f32 - (rb.x() + rb.width())).round().max(0.0) as i32;
                let top_margin = (rb.y() + rb.height() + 10.0).round().max(44.0) as i32;
                power_t.align_to_cluster(cluster_w, right_margin, top_margin);
            }
            pills_t3.set_revealed(false);
            drives_t3.set_revealed(false);
            power_t.toggle();
        });

        // Close revealed popovers (Volume/Brightness, External Drives, Power Menu) on Escape
        let win_esc_pop = EventControllerKey::new();
        let pills_esc = grid.quick_pills.clone();
        let drives_esc = grid.drives_menu.clone();
        let power_esc = grid.power_menu.clone();
        win_esc_pop.connect_key_pressed(move |_, key, _, _| {
            if key == Key::Escape
                && (pills_esc.is_revealed() || drives_esc.is_revealed() || power_esc.is_revealed())
            {
                pills_esc.set_revealed(false);
                drives_esc.set_revealed(false);
                power_esc.set_revealed(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(win_esc_pop);

        // Dismiss top-right popovers when clicking anywhere outside them and their trigger buttons
        let dismiss_click = GestureClick::new();
        dismiss_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let pills_out = grid.quick_pills.clone();
        let drives_out = grid.drives_menu.clone();
        let power_out = grid.power_menu.clone();
        let win_out = window.clone();
        dismiss_click.connect_pressed(move |_, _, x, y| {
            let any_open =
                pills_out.is_revealed() || drives_out.is_revealed() || power_out.is_revealed();
            if !any_open {
                return;
            }
            let in_widget = |w: &gtk4::Widget| {
                w.compute_bounds(&win_out).is_some_and(|b| {
                    x >= b.x() as f64
                        && x <= (b.x() + b.width()) as f64
                        && y >= b.y() as f64
                        && y <= (b.y() + b.height()) as f64
                })
            };
            let pills_w: gtk4::Widget = pills_out.widget().clone().upcast();
            let vol_w: gtk4::Widget = vol_btn_for_click.clone().upcast();
            if pills_out.is_revealed() && !in_widget(&pills_w) && !in_widget(&vol_w) {
                pills_out.set_revealed(false);
            }
            let drives_w: gtk4::Widget = drives_out.widget().clone().upcast();
            let dbtn_w: gtk4::Widget = drives_btn_for_click.clone().upcast();
            if drives_out.is_revealed() && !in_widget(&drives_w) && !in_widget(&dbtn_w) {
                drives_out.set_revealed(false);
            }
            let power_w: gtk4::Widget = power_out.widget().clone().upcast();
            let pbtn_w: gtk4::Widget = power_btn_for_click.clone().upcast();
            if power_out.is_revealed() && !in_widget(&power_w) && !in_widget(&pbtn_w) {
                power_out.set_revealed(false);
            }
        });
        window.add_controller(dismiss_click);

        let vadj = grid.scroller.vadjustment();
        let g_fade_v = grid.clone();
        vadj.connect_value_changed(move |_| {
            g_fade_v.update_scroll_fade();
        });
        let g_fade_c = grid.clone();
        vadj.connect_changed(move |_| {
            g_fade_c.update_scroll_fade();
        });

        let g_filter = grid.clone();
        grid.search.connect_changed(move |entry| {
            let txt = entry.text();
            g_filter.apply_filter(txt.as_str());
            if txt.is_empty() && !entry.has_focus() {
                g_filter.search_revealer.set_reveal_child(false);
            }
        });

        let g_activate = grid.clone();
        grid.search.connect_activate(move |entry| {
            let first = g_activate
                .entries
                .borrow()
                .iter()
                .find(|e| e.tile.is_visible())
                .map(|e| {
                    (
                        e.desktop_id.clone(),
                        e.wm_class.clone(),
                        e.target.clone(),
                        e.search_key.clone(),
                    )
                });
            if let Some((desktop_id, wm_class, target, label)) = first {
                g_activate.activate_or_launch(&desktop_id, &wm_class, &target, &label);
                entry.set_text("");
                g_activate.search_revealer.set_reveal_child(false);
                gtk4::prelude::GtkWindowExt::set_focus(&g_activate.window, None::<&gtk4::Widget>);
            }
        });

        let search_keys = EventControllerKey::new();
        let g_esc = grid.clone();
        search_keys.connect_key_pressed(move |_, key, _, _| {
            if key == Key::Escape {
                g_esc.search.set_text("");
                g_esc.search_revealer.set_reveal_child(false);
                gtk4::prelude::GtkWindowExt::set_focus(&g_esc.window, None::<&gtk4::Widget>);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        grid.search.add_controller(search_keys);

        // Type-to-search (or `/` / `Ctrl+F`) on the desktop reveals Spotlight cleanly.
        let win_keys = EventControllerKey::new();
        let g_type = grid.clone();
        win_keys.connect_key_pressed(move |_, key, _, mods| {
            if g_type.search.has_focus() {
                return glib::Propagation::Proceed;
            }
            let ctrl = mods.contains(ModifierType::CONTROL_MASK);
            let alt = mods.contains(ModifierType::ALT_MASK);
            let super_mod = mods.contains(ModifierType::SUPER_MASK);
            if alt || super_mod {
                return glib::Propagation::Proceed;
            }
            if (ctrl && matches!(key, Key::f | Key::F)) || key == Key::slash {
                g_type.reveal_search(None);
                return glib::Propagation::Stop;
            }
            if !ctrl && let Some(ch) = key.to_unicode() && ch.is_alphanumeric() {
                g_type.reveal_search(Some(ch));
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(win_keys);

        grid.reload_apps();
        grid
    }

    fn reveal_search(&self, initial_char: Option<char>) {
        self.search_revealer.set_reveal_child(true);
        if let Some(ch) = initial_char {
            let mut txt = self.search.text().to_string();
            txt.push(ch);
            self.search.set_text(&txt);
        }
        self.search.grab_focus();
        self.search.set_position(-1);
    }

    fn activate_or_launch(
        &self,
        desktop_id: &str,
        wm_class: &str,
        target: &LaunchTarget,
        name: &str,
    ) {
        if let Some(region) = self.split_side.get().target_region() {
            write_pending_split_region(region);
            let min_match_id = {
                let wins = self.latest_wins.borrow();
                wins.iter()
                    .find(|w| w.minimized && window_matches_ids(desktop_id, wm_class, target, &w.app_id))
                    .map(|w| w.id)
            };
            if let (Some(id), Some(tracker)) = (min_match_id, self.tracker.as_ref()) {
                tracker.send(ToplevelCmd::Activate(id));
            } else {
                launch_target(target, name);
            }
            return;
        }
        let match_id = {
            let wins = self.latest_wins.borrow();
            wins.iter()
                .find(|w| window_matches_ids(desktop_id, wm_class, target, &w.app_id))
                .map(|w| w.id)
        };
        if let (Some(id), Some(tracker)) = (match_id, self.tracker.as_ref()) {
            tracker.send(ToplevelCmd::Activate(id));
        } else {
            launch_target(target, name);
        }
    }

    fn apply_split_mode(&self, next: SplitPickerSide) {
        if self.split_side.get() == next {
            return;
        }
        self.split_side.set(next);
        self.search.set_text("");
        self.search_revealer.set_reveal_child(false);
        gtk4::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk4::Widget>);

        self.stage.remove_css_class("is-split-picker");
        self.stage.remove_css_class("is-split-left");
        self.stage.remove_css_class("is-split-right");

        match next {
            SplitPickerSide::None => {
                self.top_strip_box.set_visible(true);
                self.quick_pills.set_visible(true);
                self.drives_menu.set_visible(true);
                self.power_menu.set_visible(true);
                self.dashboard_card.set_visible(true);
                self.split_header_revealer.set_reveal_child(false);
                self.stage.remove_css_class("is-split-entering");
                self.split_spacer_left.set_visible(false);
                self.split_spacer_right.set_visible(false);
                self.split_row.set_homogeneous(false);
                self.stage.set_size_request(self.stage_w, -1);
                self.stage.set_halign(Align::Center);
                self.stage.set_valign(Align::Center);
                self.apps_panel.set_vexpand(false);
                self.apps_panel.set_size_request(-1, self.apps_panel_h);
                self.flow.set_min_children_per_line(7);
                self.flow.set_max_children_per_line(7);
                self.flow.set_column_spacing(18);
                self.flow.set_row_spacing(22);
                let g_pub = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(120), move || {
                    g_pub.publish_icon_rects();
                });
            }
            SplitPickerSide::Left | SplitPickerSide::Right => {
                self.top_strip_box.set_visible(false);
                self.quick_pills.set_visible(false);
                self.drives_menu.set_visible(false);
                self.power_menu.set_visible(false);
                self.dashboard_card.set_visible(false);
                self.split_spacer_left.set_visible(next == SplitPickerSide::Right);
                self.split_spacer_right.set_visible(next == SplitPickerSide::Left);
                self.split_row.set_homogeneous(true);
                self.stage.set_size_request(-1, -1);
                self.stage.set_halign(Align::Fill);
                self.stage.set_valign(Align::Fill);
                self.apps_panel.set_vexpand(true);
                self.apps_panel.set_size_request(-1, -1);
                self.stage.add_css_class("is-split-picker");
                self.stage.add_css_class("is-split-entering");
                self.stage.add_css_class(if next == SplitPickerSide::Right {
                    "is-split-right"
                } else {
                    "is-split-left"
                });
                self.flow.set_min_children_per_line(4);
                self.flow.set_max_children_per_line(4);
                self.flow.set_column_spacing(12);
                self.flow.set_row_spacing(18);
                self.scroller.vadjustment().set_value(0.0);
                self.split_header_revealer.set_reveal_child(true);
                let stage_anim = self.stage.clone();
                glib::timeout_add_local_once(Duration::from_millis(24), move || {
                    stage_anim.remove_css_class("is-split-entering");
                });
            }
        }
    }

    fn apply_window_snapshot(&self, wins: &[ToplevelInfo]) {
        *self.latest_wins.borrow_mut() = wins.to_vec();
        let summary = read_tiled_state();
        for entry in self.entries.borrow().iter() {
            update_entry_ring(entry, wins, &summary.masks);
        }
        self.apply_split_mode(summary.split_picker_side());
    }

    fn queue_ring_redraws(&self) {
        for entry in self.entries.borrow().iter() {
            entry.ring.queue_redraw();
        }
        self.resources.queue_redraw();
        self.quick_pills.queue_redraw();
    }

    fn build_tile(
        &self,
        icon_opt: Option<gio::Icon>,
        name: &str,
        desktop_id: String,
        wm_class: String,
        target: LaunchTarget,
        is_pwa: bool,
    ) -> (FlowBoxChild, Button, HomeRingOverlay) {
        let icon = match icon_opt {
            Some(gicon) => Image::from_gicon(&gicon),
            None => Image::from_icon_name(if is_pwa {
                "applications-internet"
            } else {
                "application-x-executable"
            }),
        };
        icon.set_pixel_size(42);
        icon.set_halign(Align::Center);
        icon.set_valign(Align::Center);
        icon.set_vexpand(true);

        let circle = gtk4::Box::new(Orientation::Vertical, 0);
        circle.add_css_class("oneos-icon-circle");
        circle.set_halign(Align::Center);
        circle.set_valign(Align::Center);
        circle.append(&icon);

        let ring = HomeRingOverlay::new();

        let icon_overlay = Overlay::new();
        icon_overlay.set_size_request(HOME_RING_SIZE, HOME_RING_SIZE);
        icon_overlay.set_halign(Align::Center);
        icon_overlay.set_valign(Align::Center);
        icon_overlay.set_child(Some(&circle));
        icon_overlay.add_overlay(ring.widget());

        if is_pwa {
            let dot = gtk4::Box::new(Orientation::Vertical, 0);
            dot.add_css_class("oneos-pwa-dot");
            dot.set_halign(Align::End);
            dot.set_valign(Align::End);
            dot.set_can_target(false);
            icon_overlay.add_overlay(&dot);
        }

        let label = Label::new(Some(name));
        label.add_css_class("oneos-app-label");
        label.set_halign(Align::Center);
        label.set_justify(gtk4::Justification::Center);
        label.set_ellipsize(pango::EllipsizeMode::End);
        label.set_max_width_chars(12);
        label.set_lines(1);

        let vbox = gtk4::Box::new(Orientation::Vertical, 6);
        vbox.set_halign(Align::Center);
        vbox.set_valign(Align::Start);
        vbox.append(&icon_overlay);
        vbox.append(&label);

        let btn = Button::builder()
            .child(&vbox)
            .tooltip_text(name)
            .has_frame(false)
            .build();
        btn.add_css_class("oneos-tile-btn");

        let g_click = self.clone();
        let target_click = target.clone();
        let name_click = name.to_string();
        let desktop_click = desktop_id.clone();
        let wm_click = wm_class.clone();
        let btn_anim = btn.clone();
        btn.connect_clicked(move |_| {
            btn_anim.add_css_class("is-launching");
            let b_rem = btn_anim.clone();
            glib::timeout_add_local_once(Duration::from_millis(240), move || {
                b_rem.remove_css_class("is-launching");
            });
            g_click.activate_or_launch(&desktop_click, &wm_click, &target_click, &name_click);
        });

        let rclick = GestureClick::new();
        rclick.set_button(3);
        let btn_ctx = btn.clone();
        let g_ctx = self.clone();
        let target_ctx = target;
        let name_ctx = name.to_string();
        let desktop_ctx = desktop_id;
        let wm_ctx = wm_class;
        rclick.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(EventSequenceState::Claimed);
            let matched_ids: Vec<u64> = g_ctx
                .latest_wins
                .borrow()
                .iter()
                .filter(|w| {
                    (!wm_ctx.is_empty() && wm_ctx.eq_ignore_ascii_case(w.app_id.trim()))
                        || (!desktop_ctx.is_empty()
                            && pins::matches_desktop_id(&desktop_ctx, &w.app_id))
                        || (!desktop_ctx.is_empty()
                            && pins::stem(&desktop_ctx) == pins::stem(&w.app_id))
                })
                .map(|w| w.id)
                .collect();

            let mut items = Vec::new();
            if let (Some(&first_id), Some(tracker)) = (matched_ids.first(), g_ctx.tracker.as_ref())
            {
                let t_sw = tracker.clone();
                items.push(ContextMenuItem::new(
                    "Switch To",
                    "go-next-symbolic",
                    move || t_sw.send(ToplevelCmd::Activate(first_id)),
                ));
                let target_new = target_ctx.clone();
                let name_new = name_ctx.clone();
                items.push(ContextMenuItem::new(
                    "New Window",
                    "window-new-symbolic",
                    move || launch_target(&target_new, &name_new),
                ));
                let t_cl = tracker.clone();
                let ids_cl = matched_ids;
                items.push(
                    ContextMenuItem::new("Close", "window-close-symbolic", move || {
                        for id in &ids_cl {
                            t_cl.send(ToplevelCmd::Close(*id));
                        }
                    })
                    .destructive(),
                );
            } else {
                let target_open = target_ctx.clone();
                let name_open = name_ctx.clone();
                items.push(ContextMenuItem::new(
                    "Open",
                    "media-playback-start-symbolic",
                    move || launch_target(&target_open, &name_open),
                ));
            }

            show_context_menu(&btn_ctx, &name_ctx, PositionType::Bottom, items);
        });
        btn.add_controller(rclick);

        let child = FlowBoxChild::new();
        child.set_focusable(false);
        child.set_child(Some(&btn));
        (child, btn, ring)
    }

    fn reload_apps(&self) {
        while let Some(child) = self.flow.first_child() {
            self.flow.remove(&child);
        }
        self.entries.borrow_mut().clear();

        struct GridItem {
            name: String,
            desc: String,
            desktop_id: String,
            wm_class: String,
            icon: Option<gio::Icon>,
            target: LaunchTarget,
            is_pwa: bool,
        }

        let mut seen_ids = HashSet::new();
        let mut seen_names = HashSet::new();
        let mut items: Vec<GridItem> = Vec::new();

        // 1. Browser PWA desktop entries (native + Flatpak Chromium/Chrome/Brave/Edge)
        for dir in user_pwa_app_dirs() {
            let Ok(rd) = fs::read_dir(&dir) else {
                continue;
            };
            for ent in rd.flatten() {
                let path = ent.path();
                if path.extension().and_then(|s| s.to_str()) != Some("desktop") {
                    continue;
                }
                let Some(pwa) = parse_pwa_desktop_file(&path) else {
                    continue;
                };
                let name_key = pwa.name.trim().to_ascii_lowercase();
                if name_key.is_empty() {
                    continue;
                }
                if !pwa.id_key.is_empty() && !seen_ids.insert(pwa.id_key.clone()) {
                    continue;
                }
                seen_names.insert(name_key);
                items.push(GridItem {
                    name: pwa.name,
                    desc: pwa.comment,
                    desktop_id: pwa.id_key,
                    wm_class: pwa.wm_class,
                    icon: pwa.icon,
                    target: LaunchTarget::Command(pwa.exec_args),
                    is_pwa: true,
                });
            }
        }

        // 2. Standard XDG + Flatpak applications from GIO
        for info in gio::AppInfo::all() {
            if !info.should_show() {
                continue;
            }
            let id_key = info
                .id()
                .map(|s| s.to_string().to_ascii_lowercase())
                .unwrap_or_default();
            if matches!(
                id_key.as_str(),
                "com.system76.cosmicsettings.desktop"
                    | "org.gnome.fileroller.desktop"
                    | "org.gnome.snapshot.desktop"
                    | "org.gnome.baobab.desktop"
                    | "org.gnome.diskutility.desktop"
                    | "org.gnome.texteditor.desktop"
                    | "org.gnome.settings.desktop"
                    | "org.eonos.screenshot.desktop"
                    | "htop.desktop"
                    | "thunar.desktop"
                    | "thunar-bulk-rename.desktop"
                    | "thunar-settings.desktop"
                    | "thunar-volman-settings.desktop"
                    | "foot.desktop"
                    | "foot-server.desktop"
                    | "footclient.desktop"
                    | "com.gabm.satty.desktop"
                    | "satty.desktop"
                    | "org.freedesktop.ibus.setup.desktop"
                    | "nm-connection-editor.desktop"
                    | "org.freedesktop.malcontentcontrol.desktop"
            ) {
                continue;
            }
            let name = info.name().to_string();
            let name_key = name.trim().to_ascii_lowercase();
            if name_key.is_empty() {
                continue;
            }
            if (!id_key.is_empty() && seen_ids.contains(&id_key))
                || seen_names.contains(&name_key)
            {
                continue;
            }
            let cmd = info
                .commandline()
                .map(|c| c.to_string_lossy().into_owned())
                .unwrap_or_default();
            let is_pwa = is_pwa_desktop_id_or_cmd(&id_key, "", &cmd);
            if !id_key.is_empty() {
                seen_ids.insert(id_key.clone());
            }
            seen_names.insert(name_key);
            let desc = info
                .description()
                .map(|d| d.to_string())
                .unwrap_or_default();
            items.push(GridItem {
                name,
                desc,
                desktop_id: id_key,
                wm_class: String::new(),
                icon: info.icon(),
                target: LaunchTarget::Gio(info),
                is_pwa,
            });
        }

        items.sort_by_key(|item| item.name.to_ascii_lowercase());

        for item in items {
            let pwa_tag = if item.is_pwa { " pwa web app" } else { "" };
            let search_key = format!("{} {}{pwa_tag}", item.name, item.desc).to_ascii_lowercase();

            let (tile, btn, ring) = self.build_tile(
                item.icon,
                &item.name,
                item.desktop_id.clone(),
                item.wm_class.clone(),
                item.target.clone(),
                item.is_pwa,
            );
            self.flow.append(&tile);
            self.entries.borrow_mut().push(AppEntry {
                search_key,
                desktop_id: item.desktop_id,
                wm_class: item.wm_class,
                target: item.target,
                btn,
                ring,
                tile,
            });
        }

        let wins = self.latest_wins.borrow().clone();
        self.apply_window_snapshot(&wins);
        self.apply_filter(self.search.text().as_str());
        let g_pub = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(200), move || {
            g_pub.publish_icon_rects();
        });
    }

    /// Export desktop icon center coordinates to `$XDG_RUNTIME_DIR/oneos-icons.state`
    /// so `eon-frame` can smoothly animate windows minimizing straight into their icons.
    fn publish_icon_rects(&self) {
        if self.split_side.get() != SplitPickerSide::None {
            return;
        }
        let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") else {
            return;
        };
        let mut out = String::new();
        for entry in self.entries.borrow().iter() {
            if !entry.tile.is_visible() {
                continue;
            }
            let Some(bounds) = entry.btn.compute_bounds(&self.window) else {
                continue;
            };
            let cx = (bounds.x() + bounds.width() * 0.5).round() as i32;
            let cy = (bounds.y() + bounds.height() * 0.5).round() as i32;
            if cx <= 0 && cy <= 0 {
                continue;
            }
            let mut keys: Vec<String> = Vec::new();
            let d_stem = pins::stem(&entry.desktop_id);
            if !d_stem.is_empty() {
                keys.push(d_stem.clone());
                if let Some(last) = d_stem.rsplit('.').next()
                    && last.len() >= 3
                    && last != d_stem
                {
                    keys.push(last.to_string());
                }
            }
            if !entry.wm_class.is_empty() {
                keys.push(entry.wm_class.trim().to_ascii_lowercase());
            }
            if let LaunchTarget::Gio(ref info) = entry.target
                && let Some(exec) = info.executable()
                && let Some(fname) = exec.file_name().and_then(|s| s.to_str())
            {
                let ex_lower = fname.trim().to_ascii_lowercase();
                if ex_lower.len() >= 3 {
                    keys.push(ex_lower);
                }
            }
            for k in keys {
                out.push_str(&format!("{k}\t{cx}\t{cy}\n"));
            }
        }
        let tmp = Path::new(&runtime).join("oneos-icons.state.tmp");
        let dst = Path::new(&runtime).join("oneos-icons.state");
        if fs::write(&tmp, out).is_ok() {
            let _ = fs::rename(&tmp, &dst);
        }
    }

    fn update_scroll_fade(&self) {
        let vadj = self.scroller.vadjustment();
        let scrolled = vadj.value() > 0.5;
        for entry in self.entries.borrow().iter() {
            if !entry.tile.is_visible() {
                continue;
            }
            if !scrolled {
                entry.tile.set_opacity(1.0);
                continue;
            }
            if let Some(bounds) = entry.tile.compute_bounds(&self.scroller) {
                let y = bounds.y() as f64;
                let h = (bounds.height() as f64).max(1.0);
                if y >= 14.0 {
                    entry.tile.set_opacity(1.0);
                } else {
                    let t = ((y + h * 0.45) / (h * 0.45 + 14.0)).clamp(0.0, 1.0);
                    let alpha = t * t * (3.0 - 2.0 * t);
                    entry.tile.set_opacity(alpha);
                }
            } else {
                entry.tile.set_opacity(1.0);
            }
        }
        self.publish_icon_rects();
    }

    fn apply_filter(&self, query: &str) {
        let q = query.trim().to_ascii_lowercase();
        let mut visible_count = 0usize;
        for entry in self.entries.borrow().iter() {
            let matches = q.is_empty() || entry.search_key.contains(&q);
            entry.tile.set_visible(matches);
            if matches {
                visible_count += 1;
            }
        }
        self.empty_label.set_visible(visible_count == 0);
        self.scroller.vadjustment().set_value(0.0);
        let g_fade = self.clone();
        glib::idle_add_local_once(move || {
            g_fade.update_scroll_fade();
        });
    }

    fn widget(&self) -> Overlay {
        let root = gtk4::Box::new(Orientation::Vertical, 0);
        root.add_css_class("oneos-home-scrim");
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.append(&self.top_strip_box);
        root.append(&self.split_row);

        let overlay = Overlay::new();
        overlay.set_hexpand(true);
        overlay.set_vexpand(true);
        overlay.set_child(Some(&root));
        overlay.add_overlay(&self.search_revealer);
        overlay.add_overlay(self.quick_pills.widget());
        overlay.add_overlay(self.drives_menu.widget());
        overlay.add_overlay(self.power_menu.widget());
        overlay
    }
}

fn create_background_window(
    app: &adw::Application,
    monitor: Option<&Monitor>,
    interactive: bool,
    tracker: Option<ToplevelClient>,
) -> (Window, Picture, Option<(HomeGrid, TopStrip)>) {
    let win = Window::builder()
        .application(app)
        .decorated(false)
        .build();
    win.add_css_class("oneos-home-window");

    if gtk4_layer_shell::is_supported() {
        win.init_layer_shell();
        win.set_namespace(Some(if interactive {
            "oneos-home"
        } else {
            "oneos-wallpaper"
        }));
        win.set_layer(Layer::Background);
        if let Some(mon) = monitor {
            win.set_monitor(Some(mon));
        }
        win.set_anchor(Edge::Top, true);
        win.set_anchor(Edge::Bottom, true);
        win.set_anchor(Edge::Left, true);
        win.set_anchor(Edge::Right, true);
        win.set_exclusive_zone(0);
        win.set_keyboard_mode(if interactive {
            KeyboardMode::OnDemand
        } else {
            KeyboardMode::None
        });
    } else {
        win.set_default_size(1280, 720);
    }

    let picture = Picture::new();
    picture.set_content_fit(ContentFit::Cover);
    picture.set_can_shrink(true);
    picture.set_hexpand(true);
    picture.set_vexpand(true);

    let extras = if interactive {
        let (mon_w, mon_h) = monitor
            .map(|m| {
                let g = m.geometry();
                (g.width(), g.height())
            })
            .filter(|&(w, h)| w > 0 && h > 0)
            .unwrap_or((1280, 720));
        let stage_w = ((mon_w as f64 * 0.62).round() as i32).clamp(840, 1080);
        let apps_panel_h = ((mon_h as f64 * 0.48).round() as i32).clamp(340, 490);
        let strip = build_top_strip();
        let grid = HomeGrid::new(&win, tracker, &strip, stage_w, apps_panel_h);
        let overlay = Overlay::new();
        overlay.set_hexpand(true);
        overlay.set_vexpand(true);
        overlay.set_child(Some(&picture));
        overlay.add_overlay(&grid.widget());
        win.set_child(Some(&overlay));
        Some((grid, strip))
    } else {
        win.set_child(Some(&picture));
        None
    };

    (win, picture, extras)
}

fn build_ui(app: &adw::Application) {
    if !app.windows().is_empty() {
        return;
    }
    let _hold = app.hold();
    std::mem::forget(_hold);

    eon_core::init_dark_theme(HOME_CSS);

    let toplevel_pair = ToplevelClient::spawn();
    let (tracker_opt, snap_rx_opt) = match toplevel_pair {
        Some((client, rx)) => (Some(client), Some(rx)),
        None => (None, None),
    };

    let mut monitors: Vec<Monitor> = Vec::new();
    if let Some(display) = gtk4::gdk::Display::default() {
        let theme = gtk4::IconTheme::for_display(&display);
        register_icon_search_paths(&theme);

        let mon_list = display.monitors();
        for i in 0..mon_list.n_items() {
            if let Some(obj) = mon_list.item(i)
                && let Ok(mon) = obj.downcast::<Monitor>()
            {
                monitors.push(mon);
            }
        }
    }

    let mut windows: Vec<Window> = Vec::new();
    let mut pictures: Vec<Picture> = Vec::new();
    let mut primary_extras: Option<(HomeGrid, TopStrip)> = None;

    if monitors.is_empty() {
        let (win, pic, extras) = create_background_window(app, None, true, tracker_opt.clone());
        primary_extras = extras;
        windows.push(win);
        pictures.push(pic);
    } else {
        for (idx, mon) in monitors.iter().enumerate() {
            let is_primary = idx == 0;
            let (win, pic, extras) = create_background_window(
                app,
                Some(mon),
                is_primary,
                if is_primary {
                    tracker_opt.clone()
                } else {
                    None
                },
            );
            if is_primary {
                primary_extras = extras;
            }
            windows.push(win);
            pictures.push(pic);
        }
    }

    let bg_gs = open_settings("org.gnome.desktop.background");
    let tp_gs = open_settings("org.gnome.desktop.peripherals.touchpad");
    let mouse_gs = open_settings("org.gnome.desktop.peripherals.mouse");
    let input_gs = open_settings("org.gnome.desktop.input-sources");
    let iface_gs = open_settings("org.gnome.desktop.interface");

    let pics_ref = Rc::new(pictures);
    let apply_wallpaper = {
        let pics = Rc::clone(&pics_ref);
        let bg_ref = bg_gs.clone();
        move || {
            if let Some(path) = resolve_wallpaper(bg_ref.as_ref()) {
                for pic in pics.iter() {
                    pic.set_filename(Some(&path));
                }
                persist_wallpaper_hint(&path);
                generate_ambience_blur(&path);
            }
        }
    };
    apply_wallpaper();

    if let Some(ref gs) = bg_gs {
        let apply_bg = apply_wallpaper.clone();
        gs.connect_changed(None, move |_, key| {
            if matches!(key, "picture-uri" | "picture-uri-dark") {
                apply_bg();
            }
        });
    }

    if let Some(ref gs) = tp_gs {
        let tp_c = tp_gs.clone();
        let m_c = mouse_gs.clone();
        gs.connect_changed(None, move |_, key| {
            if matches!(
                key,
                "natural-scroll" | "tap-to-click" | "speed" | "left-handed"
            ) {
                sync_labwc_libinput(tp_c.as_ref(), m_c.as_ref());
            }
        });
    }
    if let Some(ref gs) = mouse_gs {
        let tp_c = tp_gs.clone();
        let m_c = mouse_gs.clone();
        gs.connect_changed(None, move |_, key| {
            if matches!(key, "natural-scroll" | "speed" | "left-handed") {
                sync_labwc_libinput(tp_c.as_ref(), m_c.as_ref());
            }
        });
    }

    if let Some(ref gs) = input_gs {
        let in_c = input_gs.clone();
        let if_c = iface_gs.clone();
        gs.connect_changed(None, move |_, key| {
            if matches!(key, "sources" | "xkb-options") {
                sync_labwc_environment(in_c.as_ref(), if_c.as_ref());
            }
        });
    }
    if let Some(ref gs) = iface_gs {
        let in_c = input_gs.clone();
        let if_c = iface_gs.clone();
        gs.connect_changed(None, move |s, key| {
            if matches!(key, "cursor-theme" | "cursor-size") {
                sync_labwc_environment(in_c.as_ref(), if_c.as_ref());
            } else if key == "accent-color" {
                let pal = eon_core::accent::palette_for(s.string("accent-color").as_str());
                sync_labwc_accent(pal);
            }
        });
    }

    let app_monitor = gio::AppInfoMonitor::get();
    let mut dir_monitors: Vec<gio::FileMonitor> = Vec::new();
    if let Some((grid, strip)) = primary_extras {
        // 1s live CPU / RAM / Internet speed sampling in the left desktop frame
        grid.resources.start_polling();

        // Live Notifications D-Bus server & EON OS MPRIS media player in the right frame
        grid.right_frame.start_services();

        // Live external drives watcher (highlights the top-strip Drives icon when USB/external disks are attached)
        let drives_btn_state = strip.drives_btn.clone();
        grid.drives_menu.start_polling(move |count| {
            if count > 0 {
                drives_btn_state.add_css_class("has-drives");
                drives_btn_state.set_tooltip_text(Some(&format!("External Drives ({count})")));
            } else {
                drives_btn_state.remove_css_class("has-drives");
                drives_btn_state.set_tooltip_text(Some("External Drives"));
            }
        });

        // Initial telemetry sync + 4s live update for top strip & vertical Volume/Brightness pills
        let initial_snap = TelemetrySnapshot::collect();
        strip.apply(&initial_snap);
        grid.quick_pills.apply_telemetry(&initial_snap);
        let strip_poll = strip.clone();
        let pills_poll = grid.quick_pills.clone();
        glib::timeout_add_local(Duration::from_secs(4), move || {
            let snap = TelemetrySnapshot::collect();
            strip_poll.apply(&snap);
            pills_poll.apply_telemetry(&snap);
            glib::ControlFlow::Continue
        });

        // 120ms poll of Wayland foreign-toplevel snapshots + split-screen state file
        let grid_wl = grid.clone();
        let mut last_snap: Option<WaylandSnapshot> = None;
        let mut last_tiled_raw = String::new();
        glib::timeout_add_local(Duration::from_millis(120), move || {
            let mut dirty = false;
            if let Some(ref rx) = snap_rx_opt {
                while let Ok(snap) = rx.try_recv() {
                    last_snap = Some(snap);
                    dirty = true;
                }
            }
            let cur_tiled = std::env::var("XDG_RUNTIME_DIR")
                .ok()
                .and_then(|rt| fs::read_to_string(Path::new(&rt).join("eon-tiled.state")).ok())
                .unwrap_or_default();
            if cur_tiled != last_tiled_raw {
                last_tiled_raw = cur_tiled;
                dirty = true;
            }
            if dirty {
                if let Some(ref snap) = last_snap {
                    grid_wl.apply_window_snapshot(&snap.windows);
                } else {
                    let wins = grid_wl.latest_wins.borrow().clone();
                    grid_wl.apply_window_snapshot(&wins);
                }
            }
            glib::ControlFlow::Continue
        });

        // Live accent redraw for both glowing app rings & resource widget gauges
        let grid_acc = grid.clone();
        eon_core::accent::watch_accent(move |_| {
            grid_acc.queue_ring_redraws();
        });

        // Live app grid refresh (Flatpak + Chromium/browser PWAs)
        let pending_reload = Rc::new(RefCell::new(None::<glib::SourceId>));
        let schedule_reload = {
            let grid_r = grid.clone();
            let pending_r = Rc::clone(&pending_reload);
            move || {
                if let Some(src) = pending_r.borrow_mut().take() {
                    src.remove();
                }
                let grid_t = grid_r.clone();
                let pending_t = Rc::clone(&pending_r);
                let src = glib::timeout_add_local_once(Duration::from_millis(250), move || {
                    pending_t.borrow_mut().take();
                    grid_t.reload_apps();
                });
                *pending_r.borrow_mut() = Some(src);
            }
        };

        let sched_gio = schedule_reload.clone();
        app_monitor.connect_changed(move |_| {
            sched_gio();
        });

        for dir in extra_app_watch_dirs() {
            if dir.starts_with(home_dir()) && !dir.exists() {
                let _ = fs::create_dir_all(&dir);
            }
            if !dir.is_dir() {
                continue;
            }
            let file = gio::File::for_path(&dir);
            if let Ok(mon) =
                file.monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            {
                let sched_dir = schedule_reload.clone();
                mon.connect_changed(move |_, _, _, _| {
                    sched_dir();
                });
                dir_monitors.push(mon);
            }
        }
    }

    let keepers: Rc<RefCell<Vec<gio::Settings>>> = Rc::new(RefCell::new(
        [bg_gs, tp_gs, mouse_gs, input_gs, iface_gs]
            .into_iter()
            .flatten()
            .collect(),
    ));
    let monitor_keeper: Rc<RefCell<Option<gio::AppInfoMonitor>>> =
        Rc::new(RefCell::new(Some(app_monitor)));
    let dir_monitors_keeper: Rc<RefCell<Vec<gio::FileMonitor>>> =
        Rc::new(RefCell::new(dir_monitors));

    if let Some(primary_win) = windows.first() {
        let k = Rc::clone(&keepers);
        let mk = Rc::clone(&monitor_keeper);
        let dm = Rc::clone(&dir_monitors_keeper);
        primary_win.connect_destroy(move |_| {
            k.borrow_mut().clear();
            mk.borrow_mut().take();
            dm.borrow_mut().clear();
        });
    }

    for win in windows {
        win.present();
    }
}

fn main() -> glib::ExitCode {
    let Some(_instance_lock) = eon_core::ipc::acquire_single_instance("oneos-home") else {
        return glib::ExitCode::SUCCESS;
    };

    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run()
}
