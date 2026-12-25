//! Zero-idle-CPU event-driven Unix domain socket IPC between independent EON-DE daemons
//! (`eon-dock`, `eon-control`, `eon-drawer`, `eon-surface`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use gtk4::glib;

pub const SOCK_DOCK: &str = "eon-dock.sock";
pub const SOCK_CONTROL: &str = "eon-control.sock";
pub const SOCK_DRAWER: &str = "eon-drawer.sock";
pub const SOCK_CONNECT: &str = "eon-connect.sock";
pub const SOCK_SURFACE: &str = "eon-surface.sock";

thread_local! {
    static HANDLERS: RefCell<HashMap<String, Box<dyn Fn(String)>>> = RefCell::new(HashMap::new());
}

pub fn socket_path(name: &str) -> PathBuf {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(dir).join(name)
}

/// Atomically acquire a kernel-level non-blocking exclusive lock in `$XDG_RUNTIME_DIR`
/// (completely independent of D-Bus session bus addresses). Keep the returned `File`
/// alive for the lifetime of the process; returns `None` if an instance is already running.
pub fn acquire_single_instance(daemon_name: &str) -> Option<fs::File> {
    let path = socket_path(&format!("{daemon_name}.lock"));
    let file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .ok()?;
    file.try_lock().ok()?;
    Some(file)
}

/// Fire-and-forget message to another EON-DE module's Unix socket.
pub fn send(socket_name: &str, msg: &str) {
    let path = socket_path(socket_name);
    if let Ok(mut stream) = UnixStream::connect(&path) {
        let _ = stream.set_write_timeout(Some(Duration::from_millis(120)));
        let _ = stream.write_all(msg.as_bytes());
    }
}

/// Start a blocking socket accept thread that wakes the GTK main loop on demand
/// via `glib::MainContext::default().invoke()` — zero idle CPU wakeups.
pub fn listen<F: Fn(String) + 'static>(socket_name: &str, on_msg: F) {
    let path = socket_path(socket_name);
    let _ = fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else {
        eprintln!("[eon-ipc] failed to bind {}", path.display());
        return;
    };

    let key = socket_name.to_string();
    HANDLERS.with(|map| {
        map.borrow_mut().insert(key.clone(), Box::new(on_msg));
    });

    let thread_name = format!("ipc-{socket_name}");
    let _ = thread::Builder::new().name(thread_name).spawn(move || {
        for conn in listener.incoming().flatten() {
            let mut stream = conn;
            let _ = stream.set_read_timeout(Some(Duration::from_millis(150)));
            let mut buf = String::new();
            if stream.read_to_string(&mut buf).is_ok() {
                let msg = buf.trim().to_string();
                if !msg.is_empty() {
                    let k = key.clone();
                    glib::MainContext::default().invoke(move || {
                        HANDLERS.with(|map| {
                            if let Some(cb) = map.borrow().get(&k) {
                                cb(msg);
                            }
                        });
                    });
                }
            }
        }
    });
}
