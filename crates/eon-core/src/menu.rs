//! Shared Frosted Glass right-click context menu popover for EON Dock & EON Drawer.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Align, Button, Image, Label, Orientation, Popover, PositionType, Separator};

pub struct ContextMenuItem {
    pub label: String,
    pub icon: &'static str,
    pub destructive: bool,
    pub separator_before: bool,
    pub on_click: Box<dyn Fn()>,
}

impl ContextMenuItem {
    pub fn new(
        label: impl Into<String>,
        icon: &'static str,
        on_click: impl Fn() + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            icon,
            destructive: false,
            separator_before: false,
            on_click: Box::new(on_click),
        }
    }

    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    pub fn with_separator(mut self) -> Self {
        self.separator_before = true;
        self
    }
}

pub fn show_context_menu(
    anchor: &impl IsA<gtk4::Widget>,
    title: &str,
    position: PositionType,
    items: Vec<ContextMenuItem>,
) {
    show_context_menu_inner(anchor, None, title, position, items);
}

pub fn show_context_menu_at(
    anchor: &impl IsA<gtk4::Widget>,
    x: i32,
    y: i32,
    title: &str,
    items: Vec<ContextMenuItem>,
) {
    let rect = gtk4::gdk::Rectangle::new(x, y, 1, 1);
    show_context_menu_inner(anchor, Some(rect), title, PositionType::Bottom, items);
}

fn show_context_menu_inner(
    anchor: &impl IsA<gtk4::Widget>,
    pointing_to: Option<gtk4::gdk::Rectangle>,
    title: &str,
    position: PositionType,
    items: Vec<ContextMenuItem>,
) {
    let popover = Popover::new();
    popover.add_css_class("eon-context-menu");
    popover.set_has_arrow(false);
    popover.set_autohide(true);
    popover.set_position(position);
    if let Some(rect) = pointing_to {
        popover.set_pointing_to(Some(&rect));
        popover.set_halign(Align::Start);
    } else if position == PositionType::Right {
        popover.set_offset(8, 0);
    }
    popover.set_parent(anchor);

    let list = gtk4::Box::new(Orientation::Vertical, 2);
    list.add_css_class("eon-ctx-box");

    if !title.trim().is_empty() {
        let header = Label::new(Some(title.trim()));
        header.add_css_class("eon-ctx-header");
        header.set_halign(Align::Start);
        header.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        header.set_max_width_chars(22);
        list.append(&header);

        let sep = Separator::new(Orientation::Horizontal);
        sep.add_css_class("eon-ctx-sep");
        list.append(&sep);
    }

    for item in items {
        if item.separator_before {
            let sep = Separator::new(Orientation::Horizontal);
            sep.add_css_class("eon-ctx-sep");
            list.append(&sep);
        }

        let row = gtk4::Box::new(Orientation::Horizontal, 8);
        row.set_halign(Align::Start);

        let icon = Image::from_icon_name(item.icon);
        icon.set_pixel_size(14);
        icon.add_css_class("eon-ctx-icon");

        let lbl = Label::new(Some(&item.label));
        lbl.add_css_class("eon-ctx-label");
        lbl.set_halign(Align::Start);

        row.append(&icon);
        row.append(&lbl);

        let btn = Button::builder()
            .child(&row)
            .has_frame(false)
            .hexpand(true)
            .build();
        btn.add_css_class("eon-ctx-item");
        if item.destructive {
            btn.add_css_class("is-destructive");
        }

        let pop_ref = popover.clone();
        let cb = item.on_click;
        btn.connect_clicked(move |_| {
            pop_ref.popdown();
            cb();
        });

        list.append(&btn);
    }

    popover.set_child(Some(&list));

    let pop_cleanup = popover.clone();
    popover.connect_closed(move |_| {
        let p = pop_cleanup.clone();
        glib::idle_add_local_once(move || {
            p.unparent();
        });
    });

    popover.popup();
}
