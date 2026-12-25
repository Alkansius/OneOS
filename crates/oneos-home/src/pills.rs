//! Compact vertical frosted-glass Volume & Brightness control pills shown directly
//! underneath the top-right desktop status icons (`top_strip`).
//! Supports click-drag, mouse wheel scrolling, right-click mute on Volume, and live accent colors.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eon_core::accent;
use eon_core::telemetry::{self, TelemetrySnapshot};
use gtk4::cairo::{Antialias, Context, LinearGradient};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, DrawingArea, EventControllerMotion, EventControllerScroll,
    EventControllerScrollFlags, GestureClick, GestureDrag, Image, Orientation, Overlay, Revealer,
    RevealerTransitionType,
};

const PILL_WIDTH: i32 = 30;
const PILL_HEIGHT: i32 = 104;

fn volume_icon_for(val: f64, muted: bool) -> &'static str {
    if muted || val <= 0.01 {
        "audio-volume-muted-symbolic"
    } else if val < 0.34 {
        "audio-volume-low-symbolic"
    } else if val < 0.67 {
        "audio-volume-medium-symbolic"
    } else {
        "audio-volume-high-symbolic"
    }
}

fn draw_capsule(cr: &Context, x: f64, y: f64, w: f64, h: f64) {
    let r = (w * 0.5).min(h * 0.5);
    cr.new_sub_path();
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.arc(x + w - r, y + r, r, 1.5 * PI, 2.0 * PI);
    cr.arc(x + w - r, y + h - r, r, 0.0, 0.5 * PI);
    cr.arc(x + r, y + h - r, r, 0.5 * PI, PI);
    cr.close_path();
}

fn draw_vertical_pill(cr: &Context, w: f64, h: f64, value: f64, muted: bool, hovered: bool) {
    cr.set_antialias(Antialias::Best);
    let val = value.clamp(0.0, 1.0);
    let pad = 0.5;
    let cw = (w - pad * 2.0).max(1.0);
    let ch = (h - pad * 2.0).max(1.0);

    // Clip interior to capsule shape
    cr.save().ok();
    draw_capsule(cr, pad, pad, cw, ch);
    cr.clip();

    // Translucent Obsidian glass backdrop matching .oneos-widget-card
    cr.set_source_rgba(16.0 / 255.0, 26.0 / 255.0, 34.0 / 255.0, 0.56);
    let _ = cr.paint();

    let sheen = LinearGradient::new(0.0, 0.0, w, h);
    sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.10);
    sheen.add_color_stop_rgba(1.0, 14.0 / 255.0, 22.0 / 255.0, 32.0 / 255.0, 0.18);
    let _ = cr.set_source(&sheen);
    let _ = cr.paint();

    // Bottom-up level fill
    let fill_h = (ch * val).clamp(0.0, ch);
    if fill_h > 0.5 {
        let fy = pad + ch - fill_h;
        if muted {
            cr.set_source_rgba(148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0, 0.30);
            cr.rectangle(pad, fy, cw, fill_h);
            let _ = cr.fill();
        } else {
            let pal = accent::current_accent();
            let (r, g, b) = pal.rgb;
            let (br, bg, bb) = pal.bright_rgb;
            let fill = LinearGradient::new(0.0, pad + ch, 0.0, fy);
            fill.add_color_stop_rgba(0.0, r, g, b, 0.72);
            fill.add_color_stop_rgba(1.0, br, bg, bb, 0.90);
            let _ = cr.set_source(&fill);
            cr.rectangle(pad, fy, cw, fill_h);
            let _ = cr.fill();

            if val > 0.06 && val < 0.98 {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.34);
                cr.set_line_width(1.2);
                cr.move_to(pad, fy + 0.6);
                cr.line_to(pad + cw, fy + 0.6);
                let _ = cr.stroke();
            }
        }
    }
    cr.restore().ok();

    // Crisp outer glass border
    draw_capsule(cr, pad, pad, cw, ch);
    let border_alpha = if hovered { 0.44 } else { 0.22 };
    cr.set_source_rgba(1.0, 1.0, 1.0, border_alpha);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

#[derive(Clone)]
struct VerticalPill {
    root: Overlay,
    area: DrawingArea,
    icon: Image,
    value: Rc<Cell<f64>>,
    display_value: Rc<Cell<f64>>,
    anim_source: Rc<RefCell<Option<glib::SourceId>>>,
    muted: Rc<Cell<bool>>,
    last_user_edit: Rc<Cell<Option<Instant>>>,
}

impl VerticalPill {
    fn new<F>(icon_name: &str, tooltip: &str, initial: f64, on_change: F) -> Self
    where
        F: Fn(f64) + 'static,
    {
        let init = initial.clamp(0.0, 1.0);
        let value = Rc::new(Cell::new(init));
        let display_value = Rc::new(Cell::new(init));
        let anim_source = Rc::new(RefCell::new(None::<glib::SourceId>));
        let muted = Rc::new(Cell::new(false));
        let hovered = Rc::new(Cell::new(false));
        let last_user_edit = Rc::new(Cell::new(None::<Instant>));
        let last_cmd_apply = Rc::new(Cell::new(None::<Instant>));

        let area = DrawingArea::builder()
            .content_width(PILL_WIDTH)
            .content_height(PILL_HEIGHT)
            .build();
        area.set_size_request(PILL_WIDTH, PILL_HEIGHT);

        let v_draw = Rc::clone(&display_value);
        let m_draw = Rc::clone(&muted);
        let h_draw = Rc::clone(&hovered);
        area.set_draw_func(move |_, cr, w, h| {
            draw_vertical_pill(
                cr,
                w as f64,
                h as f64,
                v_draw.get(),
                m_draw.get(),
                h_draw.get(),
            );
        });

        let icon = Image::from_icon_name(icon_name);
        icon.set_pixel_size(14);
        icon.add_css_class("oneos-pill-icon");
        icon.set_halign(Align::Center);
        icon.set_valign(Align::End);
        icon.set_margin_bottom(9);
        icon.set_can_target(false);

        let root = Overlay::new();
        root.add_css_class("oneos-vert-pill");
        root.set_size_request(PILL_WIDTH, PILL_HEIGHT);
        root.set_tooltip_text(Some(tooltip));
        root.set_child(Some(&area));
        root.add_overlay(&icon);

        let on_change = Rc::new(on_change);
        let start_ease = {
            let value = Rc::clone(&value);
            let display_value = Rc::clone(&display_value);
            let anim_source = Rc::clone(&anim_source);
            let area = area.clone();
            move || {
                if anim_source.borrow().is_some() {
                    return;
                }
                let v_t = Rc::clone(&value);
                let d_t = Rc::clone(&display_value);
                let s_t = Rc::clone(&anim_source);
                let a_t = area.clone();
                let id = glib::timeout_add_local(Duration::from_millis(16), move || {
                    let cur = d_t.get();
                    let target = v_t.get();
                    let diff = target - cur;
                    if diff.abs() <= 0.002 {
                        d_t.set(target);
                        s_t.borrow_mut().take();
                        a_t.queue_draw();
                        glib::ControlFlow::Break
                    } else {
                        d_t.set(cur + diff * 0.28);
                        a_t.queue_draw();
                        glib::ControlFlow::Continue
                    }
                });
                *anim_source.borrow_mut() = Some(id);
            }
        };

        let apply_val = {
            let value = Rc::clone(&value);
            let display_value = Rc::clone(&display_value);
            let muted = Rc::clone(&muted);
            let area = area.clone();
            let last_edit = Rc::clone(&last_user_edit);
            let last_cmd = Rc::clone(&last_cmd_apply);
            let cb = Rc::clone(&on_change);
            let ease = start_ease.clone();
            move |next: f64, force_cmd: bool, immediate_visual: bool| {
                let clamped = next.clamp(0.0, 1.0);
                value.set(clamped);
                if clamped > 0.01 {
                    muted.set(false);
                }
                let now = Instant::now();
                last_edit.set(Some(now));
                if immediate_visual {
                    display_value.set(clamped);
                    area.queue_draw();
                } else {
                    ease();
                }
                let should_send = force_cmd
                    || last_cmd
                        .get()
                        .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(45));
                if should_send {
                    last_cmd.set(Some(now));
                    cb(clamped);
                }
            }
        };

        let drag = GestureDrag::new();
        drag.set_button(1);
        let drag_start_y = Rc::new(Cell::new(0.0f64));
        let sy_begin = Rc::clone(&drag_start_y);
        let apply_begin = apply_val.clone();
        let root_begin = root.clone();
        drag.connect_drag_begin(move |_, _, y| {
            sy_begin.set(y);
            let h = (root_begin.height() as f64).max(PILL_HEIGHT as f64);
            apply_begin(1.0 - y / h, true, false);
        });
        let sy_upd = Rc::clone(&drag_start_y);
        let apply_upd = apply_val.clone();
        let root_upd = root.clone();
        drag.connect_drag_update(move |_, _, off_y| {
            let h = (root_upd.height() as f64).max(PILL_HEIGHT as f64);
            let cur_y = sy_upd.get() + off_y;
            apply_upd(1.0 - cur_y / h, false, true);
        });
        let sy_end = Rc::clone(&drag_start_y);
        let apply_end = apply_val.clone();
        let root_end = root.clone();
        drag.connect_drag_end(move |_, _, off_y| {
            let h = (root_end.height() as f64).max(PILL_HEIGHT as f64);
            let cur_y = sy_end.get() + off_y;
            apply_end(1.0 - cur_y / h, true, true);
        });
        root.add_controller(drag);

        let scroll = EventControllerScroll::new(EventControllerScrollFlags::VERTICAL);
        let v_scr = Rc::clone(&value);
        let apply_scr = apply_val;
        scroll.connect_scroll(move |_, _, dy| {
            let delta = if dy < 0.0 { 0.05 } else { -0.05 };
            apply_scr(v_scr.get() + delta, true, false);
            glib::Propagation::Stop
        });
        root.add_controller(scroll);

        let motion = EventControllerMotion::new();
        let h_enter = Rc::clone(&hovered);
        let a_enter = area.clone();
        motion.connect_enter(move |_, _, _| {
            h_enter.set(true);
            a_enter.queue_draw();
        });
        let h_leave = Rc::clone(&hovered);
        let a_leave = area.clone();
        motion.connect_leave(move |_| {
            h_leave.set(false);
            a_leave.queue_draw();
        });
        root.add_controller(motion);

        Self {
            root,
            area,
            icon,
            value,
            display_value,
            anim_source,
            muted,
            last_user_edit,
        }
    }

    fn ensure_anim_timer(&self) {
        if self.anim_source.borrow().is_some() {
            return;
        }
        let v_t = Rc::clone(&self.value);
        let d_t = Rc::clone(&self.display_value);
        let s_t = Rc::clone(&self.anim_source);
        let a_t = self.area.clone();
        let id = glib::timeout_add_local(Duration::from_millis(16), move || {
            let cur = d_t.get();
            let target = v_t.get();
            let diff = target - cur;
            if diff.abs() <= 0.002 {
                d_t.set(target);
                s_t.borrow_mut().take();
                a_t.queue_draw();
                glib::ControlFlow::Break
            } else {
                d_t.set(cur + diff * 0.28);
                a_t.queue_draw();
                glib::ControlFlow::Continue
            }
        });
        *self.anim_source.borrow_mut() = Some(id);
    }

    fn set_external(&self, val: f64, muted: bool) {
        let recent = self
            .last_user_edit
            .get()
            .is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
        if recent {
            return;
        }
        let clamped = val.clamp(0.0, 1.0);
        let changed = (self.value.get() - clamped).abs() > 0.004 || self.muted.get() != muted;
        if changed {
            self.value.set(clamped);
            self.muted.set(muted);
            self.ensure_anim_timer();
            self.area.queue_draw();
        }
    }

    fn update_volume_icon(&self) {
        let name = volume_icon_for(self.value.get(), self.muted.get());
        self.icon.set_icon_name(Some(name));
        let pct = (self.value.get() * 100.0).round() as u32;
        let tip = if self.muted.get() {
            format!("Volume: {pct}% (muted)\nRight-click to unmute")
        } else {
            format!("Volume: {pct}%\nScroll or drag • Right-click to mute")
        };
        self.root.set_tooltip_text(Some(&tip));
    }

    fn update_brightness_tooltip(&self) {
        let pct = (self.value.get() * 100.0).round() as u32;
        self.root
            .set_tooltip_text(Some(&format!("Brightness: {pct}%\nScroll or drag")));
    }

    fn queue_redraw(&self) {
        self.area.queue_draw();
    }
}

#[derive(Clone)]
pub struct QuickPillsBox {
    revealer: Revealer,
    brightness: VerticalPill,
    volume: VerticalPill,
    backlight_dev: Rc<RefCell<(Option<String>, u64)>>,
}

impl QuickPillsBox {
    pub fn new() -> Self {
        let backlight_dev: Rc<RefCell<(Option<String>, u64)>> =
            Rc::new(RefCell::new((None, 100)));

        let br_icon_sync: Rc<RefCell<Option<VerticalPill>>> = Rc::new(RefCell::new(None));
        let bs_cb = Rc::clone(&br_icon_sync);
        let bl_ref = Rc::clone(&backlight_dev);
        let brightness = VerticalPill::new(
            "display-brightness-symbolic",
            "Brightness",
            0.75,
            move |pct| {
                let (name, max_val) = bl_ref.borrow().clone();
                telemetry::apply_brightness(pct, name.as_deref(), max_val);
                if let Some(ref p) = *bs_cb.borrow() {
                    p.update_brightness_tooltip();
                }
            },
        );
        *br_icon_sync.borrow_mut() = Some(brightness.clone());
        brightness.update_brightness_tooltip();

        let vol_icon_sync: Rc<RefCell<Option<VerticalPill>>> = Rc::new(RefCell::new(None));
        let vis_cb = Rc::clone(&vol_icon_sync);
        let volume = VerticalPill::new(
            "audio-volume-high-symbolic",
            "Volume",
            0.70,
            move |pct| {
                telemetry::apply_volume(pct);
                if let Some(ref p) = *vis_cb.borrow() {
                    p.update_volume_icon();
                }
            },
        );
        *vol_icon_sync.borrow_mut() = Some(volume.clone());
        volume.update_volume_icon();

        // Right-click on Volume pill toggles mute
        let rclick = GestureClick::new();
        rclick.set_button(3);
        let vol_m = volume.clone();
        rclick.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            telemetry::toggle_mute();
            let next_muted = !vol_m.muted.get();
            vol_m.muted.set(next_muted);
            vol_m.last_user_edit.set(Some(Instant::now()));
            vol_m.update_volume_icon();
            vol_m.area.queue_draw();
        });
        volume.root.add_controller(rclick);

        let container = gtk4::Box::new(Orientation::Horizontal, 10);
        container.add_css_class("oneos-quick-pills");
        container.set_halign(Align::End);
        container.set_valign(Align::Start);
        container.append(&brightness.root);
        container.append(&volume.root);

        let revealer = Revealer::builder()
            .transition_type(RevealerTransitionType::SlideLeft)
            .transition_duration(220)
            .reveal_child(false)
            .halign(Align::End)
            .valign(Align::Start)
            .child(&container)
            .build();

        Self {
            revealer,
            brightness,
            volume,
            backlight_dev,
        }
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

    pub fn queue_redraw(&self) {
        self.brightness.queue_redraw();
        self.volume.queue_redraw();
    }

    pub fn apply_telemetry(&self, snap: &TelemetrySnapshot) {
        *self.backlight_dev.borrow_mut() = (snap.backlight_name.clone(), snap.backlight_max);
        self.volume.set_external(snap.volume_pct, snap.muted);
        self.volume.update_volume_icon();
        if snap.backlight_name.is_some() {
            self.brightness.set_external(snap.brightness_pct, false);
            self.brightness.update_brightness_tooltip();
        }
    }
}
