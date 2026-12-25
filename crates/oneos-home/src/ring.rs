//! Fixed-size (78x78) Cairo glowing ring overlay for OneOS Home circular app tiles.
//! Adapted directly from EON OS `eon-dock`:
//! - Idle: no border ring
//! - Minimized: glowing dashed accent ring (clearly highlights minimized/open apps on Home)
//! - Running / Active: glowing accent ring (soft outer halo + crisp bright inner ring)
//! - Split-screen (2-way / 4-way): glowing half-arc (180°) or quarter-arc (90°)

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::cairo::{Antialias, Context, LineCap};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Align, DrawingArea};

pub const HOME_RING_SIZE: i32 = 78;
const RING_ANIM_MS: f64 = 240.0;

/// 4-bit quadrant mask in clockwise order starting at 12 o'clock:
/// bit 0 = Top-Right (12..3), bit 1 = Bottom-Right (3..6),
/// bit 2 = Bottom-Left (6..9), bit 3 = Top-Left (9..12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TileMask(pub u8);

impl TileMask {
    pub const EMPTY: Self = Self(0);
    pub const TOP_RIGHT: Self = Self(1 << 0);
    pub const BOTTOM_RIGHT: Self = Self(1 << 1);
    pub const BOTTOM_LEFT: Self = Self(1 << 2);
    pub const TOP_LEFT: Self = Self(1 << 3);

    pub const RIGHT: Self = Self(Self::TOP_RIGHT.0 | Self::BOTTOM_RIGHT.0);
    pub const BOTTOM: Self = Self(Self::BOTTOM_RIGHT.0 | Self::BOTTOM_LEFT.0);
    pub const LEFT: Self = Self(Self::BOTTOM_LEFT.0 | Self::TOP_LEFT.0);
    pub const TOP: Self = Self(Self::TOP_LEFT.0 | Self::TOP_RIGHT.0);
    pub const ALL: Self = Self(0b1111);

    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim() {
            "top-left" | "quad-tl" => Some(Self::TOP_LEFT),
            "top-right" | "quad-tr" => Some(Self::TOP_RIGHT),
            "bottom-left" | "quad-bl" => Some(Self::BOTTOM_LEFT),
            "bottom-right" | "quad-br" => Some(Self::BOTTOM_RIGHT),
            "left" | "split-left" => Some(Self::LEFT),
            "right" | "split-right" => Some(Self::RIGHT),
            "top" => Some(Self::TOP),
            "bottom" => Some(Self::BOTTOM),
            _ => None,
        }
    }

    pub fn union(self, other: Self) -> Self {
        Self((self.0 | other.0) & Self::ALL.0)
    }

    pub fn is_empty(self) -> bool {
        (self.0 & Self::ALL.0) == 0
    }

    pub fn is_full(self) -> bool {
        (self.0 & Self::ALL.0) == Self::ALL.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HomeRingKind {
    #[default]
    Idle,
    Minimized,
    Running {
        active: bool,
    },
    Tiled {
        mask: TileMask,
        active: bool,
    },
}

#[derive(Clone)]
pub struct HomeRingOverlay {
    area: DrawingArea,
    prev_kind: Rc<Cell<HomeRingKind>>,
    kind: Rc<Cell<HomeRingKind>>,
    anim_start: Rc<Cell<Option<Instant>>>,
    anim_source: Rc<RefCell<Option<glib::SourceId>>>,
}

impl HomeRingOverlay {
    pub fn new() -> Self {
        let prev_kind = Rc::new(Cell::new(HomeRingKind::Idle));
        let kind = Rc::new(Cell::new(HomeRingKind::Idle));
        let anim_start = Rc::new(Cell::new(None::<Instant>));
        let anim_source = Rc::new(RefCell::new(None::<glib::SourceId>));
        let area = DrawingArea::builder()
            .content_width(HOME_RING_SIZE)
            .content_height(HOME_RING_SIZE)
            .halign(Align::Center)
            .valign(Align::Center)
            .can_target(false)
            .build();

        let prev_draw = Rc::clone(&prev_kind);
        let kind_draw = Rc::clone(&kind);
        let start_draw = Rc::clone(&anim_start);
        area.set_draw_func(move |_, cr, w, h| {
            if let Some(started) = start_draw.get() {
                let t = (started.elapsed().as_secs_f64() * 1000.0 / RING_ANIM_MS).clamp(0.0, 1.0);
                let inv = 1.0 - t;
                let ease = 1.0 - inv * inv * inv;
                let prev = prev_draw.get();
                let cur = kind_draw.get();
                if prev != HomeRingKind::Idle {
                    draw_home_ring(cr, w as f64, h as f64, prev, 1.0 - ease, 1.0);
                }
                if cur != HomeRingKind::Idle {
                    let radius_scale = if prev == HomeRingKind::Idle {
                        0.90 + 0.10 * ease
                    } else {
                        0.96 + 0.04 * ease
                    };
                    draw_home_ring(cr, w as f64, h as f64, cur, ease, radius_scale);
                }
            } else {
                draw_home_ring(cr, w as f64, h as f64, kind_draw.get(), 1.0, 1.0);
            }
        });

        Self {
            area,
            prev_kind,
            kind,
            anim_start,
            anim_source,
        }
    }

    pub fn widget(&self) -> &DrawingArea {
        &self.area
    }

    pub fn set_kind(&self, next: HomeRingKind) {
        let cur = self.kind.get();
        if cur != next {
            self.prev_kind.set(cur);
            self.kind.set(next);
            self.anim_start.set(Some(Instant::now()));
            if self.anim_source.borrow().is_none() {
                let area = self.area.clone();
                let start_ref = Rc::clone(&self.anim_start);
                let src_ref = Rc::clone(&self.anim_source);
                let id = glib::timeout_add_local(Duration::from_millis(16), move || {
                    area.queue_draw();
                    let done = start_ref
                        .get()
                        .is_none_or(|t| t.elapsed().as_secs_f64() * 1000.0 >= RING_ANIM_MS);
                    if done {
                        start_ref.set(None);
                        src_ref.borrow_mut().take();
                        area.queue_draw();
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
                *self.anim_source.borrow_mut() = Some(id);
            }
            self.area.queue_draw();
        }
    }

    pub fn queue_redraw(&self) {
        self.area.queue_draw();
    }
}

fn merged_quadrant_arcs(mask: TileMask, pad: f64) -> Vec<(f64, f64)> {
    let bits = mask.0 & 0b1111;
    if bits == 0 {
        return Vec::new();
    }
    let has = |q: usize| -> bool { (bits & (1 << (q % 4))) != 0 };

    let mut start_q = 0usize;
    for q in 0..4 {
        if has(q) && !has((q + 3) % 4) {
            start_q = q;
            break;
        }
    }

    let mut arcs = Vec::new();
    let mut visited = 0usize;
    let mut q = start_q;
    while visited < 4 {
        if !has(q) {
            q = (q + 1) % 4;
            visited += 1;
            continue;
        }
        let run_start = q;
        let mut run_len = 0usize;
        while visited < 4 && has(q) {
            q = (q + 1) % 4;
            run_len += 1;
            visited += 1;
        }
        let a0 = -PI * 0.5 + (run_start as f64) * (PI * 0.5) + pad;
        let a1 = -PI * 0.5 + ((run_start + run_len) as f64) * (PI * 0.5) - pad;
        if a1 > a0 {
            arcs.push((a0, a1));
        }
    }
    arcs
}

fn draw_home_ring(
    cr: &Context,
    width: f64,
    height: f64,
    kind: HomeRingKind,
    alpha_mul: f64,
    radius_scale: f64,
) {
    if alpha_mul <= 0.01 {
        return;
    }
    let accent = eon_core::accent::current_accent();
    let (ar, ag, ab) = accent.rgb;
    let (br, bg, bb) = accent.bright_rgb;

    cr.set_antialias(Antialias::Best);
    let cx = width * 0.5;
    let cy = height * 0.5;
    let r = ((width.min(height) * 0.5 - 3.6) * radius_scale).max(6.0);

    cr.set_dash(&[], 0.0);
    cr.set_line_cap(LineCap::Round);

    match kind {
        HomeRingKind::Idle => {}
        HomeRingKind::Minimized => {
            cr.new_path();
            cr.arc(cx, cy, r, 0.0, 2.0 * PI);
            cr.set_line_width(5.6);
            cr.set_source_rgba(ar, ag, ab, 0.22 * alpha_mul);
            let _ = cr.stroke();

            cr.new_path();
            cr.arc(cx, cy, r, 0.0, 2.0 * PI);
            cr.set_line_width(2.0);
            cr.set_dash(&[6.5, 5.2], 0.0);
            cr.set_source_rgba(br, bg, bb, 0.88 * alpha_mul);
            let _ = cr.stroke();
        }
        HomeRingKind::Running { active } => {
            if active {
                cr.new_path();
                cr.arc(cx, cy, r, 0.0, 2.0 * PI);
                cr.set_line_width(6.6);
                cr.set_source_rgba(ar, ag, ab, 0.36 * alpha_mul);
                let _ = cr.stroke();

                cr.new_path();
                cr.arc(cx, cy, r, 0.0, 2.0 * PI);
                cr.set_line_width(2.4);
                cr.set_source_rgba(br, bg, bb, 0.98 * alpha_mul);
                let _ = cr.stroke();
            } else {
                cr.new_path();
                cr.arc(cx, cy, r, 0.0, 2.0 * PI);
                cr.set_line_width(5.2);
                cr.set_source_rgba(ar, ag, ab, 0.24 * alpha_mul);
                let _ = cr.stroke();

                cr.new_path();
                cr.arc(cx, cy, r, 0.0, 2.0 * PI);
                cr.set_line_width(2.0);
                cr.set_source_rgba(ar, ag, ab, 0.88 * alpha_mul);
                let _ = cr.stroke();
            }
        }
        HomeRingKind::Tiled { mask, active } => {
            if mask.is_full() {
                draw_home_ring(
                    cr,
                    width,
                    height,
                    HomeRingKind::Running { active },
                    alpha_mul,
                    radius_scale,
                );
                return;
            }
            cr.new_path();
            cr.arc(cx, cy, r, 0.0, 2.0 * PI);
            cr.set_line_width(1.2);
            cr.set_source_rgba(ar, ag, ab, 0.18 * alpha_mul);
            let _ = cr.stroke();

            let glow_w = if active { 6.8 } else { 5.4 };
            let glow_a = (if active { 0.42 } else { 0.28 }) * alpha_mul;
            let stroke_w = if active { 2.5 } else { 2.1 };

            for (a0, a1) in merged_quadrant_arcs(mask, 0.09) {
                cr.new_path();
                cr.arc(cx, cy, r, a0, a1);
                cr.set_line_width(glow_w);
                cr.set_source_rgba(ar, ag, ab, glow_a);
                let _ = cr.stroke();

                cr.new_path();
                cr.arc(cx, cy, r, a0, a1);
                cr.set_line_width(stroke_w);
                if active {
                    cr.set_source_rgba(br, bg, bb, 0.98 * alpha_mul);
                } else {
                    cr.set_source_rgba(ar, ag, ab, 0.90 * alpha_mul);
                }
                let _ = cr.stroke();
            }
        }
    }
}
