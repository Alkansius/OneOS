//! EON Settings — Native System Settings application for EON-DE.
//! Switchboard-style categorized icon grid (Personal, Hardware, Network & Wireless, Administration)
//! with live search, smooth panel transitions, and native Wayland/wlroots/NetworkManager/PipeWire controls.

mod i18n;
mod panels;

use std::cell::RefCell;
use std::rc::Rc;

use i18n::tr;

use gtk4::gdk::Key;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CenterBox, Entry, EventControllerKey, FlowBox, Image, Label,
    Orientation, PolicyType, ScrolledWindow, SelectionMode, Stack, StackTransitionType,
    WindowHandle, pango,
};
use libadwaita as adw;
use libadwaita::prelude::AdwApplicationWindowExt;

const APP_ID: &str = "org.eonos.Settings";
const SETTINGS_CSS: &str = include_str!("../style.css");

#[derive(Clone, Copy)]
struct PanelSpec {
    id: &'static str,
    title: &'static str,
    icon: &'static str,
    keywords: &'static str,
}

#[derive(Clone, Copy)]
struct CategorySpec {
    title: &'static str,
    panels: &'static [PanelSpec],
}

const CATEGORIES: &[CategorySpec] = &[
    CategorySpec {
        title: "Personal",
        panels: &[
            PanelSpec {
                id: "personalization",
                title: "Personalization",
                icon: "preferences-desktop-wallpaper",
                keywords: "personalization desktop wallpaper background appearance accent color icon theme fluent oneui cursor font dark персоналізація робочий стіл шпалери тема іконки колір курсор шрифт",
            },
            PanelSpec {
                id: "applications",
                title: "Applications",
                icon: "preferences-desktop-default-applications",
                keywords: "default apps browser files terminal editor music video pdf програми браузер файли",
            },
            PanelSpec {
                id: "language",
                title: "Language & Region",
                icon: "preferences-desktop-locale",
                keywords: "language region locale keyboard layout ukrainian english polish мова регіон розкладка",
            },
            PanelSpec {
                id: "notifications",
                title: "Notifications",
                icon: "preferences-system-notifications",
                keywords: "notifications do not disturb banners alerts сповіщення банери",
            },
            PanelSpec {
                id: "accounts",
                title: "Online Accounts",
                icon: "preferences-online-accounts",
                keywords: "accounts online google gmail calendar drive contacts oauth mail акаунт онлайн облікові записи гугл пошта календар",
            },
        ],
    },
    CategorySpec {
        title: "Hardware",
        panels: &[
            PanelSpec {
                id: "displays",
                title: "Displays",
                icon: "preferences-desktop-display",
                keywords: "display monitor screen resolution scale hidpi dpi refresh rate orientation дисплей монітор екран масштаб",
            },
            PanelSpec {
                id: "sound",
                title: "Sound",
                icon: "preferences-desktop-sound",
                keywords: "sound audio volume speaker headphones microphone pipewire mute звук гучність мікрофон",
            },
            PanelSpec {
                id: "keyboard",
                title: "Keyboard",
                icon: "preferences-desktop-keyboard",
                keywords: "keyboard typing repeat delay rate shortcuts layout клавіатура гарячі клавіші",
            },
            PanelSpec {
                id: "mouse",
                title: "Mouse & Touchpad",
                icon: "preferences-desktop-mouse",
                keywords: "mouse touchpad pointer speed natural scroll tap to click trackpad миша тачпад курсор",
            },
            PanelSpec {
                id: "power",
                title: "Power",
                icon: "preferences-system-power",
                keywords: "power battery brightness backlight profile balanced performance saver sleep живлення батарея яскравість сон",
            },
        ],
    },
    CategorySpec {
        title: "Network & Wireless",
        panels: &[
            PanelSpec {
                id: "network",
                title: "Network & Wi-Fi",
                icon: "preferences-system-network",
                keywords: "wifi wi-fi wireless network ethernet ip password internet nmcli мережа вайфай інтернет",
            },
            PanelSpec {
                id: "bluetooth",
                title: "Bluetooth",
                icon: "preferences-system-bluetooth",
                keywords: "bluetooth wireless headphones mouse speaker pair devices блютуз навушники",
            },
            PanelSpec {
                id: "myphone",
                title: "My Phone",
                icon: "eon-sailfish",
                keywords: "phone my phone sailfish eon connect sync notifications files sftp clipboard телефон мій телефон смартфон міст",
            },
        ],
    },
    CategorySpec {
        title: "Administration",
        panels: &[
            PanelSpec {
                id: "datetime",
                title: "Date & Time",
                icon: "preferences-system-time",
                keywords: "date time clock timezone ntp 24-hour format дата час годинник пояс",
            },
            PanelSpec {
                id: "users",
                title: "User Accounts",
                icon: "preferences-system-users",
                keywords: "user account password profile login groups користувач акаунт пароль",
            },
            PanelSpec {
                id: "system",
                title: "System",
                icon: "computer",
                keywords: "about system os version kernel cpu memory ram gpu disk update система про пристрій процесор пам'ять",
            },
        ],
    },
];

fn build_panel_widget(panel_id: &str) -> GtkBox {
    match panel_id {
        "personalization" | "desktop" => panels::personal::build_personalization_panel(),
        "applications" => panels::personal::build_applications_panel(),
        "language" => panels::personal::build_language_panel(),
        "notifications" => panels::personal::build_notifications_panel(),
        "accounts" => panels::personal::build_online_accounts_panel(),
        "displays" => panels::hardware::build_displays_panel(),
        "sound" => panels::hardware::build_sound_panel(),
        "keyboard" => panels::hardware::build_keyboard_panel(),
        "mouse" => panels::hardware::build_mouse_panel(),
        "power" => panels::hardware::build_power_panel(),
        "network" => panels::network::build_network_panel(),
        "bluetooth" => panels::network::build_bluetooth_panel(),
        "myphone" => panels::phone::build_myphone_panel(),
        "datetime" => panels::admin::build_datetime_panel(),
        "users" => panels::admin::build_users_panel(),
        "system" => panels::admin::build_system_panel(),
        _ => panels::admin::build_system_panel(),
    }
}

fn find_panel_spec(id: &str) -> Option<PanelSpec> {
    let lower = id.trim().to_ascii_lowercase();
    let mapped = match lower.as_str() {
        "wifi" | "wi-fi" => "network",
        "desktop" | "personalization" | "appearance" | "background" | "wallpaper" | "icons"
        | "icon-theme" | "theme" => "personalization",
        "display" | "monitor" | "monitors" | "scale" => "displays",
        "audio" => "sound",
        "touchpad" => "mouse",
        "online-accounts" | "google" | "gmail" => "accounts",
        "about" => "system",
        other => other,
    };
    for cat in CATEGORIES {
        for p in cat.panels {
            if p.id == mapped {
                return Some(*p);
            }
        }
    }
    None
}

struct CategoryWidgets {
    section_box: GtkBox,
    tiles: Vec<(PanelSpec, gtk4::FlowBoxChild)>,
}

fn build_ui(
    app: &adw::Application,
    initial_panel: Option<String>,
) -> Rc<dyn Fn(PanelSpec)> {
    eon_core::init_dark_theme(SETTINGS_CSS);
    if let Some(display) = gtk4::gdk::Display::default() {
        let theme = gtk4::IconTheme::for_display(&display);
        theme.add_search_path("/workspace/share/icons");
        theme.add_search_path("/workspace/build/share/icons");
    }

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(tr("Settings"))
        .default_width(920)
        .default_height(640)
        .resizable(true)
        .build();
    window.set_size_request(420, 360);
    window.add_css_class("eon-settings-window");

    // Top Switchboard-style header bar — circular icon-only Back chevron button
    let back_icon = Image::from_icon_name("go-previous-symbolic");
    back_icon.set_pixel_size(16);
    let back_btn = Button::builder()
        .child(&back_icon)
        .tooltip_text(tr("All Settings"))
        .has_frame(false)
        .valign(Align::Center)
        .visible(false)
        .build();
    back_btn.add_css_class("eon-settings-back");

    let header_title = Label::new(Some(tr("Settings")));
    header_title.add_css_class("eon-settings-header-title");

    let search_entry = Entry::builder()
        .placeholder_text(tr("Search settings…"))
        .primary_icon_name("system-search-symbolic")
        .build();
    search_entry.add_css_class("eon-settings-search");

    let header = CenterBox::new();
    header.add_css_class("eon-settings-header");
    header.set_start_widget(Some(&back_btn));
    header.set_center_widget(Some(&header_title));
    header.set_end_widget(Some(&search_entry));

    // Wrap header in WindowHandle so dragging anywhere on it moves the window and double-click maximizes it
    let header_handle = WindowHandle::new();
    header_handle.set_child(Some(&header));

    // Main stack: "home" (Switchboard grid) <-> "detail" (active settings panel)
    let stack = Stack::builder()
        .transition_type(StackTransitionType::SlideLeftRight)
        .transition_duration(200)
        .hexpand(true)
        .vexpand(true)
        .build();

    let detail_slot = GtkBox::new(Orientation::Vertical, 0);
    detail_slot.set_hexpand(true);
    detail_slot.set_vexpand(true);

    let detail_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .child(&detail_slot)
        .build();

    // Closure to open a panel cleanly (rebuilding fresh live data every time)
    let open_panel: Rc<dyn Fn(PanelSpec)> = {
        let stack = stack.clone();
        let detail_slot = detail_slot.clone();
        let back_btn = back_btn.clone();
        let header_title = header_title.clone();
        let search_entry = search_entry.clone();
        Rc::new(move |spec: PanelSpec| {
            while let Some(child) = detail_slot.first_child() {
                detail_slot.remove(&child);
            }
            let clamp = adw::Clamp::builder()
                .maximum_size(760)
                .tightening_threshold(560)
                .child(&build_panel_widget(spec.id))
                .build();
            detail_slot.append(&clamp);

            header_title.set_text(tr(spec.title));
            back_btn.set_visible(true);
            search_entry.set_visible(false);
            stack.set_visible_child_name("detail");
        })
    };

    let go_home: Rc<dyn Fn()> = {
        let stack = stack.clone();
        let back_btn = back_btn.clone();
        let header_title = header_title.clone();
        let search_entry = search_entry.clone();
        Rc::new(move || {
            header_title.set_text(tr("Settings"));
            back_btn.set_visible(false);
            search_entry.set_visible(true);
            stack.set_visible_child_name("home");
        })
    };

    // Build Switchboard categorized Home View
    let home_box = GtkBox::new(Orientation::Vertical, 6);
    home_box.add_css_class("eon-settings-home");

    let cat_widgets: Rc<RefCell<Vec<CategoryWidgets>>> = Rc::new(RefCell::new(Vec::new()));

    for cat in CATEGORIES {
        let section_box = GtkBox::new(Orientation::Vertical, 6);

        let title_lbl = Label::new(Some(tr(cat.title)));
        title_lbl.add_css_class("eon-cat-title");
        title_lbl.set_halign(Align::Start);

        let hairline = GtkBox::new(Orientation::Horizontal, 0);
        hairline.add_css_class("eon-cat-line");
        hairline.set_hexpand(true);
        hairline.set_valign(Align::Center);

        let header_row = GtkBox::new(Orientation::Horizontal, 0);
        header_row.add_css_class("eon-cat-header-row");
        header_row.append(&title_lbl);
        header_row.append(&hairline);
        section_box.append(&header_row);

        let flow = FlowBox::builder()
            .homogeneous(true)
            .min_children_per_line(2)
            .max_children_per_line(5)
            .column_spacing(8)
            .row_spacing(6)
            .selection_mode(SelectionMode::None)
            .build();

        let mut tiles = Vec::new();
        for &spec in cat.panels {
            let icon = Image::from_icon_name(spec.icon);
            icon.set_pixel_size(46);
            icon.set_halign(Align::Center);
            icon.set_valign(Align::Center);

            let lbl = Label::new(Some(tr(spec.title)));
            lbl.add_css_class("eon-cat-tile-label");
            lbl.set_halign(Align::Center);
            lbl.set_ellipsize(pango::EllipsizeMode::End);
            lbl.set_max_width_chars(18);

            let inner = GtkBox::new(Orientation::Vertical, 6);
            inner.set_halign(Align::Center);
            inner.set_valign(Align::Center);
            inner.append(&icon);
            inner.append(&lbl);

            let btn = Button::builder()
                .child(&inner)
                .has_frame(false)
                .build();
            btn.add_css_class("eon-cat-tile");

            let open_ref = Rc::clone(&open_panel);
            btn.connect_clicked(move |_| open_ref(spec));

            let child = gtk4::FlowBoxChild::new();
            child.set_focusable(false);
            child.set_child(Some(&btn));
            flow.append(&child);
            tiles.push((spec, child));
        }

        section_box.append(&flow);
        home_box.append(&section_box);
        cat_widgets.borrow_mut().push(CategoryWidgets { section_box, tiles });
    }

    let home_clamp = adw::Clamp::builder()
        .maximum_size(900)
        .tightening_threshold(640)
        .child(&home_box)
        .build();

    let home_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .child(&home_clamp)
        .build();

    stack.add_named(&home_scroll, Some("home"));
    stack.add_named(&detail_scroll, Some("detail"));
    stack.set_visible_child_name("home");

    // Back button & Escape shortcut
    let go_home_btn = Rc::clone(&go_home);
    back_btn.connect_clicked(move |_| go_home_btn());

    let keys = EventControllerKey::new();
    let stack_key = stack.clone();
    let go_home_key = Rc::clone(&go_home);
    let search_key = search_entry.clone();
    keys.connect_key_pressed(move |_, key, _, mods| {
        if key == Key::Escape {
            if stack_key.visible_child_name().as_deref() == Some("detail") {
                go_home_key();
                return glib::Propagation::Stop;
            }
            if !search_key.text().is_empty() {
                search_key.set_text("");
                return glib::Propagation::Stop;
            }
        } else if key == Key::Left
            && mods.contains(gtk4::gdk::ModifierType::ALT_MASK)
            && stack_key.visible_child_name().as_deref() == Some("detail")
        {
            go_home_key();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);

    // Live search filter on Home grid (matches localized title, English title, and multilingual keywords)
    let cats_search = Rc::clone(&cat_widgets);
    search_entry.connect_changed(move |entry| {
        let q = entry.text().trim().to_lowercase();
        for cat in cats_search.borrow().iter() {
            let mut any_vis = false;
            for (spec, child) in &cat.tiles {
                let matched = q.is_empty()
                    || tr(spec.title).to_lowercase().contains(&q)
                    || spec.title.to_lowercase().contains(&q)
                    || spec.keywords.contains(&q);
                child.set_visible(matched);
                if matched {
                    any_vis = true;
                }
            }
            cat.section_box.set_visible(any_vis);
        }
    });

    // Pressing Enter in search opens the first matching panel
    let cats_enter = Rc::clone(&cat_widgets);
    let open_enter = Rc::clone(&open_panel);
    search_entry.connect_activate(move |_| {
        for cat in cats_enter.borrow().iter() {
            for (spec, child) in &cat.tiles {
                if child.is_visible() {
                    open_enter(*spec);
                    return;
                }
            }
        }
    });

    let root = GtkBox::new(Orientation::Vertical, 0);
    root.append(&header_handle);
    root.append(&stack);

    window.set_content(Some(&root));

    if let Some(arg) = initial_panel
        && let Some(spec) = find_panel_spec(&arg)
    {
        open_panel(spec);
    }

    window.present();
    open_panel
}

fn main() -> glib::ExitCode {
    let initial_panel = std::env::args().nth(1);
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gtk4::gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    let init_ref = Rc::new(RefCell::new(initial_panel));
    let opener_ref: Rc<RefCell<Option<Rc<dyn Fn(PanelSpec)>>>> = Rc::new(RefCell::new(None));
    let init_cmd = Rc::clone(&init_ref);
    app.connect_command_line(move |app, cmd| {
        let args = cmd.arguments();
        if args.len() > 1
            && let Some(s) = args[1].to_str()
        {
            *init_cmd.borrow_mut() = Some(s.to_string());
        }
        app.activate();
        0.into()
    });

    app.connect_activate(move |app| {
        let panel = init_ref.borrow_mut().take();
        if let Some(win) = app.active_window() {
            if let Some(arg) = panel
                && let Some(spec) = find_panel_spec(&arg)
                && let Some(opener) = opener_ref.borrow().as_ref()
            {
                opener(spec);
            }
            win.present();
        } else {
            let opener = build_ui(app, panel);
            *opener_ref.borrow_mut() = Some(opener);
        }
    });

    app.run()
}
