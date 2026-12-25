pub mod accent;
pub mod ipc;
pub mod menu;
pub mod pins;
pub mod telemetry;
pub mod toplevel;

use gtk4::gdk::Display;
use gtk4::{CssProvider, STYLE_PROVIDER_PRIORITY_USER};
use libadwaita as adw;

const SHARED_CONTEXT_MENU_CSS: &str = r#"
popover.eon-context-menu > contents {
    background-color: #12161b;
    background-image: none;
    border: 1px solid #26313d;
    border-radius: 12px;
    padding: 6px;
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.55);
    color: #f1f5f9;
    font-family: "Inter", "DejaVu Sans", sans-serif;
}

.eon-ctx-box {
    min-width: 168px;
}

.eon-ctx-header {
    font-size: 11px;
    font-weight: 600;
    color: #94a3b8;
    padding: 4px 10px 5px 10px;
}

separator.eon-ctx-sep {
    min-height: 1px;
    background-color: #222d38;
    margin: 3px 4px;
}

button.eon-ctx-item {
    min-height: 30px;
    padding: 4px 12px;
    border-radius: 999px;
    background-color: transparent;
    background-image: none;
    border: none;
    box-shadow: none;
    color: #edf2f7;
    transition: background-color 120ms ease, color 120ms ease;
}

button.eon-ctx-item:hover {
    background-color: @eon_accent_muted;
    background-image: none;
    box-shadow: none;
    color: #ffffff;
}

button.eon-ctx-item.is-destructive {
    color: #fda4af;
}

button.eon-ctx-item.is-destructive:hover {
    background-color: #6b1430;
    color: #ffffff;
}

.eon-ctx-icon {
    -gtk-icon-style: symbolic;
}

.eon-ctx-label {
    font-size: 12px;
    font-weight: 500;
}
"#;

pub fn init_dark_theme(css: &str) {
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    let base_css = format!("{css}\n{SHARED_CONTEXT_MENU_CSS}");
    let provider = CssProvider::new();

    let load_with = |prov: &CssProvider, p: accent::AccentPalette| {
        let full = format!("{}\n{}", accent::css_definitions(p), base_css);
        prov.load_from_string(&full);
    };

    load_with(&provider, accent::current_accent());

    if let Some(display) = Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            STYLE_PROVIDER_PRIORITY_USER + 10,
        );
    }

    if let Some(settings) = gtk4::Settings::default() {
        if let Some(icon_theme) = accent::current_icon_theme() {
            settings.set_gtk_icon_theme_name(Some(&icon_theme));
        }
        if let Some(cursor_sz) = accent::current_cursor_size() {
            settings.set_gtk_cursor_theme_size(cursor_sz);
        }
    }

    accent::watch_icon_theme(|icon_theme| {
        if let Some(settings) = gtk4::Settings::default() {
            settings.set_gtk_icon_theme_name(Some(&icon_theme));
        }
    });
    accent::watch_cursor_size(|cursor_sz| {
        if let Some(settings) = gtk4::Settings::default() {
            settings.set_gtk_cursor_theme_size(cursor_sz);
        }
    });

    let prov_live = provider.clone();
    accent::watch_accent(move |palette| {
        let full = format!("{}\n{}", accent::css_definitions(palette), base_css);
        prov_live.load_from_string(&full);
    });
}
