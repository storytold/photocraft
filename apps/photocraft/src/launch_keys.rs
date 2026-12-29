//! Whether Ctrl+Alt is held while the app starts, which opens Scratch Disk Preferences (#25984). The window has no
//! keyboard focus yet, so winit and egui can't say; the state is read from the OS once, as the window is created.
//! Reading it earlier would also catch a desktop shortcut's own Ctrl+Alt+letter key.
//!
//! - **Windows**: `GetAsyncKeyState` through the safe `winsafe` binding.
//! - **X11**: the modifier mask `QueryPointer` reports.
//! - **macOS, Wayland sessions**: `None`. macOS has its own key pair, not supported yet. Wayland has no such query, and
//!   XWayland learns of held keys only once one of its windows has the focus.

pub use platform::ctrl_alt_held;

#[cfg(target_os = "windows")]
mod platform {
    pub fn ctrl_alt_held(_cc: &eframe::CreationContext<'_>) -> Option<bool> {
        use winsafe::{GetAsyncKeyState, co::VK};
        // AltGr alone reads as left Ctrl with right Alt, so that pair doesn't count.
        let ctrl_alt = GetAsyncKeyState(VK::CONTROL) && GetAsyncKeyState(VK::MENU);
        let alt_gr_only = !GetAsyncKeyState(VK::LMENU) && !GetAsyncKeyState(VK::RCONTROL);
        Some(ctrl_alt && !alt_gr_only && !GetAsyncKeyState(VK::SHIFT))
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use eframe::wgpu::rwh::{HasWindowHandle, RawWindowHandle};
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{ConnectionExt as _, KeyButMask};
    use x11rb::rust_connection::RustConnection;

    use crate::linux_libs::{DisplaySession, session_from_env};

    pub fn ctrl_alt_held(cc: &eframe::CreationContext<'_>) -> Option<bool> {
        if !matches!(cc.window_handle().ok()?.as_raw(), RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) {
            return None;
        }
        // An X11 window in a Wayland session is on XWayland.
        if session_from_env(|name| std::env::var(name).ok()) == DisplaySession::Wayland {
            return None;
        }
        match modifiers() {
            Ok(mask) => Some(mask.contains(KeyButMask::CONTROL | KeyButMask::MOD1) && !mask.contains(KeyButMask::SHIFT)),
            Err(error) => {
                log::warn!("couldn't read the keys held at launch: {error}");
                None
            }
        }
    }

    fn modifiers() -> Result<KeyButMask, String> {
        let (conn, screen) = RustConnection::connect(None).map_err(|e| e.to_string())?;
        let root = conn.setup().roots.get(screen).ok_or("no X screen")?.root;
        Ok(conn.query_pointer(root).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?.mask)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod platform {
    pub fn ctrl_alt_held(_cc: &eframe::CreationContext<'_>) -> Option<bool> {
        None
    }
}
