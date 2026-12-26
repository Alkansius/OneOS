use std::cell::{Cell, RefCell};
use std::fs;
use std::rc::Rc;

use eon_core::telemetry;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropDown, Label, Orientation, Scale, StringList, Switch,
};

use crate::i18n::tr;
use super::{
    gsettings_get, gsettings_set, make_card, make_group_title, make_page_container,
    make_row_with_widget, make_switch_row, run_cmd, run_cmd_status, xdg_config_home,
};

#[derive(Clone, Debug)]
struct OutputMode {
    width: i32,
    height: i32,
    refresh: f64,
    current: bool,
    preferred: bool,
}

impl OutputMode {
    fn label(&self) -> String {
        if self.preferred {
            format!("{} × {}  ({:.0} Hz · Preferred)", self.width, self.height, self.refresh)
        } else {
            format!("{} × {}  ({:.0} Hz)", self.width, self.height, self.refresh)
        }
    }

    fn cli_arg(&self) -> String {
        format!("{}x{}@{:.3}", self.width, self.height, self.refresh)
    }
}

#[derive(Clone, Debug)]
struct DisplayOutput {
    name: String,
    description: String,
    enabled: bool,
    scale: f64,
    transform: String,
    pos_x: i32,
    pos_y: i32,
    modes: Vec<OutputMode>,
}

fn parse_wlr_randr() -> Vec<DisplayOutput> {
    let Some(raw) = run_cmd("wlr-randr", &[]) else {
        return Vec::new();
    };
    let mut outputs: Vec<DisplayOutput> = Vec::new();
    let mut in_modes = false;

    for line in raw.lines() {
        if !line.starts_with(' ') && !line.starts_with('\t') && !line.trim().is_empty() {
            let mut parts = line.splitn(2, ' ');
            let name = parts.next().unwrap_or("").trim().to_string();
            let desc = parts
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"')
                .to_string();
            outputs.push(DisplayOutput {
                name,
                description: desc,
                enabled: true,
                scale: 1.0,
                transform: "normal".to_string(),
                pos_x: 0,
                pos_y: 0,
                modes: Vec::new(),
            });
            in_modes = false;
            continue;
        }
        let Some(cur) = outputs.last_mut() else {
            continue;
        };
        let t = line.trim();
        if let Some(val) = t.strip_prefix("Enabled:") {
            cur.enabled = val.trim() == "yes";
            in_modes = false;
        } else if t == "Modes:" {
            in_modes = true;
        } else if let Some(val) = t.strip_prefix("Position:") {
            in_modes = false;
            if let Some((xs, ys)) = val.trim().split_once(',') {
                cur.pos_x = xs.trim().parse().unwrap_or(0);
                cur.pos_y = ys.trim().parse().unwrap_or(0);
            }
        } else if let Some(val) = t.strip_prefix("Transform:") {
            in_modes = false;
            cur.transform = val.trim().to_string();
        } else if let Some(val) = t.strip_prefix("Scale:") {
            in_modes = false;
            cur.scale = val.trim().parse::<f64>().unwrap_or(1.0).clamp(0.5, 3.0);
        } else if in_modes && t.contains(" px, ") {
            // e.g. "1920x1080 px, 60.000000 Hz (preferred, current)"
            let current = t.contains("current");
            let preferred = t.contains("preferred");
            let mut parts = t.split(" px, ");
            if let (Some(res), Some(rest)) = (parts.next(), parts.next())
                && let Some((ws, hs)) = res.trim().split_once('x')
                && let (Ok(w), Ok(h)) = (ws.parse::<i32>(), hs.parse::<i32>())
            {
                let hz = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(60.0);
                cur.modes.push(OutputMode {
                    width: w,
                    height: h,
                    refresh: hz,
                    current,
                    preferred,
                });
            }
        }
    }

    outputs
}

fn save_display_startup_cmd(cmd_line: &str) {
    let path = xdg_config_home().join("eon-de").join("displays.sh");
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let script = format!(
        "#!/bin/sh\n# Auto-saved by Settings -> Displays\ncommand -v wlr-randr >/dev/null 2>&1 && {cmd_line}\n"
    );
    let _ = fs::write(&path, script);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o755));
    }
}

pub fn build_displays_panel() -> GtkBox {
    let page = make_page_container();
    let outputs = Rc::new(RefCell::new(parse_wlr_randr()));
    let selected_idx = Rc::new(Cell::new(0usize));

    if outputs.borrow().is_empty() {
        page.append(&make_group_title("Displays"));
        let msg = Label::new(Some(tr("No Wayland outputs reported by wlr-randr")));
        msg.add_css_class("eon-row-sub");
        page.append(&make_card(vec![make_row_with_widget(
            "Display Server",
            Some("Connect a monitor or run inside an active EON Frame Wayland session"),
            &msg,
        )]));
        return page;
    }

    // Visual Monitor Stage (Switchboard-style schematic monitor cards)
    page.append(&make_group_title("Connected Monitors"));
    let stage = GtkBox::new(Orientation::Horizontal, 16);
    stage.add_css_class("eon-display-stage");
    stage.set_halign(Align::Fill);
    stage.set_hexpand(true);

    let stage_center = GtkBox::new(Orientation::Horizontal, 16);
    stage_center.set_halign(Align::Center);
    stage_center.set_valign(Align::Center);
    stage_center.set_hexpand(true);
    stage.append(&stage_center);
    page.append(&stage);

    let controls_slot = GtkBox::new(Orientation::Vertical, 6);
    page.append(&controls_slot);

    let status_lbl = Label::new(None);
    status_lbl.set_halign(Align::Start);
    status_lbl.set_margin_top(6);
    page.append(&status_lbl);

    let rebuild_all: Rc<RefCell<Option<Box<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let rebuild_ref = Rc::clone(&rebuild_all);

    let build_fn = {
        let outputs = Rc::clone(&outputs);
        let selected_idx = Rc::clone(&selected_idx);
        let stage_center = stage_center.clone();
        let controls_slot = controls_slot.clone();
        let status_lbl = status_lbl.clone();
        let rebuild_ref = Rc::clone(&rebuild_ref);

        move || {
            while let Some(c) = stage_center.first_child() {
                stage_center.remove(&c);
            }
            while let Some(c) = controls_slot.first_child() {
                controls_slot.remove(&c);
            }

            let list = outputs.borrow().clone();
            if list.is_empty() {
                return;
            }
            let sel = selected_idx.get().min(list.len() - 1);

            for (i, out) in list.iter().enumerate() {
                let inner = GtkBox::new(Orientation::Vertical, 4);
                inner.set_halign(Align::Center);
                inner.set_valign(Align::Center);

                let name_lbl = Label::new(Some(&out.name));
                name_lbl.add_css_class("eon-row-title");
                let active_mode = out
                    .modes
                    .iter()
                    .find(|m| m.current)
                    .or_else(|| out.modes.first())
                    .map(|m| format!("{}×{} · {:.0} Hz", m.width, m.height, m.refresh))
                    .unwrap_or_else(|| "Auto".to_string());
                let sub_lbl = Label::new(Some(&active_mode));
                sub_lbl.add_css_class("eon-row-sub");

                let scale_pill = Label::new(Some(&format!("{}%", (out.scale * 100.0).round() as i32)));
                scale_pill.add_css_class(if i == sel {
                    "eon-pill-accent"
                } else {
                    "eon-pill-muted"
                });
                scale_pill.set_halign(Align::Center);

                inner.append(&name_lbl);
                inner.append(&sub_lbl);
                inner.append(&scale_pill);

                let box_btn = Button::builder().child(&inner).has_frame(false).build();
                box_btn.add_css_class("eon-monitor-box");
                if i == sel {
                    box_btn.add_css_class("is-active");
                }
                let sel_cell = Rc::clone(&selected_idx);
                let rr = Rc::clone(&rebuild_ref);
                box_btn.connect_clicked(move |_| {
                    sel_cell.set(i);
                    if let Some(f) = rr.borrow().as_ref() {
                        f();
                    }
                });
                stage_center.append(&box_btn);
            }

            let cur = list[sel].clone();
            let chosen_scale = Rc::new(Cell::new(cur.scale));
            let chosen_enabled = Rc::new(Cell::new(cur.enabled));

            controls_slot.append(&make_group_title(&format!(
                "Configuration — {}",
                if cur.description.is_empty() {
                    cur.name.clone()
                } else {
                    format!("{} ({})", cur.name, cur.description)
                }
            )));

            let mut rows = Vec::new();

            // Enable/Disable switch when multiple monitors exist
            if list.len() > 1 {
                let en_cell = Rc::clone(&chosen_enabled);
                rows.push(make_switch_row(
                    "Enabled",
                    Some("Turn this output on or off"),
                    cur.enabled,
                    move |on| en_cell.set(on),
                ));
            }

            // Resolution & Refresh Rate dropdown
            let mode_labels: Vec<String> = cur.modes.iter().map(|m| m.label()).collect();
            let mode_refs: Vec<&str> = mode_labels.iter().map(|s| s.as_str()).collect();
            let cur_mode_idx = cur.modes.iter().position(|m| m.current).unwrap_or(0) as u32;
            let mode_dd = DropDown::new(Some(StringList::new(&mode_refs)), gtk4::Expression::NONE);
            if !cur.modes.is_empty() {
                mode_dd.set_selected(cur_mode_idx);
                rows.push(make_row_with_widget(
                    "Resolution & Refresh Rate",
                    Some("Available hardware display modes"),
                    &mode_dd,
                ));
            }

            // Scale (HiDPI) quick segmented presets + fractional fine slider!
            let presets: &[f64] = &[1.0, 1.25, 1.5, 1.75, 2.0];
            let seg_box = GtkBox::new(Orientation::Horizontal, 6);
            let preset_btns: Rc<RefCell<Vec<(f64, Button)>>> = Rc::new(RefCell::new(Vec::new()));

            let scale_slider = Scale::with_range(Orientation::Horizontal, 1.0, 2.5, 0.05);
            scale_slider.set_value(cur.scale);
            scale_slider.set_draw_value(false);
            scale_slider.set_size_request(180, -1);

            let scale_val_lbl = Label::new(Some(&format!("{}%", (cur.scale * 100.0).round() as i32)));
            scale_val_lbl.add_css_class("eon-pill-accent");

            for &sc in presets {
                let btn = Button::with_label(&format!("{}%", (sc * 100.0).round() as i32));
                btn.add_css_class("eon-seg-btn");
                if (cur.scale - sc).abs() < 0.03 {
                    btn.add_css_class("is-active");
                }
                let sc_cell = Rc::clone(&chosen_scale);
                let sl = scale_slider.clone();
                let lbl = scale_val_lbl.clone();
                let all_p = Rc::clone(&preset_btns);
                btn.connect_clicked(move |_| {
                    sc_cell.set(sc);
                    sl.set_value(sc);
                    lbl.set_text(&format!("{}%", (sc * 100.0).round() as i32));
                    for (val, b) in all_p.borrow().iter() {
                        if (*val - sc).abs() < 0.03 {
                            b.add_css_class("is-active");
                        } else {
                            b.remove_css_class("is-active");
                        }
                    }
                });
                seg_box.append(&btn);
                preset_btns.borrow_mut().push((sc, btn));
            }
            rows.push(make_row_with_widget(
                "Scale (Масштаб)",
                Some("Adjust UI size for standard & HiDPI monitors"),
                &seg_box,
            ));

            let slider_wrap = GtkBox::new(Orientation::Horizontal, 10);
            slider_wrap.append(&scale_slider);
            slider_wrap.append(&scale_val_lbl);
            {
                let sc_cell = Rc::clone(&chosen_scale);
                let lbl = scale_val_lbl.clone();
                let all_p = Rc::clone(&preset_btns);
                scale_slider.connect_value_changed(move |s| {
                    let v = (s.value() * 20.0).round() / 20.0;
                    sc_cell.set(v);
                    lbl.set_text(&format!("{}%", (v * 100.0).round() as i32));
                    for (val, b) in all_p.borrow().iter() {
                        if (*val - v).abs() < 0.03 {
                            b.add_css_class("is-active");
                        } else {
                            b.remove_css_class("is-active");
                        }
                    }
                });
            }
            rows.push(make_row_with_widget(
                "Fine Fractional Scale",
                Some("100% – 250% in 5% increments"),
                &slider_wrap,
            ));

            // Orientation / Transform
            let transforms = ["normal", "90", "180", "270"];
            let transform_labels = ["Landscape (Normal)", "Portrait Right (90°)", "Flipped (180°)", "Portrait Left (270°)"];
            let tr_idx = transforms
                .iter()
                .position(|&t| t == cur.transform)
                .unwrap_or(0) as u32;
            let tr_dd = DropDown::new(Some(StringList::new(&transform_labels)), gtk4::Expression::NONE);
            tr_dd.set_selected(tr_idx);
            rows.push(make_row_with_widget(
                "Orientation",
                Some("Rotate monitor output"),
                &tr_dd,
            ));

            // Multi-monitor arrangement when 2+ outputs
            let pos_labels = ["Keep Current Position", "Place Right of Primary", "Place Left of Primary", "Mirror Primary (0, 0)"];
            let pos_dd = DropDown::new(Some(StringList::new(&pos_labels)), gtk4::Expression::NONE);
            if list.len() > 1 && sel > 0 {
                pos_dd.set_selected(0);
                rows.push(make_row_with_widget(
                    "Multi-Monitor Position",
                    Some("Arrange relative to primary display"),
                    &pos_dd,
                ));
            }

            controls_slot.append(&make_card(rows));

            // Apply & Save bar
            let btn_row = GtkBox::new(Orientation::Horizontal, 10);
            btn_row.set_halign(Align::End);
            btn_row.set_margin_top(12);

            let refresh_btn = Button::with_label(tr("Detect Displays"));
            refresh_btn.add_css_class("eon-btn");
            {
                let outputs_r = Rc::clone(&outputs);
                let rr = Rc::clone(&rebuild_ref);
                refresh_btn.connect_clicked(move |_| {
                    *outputs_r.borrow_mut() = parse_wlr_randr();
                    if let Some(f) = rr.borrow().as_ref() {
                        f();
                    }
                });
            }

            let apply_btn = Button::with_label(tr("Apply & Save"));
            apply_btn.add_css_class("eon-btn-primary");
            {
                let out_name = cur.name.clone();
                let cur_modes = cur.modes.clone();
                let mode_dd = mode_dd.clone();
                let tr_dd = tr_dd.clone();
                let pos_dd = pos_dd.clone();
                let sc_cell = Rc::clone(&chosen_scale);
                let en_cell = Rc::clone(&chosen_enabled);
                let outputs_ref = Rc::clone(&outputs);
                let list_len = list.len();
                let primary_w = list
                    .first()
                    .and_then(|o| o.modes.iter().find(|m| m.current).or(o.modes.first()))
                    .map(|m| (m.width as f64 / list[0].scale).round() as i32)
                    .unwrap_or(1920);
                let status_lbl = status_lbl.clone();
                let rr = Rc::clone(&rebuild_ref);

                apply_btn.connect_clicked(move |_| {
                    let mut args: Vec<String> = vec!["--output".into(), out_name.clone()];
                    if !en_cell.get() && list_len > 1 {
                        args.push("--off".into());
                    } else {
                        args.push("--on".into());
                        if let Some(m) = cur_modes.get(mode_dd.selected() as usize) {
                            args.push("--mode".into());
                            args.push(m.cli_arg());
                        }
                        args.push("--scale".into());
                        args.push(format!("{:.2}", sc_cell.get()));
                        let tr = transforms
                            .get(tr_dd.selected() as usize)
                            .copied()
                            .unwrap_or("normal");
                        args.push("--transform".into());
                        args.push(tr.into());

                        if list_len > 1 && sel > 0 {
                            match pos_dd.selected() {
                                1 => {
                                    args.push("--pos".into());
                                    args.push(format!("{primary_w},0"));
                                }
                                2 => {
                                    let my_w = cur_modes
                                        .get(mode_dd.selected() as usize)
                                        .map(|m| (m.width as f64 / sc_cell.get()).round() as i32)
                                        .unwrap_or(1920);
                                    args.push("--pos".into());
                                    args.push(format!("-{my_w},0"));
                                }
                                3 => {
                                    args.push("--pos".into());
                                    args.push("0,0".into());
                                }
                                _ => {}
                            }
                        }
                    }

                    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
                    match run_cmd_status("wlr-randr", &arg_refs) {
                        Ok(_) => {
                            let cmd_line = format!("wlr-randr {}", args.join(" "));
                            save_display_startup_cmd(&cmd_line);
                            status_lbl.remove_css_class("eon-status-err");
                            status_lbl.add_css_class("eon-status-ok");
                            status_lbl.set_text(&format!(
                                "Applied to {out_name} (scale {}%) and saved for next login.",
                                (sc_cell.get() * 100.0).round() as i32
                            ));
                            *outputs_ref.borrow_mut() = parse_wlr_randr();
                            if let Some(f) = rr.borrow().as_ref() {
                                f();
                            }
                        }
                        Err(e) => {
                            status_lbl.remove_css_class("eon-status-ok");
                            status_lbl.add_css_class("eon-status-err");
                            status_lbl.set_text(&format!("Failed to apply display settings: {e}"));
                        }
                    }
                });
            }

            btn_row.append(&refresh_btn);
            btn_row.append(&apply_btn);
            controls_slot.append(&btn_row);
        }
    };

    *rebuild_all.borrow_mut() = Some(Box::new(build_fn));
    if let Some(f) = rebuild_all.borrow().as_ref() {
        f();
    }

    page
}

fn read_source_volume() -> (u8, bool) {
    if let Some(text) = run_cmd("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"]) {
        let muted = text.contains("[MUTED]");
        let pct = text
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<f64>().ok())
            .map(|v| (v * 100.0).round().clamp(0.0, 100.0) as u8)
            .unwrap_or(60);
        return (pct, muted);
    }
    (60, false)
}

fn list_pactl_devices(kind: &str) -> Vec<(String, String)> {
    let Some(raw) = run_cmd("pactl", &["list", kind]) else {
        return Vec::new();
    };
    let mut devices: Vec<(String, String)> = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_desc: Option<String> = None;

    let flush = |out: &mut Vec<(String, String)>,
                 name: &mut Option<String>,
                 desc: &mut Option<String>| {
        if let Some(n) = name.take() {
            let is_monitor = kind == "sources" && n.ends_with(".monitor");
            let d = desc.take().filter(|s| !s.is_empty()).unwrap_or_else(|| n.clone());
            if !is_monitor && !n.is_empty() {
                out.push((n, d));
            }
        } else {
            desc.take();
        }
    };

    for line in raw.lines() {
        let t = line.trim();
        if let Some(n) = t.strip_prefix("Name:") {
            flush(&mut devices, &mut cur_name, &mut cur_desc);
            cur_name = Some(n.trim().to_string());
        } else if let Some(d) = t.strip_prefix("Description:")
            && cur_name.is_some()
        {
            cur_desc = Some(d.trim().to_string());
        }
    }
    flush(&mut devices, &mut cur_name, &mut cur_desc);
    devices
}

pub fn build_sound_panel() -> GtkBox {
    let page = make_page_container();

    // Output Volume
    page.append(&make_group_title("Output"));
    let snap = telemetry::TelemetrySnapshot::collect();
    let out_vol = (snap.volume_pct * 100.0).round().clamp(0.0, 100.0) as u8;
    let out_muted = snap.muted;

    let out_scale = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    out_scale.set_value(out_vol as f64);
    out_scale.set_draw_value(false);
    out_scale.set_size_request(240, -1);

    let out_lbl = Label::new(Some(&format!("{out_vol}%")));
    out_lbl.add_css_class("eon-pill-accent");

    let out_box = GtkBox::new(Orientation::Horizontal, 10);
    out_box.append(&out_scale);
    out_box.append(&out_lbl);

    let out_lbl_c = out_lbl.clone();
    out_scale.connect_value_changed(move |s| {
        let v = s.value().round().clamp(0.0, 100.0) as u8;
        out_lbl_c.set_text(&format!("{v}%"));
        telemetry::apply_volume(v as f64 / 100.0);
    });

    let mut out_rows = vec![
        make_row_with_widget("Output Volume", Some("Master speakers / headphones level"), &out_box),
        make_switch_row("Mute Output", Some("Silence all system audio"), out_muted, |muted| {
            telemetry::set_muted(muted);
        }),
    ];

    // Live output device picker via pactl (friendly descriptions)
    let sinks = list_pactl_devices("sinks");
    if !sinks.is_empty() {
        let default_sink = run_cmd("pactl", &["get-default-sink"])
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let sel = sinks
            .iter()
            .position(|(name, _)| name == &default_sink)
            .unwrap_or(0) as u32;
        let refs: Vec<&str> = sinks.iter().map(|(_, desc)| desc.as_str()).collect();
        let dd = DropDown::new(Some(StringList::new(&refs)), gtk4::Expression::NONE);
        dd.set_selected(sel);
        let sink_names: Vec<String> = sinks.iter().map(|(name, _)| name.clone()).collect();
        dd.connect_selected_notify(move |d| {
            if let Some(name) = sink_names.get(d.selected() as usize) {
                let _ = run_cmd("pactl", &["set-default-sink", name]);
            }
        });
        out_rows.push(make_row_with_widget("Output Device", None, &dd));
    }

    page.append(&make_card(out_rows));

    // Microphone Input
    page.append(&make_group_title("Input (Microphone)"));
    let (in_vol, in_muted) = read_source_volume();

    let in_scale = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    in_scale.set_value(in_vol as f64);
    in_scale.set_draw_value(false);
    in_scale.set_size_request(240, -1);

    let in_lbl = Label::new(Some(&format!("{in_vol}%")));
    in_lbl.add_css_class("eon-pill-muted");

    let in_box = GtkBox::new(Orientation::Horizontal, 10);
    in_box.append(&in_scale);
    in_box.append(&in_lbl);

    let in_lbl_c = in_lbl.clone();
    in_scale.connect_value_changed(move |s| {
        let v = s.value().round().clamp(0.0, 100.0) as u8;
        in_lbl_c.set_text(&format!("{v}%"));
        let _ = run_cmd("wpctl", &["set-volume", "@DEFAULT_AUDIO_SOURCE@", &format!("{v}%")])
            .or_else(|| run_cmd("pactl", &["set-source-volume", "@DEFAULT_SOURCE@", &format!("{v}%")]));
    });

    let mut in_rows = vec![
        make_row_with_widget("Input Volume", Some("Microphone gain level"), &in_box),
        make_switch_row("Mute Microphone", None, in_muted, |muted| {
            let _ = run_cmd(
                "wpctl",
                &[
                    "set-mute",
                    "@DEFAULT_AUDIO_SOURCE@",
                    if muted { "1" } else { "0" },
                ],
            )
            .or_else(|| {
                run_cmd(
                    "pactl",
                    &[
                        "set-source-mute",
                        "@DEFAULT_SOURCE@",
                        if muted { "1" } else { "0" },
                    ],
                )
            });
        }),
    ];

    // Live input device picker via pactl (so Bluetooth headset mics can be selected directly)
    let sources = list_pactl_devices("sources");
    if !sources.is_empty() {
        let default_source = run_cmd("pactl", &["get-default-source"])
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let sel = sources
            .iter()
            .position(|(name, _)| name == &default_source)
            .unwrap_or(0) as u32;
        let refs: Vec<&str> = sources.iter().map(|(_, desc)| desc.as_str()).collect();
        let dd = DropDown::new(Some(StringList::new(&refs)), gtk4::Expression::NONE);
        dd.set_selected(sel);
        let source_names: Vec<String> = sources.iter().map(|(name, _)| name.clone()).collect();
        dd.connect_selected_notify(move |d| {
            if let Some(name) = source_names.get(d.selected() as usize) {
                let _ = run_cmd("pactl", &["set-default-source", name]);
            }
        });
        in_rows.push(make_row_with_widget("Input Device", None, &dd));
    }

    page.append(&make_card(in_rows));

    page
}

pub fn build_keyboard_panel() -> GtkBox {
    let page = make_page_container();
    page.append(&make_group_title("Typing"));

    let repeat = gsettings_get("org.gnome.desktop.peripherals.keyboard", "repeat")
        .map(|v| v != "false")
        .unwrap_or(true);
    let delay = gsettings_get("org.gnome.desktop.peripherals.keyboard", "delay")
        .and_then(|v| v.replace("uint32 ", "").parse::<f64>().ok())
        .unwrap_or(400.0)
        .clamp(150.0, 800.0);
    let interval = gsettings_get("org.gnome.desktop.peripherals.keyboard", "repeat-interval")
        .and_then(|v| v.replace("uint32 ", "").parse::<f64>().ok())
        .unwrap_or(30.0)
        .clamp(15.0, 100.0);

    let delay_scale = Scale::with_range(Orientation::Horizontal, 150.0, 800.0, 25.0);
    delay_scale.set_value(delay);
    delay_scale.set_draw_value(false);
    delay_scale.set_size_request(210, -1);
    let delay_lbl = Label::new(Some(&format!("{} ms", delay as i32)));
    delay_lbl.add_css_class("eon-pill-muted");
    let delay_box = GtkBox::new(Orientation::Horizontal, 8);
    delay_box.append(&delay_scale);
    delay_box.append(&delay_lbl);
    delay_scale.connect_value_changed(move |s| {
        let v = s.value().round() as u32;
        delay_lbl.set_text(&format!("{v} ms"));
        gsettings_set("org.gnome.desktop.peripherals.keyboard", "delay", &v.to_string());
    });

    let rate_scale = Scale::with_range(Orientation::Horizontal, 15.0, 100.0, 5.0);
    rate_scale.set_value(interval);
    rate_scale.set_draw_value(false);
    rate_scale.set_size_request(210, -1);
    let rate_lbl = Label::new(Some(&format!("{} ms", interval as i32)));
    rate_lbl.add_css_class("eon-pill-muted");
    let rate_box = GtkBox::new(Orientation::Horizontal, 8);
    rate_box.append(&rate_scale);
    rate_box.append(&rate_lbl);
    rate_scale.connect_value_changed(move |s| {
        let v = s.value().round() as u32;
        rate_lbl.set_text(&format!("{v} ms"));
        gsettings_set(
            "org.gnome.desktop.peripherals.keyboard",
            "repeat-interval",
            &v.to_string(),
        );
    });

    let rows = vec![
        make_switch_row("Key Repeat", Some("Repeat character while holding a key"), repeat, |on| {
            gsettings_set(
                "org.gnome.desktop.peripherals.keyboard",
                "repeat",
                if on { "true" } else { "false" },
            );
        }),
        make_row_with_widget("Repeat Delay", Some("Time before repeat starts"), &delay_box),
        make_row_with_widget("Repeat Interval", Some("Lower value = faster typing repeat"), &rate_box),
    ];
    page.append(&make_card(rows));

    page.append(&make_group_title("Key Shortcuts"));
    let sc_rows = vec![
        super::make_info_row("Open Applications Menu", "Super"),
        super::make_info_row("Open Terminal", "Super + Enter"),
        super::make_info_row("Open Files", "Super + E"),
        super::make_info_row("Open Browser", "Super + B"),
        super::make_info_row("Split Window Left / Right", "Super + Left / Right"),
        super::make_info_row("Maximize / Minimize", "Super + Up / Down"),
        super::make_info_row("Close Active Window", "Super + Q"),
        super::make_info_row("Lock Screen", "Super + L"),
    ];
    page.append(&make_card(sc_rows));

    page
}

pub fn build_mouse_panel() -> GtkBox {
    let page = make_page_container();

    // Touchpad
    page.append(&make_group_title("Touchpad"));
    let tap = gsettings_get("org.gnome.desktop.peripherals.touchpad", "tap-to-click")
        .map(|v| v != "false")
        .unwrap_or(true);
    let nat = gsettings_get("org.gnome.desktop.peripherals.touchpad", "natural-scroll")
        .map(|v| v != "false")
        .unwrap_or(true);
    let dwt = gsettings_get("org.gnome.desktop.peripherals.touchpad", "disable-while-typing")
        .map(|v| v != "false")
        .unwrap_or(true);
    let tp_speed = gsettings_get("org.gnome.desktop.peripherals.touchpad", "speed")
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0)
        .clamp(-1.0, 1.0);

    let tp_scale = Scale::with_range(Orientation::Horizontal, -1.0, 1.0, 0.1);
    tp_scale.set_value(tp_speed);
    tp_scale.set_draw_value(false);
    tp_scale.set_size_request(210, -1);
    tp_scale.connect_value_changed(|s| {
        gsettings_set(
            "org.gnome.desktop.peripherals.touchpad",
            "speed",
            &format!("{:.2}", s.value()),
        );
    });

    let tp_rows = vec![
        make_switch_row("Tap to Click", Some("Single tap performs left click"), tap, |on| {
            gsettings_set(
                "org.gnome.desktop.peripherals.touchpad",
                "tap-to-click",
                if on { "true" } else { "false" },
            );
        }),
        make_switch_row("Natural Scrolling", Some("Scrolling moves content, not the view"), nat, |on| {
            gsettings_set(
                "org.gnome.desktop.peripherals.touchpad",
                "natural-scroll",
                if on { "true" } else { "false" },
            );
        }),
        make_switch_row("Disable While Typing", Some("Prevent accidental palm touches"), dwt, |on| {
            gsettings_set(
                "org.gnome.desktop.peripherals.touchpad",
                "disable-while-typing",
                if on { "true" } else { "false" },
            );
        }),
        make_row_with_widget("Touchpad Pointer Speed", Some("Synced live with EON Frame"), &tp_scale),
    ];
    page.append(&make_card(tp_rows));

    // Mouse
    page.append(&make_group_title("Mouse"));
    let m_nat = gsettings_get("org.gnome.desktop.peripherals.mouse", "natural-scroll")
        .map(|v| v == "true")
        .unwrap_or(false);
    let m_speed = gsettings_get("org.gnome.desktop.peripherals.mouse", "speed")
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0)
        .clamp(-1.0, 1.0);

    let m_scale = Scale::with_range(Orientation::Horizontal, -1.0, 1.0, 0.1);
    m_scale.set_value(m_speed);
    m_scale.set_draw_value(false);
    m_scale.set_size_request(210, -1);
    m_scale.connect_value_changed(|s| {
        gsettings_set(
            "org.gnome.desktop.peripherals.mouse",
            "speed",
            &format!("{:.2}", s.value()),
        );
    });

    let m_rows = vec![
        make_switch_row("Natural Scrolling", None, m_nat, |on| {
            gsettings_set(
                "org.gnome.desktop.peripherals.mouse",
                "natural-scroll",
                if on { "true" } else { "false" },
            );
        }),
        make_row_with_widget("Mouse Pointer Speed", None, &m_scale),
    ];
    page.append(&make_card(m_rows));

    page
}

pub fn build_power_panel() -> GtkBox {
    let page = make_page_container();

    // Battery & Brightness
    page.append(&make_group_title("Battery & Display Brightness"));
    let snap = telemetry::TelemetrySnapshot::collect();
    let bat_text = match snap.battery_pct {
        Some(pct) => {
            if snap.battery_charging {
                format!("{pct}% · Charging")
            } else {
                format!("{pct}% · Discharging")
            }
        }
        None => "AC Power (Desktop / VM)".to_string(),
    };
    let bat_pill = Label::new(Some(&bat_text));
    bat_pill.add_css_class("eon-pill-accent");

    let mut rows = vec![make_row_with_widget("Battery Status", None, &bat_pill)];

    if let Some(bl_name) = snap.backlight_name.clone() {
        let bl_max = snap.backlight_max;
        let cur = (snap.brightness_pct * 100.0).round().clamp(5.0, 100.0) as u8;
        let scale = Scale::with_range(Orientation::Horizontal, 5.0, 100.0, 1.0);
        scale.set_value(cur as f64);
        scale.set_draw_value(false);
        scale.set_size_request(220, -1);
        let lbl = Label::new(Some(&format!("{cur}%")));
        lbl.add_css_class("eon-pill-muted");
        let b = GtkBox::new(Orientation::Horizontal, 10);
        b.append(&scale);
        b.append(&lbl);
        scale.connect_value_changed(move |s| {
            let v = s.value().round().clamp(5.0, 100.0) as u8;
            lbl.set_text(&format!("{v}%"));
            telemetry::apply_brightness(v as f64 / 100.0, Some(&bl_name), bl_max);
        });
        rows.push(make_row_with_widget("Screen Brightness", None, &b));
    }
    page.append(&make_card(rows));

    // Power Profile (powerprofilesctl)
    page.append(&make_group_title("Power Mode"));
    let active_prof = run_cmd("powerprofilesctl", &["get"])
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "balanced".to_string());

    let profs = [
        ("power-saver", "Power Saver"),
        ("balanced", "Balanced"),
        ("performance", "Performance"),
    ];
    let prof_box = GtkBox::new(Orientation::Horizontal, 8);
    let prof_btns: Rc<RefCell<Vec<(String, Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for &(id, label) in &profs {
        let btn = Button::with_label(tr(label));
        btn.add_css_class("eon-seg-btn");
        if active_prof == id {
            btn.add_css_class("is-active");
        }
        let id_s = id.to_string();
        let all_p = Rc::clone(&prof_btns);
        btn.connect_clicked(move |_| {
            let _ = run_cmd("powerprofilesctl", &["set", &id_s]);
            for (k, b) in all_p.borrow().iter() {
                if k == &id_s {
                    b.add_css_class("is-active");
                } else {
                    b.remove_css_class("is-active");
                }
            }
        });
        prof_box.append(&btn);
        prof_btns.borrow_mut().push((id.to_string(), btn));
    }
    page.append(&make_card(vec![make_row_with_widget(
        "Performance Profile",
        Some("Controls CPU governor & thermal balance"),
        &prof_box,
    )]));

    // Screen Blank & Automatic Sleep Timeouts (~/.config/eon-de/power.conf + swayidle)
    page.append(&make_group_title("Screen & Sleep"));

    #[derive(Clone, Copy)]
    struct PowerConfig {
        screen_blank_sec: u32,
        sleep_battery_sec: u32,
        sleep_ac_sec: u32,
    }

    fn power_conf_path() -> std::path::PathBuf {
        let cfg = std::env::var("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| {
                let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
                std::path::PathBuf::from(home).join(".config")
            });
        cfg.join("eon-de").join("power.conf")
    }

    fn load_power_conf() -> PowerConfig {
        let mut c = PowerConfig {
            screen_blank_sec: 300,
            sleep_battery_sec: 900,
            sleep_ac_sec: 1800,
        };
        if let Ok(raw) = std::fs::read_to_string(power_conf_path()) {
            for line in raw.lines() {
                if let Some((k, v)) = line.split_once('=')
                    && let Ok(num) = v.trim().parse::<u32>()
                {
                    match k.trim() {
                        "screen_blank_sec" => c.screen_blank_sec = num,
                        "sleep_battery_sec" => c.sleep_battery_sec = num,
                        "sleep_ac_sec" => c.sleep_ac_sec = num,
                        _ => {}
                    }
                }
            }
        }
        c
    }

    fn save_and_apply_power_conf(c: PowerConfig) {
        let path = power_conf_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let content = format!(
            "screen_blank_sec={}\nsleep_battery_sec={}\nsleep_ac_sec={}\n",
            c.screen_blank_sec, c.sleep_battery_sec, c.sleep_ac_sec
        );
        let _ = std::fs::write(&path, content);

        gsettings_set(
            "org.gnome.desktop.session",
            "idle-delay",
            &format!("uint32 {}", c.screen_blank_sec),
        );

        let helper = if std::path::Path::new("/usr/bin/eon-idle-apply").is_file() {
            "/usr/bin/eon-idle-apply"
        } else {
            "/workspace/scripts/eon-idle-apply"
        };
        super::spawn_detached(helper, &[]);
    }

    let pcfg = Rc::new(RefCell::new(load_power_conf()));

    let blank_opts: &[(u32, &str)] = &[
        (0, "Never"),
        (60, "1 min"),
        (120, "2 min"),
        (300, "5 min"),
        (600, "10 min"),
        (900, "15 min"),
        (1800, "30 min"),
    ];
    let bat_sleep_opts: &[(u32, &str)] = &[
        (0, "Never"),
        (300, "5 min"),
        (600, "10 min"),
        (900, "15 min"),
        (1200, "20 min"),
        (1800, "30 min"),
        (3600, "1 hour"),
    ];
    let ac_sleep_opts: &[(u32, &str)] = &[
        (0, "Never"),
        (600, "10 min"),
        (900, "15 min"),
        (1800, "30 min"),
        (3600, "1 hour"),
        (7200, "2 hours"),
    ];

    let make_timeout_dropdown = |opts: &'static [(u32, &'static str)], current: u32| -> DropDown {
        let labels: Vec<&str> = opts.iter().map(|&(_, lbl)| tr(lbl)).collect();
        let dd = DropDown::new(Some(StringList::new(&labels)), gtk4::Expression::NONE);
        let idx = opts
            .iter()
            .position(|&(sec, _)| sec == current)
            .unwrap_or(0) as u32;
        dd.set_selected(idx);
        dd
    };

    let blank_dd = make_timeout_dropdown(blank_opts, pcfg.borrow().screen_blank_sec);
    {
        let cfg = Rc::clone(&pcfg);
        blank_dd.connect_selected_notify(move |dd| {
            if let Some(&(sec, _)) = blank_opts.get(dd.selected() as usize) {
                cfg.borrow_mut().screen_blank_sec = sec;
                save_and_apply_power_conf(*cfg.borrow());
            }
        });
    }

    let bat_sleep_dd = make_timeout_dropdown(bat_sleep_opts, pcfg.borrow().sleep_battery_sec);
    {
        let cfg = Rc::clone(&pcfg);
        bat_sleep_dd.connect_selected_notify(move |dd| {
            if let Some(&(sec, _)) = bat_sleep_opts.get(dd.selected() as usize) {
                cfg.borrow_mut().sleep_battery_sec = sec;
                save_and_apply_power_conf(*cfg.borrow());
            }
        });
    }

    let ac_sleep_dd = make_timeout_dropdown(ac_sleep_opts, pcfg.borrow().sleep_ac_sec);
    {
        let cfg = Rc::clone(&pcfg);
        ac_sleep_dd.connect_selected_notify(move |dd| {
            if let Some(&(sec, _)) = ac_sleep_opts.get(dd.selected() as usize) {
                cfg.borrow_mut().sleep_ac_sec = sec;
                save_and_apply_power_conf(*cfg.borrow());
            }
        });
    }

    page.append(&make_card(vec![
        make_row_with_widget(
            "Screen Blank",
            Some("Turn off display after inactivity"),
            &blank_dd,
        ),
        make_row_with_widget(
            "Sleep on Battery",
            Some("Automatically suspend when unplugged"),
            &bat_sleep_dd,
        ),
        make_row_with_widget(
            "Sleep on AC Power",
            Some("Automatically suspend when plugged in"),
            &ac_sleep_dd,
        ),
    ]));

    let _ = Switch::new();
    page
}
