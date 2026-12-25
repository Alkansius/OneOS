//! Live GNOME Settings accent color bridge (`org.gnome.desktop.interface accent-color`).
//! Maps all 9 GNOME accent colors (defaulting to `teal` = EON Cyan #37c7c9) to
//! harmonized CSS & Cairo palettes for every EON-DE module.

use gtk4::gio;
use gtk4::gio::prelude::SettingsExt;

#[derive(Debug, Clone, Copy)]
pub struct AccentPalette {
    pub name: &'static str,
    pub primary: &'static str,
    pub bright: &'static str,
    pub muted: &'static str,
    pub hover: &'static str,
    pub rgb: (f64, f64, f64),
    pub bright_rgb: (f64, f64, f64),
}

pub fn palette_for(name: &str) -> AccentPalette {
    match name.trim().to_ascii_lowercase().as_str() {
        "blue" => AccentPalette {
            name: "blue",
            primary: "#3584e4",
            bright: "#78aeed",
            muted: "#1c3e6b",
            hover: "#25548f",
            rgb: (0.208, 0.518, 0.894),
            bright_rgb: (0.471, 0.682, 0.929),
        },
        "green" => AccentPalette {
            name: "green",
            primary: "#3a944a",
            bright: "#6be082",
            muted: "#1a4525",
            hover: "#235c32",
            rgb: (0.227, 0.580, 0.290),
            bright_rgb: (0.420, 0.878, 0.510),
        },
        "yellow" => AccentPalette {
            name: "yellow",
            primary: "#d49a17",
            bright: "#f6d32d",
            muted: "#4f3a0c",
            hover: "#6b4f12",
            rgb: (0.831, 0.604, 0.090),
            bright_rgb: (0.965, 0.827, 0.176),
        },
        "orange" => AccentPalette {
            name: "orange",
            primary: "#ed5b00",
            bright: "#ffa348",
            muted: "#59280b",
            hover: "#783710",
            rgb: (0.929, 0.357, 0.000),
            bright_rgb: (1.000, 0.639, 0.282),
        },
        "red" => AccentPalette {
            name: "red",
            primary: "#e62d42",
            bright: "#ff7888",
            muted: "#591620",
            hover: "#781f2c",
            rgb: (0.902, 0.176, 0.259),
            bright_rgb: (1.000, 0.471, 0.533),
        },
        "pink" => AccentPalette {
            name: "pink",
            primary: "#d56199",
            bright: "#ff8cc6",
            muted: "#52213b",
            hover: "#6e2c4f",
            rgb: (0.835, 0.380, 0.600),
            bright_rgb: (1.000, 0.549, 0.776),
        },
        "purple" => AccentPalette {
            name: "purple",
            primary: "#9141ac",
            bright: "#c87ce0",
            muted: "#3d1a4a",
            hover: "#522463",
            rgb: (0.569, 0.255, 0.675),
            bright_rgb: (0.784, 0.486, 0.878),
        },
        "slate" => AccentPalette {
            name: "slate",
            primary: "#6f8396",
            bright: "#9fb4c7",
            muted: "#293440",
            hover: "#374657",
            rgb: (0.435, 0.514, 0.588),
            bright_rgb: (0.624, 0.706, 0.780),
        },
        _ => AccentPalette {
            name: "teal",
            primary: "#37c7c9",
            bright: "#67e8f9",
            muted: "#184e57",
            hover: "#246c78",
            rgb: (0.216, 0.780, 0.788),
            bright_rgb: (0.404, 0.910, 0.976),
        },
    }
}

fn interface_settings_for(key: &str) -> Option<gio::Settings> {
    let has_schema = gio::SettingsSchemaSource::default()
        .and_then(|s| s.lookup("org.gnome.desktop.interface", true))
        .is_some_and(|schema| schema.has_key(key));
    if has_schema {
        Some(gio::Settings::new("org.gnome.desktop.interface"))
    } else {
        None
    }
}

fn interface_settings() -> Option<gio::Settings> {
    interface_settings_for("accent-color")
}

pub fn current_accent() -> AccentPalette {
    if let Some(gs) = interface_settings() {
        return palette_for(gs.string("accent-color").as_str());
    }
    palette_for("teal")
}

pub fn current_icon_theme() -> Option<String> {
    let cfg = std::env::var("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .ok()
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| std::path::PathBuf::from(h).join(".config"))
        });
    if let Some(saved_path) = cfg.map(|c| c.join("eon-de").join("icon-theme"))
        && let Ok(raw) = std::fs::read_to_string(saved_path)
    {
        let s = raw.trim();
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    let gs = interface_settings_for("icon-theme")?;
    let val = gs.string("icon-theme").trim().to_string();
    if val.is_empty() || val == "Adwaita" {
        return None;
    }
    Some(val)
}

pub fn watch_icon_theme<F: Fn(String) + 'static>(on_change: F) {
    let Some(gs) = interface_settings_for("icon-theme") else {
        return;
    };
    gs.connect_changed(Some("icon-theme"), move |settings, _| {
        let val = settings.string("icon-theme").trim().to_string();
        if !val.is_empty() {
            on_change(val);
        }
    });
    std::mem::forget(gs);
}

pub fn current_cursor_size() -> Option<i32> {
    let gs = interface_settings_for("cursor-size")?;
    let sz = gs.int("cursor-size");
    (sz >= 16).then_some(sz)
}

pub fn watch_cursor_size<F: Fn(i32) + 'static>(on_change: F) {
    let Some(gs) = interface_settings_for("cursor-size") else {
        return;
    };
    gs.connect_changed(Some("cursor-size"), move |settings, _| {
        let sz = settings.int("cursor-size");
        if sz >= 16 {
            on_change(sz);
        }
    });
    std::mem::forget(gs);
}

pub fn css_definitions(p: AccentPalette) -> String {
    format!(
        "@define-color eon_accent {};\n\
         @define-color eon_accent_bright {};\n\
         @define-color eon_accent_muted {};\n\
         @define-color eon_accent_hover {};\n",
        p.primary, p.bright, p.muted, p.hover
    )
}

/// Watch `org.gnome.desktop.interface accent-color` for the lifetime of the process.
pub fn watch_accent<F: Fn(AccentPalette) + 'static>(on_change: F) {
    let Some(gs) = interface_settings() else {
        return;
    };
    gs.connect_changed(Some("accent-color"), move |settings, _| {
        on_change(palette_for(settings.string("accent-color").as_str()));
    });
    // Keep the GSettings instance alive for process lifetime so signals keep firing.
    std::mem::forget(gs);
}
