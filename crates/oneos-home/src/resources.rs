//! EON OS-styled system resource widgets (CPU load, RAM usage, Internet speed)
//! for the left frosted frame of the OneOS Home Screen.
//!
//! Uses zero-fork Linux `/proc` sampling every 1 second.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::fs;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::cairo::{Antialias, Context, LineCap};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Align, DrawingArea, Label, Orientation, Overlay};

const GAUGE_SIZE: i32 = 62;

#[derive(Clone, Copy, Default)]
struct CpuSample {
    total: u64,
    idle: u64,
}

#[derive(Clone, Copy, Default)]
struct NetSample {
    rx_bytes: u64,
    tx_bytes: u64,
    at: Option<Instant>,
}

struct SamplerState {
    cpu_prev: Option<CpuSample>,
    net_prev: NetSample,
}

#[derive(Clone)]
struct RadialGauge {
    overlay: Overlay,
    area: DrawingArea,
    value_label: Label,
    primary_cur: Rc<Cell<f64>>,
    primary_target: Rc<Cell<f64>>,
    secondary_cur: Rc<Cell<f64>>,
    secondary_target: Rc<Cell<f64>>,
}

impl RadialGauge {
    fn new(caption: &str, sub_text: &str) -> (gtk4::Box, Self, Label) {
        let primary_cur = Rc::new(Cell::new(0.0f64));
        let primary_target = Rc::new(Cell::new(0.0f64));
        let secondary_cur = Rc::new(Cell::new(0.0f64));
        let secondary_target = Rc::new(Cell::new(0.0f64));

        let area = DrawingArea::builder()
            .content_width(GAUGE_SIZE)
            .content_height(GAUGE_SIZE)
            .halign(Align::Center)
            .valign(Align::Center)
            .can_target(false)
            .build();

        let p_draw = Rc::clone(&primary_cur);
        let s_draw = Rc::clone(&secondary_cur);
        area.set_draw_func(move |_, cr, w, h| {
            draw_radial_gauge(cr, w as f64, h as f64, p_draw.get(), s_draw.get());
        });

        let value_label = Label::new(Some("0%"));
        value_label.add_css_class("oneos-res-value");
        value_label.set_halign(Align::Center);
        value_label.set_valign(Align::Center);
        value_label.set_can_target(false);

        let overlay = Overlay::new();
        overlay.set_size_request(GAUGE_SIZE, GAUGE_SIZE);
        overlay.set_halign(Align::Center);
        overlay.set_valign(Align::Center);
        overlay.set_child(Some(&area));
        overlay.add_overlay(&value_label);

        let label = Label::new(Some(caption));
        label.add_css_class("oneos-res-label");
        label.set_halign(Align::Center);

        let sub = Label::new(Some(sub_text));
        sub.add_css_class("oneos-res-sub");
        sub.set_halign(Align::Center);

        let col = gtk4::Box::new(Orientation::Vertical, 2);
        col.set_halign(Align::Center);
        col.set_valign(Align::Center);
        col.set_hexpand(true);
        col.append(&overlay);
        col.append(&label);
        col.append(&sub);

        let gauge = Self {
            overlay,
            area,
            value_label,
            primary_cur,
            primary_target,
            secondary_cur,
            secondary_target,
        };
        (col, gauge, sub)
    }

    fn set_target(&self, primary: f64, secondary: f64, text: &str) -> bool {
        let p = primary.clamp(0.0, 1.0);
        let s = secondary.clamp(0.0, 1.0);
        self.primary_target.set(p);
        self.secondary_target.set(s);
        self.value_label.set_text(text);
        (self.primary_cur.get() - p).abs() > 0.0015
            || (self.secondary_cur.get() - s).abs() > 0.0015
    }

    fn step_anim(&self) -> bool {
        let mut moving = false;
        let pc = self.primary_cur.get();
        let pt = self.primary_target.get();
        if (pt - pc).abs() > 0.0015 {
            self.primary_cur.set(pc + (pt - pc) * 0.18);
            moving = true;
        } else {
            self.primary_cur.set(pt);
        }
        let sc = self.secondary_cur.get();
        let st = self.secondary_target.get();
        if (st - sc).abs() > 0.0015 {
            self.secondary_cur.set(sc + (st - sc) * 0.18);
            moving = true;
        } else {
            self.secondary_cur.set(st);
        }
        self.area.queue_draw();
        moving
    }

    fn queue_redraw(&self) {
        self.area.queue_draw();
    }
}

fn draw_radial_gauge(cr: &Context, width: f64, height: f64, primary: f64, secondary: f64) {
    let accent = eon_core::accent::current_accent();
    let (ar, ag, ab) = accent.rgb;
    let (br, bg, bb) = accent.bright_rgb;

    cr.set_antialias(Antialias::Best);
    cr.set_line_cap(LineCap::Round);

    let cx = width * 0.5;
    let cy = height * 0.5;
    let r = (width.min(height) * 0.5 - 5.2).max(8.0);
    let start = -PI * 0.5;

    // Subtle dark obsidian inner well
    cr.new_path();
    cr.arc(cx, cy, r - 3.0, 0.0, 2.0 * PI);
    cr.set_source_rgba(0.04, 0.07, 0.10, 0.44);
    let _ = cr.fill();

    // Base track
    cr.new_path();
    cr.arc(cx, cy, r, 0.0, 2.0 * PI);
    cr.set_line_width(3.0);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
    let _ = cr.stroke();

    // Optional inner secondary arc (used for upload rate on NET gauge)
    if secondary > 0.005 {
        let inner_r = r - 5.2;
        cr.new_path();
        cr.arc(cx, cy, inner_r, 0.0, 2.0 * PI);
        cr.set_line_width(1.4);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.07);
        let _ = cr.stroke();

        let end_s = start + secondary.clamp(0.0, 1.0) * 2.0 * PI;
        cr.new_path();
        cr.arc(cx, cy, inner_r, start, end_s);
        cr.set_line_width(1.8);
        cr.set_source_rgba(0.56, 0.78, 0.98, 0.80);
        let _ = cr.stroke();
    }

    // Glowing primary arc matching EON OS dock ring aesthetic
    if primary > 0.005 {
        let end = start + primary.clamp(0.0, 1.0) * 2.0 * PI;

        cr.new_path();
        cr.arc(cx, cy, r, start, end);
        cr.set_line_width(6.2);
        cr.set_source_rgba(ar, ag, ab, 0.30);
        let _ = cr.stroke();

        cr.new_path();
        cr.arc(cx, cy, r, start, end);
        cr.set_line_width(2.8);
        cr.set_source_rgba(br, bg, bb, 0.96);
        let _ = cr.stroke();
    }
}

fn read_cpu_sample() -> Option<CpuSample> {
    let content = fs::read_to_string("/proc/stat").ok()?;
    let line = content.lines().next()?;
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let vals: Vec<u64> = parts.filter_map(|s| s.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    let total: u64 = vals.iter().sum();
    let idle = vals[3].saturating_add(*vals.get(4).unwrap_or(&0));
    Some(CpuSample { total, idle })
}

fn read_mem_usage() -> (f64, String) {
    let Ok(content) = fs::read_to_string("/proc/meminfo") else {
        return (0.0, "0.0G".to_string());
    };
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        }
    }
    if total_kb == 0 {
        return (0.0, "0.0G".to_string());
    }
    let used_kb = total_kb.saturating_sub(avail_kb);
    let frac = used_kb as f64 / total_kb as f64;
    let used_gb = used_kb as f64 / (1024.0 * 1024.0);
    let total_gb = total_kb as f64 / (1024.0 * 1024.0);
    (frac, format!("{used_gb:.1}/{total_gb:.0}G"))
}

fn read_net_totals() -> (u64, u64) {
    let Ok(content) = fs::read_to_string("/proc/net/dev") else {
        return (0, 0);
    };
    let mut rx_sum = 0u64;
    let mut tx_sum = 0u64;
    for line in content.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        let name = iface.trim();
        if name.is_empty() || name == "lo" {
            continue;
        }
        let cols: Vec<&str> = rest.split_whitespace().collect();
        if cols.len() >= 9 {
            let rx = cols[0].parse::<u64>().unwrap_or(0);
            let tx = cols[8].parse::<u64>().unwrap_or(0);
            rx_sum = rx_sum.saturating_add(rx);
            tx_sum = tx_sum.saturating_add(tx);
        }
    }
    (rx_sum, tx_sum)
}

/// Normalize throughput onto a smooth logarithmic curve (1 KB/s .. 100 MB/s).
fn net_rate_fraction(bps: f64) -> f64 {
    if bps < 512.0 {
        return 0.0;
    }
    let min_l = 1024.0f64.log10(); // 3.0
    let max_l = (100.0 * 1024.0 * 1024.0f64).log10(); // ~8.02
    ((bps.log10() - min_l) / (max_l - min_l)).clamp(0.06, 1.0)
}

fn format_compact_rate(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 {
        let mb = bps / (1024.0 * 1024.0);
        if mb >= 10.0 {
            format!("{mb:.0}M")
        } else {
            format!("{mb:.1}M")
        }
    } else if bps >= 1024.0 {
        format!("{:.0}K", bps / 1024.0)
    } else {
        format!("{:.0}B", bps.max(0.0))
    }
}

#[derive(Clone)]
pub struct ResourceWidgetBox {
    root: gtk4::Box,
    cpu_gauge: RadialGauge,
    cpu_sub: Label,
    ram_gauge: RadialGauge,
    ram_sub: Label,
    net_gauge: RadialGauge,
    net_sub: Label,
    sampler: Rc<RefCell<SamplerState>>,
    anim_source: Rc<RefCell<Option<glib::SourceId>>>,
}

impl ResourceWidgetBox {
    pub fn new() -> Self {
        let root = gtk4::Box::new(Orientation::Horizontal, 8);
        root.add_css_class("oneos-res-row");
        root.set_homogeneous(true);
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_halign(Align::Fill);
        root.set_valign(Align::Center);

        let (cpu_col, cpu_gauge, cpu_sub) = RadialGauge::new("CPU", "Load");
        let (ram_col, ram_gauge, ram_sub) = RadialGauge::new("RAM", "0.0/0G");
        let (net_col, net_gauge, net_sub) = RadialGauge::new("NET", "↑ 0B/s");

        root.append(&cpu_col);
        root.append(&ram_col);
        root.append(&net_col);

        let (rx0, tx0) = read_net_totals();
        let sampler = Rc::new(RefCell::new(SamplerState {
            cpu_prev: read_cpu_sample(),
            net_prev: NetSample {
                rx_bytes: rx0,
                tx_bytes: tx0,
                at: Some(Instant::now()),
            },
        }));

        let this = Self {
            root,
            cpu_gauge,
            cpu_sub,
            ram_gauge,
            ram_sub,
            net_gauge,
            net_sub,
            sampler,
            anim_source: Rc::new(RefCell::new(None)),
        };
        this.refresh();
        this
    }

    fn ensure_anim_timer(&self) {
        if self.anim_source.borrow().is_some() {
            return;
        }
        let me = self.clone();
        let src_ref = Rc::clone(&self.anim_source);
        let id = glib::timeout_add_local(Duration::from_millis(16), move || {
            let m1 = me.cpu_gauge.step_anim();
            let m2 = me.ram_gauge.step_anim();
            let m3 = me.net_gauge.step_anim();
            if m1 || m2 || m3 {
                glib::ControlFlow::Continue
            } else {
                src_ref.borrow_mut().take();
                glib::ControlFlow::Break
            }
        });
        *self.anim_source.borrow_mut() = Some(id);
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn start_polling(&self) {
        let this = self.clone();
        glib::timeout_add_local(Duration::from_secs(1), move || {
            this.refresh();
            glib::ControlFlow::Continue
        });
    }

    pub fn queue_redraw(&self) {
        self.cpu_gauge.queue_redraw();
        self.ram_gauge.queue_redraw();
        self.net_gauge.queue_redraw();
    }

    fn refresh(&self) {
        let mut st = self.sampler.borrow_mut();

        // CPU
        let cpu_frac = if let Some(cur) = read_cpu_sample() {
            let frac = if let Some(prev) = st.cpu_prev {
                let dt = cur.total.saturating_sub(prev.total);
                let di = cur.idle.saturating_sub(prev.idle);
                if dt > 0 {
                    dt.saturating_sub(di) as f64 / dt as f64
                } else {
                    0.0
                }
            } else {
                0.0
            };
            st.cpu_prev = Some(cur);
            frac
        } else {
            0.0
        };
        let cpu_pct = (cpu_frac * 100.0).round() as u32;
        let mut animate = self
            .cpu_gauge
            .set_target(cpu_frac, 0.0, &format!("{cpu_pct}%"));
        self.cpu_sub.set_text(if cpu_pct >= 80 {
            "High"
        } else if cpu_pct >= 40 {
            "Active"
        } else {
            "Load"
        });

        // RAM
        let (ram_frac, ram_txt) = read_mem_usage();
        let ram_pct = (ram_frac * 100.0).round() as u32;
        animate |= self
            .ram_gauge
            .set_target(ram_frac, 0.0, &format!("{ram_pct}%"));
        self.ram_sub.set_text(&ram_txt);

        // Internet / network speed
        let now = Instant::now();
        let (rx_now, tx_now) = read_net_totals();
        let (rx_bps, tx_bps) = if let Some(prev_at) = st.net_prev.at {
            let elapsed = now.duration_since(prev_at).as_secs_f64().max(0.1);
            let rx_d = rx_now.saturating_sub(st.net_prev.rx_bytes) as f64 / elapsed;
            let tx_d = tx_now.saturating_sub(st.net_prev.tx_bytes) as f64 / elapsed;
            (rx_d, tx_d)
        } else {
            (0.0, 0.0)
        };
        st.net_prev = NetSample {
            rx_bytes: rx_now,
            tx_bytes: tx_now,
            at: Some(now),
        };

        let rx_label = format_compact_rate(rx_bps);
        let tx_label = format_compact_rate(tx_bps);
        animate |= self.net_gauge.set_target(
            net_rate_fraction(rx_bps),
            net_rate_fraction(tx_bps),
            &rx_label,
        );
        self.net_sub.set_text(&format!("↑ {tx_label}/s"));
        if animate {
            self.ensure_anim_timer();
        }
        let _ = self.cpu_gauge.overlay.is_visible();
    }
}
