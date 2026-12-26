//! Crisp pure-Cairo monochrome vector weather icons & wind direction arrows.
//!
//! Designed to look refined at BOTH hero size (~80px, frosted translucent fills +
//! subtle ambient glow + crisp 0.94 white outline) and mini timeline size (12–14px,
//! clean legible strokes >= 1.0px).
//!
//! Never uses `Operator::Clear` so GTK4 widget transparency is always preserved.

use std::f64::consts::PI;

use gtk4::cairo::{Context, LineCap, LineJoin, LinearGradient, RadialGradient};

fn draw_cloud_path(cr: &Context, ox: f64, oy: f64, s: f64) {
    // Sculpted balanced cloud centered roughly in [0.10..0.90, 0.36..0.78]
    cr.new_path();
    cr.move_to(ox + 0.28 * s, oy + 0.74 * s);
    cr.line_to(ox + 0.74 * s, oy + 0.74 * s);
    cr.arc(ox + 0.74 * s, oy + 0.61 * s, 0.13 * s, PI * 0.5, -PI * 0.42);
    cr.arc(ox + 0.56 * s, oy + 0.48 * s, 0.16 * s, -PI * 0.08, -PI * 0.96);
    cr.arc(ox + 0.36 * s, oy + 0.54 * s, 0.115 * s, -PI * 0.62, -PI * 1.18);
    cr.arc(ox + 0.27 * s, oy + 0.62 * s, 0.12 * s, -PI * 0.92, PI * 0.5);
    cr.close_path();
}

fn draw_cloud(cr: &Context, ox: f64, oy: f64, s: f64, stroke_w: f64, alpha: f64, muted: bool) {
    let is_hero = s >= 28.0;
    cr.set_line_join(LineJoin::Round);
    cr.set_line_cap(LineCap::Round);

    if is_hero && !muted {
        draw_cloud_path(cr, ox, oy + 0.015 * s, s);
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.20 * alpha);
        let _ = cr.fill();
    }

    draw_cloud_path(cr, ox, oy, s);
    if is_hero {
        let g = LinearGradient::new(ox, oy + 0.32 * s, ox, oy + 0.75 * s);
        if muted {
            g.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.22 * alpha);
            g.add_color_stop_rgba(1.0, 0.85, 0.92, 0.98, 0.10 * alpha);
        } else {
            g.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.28 * alpha);
            g.add_color_stop_rgba(1.0, 0.82, 0.92, 1.0, 0.12 * alpha);
        }
        let _ = cr.set_source(&g);
        let _ = cr.fill_preserve();
    } else {
        cr.set_source_rgba(1.0, 1.0, 1.0, if muted { 0.16 * alpha } else { 0.24 * alpha });
        let _ = cr.fill_preserve();
    }

    cr.set_source_rgba(1.0, 1.0, 1.0, if muted { 0.48 * alpha } else { 0.94 * alpha });
    cr.set_line_width(stroke_w);
    let _ = cr.stroke();
}

fn draw_sun(cr: &Context, cx: f64, cy: f64, r: f64, s: f64, stroke_w: f64, rays: usize) {
    let is_hero = s >= 28.0;
    cr.set_line_cap(LineCap::Round);

    if is_hero {
        let glow = RadialGradient::new(cx, cy, r * 0.2, cx, cy, r * 2.15);
        glow.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.22);
        glow.add_color_stop_rgba(0.55, 0.82, 0.93, 1.0, 0.08);
        glow.add_color_stop_rgba(1.0, 0.82, 0.93, 1.0, 0.0);
        let _ = cr.set_source(&glow);
        cr.new_path();
        cr.arc(cx, cy, r * 2.15, 0.0, 2.0 * PI);
        let _ = cr.fill();
    }

    // Core disc
    cr.new_path();
    cr.arc(cx, cy, r, 0.0, 2.0 * PI);
    cr.set_source_rgba(1.0, 1.0, 1.0, if is_hero { 0.24 } else { 0.28 });
    let _ = cr.fill_preserve();
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
    cr.set_line_width(stroke_w);
    let _ = cr.stroke();

    // Rays
    let inner = r * if is_hero { 1.38 } else { 1.48 };
    let outer = r * if is_hero { 1.92 } else { 2.05 };
    for i in 0..rays {
        let ang = (i as f64) * 2.0 * PI / (rays as f64);
        let ca = ang.cos();
        let sa = ang.sin();
        cr.new_path();
        cr.move_to(cx + ca * inner, cy + sa * inner);
        cr.line_to(cx + ca * outer, cy + sa * outer);
        cr.set_source_rgba(1.0, 1.0, 1.0, if is_hero && i % 2 == 1 { 0.72 } else { 0.92 });
        cr.set_line_width(if is_hero {
            (stroke_w * if i % 2 == 1 { 0.82 } else { 1.0 }).max(1.2)
        } else {
            stroke_w.max(0.9)
        });
        let _ = cr.stroke();
    }
}

fn draw_crescent(cr: &Context, cx: f64, cy: f64, r: f64, stroke_w: f64, is_hero: bool) {
    // True geometric crescent built with intersecting arc + arc_negative (zero Operator::Clear)
    let cut_dx = r * 0.44;
    let cut_dy = -r * 0.26;
    let cut_r = r * 0.82;

    let d = (cut_dx * cut_dx + cut_dy * cut_dy).sqrt();
    if d <= (r - cut_r).abs() || d >= r + cut_r {
        return;
    }
    let a = (r * r - cut_r * cut_r + d * d) / (2.0 * d);
    let h = (r * r - a * a).max(0.0).sqrt();
    let px = cx + a * cut_dx / d;
    let py = cy + a * cut_dy / d;
    let rx = -cut_dy * (h / d);
    let ry = cut_dx * (h / d);

    let (ix1, iy1) = (px + rx, py + ry);
    let (ix2, iy2) = (px - rx, py - ry);

    let outer_a1 = (iy1 - cy).atan2(ix1 - cx);
    let outer_a2 = (iy2 - cy).atan2(ix2 - cx);
    let inner_a1 = (iy1 - (cy + cut_dy)).atan2(ix1 - (cx + cut_dx));
    let inner_a2 = (iy2 - (cy + cut_dy)).atan2(ix2 - (cx + cut_dx));

    if is_hero {
        let glow = RadialGradient::new(cx - r * 0.2, cy + r * 0.15, r * 0.1, cx, cy, r * 1.9);
        glow.add_color_stop_rgba(0.0, 0.88, 0.94, 1.0, 0.20);
        glow.add_color_stop_rgba(1.0, 0.88, 0.94, 1.0, 0.0);
        let _ = cr.set_source(&glow);
        cr.new_path();
        cr.arc(cx, cy, r * 1.9, 0.0, 2.0 * PI);
        let _ = cr.fill();
    }

    cr.set_line_join(LineJoin::Round);
    cr.set_line_cap(LineCap::Round);
    cr.new_path();
    cr.arc(cx, cy, r, outer_a1, outer_a2);
    cr.arc_negative(cx + cut_dx, cy + cut_dy, cut_r, inner_a2, inner_a1);
    cr.close_path();

    cr.set_source_rgba(0.92, 0.96, 1.0, if is_hero { 0.26 } else { 0.30 });
    let _ = cr.fill_preserve();
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.94);
    cr.set_line_width(stroke_w);
    let _ = cr.stroke();
}

fn draw_diamond_star(cr: &Context, cx: f64, cy: f64, r: f64, alpha: f64) {
    let inner = r * 0.26;
    cr.new_path();
    cr.move_to(cx, cy - r);
    cr.line_to(cx + inner, cy - inner);
    cr.line_to(cx + r, cy);
    cr.line_to(cx + inner, cy + inner);
    cr.line_to(cx, cy + r);
    cr.line_to(cx - inner, cy + inner);
    cr.line_to(cx - r, cy);
    cr.line_to(cx - inner, cy - inner);
    cr.close_path();
    cr.set_source_rgba(1.0, 1.0, 1.0, alpha);
    let _ = cr.fill();
}

fn draw_snowflake(cr: &Context, cx: f64, cy: f64, r: f64, stroke_w: f64) {
    cr.set_line_cap(LineCap::Round);
    cr.set_source_rgba(0.94, 0.98, 1.0, 0.90);
    cr.set_line_width(stroke_w);
    for i in 0..3 {
        let ang = (i as f64) * PI / 3.0;
        let dx = ang.cos() * r;
        let dy = ang.sin() * r;
        cr.move_to(cx - dx, cy - dy);
        cr.line_to(cx + dx, cy + dy);
        let _ = cr.stroke();
    }
}

/// Draw a sleek monochrome vector weather icon inside `(x, y, size, size)`.
pub fn draw_monochrome_weather_icon(cr: &Context, x: f64, y: f64, size: f64, icon_name: &str) {
    let s = size.max(8.0);
    let is_hero = s >= 28.0;
    let stroke_w = if is_hero {
        (s * 0.036).clamp(1.8, 3.0)
    } else {
        (s * 0.095).clamp(0.95, 1.35)
    };

    cr.save().ok();
    cr.set_antialias(gtk4::cairo::Antialias::Best);

    match icon_name {
        "weather-clear" => {
            draw_sun(cr, x + s * 0.50, y + s * 0.50, s * 0.21, s, stroke_w, 8);
        }
        "weather-clear-night" => {
            draw_crescent(cr, x + s * 0.48, y + s * 0.52, s * 0.28, stroke_w, is_hero);
            draw_diamond_star(cr, x + s * 0.72, y + s * 0.27, s * 0.075, 0.92);
            if is_hero {
                draw_diamond_star(cr, x + s * 0.80, y + s * 0.47, s * 0.045, 0.70);
            }
        }
        "weather-few-clouds" => {
            draw_sun(cr, x + s * 0.62, y + s * 0.34, s * 0.135, s, stroke_w * 0.9, 6);
            draw_cloud(cr, x - s * 0.02, y + s * 0.04, s * 0.96, stroke_w, 1.0, false);
        }
        "weather-few-clouds-night" => {
            draw_crescent(cr, x + s * 0.65, y + s * 0.33, s * 0.175, stroke_w * 0.9, is_hero);
            if is_hero {
                draw_diamond_star(cr, x + s * 0.84, y + s * 0.20, s * 0.045, 0.78);
            }
            draw_cloud(cr, x - s * 0.03, y + s * 0.05, s * 0.96, stroke_w, 1.0, false);
        }
        "weather-fog" => {
            draw_cloud(cr, x + s * 0.02, y - s * 0.10, s * 0.92, stroke_w, 0.95, false);
            cr.set_line_cap(LineCap::Round);
            let lines = [
                (0.18, 0.74, 0.68, 0.86),
                (0.28, 0.82, 0.84, 0.60),
                (0.22, 0.90, 0.62, 0.38),
            ];
            for (x0, yy, x1, a) in lines {
                if !is_hero && yy > 0.86 {
                    continue;
                }
                cr.set_source_rgba(1.0, 1.0, 1.0, a);
                cr.set_line_width(stroke_w * if is_hero { 0.85 } else { 0.95 });
                cr.move_to(x + x0 * s, y + yy * s);
                cr.line_to(x + x1 * s, y + yy * s);
                let _ = cr.stroke();
            }
        }
        "weather-showers-scattered" => {
            draw_cloud(cr, x + s * 0.02, y - s * 0.11, s * 0.94, stroke_w, 1.0, false);
            cr.set_line_cap(LineCap::Round);
            cr.set_line_width(stroke_w * if is_hero { 0.82 } else { 0.95 });
            for (dx, dy, a) in [(0.34, 0.71, 0.85), (0.52, 0.74, 0.95), (0.69, 0.71, 0.78)] {
                cr.set_source_rgba(0.86, 0.94, 1.0, a);
                cr.move_to(x + dx * s, y + dy * s);
                cr.line_to(x + (dx - 0.05) * s, y + (dy + 0.11) * s);
                let _ = cr.stroke();
            }
        }
        "weather-showers" => {
            draw_cloud(cr, x + s * 0.01, y - s * 0.13, s * 0.96, stroke_w, 1.0, false);
            cr.set_line_cap(LineCap::Round);
            cr.set_line_width(stroke_w * if is_hero { 0.85 } else { 0.95 });
            for (dx, dy, len) in [
                (0.28, 0.69, 0.14),
                (0.43, 0.71, 0.18),
                (0.58, 0.69, 0.14),
                (0.72, 0.71, 0.17),
            ] {
                cr.set_source_rgba(0.86, 0.95, 1.0, 0.90);
                cr.move_to(x + dx * s, y + dy * s);
                cr.line_to(x + (dx - len * 0.42) * s, y + (dy + len) * s);
                let _ = cr.stroke();
            }
        }
        "weather-snow" => {
            draw_cloud(cr, x + s * 0.02, y - s * 0.12, s * 0.94, stroke_w, 1.0, false);
            let pts = [(0.32, 0.78), (0.51, 0.85), (0.69, 0.78)];
            if is_hero {
                for (dx, dy) in pts {
                    draw_snowflake(cr, x + dx * s, y + dy * s, s * 0.068, (stroke_w * 0.62).max(1.2));
                }
            } else {
                cr.set_source_rgba(0.95, 0.98, 1.0, 0.94);
                for (dx, dy) in pts {
                    cr.new_path();
                    cr.arc(x + dx * s, y + dy * s, s * 0.065, 0.0, 2.0 * PI);
                    let _ = cr.fill();
                }
            }
        }
        "weather-storm" => {
            draw_cloud(cr, x + s * 0.01, y - s * 0.13, s * 0.95, stroke_w, 1.0, false);
            // Crisp white geometric lightning bolt
            let bolt = [
                (0.53, 0.56),
                (0.41, 0.75),
                (0.51, 0.75),
                (0.45, 0.94),
                (0.64, 0.70),
                (0.53, 0.70),
            ];
            cr.new_path();
            for (i, &(bx, by)) in bolt.iter().enumerate() {
                if i == 0 {
                    cr.move_to(x + bx * s, y + by * s);
                } else {
                    cr.line_to(x + bx * s, y + by * s);
                }
            }
            cr.close_path();
            if is_hero {
                cr.set_source_rgba(0.82, 0.94, 1.0, 0.35);
                cr.set_line_width(stroke_w * 2.0);
                let _ = cr.stroke_preserve();
            }
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
            let _ = cr.fill();

            if is_hero {
                cr.set_line_cap(LineCap::Round);
                cr.set_line_width(stroke_w * 0.72);
                cr.set_source_rgba(0.84, 0.94, 1.0, 0.72);
                for dx in [0.29, 0.71] {
                    cr.move_to(x + dx * s, y + 0.70 * s);
                    cr.line_to(x + (dx - 0.05) * s, y + 0.82 * s);
                    let _ = cr.stroke();
                }
            }
        }
        _ => {
            // weather-overcast / default: layered architectural frosted clouds
            draw_cloud(cr, x + s * 0.14, y - s * 0.14, s * 0.78, stroke_w * 0.82, 0.86, true);
            draw_cloud(cr, x - s * 0.04, y + s * 0.06, s * 0.92, stroke_w, 1.0, false);
        }
    }

    cr.restore().ok();
}

/// Draw a minimalist monochrome wind-direction dart pointing in the wind flow direction.
/// Meteorological `wind_from_deg` is where wind blows *from* (0° = N), so adding 180° points downwind.
pub fn draw_wind_arrow(cr: &Context, cx: f64, cy: f64, radius: f64, wind_from_deg: f64) {
    let rad = (wind_from_deg + 180.0 - 90.0).to_radians();
    cr.save().ok();
    cr.set_antialias(gtk4::cairo::Antialias::Best);
    cr.translate(cx, cy);
    cr.rotate(rad);

    cr.new_path();
    cr.move_to(radius, 0.0);
    cr.line_to(-radius * 0.78, -radius * 0.68);
    cr.line_to(-radius * 0.34, 0.0);
    cr.line_to(-radius * 0.78, radius * 0.68);
    cr.close_path();

    cr.set_source_rgba(226.0 / 255.0, 240.0 / 255.0, 255.0 / 255.0, 0.88);
    let _ = cr.fill();
    cr.restore().ok();
}
