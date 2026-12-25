pub mod admin;
pub mod hardware;
pub mod network;
pub mod personal;
pub mod phone;

use std::env;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Label, Orientation, Switch, Widget};

pub fn xdg_config_home() -> PathBuf {
    env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let home = env::var("HOME").unwrap_or_else(|_| "/root".to_string());
            PathBuf::from(home).join(".config")
        })
}

pub fn run_cmd(prog: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        None
    }
}

pub fn run_cmd_status(prog: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{prog}: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() {
        Ok(stdout)
    } else if !stderr.is_empty() {
        Err(stderr)
    } else if !stdout.is_empty() {
        Err(stdout)
    } else {
        Err(format!("{prog} exited with {}", out.status))
    }
}

pub fn spawn_detached(prog: &str, args: &[&str]) {
    let _ = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn gsettings_get(schema: &str, key: &str) -> Option<String> {
    let raw = run_cmd("gsettings", &["get", schema, key])?;
    Some(raw.trim().trim_matches('\'').to_string())
}

pub fn gsettings_set(schema: &str, key: &str, value: &str) {
    let _ = Command::new("gsettings")
        .args(["set", schema, key, value])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

use crate::i18n::{tr, tr_opt};

pub fn make_group_title(text: &str) -> Label {
    let lbl = Label::new(Some(tr(text)));
    lbl.add_css_class("eon-group-title");
    lbl.set_halign(Align::Start);
    lbl
}

pub fn make_card(rows: Vec<GtkBox>) -> GtkBox {
    let card = GtkBox::new(Orientation::Vertical, 0);
    card.add_css_class("eon-card");
    for (idx, row) in rows.into_iter().enumerate() {
        if idx > 0 {
            let sep = GtkBox::new(Orientation::Horizontal, 0);
            sep.add_css_class("eon-row-sep");
            card.append(&sep);
        }
        card.append(&row);
    }
    card
}

pub fn make_row_with_widget(title: &str, subtitle: Option<&str>, trailing: &impl IsA<Widget>) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 14);
    row.add_css_class("eon-row");
    row.set_valign(Align::Center);

    let text_col = GtkBox::new(Orientation::Vertical, 2);
    text_col.set_hexpand(true);
    text_col.set_valign(Align::Center);

    let t = Label::new(Some(tr(title)));
    t.add_css_class("eon-row-title");
    t.set_halign(Align::Start);
    t.set_wrap(true);
    text_col.append(&t);

    if let Some(sub) = tr_opt(subtitle)
        && !sub.is_empty()
    {
        let s = Label::new(Some(sub));
        s.add_css_class("eon-row-sub");
        s.set_halign(Align::Start);
        s.set_wrap(true);
        text_col.append(&s);
    }

    row.append(&text_col);
    trailing.set_valign(Align::Center);
    row.append(trailing);
    row
}

pub fn make_switch_row<F>(title: &str, subtitle: Option<&str>, initial: bool, on_toggle: F) -> GtkBox
where
    F: Fn(bool) + 'static,
{
    let sw = Switch::new();
    sw.set_active(initial);
    sw.set_valign(Align::Center);
    sw.connect_state_set(move |_, active| {
        on_toggle(active);
        gtk4::glib::Propagation::Proceed
    });
    make_row_with_widget(title, subtitle, &sw)
}

pub fn make_info_row(title: &str, value: &str) -> GtkBox {
    let val = Label::new(Some(value));
    val.add_css_class("eon-row-sub");
    val.set_halign(Align::End);
    val.set_selectable(true);
    make_row_with_widget(title, None, &val)
}

pub fn make_page_container() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 6);
    page.add_css_class("eon-panel-page");
    page.set_hexpand(true);
    page
}
