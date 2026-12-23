//! Whether Ctrl+Alt is held while the app starts, which opens Scratch Disk Preferences (#25984). The window has no
//! keyboard focus yet, so winit and egui can't say; the state is read from the OS once, as the window is created.
//! Reading it earlier would also catch a desktop shortcut's own Ctrl+Alt+letter key.
//!
//! - **Windows**: `GetAsyncKeyState` through the safe `winsafe` binding.
//! - **X11 (and XWayland)**: the modifier mask `QueryPointer` reports.
//! - **macOS, native Wayland**: `None`. macOS has its own key pair, not supported yet; Wayland has no such query.

pub use platform::ctrl_alt_held;

#[cfg(target_os = "windows")]
mod platform {
    pub fn ctrl_alt_held(_cc: &eframe::CreationContext<'_>) -> Option<bool> {
        use winsafe::{GetAsyncKeyState, co::VK};
        Some(GetAsyncKeyState(VK::CONTROL) && GetAsyncKeyState(VK::MENU) && !GetAsyncKeyState(VK::SHIFT))
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use eframe::wgpu::rwh::{HasWindowHandle, RawWindowHandle};
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{ConnectionExt as _, KeyButMask};
    use x11rb::rust_connection::RustConnection;

    pub fn ctrl_alt_held(cc: &eframe::CreationContext<'_>) -> Option<bool> {
        if !matches!(cc.window_handle().ok()?.as_raw(), RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) {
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
