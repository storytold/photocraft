//! Resetting the preferences while PhotoCraft starts (#29434): `--reset-preferences`, or
//! Ctrl+Alt+Shift (⌘⌥⇧ on macOS) held during the start, for settings that keep somebody from
//! reaching Preferences › General › Reset Preferences On Quit.
//!
//! Both ask first, so a flag that stays saved in a shortcut or a launcher resets nothing by itself.
//! After the answer PhotoCraft starts again in a fresh process: the settings are read all over the
//! start (the graphics backend, the window frame, the language), and on macOS the native question
//! creates AppKit's shared application, which winit must create itself.
//!
//! People press the keys just after the click, so they are watched until the window opens. Native
//! Wayland has no way to ask for held keys; the flag works there.

use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use photocraft_ui_egui::i18n;

/// Set for the process started after the answer: it neither watches the keys, which may still be
/// held, nor acts on the flag, which is still on its command line.
const ANSWERED_ENV: &str = "PHOTOCRAFT_RESET_PREFERENCES_ANSWERED";

const POLL: Duration = Duration::from_millis(15);

/// What this start knows about a wish to reset the preferences.
pub struct Request {
    flag: bool,
    keys: Arc<AtomicBool>,
    /// The start is over: the watching thread ends.
    done: Arc<AtomicBool>,
}

impl Request {
    /// Starts watching the keys, unless `automation` drives this launch (nobody would answer) or
    /// the question has been answered.
    pub fn watch(flag: bool, automation: bool) -> Self {
        let answered = std::env::var_os(ANSWERED_ENV).is_some();
        let request = Self { flag: flag && !answered, keys: Arc::default(), done: Arc::default() };
        if !automation
            && !answered
            && let Some(mut held) = platform::keys_held()
        {
            let (keys, done) = (Arc::clone(&request.keys), Arc::clone(&request.done));
            let watching = std::thread::Builder::new().name("reset-keys".into()).spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    if held() {
                        keys.store(true, Ordering::Relaxed);
                        return;
                    }
                    std::thread::sleep(POLL);
                }
            });
            if let Err(e) = watching {
                log::warn!("could not watch for the reset keys: {e}");
            }
        }
        request
    }

    /// Whether the flag was given (and not answered yet).
    #[cfg(not(target_os = "macos"))]
    pub fn by_flag(&self) -> bool {
        self.flag
    }

    /// Whether to ask now.
    pub fn wanted(&self) -> bool {
        self.flag || self.keys.load(Ordering::Relaxed)
    }

    /// [`Self::wanted`] for the last time: stops watching the keys.
    pub fn finish(&self) -> bool {
        self.done.store(true, Ordering::Relaxed);
        self.wanted()
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
    }
}

/// Asks, resets the saved preferences after a Yes, and starts PhotoCraft again with the same
/// arguments. This process must have given up single-instance, and must end afterwards.
pub fn ask_and_restart(language: &str) {
    i18n::set_current(i18n::Lang::from_pref(language));
    if confirmed() {
        match reset() {
            Ok(()) => log::info!("the preferences were reset at startup"),
            Err(error) => tell(&i18n::fmt(i18n::t("The preferences could not be reset: {error}"), &[("error", &error)])),
        }
    } else {
        log::info!("the preferences were not reset: not confirmed");
    }
    let started = std::env::current_exe().and_then(|exe| Command::new(exe).args(std::env::args_os().skip(1)).env(ANSWERED_ENV, "1").spawn());
    if let Err(error) = started {
        tell(&i18n::fmt(i18n::t("PhotoCraft could not start again: {error}"), &[("error", &error.to_string())]));
    }
}

/// `--reset-preferences` while PhotoCraft is running: the running one keeps its settings.
#[cfg(not(target_os = "macos"))]
pub fn tell_already_running(language: &str) {
    i18n::set_current(i18n::Lang::from_pref(language));
    tell(i18n::t("PhotoCraft is already running, so its preferences were not reset. Quit it, then try again."));
}

fn confirmed() -> bool {
    rfd::MessageDialog::new()
        .set_title("PhotoCraft")
        .set_description(i18n::t("Reset all PhotoCraft preferences to their defaults? Recent files, presets and saved shortcut sets are kept."))
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

fn tell(message: &str) {
    use std::io::Write as _;
    log::warn!("{message}");
    let _ = writeln!(std::io::stderr(), "{message}");
    if crate::startup_report::needs_dialog(false) {
        let _ = rfd::MessageDialog::new()
            .set_title("PhotoCraft")
            .set_description(message)
            .set_level(rfd::MessageLevel::Warning)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

/// Resets the settings file as Reset Preferences On Quit does.
fn reset() -> Result<(), String> {
    let (mut store, _) = crate::services::settings_store();
    let mut saved = store.get().clone();
    photocraft_engine::prefs::reset_saved(&mut saved)?;
    store.set(saved);
    store.flush().map_err(|e| e.to_string())
}

/// Reads whether the three keys are held; `None` where the system can't say.
type KeysHeld = Box<dyn FnMut() -> bool + Send>;

#[cfg(target_os = "windows")]
mod platform {
    use winsafe::{GetAsyncKeyState, co::VK};

    pub fn keys_held() -> Option<super::KeysHeld> {
        Some(Box::new(|| [VK::CONTROL, VK::MENU, VK::SHIFT].into_iter().all(GetAsyncKeyState)))
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use core_graphics2::event_source::CGEventSource;
    use core_graphics2::event_types::{CGEventFlags, CGEventSourceStateID};

    pub fn keys_held() -> Option<super::KeysHeld> {
        Some(Box::new(|| {
            let flags = CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState);
            [CGEventFlags::MaskCommand, CGEventFlags::MaskAlternate, CGEventFlags::MaskShift].into_iter().all(|key| flags.contains(key))
        }))
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{ConnectionExt as _, KeyButMask};

    /// An X11 session, or Xwayland while one of its windows has the keyboard.
    pub fn keys_held() -> Option<super::KeysHeld> {
        std::env::var_os("DISPLAY").filter(|display| !display.is_empty())?;
        let mut connection = None;
        let mut failed = false;
        Some(Box::new(move || {
            if failed {
                return false;
            }
            if connection.is_none() {
                connection = x11rb::connect(None).ok();
            }
            let mask = connection.as_ref().and_then(|(x, screen)| {
                let root = x.setup().roots.get(*screen)?.root;
                Some(x.query_pointer(root).ok()?.reply().ok()?.mask)
            });
            failed = mask.is_none();
            let keys = KeyButMask::CONTROL | KeyButMask::MOD1 | KeyButMask::SHIFT;
            mask.is_some_and(|mask| mask & keys == keys)
        }))
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod platform {
    pub fn keys_held() -> Option<super::KeysHeld> {
        None
    }
}
