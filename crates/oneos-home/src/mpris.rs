//! Live MPRIS2 (`org.mpris.MediaPlayer2.*`) D-Bus client for EON Control Center.
//! Uses GLib/GIO D-Bus directly — zero extra crates, works with Amberol (EON Music),
//! Showtime, Firefox, Spotify, and any MPRIS-compliant media player.

use gtk4::gio;
use gtk4::glib;
use gtk4::glib::prelude::ToVariant;

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const MPRIS_ROOT_IFACE: &str = "org.mpris.MediaPlayer2";
const MPRIS_PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const DBUS_PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaState {
    pub bus_name: String,
    pub player_name: String,
    pub title: String,
    pub artist: String,
    pub art_path: Option<String>,
    pub playing: bool,
    pub can_next: bool,
    pub can_prev: bool,
    pub shuffle: bool,
    pub loop_status: String,
}

fn session_bus() -> Option<gio::DBusConnection> {
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()
}

fn list_mpris_names(bus: &gio::DBusConnection) -> Vec<String> {
    let Ok(reply) = bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "ListNames",
        None,
        None,
        gio::DBusCallFlags::NONE,
        250,
        gio::Cancellable::NONE,
    ) else {
        return Vec::new();
    };
    let Some(arr) = reply.child_value(0).get::<Vec<String>>() else {
        return Vec::new();
    };
    arr.into_iter()
        .filter(|n| n.starts_with(MPRIS_PREFIX))
        .collect()
}

fn get_prop(
    bus: &gio::DBusConnection,
    dest: &str,
    iface: &str,
    prop: &str,
) -> Option<glib::Variant> {
    let params = (iface, prop).to_variant();
    let reply = bus
        .call_sync(
            Some(dest),
            MPRIS_PATH,
            DBUS_PROPS_IFACE,
            "Get",
            Some(&params),
            None,
            gio::DBusCallFlags::NONE,
            250,
            gio::Cancellable::NONE,
        )
        .ok()?;
    let boxed = reply.child_value(0);
    if boxed.is_type(glib::VariantTy::VARIANT) {
        Some(boxed.child_value(0))
    } else {
        Some(boxed)
    }
}

fn read_player_state(bus: &gio::DBusConnection, dest: &str) -> Option<MediaState> {
    let status = get_prop(bus, dest, MPRIS_PLAYER_IFACE, "PlaybackStatus")
        .and_then(|v| v.get::<String>())
        .unwrap_or_else(|| "Stopped".to_string());
    let playing = status == "Playing";

    let meta_var = get_prop(bus, dest, MPRIS_PLAYER_IFACE, "Metadata")?;
    let meta = glib::VariantDict::new(Some(&meta_var));

    let title = meta
        .lookup::<String>("xesam:title")
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;

    let artist = meta
        .lookup::<Vec<String>>("xesam:artist")
        .ok()
        .flatten()
        .map(|v| v.join(", "))
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            meta.lookup::<String>("xesam:albumArtist")
                .ok()
                .flatten()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| "Unknown Artist".to_string());

    let art_path = meta
        .lookup::<String>("mpris:artUrl")
        .ok()
        .flatten()
        .and_then(|url| {
            let trimmed = url.trim();
            if let Some(p) = trimmed.strip_prefix("file://") {
                let decoded = glib::Uri::unescape_string(p, None)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| p.to_string());
                if std::path::Path::new(&decoded).is_file() {
                    Some(decoded)
                } else {
                    None
                }
            } else {
                None
            }
        });

    let player_name = get_prop(bus, dest, MPRIS_ROOT_IFACE, "Identity")
        .and_then(|v| v.get::<String>())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            dest.trim_start_matches(MPRIS_PREFIX)
                .split('.')
                .next()
                .unwrap_or("Music")
                .to_string()
        });

    let can_next = get_prop(bus, dest, MPRIS_PLAYER_IFACE, "CanGoNext")
        .and_then(|v| v.get::<bool>())
        .unwrap_or(true);
    let can_prev = get_prop(bus, dest, MPRIS_PLAYER_IFACE, "CanGoPrevious")
        .and_then(|v| v.get::<bool>())
        .unwrap_or(true);
    let shuffle = get_prop(bus, dest, MPRIS_PLAYER_IFACE, "Shuffle")
        .and_then(|v| v.get::<bool>())
        .unwrap_or(false);
    let loop_status = get_prop(bus, dest, MPRIS_PLAYER_IFACE, "LoopStatus")
        .and_then(|v| v.get::<String>())
        .unwrap_or_else(|| "None".to_string());

    Some(MediaState {
        bus_name: dest.to_string(),
        player_name,
        title,
        artist,
        art_path,
        playing,
        can_next,
        can_prev,
        shuffle,
        loop_status,
    })
}

/// Returns the best active MPRIS media player (prefers currently Playing, then Amberol/Music).
pub fn query_active() -> Option<MediaState> {
    let bus = session_bus()?;
    let names = list_mpris_names(&bus);
    if names.is_empty() {
        return None;
    }

    let mut states: Vec<MediaState> = names
        .iter()
        .filter_map(|n| read_player_state(&bus, n))
        .collect();
    if states.is_empty() {
        return None;
    }

    states.sort_by_key(|s| {
        let is_amberol = s.bus_name.to_ascii_lowercase().contains("amberol");
        (!s.playing, !is_amberol)
    });
    states.into_iter().next()
}

pub fn call_player(bus_name: &str, method: &str) {
    let Some(bus) = session_bus() else {
        return;
    };
    let _ = bus.call_sync(
        Some(bus_name),
        MPRIS_PATH,
        MPRIS_PLAYER_IFACE,
        method,
        None,
        None,
        gio::DBusCallFlags::NONE,
        250,
        gio::Cancellable::NONE,
    );
}

#[allow(dead_code)]
pub fn set_player_prop(bus_name: &str, prop: &str, value: glib::Variant) {
    let Some(bus) = session_bus() else {
        return;
    };
    let params = (MPRIS_PLAYER_IFACE, prop, value).to_variant();
    let _ = bus.call_sync(
        Some(bus_name),
        MPRIS_PATH,
        DBUS_PROPS_IFACE,
        "Set",
        Some(&params),
        None,
        gio::DBusCallFlags::NONE,
        250,
        gio::Cancellable::NONE,
    );
}

pub fn raise_player(bus_name: &str) {
    let Some(bus) = session_bus() else {
        return;
    };
    let _ = bus.call_sync(
        Some(bus_name),
        MPRIS_PATH,
        MPRIS_ROOT_IFACE,
        "Raise",
        None,
        None,
        gio::DBusCallFlags::NONE,
        250,
        gio::Cancellable::NONE,
    );
}
