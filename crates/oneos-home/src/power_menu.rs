//! Frosted-glass Power Menu popover anchored beneath the top-right power button on OneOS Home.

use eon_core::telemetry;
use gtk4::prelude::*;
use gtk4::{Align, Button, Image, Label, Orientation, Revealer, RevealerTransitionType};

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

#[derive(Clone)]
pub struct PowerMenuBox {
    revealer: Revealer,
    container: gtk4::Box,
}

impl PowerMenuBox {
    pub fn new() -> Self {
        let uk = is_ukrainian();
        let container = gtk4::Box::new(Orientation::Vertical, 4);
        container.add_css_class("oneos-power-menu");
        container.set_halign(Align::End);
        container.set_valign(Align::Start);

        let revealer = Revealer::builder()
            .transition_type(RevealerTransitionType::SlideLeft)
            .transition_duration(220)
            .reveal_child(false)
            .halign(Align::End)
            .valign(Align::Start)
            .margin_top(50)
            .margin_end(18)
            .child(&container)
            .build();

        let make_row = |icon_name: &str, text: &str, danger: bool, action: fn()| {
            let icon = Image::from_icon_name(icon_name);
            icon.set_pixel_size(15);
            icon.add_css_class("oneos-power-item-icon");

            let label = Label::new(Some(text));
            label.set_halign(Align::Start);
            label.set_hexpand(true);
            label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

            let row = gtk4::Box::new(Orientation::Horizontal, 8);
            row.append(&icon);
            row.append(&label);

            let btn = Button::builder()
                .child(&row)
                .has_frame(false)
                .build();
            btn.add_css_class("oneos-power-item");
            if danger {
                btn.add_css_class("is-danger");
            }

            let rev_c = revealer.clone();
            btn.connect_clicked(move |_| {
                rev_c.set_reveal_child(false);
                action();
            });
            btn
        };

        let power_off = make_row(
            "system-shutdown-symbolic",
            if uk { "Вимкнути" } else { "Power Off" },
            true,
            telemetry::run_power_shutdown,
        );
        let restart = make_row(
            "system-reboot-symbolic",
            if uk { "Перезавантажити" } else { "Restart" },
            false,
            telemetry::run_power_reboot,
        );
        let suspend = make_row(
            "weather-clear-night-symbolic",
            if uk { "Сон" } else { "Suspend" },
            false,
            telemetry::run_power_suspend,
        );
        let logout = make_row(
            "system-log-out-symbolic",
            if uk { "Вийти" } else { "Log Out" },
            false,
            telemetry::run_power_logout,
        );

        let sep = gtk4::Separator::new(Orientation::Horizontal);
        sep.add_css_class("oneos-menu-sep");

        container.append(&power_off);
        container.append(&restart);
        container.append(&sep);
        container.append(&suspend);
        container.append(&logout);

        Self { revealer, container }
    }

    pub fn align_to_cluster(&self, width: i32, margin_end: i32, margin_top: i32) {
        self.container.set_size_request(width, -1);
        self.revealer.set_margin_end(margin_end);
        self.revealer.set_margin_top(margin_top);
    }

    pub fn widget(&self) -> &Revealer {
        &self.revealer
    }

    pub fn is_revealed(&self) -> bool {
        self.revealer.reveals_child()
    }

    pub fn set_revealed(&self, revealed: bool) {
        self.revealer.set_reveal_child(revealed);
    }

    pub fn toggle(&self) {
        let next = !self.revealer.reveals_child();
        self.revealer.set_reveal_child(next);
    }

    pub fn set_visible(&self, visible: bool) {
        if !visible {
            self.revealer.set_reveal_child(false);
        }
        self.revealer.set_visible(visible);
    }
}
