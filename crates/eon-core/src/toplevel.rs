//! Wayland background client tracking `zwlr_foreign_toplevel_management_v1`
//! (running windows + activate/minimize/close).
//! Runs on a dedicated thread with zero-CPU blocking `poll()` and instant wakeup pipe.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle, event_created_child};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToplevelInfo {
    pub id: u64,
    pub app_id: String,
    pub title: String,
    pub activated: bool,
    pub minimized: bool,
    pub maximized: bool,
    pub fullscreen: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WaylandSnapshot {
    pub windows: Vec<ToplevelInfo>,
}

#[derive(Debug, Clone, Copy)]
pub enum ToplevelCmd {
    Activate(u64),
    Minimize(u64),
    Close(u64),
}

#[derive(Clone)]
pub struct ToplevelClient {
    cmd_tx: Sender<ToplevelCmd>,
    wake_tx: std::sync::Arc<std::sync::Mutex<UnixStream>>,
}

impl ToplevelClient {
    pub fn spawn() -> Option<(Self, Receiver<WaylandSnapshot>)> {
        let conn = Connection::connect_to_env().ok()?;
        let (snap_tx, snap_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (wake_tx, wake_rx) = UnixStream::pair().ok()?;
        let _ = wake_tx.set_nonblocking(true);
        let _ = wake_rx.set_nonblocking(true);

        thread::Builder::new()
            .name("eon-wayland-tracker".into())
            .spawn(move || run_wayland_loop(conn, snap_tx, cmd_rx, wake_rx))
            .ok()?;

        Some((
            Self {
                cmd_tx,
                wake_tx: std::sync::Arc::new(std::sync::Mutex::new(wake_tx)),
            },
            snap_rx,
        ))
    }

    pub fn send(&self, cmd: ToplevelCmd) {
        if self.cmd_tx.send(cmd).is_ok()
            && let Ok(mut w) = self.wake_tx.lock()
        {
            let _ = w.write_all(&[1]);
        }
    }
}

struct TrackedWindow {
    id: u64,
    handle: ZwlrForeignToplevelHandleV1,
    app_id: String,
    title: String,
    activated: bool,
    minimized: bool,
    maximized: bool,
    fullscreen: bool,
    pending_app_id: Option<String>,
    pending_title: Option<String>,
    pending_activated: Option<bool>,
    pending_minimized: Option<bool>,
    pending_maximized: Option<bool>,
    pending_fullscreen: Option<bool>,
}

struct State {
    toplevel_mgr: Option<ZwlrForeignToplevelManagerV1>,
    seat: Option<wl_seat::WlSeat>,
    next_win_id: u64,
    windows: Vec<TrackedWindow>,
    snap_tx: Sender<WaylandSnapshot>,
}

impl State {
    fn emit_snapshot(&self) {
        let windows = self
            .windows
            .iter()
            .map(|w| ToplevelInfo {
                id: w.id,
                app_id: w.app_id.clone(),
                title: w.title.clone(),
                activated: w.activated,
                minimized: w.minimized,
                maximized: w.maximized,
                fullscreen: w.fullscreen,
            })
            .collect();
        let _ = self.snap_tx.send(WaylandSnapshot { windows });
    }

    fn apply_cmd(&self, cmd: ToplevelCmd) {
        match cmd {
            ToplevelCmd::Activate(id) => {
                if let Some(seat) = self.seat.as_ref()
                    && let Some(w) = self.windows.iter().find(|w| w.id == id)
                {
                    if w.minimized {
                        w.handle.unset_minimized();
                    }
                    w.handle.activate(seat);
                }
            }
            ToplevelCmd::Minimize(id) => {
                if let Some(w) = self.windows.iter().find(|w| w.id == id) {
                    w.handle.set_minimized();
                }
            }
            ToplevelCmd::Close(id) => {
                if let Some(w) = self.windows.iter().find(|w| w.id == id) {
                    w.handle.close();
                }
            }
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            if interface == "zwlr_foreign_toplevel_manager_v1" && state.toplevel_mgr.is_none() {
                let mgr = registry.bind::<ZwlrForeignToplevelManagerV1, _, _>(
                    name,
                    version.min(3),
                    qh,
                    (),
                );
                state.toplevel_mgr = Some(mgr);
            } else if interface == "wl_seat" && state.seat.is_none() {
                let seat = registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(1), qh, ());
                state.seat = Some(seat);
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ())
    ]);

    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            let id = state.next_win_id;
            state.next_win_id += 1;
            state.windows.push(TrackedWindow {
                id,
                handle: toplevel,
                app_id: String::new(),
                title: String::new(),
                activated: false,
                minimized: false,
                maximized: false,
                fullscreen: false,
                pending_app_id: None,
                pending_title: None,
                pending_activated: None,
                pending_minimized: None,
                pending_maximized: None,
                pending_fullscreen: None,
            });
        }
    }
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::{Event, State as WlrState};
        match event {
            Event::Title { title } => {
                if let Some(w) = state.windows.iter_mut().find(|w| &w.handle == handle) {
                    w.pending_title = Some(title);
                }
            }
            Event::AppId { app_id } => {
                if let Some(w) = state.windows.iter_mut().find(|w| &w.handle == handle) {
                    w.pending_app_id = Some(app_id);
                }
            }
            Event::State { state: raw } => {
                let mut activated = false;
                let mut minimized = false;
                let mut maximized = false;
                let mut fullscreen = false;
                for chunk in raw.chunks_exact(4) {
                    let val = u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    if val == WlrState::Activated as u32 {
                        activated = true;
                    } else if val == WlrState::Minimized as u32 {
                        minimized = true;
                    } else if val == WlrState::Maximized as u32 {
                        maximized = true;
                    } else if val == WlrState::Fullscreen as u32 {
                        fullscreen = true;
                    }
                }
                if let Some(w) = state.windows.iter_mut().find(|w| &w.handle == handle) {
                    w.pending_activated = Some(activated);
                    w.pending_minimized = Some(minimized);
                    w.pending_maximized = Some(maximized);
                    w.pending_fullscreen = Some(fullscreen);
                }
            }
            Event::Done => {
                if let Some(w) = state.windows.iter_mut().find(|w| &w.handle == handle) {
                    if let Some(t) = w.pending_title.take() {
                        w.title = t;
                    }
                    if let Some(a) = w.pending_app_id.take() {
                        w.app_id = a;
                    }
                    if let Some(act) = w.pending_activated.take() {
                        w.activated = act;
                    }
                    if let Some(min) = w.pending_minimized.take() {
                        w.minimized = min;
                    }
                    if let Some(max) = w.pending_maximized.take() {
                        w.maximized = max;
                    }
                    if let Some(fs) = w.pending_fullscreen.take() {
                        w.fullscreen = fs;
                    }
                }
                state.emit_snapshot();
            }
            Event::Closed => {
                state.windows.retain(|w| &w.handle != handle);
                handle.destroy();
                state.emit_snapshot();
            }
            _ => {}
        }
    }
}

fn run_wayland_loop(
    conn: Connection,
    snap_tx: Sender<WaylandSnapshot>,
    cmd_rx: Receiver<ToplevelCmd>,
    mut wake_rx: UnixStream,
) {
    let mut queue = conn.new_event_queue::<State>();
    let qh = queue.handle();
    let display = conn.display();
    display.get_registry(&qh, ());

    let mut state = State {
        toplevel_mgr: None,
        seat: None,
        next_win_id: 1,
        windows: Vec::new(),
        snap_tx,
    };

    if queue.roundtrip(&mut state).is_err() {
        return;
    }
    if state.toplevel_mgr.is_some() {
        let _ = queue.roundtrip(&mut state);
    }

    let wake_fd = wake_rx.as_raw_fd();
    let mut buf = [0u8; 64];

    loop {
        while let Ok(cmd) = cmd_rx.try_recv() {
            state.apply_cmd(cmd);
        }
        if queue.flush().is_err() {
            break;
        }
        if queue.dispatch_pending(&mut state).is_err() {
            break;
        }

        if let Some(guard) = queue.prepare_read() {
            let wl_fd = guard.connection_fd().as_raw_fd();
            let mut fds = [
                libc::pollfd {
                    fd: wl_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: wake_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: `fds` is a valid array of 2 initialized pollfd structs.
            let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
            if rc < 0 {
                drop(guard);
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if (fds[1].revents & libc::POLLIN) != 0 {
                while wake_rx.read(&mut buf).is_ok_and(|n| n > 0) {}
            }
            if (fds[1].revents & (libc::POLLHUP | libc::POLLERR)) != 0 {
                drop(guard);
                break;
            }
            if (fds[0].revents & libc::POLLIN) != 0 {
                if guard.read().is_err() {
                    break;
                }
            } else {
                drop(guard);
            }
        }
    }
}
