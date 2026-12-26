use std::fs;
use std::path::{Path, PathBuf};

use eon_core::accent::{current_accent, palette_for};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, ContentFit, CssProvider, DropDown, FlowBox, Label,
    Orientation, Overflow, Picture, STYLE_PROVIDER_PRIORITY_USER, SelectionMode, StringList,
};

use crate::i18n::tr;
use super::{
    gsettings_get, gsettings_set, make_card, make_group_title, make_page_container,
    make_row_with_widget, make_switch_row, run_cmd, xdg_config_home,
};

fn collect_wallpapers() -> Vec<PathBuf> {
    let mut list = Vec::new();
    let dirs = [
        PathBuf::from("/usr/share/backgrounds/eon"),
        PathBuf::from("/usr/share/backgrounds/eon-os"),
        PathBuf::from("/workspace/assets/wallpapers"),
    ];
    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && matches!(
                        p.extension()
                            .and_then(|e| e.to_str())
                            .map(|s| s.to_ascii_lowercase())
                            .as_deref(),
                        Some("png" | "jpg" | "jpeg" | "webp")
                    )
            })
            .collect();
        entries.sort();
        for p in entries {
            let canon = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if !list.iter().any(|existing: &PathBuf| {
                fs::canonicalize(existing).unwrap_or_else(|_| existing.clone()) == canon
            }) {
                list.push(p);
            }
        }
    }
    list
}

fn current_wallpaper_path() -> Option<PathBuf> {
    let saved = xdg_config_home().join("eon-de").join("wallpaper");
    if let Ok(raw) = fs::read_to_string(&saved) {
        let s = raw.trim().strip_prefix("file://").unwrap_or(raw.trim());
        let p = PathBuf::from(s);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(uri) = gsettings_get("org.gnome.desktop.background", "picture-uri-dark")
        .or_else(|| gsettings_get("org.gnome.desktop.background", "picture-uri"))
    {
        let s = uri.strip_prefix("file://").unwrap_or(&uri);
        let p = PathBuf::from(s);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn apply_wallpaper(path: &Path) {
    let uri = format!("'file://{}'", path.display());
    gsettings_set("org.gnome.desktop.background", "picture-uri", &uri);
    gsettings_set("org.gnome.desktop.background", "picture-uri-dark", &uri);
    let saved = xdg_config_home().join("eon-de").join("wallpaper");
    if let Some(parent) = saved.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(saved, format!("{}\n", path.display()));
}

fn update_gtk_ini_key(subdir: &str, key: &str, value: &str) {
    let path = xdg_config_home().join(subdir).join("settings.ini");
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = Vec::new();
    let mut has_settings_section = false;
    let mut in_settings = false;
    let mut replaced = false;
    let mut insert_at: Option<usize> = None;

    for raw_line in existing.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_settings && !replaced {
                insert_at = Some(lines.len());
            }
            in_settings = trimmed == "[Settings]";
            if in_settings {
                has_settings_section = true;
            }
            lines.push(raw_line.to_string());
            continue;
        }
        if in_settings
            && let Some((k, _)) = trimmed.split_once('=')
            && k.trim() == key
        {
            lines.push(format!("{key}={value}"));
            replaced = true;
            continue;
        }
        lines.push(raw_line.to_string());
    }

    if !replaced {
        if has_settings_section {
            let entry = format!("{key}={value}");
            if let Some(idx) = insert_at {
                lines.insert(idx, entry);
            } else {
                lines.push(entry);
            }
        } else {
            if !lines.is_empty() && !lines.last().is_some_and(|l| l.is_empty()) {
                lines.push(String::new());
            }
            lines.push("[Settings]".to_string());
            lines.push(format!("{key}={value}"));
        }
    }

    let mut out = lines.join("\n");
    out.push('\n');
    let _ = fs::write(path, out);
}

#[derive(Clone)]
struct IconThemeEntry {
    id: String,
    display_name: String,
    search_dir: PathBuf,
}

fn prettify_theme_name(raw_name: &str, id: &str) -> String {
    let base = if raw_name.trim().is_empty() {
        id
    } else {
        raw_name.trim()
    };
    base.split(['-', '_'])
        .flat_map(|part| part.split_whitespace())
        .map(|word| match word.to_ascii_lowercase().as_str() {
            "dark" => "Dark".to_string(),
            "light" => "Light".to_string(),
            "fluent" => "Fluent".to_string(),
            _ => word.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_icon_theme_index(dir: &Path, id: &str) -> Option<String> {
    let content = fs::read_to_string(dir.join("index.theme")).ok()?;
    let mut in_section = false;
    let mut name = String::new();
    let mut hidden = false;
    let mut has_non_cursor_dir = false;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line == "[Icon Theme]";
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "Name" if name.is_empty() => name = val.to_string(),
            "Hidden" if val.eq_ignore_ascii_case("true") => hidden = true,
            "Directories" => {
                if val
                    .split(',')
                    .map(|d| d.trim())
                    .any(|d| !d.is_empty() && !d.to_ascii_lowercase().contains("cursor"))
                {
                    has_non_cursor_dir = true;
                }
            }
            _ => {}
        }
    }

    if hidden || !has_non_cursor_dir {
        return None;
    }
    Some(prettify_theme_name(&name, id))
}

fn collect_icon_themes() -> Vec<IconThemeEntry> {
    let excluded = [
        "default",
        "hicolor",
        "locolor",
        "HighContrast",
        "breeze_cursors",
        "DMZ-Black",
        "DMZ-White",
        "handhelds",
        "redglass",
        "whiteglass",
    ];
    let mut dirs = vec![
        PathBuf::from("/usr/share/icons"),
        PathBuf::from("/workspace/build/share/icons"),
        PathBuf::from("/workspace/share/icons"),
    ];
    if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME")
        && !xdg_data.trim().is_empty()
    {
        dirs.push(PathBuf::from(xdg_data).join("icons"));
    } else if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        dirs.push(PathBuf::from(&home).join(".local/share/icons"));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        dirs.push(PathBuf::from(home).join(".icons"));
    }

    let mut found: Vec<IconThemeEntry> = Vec::new();
    for root in dirs {
        let Ok(rd) = fs::read_dir(&root) else {
            continue;
        };
        for ent in rd.flatten() {
            let p = ent.path();
            if !p.is_dir() {
                continue;
            }
            let Some(id) = p.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
                continue;
            };
            if id.starts_with('.') || excluded.contains(&id.as_str()) {
                continue;
            }
            if found.iter().any(|existing| existing.id == id) {
                continue;
            }
            if let Some(display_name) = parse_icon_theme_index(&p, &id) {
                found.push(IconThemeEntry {
                    id,
                    display_name,
                    search_dir: root.clone(),
                });
            }
        }
    }

    let priority = ["Fluent-dark", "Fluent", "Fluent-light"];
    found.sort_by(|a, b| {
        let pa = priority.iter().position(|p| *p == a.id).unwrap_or(priority.len());
        let pb = priority.iter().position(|p| *p == b.id).unwrap_or(priority.len());
        pa.cmp(&pb)
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
    });
    found
}

fn current_icon_theme_id() -> String {
    if let Ok(raw) = fs::read_to_string(xdg_config_home().join("eon-de/icon-theme")) {
        let s = raw.trim();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    if let Some(val) = gsettings_get("org.gnome.desktop.interface", "icon-theme") {
        let s = val.trim();
        if !s.is_empty() && s != "Adwaita" {
            return s.to_string();
        }
    }
    if let Ok(raw) = fs::read_to_string(xdg_config_home().join("gtk-4.0/settings.ini")) {
        for line in raw.lines() {
            if let Some((k, v)) = line.trim().split_once('=')
                && k.trim() == "gtk-icon-theme-name"
                && !v.trim().is_empty()
            {
                return v.trim().to_string();
            }
        }
    }
    "Fluent-dark".to_string()
}

fn save_eon_state_file(name: &str, value: &str) {
    let path = xdg_config_home().join("eon-de").join(name);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, format!("{value}\n"));
}

fn apply_icon_theme(id: &str) {
    gsettings_set("org.gnome.desktop.interface", "icon-theme", &format!("'{id}'"));
    save_eon_state_file("icon-theme", id);
    update_gtk_ini_key("gtk-3.0", "gtk-icon-theme-name", id);
    update_gtk_ini_key("gtk-4.0", "gtk-icon-theme-name", id);
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_icon_theme_name(Some(id));
    }
}

fn build_icon_preview_row(entry: &IconThemeEntry) -> GtkBox {
    let preview_theme = gtk4::IconTheme::new();
    for dir in [
        Path::new("/usr/share/icons"),
        Path::new("/workspace/build/share/icons"),
        Path::new("/workspace/share/icons"),
        entry.search_dir.as_path(),
    ] {
        if dir.is_dir() {
            preview_theme.add_search_path(dir);
        }
    }
    preview_theme.set_theme_name(Some(&entry.id));

    let row = GtkBox::new(Orientation::Horizontal, 8);
    row.set_halign(Align::Center);
    row.set_valign(Align::Center);

    let candidates: &[&[&str]] = &[
        &["system-file-manager", "org.gnome.Nautilus", "folder"],
        &["chromium", "internet-web-browser", "web-browser"],
        &["utilities-terminal", "org.gnome.Terminal", "terminal"],
        &["preferences-system", "preferences-desktop-wallpaper", "system-run"],
    ];

    for group in candidates {
        let chosen = group
            .iter()
            .copied()
            .find(|name| preview_theme.has_icon(name))
            .unwrap_or(group[0]);
        let paintable = preview_theme.lookup_icon(
            chosen,
            &group[1..],
            28,
            1,
            gtk4::TextDirection::None,
            gtk4::IconLookupFlags::empty(),
        );
        let img = gtk4::Image::from_paintable(Some(&paintable));
        img.set_pixel_size(28);
        row.append(&img);
    }

    row
}

pub fn build_personalization_panel() -> GtkBox {
    let page = make_page_container();

    // 1. Live 9 GNOME Accent Colors
    page.append(&make_group_title("Accent Color"));

    let cur = current_accent().name;
    let swatch_row = GtkBox::new(Orientation::Horizontal, 12);
    swatch_row.set_halign(Align::Center);
    swatch_row.set_margin_top(14);
    swatch_row.set_margin_bottom(14);

    let accent_names = [
        "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate",
    ];
    let mut swatch_btns: Vec<(String, Button)> = Vec::new();
    for name in accent_names {
        let palette = palette_for(name);
        let btn = Button::builder()
            .tooltip_text(palette.name)
            .has_frame(false)
            .build();
        btn.add_css_class("eon-swatch");
        let cls = format!("eon-swatch-{}", palette.name);
        btn.add_css_class(&cls);
        if palette.name == cur {
            btn.add_css_class("is-active");
        }

        let prov = CssProvider::new();
        prov.load_from_string(&format!(
            "button.{cls} {{ background-color: {}; }}",
            palette.primary
        ));
        if let Some(display) = gtk4::gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &prov,
                STYLE_PROVIDER_PRIORITY_USER + 15,
            );
        }

        swatch_row.append(&btn);
        swatch_btns.push((palette.name.to_string(), btn));
    }

    let all_swatches = std::rc::Rc::new(swatch_btns);
    for (name, btn) in all_swatches.iter() {
        let name = name.clone();
        let all_ref = std::rc::Rc::clone(&all_swatches);
        btn.connect_clicked(move |_| {
            gsettings_set("org.gnome.desktop.interface", "accent-color", &format!("'{name}'"));
            save_eon_state_file("accent", &name);
            for (n, b) in all_ref.iter() {
                if n == &name {
                    b.add_css_class("is-active");
                } else {
                    b.remove_css_class("is-active");
                }
            }
        });
    }

    let accent_card = GtkBox::new(Orientation::Vertical, 0);
    accent_card.add_css_class("eon-card");
    accent_card.append(&swatch_row);
    page.append(&accent_card);

    // 2. Icon Theme selector with live isolated theme previews
    let icon_themes = collect_icon_themes();
    if !icon_themes.is_empty() {
        page.append(&make_group_title("Icon Theme"));

        let icon_flow = FlowBox::builder()
            .homogeneous(true)
            .min_children_per_line(2)
            .max_children_per_line(3)
            .column_spacing(12)
            .row_spacing(12)
            .selection_mode(SelectionMode::None)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(14)
            .margin_end(14)
            .build();

        let active_icon_id = current_icon_theme_id();
        let icon_btns: std::rc::Rc<std::cell::RefCell<Vec<(String, Button)>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));

        for entry in icon_themes {
            let content = GtkBox::new(Orientation::Vertical, 8);
            content.set_halign(Align::Center);
            content.set_valign(Align::Center);
            content.append(&build_icon_preview_row(&entry));

            let title = Label::new(Some(&entry.display_name));
            title.add_css_class("eon-icon-card-title");
            title.set_halign(Align::Center);
            content.append(&title);

            let btn = Button::builder()
                .child(&content)
                .has_frame(false)
                .tooltip_text(&entry.id)
                .build();
            btn.add_css_class("eon-icon-card");
            if entry.id == active_icon_id {
                btn.add_css_class("is-active");
            }

            let theme_id = entry.id.clone();
            let all_btns = std::rc::Rc::clone(&icon_btns);
            btn.connect_clicked(move |_| {
                apply_icon_theme(&theme_id);
                for (id, b) in all_btns.borrow().iter() {
                    if id == &theme_id {
                        b.add_css_class("is-active");
                    } else {
                        b.remove_css_class("is-active");
                    }
                }
            });

            icon_btns.borrow_mut().push((entry.id, btn.clone()));
            let child = gtk4::FlowBoxChild::new();
            child.set_focusable(false);
            child.set_child(Some(&btn));
            icon_flow.append(&child);
        }

        let icon_card = GtkBox::new(Orientation::Vertical, 0);
        icon_card.add_css_class("eon-card");
        icon_card.append(&icon_flow);
        page.append(&icon_card);
    }

    // 3. Desktop Wallpapers
    let wp_hdr = GtkBox::new(Orientation::Horizontal, 10);
    let wp_title = make_group_title("Wallpaper");
    wp_title.set_hexpand(true);
    let add_pic_btn = Button::with_label(tr("Add Picture…"));
    add_pic_btn.add_css_class("eon-btn");
    add_pic_btn.set_valign(Align::End);
    wp_hdr.append(&wp_title);
    wp_hdr.append(&add_pic_btn);
    page.append(&wp_hdr);

    let wp_flow = FlowBox::builder()
        .homogeneous(true)
        .min_children_per_line(3)
        .max_children_per_line(4)
        .column_spacing(12)
        .row_spacing(12)
        .selection_mode(SelectionMode::None)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(14)
        .margin_end(14)
        .build();

    let active_wp = current_wallpaper_path()
        .and_then(|p| fs::canonicalize(&p).ok().or(Some(p)));
    let wp_buttons: std::rc::Rc<std::cell::RefCell<Vec<(PathBuf, Button)>>> =
        std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));

    for wp in collect_wallpapers() {
        let pic = Picture::for_file(&gio::File::for_path(&wp));
        pic.set_content_fit(ContentFit::Cover);
        pic.set_can_shrink(true);
        pic.set_size_request(156, 94);

        let btn = Button::builder()
            .child(&pic)
            .has_frame(false)
            .tooltip_text(wp.file_name().and_then(|n| n.to_str()).unwrap_or("Wallpaper"))
            .build();
        btn.add_css_class("eon-wp-card");
        btn.set_size_request(156, 94);
        btn.set_overflow(Overflow::Hidden);

        let canon = fs::canonicalize(&wp).unwrap_or_else(|_| wp.clone());
        if active_wp.as_ref() == Some(&canon) {
            btn.add_css_class("is-active");
        }

        let wp_click = wp.clone();
        let all_wps = std::rc::Rc::clone(&wp_buttons);
        btn.connect_clicked(move |_| {
            apply_wallpaper(&wp_click);
            for (p, b) in all_wps.borrow().iter() {
                if p == &wp_click {
                    b.add_css_class("is-active");
                } else {
                    b.remove_css_class("is-active");
                }
            }
        });

        wp_buttons.borrow_mut().push((wp, btn.clone()));
        let child = gtk4::FlowBoxChild::new();
        child.set_focusable(false);
        child.set_child(Some(&btn));
        wp_flow.append(&child);
    }

    let wp_card = GtkBox::new(Orientation::Vertical, 0);
    wp_card.add_css_class("eon-card");
    wp_card.append(&wp_flow);
    page.append(&wp_card);

    // Custom wallpaper picker via GtkFileDialog
    add_pic_btn.connect_clicked(move |btn| {
        let filter = gtk4::FileFilter::new();
        filter.set_name(Some("Images"));
        filter.add_mime_type("image/png");
        filter.add_mime_type("image/jpeg");
        filter.add_mime_type("image/webp");
        let filters = gio::ListStore::new::<gtk4::FileFilter>();
        filters.append(&filter);

        let dialog = gtk4::FileDialog::builder()
            .title("Select Wallpaper")
            .filters(&filters)
            .build();
        let parent = btn
            .root()
            .and_then(|r| r.downcast::<gtk4::Window>().ok());
        dialog.open(parent.as_ref(), gio::Cancellable::NONE, move |res| {
            if let Ok(file) = res
                && let Some(path) = file.path()
            {
                apply_wallpaper(&path);
            }
        });
    });

    // 4. Interface preferences
    page.append(&make_group_title("Interface"));
    let anim_init = gsettings_get("org.gnome.desktop.interface", "enable-animations")
        .map(|v| v != "false")
        .unwrap_or(true);

    // Text Size segmented selector
    let text_opts: &[(&str, f64)] = &[
        ("90%", 0.9),
        ("100%", 1.0),
        ("115%", 1.15),
        ("125%", 1.25),
    ];
    let cur_text_scale: f64 = gsettings_get("org.gnome.desktop.interface", "text-scaling-factor")
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(1.0);
    let text_box = GtkBox::new(Orientation::Horizontal, 6);
    text_box.set_valign(Align::Center);
    let text_btns: std::rc::Rc<Vec<(f64, Button)>> = std::rc::Rc::new(
        text_opts
            .iter()
            .map(|&(label, factor)| {
                let b = Button::with_label(label);
                b.add_css_class("eon-seg-btn");
                if (cur_text_scale - factor).abs() < 0.04 {
                    b.add_css_class("is-active");
                }
                text_box.append(&b);
                (factor, b)
            })
            .collect(),
    );
    for (factor, btn) in text_btns.iter() {
        let f = *factor;
        let all_ref = std::rc::Rc::clone(&text_btns);
        btn.connect_clicked(move |_| {
            gsettings_set(
                "org.gnome.desktop.interface",
                "text-scaling-factor",
                &format!("{f:.2}"),
            );
            for (val, b) in all_ref.iter() {
                if (*val - f).abs() < 0.01 {
                    b.add_css_class("is-active");
                } else {
                    b.remove_css_class("is-active");
                }
            }
        });
    }

    // Cursor Size segmented selector
    let cursor_opts: &[(&str, i32)] = &[("20 px", 20), ("24 px", 24), ("32 px", 32)];
    let cur_cursor_sz: i32 = gsettings_get("org.gnome.desktop.interface", "cursor-size")
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(20);
    let cur_box = GtkBox::new(Orientation::Horizontal, 6);
    cur_box.set_valign(Align::Center);
    let cur_btns: std::rc::Rc<Vec<(i32, Button)>> = std::rc::Rc::new(
        cursor_opts
            .iter()
            .map(|&(label, sz)| {
                let b = Button::with_label(label);
                b.add_css_class("eon-seg-btn");
                if (cur_cursor_sz - sz).abs() <= 2 {
                    b.add_css_class("is-active");
                }
                cur_box.append(&b);
                (sz, b)
            })
            .collect(),
    );
    for (sz, btn) in cur_btns.iter() {
        let target_sz = *sz;
        let all_ref = std::rc::Rc::clone(&cur_btns);
        btn.connect_clicked(move |_| {
            let s = target_sz.to_string();
            gsettings_set("org.gnome.desktop.interface", "cursor-size", &s);
            update_gtk_ini_key("gtk-3.0", "gtk-cursor-theme-size", &s);
            update_gtk_ini_key("gtk-4.0", "gtk-cursor-theme-size", &s);
            if let Some(settings) = gtk4::Settings::default() {
                settings.set_gtk_cursor_theme_size(target_sz);
            }
            for (val, b) in all_ref.iter() {
                if *val == target_sz {
                    b.add_css_class("is-active");
                } else {
                    b.remove_css_class("is-active");
                }
            }
        });
    }

    let rows = vec![
        make_switch_row(
            "Enable Animations",
            Some("Smooth transitions in menus, dock, and dialogs"),
            anim_init,
            |on| {
                gsettings_set(
                    "org.gnome.desktop.interface",
                    "enable-animations",
                    if on { "true" } else { "false" },
                );
            },
        ),
        make_row_with_widget(
            "Text Size",
            Some("Scale interface typography across apps"),
            &text_box,
        ),
        make_row_with_widget(
            "Cursor Size",
            Some("Pointer size on desktop and apps"),
            &cur_box,
        ),
    ];
    page.append(&make_card(rows));

    page
}

pub fn build_applications_panel() -> GtkBox {
    let page = make_page_container();
    page.append(&make_group_title("Default Applications"));

    let slots: &[(&str, &str, &str)] = &[
        ("Web Browser", "x-scheme-handler/https", "chromium.desktop"),
        ("File Manager", "inode/directory", "org.gnome.Nautilus.desktop"),
        ("Text Editor", "text/plain", "org.gnome.TextEditor.desktop"),
        ("Music Player", "audio/mpeg", "io.bassi.Amberol.desktop"),
        ("Video Player", "video/mp4", "org.gnome.Showtime.desktop"),
        ("Image Viewer", "image/png", "org.gnome.Loupe.desktop"),
        ("PDF Documents", "application/pdf", "org.gnome.Papers.desktop"),
        ("Archives", "application/zip", "org.gnome.FileRoller.desktop"),
    ];

    let mut rows = Vec::new();
    for &(label, mime, fallback) in slots {
        let cur_desktop = run_cmd("xdg-mime", &["query", "default", mime])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| fallback.to_string());

        let app_name = eon_core::pins::find_app_info(&cur_desktop)
            .map(|a| a.name().to_string())
            .unwrap_or_else(|| {
                cur_desktop
                    .trim_end_matches(".desktop")
                    .rsplit('.')
                    .next()
                    .unwrap_or(&cur_desktop)
                    .to_string()
            });

        let pill = Label::new(Some(&app_name));
        pill.add_css_class("eon-pill-muted");
        rows.push(make_row_with_widget(label, Some(mime), &pill));
    }

    page.append(&make_card(rows));
    page
}

pub fn build_language_panel() -> GtkBox {
    let page = make_page_container();

    page.append(&make_group_title("Keyboard Layouts"));

    let layout_choices: &[(&str, &str)] = &[
        ("us", "English (US)"),
        ("ua", "Ukrainian (Українська)"),
        ("br", "Portuguese (Brazil · ABNT2)"),
        ("pl", "Polish (Polski)"),
        ("cz", "Czech (Čeština)"),
        ("de", "German (Deutsch)"),
        ("fr", "French (Français)"),
        ("fi", "Finnish (Suomi)"),
        ("es", "Spanish (Español)"),
    ];

    let cur_sources = gsettings_get("org.gnome.desktop.input-sources", "sources")
        .unwrap_or_else(|| "[('xkb', 'us'), ('xkb', 'ua')]".to_string());

    let checks: std::rc::Rc<Vec<(String, CheckButton)>> = std::rc::Rc::new(
        layout_choices
            .iter()
            .map(|&(code, _)| {
                let cb = CheckButton::new();
                let active = cur_sources.contains(&format!("'{code}'"));
                cb.set_active(active);
                (code.to_string(), cb)
            })
            .collect(),
    );

    let save_layouts = {
        let checks = std::rc::Rc::clone(&checks);
        move || {
            let mut active: Vec<String> = checks
                .iter()
                .filter(|(_, cb)| cb.is_active())
                .map(|(code, _)| format!("('xkb', '{code}')"))
                .collect();
            if active.is_empty() {
                active.push("('xkb', 'us')".to_string());
            }
            let val = format!("[{}]", active.join(", "));
            gsettings_set("org.gnome.desktop.input-sources", "sources", &val);
        }
    };

    let mut rows = Vec::new();
    for (idx, &(_, name)) in layout_choices.iter().enumerate() {
        let cb = &checks[idx].1;
        let save = save_layouts.clone();
        cb.connect_toggled(move |_| save());
        rows.push(make_row_with_widget(name, None, cb));
    }
    page.append(&make_card(rows));

    // Layout switch shortcut
    page.append(&make_group_title("Layout Switch Shortcut"));
    let opts: &[(&str, &str)] = &[
        ("grp:win_space_toggle", "Super + Space"),
        ("grp:alt_shift_toggle", "Alt + Shift"),
        ("grp:caps_toggle", "Caps Lock"),
        ("grp:ctrl_shift_toggle", "Ctrl + Shift"),
    ];
    let cur_opt = gsettings_get("org.gnome.desktop.input-sources", "xkb-options")
        .unwrap_or_else(|| "['grp:win_space_toggle']".to_string());
    let selected_idx = opts
        .iter()
        .position(|(code, _)| cur_opt.contains(code))
        .unwrap_or(0) as u32;

    let labels: Vec<&str> = opts.iter().map(|(_, l)| *l).collect();
    let dropdown = DropDown::new(Some(StringList::new(&labels)), gtk4::Expression::NONE);
    dropdown.set_selected(selected_idx);
    dropdown.connect_selected_notify(move |dd| {
        let idx = dd.selected() as usize;
        if let Some((code, _)) = opts.get(idx) {
            gsettings_set(
                "org.gnome.desktop.input-sources",
                "xkb-options",
                &format!("['{code}']"),
            );
        }
    });

    page.append(&make_card(vec![make_row_with_widget(
        "Switch Input Source",
        Some("Applied immediately to EON Frame"),
        &dropdown,
    )]));

    // Current system locale display
    page.append(&make_group_title("Region"));
    let lang = std::env::var("LANG").unwrap_or_else(|_| "en_US.UTF-8".to_string());
    let lang_pill = Label::new(Some(&lang));
    lang_pill.add_css_class("eon-pill-muted");
    page.append(&make_card(vec![make_row_with_widget(
        "System Locale",
        Some("Active language & formatting environment"),
        &lang_pill,
    )]));

    let _ = glib::ExitCode::SUCCESS;
    page
}

pub fn build_notifications_panel() -> GtkBox {
    let page = make_page_container();
    page.append(&make_group_title("Notifications"));

    let banners = gsettings_get("org.gnome.desktop.notifications", "show-banners")
        .map(|v| v != "false")
        .unwrap_or(true);
    let lock = gsettings_get("org.gnome.desktop.notifications", "show-in-lock-screen")
        .map(|v| v != "false")
        .unwrap_or(true);

    let rows = vec![
        make_switch_row(
            "Do Not Disturb",
            Some("Mute incoming notification popups"),
            !banners,
            |dnd| {
                gsettings_set(
                    "org.gnome.desktop.notifications",
                    "show-banners",
                    if dnd { "false" } else { "true" },
                );
            },
        ),
        make_switch_row(
            "Lock Screen Notifications",
            Some("Allow notification indicators while locked"),
            lock,
            |on| {
                gsettings_set(
                    "org.gnome.desktop.notifications",
                    "show-in-lock-screen",
                    if on { "true" } else { "false" },
                );
            },
        ),
    ];

    page.append(&make_card(rows));
    page
}

fn query_goa_accounts() -> Vec<(String, String)> {
    let Some(raw) = run_cmd(
        "gdbus",
        &[
            "call",
            "--session",
            "--dest",
            "org.gnome.OnlineAccounts",
            "--object-path",
            "/org/gnome/OnlineAccounts",
            "--method",
            "org.freedesktop.DBus.ObjectManager.GetManagedObjects",
        ],
    ) else {
        return Vec::new();
    };
    let mut accounts = Vec::new();
    for chunk in raw.split("'org.gnome.OnlineAccounts.Account':") {
        let provider = chunk
            .split("'ProviderName': <'")
            .nth(1)
            .and_then(|s| s.split('\'').next())
            .map(|s| s.to_string());
        let identity = chunk
            .split("'PresentationIdentity': <'")
            .nth(1)
            .and_then(|s| s.split('\'').next())
            .map(|s| s.to_string());
        if let (Some(p), Some(id)) = (provider, identity)
            && !id.is_empty()
        {
            accounts.push((p, id));
        }
    }
    accounts
}

fn populate_goa_card(card: &GtkBox) {
    while let Some(child) = card.first_child() {
        card.remove(&child);
    }
    let accounts = query_goa_accounts();
    if accounts.is_empty() {
        let pill = Label::new(Some(tr("Disconnected")));
        pill.add_css_class("eon-pill-muted");
        card.append(&make_row_with_widget(
            "No online accounts connected",
            Some("Connect Google, Nextcloud, IMAP/CalDAV for Calendar, Mail, and Files"),
            &pill,
        ));
        return;
    }
    for (idx, (provider, identity)) in accounts.into_iter().enumerate() {
        if idx > 0 {
            let sep = GtkBox::new(Orientation::Horizontal, 0);
            sep.add_css_class("eon-row-sep");
            card.append(&sep);
        }
        let pill = Label::new(Some(&provider));
        pill.add_css_class("eon-pill-muted");
        let row = make_row_with_widget(&identity, Some("Synced with Calendar, Mail & Files"), &pill);
        card.append(&row);
    }
}

pub fn build_online_accounts_panel() -> GtkBox {
    let page = make_page_container();
    page.append(&make_group_title("Connected Accounts"));

    let accounts_card = GtkBox::new(Orientation::Vertical, 0);
    accounts_card.add_css_class("eon-card");
    populate_goa_card(&accounts_card);
    page.append(&accounts_card);

    page.append(&make_group_title("Account Sync"));
    let btns = GtkBox::new(Orientation::Horizontal, 10);

    let refresh_btn = Button::with_label(tr("Refresh"));
    refresh_btn.add_css_class("eon-btn");
    let card_r = accounts_card.clone();
    refresh_btn.connect_clicked(move |_| populate_goa_card(&card_r));

    let manage_btn = Button::with_label(tr("Manage Accounts…"));
    manage_btn.add_css_class("eon-btn-primary");
    manage_btn.connect_clicked(|_| {
        super::spawn_detached(
            "env",
            &[
                "XDG_CURRENT_DESKTOP=GNOME",
                "gnome-control-center",
                "online-accounts",
            ],
        );
    });

    btns.append(&refresh_btn);
    btns.append(&manage_btn);

    page.append(&make_card(vec![make_row_with_widget(
        "Google & Cloud Sync",
        Some("Connect Google, Nextcloud, IMAP/CalDAV for Calendar, Mail, and Files"),
        &btns,
    )]));

    page
}
