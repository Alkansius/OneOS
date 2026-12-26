use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use gtk4::gdk;
use gtk4::gdk_pixbuf::{InterpType, Pixbuf};
use gtk4::{gio, glib};
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropDown, FileDialog, FileFilter, Label, Orientation, StringList,
};
use libadwaita as adw;

use crate::i18n::tr;
use super::{
    gsettings_get, gsettings_set, make_card, make_group_title, make_info_row, make_page_container,
    make_row_with_widget, make_switch_row, run_cmd, run_cmd_status, spawn_detached,
};

pub fn build_datetime_panel() -> GtkBox {
    let page = make_page_container();

    page.append(&make_group_title("Clock & Format"));

    let now_str = glib::DateTime::now_local()
        .and_then(|dt| dt.format("%H:%M:%S · %A, %d %B %Y"))
        .map(|s| s.to_string())
        .unwrap_or_else(|_| "—".to_string());
    let clock_pill = Label::new(Some(&now_str));
    clock_pill.add_css_class("eon-pill-accent");

    let clock_fmt = gsettings_get("org.gnome.desktop.interface", "clock-format")
        .unwrap_or_else(|| "24h".to_string());
    let show_sec = gsettings_get("org.gnome.desktop.interface", "clock-show-seconds")
        .map(|v| v == "true")
        .unwrap_or(false);

    let tz_list = [
        "Europe/Kyiv",
        "Europe/Warsaw",
        "Europe/Berlin",
        "Europe/London",
        "Europe/Paris",
        "Europe/Stockholm",
        "Europe/Helsinki",
        "Europe/Bucharest",
        "Europe/Budapest",
        "America/New_York",
        "UTC",
    ];
    let cur_tz = fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.to_str().map(|s| s.to_string()))
        .and_then(|s| s.split("zoneinfo/").nth(1).map(|z| z.to_string()))
        .or_else(|| std::env::var("TZ").ok())
        .unwrap_or_else(|| "Europe/Kyiv".to_string());
    let tz_idx = tz_list.iter().position(|&z| z == cur_tz).unwrap_or(0) as u32;

    let tz_dd = DropDown::new(Some(StringList::new(&tz_list)), gtk4::Expression::NONE);
    tz_dd.set_selected(tz_idx);

    let status_lbl = Label::new(None);
    status_lbl.set_halign(Align::Start);
    status_lbl.set_margin_top(6);

    let st_tz = status_lbl.clone();
    tz_dd.connect_selected_notify(move |dd| {
        if let Some(&tz) = tz_list.get(dd.selected() as usize) {
            match run_cmd_status("timedatectl", &["set-timezone", tz]) {
                Ok(_) => {
                    st_tz.remove_css_class("eon-status-err");
                    st_tz.add_css_class("eon-status-ok");
                    st_tz.set_text(&format!("Timezone set to {tz}."));
                }
                Err(_) => {
                    st_tz.remove_css_class("eon-status-ok");
                    st_tz.add_css_class("eon-status-err");
                    st_tz.set_text(&format!("Timezone change ({tz}) requires active timedated service."));
                }
            }
        }
    });

    let rows = vec![
        make_row_with_widget("Current Local Time", None, &clock_pill),
        make_switch_row("24-Hour Clock", None, clock_fmt != "12h", |is_24| {
            gsettings_set(
                "org.gnome.desktop.interface",
                "clock-format",
                if is_24 { "'24h'" } else { "'12h'" },
            );
        }),
        make_switch_row("Show Seconds", None, show_sec, |on| {
            gsettings_set(
                "org.gnome.desktop.interface",
                "clock-show-seconds",
                if on { "true" } else { "false" },
            );
        }),
        make_row_with_widget("Time Zone", Some(&format!("Active: {cur_tz}")), &tz_dd),
    ];

    page.append(&make_card(rows));
    page.append(&status_lbl);
    page
}

fn resolve_current_avatar(user: &str, home: &str) -> Option<PathBuf> {
    let candidates = [
        PathBuf::from(home).join(".face"),
        PathBuf::from("/var/lib/AccountsService/icons").join(user),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

fn load_avatar_texture(path: &Path) -> Option<gdk::Texture> {
    gdk::Texture::from_filename(path).ok()
}

fn save_user_avatar(src: &Path, home: &str) -> Result<PathBuf, String> {
    let pb = Pixbuf::from_file(src).map_err(|e| format!("Failed to read image: {e}"))?;
    let w = pb.width();
    let h = pb.height();
    let side = w.min(h).max(1);
    let x = (w - side) / 2;
    let y = (h - side) / 2;
    let cropped = pb.new_subpixbuf(x, y, side, side);
    let scaled = cropped
        .scale_simple(256, 256, InterpType::Bilinear)
        .ok_or_else(|| "Failed to scale avatar".to_string())?;

    let face_path = PathBuf::from(home).join(".face");
    scaled
        .savev(&face_path, "png", &[])
        .map_err(|e| format!("Failed to write ~/.face: {e}"))?;
    let _ = fs::set_permissions(&face_path, fs::Permissions::from_mode(0o644));

    // Notify AccountsService over system D-Bus so eon-greeter shows the new avatar on login/lock.
    let uid = run_cmd("id", &["-u"]).unwrap_or_default().trim().to_string();
    if !uid.is_empty() {
        let obj_path = format!("/org/freedesktop/Accounts/User{uid}");
        let face_str = face_path.to_string_lossy().to_string();
        let _ = Command::new("gdbus")
            .args([
                "call",
                "--system",
                "--dest",
                "org.freedesktop.Accounts",
                "--object-path",
                &obj_path,
                "--method",
                "org.freedesktop.Accounts.User.SetIconFile",
                &face_str,
            ])
            .status();
    }

    Ok(face_path)
}

fn remove_user_avatar(home: &str) {
    let face_path = PathBuf::from(home).join(".face");
    let _ = fs::remove_file(&face_path);
    let uid = run_cmd("id", &["-u"]).unwrap_or_default().trim().to_string();
    if !uid.is_empty() {
        let obj_path = format!("/org/freedesktop/Accounts/User{uid}");
        let _ = Command::new("gdbus")
            .args([
                "call",
                "--system",
                "--dest",
                "org.freedesktop.Accounts",
                "--object-path",
                &obj_path,
                "--method",
                "org.freedesktop.Accounts.User.SetIconFile",
                "",
            ])
            .status();
    }
}

pub fn build_users_panel() -> GtkBox {
    let page = make_page_container();
    page.append(&make_group_title("Current Account"));

    let user = std::env::var("USER").unwrap_or_else(|_| "eon".to_string());
    let home = std::env::var("HOME").unwrap_or_else(|_| format!("/home/{user}"));
    let groups = run_cmd("id", &["-Gn"]).unwrap_or_default().trim().to_string();
    let hostname = fs::read_to_string("/etc/hostname")
        .unwrap_or_else(|_| "eon-os".to_string())
        .trim()
        .to_string();

    let avatar = adw::Avatar::new(64, Some(&user), true);
    if let Some(existing) = resolve_current_avatar(&user, &home)
        && let Some(tex) = load_avatar_texture(&existing)
    {
        avatar.set_custom_image(Some(&tex));
    }

    let status_lbl = Label::new(None);
    status_lbl.set_halign(Align::Start);
    status_lbl.set_margin_top(6);

    let actions = GtkBox::new(Orientation::Horizontal, 10);
    let change_btn = Button::with_label(tr("Change Avatar…"));
    change_btn.add_css_class("eon-btn-primary");

    let remove_btn = Button::with_label(tr("Remove"));
    remove_btn.add_css_class("eon-btn");
    remove_btn.set_sensitive(resolve_current_avatar(&user, &home).is_some());

    {
        let av = avatar.clone();
        let st = status_lbl.clone();
        let rm = remove_btn.clone();
        let home_c = home.clone();
        change_btn.connect_clicked(move |btn| {
            let filter = FileFilter::new();
            filter.set_name(Some(tr("Images")));
            filter.add_mime_type("image/png");
            filter.add_mime_type("image/jpeg");
            filter.add_mime_type("image/webp");
            filter.add_mime_type("image/svg+xml");

            let filters = gio::ListStore::new::<FileFilter>();
            filters.append(&filter);

            let dialog = FileDialog::builder()
                .title(tr("Change Avatar…"))
                .modal(true)
                .filters(&filters)
                .default_filter(&filter)
                .build();

            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let av_c = av.clone();
            let st_c = st.clone();
            let rm_c = rm.clone();
            let home_inner = home_c.clone();
            dialog.open(parent.as_ref(), gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res
                    && let Some(src_path) = file.path()
                {
                    match save_user_avatar(&src_path, &home_inner) {
                        Ok(saved) => {
                            if let Some(tex) = load_avatar_texture(&saved) {
                                av_c.set_custom_image(Some(&tex));
                            }
                            rm_c.set_sensitive(true);
                            st_c.remove_css_class("eon-status-err");
                            st_c.add_css_class("eon-status-ok");
                            st_c.set_text(tr("Avatar updated."));
                        }
                        Err(err) => {
                            st_c.remove_css_class("eon-status-ok");
                            st_c.add_css_class("eon-status-err");
                            st_c.set_text(&err);
                        }
                    }
                }
            });
        });
    }

    {
        let av = avatar.clone();
        let st = status_lbl.clone();
        let rm = remove_btn.clone();
        let home_c = home.clone();
        remove_btn.connect_clicked(move |_| {
            remove_user_avatar(&home_c);
            av.set_custom_image(None::<&gdk::Paintable>);
            rm.set_sensitive(false);
            st.remove_css_class("eon-status-err");
            st.add_css_class("eon-status-ok");
            st.set_text(tr("Avatar removed."));
        });
    }

    actions.append(&remove_btn);
    actions.append(&change_btn);

    let profile_row = make_row_with_widget(&user, Some(&format!("Home: {home}")), &avatar);
    let avatar_row = make_row_with_widget(
        "Profile Picture",
        Some("Shown on the lock screen and login screen"),
        &actions,
    );

    let rows = vec![
        profile_row,
        avatar_row,
        make_info_row("Hostname", &hostname),
        make_info_row("Groups", if groups.is_empty() { "users" } else { &groups }),
    ];
    page.append(&make_card(rows));
    page.append(&status_lbl);

    page
}

fn read_os_name() -> String {
    if let Ok(raw) = fs::read_to_string("/etc/os-release") {
        for line in raw.lines() {
            if let Some(val) = line.strip_prefix("PRETTY_NAME=") {
                let clean = val.trim().trim_matches('"');
                if !clean.is_empty() && !clean.to_ascii_lowercase().starts_with("alpine") {
                    return clean.to_string();
                }
            }
        }
    }
    "EON OS".to_string()
}

fn read_cpu_model() -> String {
    if let Ok(raw) = fs::read_to_string("/proc/cpuinfo") {
        let mut model = String::new();
        let mut cores = 0usize;
        for line in raw.lines() {
            if line.starts_with("model name")
                && let Some((_, v)) = line.split_once(':')
            {
                if model.is_empty() {
                    model = v.trim().to_string();
                }
                cores += 1;
            }
        }
        if !model.is_empty() {
            return format!("{model} ({cores} threads)");
        }
    }
    "Unknown CPU".to_string()
}

fn read_memory_gb() -> String {
    if let Ok(raw) = fs::read_to_string("/proc/meminfo") {
        for line in raw.lines() {
            if line.starts_with("MemTotal:")
                && let Some(kb) = line.split_whitespace().nth(1).and_then(|s| s.parse::<f64>().ok())
            {
                return format!("{:.1} GiB", kb / (1024.0 * 1024.0));
            }
        }
    }
    "Unknown".to_string()
}

fn read_disk_root() -> String {
    run_cmd("df", &["-h", "/"])
        .and_then(|s| {
            let line = s.lines().nth(1)?;
            let p: Vec<&str> = line.split_whitespace().collect();
            if p.len() >= 5 {
                Some(format!("{} used of {} ({})", p[2], p[1], p[4]))
            } else {
                None
            }
        })
        .unwrap_or_else(|| "Unknown".to_string())
}

fn read_last_ota_sync() -> String {
    for path in ["/var/lib/oneos-update/state", "/var/lib/eon-update/state"] {
        if let Ok(raw) = fs::read_to_string(path) {
            for line in raw.lines() {
                let val = line
                    .strip_prefix("ONEOS_LAST_SYNC=")
                    .or_else(|| line.strip_prefix("EON_LAST_SYNC="));
                if let Some(val) = val {
                    let clean = val.trim().trim_matches('\'').trim_matches('"');
                    if !clean.is_empty() && clean != "unknown" {
                        return clean.replace('T', " ").trim_end_matches('Z').to_string();
                    }
                }
            }
        }
    }
    tr("Automatic OTA enabled").to_string()
}

pub fn build_system_panel() -> GtkBox {
    let page = make_page_container();

    page.append(&make_group_title("System Updates"));
    let last_sync = read_last_ota_sync();
    let upd_btns = GtkBox::new(Orientation::Horizontal, 10);

    let check_btn = Button::with_label(tr("Check for Updates"));
    check_btn.add_css_class("eon-btn");
    check_btn.connect_clicked(|_| {
        spawn_detached(
            "ptyxis",
            &["--title=OneOS Update", "--", "oneos-update", "--check", "--pause"],
        );
    });

    let update_btn = Button::with_label(tr("Update System"));
    update_btn.add_css_class("eon-btn-primary");
    update_btn.connect_clicked(|_| {
        spawn_detached(
            "ptyxis",
            &["--title=OneOS Update", "--", "oneos-update", "--pause"],
        );
    });

    upd_btns.append(&check_btn);
    upd_btns.append(&update_btn);

    page.append(&make_card(vec![
        make_info_row("Last Sync", &last_sync),
        make_row_with_widget(
            "OneOS OTA Update",
            Some("Sync OneOS from GitHub, Alpine packages, and Flatpak apps"),
            &upd_btns,
        ),
    ]));

    page.append(&make_group_title("About This Device"));
    let os_name = read_os_name();
    let kernel = run_cmd("uname", &["-sr"])
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "Linux".to_string());
    let cpu = read_cpu_model();
    let mem = read_memory_gb();
    let disk = read_disk_root();

    let rows = vec![
        make_info_row("Operating System", &os_name),
        make_info_row("Desktop Environment", "OneOS Home (EON Frame / Wayland)"),
        make_info_row("Kernel", &kernel),
        make_info_row("Processor", &cpu),
        make_info_row("Memory", &mem),
        make_info_row("Storage (/)", &disk),
    ];
    page.append(&make_card(rows));

    page.append(&make_group_title("System Tools"));
    let tools = GtkBox::new(Orientation::Horizontal, 10);

    let disks_btn = Button::with_label(tr("Disks"));
    disks_btn.add_css_class("eon-btn");
    disks_btn.connect_clicked(|_| spawn_detached("gnome-disks", &[]));

    let usage_btn = Button::with_label(tr("Disk Usage"));
    usage_btn.add_css_class("eon-btn");
    usage_btn.connect_clicked(|_| spawn_detached("baobab", &[]));

    let store_btn = Button::with_label(tr("App Store"));
    store_btn.add_css_class("eon-btn-primary");
    store_btn.connect_clicked(|_| spawn_detached("gnome-software", &[]));

    tools.append(&disks_btn);
    tools.append(&usage_btn);
    tools.append(&store_btn);

    page.append(&make_card(vec![make_row_with_widget(
        "Utilities",
        Some("Manage drives, storage usage, and Flatpak apps"),
        &tools,
    )]));

    page
}
