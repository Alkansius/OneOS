//! My Phone panel — EON Connect synchronization for Sailfish OS smartphones.

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::gio::prelude::FileExt;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Entry, FileDialog, Image, Label, Orientation};
use serde::Deserialize;

use crate::i18n::tr;
use super::{make_card, make_group_title, make_page_container, make_row_with_widget, make_switch_row};

#[derive(Debug, Clone, Deserialize)]
struct DeviceView {
    device_id: String,
    device_name: String,
    platform: String,
    ip: String,
    tcp_port: u16,
    paired: bool,
    connected: bool,
    pending_pair: bool,
    pin: String,
    battery_pct: Option<u8>,
    charging: bool,
    network: Option<String>,
    sftp_url: Option<String>,
    allow_notifications: bool,
    allow_clipboard: bool,
    allow_media: bool,
    allow_sftp: bool,
    #[serde(default)]
    hotspot_enabled: bool,
    #[serde(default)]
    hotspot_ssid: Option<String>,
    #[serde(default)]
    bridge_ip: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct ConnectSnapshot {
    device_name: String,
    pubkey_short: String,
    tcp_port: u16,
    devices: Vec<DeviceView>,
}

fn read_connect_snapshot() -> Option<ConnectSnapshot> {
    let rt = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    let path = PathBuf::from(rt).join("eon-connect-state.json");
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn send_connect_ipc(cmd: &str) {
    eon_core::ipc::send(eon_core::ipc::SOCK_CONNECT, cmd);
}

pub fn build_myphone_panel() -> GtkBox {
    let page = make_page_container();

    // 1. This PC identity & LAN discovery card
    page.append(&make_group_title("My Phone — EON Connect (Sailfish OS)"));

    let snap_init = read_connect_snapshot();
    let pc_name = snap_init
        .as_ref()
        .map(|s| s.device_name.clone())
        .unwrap_or_else(|| "EON-DE".to_string());
    let pc_sub = snap_init
        .as_ref()
        .map(|s| format!("Protocol eon-connect/1  •  Port {}  •  Key {}", s.tcp_port, s.pubkey_short))
        .unwrap_or_else(|| "Waiting for eon-connect daemon...".to_string());

    let scan_btn = Button::with_label(tr("Scan Wi-Fi"));
    scan_btn.add_css_class("eon-btn-accent");
    let status_lbl = Label::new(None);
    status_lbl.add_css_class("eon-row-sub");
    status_lbl.set_halign(Align::Start);

    // Direct IP connect row (helpful when router isolates UDP broadcast)
    let ip_entry = Entry::builder()
        .placeholder_text(tr("Phone IP (e.g. 192.168.1.42)"))
        .width_chars(22)
        .build();
    ip_entry.add_css_class("eon-settings-search");
    let ip_btn = Button::with_label(tr("Connect"));
    ip_btn.add_css_class("eon-btn");
    let ip_box = GtkBox::new(Orientation::Horizontal, 8);
    ip_box.append(&ip_entry);
    ip_box.append(&ip_btn);

    let header_title_row = {
        let row = GtkBox::new(Orientation::Horizontal, 12);
        row.add_css_class("eon-row");
        row.set_valign(Align::Center);

        let sf_icon = Image::from_icon_name("eon-sailfish");
        sf_icon.set_pixel_size(38);
        sf_icon.set_valign(Align::Center);
        row.append(&sf_icon);

        let text = GtkBox::new(Orientation::Vertical, 2);
        text.set_hexpand(true);
        text.set_valign(Align::Center);
        let title_l = Label::new(Some(&pc_name));
        title_l.add_css_class("eon-row-title");
        title_l.set_halign(Align::Start);
        text.append(&title_l);
        let sub_l = Label::new(Some(&pc_sub));
        sub_l.add_css_class("eon-row-sub");
        sub_l.set_halign(Align::Start);
        sub_l.set_wrap(true);
        text.append(&sub_l);
        row.append(&text);
        row.append(&scan_btn);
        row
    };

    let header_card = make_card(vec![
        header_title_row,
        make_row_with_widget(
            "Connect by IP",
            Some("Direct encrypted connection if UDP discovery is blocked"),
            &ip_box,
        ),
    ]);
    page.append(&header_card);
    page.append(&status_lbl);

    // 2. Dynamic discovered & paired devices container
    page.append(&make_group_title("Sailfish OS Devices"));
    let devices_container = GtkBox::new(Orientation::Vertical, 10);
    page.append(&devices_container);

    let devices_ref = devices_container.clone();
    let status_ref = status_lbl.clone();
    let render_devices: Rc<dyn Fn()> = Rc::new(move || {
        while let Some(c) = devices_ref.first_child() {
            devices_ref.remove(&c);
        }
        let Some(snap) = read_connect_snapshot() else {
            let empty = Label::new(Some(
                "eon-connect daemon is not running yet. Restart the session to start it automatically.",
            ));
            empty.add_css_class("eon-row-sub");
            empty.set_halign(Align::Start);
            empty.set_wrap(true);
            devices_ref.append(&make_card(vec![make_row_with_widget(
                "Service offline",
                None,
                &empty,
            )]));
            return;
        };

        if snap.devices.is_empty() {
            let hint = Label::new(Some(tr("Open EON Connect on your Sailfish OS phone on the same Wi-Fi")));
            hint.add_css_class("eon-pill-muted");
            devices_ref.append(&make_card(vec![make_row_with_widget(
                "No devices found yet",
                Some("Scanning local Wi-Fi on UDP 17170 / TCP 17171"),
                &hint,
            )]));
            return;
        }

        for dev in snap.devices {
            let mut rows = Vec::new();

            let bat_str = match dev.battery_pct {
                Some(p) if dev.charging => format!("  •  Battery {p}% (charging)"),
                Some(p) => format!("  •  Battery {p}%"),
                None => String::new(),
            };
            let net_str = dev
                .network
                .as_deref()
                .map(|n| format!("  •  {n}"))
                .unwrap_or_default();
            let sub = format!(
                "{}  •  {}:{}{}{}",
                if dev.platform == "sailfish" {
                    "Sailfish OS"
                } else {
                    &dev.platform
                },
                dev.ip,
                dev.tcp_port,
                bat_str,
                net_str
            );

            let badge = if dev.pending_pair {
                let lbl = Label::new(Some(&format!("PIN {}", dev.pin)));
                lbl.add_css_class("eon-pill-accent");
                lbl
            } else if dev.connected {
                let lbl = Label::new(Some(tr("Connected")));
                lbl.add_css_class("eon-pill-accent");
                lbl
            } else if dev.paired {
                let lbl = Label::new(Some(tr("Paired (Offline)")));
                lbl.add_css_class("eon-pill-muted");
                lbl
            } else {
                let lbl = Label::new(Some(tr("Available")));
                lbl.add_css_class("eon-pill-muted");
                lbl
            };

            let dev_row = GtkBox::new(Orientation::Horizontal, 12);
            dev_row.add_css_class("eon-row");
            dev_row.set_valign(Align::Center);

            let dev_icon_name = if dev.platform == "sailfish" {
                "eon-sailfish"
            } else {
                "phone"
            };
            let dev_icon = Image::from_icon_name(dev_icon_name);
            dev_icon.set_pixel_size(36);
            dev_icon.set_valign(Align::Center);
            dev_row.append(&dev_icon);

            let dev_text = GtkBox::new(Orientation::Vertical, 2);
            dev_text.set_hexpand(true);
            dev_text.set_valign(Align::Center);
            let dev_title = Label::new(Some(&dev.device_name));
            dev_title.add_css_class("eon-row-title");
            dev_title.set_halign(Align::Start);
            dev_text.append(&dev_title);
            let dev_sub = Label::new(Some(&sub));
            dev_sub.add_css_class("eon-row-sub");
            dev_sub.set_halign(Align::Start);
            dev_sub.set_wrap(true);
            dev_text.append(&dev_sub);
            dev_row.append(&dev_text);
            dev_row.append(&badge);

            rows.push(dev_row);

            // Action row
            let actions = GtkBox::new(Orientation::Horizontal, 8);
            actions.set_halign(Align::End);

            if dev.pending_pair {
                let accept_btn = Button::with_label(&format!("Accept (PIN {})", dev.pin));
                accept_btn.add_css_class("eon-btn-accent");
                let id_a = dev.device_id.clone();
                accept_btn.connect_clicked(move |_| {
                    send_connect_ipc(&format!("accept:{id_a}"));
                });

                let reject_btn = Button::with_label(tr("Reject"));
                reject_btn.add_css_class("eon-btn");
                let id_r = dev.device_id.clone();
                reject_btn.connect_clicked(move |_| {
                    send_connect_ipc(&format!("reject:{id_r}"));
                });

                actions.append(&reject_btn);
                actions.append(&accept_btn);
                rows.push(make_row_with_widget(
                    "Pairing Request",
                    Some("Verify the 6-digit PIN matches your Sailfish OS phone"),
                    &actions,
                ));
            } else if !dev.paired {
                let pair_btn = Button::with_label(tr("Pair Device"));
                pair_btn.add_css_class("eon-btn-accent");
                let id_p = dev.device_id.clone();
                let st_p = status_ref.clone();
                pair_btn.connect_clicked(move |_| {
                    send_connect_ipc(&format!("pair:{id_p}"));
                    st_p.set_text("Pairing request sent — confirm the 6-digit PIN on your phone.");
                });
                actions.append(&pair_btn);
                rows.push(make_row_with_widget(
                    "Not paired",
                    Some("Encrypted X25519 + ChaCha20-Poly1305 session"),
                    &actions,
                ));
            } else {
                // Paired actions: Browse Files (Nautilus SFTP), Send File, Ping, Find Phone, Unpair
                let browse_btn = Button::with_label(tr("Browse Files"));
                browse_btn.add_css_class("eon-btn-accent");
                browse_btn.set_sensitive(dev.connected && dev.sftp_url.is_some());
                let id_m = dev.device_id.clone();
                browse_btn.connect_clicked(move |_| {
                    send_connect_ipc(&format!("mount:{id_m}"));
                });

                let send_btn = Button::with_label(tr("Send File…"));
                send_btn.add_css_class("eon-btn");
                send_btn.set_sensitive(dev.connected);
                let id_s = dev.device_id.clone();
                let st_s = status_ref.clone();
                send_btn.connect_clicked(move |btn| {
                    let dialog = FileDialog::builder().title("Send File to Phone").build();
                    let parent = btn.root().and_downcast::<gtk4::Window>();
                    let id_inner = id_s.clone();
                    let st_inner = st_s.clone();
                    dialog.open(parent.as_ref(), None::<&gtk4::gio::Cancellable>, move |res| {
                        if let Ok(file) = res
                            && let Some(path) = file.path()
                        {
                            send_connect_ipc(&format!("send:{id_inner}:{}", path.display()));
                            st_inner.set_text(&format!("Sending {}...", path.display()));
                        }
                    });
                });

                let ping_btn = Button::with_label(tr("Ping"));
                ping_btn.add_css_class("eon-btn");
                ping_btn.set_sensitive(dev.connected);
                let id_pg = dev.device_id.clone();
                ping_btn.connect_clicked(move |_| {
                    send_connect_ipc(&format!("ping:{id_pg}"));
                });

                let find_btn = Button::with_label(tr("Ring"));
                find_btn.add_css_class("eon-btn");
                find_btn.set_sensitive(dev.connected);
                let id_f = dev.device_id.clone();
                find_btn.connect_clicked(move |_| {
                    send_connect_ipc(&format!("find:{id_f}"));
                });

                let unpair_btn = Button::with_label(tr("Unpair"));
                unpair_btn.add_css_class("eon-btn");
                let id_u = dev.device_id.clone();
                unpair_btn.connect_clicked(move |_| {
                    send_connect_ipc(&format!("unpair:{id_u}"));
                });

                actions.append(&browse_btn);
                actions.append(&send_btn);
                actions.append(&ping_btn);
                actions.append(&find_btn);
                actions.append(&unpair_btn);

                let sftp_sub = dev
                    .sftp_url
                    .as_deref()
                    .unwrap_or("Enable SFTP in Sailfish EON Connect to browse storage in Files");
                rows.push(make_row_with_widget("Actions", Some(sftp_sub), &actions));

                if let Some(ref ssid) = dev.hotspot_ssid
                    && !ssid.is_empty()
                {
                    let bridge_btn = Button::with_label(tr(if dev.connected && dev.hotspot_enabled {
                        "Bridge Active"
                    } else {
                        "Connect Hotspot"
                    }));
                    bridge_btn.add_css_class(if dev.connected && dev.hotspot_enabled {
                        "eon-btn"
                    } else {
                        "eon-btn-accent"
                    });
                    let id_br = dev.device_id.clone();
                    let ssid_lbl = ssid.clone();
                    let st_br = status_ref.clone();
                    bridge_btn.connect_clicked(move |_| {
                        send_connect_ipc(&format!("bridge:{id_br}"));
                        st_br.set_text(&format!(
                            "Connecting to Sailfish Wi-Fi Hotspot “{ssid_lbl}”..."
                        ));
                    });
                    let bridge_sub = match &dev.bridge_ip {
                        Some(ip) if dev.hotspot_enabled => {
                            format!("Hotspot “{ssid}” active on {ip} — works outside home Wi-Fi")
                        }
                        _ => format!("Join phone's Sailfish hotspot “{ssid}” when away from Wi-Fi"),
                    };
                    rows.push(make_row_with_widget(
                        "Wi-Fi Bridge (Hotspot)",
                        Some(&bridge_sub),
                        &bridge_btn,
                    ));
                }

                let id_n = dev.device_id.clone();
                rows.push(make_switch_row(
                    "Phone Notifications",
                    Some("Forward Sailfish OS alerts to EON Control Center"),
                    dev.allow_notifications,
                    move |on| {
                        send_connect_ipc(&format!("perm:{id_n}:notifications:{}", usize::from(on)));
                    },
                ));

                let id_c = dev.device_id.clone();
                rows.push(make_switch_row(
                    "Shared Clipboard",
                    Some("Sync copied text between EON-DE and Sailfish OS"),
                    dev.allow_clipboard,
                    move |on| {
                        send_connect_ipc(&format!("perm:{id_c}:clipboard:{}", usize::from(on)));
                    },
                ));

                let id_md = dev.device_id.clone();
                rows.push(make_switch_row(
                    "Media & Volume Remote",
                    Some("Allow phone to control EON Music and system volume"),
                    dev.allow_media,
                    move |on| {
                        send_connect_ipc(&format!("perm:{id_md}:media:{}", usize::from(on)));
                    },
                ));

                let id_sf = dev.device_id.clone();
                rows.push(make_switch_row(
                    "Files Integration (SFTP)",
                    Some("Mount phone storage in Files (Nautilus) over Wi-Fi"),
                    dev.allow_sftp,
                    move |on| {
                        send_connect_ipc(&format!("perm:{id_sf}:sftp:{}", usize::from(on)));
                    },
                ));
            }

            devices_ref.append(&make_card(rows));
        }
    });

    {
        let render_scan = Rc::clone(&render_devices);
        let st_scan = status_lbl.clone();
        scan_btn.connect_clicked(move |_| {
            send_connect_ipc("scan");
            st_scan.set_text("Broadcasted LAN discovery beacon on UDP 17170...");
            let r = Rc::clone(&render_scan);
            glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || r());
        });
    }

    {
        let ip_e = ip_entry.clone();
        let st_ip = status_lbl.clone();
        let render_ip = Rc::clone(&render_devices);
        ip_btn.connect_clicked(move |_| {
            let ip = ip_e.text().trim().to_string();
            if !ip.is_empty() {
                send_connect_ipc(&format!("connect_ip:{ip}:17171"));
                st_ip.set_text(&format!("Connecting to {ip}:17171..."));
                let r = Rc::clone(&render_ip);
                glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || r());
            }
        });
    }

    render_devices();

    // Auto-refresh device status while My Phone panel is mounted
    let page_weak = page.downgrade();
    let render_poll = Rc::clone(&render_devices);
    glib::timeout_add_seconds_local(2, move || {
        let Some(p) = page_weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if p.is_mapped() {
            render_poll();
        }
        glib::ControlFlow::Continue
    });

    page
}
