//! Pen tablets on native Wayland: the tablet-v2 protocol (`zwp_tablet_manager_v2`) bound on
//! winit's own `wl_display` connection, read on a background thread.
//!
//! Compositors give a pen only to clients that bind the tablet protocol, and then through tablet
//! tool events alone: the pen no longer moves the `wl_pointer`. So this reader turns each tool's
//! events (mapped by the pure [`crate::wl`]) into [`Action`]s, pointer moves with their pen
//! sample and button presses, which the app hands to its UI in order once per frame
//! ([`Reader::drain`]). It also gives the pen the cursor the UI asks for ([`Reader::set_cursor`]):
//! the compositor shows none of the window's `wl_pointer` cursor for a tablet tool.
//!
//! The tablet objects must live on winit's connection: tool events name the `wl_surface` they
//! are over, which only that connection knows. wayland-client's system backend shares a
//! foreign `wl_display` ([`Backend::from_foreign_display`]) with an event queue of its own;
//! libwayland's `prepare_read`/`read_events` protocol lets this thread and winit's read the one
//! socket side by side. That one call is this module's only `unsafe`.

#![allow(unsafe_code)]

use std::any::Any;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use rustix::fd::OwnedFd;
use wayland_backend::client::Backend;
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child};
pub use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1};
use wayland_protocols::wp::tablet::zv2::client::{
    zwp_tablet_manager_v2, zwp_tablet_pad_dial_v2, zwp_tablet_pad_group_v2, zwp_tablet_pad_ring_v2, zwp_tablet_pad_strip_v2, zwp_tablet_pad_v2,
    zwp_tablet_seat_v2, zwp_tablet_tool_v2, zwp_tablet_v2,
};

use crate::Error;
use crate::wl::{self, Action, Tool, ToolEvent};

/// The most actions kept between two frames of the UI; older moves go first ([`wl::trim`]; a UI
/// that stopped drawing must not grow this without bound).
const MOST_QUEUED: usize = 4096;

/// The cursor to show for the pen over the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    /// No cursor: the UI draws its own (a brush outline).
    Hidden,
    /// A system cursor, by its `wp_cursor_shape_v1` shape.
    Shape(Shape),
}

/// The running reader. Dropping it wakes and joins the thread.
pub struct Reader {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    /// The window whose handles lent the display. Declared last: it is dropped after `shared`,
    /// which holds the connection on that display.
    _owner: Box<dyn Any>,
}

/// What the reader thread and the UI thread share.
struct Shared {
    conn: Connection,
    actions: Mutex<Vec<Action>>,
    cursor: Mutex<Cursors>,
    stop: AtomicBool,
    /// An eventfd the thread polls beside the socket: written to wake it once `stop` is set.
    stop_fd: OwnedFd,
    wake: Box<dyn Fn() + Send + Sync>,
}

/// The cursor the UI wants, and each tool over the window with the serial to set it with.
struct Cursors {
    wanted: Cursor,
    tools: Vec<ToolCursor>,
}

struct ToolCursor {
    tool: zwp_tablet_tool_v2::ZwpTabletToolV2,
    shape: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
    /// The `proximity_in` serial while the tool is over the window.
    serial: Option<u32>,
    shown: Option<Cursor>,
}

impl Cursors {
    /// Gives every tool over the window the wanted cursor, where it doesn't have it yet.
    fn apply(&mut self) {
        let wanted = self.wanted;
        for t in &mut self.tools {
            let Some(serial) = t.serial else { continue };
            if t.shown == Some(wanted) {
                continue;
            }
            match (wanted, &t.shape) {
                (Cursor::Hidden, Some(_)) => t.tool.set_cursor(serial, None, 0, 0),
                (Cursor::Shape(shape), Some(device)) => device.set_shape(serial, shape),
                // Without the cursor-shape protocol a hidden cursor could not be shown again, so
                // none is hidden: the compositor keeps its default cursor.
                (_, None) => {}
            }
            t.shown = Some(wanted);
        }
    }
}

impl Reader {
    /// Binds the tablet protocol on the display connection of the window `owner` and starts
    /// reading. The reader keeps `owner` (a shared window) for as long as it uses the display.
    /// `wake` is called (from the reader thread) when actions are waiting.
    /// `Err` when the window isn't on Wayland or the compositor has no tablet-v2.
    pub fn start<W: HasDisplayHandle + HasWindowHandle + 'static>(owner: W, wake: Box<dyn Fn() + Send + Sync>) -> Result<Self, Error> {
        // Boxed first, so the handles are borrowed from where `owner` stays.
        let owner = Box::new(owner);
        let (Ok(display), Ok(window)) = (owner.display_handle(), owner.window_handle()) else {
            return Err(Error::Unsupported("the window has no handle".into()));
        };
        let RawDisplayHandle::Wayland(display) = display.as_raw() else {
            return Err(Error::Unsupported("the window is not on Wayland".into()));
        };
        let RawWindowHandle::Wayland(window) = window.as_raw() else {
            return Err(Error::Unsupported("the window is not on Wayland".into()));
        };
        // SAFETY: `display` is the live `wl_display` of `owner`'s display handle, which
        // raw-window-handle keeps valid while `owner` is borrowed. The returned reader owns
        // `owner`, and drops it only after joining the thread and dropping the connection (on an
        // error here, the connection's locals are dropped before `owner` too). A foreign backend
        // never disconnects or destroys the display.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let mut queue: EventQueue<State> = conn.new_event_queue();
        let qh = queue.handle();
        let _registry = conn.display().get_registry(&qh, ());
        let stop_fd = rustix::event::eventfd(0, rustix::event::EventfdFlags::CLOEXEC)
            .map_err(|e| Error::Platform(format!("cannot make the tablet thread's wake event: {e}")))?;
        let shared = Arc::new(Shared {
            conn: conn.clone(),
            actions: Mutex::new(Vec::new()),
            cursor: Mutex::new(Cursors { wanted: Cursor::Hidden, tools: Vec::new() }),
            stop: AtomicBool::new(false),
            stop_fd,
            wake,
        });
        let mut state = State { surface: window.surface.as_ptr() as usize, shared: shared.clone(), manager: None, cursor_shape: None, seats: Vec::new() };
        // The globals, then the seats' tablet seats and their tools.
        queue.roundtrip(&mut state).map_err(|e| Error::Platform(format!("Wayland roundtrip: {e}")))?;
        if state.manager.is_none() {
            return Err(Error::Unsupported("the compositor has no tablet protocol (zwp_tablet_manager_v2)".into()));
        }
        queue.roundtrip(&mut state).map_err(|e| Error::Platform(format!("Wayland roundtrip: {e}")))?;
        let thread_shared = shared.clone();
        let thread = std::thread::Builder::new()
            .name("photocraft-tablet-wayland".into())
            .spawn(move || {
                let run = std::panic::AssertUnwindSafe(|| run(&conn, &mut queue, &mut state));
                if std::panic::catch_unwind(run).is_err() {
                    log::warn!("tablet: the Wayland reader stopped after a panic");
                }
                drop(thread_shared);
            })
            .map_err(|e| Error::Platform(format!("cannot start the tablet thread: {e}")))?;
        Ok(Self { shared, thread: Some(thread), _owner: owner })
    }

    /// The actions since the last drain, in order.
    pub fn drain(&self) -> Vec<Action> {
        std::mem::take(&mut *self.shared.actions.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Shows `cursor` for the pen over the window (now, and whenever a pen comes in).
    pub fn set_cursor(&self, cursor: Cursor) {
        let mut cursors = self.shared.cursor.lock().unwrap_or_else(PoisonError::into_inner);
        if cursors.wanted == cursor {
            return;
        }
        cursors.wanted = cursor;
        cursors.apply();
        drop(cursors);
        let _ = self.shared.conn.flush();
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        // Writing 1 to our own eventfd fails only if its counter is full, when it already wakes.
        let _ = rustix::io::write(&self.shared.stop_fd, &1u64.to_ne_bytes());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Reads and dispatches until stopped or the connection fails.
fn run(conn: &Connection, queue: &mut EventQueue<State>, state: &mut State) {
    while !state.shared.stop.load(Ordering::Relaxed) {
        if let Err(e) = queue.dispatch_pending(state) {
            log::warn!("tablet: Wayland reader stopped: {e}");
            return;
        }
        let _ = conn.flush();
        let Some(guard) = conn.prepare_read() else {
            // winit's thread read events for this queue: dispatch them first.
            if let Err(e) = conn.backend().dispatch_inner_queue() {
                log::warn!("tablet: Wayland reader stopped: {e}");
                return;
            }
            continue;
        };
        // Sleeps until the socket has events or the reader is dropped.
        let readable = {
            let fd = guard.connection_fd();
            let mut fds = [
                rustix::event::PollFd::new(&fd, rustix::event::PollFlags::IN),
                rustix::event::PollFd::new(&state.shared.stop_fd, rustix::event::PollFlags::IN),
            ];
            match rustix::event::poll(&mut fds, None) {
                Ok(_) => fds.first().is_some_and(|socket| !socket.revents().is_empty()),
                Err(rustix::io::Errno::INTR) => false,
                Err(e) => {
                    log::warn!("tablet: Wayland reader stopped: {e}");
                    return;
                }
            }
        };
        // Dropping an unread guard cancels the read, so winit's thread isn't kept waiting.
        if readable && let Err(e) = guard.read() {
            log::warn!("tablet: Wayland reader stopped: {e}");
            return;
        }
    }
}

/// The reader thread's protocol state.
struct State {
    /// Winit's `wl_surface` (its proxy address), to tell the window from other surfaces.
    surface: usize,
    shared: Arc<Shared>,
    manager: Option<zwp_tablet_manager_v2::ZwpTabletManagerV2>,
    cursor_shape: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
    /// Seats announced before the tablet manager, bound once it is.
    seats: Vec<wl_seat::WlSeat>,
}

impl State {
    fn tablet_seat(&self, seat: &wl_seat::WlSeat, qh: &QueueHandle<Self>) {
        if let Some(manager) = &self.manager {
            let _ = manager.get_tablet_seat(seat, qh, ());
        }
    }

    fn push(&self, actions: Vec<Action>) {
        if actions.is_empty() {
            return;
        }
        {
            let mut queued = self.shared.actions.lock().unwrap_or_else(PoisonError::into_inner);
            queued.extend(actions);
            wl::trim(&mut queued, MOST_QUEUED);
        }
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.shared.wake)()));
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(state: &mut Self, registry: &wl_registry::WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_registry::Event::Global { name, interface, version } = event else { return };
        match interface.as_str() {
            "zwp_tablet_manager_v2" if state.manager.is_none() => {
                state.manager = Some(registry.bind(name, version.min(1), qh, ()));
                for seat in std::mem::take(&mut state.seats) {
                    state.tablet_seat(&seat, qh);
                }
            }
            "wp_cursor_shape_manager_v1" if state.cursor_shape.is_none() => state.cursor_shape = Some(registry.bind(name, version.min(1), qh, ())),
            "wl_seat" => {
                let seat: wl_seat::WlSeat = registry.bind(name, version.min(1), qh, ());
                if state.manager.is_some() {
                    state.tablet_seat(&seat, qh);
                } else if state.seats.len() < 16 {
                    state.seats.push(seat);
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore zwp_tablet_manager_v2::ZwpTabletManagerV2);
delegate_noop!(State: ignore wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(State: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
delegate_noop!(State: ignore zwp_tablet_pad_ring_v2::ZwpTabletPadRingV2);
delegate_noop!(State: ignore zwp_tablet_pad_strip_v2::ZwpTabletPadStripV2);
delegate_noop!(State: ignore zwp_tablet_pad_dial_v2::ZwpTabletPadDialV2);

impl Dispatch<zwp_tablet_seat_v2::ZwpTabletSeatV2, ()> for State {
    fn event(state: &mut Self, _: &zwp_tablet_seat_v2::ZwpTabletSeatV2, event: zwp_tablet_seat_v2::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let zwp_tablet_seat_v2::Event::ToolAdded { id } = event {
            let mut cursors = state.shared.cursor.lock().unwrap_or_else(PoisonError::into_inner);
            // Bounded: tools are few; a removed tool leaves the list (see `Removed`).
            if cursors.tools.len() < 64 {
                let shape = state.cursor_shape.as_ref().map(|m| m.get_tablet_tool_v2(&id, qh, ()));
                cursors.tools.push(ToolCursor { tool: id, shape, serial: None, shown: None });
            }
        }
    }

    event_created_child!(State, zwp_tablet_seat_v2::ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (zwp_tablet_v2::ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (zwp_tablet_tool_v2::ZwpTabletToolV2, Mutex::new(Tool::default())),
        zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (zwp_tablet_pad_v2::ZwpTabletPadV2, Mutex::new(Vec::new())),
    ]);
}

// The client destroys what the compositor reports removed. A pad's groups, rings, strips and
// dials go with it, so each pad and group keeps what it was offered (bounded; they are few).

impl Dispatch<zwp_tablet_v2::ZwpTabletV2, ()> for State {
    fn event(_: &mut Self, tablet: &zwp_tablet_v2::ZwpTabletV2, event: zwp_tablet_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let zwp_tablet_v2::Event::Removed = event {
            tablet.destroy();
        }
    }
}

/// A pad's groups.
type PadGroups = Mutex<Vec<zwp_tablet_pad_group_v2::ZwpTabletPadGroupV2>>;

/// A pad group's controls.
type PadParts = Mutex<Vec<PadPart>>;

enum PadPart {
    Ring(zwp_tablet_pad_ring_v2::ZwpTabletPadRingV2),
    Strip(zwp_tablet_pad_strip_v2::ZwpTabletPadStripV2),
    Dial(zwp_tablet_pad_dial_v2::ZwpTabletPadDialV2),
}

/// The most groups of a pad, and controls of a group, that are remembered.
const MOST_PAD_PARTS: usize = 64;

fn keep<T>(list: &Mutex<Vec<T>>, item: T) {
    let mut list = list.lock().unwrap_or_else(PoisonError::into_inner);
    if list.len() < MOST_PAD_PARTS {
        list.push(item);
    }
}

fn destroy_pad(pad: &zwp_tablet_pad_v2::ZwpTabletPadV2, groups: &PadGroups) {
    for group in std::mem::take(&mut *groups.lock().unwrap_or_else(PoisonError::into_inner)) {
        if let Some(parts) = group.data::<PadParts>() {
            for part in std::mem::take(&mut *parts.lock().unwrap_or_else(PoisonError::into_inner)) {
                match part {
                    PadPart::Ring(ring) => ring.destroy(),
                    PadPart::Strip(strip) => strip.destroy(),
                    PadPart::Dial(dial) => dial.destroy(),
                }
            }
        }
        group.destroy();
    }
    pad.destroy();
}

impl Dispatch<zwp_tablet_pad_v2::ZwpTabletPadV2, PadGroups> for State {
    fn event(
        _: &mut Self,
        pad: &zwp_tablet_pad_v2::ZwpTabletPadV2,
        event: zwp_tablet_pad_v2::Event,
        groups: &PadGroups,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_tablet_pad_v2::Event::Group { pad_group } => keep(groups, pad_group),
            zwp_tablet_pad_v2::Event::Removed => destroy_pad(pad, groups),
            _ => {}
        }
    }

    event_created_child!(State, zwp_tablet_pad_v2::ZwpTabletPadV2, [
        zwp_tablet_pad_v2::EVT_GROUP_OPCODE => (zwp_tablet_pad_group_v2::ZwpTabletPadGroupV2, Mutex::new(Vec::new())),
    ]);
}

impl Dispatch<zwp_tablet_pad_group_v2::ZwpTabletPadGroupV2, PadParts> for State {
    fn event(
        _: &mut Self,
        _: &zwp_tablet_pad_group_v2::ZwpTabletPadGroupV2,
        event: zwp_tablet_pad_group_v2::Event,
        parts: &PadParts,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_tablet_pad_group_v2::Event as E;
        match event {
            E::Ring { ring } => keep(parts, PadPart::Ring(ring)),
            E::Strip { strip } => keep(parts, PadPart::Strip(strip)),
            E::Dial { dial } => keep(parts, PadPart::Dial(dial)),
            _ => {}
        }
    }

    event_created_child!(State, zwp_tablet_pad_group_v2::ZwpTabletPadGroupV2, [
        zwp_tablet_pad_group_v2::EVT_RING_OPCODE => (zwp_tablet_pad_ring_v2::ZwpTabletPadRingV2, ()),
        zwp_tablet_pad_group_v2::EVT_STRIP_OPCODE => (zwp_tablet_pad_strip_v2::ZwpTabletPadStripV2, ()),
        zwp_tablet_pad_group_v2::EVT_DIAL_OPCODE => (zwp_tablet_pad_dial_v2::ZwpTabletPadDialV2, ()),
    ]);
}

impl Dispatch<zwp_tablet_tool_v2::ZwpTabletToolV2, Mutex<Tool>> for State {
    fn event(
        state: &mut Self,
        proxy: &zwp_tablet_tool_v2::ZwpTabletToolV2,
        event: zwp_tablet_tool_v2::Event,
        tool: &Mutex<Tool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_tablet_tool_v2::Event as E;
        let mapped = match event {
            E::Type { tool_type } => Some(ToolEvent::Eraser(matches!(tool_type, WEnum::Value(zwp_tablet_tool_v2::Type::Eraser)))),
            E::Capability { capability: WEnum::Value(zwp_tablet_tool_v2::Capability::Pressure) } => Some(ToolEvent::HasPressure),
            E::Capability { capability: WEnum::Value(zwp_tablet_tool_v2::Capability::Rotation) } => Some(ToolEvent::HasRotation),
            E::ProximityIn { serial, surface, .. } => {
                let on_window = surface.id().as_ptr() as usize == state.surface;
                state.proximity(proxy, on_window.then_some(serial));
                Some(ToolEvent::ProximityIn { on_window })
            }
            E::ProximityOut => {
                state.proximity(proxy, None);
                Some(ToolEvent::ProximityOut)
            }
            E::Down { .. } => Some(ToolEvent::Down),
            E::Up => Some(ToolEvent::Up),
            E::Motion { x, y } => Some(ToolEvent::Motion { x, y }),
            E::Pressure { pressure } => Some(ToolEvent::Pressure(pressure)),
            E::Tilt { tilt_x, tilt_y } => Some(ToolEvent::Tilt { x: tilt_x, y: tilt_y }),
            E::Rotation { degrees } => Some(ToolEvent::Rotation(degrees)),
            E::Button { button, state: s, .. } => {
                Some(ToolEvent::Button { code: button, pressed: matches!(s, WEnum::Value(zwp_tablet_tool_v2::ButtonState::Pressed)) })
            }
            E::Removed => {
                let mut cursors = state.shared.cursor.lock().unwrap_or_else(PoisonError::into_inner);
                cursors.tools.retain(|t| {
                    let removed = t.tool == *proxy;
                    if removed && let Some(device) = &t.shape {
                        device.destroy();
                    }
                    !removed
                });
                // The tool sends nothing more; its state (`tool`) is still ours for the last frame.
                proxy.destroy();
                drop(cursors);
                Some(ToolEvent::Removed)
            }
            E::Frame { .. } => Some(ToolEvent::Frame),
            _ => None,
        };
        let Some(event) = mapped else { return };
        let is_frame = event == ToolEvent::Frame;
        let actions = tool.lock().unwrap_or_else(PoisonError::into_inner).handle(event);
        state.push(actions);
        // A removed tool ends with its last frame; give it one now if none comes.
        if !is_frame && event == ToolEvent::Removed {
            let actions = tool.lock().unwrap_or_else(PoisonError::into_inner).handle(ToolEvent::Frame);
            state.push(actions);
        }
    }
}

impl State {
    /// Records whether `tool` is over the window (with the serial to set its cursor with) and
    /// gives it the wanted cursor.
    fn proximity(&self, tool: &zwp_tablet_tool_v2::ZwpTabletToolV2, serial: Option<u32>) {
        let mut cursors = self.shared.cursor.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(t) = cursors.tools.iter_mut().find(|t| t.tool == *tool) {
            t.serial = serial;
            t.shown = None;
        }
        cursors.apply();
    }
}
