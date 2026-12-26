//! OneOS desktop system telemetry panel matching the unified dark-glass dashboard layout:
//!   1. RAM vertical rounded bar + `Free:` / `Used:` stats
//!   2. Storage semicircular arch gauge (`df -kP /`, cached every 10s)
//!   3. Processor & GPU real-time scrolling area charts (rolling 40-sample history)
//!
//! Zero-fork Linux `/proc` and `/sys/class/drm` sampling every 1s with self-stopping
//! 60fps ease-out animations (0% idle CPU once values settle).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::f64::consts::PI;
use std::fs;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use eon_core::accent;
use gtk4::cairo::{Antialias, Context, LineCap, LineJoin, LinearGradient};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Align, DrawingArea, Label, Orientation, Overlay};

const CPU_HISTORY_LEN: usize = 32;
const MAX_CPU_LINES: usize = 8;
const RAM_BAR_W: i32 = 28;
const RAM_BAR_H: i32 = 62;
const STORAGE_ARC_W: i32 = 76;
const STORAGE_ARC_H: i32 = 54;
const SPARK_CHART_W: i32 = 152;
const SPARK_CHART_H: i32 = 34;

#[derive(Clone, Copy, Default)]
struct CpuSample {
    total: u64,
    idle: u64,
}

#[derive(Clone, Default)]
struct StorageSnapshot {
    frac: f64,
    used_gb: f64,
    total_gb: f64,
}

struct SamplerState {
    cpu_prev_total: Option<CpuSample>,
    cpu_prev_cores: Vec<CpuSample>,
    last_storage_at: Option<Instant>,
    storage: StorageSnapshot,
}

fn read_f64_file(path: &std::path::Path) -> Option<f64> {
    fs::read_to_string(path).ok()?.trim().parse::<f64>().ok()
}

/// Multi-vendor zero-fork GPU load reader:
///   1. AMD `amdgpu` / modern DRM: `/sys/class/drm/card*/device/gpu_busy_percent`
///   2. Intel `i915` / `xe` fallback: frequency scaling ratio `(cur - min) / (max - min)`
fn read_gpu_usage() -> f64 {
    let Ok(rd) = fs::read_dir("/sys/class/drm") else {
        return 0.0;
    };
    let mut best_busy: Option<f64> = None;
    let mut best_freq_ratio: Option<f64> = None;
    for entry in rd.flatten() {
        let name = entry.file_name();
        let name_s = name.to_string_lossy();
        if !name_s.starts_with("card") || name_s.contains('-') {
            continue;
        }
        let card_dir = entry.path();
        if let Some(pct) = read_f64_file(&card_dir.join("device/gpu_busy_percent")) {
            let frac = (pct / 100.0).clamp(0.0, 1.0);
            best_busy = Some(best_busy.map_or(frac, |prev| prev.max(frac)));
            continue;
        }
        let freq_sets = [
            (
                "gt/gt0/rps_cur_freq_mhz",
                "gt/gt0/rps_min_freq_mhz",
                "gt/gt0/rps_RP0_freq_mhz",
            ),
            ("gt_cur_freq_mhz", "gt_min_freq_mhz", "gt_max_freq_mhz"),
        ];
        for (cur_p, min_p, max_p) in freq_sets {
            if let (Some(cur), Some(min), Some(max)) = (
                read_f64_file(&card_dir.join(cur_p)),
                read_f64_file(&card_dir.join(min_p)),
                read_f64_file(&card_dir.join(max_p)),
            ) && max > min
            {
                let ratio = ((cur - min) / (max - min)).clamp(0.0, 1.0);
                best_freq_ratio = Some(best_freq_ratio.map_or(ratio, |prev| prev.max(ratio)));
                break;
            }
        }
    }
    best_busy.or(best_freq_ratio).unwrap_or(0.0)
}

fn parse_cpu_line(line: &str) -> Option<CpuSample> {
    let mut parts = line.split_whitespace();
    let _label = parts.next()?;
    let vals: Vec<u64> = parts.filter_map(|s| s.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    let total: u64 = vals.iter().sum();
    let idle = vals[3].saturating_add(*vals.get(4).unwrap_or(&0));
    Some(CpuSample { total, idle })
}

fn read_cpu_samples() -> (Option<CpuSample>, Vec<CpuSample>) {
    let Ok(content) = fs::read_to_string("/proc/stat") else {
        return (None, Vec::new());
    };
    let mut total = None;
    let mut cores = Vec::new();
    for line in content.lines() {
        if line.starts_with("cpu ") {
            total = parse_cpu_line(line);
        } else if let Some(rest) = line.strip_prefix("cpu")
            && rest.chars().next().is_some_and(|c| c.is_ascii_digit())
            && let Some(sample) = parse_cpu_line(line)
        {
            cores.push(sample);
        } else if !cores.is_empty() && !line.starts_with("cpu") {
            break;
        }
    }
    if cores.is_empty()
        && let Some(tot) = total
    {
        cores.push(tot);
    }
    (total, cores)
}

fn sample_delta_frac(cur: CpuSample, prev: CpuSample) -> f64 {
    let dt = cur.total.saturating_sub(prev.total);
    let di = cur.idle.saturating_sub(prev.idle);
    if dt > 0 {
        (dt.saturating_sub(di) as f64 / dt as f64).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn bucket_core_fracs(core_fracs: &[f64], num_lines: usize) -> Vec<f64> {
    if core_fracs.is_empty() || num_lines == 0 {
        return vec![0.0; num_lines.max(1)];
    }
    let mut out = Vec::with_capacity(num_lines);
    let len = core_fracs.len();
    for b in 0..num_lines {
        let start = b * len / num_lines;
        let end = ((b + 1) * len / num_lines).max(start + 1).min(len);
        let sum: f64 = core_fracs[start..end].iter().sum();
        out.push((sum / (end - start) as f64).clamp(0.0, 1.0));
    }
    out
}

/// Returns `(used_fraction, free_gb, used_gb, total_gb)`.
fn read_mem_usage() -> (f64, f64, f64, f64) {
    let Ok(content) = fs::read_to_string("/proc/meminfo") else {
        return (0.0, 0.0, 0.0, 0.0);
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
        return (0.0, 0.0, 0.0, 0.0);
    }
    let used_kb = total_kb.saturating_sub(avail_kb);
    let kib_to_gb = 1024.0 * 1024.0;
    (
        used_kb as f64 / total_kb as f64,
        avail_kb as f64 / kib_to_gb,
        used_kb as f64 / kib_to_gb,
        total_kb as f64 / kib_to_gb,
    )
}

/// POSIX `df -kP /` works identically on both BusyBox (Alpine) and GNU coreutils.
fn read_root_storage() -> StorageSnapshot {
    let Ok(out) = Command::new("df")
        .args(["-kP", "/"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return StorageSnapshot::default();
    };
    if !out.status.success() {
        return StorageSnapshot::default();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let Some(data_line) = text.lines().nth(1) else {
        return StorageSnapshot::default();
    };
    let cols: Vec<&str> = data_line.split_whitespace().collect();
    if cols.len() < 4 {
        return StorageSnapshot::default();
    }
    let total_kb = cols[1].parse::<u64>().unwrap_or(0);
    let used_kb = cols[2].parse::<u64>().unwrap_or(0);
    if total_kb == 0 {
        return StorageSnapshot::default();
    }
    let kib_to_gb = 1024.0 * 1024.0;
    StorageSnapshot {
        frac: (used_kb as f64 / total_kb as f64).clamp(0.0, 1.0),
        used_gb: used_kb as f64 / kib_to_gb,
        total_gb: total_kb as f64 / kib_to_gb,
    }
}

fn format_gb_short(gb: f64) -> String {
    if gb >= 100.0 {
        format!("{gb:.0} GB")
    } else {
        format!("{gb:.1} GB")
    }
}

fn draw_rounded_rect(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - rad, y + rad, rad, -PI * 0.5, 0.0);
    cr.arc(x + w - rad, y + h - rad, rad, 0.0, PI * 0.5);
    cr.arc(x + rad, y + h - rad, rad, PI * 0.5, PI);
    cr.arc(x + rad, y + rad, rad, PI, 1.5 * PI);
    cr.close_path();
}

fn draw_ram_tank(cr: &Context, w: f64, h: f64, frac: f64) {
    cr.set_antialias(Antialias::Best);
    let pal = accent::current_accent();
    let (ar, ag, ab) = pal.rgb;
    let (br, bg, bb) = pal.bright_rgb;

    let pad = 0.75;
    let cw = (w - pad * 2.0).max(1.0);
    let ch = (h - pad * 2.0).max(1.0);
    let radius = 4.0;

    cr.save().ok();
    draw_rounded_rect(cr, pad, pad, cw, ch, radius);
    cr.clip();

    // Subtle muted track representing free memory
    cr.set_source_rgba(148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0, 0.16);
    let _ = cr.paint();

    let fill_frac = frac.clamp(0.0, 1.0);
    let fill_h = (ch * fill_frac).clamp(0.0, ch);
    if fill_h > 0.5 {
        let fy = pad + ch - fill_h;
        let grad = LinearGradient::new(0.0, pad + ch, 0.0, fy);
        grad.add_color_stop_rgba(0.0, ar, ag, ab, 0.88);
        grad.add_color_stop_rgba(1.0, br, bg, bb, 0.96);
        let _ = cr.set_source(&grad);
        cr.rectangle(pad, fy, cw, fill_h);
        let _ = cr.fill();

        // Crisp glowing meniscus highlight line
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.42);
        cr.set_line_width(1.2);
        cr.move_to(pad, fy + 0.6);
        cr.line_to(pad + cw, fy + 0.6);
        let _ = cr.stroke();
    }
    cr.restore().ok();

    draw_rounded_rect(cr, pad, pad, cw, ch, radius);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

fn draw_storage_arc(cr: &Context, w: f64, h: f64, frac: f64) {
    cr.set_antialias(Antialias::Best);
    cr.set_line_cap(LineCap::Round);

    let pal = accent::current_accent();
    let (ar, ag, ab) = pal.rgb;
    let (br, bg, bb) = pal.bright_rgb;

    let cx = w * 0.5;
    let cy = h * 0.64;
    let r = (w.min(h * 1.32) * 0.5 - 7.5).max(12.0);
    let stroke_w = 8.2;

    // 200° arch spanning smoothly over the top (170° -> 370°)
    let start = 170.0_f64.to_radians();
    let sweep = 200.0_f64.to_radians();
    let end_full = start + sweep;

    // Track
    cr.new_path();
    cr.arc(cx, cy, r, start, end_full);
    cr.set_line_width(stroke_w);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
    let _ = cr.stroke();

    // Glowing used arc
    let clamped = frac.clamp(0.0, 1.0);
    if clamped > 0.005 {
        let end_val = start + sweep * clamped;
        cr.new_path();
        cr.arc(cx, cy, r, start, end_val);
        cr.set_line_width(stroke_w + 4.0);
        cr.set_source_rgba(ar, ag, ab, 0.24);
        let _ = cr.stroke();

        cr.new_path();
        cr.arc(cx, cy, r, start, end_val);
        cr.set_line_width(stroke_w);
        let grad = LinearGradient::new(cx - r, cy, cx + r, cy);
        grad.add_color_stop_rgba(0.0, ar, ag, ab, 0.96);
        grad.add_color_stop_rgba(1.0, br, bg, bb, 1.0);
        let _ = cr.set_source(&grad);
        let _ = cr.stroke();
    }
}

fn trace_smooth_bezier(cr: &Context, coords: &[(f64, f64)]) {
    if coords.len() < 2 {
        return;
    }
    cr.move_to(coords[0].0, coords[0].1);
    for i in 0..(coords.len() - 1) {
        let (x0, y0) = coords[i];
        let (x1, y1) = coords[i + 1];
        let mid_x = (x0 + x1) * 0.5;
        cr.curve_to(mid_x, y0, mid_x, y1, x1, y1);
    }
}

fn draw_chart_grid(cr: &Context, left_pad: f64, top_pad: f64, pw: f64, ph: f64) {
    cr.select_font_face(
        "Inter",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Normal,
    );
    cr.set_font_size(6.5);
    for pct in [100, 50] {
        let frac = pct as f64 / 100.0;
        let y = top_pad + ph * (1.0 - frac);

        cr.set_source_rgba(1.0, 1.0, 1.0, 0.08);
        cr.set_line_width(0.8);
        cr.move_to(left_pad, y);
        cr.line_to(left_pad + pw, y);
        let _ = cr.stroke();

        cr.set_source_rgba(203.0 / 255.0, 213.0 / 255.0, 225.0 / 255.0, 0.48);
        let txt = format!("{pct}");
        let tx = if pct >= 100 { 0.0 } else { 4.5 };
        cr.move_to(tx, y + 2.2);
        let _ = cr.show_text(&txt);
    }

    // Axes baseline
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
    cr.set_line_width(0.8);
    cr.move_to(left_pad, top_pad);
    cr.line_to(left_pad, top_pad + ph);
    cr.line_to(left_pad + pw, top_pad + ph);
    let _ = cr.stroke();
}

fn draw_cpu_multicore_chart(cr: &Context, w: f64, h: f64, histories: &[VecDeque<f64>]) {
    cr.set_antialias(Antialias::Best);
    cr.set_line_join(LineJoin::Round);
    cr.set_line_cap(LineCap::Round);

    let left_pad = 18.0;
    let top_pad = 3.0;
    let right_pad = 2.0;
    let bot_pad = 3.0;
    let pw = (w - left_pad - right_pad).max(10.0);
    let ph = (h - top_pad - bot_pad).max(8.0);
    draw_chart_grid(cr, left_pad, top_pad, pw, ph);

    let Some(first) = histories.first() else {
        return;
    };
    let n = first.len();
    if n < 2 {
        return;
    }

    let step_x = pw / (n.saturating_sub(1).max(1) as f64);
    let base_y = top_pad + ph;
    let pal = accent::current_accent();
    let palette: [(f64, f64, f64); 8] = [
        pal.bright_rgb,
        (0.76, 0.94, 1.0),
        (0.32, 0.88, 0.74),
        (0.66, 0.76, 1.0),
        (0.45, 0.92, 0.95),
        (0.86, 0.92, 0.98),
        (0.26, 0.78, 0.88),
        (0.55, 0.84, 0.96),
    ];

    // Subtle max-envelope area fill for clean volumetric depth
    let env_coords: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            let max_v = histories
                .iter()
                .filter_map(|hist| hist.get(i).copied())
                .fold(0.0f64, f64::max);
            (
                left_pad + i as f64 * step_x,
                top_pad + ph * (1.0 - max_v.clamp(0.0, 1.0)),
            )
        })
        .collect();
    cr.new_path();
    cr.move_to(left_pad, base_y);
    cr.line_to(env_coords[0].0, env_coords[0].1);
    for i in 0..(n - 1) {
        let (x0, y0) = env_coords[i];
        let (x1, y1) = env_coords[i + 1];
        let mid_x = (x0 + x1) * 0.5;
        cr.curve_to(mid_x, y0, mid_x, y1, x1, y1);
    }
    cr.line_to(env_coords[n - 1].0, base_y);
    cr.close_path();

    let fill = LinearGradient::new(0.0, top_pad, 0.0, base_y);
    fill.add_color_stop_rgba(0.0, pal.bright_rgb.0, pal.bright_rgb.1, pal.bright_rgb.2, 0.24);
    fill.add_color_stop_rgba(1.0, pal.rgb.0, pal.rgb.1, pal.rgb.2, 0.02);
    let _ = cr.set_source(&fill);
    let _ = cr.fill();

    // Distinct smooth cubic Bezier curve per CPU core/bucket
    let line_w = if histories.len() <= 4 { 1.4 } else { 1.1 };
    for (idx, hist) in histories.iter().enumerate() {
        if hist.len() < 2 {
            continue;
        }
        let coords: Vec<(f64, f64)> = hist
            .iter()
            .enumerate()
            .map(|(i, val)| {
                (
                    left_pad + i as f64 * step_x,
                    top_pad + ph * (1.0 - val.clamp(0.0, 1.0)),
                )
            })
            .collect();
        let (r, g, b) = palette[idx % palette.len()];
        cr.new_path();
        trace_smooth_bezier(cr, &coords);
        cr.set_source_rgba(r, g, b, if idx < 2 { 0.96 } else { 0.80 });
        cr.set_line_width(line_w);
        let _ = cr.stroke();
    }
}

fn draw_area_chart(
    cr: &Context,
    w: f64,
    h: f64,
    history: &VecDeque<f64>,
    fill_rgb: (f64, f64, f64),
    stroke_rgb: (f64, f64, f64),
) {
    cr.set_antialias(Antialias::Best);
    cr.set_line_join(LineJoin::Round);
    cr.set_line_cap(LineCap::Round);

    let (ar, ag, ab) = fill_rgb;
    let (br, bg, bb) = stroke_rgb;

    let left_pad = 18.0;
    let top_pad = 3.0;
    let right_pad = 2.0;
    let bot_pad = 3.0;
    let pw = (w - left_pad - right_pad).max(10.0);
    let ph = (h - top_pad - bot_pad).max(8.0);
    draw_chart_grid(cr, left_pad, top_pad, pw, ph);

    if history.len() < 2 {
        return;
    }

    let n = history.len();
    let step_x = pw / (n.saturating_sub(1).max(1) as f64);
    let base_y = top_pad + ph;
    let coords: Vec<(f64, f64)> = history
        .iter()
        .enumerate()
        .map(|(i, val)| {
            (
                left_pad + i as f64 * step_x,
                top_pad + ph * (1.0 - val.clamp(0.0, 1.0)),
            )
        })
        .collect();

    // Filled gradient area under smooth Bezier curve
    cr.new_path();
    cr.move_to(left_pad, base_y);
    cr.line_to(coords[0].0, coords[0].1);
    for i in 0..(n - 1) {
        let (x0, y0) = coords[i];
        let (x1, y1) = coords[i + 1];
        let mid_x = (x0 + x1) * 0.5;
        cr.curve_to(mid_x, y0, mid_x, y1, x1, y1);
    }
    cr.line_to(coords[n - 1].0, base_y);
    cr.close_path();

    let fill = LinearGradient::new(0.0, top_pad, 0.0, base_y);
    fill.add_color_stop_rgba(0.0, br, bg, bb, 0.46);
    fill.add_color_stop_rgba(0.65, ar, ag, ab, 0.18);
    fill.add_color_stop_rgba(1.0, ar, ag, ab, 0.02);
    let _ = cr.set_source(&fill);
    let _ = cr.fill();

    // Crisp bright top smooth Bezier stroke
    cr.new_path();
    trace_smooth_bezier(cr, &coords);
    cr.set_source_rgba(br, bg, bb, 0.96);
    cr.set_line_width(1.35);
    let _ = cr.stroke();
}

#[derive(Clone)]
pub struct ResourceWidgetBox {
    root: gtk4::Box,
    ram_area: DrawingArea,
    ram_free_lbl: Label,
    ram_used_lbl: Label,
    ram_cur: Rc<Cell<f64>>,
    ram_target: Rc<Cell<f64>>,
    storage_area: DrawingArea,
    storage_title_lbl: Label,
    storage_pct_lbl: Label,
    storage_sub_lbl: Label,
    storage_cur: Rc<Cell<f64>>,
    storage_target: Rc<Cell<f64>>,
    cpu_area: DrawingArea,
    cpu_pct_lbl: Label,
    cpu_histories: Rc<RefCell<Vec<VecDeque<f64>>>>,
    cpu_display_last: Rc<RefCell<Vec<f64>>>,
    cpu_target_last: Rc<RefCell<Vec<f64>>>,
    cpu_num_lines: usize,
    gpu_area: DrawingArea,
    gpu_pct_lbl: Label,
    gpu_history: Rc<RefCell<VecDeque<f64>>>,
    gpu_display_last: Rc<Cell<f64>>,
    gpu_target_last: Rc<Cell<f64>>,
    sampler: Rc<RefCell<SamplerState>>,
    anim_source: Rc<RefCell<Option<glib::SourceId>>>,
}

impl ResourceWidgetBox {
    pub fn new() -> Self {
        let root = gtk4::Box::new(Orientation::Horizontal, 12);
        root.add_css_class("oneos-res-row");
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_halign(Align::Fill);
        root.set_valign(Align::Center);

        // --- 1. RAM Column Bar + Free/Used Stats ---
        let ram_cur = Rc::new(Cell::new(0.0f64));
        let ram_target = Rc::new(Cell::new(0.0f64));
        let ram_area = DrawingArea::builder()
            .content_width(RAM_BAR_W)
            .content_height(RAM_BAR_H)
            .halign(Align::Start)
            .valign(Align::End)
            .can_target(false)
            .build();
        let rc_draw = Rc::clone(&ram_cur);
        ram_area.set_draw_func(move |_, cr, w, h| {
            draw_ram_tank(cr, w as f64, h as f64, rc_draw.get());
        });

        let ram_title = Label::new(Some("RAM"));
        ram_title.add_css_class("oneos-res-title");
        ram_title.set_halign(Align::Start);

        let ram_free_lbl = Label::new(Some("Free: —"));
        ram_free_lbl.add_css_class("oneos-res-kv");
        ram_free_lbl.set_halign(Align::Start);

        let ram_used_lbl = Label::new(Some("Used: —"));
        ram_used_lbl.add_css_class("oneos-res-kv");
        ram_used_lbl.set_halign(Align::Start);

        let make_legend = |cls: &str, text: &str| {
            let dot = gtk4::Box::new(Orientation::Vertical, 0);
            dot.add_css_class("oneos-res-legend-dot");
            dot.add_css_class(cls);
            dot.set_valign(Align::Center);
            let lbl = Label::new(Some(text));
            lbl.add_css_class("oneos-res-legend-text");
            let b = gtk4::Box::new(Orientation::Horizontal, 4);
            b.set_valign(Align::Center);
            b.append(&dot);
            b.append(&lbl);
            b
        };

        let ram_stats = gtk4::Box::new(Orientation::Vertical, 3);
        ram_stats.set_valign(Align::End);
        ram_stats.set_margin_bottom(2);
        ram_stats.append(&ram_free_lbl);
        ram_stats.append(&ram_used_lbl);

        let ram_body = gtk4::Box::new(Orientation::Horizontal, 8);
        ram_body.set_valign(Align::Center);
        ram_body.append(&ram_area);
        ram_body.append(&ram_stats);

        let ram_legend = gtk4::Box::new(Orientation::Horizontal, 10);
        ram_legend.set_margin_top(2);
        ram_legend.append(&make_legend("is-used", "Used"));
        ram_legend.append(&make_legend("is-free", "Free"));

        let ram_col = gtk4::Box::new(Orientation::Vertical, 4);
        ram_col.set_valign(Align::Center);
        ram_col.append(&ram_title);
        ram_col.append(&ram_body);
        ram_col.append(&ram_legend);

        // --- 2. Storage Semicircular Arc Gauge ---
        let storage_cur = Rc::new(Cell::new(0.0f64));
        let storage_target = Rc::new(Cell::new(0.0f64));
        let storage_area = DrawingArea::builder()
            .content_width(STORAGE_ARC_W)
            .content_height(STORAGE_ARC_H)
            .halign(Align::Center)
            .valign(Align::Center)
            .can_target(false)
            .build();
        let sc_draw = Rc::clone(&storage_cur);
        storage_area.set_draw_func(move |_, cr, w, h| {
            draw_storage_arc(cr, w as f64, h as f64, sc_draw.get());
        });

        let storage_title_lbl = Label::new(Some("Storage"));
        storage_title_lbl.add_css_class("oneos-res-title");
        storage_title_lbl.set_halign(Align::Center);

        let storage_pct_lbl = Label::new(Some("0%"));
        storage_pct_lbl.add_css_class("oneos-res-pct");
        storage_pct_lbl.set_halign(Align::Center);
        storage_pct_lbl.set_valign(Align::End);
        storage_pct_lbl.set_margin_bottom(10);
        storage_pct_lbl.set_can_target(false);

        let storage_overlay = Overlay::new();
        storage_overlay.set_size_request(STORAGE_ARC_W, STORAGE_ARC_H);
        storage_overlay.set_halign(Align::Center);
        storage_overlay.set_valign(Align::Center);
        storage_overlay.set_child(Some(&storage_area));
        storage_overlay.add_overlay(&storage_pct_lbl);

        let storage_sub_lbl = Label::new(Some("0 / 0 GB"));
        storage_sub_lbl.add_css_class("oneos-res-sub");
        storage_sub_lbl.set_halign(Align::Center);

        let storage_col = gtk4::Box::new(Orientation::Vertical, 2);
        storage_col.set_valign(Align::Center);
        storage_col.set_halign(Align::Center);
        storage_col.append(&storage_title_lbl);
        storage_col.append(&storage_overlay);
        storage_col.append(&storage_sub_lbl);

        // --- 3. Stacked Per-Core Processor + GPU Smooth Bezier Charts ---
        let (init_cpu_total, init_cpu_cores) = read_cpu_samples();
        let detected_cores = init_cpu_cores.len().max(1);
        let cpu_num_lines = detected_cores.clamp(1, MAX_CPU_LINES);

        let mut init_cpu_histories = Vec::with_capacity(cpu_num_lines);
        for _ in 0..cpu_num_lines {
            let mut d = VecDeque::with_capacity(CPU_HISTORY_LEN);
            for _ in 0..CPU_HISTORY_LEN {
                d.push_back(0.0);
            }
            init_cpu_histories.push(d);
        }
        let mut init_gpu_hist = VecDeque::with_capacity(CPU_HISTORY_LEN);
        for _ in 0..CPU_HISTORY_LEN {
            init_gpu_hist.push_back(0.0);
        }
        let cpu_histories = Rc::new(RefCell::new(init_cpu_histories));
        let cpu_display_last = Rc::new(RefCell::new(vec![0.0f64; cpu_num_lines]));
        let cpu_target_last = Rc::new(RefCell::new(vec![0.0f64; cpu_num_lines]));

        let cpu_area = DrawingArea::builder()
            .content_width(SPARK_CHART_W)
            .content_height(SPARK_CHART_H)
            .hexpand(true)
            .halign(Align::Fill)
            .valign(Align::Center)
            .can_target(false)
            .build();
        let cpu_hist_draw = Rc::clone(&cpu_histories);
        cpu_area.set_draw_func(move |_, cr, w, h| {
            draw_cpu_multicore_chart(cr, w as f64, h as f64, &cpu_hist_draw.borrow());
        });

        let cpu_title_text = if detected_cores > 1 {
            format!("Processor · {detected_cores}C")
        } else {
            "Processor".to_string()
        };
        let cpu_title = Label::new(Some(&cpu_title_text));
        cpu_title.add_css_class("oneos-res-title");
        cpu_title.set_halign(Align::Start);
        cpu_title.set_hexpand(true);

        let cpu_pct_lbl = Label::new(Some("0%"));
        cpu_pct_lbl.add_css_class("oneos-res-sub");
        cpu_pct_lbl.set_halign(Align::End);

        let cpu_hdr = gtk4::Box::new(Orientation::Horizontal, 6);
        cpu_hdr.append(&cpu_title);
        cpu_hdr.append(&cpu_pct_lbl);

        let cpu_block = gtk4::Box::new(Orientation::Vertical, 2);
        cpu_block.set_hexpand(true);
        cpu_block.append(&cpu_hdr);
        cpu_block.append(&cpu_area);

        let gpu_history = Rc::new(RefCell::new(init_gpu_hist));
        let gpu_display_last = Rc::new(Cell::new(0.0f64));
        let gpu_target_last = Rc::new(Cell::new(0.0f64));

        let gpu_area = DrawingArea::builder()
            .content_width(SPARK_CHART_W)
            .content_height(SPARK_CHART_H)
            .hexpand(true)
            .halign(Align::Fill)
            .valign(Align::Center)
            .can_target(false)
            .build();
        let gpu_hist_draw = Rc::clone(&gpu_history);
        gpu_area.set_draw_func(move |_, cr, w, h| {
            draw_area_chart(
                cr,
                w as f64,
                h as f64,
                &gpu_hist_draw.borrow(),
                (0.38, 0.72, 0.98),
                (0.62, 0.86, 1.0),
            );
        });

        let gpu_title = Label::new(Some("GPU"));
        gpu_title.add_css_class("oneos-res-title");
        gpu_title.set_halign(Align::Start);
        gpu_title.set_hexpand(true);

        let gpu_pct_lbl = Label::new(Some("0%"));
        gpu_pct_lbl.add_css_class("oneos-res-sub");
        gpu_pct_lbl.set_halign(Align::End);

        let gpu_hdr = gtk4::Box::new(Orientation::Horizontal, 6);
        gpu_hdr.append(&gpu_title);
        gpu_hdr.append(&gpu_pct_lbl);

        let gpu_block = gtk4::Box::new(Orientation::Vertical, 2);
        gpu_block.set_hexpand(true);
        gpu_block.append(&gpu_hdr);
        gpu_block.append(&gpu_area);

        let charts_col = gtk4::Box::new(Orientation::Vertical, 4);
        charts_col.set_hexpand(true);
        charts_col.set_valign(Align::Center);
        charts_col.append(&cpu_block);
        charts_col.append(&gpu_block);

        root.append(&ram_col);
        root.append(&storage_col);
        root.append(&charts_col);

        let initial_storage = read_root_storage();
        let sampler = Rc::new(RefCell::new(SamplerState {
            cpu_prev_total: init_cpu_total,
            cpu_prev_cores: init_cpu_cores,
            last_storage_at: Some(Instant::now()),
            storage: initial_storage,
        }));

        let this = Self {
            root,
            ram_area,
            ram_free_lbl,
            ram_used_lbl,
            ram_cur,
            ram_target,
            storage_area,
            storage_title_lbl,
            storage_pct_lbl,
            storage_sub_lbl,
            storage_cur,
            storage_target,
            cpu_area,
            cpu_pct_lbl,
            cpu_histories,
            cpu_display_last,
            cpu_target_last,
            cpu_num_lines,
            gpu_area,
            gpu_pct_lbl,
            gpu_history,
            gpu_display_last,
            gpu_target_last,
            sampler,
            anim_source: Rc::new(RefCell::new(None)),
        };
        this.refresh();
        this
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn start_polling(&self) {
        let this = self.clone();
        glib::timeout_add_local(Duration::from_secs(3), move || {
            this.refresh();
            glib::ControlFlow::Continue
        });
    }

    pub fn queue_redraw(&self) {
        self.ram_area.queue_draw();
        self.storage_area.queue_draw();
        self.cpu_area.queue_draw();
        self.gpu_area.queue_draw();
    }

    fn ensure_anim_timer(&self) {
        if self.anim_source.borrow().is_some() {
            return;
        }
        let me = self.clone();
        let src_ref = Rc::clone(&self.anim_source);
        let id = glib::timeout_add_local(Duration::from_millis(33), move || {
            let mut moving = false;

            let rc = me.ram_cur.get();
            let rt = me.ram_target.get();
            if (rt - rc).abs() > 0.004 {
                me.ram_cur.set(rc + (rt - rc) * 0.15);
                me.ram_area.queue_draw();
                moving = true;
            } else {
                me.ram_cur.set(rt);
            }

            let sc = me.storage_cur.get();
            let st = me.storage_target.get();
            if (st - sc).abs() > 0.004 {
                me.storage_cur.set(sc + (st - sc) * 0.15);
                me.storage_area.queue_draw();
                moving = true;
            } else {
                me.storage_cur.set(st);
            }

            let mut cpu_moved = false;
            {
                let mut disp = me.cpu_display_last.borrow_mut();
                let tgt = me.cpu_target_last.borrow();
                let mut hists = me.cpu_histories.borrow_mut();
                for i in 0..disp.len().min(tgt.len()).min(hists.len()) {
                    let cc = disp[i];
                    let ct = tgt[i];
                    let next = if (ct - cc).abs() > 0.004 {
                        cpu_moved = true;
                        cc + (ct - cc) * 0.15
                    } else {
                        ct
                    };
                    disp[i] = next;
                    if let Some(back) = hists[i].back_mut() {
                        *back = next;
                    }
                }
            }
            if cpu_moved {
                me.cpu_area.queue_draw();
                moving = true;
            }

            let gc = me.gpu_display_last.get();
            let gt = me.gpu_target_last.get();
            if (gt - gc).abs() > 0.004 {
                let next = gc + (gt - gc) * 0.15;
                me.gpu_display_last.set(next);
                if let Some(back) = me.gpu_history.borrow_mut().back_mut() {
                    *back = next;
                }
                me.gpu_area.queue_draw();
                moving = true;
            } else {
                me.gpu_display_last.set(gt);
                if let Some(back) = me.gpu_history.borrow_mut().back_mut() {
                    *back = gt;
                }
            }

            if moving {
                glib::ControlFlow::Continue
            } else {
                src_ref.borrow_mut().take();
                me.queue_redraw();
                glib::ControlFlow::Break
            }
        });
        *self.anim_source.borrow_mut() = Some(id);
    }

    fn refresh(&self) {
        let mut st = self.sampler.borrow_mut();

        // CPU (aggregate label + per-core smooth EMA histories)
        let (cur_total, cur_cores) = read_cpu_samples();
        let cpu_total_frac = if let (Some(cur), Some(prev)) = (cur_total, st.cpu_prev_total) {
            sample_delta_frac(cur, prev)
        } else {
            0.0
        };
        st.cpu_prev_total = cur_total;
        let cpu_pct = (cpu_total_frac * 100.0).round() as u32;
        self.cpu_pct_lbl.set_text(&format!("{cpu_pct}%"));

        let mut core_fracs = Vec::with_capacity(cur_cores.len());
        for (i, &cur) in cur_cores.iter().enumerate() {
            let frac = st
                .cpu_prev_cores
                .get(i)
                .map(|&prev| sample_delta_frac(cur, prev))
                .unwrap_or(0.0);
            core_fracs.push(frac);
        }
        st.cpu_prev_cores = cur_cores;
        let bucketed = bucket_core_fracs(&core_fracs, self.cpu_num_lines);
        {
            let mut hists = self.cpu_histories.borrow_mut();
            let mut disp = self.cpu_display_last.borrow_mut();
            let mut tgt = self.cpu_target_last.borrow_mut();
            for i in 0..self.cpu_num_lines {
                let pv = tgt[i];
                let raw = bucketed[i];
                let smoothed = pv * 0.30 + raw * 0.70;
                if let Some(back) = hists[i].back_mut() {
                    *back = pv;
                }
                if hists[i].len() >= CPU_HISTORY_LEN {
                    hists[i].pop_front();
                }
                hists[i].push_back(pv);
                disp[i] = pv;
                tgt[i] = smoothed;
            }
        }

        // GPU (multi-vendor AMD amdgpu / Intel i915 & xe, EMA smoothed)
        let gpu_raw = read_gpu_usage();
        let gpu_pct = (gpu_raw * 100.0).round() as u32;
        self.gpu_pct_lbl.set_text(&format!("{gpu_pct}%"));
        let prev_gpu = {
            let mut h = self.gpu_history.borrow_mut();
            let pv = self.gpu_target_last.get();
            if let Some(back) = h.back_mut() {
                *back = pv;
            }
            if h.len() >= CPU_HISTORY_LEN {
                h.pop_front();
            }
            h.push_back(pv);
            pv
        };
        let gpu_smoothed = prev_gpu * 0.30 + gpu_raw * 0.70;
        self.gpu_display_last.set(prev_gpu);
        self.gpu_target_last.set(gpu_smoothed);

        // RAM
        let (ram_frac, free_gb, used_gb, _total_gb) = read_mem_usage();
        self.ram_target.set(ram_frac.clamp(0.0, 1.0));
        self.ram_free_lbl
            .set_text(&format!("Free: {}", format_gb_short(free_gb)));
        self.ram_used_lbl
            .set_text(&format!("Used: {}", format_gb_short(used_gb)));

        // Storage (refresh every 30s to keep idle overhead near zero)
        let need_storage = st
            .last_storage_at
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(30));
        if need_storage {
            st.storage = read_root_storage();
            st.last_storage_at = Some(Instant::now());
        }
        let s = &st.storage;
        self.storage_target.set(s.frac);
        if s.total_gb > 0.0 {
            self.storage_title_lbl
                .set_text(&format!("Storage · {:.0}G", s.total_gb));
            let spct = (s.frac * 100.0).round() as u32;
            self.storage_pct_lbl.set_text(&format!("{spct}%"));
            self.storage_sub_lbl
                .set_text(&format!("Used {}", format_gb_short(s.used_gb)));
        }

        self.queue_redraw();
        self.ensure_anim_timer();
    }
}
