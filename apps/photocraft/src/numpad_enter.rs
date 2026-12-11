//! Keypad Enter vs main Return, read from the OS each frame (#6007).
//!
//! egui-winit maps both to [`egui::Key::Enter`]. Photoshop commits inline type on the keypad key
//! and inserts a line break on Return. [`photocraft_ui_egui::keyboard_tags`] tags keypad presses
//! when this service reports the numpad key down without main Return (same polling idea as
//! [`caps_lock`]).
//!
//! - **macOS**: `CGEventSource::key_state` for keypad Enter (`0x4C`) and Return (`0x24`).
//! - **X11 (and XWayland)**: `XQueryKeymap` for `XK_KP_Enter` and `XK_Return`.
//! - **Windows**: both keys share `VK_RETURN` in `GetAsyncKeyState`, and `MapVirtualKey` is a
//!   static layout table, so neither says which is held. A `WH_KEYBOARD` hook on the UI thread
//!   records the extended-key flag of each Return press (set for keypad Enter); the service
//!   reports that key while `GetAsyncKeyState(VK::RETURN)` says Return is down.
//! - **Native Wayland / web**: no global keyboard query; the service is `None`.

pub use platform::service;

#[cfg(target_os = "macos")]
mod platform {
    use core_graphics2::event_source::CGEventSource;
    use core_graphics2::event_types::CGEventSourceStateID;
    use photocraft_ui_egui::EnterKeysFn;

    const KEYPAD_ENTER: u16 = 0x4c;
    const RETURN: u16 = 0x24;

    pub fn service(_cc: &eframe::CreationContext<'_>) -> Option<EnterKeysFn> {
        Some(Box::new(|| {
            let st = CGEventSourceStateID::CombinedSessionState;
            (CGEventSource::key_state(st, KEYPAD_ENTER), CGEventSource::key_state(st, RETURN))
        }))
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use photocraft_ui_egui::EnterKeysFn;
    use std::sync::atomic::{AtomicU8, Ordering};
    use winsafe::co::{VK, WH};

    const NONE: u8 = 0;
    const MAIN: u8 = 1;
    const NUMPAD: u8 = 2;
    /// `lParam` bit 24 of a keyboard message: the extended-key flag (set for keypad Enter).
    const EXTENDED_FLAG: u32 = 1 << 24;
    /// `lParam` bit 31 of a keyboard message: the transition state (set on release).
    const RELEASE_FLAG: u32 = 1 << 31;

    /// Which Enter key went down last, from the per-press extended-key flag.
    static LAST_ENTER_DOWN: AtomicU8 = AtomicU8::new(NONE);

    /// `WH_KEYBOARD` hook for the UI thread: `GetAsyncKeyState` reports both Enter keys as
    /// `VK_RETURN`, but the key message tells the keypad key apart by its extended-key flag.
    extern "system" fn keyboard_hook(code: i32, wparam: usize, lparam: isize) -> isize {
        // HC_ACTION: the message carries a key; negative codes must only be passed on.
        let flags = lparam as u32;
        if code == 0 && wparam == VK::RETURN.raw() as usize && flags & RELEASE_FLAG == 0 {
            let which = if flags & EXTENDED_FLAG != 0 { NUMPAD } else { MAIN };
            LAST_ENTER_DOWN.store(which, Ordering::Relaxed);
        }
        winsafe::CallNextHookEx(code, wparam, lparam)
    }

    pub fn service(_cc: &eframe::CreationContext<'_>) -> Option<EnterKeysFn> {
        // Called on the thread that owns the window, which the hook is limited to.
        let hook = match winsafe::HHOOK::SetWindowsHookEx(WH::KEYBOARD, keyboard_hook, None, Some(winsafe::GetCurrentThreadId())) {
            Ok(h) => h,
            Err(e) => {
                log::warn!("enter_keys: {e}");
                return None;
            }
        };
        Some(Box::new(move || {
            // Keeps the hook installed for the life of the app.
            let _hook = &hook;
            if !winsafe::GetAsyncKeyState(VK::RETURN) {
                return (false, false);
            }
            match LAST_ENTER_DOWN.load(Ordering::Relaxed) {
                NUMPAD => (true, false),
                MAIN => (false, true),
                _ => (false, false),
            }
        }))
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use eframe::wgpu::rwh::{HasWindowHandle, RawWindowHandle};
    use photocraft_ui_egui::EnterKeysFn;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt as _;
    use x11rb::rust_connection::RustConnection;

    const XK_RETURN: u32 = 0xff0d;
    const XK_KP_ENTER: u32 = 0xff8d;

    struct State {
        conn: RustConnection,
        main_kc: u8,
        numpad_kc: u8,
    }

    fn keycodes(conn: &RustConnection) -> Result<(u8, u8), String> {
        let setup = conn.setup();
        let min_kc = setup.min_keycode;
        let count = setup.max_keycode - min_kc + 1;
        let map = conn.get_keyboard_mapping(min_kc, count).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?;
        let per = map.keysyms_per_keycode as usize;
        let mut main_kc = None;
        let mut numpad_kc = None;
        for i in 0..count as usize {
            let kc = min_kc + i as u8;
            let start = i * per;
            let end = start.saturating_add(per).min(map.keysyms.len());
            let group = &map.keysyms[start..end];
            if group.contains(&XK_RETURN) {
                main_kc = Some(kc);
            }
            if group.contains(&XK_KP_ENTER) {
                numpad_kc = Some(kc);
            }
        }
        Ok((main_kc.ok_or("no XK_Return keycode")?, numpad_kc.ok_or("no XK_KP_Enter keycode")?))
    }

    fn down(conn: &RustConnection, kc: u8) -> bool {
        let map = match conn.query_keymap().ok().and_then(|c| c.reply().ok()) {
            Some(m) => m,
            None => return false,
        };
        let bit = kc as usize;
        map.keys.get(bit / 8).is_some_and(|b| b & (1 << (bit % 8)) != 0)
    }

    pub fn service(cc: &eframe::CreationContext<'_>) -> Option<EnterKeysFn> {
        let is_x11 = matches!(cc.window_handle().ok()?.as_raw(), RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_));
        if !is_x11 {
            return None;
        }
        let (conn, _) = match RustConnection::connect(None) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("enter_keys: {e}");
                return None;
            }
        };
        let (main_kc, numpad_kc) = match keycodes(&conn) {
            Ok(k) => k,
            Err(e) => {
                log::warn!("enter_keys: {e}");
                return None;
            }
        };
        let state = State { conn, main_kc, numpad_kc };
        Some(Box::new(move || (down(&state.conn, state.numpad_kc), down(&state.conn, state.main_kc))))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
mod platform {
    use photocraft_ui_egui::EnterKeysFn;

    pub fn service(_cc: &eframe::CreationContext<'_>) -> Option<EnterKeysFn> {
        None
    }
}
