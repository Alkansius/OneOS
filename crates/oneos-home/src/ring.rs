//! Fixed-size (78x78) Cairo glowing ring overlay for OneOS Home circular app tiles.
//! Adapted directly from EON OS `eon-dock`:
//! - Idle: no border ring
//! - Minimized: glowing dashed accent ring (clearly highlights minimized/open apps on Home)
//! - Running / Active: glowing accent ring (soft outer halo + crisp bright inner ring)
//! - Split-screen (2-way / 4-way): glowing half-arc (180°) or quarter-arc (90°)

use std::cell::Cell;
use std::f64::consts::PI;
use std::rc::Rc;

use gtk4::cairo::{Antialias, Context, LineCap};
use gtk4::prelude::*;
use gtk4::{Align, DrawingArea};

pub const HOME_RING_SIZE: i32 = 78;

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
    kind: Rc<Cell<HomeRingKind>>,
}

impl HomeRingOverlay {
    pub fn new() -> Self {
        let kind = Rc::new(Cell::new(HomeRingKind::Idle));
        let area = DrawingArea::builder()
            .content_width(HOME_RING_SIZE)
            .content_height(HOME_RING_SIZE)
            .halign(Align::Center)
            .valign(Align::Center)
            .can_target(false)
            .build();

        let kind_draw = Rc::clone(&kind);
        area.set_draw_func(move |_, cr, w, h| {
            draw_home_ring(cr, w as f64, h as f64, kind_draw.get());
        });

        Self { area, kind }
    }

    pub fn widget(&self) -> &DrawingArea {
        &self.area
    }

    pub fn set_kind(&self, next: HomeRingKind) {
        if self.kind.get() != next {
            self.kind.set(next);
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

fn draw_home_ring(cr: &Context, width: f64, height: f64, kind: HomeRingKind) {
    let accent = eon_core::accent::current_accent();
    let (ar, ag, ab) = accent.rgb;
    let (br, bg, bb) = accent.bright_rgb;

    cr.set_antialias(Antialias::Best);
    let cx = width * 0.5;
    let cy = height * 0.5;
    let r = (width.min(height) * 0.5 - 3.6).max(6.0);

    cr.set_dash(&[], 0.0);
    cr.set_line_cap(LineCap::Round);

    match kind {
        HomeRingKind::Idle => {}
        HomeRingKind::Minimized => {
            cr.new_path();
            cr.arc(cx, cy, r, 0.0, 2.0 * PI);
            cr.set_line_width(5.6);
            cr.set_source_rgba(ar, ag, ab, 0.22);
            let _ = cr.stroke();

            cr.new_path();
            cr.arc(cx, cy, r, 0.0, 2.0 * PI);
            cr.set_line_width(2.0);
            cr.set_dash(&[6.5, 5.2], 0.0);
            cr.set_source_rgba(br, bg, bb, 0.88);
            let _ = cr.stroke();
        }
        HomeRingKind::Running { active } => {
            if active {
                cr.new_path();
                cr.arc(cx, cy, r, 0.0, 2.0 * PI);
                cr.set_line_width(6.6);
                cr.set_source_rgba(ar, ag, ab, 0.36);
                let _ = cr.stroke();

                cr.new_path();
                cr.arc(cx, cy, r, 0.0, 2.0 * PI);
                cr.set_line_width(2.4);
                cr.set_source_rgba(br, bg, bb, 0.98);
                let _ = cr.stroke();
            } else {
                cr.new_path();
                cr.arc(cx, cy, r, 0.0, 2.0 * PI);
                cr.set_line_width(5.2);
                cr.set_source_rgba(ar, ag, ab, 0.24);
                let _ = cr.stroke();

                cr.new_path();
                cr.arc(cx, cy, r, 0.0, 2.0 * PI);
                cr.set_line_width(2.0);
                cr.set_source_rgba(ar, ag, ab, 0.88);
                let _ = cr.stroke();
            }
        }
        HomeRingKind::Tiled { mask, active } => {
            if mask.is_full() {
                draw_home_ring(cr, width, height, HomeRingKind::Running { active });
                return;
            }
            cr.new_path();
            cr.arc(cx, cy, r, 0.0, 2.0 * PI);
            cr.set_line_width(1.2);
            cr.set_source_rgba(ar, ag, ab, 0.18);
            let _ = cr.stroke();

            let glow_w = if active { 6.8 } else { 5.4 };
            let glow_a = if active { 0.42 } else { 0.28 };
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
                    cr.set_source_rgba(br, bg, bb, 0.98);
                } else {
                    cr.set_source_rgba(ar, ag, ab, 0.90);
                }
                let _ = cr.stroke();
            }
        }
    }
}
