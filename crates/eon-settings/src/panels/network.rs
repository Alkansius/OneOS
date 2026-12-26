use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropDown, Image, Label, Orientation, PasswordEntry, StringList,
    Switch,
};

use crate::i18n::tr;
use super::{
    make_card, make_group_title, make_page_container, make_row_with_widget, run_cmd,
    run_cmd_status,
};

#[derive(Clone, Debug)]
struct WifiNetwork {
    ssid: String,
    signal: u8,
    security: String,
    in_use: bool,
}

fn wifi_signal_icon(signal: u8) -> &'static str {
    if signal >= 75 {
        "network-wireless-signal-excellent-symbolic"
    } else if signal >= 50 {
        "network-wireless-signal-good-symbolic"
    } else if signal >= 25 {
        "network-wireless-signal-ok-symbolic"
    } else {
        "network-wireless-signal-weak-symbolic"
    }
}

fn scan_wifi(rescan: bool) -> Vec<WifiNetwork> {
    let args = if rescan {
        vec![
            "-t",
            "-f",
            "IN-USE,SSID,SIGNAL,SECURITY",
            "dev",
            "wifi",
            "list",
            "--rescan",
            "yes",
        ]
    } else {
        vec!["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "dev", "wifi", "list"]
    };
    let Some(raw) = run_cmd("nmcli", &args) else {
        return Vec::new();
    };
    let mut best: HashMap<String, WifiNetwork> = HashMap::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() < 4 {
            continue;
        }
        let in_use = parts[0].trim() == "*";
        let ssid = parts[1].trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        let signal = parts[2].trim().parse::<u8>().unwrap_or(0);
        let security = parts[3..].join(":").trim().to_string();
        let entry = best.entry(ssid.clone()).or_insert_with(|| WifiNetwork {
            ssid,
            signal,
            security: security.clone(),
            in_use,
        });
        if in_use {
            entry.in_use = true;
        }
        if signal > entry.signal {
            entry.signal = signal;
            entry.security = security;
        }
    }
    let mut list: Vec<WifiNetwork> = best.into_values().collect();
    list.sort_by(|a, b| {
        b.in_use
            .cmp(&a.in_use)
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    list
}

fn saved_wifi_ssids() -> Vec<String> {
    run_cmd("nmcli", &["-t", "-f", "NAME,TYPE", "con", "show"])
        .map(|raw| {
            raw.lines()
                .filter_map(|l| {
                    let (name, kind) = l.split_once(':')?;
                    if kind.trim() == "802-11-wireless" {
                        Some(name.trim().to_string())
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn active_connections_summary() -> Vec<(String, String, String)> {
    let Some(raw) = run_cmd("nmcli", &["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "dev"]) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in raw.lines() {
        let p: Vec<&str> = line.split(':').collect();
        if p.len() < 4 {
            continue;
        }
        let dev = p[0].trim();
        let kind = p[1].trim();
        let state = p[2].trim();
        let conn = p[3].trim();
        if kind == "loopback" || kind == "bridge" || kind == "tun" {
            continue;
        }
        let ip = run_cmd("nmcli", &["-t", "-f", "IP4.ADDRESS", "dev", "show", dev])
            .and_then(|s| s.lines().next().and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| state.to_string());
        out.push((
            format!("{dev} ({kind})"),
            if conn.is_empty() { state.to_string() } else { conn.to_string() },
            ip,
        ));
    }
    out
}

pub fn build_network_panel() -> GtkBox {
    let page = make_page_container();

    // 1. Active Interfaces / Ethernet summary
    page.append(&make_group_title("Network Interfaces"));
    let devs = active_connections_summary();
    if devs.is_empty() {
        let lbl = Label::new(Some(tr("NetworkManager unavailable in preview container")));
        lbl.add_css_class("eon-row-sub");
        page.append(&make_card(vec![make_row_with_widget("Status", None, &lbl)]));
    } else {
        let rows: Vec<GtkBox> = devs
            .into_iter()
            .map(|(title, sub, ip)| {
                let pill = Label::new(Some(&ip));
                pill.add_css_class(if ip.contains('.') {
                    "eon-pill-accent"
                } else {
                    "eon-pill-muted"
                });
                make_row_with_widget(&title, Some(&sub), &pill)
            })
            .collect();
        page.append(&make_card(rows));
    }

    // 2. Wi-Fi Controls + Live Scan + Built-in Inline Password Prompt
    let wifi_hdr = GtkBox::new(Orientation::Horizontal, 10);
    let wifi_title = make_group_title("Wi-Fi Networks");
    wifi_title.set_hexpand(true);

    let rescan_btn = Button::with_label(tr("Rescan"));
    rescan_btn.add_css_class("eon-btn");
    rescan_btn.set_valign(Align::End);

    let radio_enabled = run_cmd("nmcli", &["radio", "wifi"])
        .map(|s| s.trim() == "enabled")
        .unwrap_or(true);
    let wifi_sw = Switch::new();
    wifi_sw.set_active(radio_enabled);
    wifi_sw.set_valign(Align::Center);

    wifi_hdr.append(&wifi_title);
    wifi_hdr.append(&rescan_btn);
    wifi_hdr.append(&wifi_sw);
    page.append(&wifi_hdr);

    let status_lbl = Label::new(None);
    status_lbl.set_halign(Align::Start);
    status_lbl.set_margin_bottom(4);
    page.append(&status_lbl);

    let list_card = GtkBox::new(Orientation::Vertical, 0);
    list_card.add_css_class("eon-card");
    page.append(&list_card);

    let populate_wifi: Rc<RefCell<Option<Box<dyn Fn(bool)>>>> = Rc::new(RefCell::new(None));
    let populate_ref = Rc::clone(&populate_wifi);

    let do_populate = {
        let list_card = list_card.clone();
        let status_lbl = status_lbl.clone();
        let populate_ref = Rc::clone(&populate_ref);

        move |rescan: bool| {
            status_lbl.remove_css_class("eon-status-err");
            status_lbl.add_css_class("eon-status-ok");
            status_lbl.set_text(if rescan {
                "Scanning for nearby Wi-Fi networks…"
            } else {
                "Loading Wi-Fi networks…"
            });

            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let nets = scan_wifi(rescan);
                let saved = saved_wifi_ssids();
                let _ = tx.send((nets, saved));
            });

            let list_card = list_card.clone();
            let status_lbl = status_lbl.clone();
            let populate_ref = Rc::clone(&populate_ref);

            glib::timeout_add_local(Duration::from_millis(80), move || match rx.try_recv() {
                Ok((nets, saved)) => {
                    while let Some(c) = list_card.first_child() {
                        list_card.remove(&c);
                    }
                    status_lbl.set_text("");

                    if nets.is_empty() {
                        let empty = Label::new(Some("No Wi-Fi networks detected"));
                        empty.add_css_class("eon-row-sub");
                        list_card.append(&make_row_with_widget(
                            "Wi-Fi",
                            Some("Ensure your wireless adapter is enabled and in range"),
                            &empty,
                        ));
                        return glib::ControlFlow::Break;
                    }

                    for (idx, net) in nets.into_iter().enumerate() {
                        if idx > 0 {
                            let sep = GtkBox::new(Orientation::Horizontal, 0);
                            sep.add_css_class("eon-row-sep");
                            list_card.append(&sep);
                        }

                        let item_wrap = GtkBox::new(Orientation::Vertical, 0);

                        let row = GtkBox::new(Orientation::Horizontal, 12);
                        row.add_css_class("eon-row");
                        row.set_valign(Align::Center);

                        let sig_icon = Image::from_icon_name(wifi_signal_icon(net.signal));
                        sig_icon.set_pixel_size(18);
                        row.append(&sig_icon);

                        let info = GtkBox::new(Orientation::Vertical, 2);
                        info.set_hexpand(true);
                        let ssid_lbl = Label::new(Some(&net.ssid));
                        ssid_lbl.add_css_class("eon-row-title");
                        ssid_lbl.set_halign(Align::Start);

                        let is_secured = !net.security.is_empty() && net.security != "--";
                        let is_saved = saved.iter().any(|s| s == &net.ssid);
                        let sub_text = format!(
                            "{} · {}%{}",
                            if is_secured { &net.security } else { "Open" },
                            net.signal,
                            if is_saved { " · Saved" } else { "" }
                        );
                        let sub_lbl = Label::new(Some(&sub_text));
                        sub_lbl.add_css_class("eon-row-sub");
                        sub_lbl.set_halign(Align::Start);
                        info.append(&ssid_lbl);
                        info.append(&sub_lbl);
                        row.append(&info);

                        // Inline password prompt box (hidden until user clicks Connect on a secured network)
                        let pw_box = GtkBox::new(Orientation::Vertical, 8);
                        pw_box.add_css_class("eon-wifi-pw-box");
                        pw_box.set_visible(false);

                        let pw_lbl = Label::new(Some(&format!("Enter Wi-Fi password for \"{}\":", net.ssid)));
                        pw_lbl.add_css_class("eon-row-title");
                        pw_lbl.set_halign(Align::Start);

                        let pw_entry = PasswordEntry::builder()
                            .placeholder_text("Wi-Fi password")
                            .show_peek_icon(true)
                            .hexpand(true)
                            .build();

                        let pw_actions = GtkBox::new(Orientation::Horizontal, 8);
                        pw_actions.set_halign(Align::End);
                        let cancel_btn = Button::with_label("Cancel");
                        cancel_btn.add_css_class("eon-btn");
                        let join_btn = Button::with_label("Connect");
                        join_btn.add_css_class("eon-btn-primary");
                        pw_actions.append(&cancel_btn);
                        pw_actions.append(&join_btn);

                        pw_box.append(&pw_lbl);
                        pw_box.append(&pw_entry);
                        pw_box.append(&pw_actions);

                        {
                            let pw_c = pw_box.clone();
                            cancel_btn.connect_clicked(move |_| pw_c.set_visible(false));
                        }

                        // Async join closure
                        let run_join = {
                            let ssid = net.ssid.clone();
                            let pw_entry = pw_entry.clone();
                            let pw_box = pw_box.clone();
                            let status_lbl = status_lbl.clone();
                            let pop = Rc::clone(&populate_ref);
                            Rc::new(move |use_password: bool| {
                                let pw = if use_password {
                                    Some(pw_entry.text().to_string())
                                } else {
                                    None
                                };
                                status_lbl.remove_css_class("eon-status-err");
                                status_lbl.add_css_class("eon-status-ok");
                                status_lbl.set_text(&format!("Connecting to {ssid}…"));
                                pw_box.set_visible(false);

                                let (ctx, crx) = mpsc::channel();
                                let ssid_bg = ssid.clone();
                                thread::spawn(move || {
                                    let res = if let Some(ref p) = pw {
                                        if p.is_empty() {
                                            Err("Password cannot be empty".to_string())
                                        } else {
                                            // Delete stale profile first if needed so new password applies cleanly
                                            let _ = run_cmd("nmcli", &["con", "delete", "id", &ssid_bg]);
                                            run_cmd_status(
                                                "nmcli",
                                                &["dev", "wifi", "connect", &ssid_bg, "password", p],
                                            )
                                        }
                                    } else {
                                        run_cmd_status("nmcli", &["dev", "wifi", "connect", &ssid_bg])
                                    };
                                    let _ = ctx.send(res);
                                });

                                let st = status_lbl.clone();
                                let pop_c = Rc::clone(&pop);
                                let ssid_done = ssid.clone();
                                let pw_box_err = pw_box.clone();
                                glib::timeout_add_local(Duration::from_millis(100), move || {
                                    match crx.try_recv() {
                                        Ok(Ok(_)) => {
                                            st.remove_css_class("eon-status-err");
                                            st.add_css_class("eon-status-ok");
                                            st.set_text(&format!("Connected to {ssid_done}."));
                                            if let Some(f) = pop_c.borrow().as_ref() {
                                                f(false);
                                            }
                                            glib::ControlFlow::Break
                                        }
                                        Ok(Err(e)) => {
                                            st.remove_css_class("eon-status-ok");
                                            st.add_css_class("eon-status-err");
                                            st.set_text(&format!("Connection failed: {e}"));
                                            if use_password {
                                                pw_box_err.set_visible(true);
                                            }
                                            glib::ControlFlow::Break
                                        }
                                        Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                                        Err(mpsc::TryRecvError::Disconnected) => {
                                            glib::ControlFlow::Break
                                        }
                                    }
                                });
                            })
                        };

                        {
                            let rj = Rc::clone(&run_join);
                            join_btn.connect_clicked(move |_| rj(true));
                        }
                        {
                            let rj = Rc::clone(&run_join);
                            pw_entry.connect_activate(move |_| rj(true));
                        }

                        if net.in_use {
                            let pill = Label::new(Some("Connected"));
                            pill.add_css_class("eon-pill-accent");
                            row.append(&pill);

                            let disc_btn = Button::with_label("Disconnect");
                            disc_btn.add_css_class("eon-btn");
                            let ssid_d = net.ssid.clone();
                            let pop_d = Rc::clone(&populate_ref);
                            disc_btn.connect_clicked(move |_| {
                                let _ = run_cmd("nmcli", &["con", "down", "id", &ssid_d]);
                                if let Some(f) = pop_d.borrow().as_ref() {
                                    f(false);
                                }
                            });
                            row.append(&disc_btn);
                        } else {
                            let conn_btn = Button::with_label("Connect");
                            conn_btn.add_css_class("eon-btn-primary");
                            let pw_toggle = pw_box.clone();
                            let pw_focus = pw_entry.clone();
                            let rj = Rc::clone(&run_join);
                            conn_btn.connect_clicked(move |_| {
                                if is_secured && !is_saved {
                                    let vis = !pw_toggle.is_visible();
                                    pw_toggle.set_visible(vis);
                                    if vis {
                                        pw_focus.grab_focus();
                                    }
                                } else {
                                    rj(false);
                                }
                            });
                            row.append(&conn_btn);
                        }

                        if is_saved {
                            let forget_btn = Button::with_label("Forget");
                            forget_btn.add_css_class("eon-btn-danger");
                            let ssid_f = net.ssid.clone();
                            let pop_f = Rc::clone(&populate_ref);
                            forget_btn.connect_clicked(move |_| {
                                let _ = run_cmd("nmcli", &["con", "delete", "id", &ssid_f]);
                                if let Some(f) = pop_f.borrow().as_ref() {
                                    f(false);
                                }
                            });
                            row.append(&forget_btn);
                        }

                        item_wrap.append(&row);
                        item_wrap.append(&pw_box);
                        list_card.append(&item_wrap);
                    }
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            });
        }
    };

    *populate_wifi.borrow_mut() = Some(Box::new(do_populate));

    {
        let pop = Rc::clone(&populate_wifi);
        rescan_btn.connect_clicked(move |_| {
            if let Some(f) = pop.borrow().as_ref() {
                f(true);
            }
        });
    }
    {
        let pop = Rc::clone(&populate_wifi);
        wifi_sw.connect_state_set(move |_, active| {
            let _ = run_cmd("nmcli", &["radio", "wifi", if active { "on" } else { "off" }]);
            if active && let Some(f) = pop.borrow().as_ref() {
                f(true);
            }
            glib::Propagation::Proceed
        });
    }

    if let Some(f) = populate_wifi.borrow().as_ref() {
        f(false);
    }

    page
}

#[derive(Clone)]
struct BtDevice {
    mac: String,
    name: String,
    connected: bool,
    paired: bool,
    icon_name: &'static str,
    kind_label: &'static str,
    battery_pct: Option<u8>,
    is_audio: bool,
}

fn bt_kind_and_icon(bt_icon: &str) -> (&'static str, &'static str) {
    let low = bt_icon.trim().to_ascii_lowercase();
    if low.contains("mouse") {
        ("Mouse", "input-mouse-symbolic")
    } else if low.contains("keyboard") {
        ("Keyboard", "input-keyboard-symbolic")
    } else if low.contains("headset") {
        ("Headset", "audio-headset-symbolic")
    } else if low.contains("headphone") {
        ("Headphones", "audio-headphones-symbolic")
    } else if low.starts_with("audio-") || low.contains("speaker") {
        ("Audio", "audio-speakers-symbolic")
    } else if low.contains("phone") {
        ("Phone", "phone-symbolic")
    } else {
        ("Device", "bluetooth-active-symbolic")
    }
}

fn parse_bt_battery(info: &str) -> Option<u8> {
    for line in info.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Battery Percentage:")
            && let (Some(open), Some(close)) = (rest.find('('), rest.find(')'))
            && open < close
            && let Ok(pct) = rest[open + 1..close].trim().parse::<u8>()
        {
            return Some(pct.min(100));
        }
    }
    None
}

fn list_bt_devices() -> Vec<BtDevice> {
    let Some(raw) = run_cmd("bluetoothctl", &["devices"]) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in raw.lines() {
        let Some(rest) = line.strip_prefix("Device ") else {
            continue;
        };
        let mut parts = rest.splitn(2, ' ');
        let Some(mac) = parts.next() else {
            continue;
        };
        let name = parts.next().unwrap_or(mac).trim().to_string();
        let info = run_cmd("bluetoothctl", &["info", mac]).unwrap_or_default();
        let connected = info.contains("Connected: yes");
        let paired = info.contains("Paired: yes");
        let raw_icon = info
            .lines()
            .find_map(|l| l.trim().strip_prefix("Icon:").map(|s| s.trim()))
            .unwrap_or("");
        let (kind_label, icon_name) = bt_kind_and_icon(raw_icon);
        let battery_pct = parse_bt_battery(&info);
        let info_low = info.to_ascii_lowercase();
        let is_audio = raw_icon.to_ascii_lowercase().starts_with("audio-")
            || info_low.contains("audio sink")
            || info_low.contains("handsfree")
            || info_low.contains("headset")
            || info_low.contains("0000110b")
            || info_low.contains("0000111e");
        out.push(BtDevice {
            mac: mac.to_string(),
            name,
            connected,
            paired,
            icon_name,
            kind_label,
            battery_pct,
            is_audio,
        });
    }
    out.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.paired.cmp(&a.paired))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    out
}

fn friendly_bt_profile_label(profile: &str) -> String {
    if profile == "off" {
        return tr("Off").to_string();
    }
    if let Some(rest) = profile.strip_prefix("a2dp-sink") {
        let codec = rest.trim_start_matches(['-', '_']);
        if codec.is_empty() {
            return tr("High-Fidelity Audio (A2DP)").to_string();
        }
        return format!(
            "{} [{}]",
            tr("High-Fidelity Audio (A2DP)"),
            codec.replace('_', "-").to_ascii_uppercase()
        );
    }
    if let Some(rest) = profile.strip_prefix("headset-head-unit") {
        let codec = rest.trim_start_matches(['-', '_']);
        if codec.is_empty() {
            return tr("Headset + Mic (HFP)").to_string();
        }
        return format!(
            "{} [{}]",
            tr("Headset + Mic (HFP)"),
            codec.replace('_', "-").to_ascii_uppercase()
        );
    }
    profile.to_string()
}

fn list_bt_card_profiles(mac: &str) -> Option<(String, Vec<(String, String)>, usize)> {
    let target_card = format!("bluez_card.{}", mac.replace(':', "_"));
    let raw = run_cmd("pactl", &["list", "cards"])?;
    let mut in_card = false;
    let mut in_profiles = false;
    let mut active_profile = String::new();
    let mut profiles: Vec<(String, String)> = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix("Name:") {
            let n = name.trim();
            if in_card && n != target_card {
                break;
            }
            in_card = n == target_card;
            in_profiles = false;
            continue;
        }
        if !in_card {
            continue;
        }
        if trimmed == "Profiles:" {
            in_profiles = true;
            continue;
        }
        if let Some(act) = trimmed.strip_prefix("Active Profile:") {
            in_profiles = false;
            active_profile = act.trim().to_string();
            continue;
        }
        if in_profiles {
            if !line.starts_with("\t\t") && !line.starts_with("        ") {
                in_profiles = false;
                continue;
            }
            if let Some((pname, _desc)) = trimmed.split_once(": ") {
                let p = pname.trim();
                if !p.is_empty() {
                    profiles.push((p.to_string(), friendly_bt_profile_label(p)));
                }
            }
        }
    }

    if !in_card || profiles.is_empty() {
        return None;
    }
    let active_idx = profiles
        .iter()
        .position(|(id, _)| id == &active_profile)
        .unwrap_or(0);
    Some((target_card, profiles, active_idx))
}

fn run_bt_action<F>(
    btn: &Button,
    status_lbl: &Label,
    busy_text: String,
    refresh: &Rc<RefCell<Option<Box<dyn Fn()>>>>,
    work: F,
) where
    F: FnOnce() -> Result<String, String> + Send + 'static,
{
    btn.set_sensitive(false);
    btn.set_label(tr("Working…"));
    status_lbl.remove_css_class("eon-status-ok");
    status_lbl.remove_css_class("eon-status-err");
    status_lbl.set_text(&busy_text);

    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(work());
    });

    let st_c = status_lbl.clone();
    let rr_c = Rc::clone(refresh);
    glib::timeout_add_local(Duration::from_millis(120), move || match rx.try_recv() {
        Ok(res) => {
            match res {
                Ok(msg) => {
                    st_c.remove_css_class("eon-status-err");
                    st_c.add_css_class("eon-status-ok");
                    st_c.set_text(&msg);
                }
                Err(err) => {
                    st_c.remove_css_class("eon-status-ok");
                    st_c.add_css_class("eon-status-err");
                    st_c.set_text(&err);
                }
            }
            if let Some(f) = rr_c.borrow().as_ref() {
                f();
            }
            glib::ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
        Err(mpsc::TryRecvError::Disconnected) => {
            if let Some(f) = rr_c.borrow().as_ref() {
                f();
            }
            glib::ControlFlow::Break
        }
    });
}

pub fn build_bluetooth_panel() -> GtkBox {
    let page = make_page_container();

    let hdr = GtkBox::new(Orientation::Horizontal, 10);
    let title = make_group_title("Bluetooth");
    title.set_hexpand(true);

    let scan_btn = Button::with_label(tr("Scan (6s)"));
    scan_btn.add_css_class("eon-btn");
    scan_btn.set_valign(Align::End);

    let powered = run_cmd("bluetoothctl", &["show"])
        .map(|s| s.contains("Powered: yes"))
        .unwrap_or(false);
    let bt_sw = Switch::new();
    bt_sw.set_active(powered);
    bt_sw.set_valign(Align::Center);

    hdr.append(&title);
    hdr.append(&scan_btn);
    hdr.append(&bt_sw);
    page.append(&hdr);

    let list_card = GtkBox::new(Orientation::Vertical, 0);
    list_card.add_css_class("eon-card");
    page.append(&list_card);

    let status_lbl = Label::new(None);
    status_lbl.set_halign(Align::Start);
    status_lbl.set_wrap(true);
    status_lbl.set_margin_top(4);
    status_lbl.add_css_class("eon-row-sub");
    page.append(&status_lbl);

    let refresh_bt: Rc<RefCell<Option<Box<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let refresh_ref = Rc::clone(&refresh_bt);

    let build_list = {
        let list_card = list_card.clone();
        let status_lbl = status_lbl.clone();
        let refresh_ref = Rc::clone(&refresh_ref);
        move || {
            while let Some(c) = list_card.first_child() {
                list_card.remove(&c);
            }
            let devs = list_bt_devices();
            if devs.is_empty() {
                let lbl = Label::new(Some(tr("Devices")));
                lbl.add_css_class("eon-row-sub");
                list_card.append(&make_row_with_widget(
                    "No paired or nearby Bluetooth devices",
                    Some("Put your mouse, headphones, or headset in pairing mode and click Scan"),
                    &lbl,
                ));
                return;
            }
            for (idx, dev) in devs.into_iter().enumerate() {
                if idx > 0 {
                    let sep = GtkBox::new(Orientation::Horizontal, 0);
                    sep.add_css_class("eon-row-sep");
                    list_card.append(&sep);
                }

                let row_wrap = GtkBox::new(Orientation::Vertical, 8);

                let actions = GtkBox::new(Orientation::Horizontal, 8);
                actions.set_valign(Align::Center);
                let btn = Button::with_label(if dev.connected {
                    tr("Disconnect")
                } else if dev.paired {
                    tr("Connect")
                } else {
                    tr("Pair & Connect")
                });
                btn.add_css_class(if dev.connected {
                    "eon-btn"
                } else {
                    "eon-btn-primary"
                });
                let mac = dev.mac.clone();
                let dev_name = dev.name.clone();
                let conn = dev.connected;
                let paired = dev.paired;
                let rr = Rc::clone(&refresh_ref);
                let st_a = status_lbl.clone();
                btn.connect_clicked(move |b| {
                    let mac_w = mac.clone();
                    let name_w = dev_name.clone();
                    let busy = format!("{}…", name_w);
                    run_bt_action(b, &st_a, busy, &rr, move || {
                        if conn {
                            run_cmd_status("bluetoothctl", &["disconnect", &mac_w])?;
                            Ok(format!("{name_w}: {}", tr("Disconnect")))
                        } else {
                            if !paired {
                                let _ = run_cmd_status(
                                    "bluetoothctl",
                                    &[
                                        "--timeout",
                                        "18",
                                        "--agent",
                                        "NoInputNoOutput",
                                        "pair",
                                        &mac_w,
                                    ],
                                );
                                let _ = run_cmd_status("bluetoothctl", &["trust", &mac_w]);
                            }
                            run_cmd_status("bluetoothctl", &["--timeout", "15", "connect", &mac_w])?;
                            Ok(format!("{name_w}: {}", tr("Connected")))
                        }
                    });
                });
                actions.append(&btn);

                if dev.paired || dev.connected {
                    let forget_btn = Button::with_label(tr("Forget"));
                    forget_btn.add_css_class("eon-btn-danger");
                    let mac_f = dev.mac.clone();
                    let name_f = dev.name.clone();
                    let rr_f = Rc::clone(&refresh_ref);
                    let st_f = status_lbl.clone();
                    forget_btn.connect_clicked(move |b| {
                        let mac_w = mac_f.clone();
                        let name_w = name_f.clone();
                        let busy = format!("{}…", name_w);
                        run_bt_action(b, &st_f, busy, &rr_f, move || {
                            run_cmd_status("bluetoothctl", &["remove", &mac_w])?;
                            Ok(format!("{name_w}: {}", tr("Forget")))
                        });
                    });
                    actions.append(&forget_btn);
                }

                let state_str = if dev.connected {
                    tr("Connected")
                } else if dev.paired {
                    tr("Paired")
                } else {
                    tr("Available")
                };
                let sub = if let Some(pct) = dev.battery_pct {
                    format!("{} · {}% · {}", tr(dev.kind_label), pct, state_str)
                } else {
                    format!("{} · {} · {}", tr(dev.kind_label), dev.mac, state_str)
                };

                let row = GtkBox::new(Orientation::Horizontal, 12);
                row.add_css_class("eon-row");
                row.set_valign(Align::Center);

                let icon = Image::from_icon_name(dev.icon_name);
                icon.set_pixel_size(22);
                icon.set_valign(Align::Center);
                row.append(&icon);

                let text_col = GtkBox::new(Orientation::Vertical, 2);
                text_col.set_hexpand(true);
                text_col.set_valign(Align::Center);

                let t_lbl = Label::new(Some(&dev.name));
                t_lbl.add_css_class("eon-row-title");
                t_lbl.set_halign(Align::Start);
                t_lbl.set_wrap(true);
                text_col.append(&t_lbl);

                let s_lbl = Label::new(Some(&sub));
                s_lbl.add_css_class("eon-row-sub");
                s_lbl.set_halign(Align::Start);
                s_lbl.set_wrap(true);
                text_col.append(&s_lbl);

                row.append(&text_col);
                row.append(&actions);
                row_wrap.append(&row);

                if dev.connected
                    && dev.is_audio
                    && let Some((card_name, profiles, active_idx)) = list_bt_card_profiles(&dev.mac)
                {
                    let label_refs: Vec<&str> =
                        profiles.iter().map(|(_, lbl)| lbl.as_str()).collect();
                    let dd = DropDown::new(
                        Some(StringList::new(&label_refs)),
                        gtk4::Expression::NONE,
                    );
                    dd.set_selected(active_idx as u32);
                    let prof_ids: Vec<String> =
                        profiles.iter().map(|(id, _)| id.clone()).collect();
                    let card_c = card_name;
                    let st_p = status_lbl.clone();
                    dd.connect_selected_notify(move |d| {
                        if let Some(pid) = prof_ids.get(d.selected() as usize) {
                            match run_cmd_status("pactl", &["set-card-profile", &card_c, pid]) {
                                Ok(_) => {
                                    st_p.remove_css_class("eon-status-err");
                                    st_p.add_css_class("eon-status-ok");
                                    st_p.set_text(&friendly_bt_profile_label(pid));
                                }
                                Err(err) => {
                                    st_p.remove_css_class("eon-status-ok");
                                    st_p.add_css_class("eon-status-err");
                                    st_p.set_text(&err);
                                }
                            }
                        }
                    });
                    let prof_row = make_row_with_widget("Audio Profile", None, &dd);
                    prof_row.set_margin_start(34);
                    row_wrap.append(&prof_row);
                }

                list_card.append(&row_wrap);
            }
        }
    };

    *refresh_bt.borrow_mut() = Some(Box::new(build_list));

    {
        let rr = Rc::clone(&refresh_bt);
        bt_sw.connect_state_set(move |_, active| {
            let _ = run_cmd("bluetoothctl", &["power", if active { "on" } else { "off" }]);
            if let Some(f) = rr.borrow().as_ref() {
                f();
            }
            glib::Propagation::Proceed
        });
    }
    {
        let rr = Rc::clone(&refresh_bt);
        let st_s = status_lbl.clone();
        scan_btn.connect_clicked(move |b| {
            b.set_sensitive(false);
            b.set_label(tr("Scanning…"));
            st_s.remove_css_class("eon-status-ok");
            st_s.remove_css_class("eon-status-err");
            st_s.set_text(tr("Scanning…"));
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = run_cmd("bluetoothctl", &["--timeout", "6", "scan", "on"]);
                let _ = tx.send(());
            });
            let btn_c = b.clone();
            let rr_c = Rc::clone(&rr);
            let st_end = st_s.clone();
            glib::timeout_add_local(Duration::from_millis(150), move || {
                if rx.try_recv().is_ok() {
                    btn_c.set_sensitive(true);
                    btn_c.set_label(tr("Scan (6s)"));
                    st_end.set_text("");
                    if let Some(f) = rr_c.borrow().as_ref() {
                        f();
                    }
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        });
    }

    if let Some(f) = refresh_bt.borrow().as_ref() {
        f();
    }

    page
}
