//! Frosted-glass External Drives popover anchored beneath the top-right drives icon on OneOS Home.
//! Detects removable / USB / MMC / FireWire disks via `lsblk -J -b` in a background thread
//! and provides one-click Mount, Open in Nautilus, Safe Eject (`udisksctl unmount` + `power-off`),
//! plus quick links to Disks (`gnome-disks`) and Files (`nautilus`).

use std::cell::RefCell;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Button, Image, Label, Orientation, PolicyType, Revealer, RevealerTransitionType,
    ScrolledWindow, pango,
};
use serde_json::Value;

fn is_ukrainian() -> bool {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.to_ascii_lowercase().starts_with("uk");
            }
        }
    }
    false
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DriveEntry {
    dev_name: String,
    parent_dev: String,
    title: String,
    size_bytes: u64,
    fstype: String,
    mountpoint: Option<String>,
}

fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.1} TB", b / TB)
    } else if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.0} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn json_str(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn json_bool(v: &Value, key: &str) -> bool {
    match v.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "1" || s.eq_ignore_ascii_case("true"),
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0) != 0,
        _ => false,
    }
}

fn json_u64(v: &Value, key: &str) -> u64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

fn collect_mount_targets(
    node: &Value,
    parent_dev: &str,
    parent_model: &str,
    out: &mut Vec<DriveEntry>,
) {
    let name = json_str(node, "name");
    let dtype = json_str(node, "type");
    let fstype = json_str(node, "fstype");
    let label = json_str(node, "label");
    let model = {
        let m = json_str(node, "model");
        if m.is_empty() {
            parent_model.to_string()
        } else {
            m
        }
    };
    let size_bytes = json_u64(node, "size");
    let mp = json_str(node, "mountpoint");
    let mountpoint = if mp.is_empty() { None } else { Some(mp) };

    if let Some(children) = node.get("children").and_then(Value::as_array)
        && !children.is_empty()
    {
        for child in children {
            let next_parent = if dtype == "disk" {
                name.as_str()
            } else {
                parent_dev
            };
            collect_mount_targets(child, next_parent, &model, out);
        }
        return;
    }

    if name.is_empty() || fstype.eq_ignore_ascii_case("swap") {
        return;
    }
    if fstype.is_empty() && mountpoint.is_none() && dtype != "part" {
        return;
    }
    // Skip system mounts (live ISO / boot / root / efi)
    if let Some(ref m) = mountpoint
        && (m == "/"
            || m == "/boot"
            || m == "/boot/efi"
            || m.starts_with("/run/live")
            || m.starts_with("/lib/live")
            || m.starts_with("/cdrom"))
    {
        return;
    }

    let title = if !label.is_empty() {
        label
    } else if !model.is_empty() {
        model
    } else {
        format!("/dev/{name}")
    };

    out.push(DriveEntry {
        dev_name: name.clone(),
        parent_dev: if parent_dev.is_empty() {
            name
        } else {
            parent_dev.to_string()
        },
        title,
        size_bytes,
        fstype,
        mountpoint,
    });
}

fn scan_external_drives() -> Vec<DriveEntry> {
    let Ok(output) = Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,RM,TRAN,SIZE,LABEL,FSTYPE,MOUNTPOINT,TYPE,MODEL,PKNAME",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let Ok(root) = serde_json::from_slice::<Value>(&output.stdout) else {
        return Vec::new();
    };
    let Some(devs) = root.get("blockdevices").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut result = Vec::new();
    for dev in devs {
        let dtype = json_str(dev, "type");
        if dtype != "disk" && dtype != "rom" {
            continue;
        }
        let rm = json_bool(dev, "rm");
        let tran = json_str(dev, "tran").to_ascii_lowercase();
        let is_external = rm || matches!(tran.as_str(), "usb" | "mmc" | "ieee1394" | "sdio");
        if !is_external {
            continue;
        }
        let size_bytes = json_u64(dev, "size");
        if size_bytes == 0 {
            continue;
        }
        let name = json_str(dev, "name");
        let model = json_str(dev, "model");
        collect_mount_targets(dev, &name, &model, &mut result);
    }
    result
}

fn spawn_detached(cmd: &str, args: &[&str]) {
    let _ = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn notify_user(title: &str, body: &str) {
    spawn_detached(
        "notify-send",
        &[
            "-a",
            "OneOS",
            "-i",
            "drive-removable-media-usb-symbolic",
            title,
            body,
        ],
    );
}

#[derive(Clone)]
pub struct DrivesMenuBox {
    revealer: Revealer,
    list_box: gtk4::Box,
    last_entries: Rc<RefCell<Option<Vec<DriveEntry>>>>,
    rescan_tx: Sender<()>,
    rx_holder: Rc<RefCell<Option<Receiver<Vec<DriveEntry>>>>>,
}

impl DrivesMenuBox {
    pub fn new() -> Self {
        let uk = is_ukrainian();
        let (rescan_tx, rescan_rx) = mpsc::channel::<()>();
        let (data_tx, data_rx) = mpsc::channel::<Vec<DriveEntry>>();

        thread::spawn(move || {
            loop {
                let drives = scan_external_drives();
                if data_tx.send(drives).is_err() {
                    break;
                }
                // Wake up immediately when user opens popup or triggers mount/eject, else every 6s.
                let _ = rescan_rx.recv_timeout(Duration::from_secs(6));
                while rescan_rx.try_recv().is_ok() {}
            }
        });

        let title_lbl = Label::new(Some(if uk {
            "Зовнішні диски"
        } else {
            "External Drives"
        }));
        title_lbl.add_css_class("oneos-drives-header-title");
        title_lbl.set_halign(Align::Start);
        title_lbl.set_hexpand(true);

        let refresh_ic = Image::from_icon_name("view-refresh-symbolic");
        refresh_ic.set_pixel_size(13);
        let refresh_btn = Button::builder()
            .child(&refresh_ic)
            .tooltip_text(if uk { "Оновити" } else { "Refresh" })
            .has_frame(false)
            .build();
        refresh_btn.add_css_class("oneos-hero-corner-btn");
        let tx_ref = rescan_tx.clone();
        refresh_btn.connect_clicked(move |_| {
            let _ = tx_ref.send(());
        });

        let header = gtk4::Box::new(Orientation::Horizontal, 8);
        header.append(&title_lbl);
        header.append(&refresh_btn);

        let list_box = gtk4::Box::new(Orientation::Vertical, 6);
        list_box.set_hexpand(true);

        let list_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(240)
            .child(&list_box)
            .build();
        list_scroll.add_css_class("oneos-drives-scroll");

        let sep = gtk4::Separator::new(Orientation::Horizontal);
        sep.add_css_class("oneos-menu-sep");

        let make_footer_btn = |icon_name: &str, text: &str, cmd: &'static str| {
            let ic = Image::from_icon_name(icon_name);
            ic.set_pixel_size(14);
            let lbl = Label::new(Some(text));
            let row = gtk4::Box::new(Orientation::Horizontal, 6);
            row.set_halign(Align::Center);
            row.append(&ic);
            row.append(&lbl);
            let b = Button::builder()
                .child(&row)
                .has_frame(false)
                .hexpand(true)
                .build();
            b.add_css_class("oneos-drive-footer-btn");
            let cmd_s = cmd;
            b.connect_clicked(move |_| {
                spawn_detached(cmd_s, &[]);
            });
            b
        };

        let disks_btn = make_footer_btn(
            "drive-harddisk-symbolic",
            if uk { "Диски" } else { "Disks" },
            "gnome-disks",
        );
        let files_btn = make_footer_btn(
            "system-file-manager-symbolic",
            if uk { "Файли" } else { "Files" },
            "nautilus",
        );

        let footer = gtk4::Box::new(Orientation::Horizontal, 6);
        footer.set_homogeneous(true);
        footer.append(&disks_btn);
        footer.append(&files_btn);

        let container = gtk4::Box::new(Orientation::Vertical, 10);
        container.add_css_class("oneos-drives-menu");
        container.set_halign(Align::End);
        container.set_valign(Align::Start);
        container.append(&header);
        container.append(&list_scroll);
        container.append(&sep);
        container.append(&footer);

        let revealer = Revealer::builder()
            .transition_type(RevealerTransitionType::SlideDown)
            .transition_duration(200)
            .reveal_child(false)
            .halign(Align::End)
            .valign(Align::Start)
            .child(&container)
            .build();

        let me = Self {
            revealer,
            list_box,
            last_entries: Rc::new(RefCell::new(None)),
            rescan_tx,
            rx_holder: Rc::new(RefCell::new(Some(data_rx))),
        };
        me.render(&[]);

        // Close popup cleanly after clicking footer buttons
        let rev_d = me.revealer.clone();
        disks_btn.connect_clicked(move |_| rev_d.set_reveal_child(false));
        let rev_f = me.revealer.clone();
        files_btn.connect_clicked(move |_| rev_f.set_reveal_child(false));

        me
    }

    pub fn widget(&self) -> &Revealer {
        &self.revealer
    }

    pub fn is_revealed(&self) -> bool {
        self.revealer.reveals_child()
    }

    pub fn set_revealed(&self, revealed: bool) {
        if revealed {
            let _ = self.rescan_tx.send(());
        }
        self.revealer.set_reveal_child(revealed);
    }

    pub fn toggle(&self) {
        let next = !self.revealer.reveals_child();
        self.set_revealed(next);
    }

    pub fn set_visible(&self, visible: bool) {
        if !visible {
            self.revealer.set_reveal_child(false);
        }
        self.revealer.set_visible(visible);
    }

    pub fn start_polling<F>(&self, on_count: F)
    where
        F: Fn(usize) + 'static,
    {
        let Some(rx) = self.rx_holder.borrow_mut().take() else {
            return;
        };
        let me = self.clone();
        glib::timeout_add_local(Duration::from_millis(1000), move || {
            let mut latest = None;
            while let Ok(list) = rx.try_recv() {
                latest = Some(list);
            }
            if let Some(entries) = latest {
                let changed = me.last_entries.borrow().as_ref() != Some(&entries);
                if changed {
                    let count = entries.len();
                    me.render(&entries);
                    *me.last_entries.borrow_mut() = Some(entries);
                    on_count(count);
                }
            }
            glib::ControlFlow::Continue
        });
    }

    fn render(&self, entries: &[DriveEntry]) {
        let uk = is_ukrainian();
        while let Some(child) = self.list_box.first_child() {
            self.list_box.remove(&child);
        }

        if entries.is_empty() {
            let empty = Label::new(Some(if uk {
                "Немає підключених дисків"
            } else {
                "No external drives connected"
            }));
            empty.add_css_class("oneos-drives-empty");
            empty.set_halign(Align::Center);
            self.list_box.append(&empty);
            return;
        }

        for entry in entries {
            let ic = Image::from_icon_name("drive-removable-media-usb-symbolic");
            ic.set_pixel_size(20);
            ic.add_css_class("oneos-drive-icon");
            ic.set_valign(Align::Center);

            let title = Label::new(Some(&entry.title));
            title.add_css_class("oneos-drive-title");
            title.set_halign(Align::Start);
            title.set_ellipsize(pango::EllipsizeMode::End);
            title.set_max_width_chars(22);

            let size_s = format_size(entry.size_bytes);
            let fs_s = if entry.fstype.is_empty() {
                "—".to_string()
            } else {
                entry.fstype.to_uppercase()
            };
            let state_s = if entry.mountpoint.is_some() {
                if uk { "Підключено" } else { "Mounted" }
            } else if uk {
                "Не змонтовано"
            } else {
                "Unmounted"
            };
            let sub = Label::new(Some(&format!("{size_s} · {fs_s} · {state_s}")));
            sub.add_css_class("oneos-drive-sub");
            sub.set_halign(Align::Start);
            sub.set_ellipsize(pango::EllipsizeMode::End);
            sub.set_max_width_chars(26);

            let text_col = gtk4::Box::new(Orientation::Vertical, 1);
            text_col.set_hexpand(true);
            text_col.set_valign(Align::Center);
            text_col.append(&title);
            text_col.append(&sub);

            let actions = gtk4::Box::new(Orientation::Horizontal, 4);
            actions.set_valign(Align::Center);

            let make_action_btn = |icon_name: &str, tip: &str| {
                let b_ic = Image::from_icon_name(icon_name);
                b_ic.set_pixel_size(14);
                let b = Button::builder()
                    .child(&b_ic)
                    .tooltip_text(tip)
                    .has_frame(false)
                    .build();
                b.add_css_class("oneos-drive-action-btn");
                b
            };

            if let Some(ref mp) = entry.mountpoint {
                let open_btn = make_action_btn(
                    "folder-open-symbolic",
                    if uk { "Відкрити" } else { "Open" },
                );
                let mp_c = mp.clone();
                let rev_o = self.revealer.clone();
                open_btn.connect_clicked(move |_| {
                    rev_o.set_reveal_child(false);
                    spawn_detached("nautilus", &[mp_c.as_str()]);
                });
                actions.append(&open_btn);

                let eject_btn = make_action_btn(
                    "media-eject-symbolic",
                    if uk { "Витягти безпечно" } else { "Safe Eject" },
                );
                let dev_path = format!("/dev/{}", entry.dev_name);
                let parent_path = format!("/dev/{}", entry.parent_dev);
                let title_c = entry.title.clone();
                let tx_ej = self.rescan_tx.clone();
                eject_btn.connect_clicked(move |_| {
                    let dev = dev_path.clone();
                    let parent = parent_path.clone();
                    let label_n = title_c.clone();
                    let tx = tx_ej.clone();
                    thread::spawn(move || {
                        let um = Command::new("udisksctl")
                            .args(["unmount", "-b", &dev])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status();
                        let ok = um.is_ok_and(|s| s.success());
                        if ok {
                            let _ = Command::new("udisksctl")
                                .args(["power-off", "-b", &parent])
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .status();
                            notify_user(
                                &label_n,
                                if uk {
                                    "Диск можна безпечно відключити"
                                } else {
                                    "Safe to remove"
                                },
                            );
                        } else {
                            notify_user(
                                &label_n,
                                if uk {
                                    "Не вдалося витягти — диск зайнятий"
                                } else {
                                    "Could not eject — drive is busy"
                                },
                            );
                        }
                        let _ = tx.send(());
                    });
                });
                actions.append(&eject_btn);
            } else {
                let mount_btn = make_action_btn(
                    "media-playback-start-symbolic",
                    if uk { "Змонтувати" } else { "Mount" },
                );
                let dev_path = format!("/dev/{}", entry.dev_name);
                let title_c = entry.title.clone();
                let tx_mt = self.rescan_tx.clone();
                mount_btn.connect_clicked(move |_| {
                    let dev = dev_path.clone();
                    let label_n = title_c.clone();
                    let tx = tx_mt.clone();
                    thread::spawn(move || {
                        let ok = Command::new("udisksctl")
                            .args(["mount", "-b", &dev])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()
                            .is_ok_and(|s| s.success());
                        if ok {
                            notify_user(
                                &label_n,
                                if uk { "Диск змонтовано" } else { "Drive mounted" },
                            );
                        } else {
                            notify_user(
                                &label_n,
                                if uk {
                                    "Не вдалося змонтувати диск"
                                } else {
                                    "Failed to mount drive"
                                },
                            );
                        }
                        let _ = tx.send(());
                    });
                });
                actions.append(&mount_btn);
            }

            let row = gtk4::Box::new(Orientation::Horizontal, 10);
            row.add_css_class("oneos-drive-row");
            row.append(&ic);
            row.append(&text_col);
            row.append(&actions);
            self.list_box.append(&row);
        }
    }
}
