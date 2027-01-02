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
//!
//! A running PhotoCraft would save its own settings over a reset, so nothing is reset while one
//! holds the instance lock, and this process holds it until the new one starts.

use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use photocraft_ui_egui::i18n;

use crate::single_instance::{self, Primary};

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
    /// Only variables ask for a control server, and whether it starts isn't known yet: the keys
    /// are collected, but nothing acts on them ([`Request::control_started`]).
    undecided: AtomicBool,
    /// The control server started: the keys that were collected don't count.
    ignored: AtomicBool,
}

impl Request {
    /// Starts watching the keys, unless `automation` drives this launch (nobody would answer) or
    /// the question has been answered. `from_env`: only variables ask for a control server. Such a
    /// launch is a person's unless the server starts, so the keys are watched but not acted on
    /// until [`Request::control_started`] says whether it did.
    pub fn watch(flag: bool, automation: bool, from_env: bool) -> Self {
        let answered = std::env::var_os(ANSWERED_ENV).is_some();
        let request =
            Self { flag: flag && !answered, keys: Arc::default(), done: Arc::default(), undecided: AtomicBool::new(from_env), ignored: AtomicBool::new(false) };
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

    /// The control server that only variables asked for has been set up (`started`) or couldn't
    /// be. A server that runs is a script's: the keys held meanwhile are dropped, and watching
    /// ends. Without one the launch is a person's and the keys count as for any launch.
    pub fn control_started(&self, started: bool) {
        if started {
            self.ignored.store(true, Ordering::Relaxed);
            self.done.store(true, Ordering::Relaxed);
        }
        self.undecided.store(false, Ordering::Relaxed);
    }

    /// Whether the keys count now: not before the control server is known, not once it runs.
    fn keys_wanted(&self) -> bool {
        !self.undecided.load(Ordering::Relaxed) && !self.ignored.load(Ordering::Relaxed) && self.keys.load(Ordering::Relaxed)
    }

    /// Whether to ask before anything else starts. On macOS held keys wait for the window: a
    /// document opened from Finder arrives as an Apple event, which only the event loop receives.
    pub fn wanted_early(&self) -> bool {
        self.flag || (cfg!(not(target_os = "macos")) && self.keys_wanted())
    }

    /// Whether to ask, for the last time: stops watching the keys.
    pub fn finish(&self) -> bool {
        self.done.store(true, Ordering::Relaxed);
        self.flag || self.keys_wanted()
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
    }
}

/// Asks, resets the saved preferences after a Yes, and starts PhotoCraft again with the same
/// arguments plus `files`, the documents that reached this process another way. `more_files` is
/// asked once more after the answer, for documents that arrived while the question was up and that
/// `primary` does not receive (the Apple events on macOS). `primary` is given up just before that
/// start. This process must end afterwards. When another PhotoCraft is running it only says so and
/// starts nothing.
pub fn ask_and_restart(language: &str, primary: Option<&Primary>, mut files: Vec<String>, more_files: &dyn Fn() -> Vec<String>) {
    i18n::set_current(i18n::Lang::from_pref(language));
    // A launch that is not the primary (`--safe-gpu`, macOS, ...) takes the lock for the question.
    let lock = if primary.is_none() { crate::services::config_dir().map(|dir| single_instance::lock_alone(&dir)) } else { None };
    if matches!(lock, Some(Err(std::fs::TryLockError::WouldBlock))) {
        // Like a launch handed to a running copy: say so and end, rather than open a second window
        // on the same settings. No primary exists here, and the lock is not held.
        tell_already_running(language);
        return;
    }
    if let Some(Err(error)) = &lock {
        log::warn!("could not check for a running PhotoCraft: {error}");
    }
    match ask_while_receiving(primary, &mut files) {
        rfd::MessageDialogResult::Yes => match reset() {
            Ok(()) => log::info!("the preferences were reset at startup"),
            Err(error) => tell(&i18n::fmt(i18n::t("The preferences could not be reset: {error}"), &[("error", &error)])),
        },
        // rfd's answer when it has no way to show the question (Linux without a dialog tool).
        rfd::MessageDialogResult::Cancel => tell(i18n::t("The preferences were not reset, because the question could not be shown.")),
        _ => log::info!("the preferences were not reset: not confirmed"),
    }
    files.extend(more_files());
    if let Some(primary) = primary {
        primary.shutdown();
    }
    drop(lock);
    let started = std::env::current_exe().and_then(|exe| Command::new(exe).args(std::env::args_os().skip(1)).args(files).env(ANSWERED_ENV, "1").spawn());
    if let Err(error) = started {
        tell(&i18n::fmt(i18n::t("PhotoCraft could not start again: {error}"), &[("error", &error.to_string())]));
    }
}

/// A reset asked for while PhotoCraft is running: the running one keeps its settings.
pub fn tell_already_running(language: &str) {
    i18n::set_current(i18n::Lang::from_pref(language));
    tell(i18n::t("PhotoCraft is already running, so its preferences were not reset. Quit it, then try again."));
}

/// Asks the question. Meanwhile later launches hand their files to `primary`; they are added to
/// `files`, so those launches neither wait nor open a window with the settings about to change.
fn ask_while_receiving(primary: Option<&Primary>, files: &mut Vec<String>) -> rfd::MessageDialogResult {
    let answered = AtomicBool::new(false);
    std::thread::scope(|scope| {
        if let Some(primary) = primary {
            let answered = &answered;
            let receiving = std::thread::Builder::new().name("reset-files".into()).spawn_scoped(scope, move || {
                while !answered.load(Ordering::Relaxed) {
                    files.extend(primary.take_files());
                    std::thread::sleep(POLL);
                }
            });
            if let Err(e) = receiving {
                log::warn!("could not receive files during the reset question: {e}");
            }
        }
        // The dialog stays on the main thread, where macOS needs it.
        let answer = ask();
        answered.store(true, Ordering::Relaxed);
        answer
    })
}

fn ask() -> rfd::MessageDialogResult {
    rfd::MessageDialog::new()
        .set_title("PhotoCraft")
        .set_description(i18n::t("Reset all PhotoCraft preferences to their defaults? Recent files, presets and saved shortcut sets are kept."))
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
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

    /// The left Alt: AltGr is reported as left Ctrl with the right Alt, and AltGr+Shift types
    /// characters on many layouts.
    pub fn keys_held() -> Option<super::KeysHeld> {
        Some(Box::new(|| [VK::CONTROL, VK::LMENU, VK::SHIFT].into_iter().all(GetAsyncKeyState)))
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

    use crate::linux_libs::{DisplaySession, session_from_env};

    /// Only in an X11 session: Xwayland sees the keys only while one of its windows has the
    /// keyboard, and asking could start it just for this.
    pub fn keys_held() -> Option<super::KeysHeld> {
        if session_from_env(|name| std::env::var(name).ok()) != DisplaySession::X11 {
            return None;
        }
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
