use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use gtk4::glib;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetKind {
    Wifi(u8),
    Ethernet,
    Offline,
}

#[derive(Debug, Clone)]
pub struct TelemetrySnapshot {
    pub time_str: String,
    pub date_str: String,
    pub layout: String,
    pub battery_pct: Option<u8>,
    pub battery_charging: bool,
    pub wifi_enabled: bool,
    pub net_kind: NetKind,
    pub bt_enabled: bool,
    pub bt_connected: bool,
    pub cam_active: bool,
    pub mic_active: bool,
    pub volume_pct: f64,
    pub muted: bool,
    pub brightness_pct: f64,
    pub backlight_name: Option<String>,
    pub backlight_max: u64,
}

impl Default for TelemetrySnapshot {
    fn default() -> Self {
        Self {
            time_str: format_local("%H:%M", "--:--"),
            date_str: format_local("%d.%m.%Y", "01.01.2026"),
            layout: read_layout_label(),
            battery_pct: None,
            battery_charging: false,
            wifi_enabled: false,
            net_kind: NetKind::Offline,
            bt_enabled: false,
            bt_connected: false,
            cam_active: false,
            mic_active: false,
            volume_pct: 0.70,
            muted: false,
            brightness_pct: 0.75,
            backlight_name: None,
            backlight_max: 0,
        }
    }
}

impl TelemetrySnapshot {
    pub fn net_bars(&self) -> u8 {
        match self.net_kind {
            NetKind::Wifi(bars) => bars.min(4),
            NetKind::Ethernet => 4,
            NetKind::Offline => 0,
        }
    }

    pub fn net_icon_name(&self) -> &'static str {
        match self.net_kind {
            NetKind::Wifi(4) => "network-wireless-signal-excellent-symbolic",
            NetKind::Wifi(3) => "network-wireless-signal-good-symbolic",
            NetKind::Wifi(2) => "network-wireless-signal-ok-symbolic",
            NetKind::Wifi(_) => "network-wireless-signal-weak-symbolic",
            NetKind::Ethernet => "network-wired-symbolic",
            NetKind::Offline => "network-wireless-offline-symbolic",
        }
    }

    pub fn bt_icon_name(&self) -> &'static str {
        if self.bt_connected || self.bt_enabled {
            "bluetooth-active-symbolic"
        } else {
            "bluetooth-disabled-symbolic"
        }
    }

    pub fn volume_icon_name(&self) -> &'static str {
        if self.muted || self.volume_pct <= 0.01 {
            "audio-volume-muted-symbolic"
        } else {
            "audio-volume-high-symbolic"
        }
    }

    pub fn battery_icon_name(&self) -> &'static str {
        match self.battery_pct {
            Some(_) if self.battery_charging => "battery-full-charging-symbolic",
            Some(p) if p >= 80 => "battery-full-symbolic",
            Some(p) if p >= 40 => "battery-good-symbolic",
            Some(p) if p >= 15 => "battery-low-symbolic",
            Some(_) => "battery-caution-symbolic",
            None => "battery-full-symbolic",
        }
    }

    pub fn collect() -> Self {
        Self::collect_inner(true)
    }

    /// Lightweight zero-fork telemetry snapshot for `eon-dock` (skips `wpctl` subprocess).
    pub fn collect_dock() -> Self {
        Self::collect_inner(false)
    }

    fn collect_inner(with_audio: bool) -> Self {
        let (battery_pct, battery_charging) = read_battery_sysfs();
        let wifi_enabled = read_rfkill_enabled("wlan").unwrap_or_else(has_wireless_iface);
        let net_kind = read_network_status();
        let (bt_enabled, bt_connected) = read_bluetooth_status();
        let (backlight_name, backlight_max, brightness_pct) = read_backlight_sysfs();
        let (volume_pct, muted) = if with_audio {
            read_wpctl_volume().unwrap_or((0.70, false))
        } else {
            (0.70, false)
        };

        Self {
            time_str: format_local("%H:%M", "--:--"),
            date_str: format_local("%d.%m.%Y", "01.01.2026"),
            layout: read_layout_label(),
            battery_pct,
            battery_charging,
            wifi_enabled,
            net_kind,
            bt_enabled,
            bt_connected,
            cam_active: read_v4l2_active(),
            mic_active: read_alsa_capture_running(),
            volume_pct,
            muted,
            brightness_pct,
            backlight_name,
            backlight_max,
        }
    }

    pub fn tooltip(&self) -> String {
        let bat = match self.battery_pct {
            Some(p) if self.battery_charging => format!("Battery: {p}% (charging)"),
            Some(p) => format!("Battery: {p}%"),
            None => "Power: AC".to_string(),
        };
        let net = match self.net_kind {
            NetKind::Wifi(b) => format!("Wi-Fi: {b}/4"),
            NetKind::Ethernet => "Ethernet: connected".to_string(),
            NetKind::Offline => "Network: offline".to_string(),
        };
        let bt = if self.bt_connected {
            "BT: connected"
        } else if self.bt_enabled {
            "BT: on"
        } else {
            "BT: off"
        };
        format!("{bat}  •  {net}  •  {bt}")
    }
}

pub fn spawn_detached(cmd: &str, args: &[&str]) {
    let _ = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn toggle_wifi(enable: bool) {
    if enable {
        spawn_detached("rfkill", &["unblock", "wifi"]);
    }
    spawn_detached("nmcli", &["radio", "wifi", if enable { "on" } else { "off" }]);
}

pub fn toggle_bluetooth(enable: bool) {
    if enable {
        spawn_detached("rfkill", &["unblock", "bluetooth"]);
    }
    spawn_detached("bluetoothctl", &["power", if enable { "on" } else { "off" }]);
}

pub fn apply_volume(pct: f64) {
    let clamped = pct.clamp(0.0, 1.0);
    let arg = format!("{clamped:.2}");
    spawn_detached("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &arg]);
    let pct_u8 = (clamped * 100.0).round() as u8;
    crate::ipc::send(
        crate::ipc::SOCK_DOCK,
        &format!("osd:volume:{pct_u8}:0:0"),
    );
}

pub fn toggle_mute() {
    std::thread::spawn(|| {
        let (pct, muted) = toggle_mute_and_read();
        crate::ipc::send(
            crate::ipc::SOCK_DOCK,
            &format!("osd:volume:{pct}:{}:0", usize::from(muted)),
        );
    });
}

pub fn step_volume(delta_pct: i32) -> (u8, bool) {
    let step = if delta_pct >= 0 {
        format!("{}%+", delta_pct.unsigned_abs())
    } else {
        format!("{}%-", delta_pct.unsigned_abs())
    };
    let _ = Command::new("wpctl")
        .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = Command::new("wpctl")
        .args(["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", &step])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let (vol, muted) = read_wpctl_volume().unwrap_or((0.50, false));
    ((vol * 100.0).round().clamp(0.0, 100.0) as u8, muted)
}

pub fn toggle_mute_and_read() -> (u8, bool) {
    let _ = Command::new("wpctl")
        .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let (vol, muted) = read_wpctl_volume().unwrap_or((0.50, false));
    ((vol * 100.0).round().clamp(0.0, 100.0) as u8, muted)
}

pub fn step_brightness(delta_pct: i32) -> u8 {
    let (name, max_b, cur_pct) = read_backlight_sysfs();
    let next = (cur_pct + delta_pct as f64 / 100.0).clamp(0.05, 1.0);
    let pct_u8 = (next * 100.0).round().clamp(5.0, 100.0) as u8;
    if let (Some(dev), true) = (name.as_deref(), max_b > 0) {
        let raw = ((next * max_b as f64).round() as u64).max(1);
        let sys_path = Path::new("/sys/class/backlight").join(dev).join("brightness");
        if fs::write(&sys_path, raw.to_string()).is_err() {
            let raw_s = raw.to_string();
            let _ = Command::new("brightnessctl")
                .args(["-d", dev, "set", &raw_s])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    } else {
        let arg = if delta_pct >= 0 {
            format!("+{}%", delta_pct.unsigned_abs())
        } else {
            format!("{}%-", delta_pct.unsigned_abs())
        };
        let _ = Command::new("brightnessctl")
            .args(["set", &arg])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let (_, _, updated) = read_backlight_sysfs();
    if max_b > 0 {
        (updated * 100.0).round().clamp(5.0, 100.0) as u8
    } else {
        pct_u8
    }
}

pub fn apply_brightness(pct: f64, device: Option<&str>, max_val: u64) {
    let clamped = pct.clamp(0.05, 1.0);
    let pct_u8 = (clamped * 100.0).round() as u8;
    crate::ipc::send(
        crate::ipc::SOCK_DOCK,
        &format!("osd:brightness:{pct_u8}:0:0"),
    );
    if let (Some(name), true) = (device, max_val > 0) {
        let raw = ((clamped * max_val as f64).round() as u64).max(1);
        let sys_path = Path::new("/sys/class/backlight").join(name).join("brightness");
        if fs::write(&sys_path, raw.to_string()).is_ok() {
            return;
        }
        let raw_s = raw.to_string();
        spawn_detached("brightnessctl", &["-d", name, "set", &raw_s]);
        return;
    }
    let pct_str = format!("{pct_u8}%");
    spawn_detached("brightnessctl", &["set", &pct_str]);
}

pub fn run_power_shutdown() {
    spawn_detached("loginctl", &["poweroff"]);
}

pub fn run_power_reboot() {
    spawn_detached("loginctl", &["reboot"]);
}

pub fn run_power_suspend() {
    spawn_detached("loginctl", &["suspend"]);
}

pub fn run_power_logout() {
    if std::process::Command::new("eon-frame")
        .arg("--exit")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return;
    }
    if std::process::Command::new("labwc")
        .arg("--exit")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return;
    }
    if let Ok(sid) = std::env::var("XDG_SESSION_ID")
        && !sid.trim().is_empty()
    {
        spawn_detached("loginctl", &["terminate-session", sid.trim()]);
    }
}

pub fn run_power_lock() {
    for cand in [
        "/workspace/scripts/eon-lock-screen",
        "/usr/libexec/eon-lock-screen",
    ] {
        if Path::new(cand).is_file() {
            spawn_detached(cand, &[]);
            return;
        }
    }
    spawn_detached("loginctl", &["lock-session"]);
}

pub fn set_muted(muted: bool) {
    spawn_detached("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", if muted { "1" } else { "0" }]);
}

pub fn set_power_profile(profile: &str) {
    spawn_detached("powerprofilesctl", &["set", profile]);
}

pub fn read_system_summary() -> (String, String, String, String, String) {
    let user = std::env::var("USER").unwrap_or_else(|_| "eon".to_string());
    let host = fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "eon-os".to_string());
    let alpine = fs::read_to_string("/etc/alpine-release")
        .map(|s| format!("Alpine Linux {}", s.trim()))
        .unwrap_or_else(|_| "Alpine Linux".to_string());
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "Linux".to_string());
    let tz = std::env::var("TZ").unwrap_or_else(|_| "UTC".to_string());
    (user, host, alpine, kernel, tz)
}

fn format_local(fmt: &str, fallback: &str) -> String {
    glib::DateTime::now_local()
        .and_then(|dt| dt.format(fmt))
        .map(|s| s.to_string())
        .unwrap_or_else(|_| fallback.to_string())
}

fn read_layout_label() -> String {
    if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR")
        && let Ok(text) = fs::read_to_string(Path::new(&rt).join("eon-layout.state"))
    {
        let clean = text.trim();
        if !clean.is_empty() {
            return clean.to_string();
        }
    }
    let raw = std::env::var("XKB_DEFAULT_LAYOUT").unwrap_or_else(|_| "us".to_string());
    let first = raw.split(',').next().unwrap_or("us").trim();
    match first.to_ascii_lowercase().as_str() {
        "us" | "gb" | "en" => "En".to_string(),
        "ua" => "Uk".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(c) => {
                    format!("{}{}", c.to_ascii_uppercase(), chars.take(1).collect::<String>())
                }
                None => "En".to_string(),
            }
        }
    }
}

fn read_wpctl_volume() -> Option<(f64, bool)> {
    let out = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    let muted = txt.contains("[MUTED]");
    let idx = txt.find("Volume:")?;
    let rest = txt[idx + "Volume:".len()..].trim();
    let val = rest.split_whitespace().next()?.parse::<f64>().ok()?;
    Some((val.clamp(0.0, 1.0), muted))
}

fn read_battery_sysfs() -> (Option<u8>, bool) {
    let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
        return (None, false);
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let is_bat = fs::read_to_string(p.join("type"))
            .map(|s| s.trim() == "Battery")
            .unwrap_or(false);
        if !is_bat {
            continue;
        }
        let pct = fs::read_to_string(p.join("capacity"))
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .map(|v| v.min(100));
        let charging = fs::read_to_string(p.join("status"))
            .map(|s| matches!(s.trim(), "Charging" | "Full"))
            .unwrap_or(false);
        if pct.is_some() {
            return (pct, charging);
        }
    }
    (None, false)
}

fn read_backlight_sysfs() -> (Option<String>, u64, f64) {
    let Ok(entries) = fs::read_dir("/sys/class/backlight") else {
        return (None, 0, 0.75);
    };
    let mut best: Option<(String, u64, f64)> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        let max_b = fs::read_to_string(p.join("max_brightness"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        if max_b == 0 {
            continue;
        }
        let cur_b = fs::read_to_string(p.join("brightness"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(max_b);
        let pct = (cur_b as f64 / max_b as f64).clamp(0.05, 1.0);
        let name = entry.file_name().to_string_lossy().into_owned();
        if best.is_none() || best.as_ref().is_some_and(|b| max_b > b.1) {
            best = Some((name, max_b, pct));
        }
    }
    match best {
        Some((n, m, p)) => (Some(n), m, p),
        None => (None, 0, 0.75),
    }
}

fn has_wireless_iface() -> bool {
    fs::read_dir("/sys/class/net")
        .map(|d| d.flatten().any(|e| e.path().join("wireless").is_dir()))
        .unwrap_or(false)
}

fn parse_wireless_bars(proc_wireless: &str, active_ifaces: &[String]) -> Option<u8> {
    for line in proc_wireless.lines().skip(2) {
        let Some((iface_part, stats_part)) = line.split_once(':') else {
            continue;
        };
        let iface = iface_part.trim();
        if !active_ifaces.is_empty() && !active_ifaces.iter().any(|a| a == iface) {
            continue;
        }
        let mut cols = stats_part.split_whitespace();
        let _status = cols.next();
        if let Some(link_col) = cols.next()
            && let Ok(q) = link_col.trim_end_matches('.').parse::<f32>()
        {
            let bars = if q >= 55.0 {
                4
            } else if q >= 40.0 {
                3
            } else if q >= 22.0 {
                2
            } else {
                1
            };
            return Some(bars);
        }
    }
    None
}

fn read_network_status() -> NetKind {
    let Ok(entries) = fs::read_dir("/sys/class/net") else {
        return NetKind::Offline;
    };
    let mut up_wifi = Vec::new();
    let mut has_wired_up = false;

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "lo" {
            continue;
        }
        let is_up = fs::read_to_string(entry.path().join("operstate"))
            .map(|s| s.trim() == "up")
            .unwrap_or(false);
        if !is_up {
            continue;
        }
        if entry.path().join("wireless").is_dir() || name.starts_with("wl") {
            up_wifi.push(name);
        } else {
            has_wired_up = true;
        }
    }

    if !up_wifi.is_empty() {
        let bars = fs::read_to_string("/proc/net/wireless")
            .ok()
            .and_then(|txt| parse_wireless_bars(&txt, &up_wifi))
            .unwrap_or(4);
        NetKind::Wifi(bars)
    } else if has_wired_up {
        NetKind::Ethernet
    } else {
        NetKind::Offline
    }
}

fn read_rfkill_enabled(kind: &str) -> Option<bool> {
    let entries = fs::read_dir("/sys/class/rfkill").ok()?;
    let mut found = false;
    let mut any_unblocked = false;
    for entry in entries.flatten() {
        let p = entry.path();
        if let Ok(t) = fs::read_to_string(p.join("type"))
            && t.trim() == kind
        {
            found = true;
            let soft = fs::read_to_string(p.join("soft"))
                .map(|s| s.trim() == "0")
                .unwrap_or(true);
            let hard = fs::read_to_string(p.join("hard"))
                .map(|s| s.trim() == "0")
                .unwrap_or(true);
            if soft && hard {
                any_unblocked = true;
            }
        }
    }
    found.then_some(any_unblocked)
}

fn read_bluetooth_status() -> (bool, bool) {
    let enabled = read_rfkill_enabled("bluetooth").unwrap_or_else(|| {
        fs::read_dir("/sys/class/bluetooth")
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
    });
    let connected = fs::read_dir("/sys/class/bluetooth")
        .map(|d| {
            d.flatten()
                .any(|e| e.file_name().to_string_lossy().contains(':'))
        })
        .unwrap_or(false);
    (enabled, connected)
}

fn read_v4l2_active() -> bool {
    let Ok(procs) = fs::read_dir("/proc") else {
        return false;
    };
    for p in procs.flatten() {
        if !p.file_name().to_string_lossy().chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(fds) = fs::read_dir(p.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            if let Ok(target) = fs::read_link(fd.path())
                && target.to_string_lossy().starts_with("/dev/video")
            {
                return true;
            }
        }
    }
    false
}

fn read_alsa_capture_running() -> bool {
    let Ok(cards) = fs::read_dir(Path::new("/proc/asound")) else {
        return false;
    };
    for card in cards.flatten() {
        if !card.file_name().to_string_lossy().starts_with("card") {
            continue;
        }
        let Ok(pcms) = fs::read_dir(card.path()) else {
            continue;
        };
        for pcm in pcms.flatten() {
            let name = pcm.file_name().to_string_lossy().into_owned();
            if !name.starts_with("pcm") || !name.ends_with('c') {
                continue;
            }
            if let Ok(subs) = fs::read_dir(pcm.path()) {
                for sub in subs.flatten() {
                    if let Ok(status) = fs::read_to_string(sub.path().join("status"))
                        && status.contains("state: RUNNING")
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}
