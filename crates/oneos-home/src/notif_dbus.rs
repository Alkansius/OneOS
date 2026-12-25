//! Native `org.freedesktop.Notifications` D-Bus server inside `oneos-home`.
//! Routes desktop & system notifications (`notify-send`, Chromium, udiskie, etc.)
//! directly into the right frosted desktop frame with action & close signaling.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use gtk4::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::prelude::ToVariant;

#[derive(Clone)]
pub struct NotifItem {
    pub id: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub icon: Option<String>,
    pub avatar_path: Option<String>,
    pub desktop_entry: Option<String>,
    pub default_action: Option<String>,
    pub actions: Vec<(String, String)>,
    pub dbus_id: Option<u32>,
}

thread_local! {
    static DBUS_CONN: RefCell<Option<gio::DBusConnection>> = const { RefCell::new(None) };
}

pub fn invoke_action(dbus_id: u32, action_key: &str) {
    DBUS_CONN.with(|slot| {
        if let Some(ref conn) = *slot.borrow() {
            let _ = conn.emit_signal(
                None,
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
                "ActionInvoked",
                Some(&(dbus_id, action_key).to_variant()),
            );
        }
    });
}

pub fn emit_closed(dbus_id: u32, reason: u32) {
    DBUS_CONN.with(|slot| {
        if let Some(ref conn) = *slot.borrow() {
            let _ = conn.emit_signal(
                None,
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
                "NotificationClosed",
                Some(&(dbus_id, reason).to_variant()),
            );
        }
    });
}

const INTROSPECTION_XML: &str = r#"
<node>
  <interface name="org.freedesktop.Notifications">
    <method name="GetCapabilities">
      <arg direction="out" name="capabilities" type="as"/>
    </method>
    <method name="Notify">
      <arg direction="in" name="app_name" type="s"/>
      <arg direction="in" name="replaces_id" type="u"/>
      <arg direction="in" name="app_icon" type="s"/>
      <arg direction="in" name="summary" type="s"/>
      <arg direction="in" name="body" type="s"/>
      <arg direction="in" name="actions" type="as"/>
      <arg direction="in" name="hints" type="a{sv}"/>
      <arg direction="in" name="expire_timeout" type="i"/>
      <arg direction="out" name="id" type="u"/>
    </method>
    <method name="CloseNotification">
      <arg direction="in" name="id" type="u"/>
    </method>
    <method name="GetServerInformation">
      <arg direction="out" name="name" type="s"/>
      <arg direction="out" name="vendor" type="s"/>
      <arg direction="out" name="version" type="s"/>
      <arg direction="out" name="spec_version" type="s"/>
    </method>
    <signal name="NotificationClosed">
      <arg name="id" type="u"/>
      <arg name="reason" type="u"/>
    </signal>
    <signal name="ActionInvoked">
      <arg name="id" type="u"/>
      <arg name="action_key" type="s"/>
    </signal>
  </interface>
</node>
"#;

fn save_image_data_hint(val: &glib::Variant, notif_id: u32) -> Option<String> {
    if val.n_children() != 7 {
        return None;
    }
    let width = val.child_value(0).get::<i32>()?;
    let height = val.child_value(1).get::<i32>()?;
    let rowstride = val.child_value(2).get::<i32>()?;
    let has_alpha = val.child_value(3).get::<bool>()?;
    let bits_per_sample = val.child_value(4).get::<i32>()?;
    let channels = val.child_value(5).get::<i32>()?;
    let expected_channels = if has_alpha { 4 } else { 3 };
    if !(1..=1024).contains(&width)
        || !(1..=1024).contains(&height)
        || bits_per_sample != 8
        || channels != expected_channels
        || rowstride < width * channels
    {
        return None;
    }
    let min_len = ((height - 1) * rowstride + width * channels) as usize;
    let raw_v = val.child_value(6);
    let data = raw_v.fixed_array::<u8>().ok()?;
    if data.len() < min_len {
        return None;
    }
    let bytes = glib::Bytes::from(data);
    let pb = Pixbuf::from_bytes(
        &bytes,
        Colorspace::Rgb,
        has_alpha,
        bits_per_sample,
        width,
        height,
        rowstride,
    );
    let base_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    let dest = format!("{base_dir}/oneos-notif-img-{notif_id}.png");
    pb.savev(&dest, "png", &[]).ok()?;
    Some(dest)
}

pub fn start_dbus_server<F, G>(on_notify: F, on_close: G)
where
    F: Fn(NotifItem) + 'static,
    G: Fn(String) + 'static,
{
    let on_notify = Rc::new(on_notify);
    let on_close = Rc::new(on_close);
    let next_id = Rc::new(Cell::new(1u32));

    let _owner = gio::bus_own_name(
        gio::BusType::Session,
        "org.freedesktop.Notifications",
        gio::BusNameOwnerFlags::REPLACE | gio::BusNameOwnerFlags::ALLOW_REPLACEMENT,
        move |conn, _| {
            DBUS_CONN.with(|slot| {
                *slot.borrow_mut() = Some(conn.clone());
            });
            let Ok(node_info) = gio::DBusNodeInfo::for_xml(INTROSPECTION_XML) else {
                return;
            };
            let Some(iface_info) = node_info.lookup_interface("org.freedesktop.Notifications")
            else {
                return;
            };
            let on_notify_cb = Rc::clone(&on_notify);
            let on_close_cb = Rc::clone(&on_close);
            let next_id_cb = Rc::clone(&next_id);

            let reg = conn.register_object("/org/freedesktop/Notifications", &iface_info);
            if let Ok(builder) = reg
                .method_call(
                    move |_conn, _sender, _obj_path, _iface, method, params, invocation| {
                        match method {
                            "GetCapabilities" => {
                                let caps: Vec<&str> = vec![
                                    "actions",
                                    "body",
                                    "body-markup",
                                    "icon-static",
                                    "persistence",
                                ];
                                invocation.return_value(Some(&(caps,).to_variant()));
                            }
                            "GetServerInformation" => {
                                invocation.return_value(Some(
                                    &("OneOS Home", "OneOS", "1.0", "1.2").to_variant(),
                                ));
                            }
                            "CloseNotification" => {
                                if let Some(id) = params.child_value(0).get::<u32>() {
                                    on_close_cb(format!("dbus:{id}"));
                                }
                                invocation.return_value(None);
                            }
                            "Notify" => {
                                let app_name = params
                                    .child_value(0)
                                    .get::<String>()
                                    .unwrap_or_else(|| "OneOS".to_string());
                                let replaces_id = params.child_value(1).get::<u32>().unwrap_or(0);
                                let app_icon =
                                    params.child_value(2).get::<String>().unwrap_or_default();
                                let summary =
                                    params.child_value(3).get::<String>().unwrap_or_default();
                                let body =
                                    params.child_value(4).get::<String>().unwrap_or_default();
                                let actions = params
                                    .child_value(5)
                                    .get::<Vec<String>>()
                                    .unwrap_or_default();
                                let hints = params.child_value(6);

                                let mut default_action: Option<String> = None;
                                let mut first_action: Option<String> = None;
                                let mut action_pairs: Vec<(String, String)> = Vec::new();
                                for pair in actions.chunks_exact(2) {
                                    let key = pair[0].trim();
                                    let label = pair[1].trim();
                                    if key.is_empty() {
                                        continue;
                                    }
                                    if key == "default" {
                                        default_action = Some("default".to_string());
                                        continue;
                                    }
                                    if first_action.is_none() {
                                        first_action = Some(key.to_string());
                                    }
                                    if !label.is_empty() {
                                        action_pairs.push((key.to_string(), label.to_string()));
                                    }
                                }
                                let default_action = default_action.or(first_action);

                                let mut hint_icon: Option<String> = None;
                                let mut hint_image: Option<String> = None;
                                let mut hint_desktop: Option<String> = None;
                                let mut raw_image_data: Option<glib::Variant> = None;
                                for idx in 0..hints.n_children() {
                                    let entry = hints.child_value(idx);
                                    if entry.n_children() >= 2
                                        && let Some(k) = entry.child_value(0).get::<String>()
                                    {
                                        let v_wrap = entry.child_value(1);
                                        let inner = v_wrap.as_variant().unwrap_or(v_wrap);
                                        if k == "image-data" || k == "icon_data" {
                                            raw_image_data = Some(inner);
                                            continue;
                                        }
                                        if let Some(s) = inner.get::<String>() {
                                            let s = s.trim().to_string();
                                            if !s.is_empty() {
                                                match k.as_str() {
                                                    "image-path" | "image_path" => {
                                                        hint_image = Some(s)
                                                    }
                                                    "desktop-entry" => hint_desktop = Some(s),
                                                    "icon-name" => hint_icon = Some(s),
                                                    _ => {}
                                                }
                                            }
                                        }
                                    }
                                }

                                let resolved_icon = if !app_icon.trim().is_empty() {
                                    Some(app_icon.trim().to_string())
                                } else {
                                    hint_icon.or_else(|| hint_desktop.clone())
                                };

                                let id = if replaces_id != 0 {
                                    replaces_id
                                } else {
                                    let cur = next_id_cb.get();
                                    next_id_cb.set(cur.wrapping_add(1).max(1));
                                    cur
                                };

                                let mut resolved_avatar = hint_image
                                    .map(|p| p.strip_prefix("file://").unwrap_or(&p).to_string());
                                if resolved_avatar
                                    .as_deref()
                                    .is_none_or(|p| !Path::new(p).is_file())
                                    && let Some(ref img_v) = raw_image_data
                                {
                                    resolved_avatar = save_image_data_hint(img_v, id);
                                }

                                if !is_suppressed_network_notif(&app_name, &summary, &body)
                                    && (!summary.trim().is_empty() || !body.trim().is_empty())
                                {
                                    on_notify_cb(NotifItem {
                                        id: format!("dbus:{id}"),
                                        app: if app_name.trim().is_empty() {
                                            "OneOS".to_string()
                                        } else {
                                            app_name
                                        },
                                        title: summary,
                                        body,
                                        icon: resolved_icon,
                                        avatar_path: resolved_avatar,
                                        desktop_entry: hint_desktop,
                                        default_action,
                                        actions: action_pairs,
                                        dbus_id: Some(id),
                                    });
                                }

                                invocation.return_value(Some(&(id,).to_variant()));
                            }
                            _ => {
                                invocation.return_error(
                                    gio::IOErrorEnum::NotSupported,
                                    &format!("Unknown method {method}"),
                                );
                            }
                        }
                    },
                )
                .build()
            {
                std::mem::forget(builder);
            }
        },
        |_conn, _| {},
        |_conn, _| {
            DBUS_CONN.with(|slot| {
                slot.borrow_mut().take();
            });
        },
    );
    std::mem::forget(_owner);
}

fn is_suppressed_network_notif(app_name: &str, summary: &str, body: &str) -> bool {
    let app = app_name.to_ascii_lowercase();
    if app == "network"
        || app == "networkmanager"
        || app == "nm-applet"
        || app.contains("networkmanager")
        || app.contains("nm-applet")
    {
        return true;
    }
    let text = format!("{summary} {body}").to_lowercase();
    text.contains("you are now offline")
        || text.contains("network disconnected")
        || text.contains("connection deactivated")
        || text.contains("no internet")
        || text.contains("відключено від мережі")
        || text.contains("немає підключення до мережі")
        || text.contains("немає інтернету")
        || text.contains("мережу відключено")
}
