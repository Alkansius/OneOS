//! EON Phone (`eon-phone`): native GTK4/Libadwaita dialer, recents & contacts companion
//! for EON-DE, placing and managing calls through a paired Sailfish OS phone via `eon-connect`.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use eon_core::ipc;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, ContentFit, Entry, Grid, Image, Label, Orientation, Overflow,
    Picture, PolicyType, ScrolledWindow, Stack, StackTransitionType, WindowHandle, pango,
};
use libadwaita as adw;
use libadwaita::prelude::AdwApplicationWindowExt;
use serde::Deserialize;

const APP_ID: &str = "org.eonos.Phone";
const PHONE_CSS: &str = include_str!("../style.css");

fn is_uk() -> bool {
    for var in ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"] {
        if let Ok(v) = std::env::var(var) {
            let low = v.trim().to_ascii_lowercase();
            if !low.is_empty() {
                return low.starts_with("uk");
            }
        }
    }
    false
}

fn tr<'a>(en: &'a str, uk: &'a str) -> &'a str {
    if is_uk() { uk } else { en }
}

#[derive(Debug, Clone, Deserialize)]
struct DeviceState {
    #[serde(default)]
    device_id: String,
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    connected: bool,
    #[serde(default)]
    battery_pct: Option<u8>,
}

#[derive(Debug, Clone, Deserialize)]
struct ActiveCallState {
    #[serde(default)]
    device_id: String,
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    call_id: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    number: String,
    #[serde(default)]
    contact_name: Option<String>,
    #[serde(default)]
    audio_on_laptop: bool,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    avatar_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct ConnectStateFile {
    #[serde(default)]
    active_call: Option<ActiveCallState>,
    #[serde(default)]
    devices: Vec<DeviceState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct ContactItem {
    name: String,
    number: String,
    #[serde(default)]
    avatar_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct HistoryItem {
    number: String,
    #[serde(default)]
    contact_name: Option<String>,
    direction: String,
    timestamp: u64,
    #[serde(default)]
    duration_secs: u64,
    #[serde(default)]
    avatar_path: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct PhoneDataFile {
    #[serde(default)]
    contacts: Vec<ContactItem>,
    #[serde(default)]
    history: Vec<HistoryItem>,
}

fn runtime_path(name: &str) -> PathBuf {
    let rt = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(rt).join(name)
}

fn read_connect_state() -> Option<ConnectStateFile> {
    let raw = fs::read_to_string(runtime_path("eon-connect-state.json")).ok()?;
    serde_json::from_str(&raw).ok()
}

fn cache_path(name: &str) -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
        && !xdg.trim().is_empty()
    {
        return Some(PathBuf::from(xdg).join("eon-de").join(name));
    }
    let home = std::env::var("HOME").ok()?;
    if home.trim().is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join(".cache/eon-de").join(name))
}

fn read_phone_data() -> PhoneDataFile {
    let rt = runtime_path("eon-connect-phone.json");
    if let Some(data) = fs::read_to_string(&rt)
        .ok()
        .and_then(|raw| serde_json::from_str::<PhoneDataFile>(&raw).ok())
        && (!data.contacts.is_empty() || !data.history.is_empty())
    {
        return data;
    }
    if let Some(cp) = cache_path("eon-connect-phone.json")
        && let Some(data) = fs::read_to_string(cp)
            .ok()
            .and_then(|raw| serde_json::from_str::<PhoneDataFile>(&raw).ok())
    {
        return data;
    }
    PhoneDataFile::default()
}

fn make_avatar_widget(display_name: &str, avatar_path: Option<&str>, size: i32) -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 0);
    wrap.add_css_class("eon-phone-avatar");
    wrap.set_size_request(size, size);
    wrap.set_halign(Align::Center);
    wrap.set_valign(Align::Center);
    wrap.set_hexpand(false);
    wrap.set_vexpand(false);
    wrap.set_overflow(Overflow::Hidden);

    if let Some(p) = avatar_path
        && !p.is_empty()
        && Path::new(p).is_file()
    {
        let pic = Picture::for_filename(p);
        pic.set_content_fit(ContentFit::Cover);
        pic.set_size_request(size, size);
        wrap.append(&pic);
        return wrap;
    }

    let initial = display_name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "#".to_string());
    let lbl = Label::new(Some(&initial));
    lbl.add_css_class("eon-phone-avatar-initial");
    lbl.set_halign(Align::Center);
    lbl.set_valign(Align::Center);
    lbl.set_vexpand(true);
    wrap.append(&lbl);
    wrap
}

fn format_duration(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    let m = secs / 60;
    let s = secs % 60;
    if m > 0 {
        format!("{m}:{s:02}")
    } else {
        format!("{s}s")
    }
}

fn dial_number(dev_id: &str, number: &str, on_laptop: bool) {
    let clean: String = number
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '+' | '*' | '#'))
        .collect();
    if clean.is_empty() {
        return;
    }
    let flag = if on_laptop { "1" } else { "0" };
    ipc::send(ipc::SOCK_CONNECT, &format!("dial:{dev_id}:{clean}:{flag}"));
}

fn build_ui(app: &adw::Application) {
    eon_core::init_dark_theme(PHONE_CSS);
    ipc::send(ipc::SOCK_CONNECT, "sync-phone");

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(tr("Phone", "Телефон"))
        .default_width(370)
        .default_height(640)
        .width_request(330)
        .height_request(520)
        .resizable(true)
        .build();
    window.add_css_class("eon-phone-window");

    let root = GtkBox::new(Orientation::Vertical, 0);

    // 1. Sailfish top tab bar directly inside WindowHandle (draggable top edge, matching Xperia XA2)
    let tabs_box = GtkBox::new(Orientation::Horizontal, 18);
    tabs_box.add_css_class("eon-phone-tabs");
    tabs_box.set_halign(Align::Center);

    let tab_dial = Button::with_label(tr("Dialer", "Набір номера"));
    tab_dial.add_css_class("eon-phone-tab");
    tab_dial.add_css_class("is-active");

    let tab_recents = Button::with_label(tr("History", "Історія"));
    tab_recents.add_css_class("eon-phone-tab");

    let tab_contacts = Button::with_label(tr("Contacts", "Контакти"));
    tab_contacts.add_css_class("eon-phone-tab");

    tabs_box.append(&tab_dial);
    tabs_box.append(&tab_recents);
    tabs_box.append(&tab_contacts);

    let handle = WindowHandle::new();
    handle.set_child(Some(&tabs_box));
    root.append(&handle);

    // 2. Live Active Call strip (appears only during an active/incoming call)
    let call_card = GtkBox::new(Orientation::Horizontal, 10);
    call_card.add_css_class("eon-phone-call-card");
    call_card.set_visible(false);

    let call_avatar_host = GtkBox::new(Orientation::Horizontal, 0);
    call_avatar_host.set_valign(Align::Center);
    let call_meta = GtkBox::new(Orientation::Vertical, 2);
    call_meta.set_hexpand(true);
    call_meta.set_valign(Align::Center);
    let call_name_lbl = Label::new(None);
    call_name_lbl.add_css_class("eon-phone-call-name");
    call_name_lbl.set_halign(Align::Start);
    call_name_lbl.set_ellipsize(pango::EllipsizeMode::End);
    let call_state_lbl = Label::new(None);
    call_state_lbl.add_css_class("eon-phone-call-state");
    call_state_lbl.set_halign(Align::Start);
    call_meta.append(&call_name_lbl);
    call_meta.append(&call_state_lbl);

    let call_answer_ic = Image::from_icon_name("call-start-symbolic");
    call_answer_ic.set_pixel_size(16);
    let call_answer_btn = Button::builder()
        .child(&call_answer_ic)
        .tooltip_text(tr("Answer on PC", "Відповісти з ПК"))
        .valign(Align::Center)
        .build();
    call_answer_btn.add_css_class("eon-phone-row-call");

    let call_mute_ic = Image::from_icon_name("microphone-sensitivity-high-symbolic");
    call_mute_ic.set_pixel_size(15);
    let call_mute_btn = Button::builder()
        .child(&call_mute_ic)
        .tooltip_text(tr("Mute / Unmute", "Мікрофон"))
        .valign(Align::Center)
        .build();
    call_mute_btn.add_css_class("eon-phone-icon-btn");

    let call_hangup_ic = Image::from_icon_name("call-stop-symbolic");
    call_hangup_ic.set_pixel_size(16);
    let call_hangup_btn = Button::builder()
        .child(&call_hangup_ic)
        .tooltip_text(tr("Hang up", "Завершити"))
        .valign(Align::Center)
        .build();
    call_hangup_btn.add_css_class("eon-phone-hangup-btn");

    call_card.append(&call_avatar_host);
    call_card.append(&call_meta);
    call_card.append(&call_answer_btn);
    call_card.append(&call_mute_btn);
    call_card.append(&call_hangup_btn);
    root.append(&call_card);

    let stack = Stack::new();
    stack.set_transition_type(StackTransitionType::Crossfade);
    stack.set_transition_duration(140);
    stack.set_vexpand(true);
    root.append(&stack);

    let connected_dev_id: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
    let active_call_ref: Rc<RefCell<Option<ActiveCallState>>> = Rc::new(RefCell::new(None));
    let audio_on_laptop = Rc::new(Cell::new(true));

    // --- Tab 1: Dialpad (Sailfish one-handed bottom-aligned airy layout) ---
    let dial_page = GtkBox::new(Orientation::Vertical, 6);
    dial_page.set_vexpand(true);
    dial_page.set_margin_bottom(14);

    // Open Ambience breathing space above number input (just like Sailfish OS)
    let top_spacer = GtkBox::new(Orientation::Vertical, 0);
    top_spacer.set_vexpand(true);
    dial_page.append(&top_spacer);

    let num_wrap = GtkBox::new(Orientation::Horizontal, 4);
    num_wrap.add_css_class("eon-phone-number-wrap");
    let number_entry = Entry::builder()
        .placeholder_text(tr("Enter phone number", "Введіть номер телефону"))
        .hexpand(true)
        .xalign(0.5)
        .build();
    number_entry.add_css_class("eon-phone-number-entry");

    let back_ic = Image::from_icon_name("edit-clear-symbolic");
    back_ic.set_pixel_size(16);
    let back_btn = Button::builder()
        .child(&back_ic)
        .tooltip_text(tr("Backspace", "Стерти"))
        .valign(Align::Center)
        .visible(false)
        .build();
    back_btn.add_css_class("eon-phone-icon-btn");
    {
        let bb = back_btn.clone();
        number_entry.connect_changed(move |e| {
            let has = !e.text().is_empty();
            bb.set_visible(has);
            if has {
                e.add_css_class("has-number");
            } else {
                e.remove_css_class("has-number");
            }
        });
    }
    {
        let ne = number_entry.clone();
        back_btn.connect_clicked(move |_| {
            let mut txt = ne.text().to_string();
            txt.pop();
            ne.set_text(&txt);
            ne.set_position(-1);
        });
    }
    num_wrap.append(&number_entry);
    num_wrap.append(&back_btn);
    dial_page.append(&num_wrap);

    let grid = Grid::new();
    grid.set_row_spacing(6);
    grid.set_column_spacing(18);
    grid.set_halign(Align::Center);

    let pause_sub = tr("Pause", "Пауза");
    let keys: [(&str, &str, i32, i32); 12] = [
        ("1", "oo", 0, 0),
        ("2", "abc", 1, 0),
        ("3", "def", 2, 0),
        ("4", "ghi", 0, 1),
        ("5", "jkl", 1, 1),
        ("6", "mno", 2, 1),
        ("7", "pqrs", 0, 2),
        ("8", "tuv", 1, 2),
        ("9", "wxyz", 2, 2),
        ("*", pause_sub, 0, 3),
        ("0", "+", 1, 3),
        ("#", "", 2, 3),
    ];

    for (digit, sub, col, row) in keys {
        let inner = GtkBox::new(Orientation::Vertical, 0);
        inner.set_halign(Align::Center);
        inner.set_valign(Align::Center);
        let d_lbl = Label::new(Some(digit));
        d_lbl.add_css_class("eon-phone-key-digit");
        inner.append(&d_lbl);
        if !sub.is_empty() {
            let s_lbl = Label::new(Some(sub));
            s_lbl.add_css_class("eon-phone-key-sub");
            inner.append(&s_lbl);
        }
        let btn = Button::builder().child(&inner).build();
        btn.add_css_class("eon-phone-key");
        let ne = number_entry.clone();
        let d_str = digit.to_string();
        btn.connect_clicked(move |_| {
            let cur = ne.text().to_string();
            let next = if d_str == "0" && cur.is_empty() {
                "+".to_string()
            } else {
                format!("{cur}{d_str}")
            };
            ne.set_text(&next);
            ne.set_position(-1);
        });
        grid.attach(&btn, col, row, 1, 1);
    }
    dial_page.append(&grid);

    // Sailfish frosted Call pill button ("Подзвонити")
    let dial_btn = Button::with_label(tr("Call", "Подзвонити"));
    dial_btn.set_halign(Align::Center);
    dial_btn.add_css_class("eon-phone-dial-btn");
    {
        let ne = number_entry.clone();
        let dev = Rc::clone(&connected_dev_id);
        let aol = Rc::clone(&audio_on_laptop);
        dial_btn.connect_clicked(move |_| {
            dial_number(&dev.borrow(), &ne.text(), aol.get());
        });
    }
    {
        let dev = Rc::clone(&connected_dev_id);
        let aol = Rc::clone(&audio_on_laptop);
        number_entry.connect_activate(move |ne| {
            dial_number(&dev.borrow(), &ne.text(), aol.get());
        });
    }
    dial_page.append(&dial_btn);

    // Subtle single-line footer: audio route toggle + connected phone status + sync
    let footer_row = GtkBox::new(Orientation::Horizontal, 8);
    footer_row.set_halign(Align::Center);
    footer_row.set_margin_top(6);

    let route_btn = Button::with_label(tr("Laptop (Bluetooth)", "Ноутбук (Bluetooth)"));
    route_btn.add_css_class("eon-phone-route-btn");
    route_btn.add_css_class("is-laptop");
    {
        let aol = Rc::clone(&audio_on_laptop);
        let ac = Rc::clone(&active_call_ref);
        route_btn.connect_clicked(move |b| {
            let next = !aol.get();
            aol.set(next);
            if next {
                b.add_css_class("is-laptop");
                b.set_label(tr("Laptop (Bluetooth)", "Ноутбук (Bluetooth)"));
            } else {
                b.remove_css_class("is-laptop");
                b.set_label(tr("Phone speaker", "Телефон"));
            }
            if ac.borrow().is_some() {
                let flag = if next { "1" } else { "0" };
                ipc::send(ipc::SOCK_CONNECT, &format!("call-audio:{flag}"));
            }
        });
    }

    let status_pill = Label::new(Some(tr("Disconnected", "Не підключено")));
    status_pill.add_css_class("eon-phone-status-pill");
    status_pill.set_valign(Align::Center);

    let sync_icon = Image::from_icon_name("view-refresh-symbolic");
    sync_icon.set_pixel_size(12);
    let sync_btn = Button::builder()
        .child(&sync_icon)
        .tooltip_text(tr("Sync contacts & history", "Оновити контакти й історію"))
        .valign(Align::Center)
        .build();
    sync_btn.add_css_class("eon-phone-icon-btn");
    sync_btn.connect_clicked(|_| ipc::send(ipc::SOCK_CONNECT, "sync-phone"));

    footer_row.append(&route_btn);
    footer_row.append(&status_pill);
    footer_row.append(&sync_btn);
    dial_page.append(&footer_row);
    stack.add_named(&dial_page, Some("dial"));

    // --- Tab 2: Recents ---
    let recents_list = GtkBox::new(Orientation::Vertical, 6);
    recents_list.set_margin_start(14);
    recents_list.set_margin_end(14);
    recents_list.set_margin_top(6);
    recents_list.set_margin_bottom(12);
    let recents_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .child(&recents_list)
        .build();
    stack.add_named(&recents_scroll, Some("recents"));

    // --- Tab 3: Contacts ---
    let contacts_page = GtkBox::new(Orientation::Vertical, 6);
    let search_entry = Entry::builder()
        .placeholder_text(tr("Search contacts...", "Пошук контактів..."))
        .build();
    search_entry.add_css_class("eon-phone-search");
    contacts_page.append(&search_entry);

    let contacts_list = GtkBox::new(Orientation::Vertical, 6);
    contacts_list.set_margin_start(14);
    contacts_list.set_margin_end(14);
    contacts_list.set_margin_top(4);
    contacts_list.set_margin_bottom(12);
    let contacts_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .child(&contacts_list)
        .build();
    contacts_page.append(&contacts_scroll);
    stack.add_named(&contacts_page, Some("contacts"));

    // Wire tab switching
    let all_tabs = [tab_dial.clone(), tab_recents.clone(), tab_contacts.clone()];
    for (btn, name) in [
        (tab_dial.clone(), "dial"),
        (tab_recents.clone(), "recents"),
        (tab_contacts.clone(), "contacts"),
    ] {
        let st = stack.clone();
        let tabs_c = all_tabs.clone();
        btn.connect_clicked(move |clicked| {
            st.set_visible_child_name(name);
            for t in &tabs_c {
                t.remove_css_class("is-active");
            }
            clicked.add_css_class("is-active");
        });
    }

    // Wire active call card buttons
    {
        let ac = Rc::clone(&active_call_ref);
        call_answer_btn.connect_clicked(move |_| {
            if let Some(c) = ac.borrow().as_ref() {
                ipc::send(
                    ipc::SOCK_CONNECT,
                    &format!("call:answer-laptop:{}:{}", c.device_id, c.call_id),
                );
            }
        });
    }
    {
        let ac = Rc::clone(&active_call_ref);
        call_mute_btn.connect_clicked(move |_| {
            if let Some(c) = ac.borrow().as_ref() {
                let act = if c.muted { "unmute" } else { "mute" };
                ipc::send(
                    ipc::SOCK_CONNECT,
                    &format!("call:{act}:{}:{}", c.device_id, c.call_id),
                );
            }
        });
    }
    {
        let ac = Rc::clone(&active_call_ref);
        call_hangup_btn.connect_clicked(move |_| {
            if let Some(c) = ac.borrow().as_ref() {
                let act = if c.state == "ringing" {
                    "reject"
                } else {
                    "hangup"
                };
                ipc::send(
                    ipc::SOCK_CONNECT,
                    &format!("call:{act}:{}:{}", c.device_id, c.call_id),
                );
            }
        });
    }

    let cached_phone_data: Rc<RefCell<PhoneDataFile>> = Rc::new(RefCell::new(PhoneDataFile::default()));

    let render_recents = {
        let list = recents_list.clone();
        let dev = Rc::clone(&connected_dev_id);
        let aol = Rc::clone(&audio_on_laptop);
        move |entries: &[HistoryItem]| {
            while let Some(ch) = list.first_child() {
                list.remove(&ch);
            }
            if entries.is_empty() {
                let empty = Label::new(Some(tr(
                    "No recent calls synced yet.",
                    "Історія дзвінків поки порожня.",
                )));
                empty.add_css_class("eon-phone-empty");
                list.append(&empty);
                return;
            }
            for item in entries {
                let row = GtkBox::new(Orientation::Horizontal, 10);
                row.add_css_class("eon-phone-row");

                let who = item
                    .contact_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&item.number);
                row.append(&make_avatar_widget(who, item.avatar_path.as_deref(), 40));

                let meta = GtkBox::new(Orientation::Vertical, 2);
                meta.set_hexpand(true);
                meta.set_valign(Align::Center);
                let name_lbl = Label::new(Some(who));
                name_lbl.add_css_class("eon-phone-row-name");
                name_lbl.set_halign(Align::Start);
                name_lbl.set_ellipsize(pango::EllipsizeMode::End);

                let (dir_txt, dir_cls) = match item.direction.as_str() {
                    "missed" => (tr("↙ Missed", "↙ Пропущений"), "eon-phone-dir-missed"),
                    "outgoing" => (tr("↗ Outgoing", "↗ Вихідний"), "eon-phone-dir-outgoing"),
                    _ => (tr("↘ Incoming", "↘ Вхідний"), "eon-phone-dir-incoming"),
                };
                let dur = format_duration(item.duration_secs);
                let sub_text = if dur.is_empty() {
                    format!("{dir_txt} · {}", item.number)
                } else {
                    format!("{dir_txt} ({dur}) · {}", item.number)
                };
                let sub_lbl = Label::new(Some(&sub_text));
                sub_lbl.add_css_class("eon-phone-row-sub");
                sub_lbl.add_css_class(dir_cls);
                sub_lbl.set_halign(Align::Start);
                sub_lbl.set_ellipsize(pango::EllipsizeMode::End);

                meta.append(&name_lbl);
                meta.append(&sub_lbl);
                row.append(&meta);

                let ic = Image::from_icon_name("call-start-symbolic");
                ic.set_pixel_size(15);
                let cbtn = Button::builder()
                    .child(&ic)
                    .tooltip_text(tr("Call back", "Передзвонити"))
                    .valign(Align::Center)
                    .build();
                cbtn.add_css_class("eon-phone-row-call");
                let num_c = item.number.clone();
                let dev_c = Rc::clone(&dev);
                let aol_c = Rc::clone(&aol);
                cbtn.connect_clicked(move |_| dial_number(&dev_c.borrow(), &num_c, aol_c.get()));
                row.append(&cbtn);

                list.append(&row);
            }
        }
    };

    let render_contacts: Rc<dyn Fn(&[ContactItem], &str)> = {
        let list = contacts_list.clone();
        let dev = Rc::clone(&connected_dev_id);
        let aol = Rc::clone(&audio_on_laptop);
        Rc::new(move |contacts: &[ContactItem], query: &str| {
            while let Some(ch) = list.first_child() {
                list.remove(&ch);
            }
            let q = query.trim().to_lowercase();
            let filtered: Vec<&ContactItem> = contacts
                .iter()
                .filter(|c| {
                    q.is_empty()
                        || c.name.to_lowercase().contains(&q)
                        || c.number.to_lowercase().contains(&q)
                })
                .collect();
            if filtered.is_empty() {
                let msg = if contacts.is_empty() {
                    tr(
                        "Connect your Sailfish OS phone to sync contacts.",
                        "Підключіть телефон Sailfish OS для синхронізації контактів.",
                    )
                } else {
                    tr("No matching contacts.", "Контактів не знайдено.")
                };
                let empty = Label::new(Some(msg));
                empty.add_css_class("eon-phone-empty");
                list.append(&empty);
                return;
            }
            for item in filtered {
                let row = GtkBox::new(Orientation::Horizontal, 10);
                row.add_css_class("eon-phone-row");
                row.append(&make_avatar_widget(
                    &item.name,
                    item.avatar_path.as_deref(),
                    40,
                ));

                let meta = GtkBox::new(Orientation::Vertical, 2);
                meta.set_hexpand(true);
                meta.set_valign(Align::Center);
                let name_lbl = Label::new(Some(&item.name));
                name_lbl.add_css_class("eon-phone-row-name");
                name_lbl.set_halign(Align::Start);
                name_lbl.set_ellipsize(pango::EllipsizeMode::End);
                let sub_lbl = Label::new(Some(&item.number));
                sub_lbl.add_css_class("eon-phone-row-sub");
                sub_lbl.set_halign(Align::Start);
                meta.append(&name_lbl);
                meta.append(&sub_lbl);
                row.append(&meta);

                let ic = Image::from_icon_name("call-start-symbolic");
                ic.set_pixel_size(15);
                let cbtn = Button::builder()
                    .child(&ic)
                    .tooltip_text(tr("Call", "Подзвонити"))
                    .valign(Align::Center)
                    .build();
                cbtn.add_css_class("eon-phone-row-call");
                let num_c = item.number.clone();
                let dev_c = Rc::clone(&dev);
                let aol_c = Rc::clone(&aol);
                cbtn.connect_clicked(move |_| dial_number(&dev_c.borrow(), &num_c, aol_c.get()));
                row.append(&cbtn);

                list.append(&row);
            }
        })
    };

    {
        let rc_contacts = Rc::clone(&render_contacts);
        let data_ref = Rc::clone(&cached_phone_data);
        search_entry.connect_changed(move |e| {
            rc_contacts(&data_ref.borrow().contacts, &e.text());
        });
    }

    let refresh_all = {
        let status_pill = status_pill.clone();
        let dial_btn = dial_btn.clone();
        let connected_dev_id = Rc::clone(&connected_dev_id);
        let active_call_ref = Rc::clone(&active_call_ref);
        let call_card = call_card.clone();
        let call_avatar_host = call_avatar_host.clone();
        let call_name_lbl = call_name_lbl.clone();
        let call_state_lbl = call_state_lbl.clone();
        let call_answer_btn = call_answer_btn.clone();
        let call_mute_btn = call_mute_btn.clone();
        let call_mute_ic = call_mute_ic.clone();
        let cached_phone_data = Rc::clone(&cached_phone_data);
        let search_entry = search_entry.clone();
        let render_contacts = Rc::clone(&render_contacts);
        let last_call_sig: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));

        move |force_lists: bool| {
            if let Some(st) = read_connect_state() {
                if let Some(dev) = st.devices.iter().find(|d| d.connected) {
                    *connected_dev_id.borrow_mut() = dev.device_id.clone();
                    let label = match dev.battery_pct {
                        Some(p) => format!("{} · {p}%", dev.device_name),
                        None => dev.device_name.clone(),
                    };
                    status_pill.set_text(&label);
                    status_pill.add_css_class("is-connected");
                    dial_btn.set_sensitive(true);
                } else {
                    connected_dev_id.borrow_mut().clear();
                    status_pill.set_text(tr("Phone offline", "Телефон не підключено"));
                    status_pill.remove_css_class("is-connected");
                    dial_btn.set_sensitive(false);
                }

                *active_call_ref.borrow_mut() = st.active_call.clone();
                match st.active_call {
                    Some(c) => {
                        let sig = format!(
                            "{}|{}|{}|{:?}|{}",
                            c.call_id, c.state, c.muted, c.avatar_path, c.audio_on_laptop
                        );
                        if *last_call_sig.borrow() != sig {
                            *last_call_sig.borrow_mut() = sig;
                            let who = c
                                .contact_name
                                .as_deref()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(&c.number);
                            while let Some(ch) = call_avatar_host.first_child() {
                                call_avatar_host.remove(&ch);
                            }
                            call_avatar_host.append(&make_avatar_widget(
                                who,
                                c.avatar_path.as_deref(),
                                44,
                            ));
                            call_name_lbl.set_text(who);
                            let st_lbl = match c.state.as_str() {
                                "ringing" => tr("Incoming call...", "Вхідний дзвінок..."),
                                "dialing" => tr("Dialing...", "Виклик..."),
                                "active" if c.audio_on_laptop => {
                                    tr("On call · Laptop Audio", "Розмова · Ноутбук")
                                }
                                "active" => tr("On call · Phone", "Розмова · Телефон"),
                                _ => &c.device_name,
                            };
                            call_state_lbl.set_text(st_lbl);
                            let ringing = c.state == "ringing";
                            call_answer_btn.set_visible(ringing);
                            call_mute_btn.set_visible(!ringing);
                            call_mute_ic.set_icon_name(Some(if c.muted {
                                "microphone-disabled-symbolic"
                            } else {
                                "microphone-sensitivity-high-symbolic"
                            }));
                        }
                        call_card.set_visible(true);
                    }
                    None => {
                        last_call_sig.borrow_mut().clear();
                        call_card.set_visible(false);
                    }
                }
            } else {
                connected_dev_id.borrow_mut().clear();
                status_pill.set_text(tr("Phone offline", "Телефон не підключено"));
                status_pill.remove_css_class("is-connected");
                dial_btn.set_sensitive(false);
                call_card.set_visible(false);
            }

            let latest = read_phone_data();
            if force_lists || *cached_phone_data.borrow() != latest {
                *cached_phone_data.borrow_mut() = latest.clone();
                render_recents(&latest.history);
                render_contacts(&latest.contacts, &search_entry.text());
            }
        }
    };

    refresh_all(true);
    glib::timeout_add_local(std::time::Duration::from_millis(1200), move || {
        refresh_all(false);
        glib::ControlFlow::Continue
    });

    window.set_content(Some(&root));
    window.present();
}

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run()
}
