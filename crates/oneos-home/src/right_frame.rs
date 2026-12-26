//! Right hero frame inside the unified OneOS dashboard card:
//!   1. Interactive / Call Notification (`actions.len() >= 2`, e.g. Answer / Decline)
//!   2. Active MPRIS Media Player (EON Music / Chromium / Spotify)
//!   3. Standard App / System Notification
//!   4. Live Weather card (always available at the end of the vertical dot rail)
//!
//! Layout: darker nested frosted card (`oneos-hero-inner-card`) + vertical pagination dots rail
//! along the right edge (`oneos-hero-dots`), supporting click and vertical wheel scrolling.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eon_core::pins;
use eon_core::toplevel::{ToplevelClient, ToplevelCmd, ToplevelInfo};
use gtk4::cairo::{Antialias, Context, LineCap, LineJoin, LinearGradient};
use gtk4::gdk::Texture;
use gtk4::gdk_pixbuf::{InterpType, Pixbuf};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Button, ContentFit, DrawingArea, EventControllerScroll, EventControllerScrollFlags,
    EventSequenceState, GestureClick, Image, Label, Orientation, Overflow, Overlay, Picture,
    PropagationPhase, Stack, StackTransitionType, pango,
};

use crate::mpris::{self, MediaState};
use crate::notif_dbus::{self, NotifItem};
use crate::weather::{self, HourlyPoint, WeatherState};
use crate::weather_icons::{draw_monochrome_weather_icon, draw_wind_arrow};

const MAX_NOTIFS: usize = 30;
const HERO_VISUAL_SIZE: i32 = 88;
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
    card_overlay: Overlay,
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

fn draw_pill_rect(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - rad, y + rad, rad, -PI * 0.5, 0.0);
    cr.arc(x + w - rad, y + h - rad, rad, 0.0, PI * 0.5);
    cr.arc(x + rad, y + h - rad, rad, PI * 0.5, PI);
    cr.arc(x + rad, y + rad, rad, PI, 1.5 * PI);
    cr.close_path();
}

fn draw_weather_chart(cr: &Context, w: f64, h: f64, points: &[HourlyPoint]) {
    cr.set_antialias(Antialias::Best);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);

    if points.len() < 2 {
        return;
    }

    let left_pad = 16.0;
    let right_pad = 18.0;
    let icon_size = 13.0;
    let icon_y = 0.5;
    let curve_top = 18.0;
    let strip_h = 15.0;
    let strip_y = (h - strip_h - 1.0).max(curve_top + 18.0);
    let curve_bot = (strip_y - 5.0).max(curve_top + 10.0);
    let chart_h = (curve_bot - curve_top).max(8.0);
    let chart_w = (w - left_pad - right_pad).max(20.0);

    let mut min_t = f64::INFINITY;
    let mut max_t = f64::NEG_INFINITY;
    for pt in points {
        if pt.temp_c < min_t {
            min_t = pt.temp_c;
        }
        if pt.temp_c > max_t {
            max_t = pt.temp_c;
        }
    }
    let span = (max_t - min_t).max(3.0);
    let n = points.len();
    let step_x = chart_w / ((n - 1) as f64);

    let coords: Vec<(f64, f64)> = points
        .iter()
        .enumerate()
        .map(|(i, pt)| {
            let x = left_pad + i as f64 * step_x;
            let norm = (pt.temp_c - min_t) / span;
            let y = curve_top + chart_h * (1.0 - (0.14 + norm * 0.72));
            (x, y)
        })
        .collect();

    // Recessed translucent bottom timeline strip for timestamps & wind-direction arrows
    draw_pill_rect(cr, 1.0, strip_y, (w - 2.0).max(10.0), strip_h, 5.0);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.06);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.09);
    cr.set_line_width(0.8);
    let _ = cr.stroke();

    // Soft translucent vertical gradient area under the smooth Bezier curve
    cr.new_path();
    cr.move_to(coords[0].0, strip_y - 1.0);
    cr.line_to(coords[0].0, coords[0].1);
    for i in 0..(n - 1) {
        let (x0, y0) = coords[i];
        let (x1, y1) = coords[i + 1];
        let mid_x = (x0 + x1) * 0.5;
        cr.curve_to(mid_x, y0, mid_x, y1, x1, y1);
    }
    cr.line_to(coords[n - 1].0, strip_y - 1.0);
    cr.close_path();

    let area_grad = LinearGradient::new(0.0, curve_top, 0.0, strip_y);
    area_grad.add_color_stop_rgba(0.0, 186.0 / 255.0, 230.0 / 255.0, 253.0 / 255.0, 0.24);
    area_grad.add_color_stop_rgba(0.75, 56.0 / 255.0, 189.0 / 255.0, 248.0 / 255.0, 0.06);
    area_grad.add_color_stop_rgba(1.0, 56.0 / 255.0, 189.0 / 255.0, 248.0 / 255.0, 0.01);
    let _ = cr.set_source(&area_grad);
    let _ = cr.fill();

    // Delicate vertical drop hairlines from each node to the pill strip
    for &(x, y) in &coords {
        let drop_grad = LinearGradient::new(x, y + 3.0, x, strip_y);
        drop_grad.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.40);
        drop_grad.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.08);
        let _ = cr.set_source(&drop_grad);
        cr.set_line_width(0.85);
        cr.move_to(x, y + 3.0);
        cr.line_to(x, strip_y);
        let _ = cr.stroke();
    }

    // Soft outer glow under main Bezier curve
    cr.new_path();
    cr.move_to(coords[0].0, coords[0].1);
    for i in 0..(n - 1) {
        let (x0, y0) = coords[i];
        let (x1, y1) = coords[i + 1];
        let mid_x = (x0 + x1) * 0.5;
        cr.curve_to(mid_x, y0, mid_x, y1, x1, y1);
    }
    cr.set_source_rgba(125.0 / 255.0, 211.0 / 255.0, 252.0 / 255.0, 0.22);
    cr.set_line_width(4.5);
    let _ = cr.stroke_preserve();

    // Crisp bright white primary Bezier curve
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.94);
    cr.set_line_width(2.0);
    let _ = cr.stroke();

    // Subtle rightward continuation arrow
    if let (Some(&(_, y_prev)), Some(&(x_last, y_last))) = (coords.get(n - 2), coords.last()) {
        let dy = (y_last - y_prev) * 0.25;
        let tip_x = (x_last + 11.0).min(w - 3.0);
        let tip_y = (y_last + dy).clamp(curve_top, curve_bot);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.84);
        cr.set_line_width(1.6);
        cr.move_to(x_last, y_last);
        cr.line_to(tip_x, tip_y);
        let _ = cr.stroke();

        let ang = (tip_y - y_last).atan2(tip_x - x_last);
        let wing = 3.6;
        cr.move_to(
            tip_x - wing * (ang - 0.58).cos(),
            tip_y - wing * (ang - 0.58).sin(),
        );
        cr.line_to(tip_x, tip_y);
        cr.line_to(
            tip_x - wing * (ang + 0.58).cos(),
            tip_y - wing * (ang + 0.58).sin(),
        );
        let _ = cr.stroke();
    }

    // Layered glowing node dots + mini top weather icons + bottom timestamp & wind arrow
    cr.select_font_face(
        "Inter",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Normal,
    );
    cr.set_font_size(7.2);
    let strip_cy = strip_y + strip_h * 0.5;
    let slot_w = (w - 4.0) / (n as f64);

    for (i, ((x, y), pt)) in coords.iter().zip(points.iter()).enumerate() {
        // Mini monochrome condition icon above node
        draw_monochrome_weather_icon(cr, *x - icon_size * 0.5, icon_y, icon_size, pt.icon_name);

        // Glowing node halo + crisp white core dot
        cr.new_path();
        cr.arc(*x, *y, 4.9, 0.0, 2.0 * PI);
        cr.set_source_rgba(186.0 / 255.0, 230.0 / 255.0, 253.0 / 255.0, 0.22);
        let _ = cr.fill();

        cr.new_path();
        cr.arc(*x, *y, 2.6, 0.0, 2.0 * PI);
        cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
        let _ = cr.fill();

        // Slot-centered timestamp + rotated monochrome wind-direction arrow inside pill strip
        let slot_cx = 2.0 + (i as f64 + 0.5) * slot_w;
        let tw = cr.text_extents(&pt.label).map(|e| e.width()).unwrap_or(20.0);
        let arrow_r = 2.9;
        let gap = 3.0;
        let pair_w = tw + gap + arrow_r * 2.0;
        let text_x = (slot_cx - pair_w * 0.5).clamp(4.0, (w - pair_w - 4.0).max(4.0));
        cr.set_source_rgba(241.0 / 255.0, 245.0 / 255.0, 249.0 / 255.0, 0.88);
        cr.move_to(text_x, strip_cy + 2.5);
        let _ = cr.show_text(&pt.label);

        let arrow_cx = text_x + tw + gap + arrow_r;
        draw_wind_arrow(cr, arrow_cx, strip_cy, arrow_r, pt.wind_deg);
    }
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
            .margin_top(4)
            .margin_end(4)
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
            card_overlay,
            content_stack,
            slot_flip: Rc::new(Cell::new(false)),
            dismiss_btn,
            dots_box,
            notifs: Rc::new(RefCell::new(Vec::new())),
            media: Rc::new(RefCell::new(None)),
            weather: Rc::new(RefCell::new(Some(WeatherState::placeholder()))),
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
        scroll.set_propagation_phase(PropagationPhase::Capture);
        let accum_dy = Rc::new(Cell::new(0.0f64));
        let last_flip = Rc::new(Cell::new(None::<Instant>));

        let me_s = this.clone();
        let acc_s = Rc::clone(&accum_dy);
        let last_s = Rc::clone(&last_flip);
        scroll.connect_scroll(move |ctrl, _dx, dy| {
            let len = me_s.items().len();
            if len <= 1 {
                return glib::Propagation::Proceed;
            }
            if last_s
                .get()
                .is_some_and(|t| t.elapsed() < Duration::from_millis(220))
            {
                acc_s.set(0.0);
                return glib::Propagation::Stop;
            }

            let is_surface = ctrl.unit() == gtk4::gdk::ScrollUnit::Surface;
            let direction = if is_surface {
                let next_acc = acc_s.get() + dy;
                if next_acc >= 26.0 {
                    acc_s.set(0.0);
                    1
                } else if next_acc <= -26.0 {
                    acc_s.set(0.0);
                    -1
                } else {
                    acc_s.set(next_acc);
                    0
                }
            } else if dy > 0.05 {
                acc_s.set(0.0);
                1
            } else if dy < -0.05 {
                acc_s.set(0.0);
                -1
            } else {
                0
            };

            if direction != 0 {
                let cur = me_s.active_index.get().min(len - 1);
                if direction > 0 {
                    me_s.active_index.set((cur + 1) % len);
                    me_s.render_with_transition(true, StackTransitionType::SlideUp);
                } else {
                    me_s.active_index.set((cur + len - 1) % len);
                    me_s.render_with_transition(true, StackTransitionType::SlideDown);
                }
                last_s.set(Some(Instant::now()));
            }
            glib::Propagation::Stop
        });

        let acc_end = Rc::clone(&accum_dy);
        scroll.connect_scroll_end(move |_| {
            acc_end.set(0.0);
        });
        this.root.add_controller(scroll);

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
                    // Group notifications from the same app consecutively right behind the newest card
                    let app_key = item.app.trim().to_ascii_lowercase();
                    let mut same_app: Vec<NotifItem> = Vec::new();
                    let mut others: Vec<NotifItem> = Vec::new();
                    for existing in list.drain(..) {
                        if !app_key.is_empty()
                            && existing.app.trim().to_ascii_lowercase() == app_key
                        {
                            same_app.push(existing);
                        } else {
                            others.push(existing);
                        }
                    }
                    list.push(item);
                    list.extend(same_app);
                    list.extend(others);
                    if list.len() > MAX_NOTIFS {
                        list.truncate(MAX_NOTIFS);
                    }
                }
                me_add.active_index.set(0);
                me_add.render_with_transition(true, StackTransitionType::SlideDown);
                me_add.card_overlay.add_css_class("is-notif-entering");
                let card_ov = me_add.card_overlay.clone();
                glib::timeout_add_local_once(Duration::from_millis(340), move || {
                    card_ov.remove_css_class("is-notif-entering");
                });
            },
            move |id| {
                let changed = {
                    let mut list = me_del.notifs.borrow_mut();
                    let before = list.len();
                    list.retain(|n| n.id != id);
                    list.len() != before
                };
                if changed {
                    me_del.render_with_transition(true, StackTransitionType::SlideUp);
                }
            },
        );

        let weather_rx = weather::spawn_weather_poller();
        let me_media = self.clone();
        glib::timeout_add_local(Duration::from_millis(3000), move || {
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
        let show = total >= 1;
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
        self.render_with_transition(true, StackTransitionType::SlideUp);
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
            HeroItem::Weather(w) => {
                let first_h = w
                    .hourly
                    .first()
                    .map(|p| format!("{}:{:.0}", p.icon_name, p.wind_deg))
                    .unwrap_or_default();
                format!(
                    "w:{idx}/{total}:{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
                    w.ready,
                    w.city,
                    w.temp_c,
                    w.feels_c,
                    w.humidity,
                    w.wind_kmh,
                    w.icon_name,
                    w.condition,
                    w.hourly.len(),
                    first_h
                )
            }
        }
    }

    fn render(&self, force: bool) {
        self.render_with_transition(force, StackTransitionType::Crossfade);
    }

    fn make_page_box() -> gtk4::Box {
        let host = gtk4::Box::new(Orientation::Horizontal, 14);
        host.set_hexpand(true);
        host.set_vexpand(true);
        host.set_valign(Align::Fill);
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
        right.set_vexpand(true);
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
        right.set_vexpand(true);
        right.set_valign(Align::Center);
        right.set_halign(Align::Fill);
        right.append(&raise_btn);
        right.append(&controls);

        host.append(&cover_btn);
        host.append(&right);
    }

    /// State 4: Live Weather Widget (monochrome vector icon + temp/city header + volumetric hourly timeline)
    fn render_weather(&self, host: &gtk4::Box, state: WeatherState) {
        let icon_name = state.icon_name;
        let icon_area = DrawingArea::builder()
            .content_width(HERO_VISUAL_SIZE)
            .content_height(HERO_VISUAL_SIZE)
            .halign(Align::Center)
            .valign(Align::Center)
            .can_target(false)
            .build();
        icon_area.set_draw_func(move |_, cr, w, h| {
            let side = (w.min(h) as f64 - 8.0).max(16.0);
            let ox = (w as f64 - side) * 0.5;
            let oy = (h as f64 - side) * 0.5;
            draw_monochrome_weather_icon(cr, ox, oy, side, icon_name);
        });

        let temp_str = if !state.ready {
            "--°C".to_string()
        } else if state.temp_c > 0 {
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
        temp_lbl.set_halign(Align::Start);
        temp_lbl.set_hexpand(true);

        let city_lbl = Label::new(Some(&state.city));
        city_lbl.add_css_class("oneos-weather-city");
        city_lbl.set_halign(Align::End);
        city_lbl.set_ellipsize(pango::EllipsizeMode::End);
        city_lbl.set_max_width_chars(16);

        let top_row = gtk4::Box::new(Orientation::Horizontal, 8);
        top_row.set_hexpand(true);
        top_row.append(&temp_lbl);
        top_row.append(&city_lbl);

        let inner = gtk4::Box::new(Orientation::Vertical, 4);
        inner.set_hexpand(true);
        inner.set_vexpand(true);
        inner.set_valign(Align::Center);
        inner.set_halign(Align::Fill);
        inner.append(&top_row);

        if state.ready && state.hourly.len() >= 2 {
            let pts = state.hourly;
            let chart = DrawingArea::builder()
                .content_height(64)
                .hexpand(true)
                .halign(Align::Fill)
                .valign(Align::Fill)
                .can_target(false)
                .build();
            chart.set_draw_func(move |_, cr, w, h| {
                draw_weather_chart(cr, w as f64, h as f64, &pts);
            });
            inner.append(&chart);
        } else {
            let detail_text = if state.ready {
                format!(
                    "{}  ·  {}  ·  {} km/h  ·  {}%",
                    state.condition, feels_str, state.wind_kmh, state.humidity
                )
            } else {
                state.condition.clone()
            };
            let detail = Label::new(Some(&detail_text));
            detail.add_css_class("oneos-hero-body");
            detail.set_halign(Align::Start);
            detail.set_ellipsize(pango::EllipsizeMode::End);
            detail.set_max_width_chars(34);
            inner.append(&detail);
        }

        if state.ready {
            inner.set_tooltip_text(Some(&format!(
                "{} · Feels {} · {} km/h · {}%",
                state.condition, feels_str, state.wind_kmh, state.humidity
            )));
        }

        host.append(&icon_area);
        host.append(&inner);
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
        row.set_vexpand(true);
        row.set_valign(Align::Center);
        row.set_halign(Align::Fill);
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
