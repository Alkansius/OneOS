//! Right hero frame inside the unified OneOS dashboard card:
//!   1. Interactive / Call Notification (`actions.len() >= 2`, e.g. Answer / Decline)
//!   2. Active MPRIS Media Player (EON Music / Chromium / Spotify)
//!   3. Standard App / System Notification
//!   4. Live Weather card (always available at the end of the vertical dot rail)
//!
//! Layout: darker nested frosted card (`oneos-hero-inner-card`) + vertical pagination dots rail
//! along the right edge (`oneos-hero-dots`), supporting click and vertical wheel scrolling.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use eon_core::pins;
use eon_core::toplevel::{ToplevelClient, ToplevelCmd, ToplevelInfo};
use gtk4::gdk::Texture;
use gtk4::gdk_pixbuf::{InterpType, Pixbuf};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Button, ContentFit, EventControllerScroll, EventControllerScrollFlags,
    EventSequenceState, GestureClick, Image, Label, Orientation, Overflow, Overlay, Picture,
    Stack, StackTransitionType, pango,
};

use crate::mpris::{self, MediaState};
use crate::notif_dbus::{self, NotifItem};
use crate::weather::{self, WeatherState};

const MAX_NOTIFS: usize = 30;
const HERO_VISUAL_SIZE: i32 = 92;
const MAX_VISIBLE_DOTS: usize = 6;

fn load_square_cover_texture(path: &str, size: i32) -> Option<Texture> {
    let pb = Pixbuf::from_file(path).ok()?;
    let w = pb.width();
    let h = pb.height();
    let side = w.min(h).max(1);
    let x = (w - side) / 2;
    let y = (h - side) / 2;
    let cropped = pb.new_subpixbuf(x, y, side, side);
    let scaled = cropped.scale_simple(size, size, InterpType::Bilinear)?;
    Some(Texture::for_pixbuf(&scaled))
}

#[derive(Clone)]
enum HeroItem {
    Notif(NotifItem),
    Media(MediaState),
    Weather(WeatherState),
}

#[derive(Clone)]
pub struct RightFrameBox {
    root: gtk4::Box,
    content_stack: Stack,
    slot_flip: Rc<Cell<bool>>,
    dismiss_btn: Button,
    dots_box: gtk4::Box,
    notifs: Rc<RefCell<Vec<NotifItem>>>,
    media: Rc<RefCell<Option<MediaState>>>,
    weather: Rc<RefCell<Option<WeatherState>>>,
    active_index: Rc<Cell<usize>>,
    rendered_key: Rc<RefCell<String>>,
    tracker: Option<ToplevelClient>,
    latest_wins: Rc<RefCell<Vec<ToplevelInfo>>>,
}

impl RightFrameBox {
    pub fn new(
        tracker: Option<ToplevelClient>,
        latest_wins: Rc<RefCell<Vec<ToplevelInfo>>>,
    ) -> Self {
        let content_stack = Stack::new();
        content_stack.set_hexpand(true);
        content_stack.set_vexpand(true);
        content_stack.set_valign(Align::Fill);
        content_stack.set_halign(Align::Fill);
        content_stack.set_vhomogeneous(false);
        content_stack.set_hhomogeneous(false);
        content_stack.set_transition_duration(240);
        content_stack.set_transition_type(StackTransitionType::Crossfade);

        let dismiss_ic = Image::from_icon_name("window-close-symbolic");
        dismiss_ic.set_pixel_size(12);
        let dismiss_btn = Button::builder()
            .child(&dismiss_ic)
            .tooltip_text("Dismiss")
            .has_frame(false)
            .halign(Align::End)
            .valign(Align::Start)
            .build();
        dismiss_btn.add_css_class("oneos-hero-corner-btn");
        dismiss_btn.set_visible(false);

        let card_overlay = Overlay::new();
        card_overlay.add_css_class("oneos-hero-inner-card");
        card_overlay.set_hexpand(true);
        card_overlay.set_vexpand(true);
        card_overlay.set_child(Some(&content_stack));
        card_overlay.add_overlay(&dismiss_btn);

        let dots_box = gtk4::Box::new(Orientation::Vertical, 7);
        dots_box.add_css_class("oneos-hero-dots");
        dots_box.set_halign(Align::Center);
        dots_box.set_valign(Align::Center);
        dots_box.set_visible(false);

        let root = gtk4::Box::new(Orientation::Horizontal, 8);
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_valign(Align::Fill);
        root.append(&card_overlay);
        root.append(&dots_box);

        let this = Self {
            root,
            content_stack,
            slot_flip: Rc::new(Cell::new(false)),
            dismiss_btn,
            dots_box,
            notifs: Rc::new(RefCell::new(Vec::new())),
            media: Rc::new(RefCell::new(None)),
            weather: Rc::new(RefCell::new(None)),
            active_index: Rc::new(Cell::new(0)),
            rendered_key: Rc::new(RefCell::new(String::new())),
            tracker,
            latest_wins,
        };

        let me_d = this.clone();
        this.dismiss_btn.connect_clicked(move |_| {
            let items = me_d.items();
            let idx = me_d.active_index.get().min(items.len().saturating_sub(1));
            if let Some(HeroItem::Notif(item)) = items.get(idx) {
                me_d.dismiss_notif(&item.id, item.dbus_id, 2);
            }
        });

        let scroll = EventControllerScroll::new(EventControllerScrollFlags::VERTICAL);
        let me_s = this.clone();
        scroll.connect_scroll(move |_, _, dy| {
            let len = me_s.items().len();
            if len > 1 {
                let cur = me_s.active_index.get().min(len - 1);
                if dy > 0.0 {
                    me_s.active_index.set((cur + 1) % len);
                    me_s.render_with_transition(true, StackTransitionType::SlideUp);
                } else if dy < 0.0 {
                    me_s.active_index.set((cur + len - 1) % len);
                    me_s.render_with_transition(true, StackTransitionType::SlideDown);
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        card_overlay.add_controller(scroll);

        this.refresh_media();
        this.render(true);
        this
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn start_services(&self) {
        let me_add = self.clone();
        let me_del = self.clone();
        notif_dbus::start_dbus_server(
            move |item| {
                {
                    let mut list = me_add.notifs.borrow_mut();
                    list.retain(|existing| existing.id != item.id);
                    list.insert(0, item);
                    if list.len() > MAX_NOTIFS {
                        list.truncate(MAX_NOTIFS);
                    }
                }
                me_add.active_index.set(0);
                me_add.render(true);
            },
            move |id| {
                let changed = {
                    let mut list = me_del.notifs.borrow_mut();
                    let before = list.len();
                    list.retain(|n| n.id != id);
                    list.len() != before
                };
                if changed {
                    me_del.render(true);
                }
            },
        );

        let weather_rx = weather::spawn_weather_poller();
        let me_media = self.clone();
        glib::timeout_add_local(Duration::from_millis(1200), move || {
            let mut got_weather = false;
            while let Ok(w) = weather_rx.try_recv() {
                if *me_media.weather.borrow() != Some(w.clone()) {
                    *me_media.weather.borrow_mut() = Some(w);
                    got_weather = true;
                }
            }
            me_media.refresh_media();
            if got_weather {
                me_media.render(false);
            }
            glib::ControlFlow::Continue
        });
    }

    fn items(&self) -> Vec<HeroItem> {
        let mut out = Vec::new();
        for n in self.notifs.borrow().iter() {
            out.push(HeroItem::Notif(n.clone()));
        }
        if let Some(m) = self.media.borrow().clone() {
            out.push(HeroItem::Media(m));
        }
        if let Some(w) = self.weather.borrow().clone() {
            out.push(HeroItem::Weather(w));
        }
        out
    }

    fn rebuild_dots(&self, total: usize, active_idx: usize) {
        while let Some(child) = self.dots_box.first_child() {
            self.dots_box.remove(&child);
        }
        let show = total > 1;
        self.dots_box.set_visible(show);
        if !show {
            return;
        }
        let shown = total.min(MAX_VISIBLE_DOTS);
        let active_dot = if total <= MAX_VISIBLE_DOTS {
            active_idx
        } else {
            ((active_idx * (shown - 1)) / (total - 1)).min(shown - 1)
        };
        for i in 0..shown {
            let target_idx = if total <= MAX_VISIBLE_DOTS {
                i
            } else {
                (i * (total - 1)) / (shown - 1)
            };
            let dot = Button::new();
            dot.set_has_frame(false);
            dot.add_css_class("oneos-hero-dot");
            if i == active_dot {
                dot.add_css_class("is-active");
            }
            dot.set_halign(Align::Center);
            dot.set_valign(Align::Center);
            let me = self.clone();
            dot.connect_clicked(move |_| {
                let cur = me.active_index.get();
                if cur == target_idx {
                    return;
                }
                let tr = if target_idx > cur {
                    StackTransitionType::SlideUp
                } else {
                    StackTransitionType::SlideDown
                };
                me.active_index.set(target_idx);
                me.render_with_transition(true, tr);
            });
            self.dots_box.append(&dot);
        }
    }

    fn refresh_media(&self) {
        let next = mpris::query_active();
        let changed = *self.media.borrow() != next;
        *self.media.borrow_mut() = next;
        if changed {
            self.render(false);
        }
    }

    fn dismiss_notif(&self, id: &str, dbus_id: Option<u32>, reason: u32) {
        {
            let mut list = self.notifs.borrow_mut();
            list.retain(|n| n.id != id);
        }
        if let Some(did) = dbus_id {
            notif_dbus::emit_closed(did, reason);
        }
        self.render(true);
    }

    fn activate_notif(&self, item: &NotifItem) {
        if let (Some(did), Some(action)) = (item.dbus_id, item.default_action.as_deref()) {
            notif_dbus::invoke_action(did, action);
        } else if let Some(ref tracker) = self.tracker {
            let hint = item.desktop_entry.as_deref().unwrap_or(item.app.as_str());
            let target_id = self
                .latest_wins
                .borrow()
                .iter()
                .find(|w| {
                    pins::matches_desktop_id(hint, &w.app_id)
                        || w.app_id.eq_ignore_ascii_case(hint.trim())
                })
                .map(|w| w.id);
            if let Some(wid) = target_id {
                tracker.send(ToplevelCmd::Activate(wid));
            }
        }
        self.dismiss_notif(&item.id, item.dbus_id, 2);
    }

    fn item_key(item: &HeroItem, idx: usize, total: usize) -> String {
        match item {
            HeroItem::Notif(n) => format!(
                "n:{idx}/{total}:{}|{}|{}|{}|{}",
                n.id,
                n.title,
                n.body,
                n.avatar_path.as_deref().unwrap_or(""),
                n.actions.len()
            ),
            HeroItem::Media(m) => format!(
                "m:{idx}/{total}:{}|{}|{}|{}|{}|{}|{}",
                m.bus_name,
                m.title,
                m.artist,
                m.art_path.as_deref().unwrap_or(""),
                m.playing,
                m.can_prev,
                m.can_next
            ),
            HeroItem::Weather(w) => format!(
                "w:{idx}/{total}:{}|{}|{}|{}|{}|{}",
                w.city, w.temp_c, w.feels_c, w.humidity, w.wind_kmh, w.condition
            ),
        }
    }

    fn render(&self, force: bool) {
        self.render_with_transition(force, StackTransitionType::Crossfade);
    }

    fn make_page_box() -> gtk4::Box {
        let host = gtk4::Box::new(Orientation::Horizontal, 16);
        host.set_hexpand(true);
        host.set_vexpand(true);
        host.set_valign(Align::Center);
        host.set_halign(Align::Fill);
        host
    }

    fn push_page(&self, page: &gtk4::Box, transition: StackTransitionType) {
        let next_flip = !self.slot_flip.get();
        self.slot_flip.set(next_flip);
        let slot_name = if next_flip { "a" } else { "b" };
        if let Some(old) = self.content_stack.child_by_name(slot_name) {
            self.content_stack.remove(&old);
        }
        self.content_stack.add_named(page, Some(slot_name));
        self.content_stack.set_visible_child_full(slot_name, transition);
    }

    fn render_with_transition(&self, force: bool, transition: StackTransitionType) {
        let items = self.items();
        let total = items.len();
        if total == 0 {
            if !force && *self.rendered_key.borrow() == "idle" {
                return;
            }
            *self.rendered_key.borrow_mut() = "idle".to_string();
            let empty_page = Self::make_page_box();
            self.push_page(&empty_page, StackTransitionType::Crossfade);
            self.dismiss_btn.set_visible(false);
            self.dots_box.set_visible(false);
            return;
        }

        let idx = self.active_index.get().min(total - 1);
        self.active_index.set(idx);
        let active = &items[idx];
        let key = Self::item_key(active, idx, total);
        if !force && *self.rendered_key.borrow() == key {
            return;
        }
        *self.rendered_key.borrow_mut() = key;

        // Update dismiss button and vertical pagination dots rail
        let show_dismiss = matches!(active, HeroItem::Notif(_));
        self.dismiss_btn.set_visible(show_dismiss);
        self.rebuild_dots(total, idx);

        let page = Self::make_page_box();
        match active {
            HeroItem::Notif(item) => {
                if item.actions.len() >= 2 {
                    self.render_action_notif(&page, item.clone());
                } else {
                    self.render_standard_notif(&page, item.clone());
                }
            }
            HeroItem::Media(state) => self.render_media(&page, state.clone()),
            HeroItem::Weather(state) => self.render_weather(&page, state.clone()),
        }
        self.push_page(&page, transition);
    }

    fn build_visual_photo_or_icon(
        photo_path: Option<&str>,
        icon_name: &str,
        fallback_symbolic: bool,
    ) -> gtk4::Box {
        let box_w = gtk4::Box::new(Orientation::Vertical, 0);
        box_w.add_css_class("oneos-hero-visual");
        box_w.set_size_request(HERO_VISUAL_SIZE, HERO_VISUAL_SIZE);
        box_w.set_halign(Align::Start);
        box_w.set_valign(Align::Center);
        box_w.set_overflow(Overflow::Hidden);

        if let Some(path) = photo_path
            && Path::new(path).is_file()
            && let Some(tex) = load_square_cover_texture(path, HERO_VISUAL_SIZE)
        {
            let pic = Picture::for_paintable(&tex);
            pic.set_content_fit(ContentFit::Cover);
            pic.set_can_shrink(true);
            pic.set_size_request(HERO_VISUAL_SIZE, HERO_VISUAL_SIZE);
            box_w.append(&pic);
            return box_w;
        }

        box_w.add_css_class("oneos-hero-icon-well");
        let img = Image::from_icon_name(icon_name);
        img.set_pixel_size(if fallback_symbolic { 36 } else { 48 });
        img.set_halign(Align::Center);
        img.set_valign(Align::Center);
        img.set_vexpand(true);
        if fallback_symbolic {
            img.add_css_class("eon-cc-media-fallback");
        }
        box_w.append(&img);
        box_w
    }

    /// State 1: Call / Interactive notification with 2 centered action pills (Answer / Decline)
    fn render_action_notif(&self, host: &gtk4::Box, item: NotifItem) {
        let icon_name = item
            .icon
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("call-start-symbolic");
        let visual = Self::build_visual_photo_or_icon(
            item.avatar_path.as_deref(),
            icon_name,
            item.icon.is_none(),
        );

        let title_str = if !item.title.trim().is_empty() {
            item.title.as_str()
        } else {
            item.app.as_str()
        };
        let title = Label::new(Some(title_str));
        title.add_css_class("oneos-hero-title");
        title.set_halign(Align::Center);
        title.set_ellipsize(pango::EllipsizeMode::End);
        title.set_max_width_chars(24);

        let (key0, label0) = item.actions[0].clone();
        let (key1, label1) = item.actions[1].clone();

        let btn0 = Button::with_label(&label0);
        btn0.add_css_class("oneos-call-pill");
        btn0.add_css_class("oneos-call-pill-accept");
        let me0 = self.clone();
        let id0 = item.id.clone();
        let did0 = item.dbus_id;
        btn0.connect_clicked(move |_| {
            if let Some(d) = did0 {
                notif_dbus::invoke_action(d, &key0);
            }
            me0.dismiss_notif(&id0, did0, 2);
        });

        let btn1 = Button::with_label(&label1);
        btn1.add_css_class("oneos-call-pill");
        btn1.add_css_class("oneos-call-pill-decline");
        let me1 = self.clone();
        let id1 = item.id;
        let did1 = item.dbus_id;
        btn1.connect_clicked(move |_| {
            if let Some(d) = did1 {
                notif_dbus::invoke_action(d, &key1);
            }
            me1.dismiss_notif(&id1, did1, 2);
        });

        let pills = gtk4::Box::new(Orientation::Horizontal, 12);
        pills.set_halign(Align::Center);
        pills.set_valign(Align::Center);
        pills.append(&btn0);
        pills.append(&btn1);

        let right = gtk4::Box::new(Orientation::Vertical, 14);
        right.set_hexpand(true);
        right.set_valign(Align::Center);
        right.set_halign(Align::Fill);
        right.append(&title);
        right.append(&pills);

        host.append(&visual);
        host.append(&right);
    }

    /// State 2: Active MPRIS Media Player (96×96 cover, `Artist · Track`, 3 ring buttons)
    fn render_media(&self, host: &gtk4::Box, state: MediaState) {
        let visual = Self::build_visual_photo_or_icon(
            state.art_path.as_deref(),
            "audio-x-generic-symbolic",
            true,
        );

        let cover_btn = Button::builder()
            .child(&visual)
            .tooltip_text("Open Media Player")
            .has_frame(false)
            .valign(Align::Center)
            .build();
        cover_btn.add_css_class("eon-cc-media-raise");

        let meta_lbl = Label::new(None);
        meta_lbl.add_css_class("oneos-hero-media-meta");
        meta_lbl.set_halign(Align::Center);
        meta_lbl.set_ellipsize(pango::EllipsizeMode::End);
        meta_lbl.set_max_width_chars(30);
        let artist_esc = glib::markup_escape_text(state.artist.trim());
        let title_esc = glib::markup_escape_text(state.title.trim());
        if artist_esc.is_empty() {
            meta_lbl.set_markup(&format!("<b>{title_esc}</b>"));
        } else {
            meta_lbl.set_markup(&format!(
                "<span alpha='72%'>{artist_esc}</span>  <span alpha='45%'>·</span>  <b>{title_esc}</b>"
            ));
        }

        let raise_btn = Button::builder()
            .child(&meta_lbl)
            .has_frame(false)
            .halign(Align::Center)
            .build();
        raise_btn.add_css_class("eon-cc-media-raise");

        let bus_raise = state.bus_name.clone();
        let raise_cb = move || mpris::raise_player(&bus_raise);
        let r1 = raise_cb.clone();
        cover_btn.connect_clicked(move |_| r1());
        raise_btn.connect_clicked(move |_| raise_cb());

        let make_ring = |icon_name: &str, tip: &str, px: i32, primary: bool| {
            let ic = Image::from_icon_name(icon_name);
            ic.set_pixel_size(px);
            let b = Button::builder()
                .child(&ic)
                .tooltip_text(tip)
                .has_frame(false)
                .valign(Align::Center)
                .build();
            b.add_css_class("oneos-hero-ring-btn");
            if primary {
                b.add_css_class("is-primary");
            }
            b
        };

        let prev_b = make_ring("media-skip-backward-symbolic", "Previous", 15, false);
        prev_b.set_sensitive(state.can_prev);
        let play_icon = if state.playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        };
        let play_b = make_ring(play_icon, "Play / Pause", 18, true);
        if state.playing {
            play_b.add_css_class("is-active");
        }
        let next_b = make_ring("media-skip-forward-symbolic", "Next", 15, false);
        next_b.set_sensitive(state.can_next);

        let wire = |btn: &Button, bus: &str, method: &'static str| {
            let b_name = bus.to_string();
            let me = self.clone();
            btn.connect_clicked(move |_| {
                mpris::call_player(&b_name, method);
                let me_l = me.clone();
                glib::timeout_add_local_once(Duration::from_millis(120), move || {
                    me_l.refresh_media();
                });
            });
        };
        wire(&prev_b, &state.bus_name, "Previous");
        wire(&play_b, &state.bus_name, "PlayPause");
        wire(&next_b, &state.bus_name, "Next");

        let controls = gtk4::Box::new(Orientation::Horizontal, 20);
        controls.set_halign(Align::Center);
        controls.set_valign(Align::Center);
        controls.append(&prev_b);
        controls.append(&play_b);
        controls.append(&next_b);

        let right = gtk4::Box::new(Orientation::Vertical, 12);
        right.set_hexpand(true);
        right.set_valign(Align::Center);
        right.set_halign(Align::Fill);
        right.append(&raise_btn);
        right.append(&controls);

        host.append(&cover_btn);
        host.append(&right);
    }

    /// Default Idle Fallback: Live Weather Widget (96×96 Fluent weather icon, temp + city, details)
    fn render_weather(&self, host: &gtk4::Box, state: WeatherState) {
        let visual = gtk4::Box::new(Orientation::Vertical, 0);
        visual.add_css_class("oneos-hero-visual");
        visual.add_css_class("oneos-hero-icon-well");
        visual.set_size_request(HERO_VISUAL_SIZE, HERO_VISUAL_SIZE);
        visual.set_halign(Align::Start);
        visual.set_valign(Align::Center);

        let img = Image::from_icon_name(state.icon_name);
        img.set_pixel_size(56);
        img.set_halign(Align::Center);
        img.set_valign(Align::Center);
        img.set_vexpand(true);
        visual.append(&img);

        let temp_str = if state.temp_c > 0 {
            format!("+{}°C", state.temp_c)
        } else {
            format!("{}°C", state.temp_c)
        };
        let feels_str = if state.feels_c > 0 {
            format!("+{}°", state.feels_c)
        } else {
            format!("{}°", state.feels_c)
        };

        let temp_lbl = Label::new(Some(&temp_str));
        temp_lbl.add_css_class("oneos-weather-temp");
        temp_lbl.set_valign(Align::BaselineCenter);

        let city_lbl = Label::new(Some(&state.city));
        city_lbl.add_css_class("oneos-weather-city");
        city_lbl.set_valign(Align::BaselineCenter);
        city_lbl.set_ellipsize(pango::EllipsizeMode::End);
        city_lbl.set_max_width_chars(18);

        let top_row = gtk4::Box::new(Orientation::Horizontal, 10);
        top_row.set_halign(Align::Center);
        top_row.set_valign(Align::Center);
        top_row.append(&temp_lbl);
        top_row.append(&city_lbl);

        let detail = Label::new(Some(&format!(
            "{}  ·  {}  ·  {} km/h  ·  {}%",
            state.condition, feels_str, state.wind_kmh, state.humidity
        )));
        detail.add_css_class("oneos-hero-body");
        detail.set_halign(Align::Center);
        detail.set_justify(gtk4::Justification::Center);
        detail.set_ellipsize(pango::EllipsizeMode::End);
        detail.set_max_width_chars(36);

        let right = gtk4::Box::new(Orientation::Vertical, 8);
        right.set_hexpand(true);
        right.set_valign(Align::Center);
        right.set_halign(Align::Fill);
        right.append(&top_row);
        right.append(&detail);

        host.append(&visual);
        host.append(&right);
    }

    /// State 3: Standard App / System Notification (96×96 dark icon well, centered title & body)
    fn render_standard_notif(&self, host: &gtk4::Box, item: NotifItem) {
        let icon_name = item
            .icon
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("preferences-system-notifications-symbolic");
        let is_fallback = item.icon.is_none() || icon_name.ends_with("-symbolic");
        let visual = Self::build_visual_photo_or_icon(
            item.avatar_path.as_deref(),
            icon_name,
            is_fallback,
        );

        let title_str = if !item.title.trim().is_empty() {
            item.title.as_str()
        } else {
            item.app.as_str()
        };
        let title = Label::new(Some(title_str));
        title.add_css_class("oneos-hero-title");
        title.set_halign(Align::Center);
        title.set_ellipsize(pango::EllipsizeMode::End);
        title.set_max_width_chars(28);

        let right = gtk4::Box::new(Orientation::Vertical, 10);
        right.set_hexpand(true);
        right.set_valign(Align::Center);
        right.set_halign(Align::Fill);
        right.append(&title);

        let body_str = if !item.title.trim().is_empty() && !item.body.trim().is_empty() {
            item.body.as_str()
        } else if !item.app.trim().is_empty() && item.app != title_str {
            item.app.as_str()
        } else {
            ""
        };
        if !body_str.is_empty() {
            let body = Label::new(Some(body_str));
            body.add_css_class("oneos-hero-body");
            body.set_halign(Align::Center);
            body.set_justify(gtk4::Justification::Center);
            body.set_ellipsize(pango::EllipsizeMode::End);
            body.set_wrap(true);
            body.set_lines(2);
            body.set_max_width_chars(34);
            right.append(&body);
        }

        let row = gtk4::Box::new(Orientation::Horizontal, 16);
        row.set_hexpand(true);
        row.set_valign(Align::Center);
        row.append(&visual);
        row.append(&right);

        let click = GestureClick::new();
        click.set_button(1);
        let me = self.clone();
        let item_c = item;
        click.connect_pressed(move |g, _, _, _| {
            g.set_state(EventSequenceState::Claimed);
            me.activate_notif(&item_c);
        });
        row.add_controller(click);

        host.append(&row);
    }
}
