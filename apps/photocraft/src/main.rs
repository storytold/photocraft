//! PhotoCraft desktop app.
//!
//! Usage: `photocraft [options] [--] [files…]`; `photocraft --help` lists the options, which are
//! declared, with what makes a usage error (exit status 2), in `launch_args`.
//!
//! On Windows and Linux a launch hands its files to the PhotoCraft that is already running (new
//! tabs in its window) and exits; `--new-instance` starts a separate copy instead, as does any
//! `--control` launch (see `single_instance`).
//!
//! `--present-mode` (`fifo`, `autovsync`, `novsync`) and `--frame-latency` (1–3) override how
//! frames reach the display for this launch (`PHOTOCRAFT_PRESENT_MODE` / `…_FRAME_LATENCY`;
//! `presentation`); `--stroke-trace` times each brush stroke's frames (`PHOTOCRAFT_STROKE_TRACE`;
//! `photocraft_ui_egui::stroke_trace`).
//!
//! `--safe-gpu` starts with the CPU renderer (no GPU canvas; a software adapter for the window
//! where the platform has one) for this launch, e.g. after a graphics driver crash. A start that
//! crashes inside the driver also falls back by itself next time (see `gpu_startup`).
//!
//! `--in-window-menus` (or `PHOTOCRAFT_IN_WINDOW_MENUS=1`) keeps the menus inside the window on
//! macOS instead of the macOS menu bar (`photocraft_ui_egui::native_menu`).
//!
//! `--control <port>` (or `PHOTOCRAFT_CONTROL_PORT`) starts a localhost JSON-lines control server.
//! The first line must authenticate; subsequent request lines get reply lines.
//! `{"id":1,"ok":true,"result":…}`. See `photocraft_ui_egui::control` for the methods.

// Release builds on Windows are GUI-subsystem apps, so launching from the Start Menu or Explorer
// doesn't open a console window. (`--help`, `--version` and usage errors then only show when
// redirected.)
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod app_dirs;
mod app_icon;
#[cfg(target_os = "macos")]
mod apple_events;
#[cfg(test)]
mod build_channel;
mod build_flavor;
mod caps_lock;
mod crash_guard;
mod cursor;
mod gpu_startup;
mod launch_args;
mod launch_keys;
mod launch_profile;
#[cfg(target_os = "macos")]
mod mac_window;
mod process_identity;
mod profile_root;
mod reset_preferences;
// Pure logic is tested on every platform; only Linux runs the check.
#[cfg(not(target_arch = "wasm32"))]
mod external_svg;
#[cfg(any(target_os = "linux", test))]
mod linux_libs;
mod logging;
mod monitor_profile;
mod nightly_session;
mod photoshop_settings;
mod presentation;
// The print portal needs the session bus (zbus, Linux only); its pure helpers are tested everywhere.
#[cfg(any(target_os = "linux", test))]
mod print_portal;
mod services;
// macOS gets one instance from LaunchServices (open-documents Apple events) and uses only the lock.
mod single_instance;
mod startup_report;
// Tablet support (macOS AppKit monitor, Linux X11/Wayland, Windows barrel button).
mod tablet;
mod ui_state;
mod window_frame;
// macOS never restarts this way (`quit` ends the process), so some of it goes unused there.
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod window_loss;

use photocraft_engine::Session;
use photocraft_engine::presets::PresetsExt;
#[cfg(target_os = "linux")]
use photocraft_engine::print_cmds::PrintExt;
use photocraft_ui_egui::PhotocraftApp;
use photocraft_ui_egui::Prefix;
use photocraft_ui_egui::window_policy::{self, Backend, Frame, TitleBarPref};

use photocraft_ui_egui::os_window;

/// The smallest the main window may be, in points.
const MIN_WINDOW_SIZE: [f32; 2] = [760.0, 480.0];

/// Which title bar Preferences › Interface › System Title Bar asks for (#1271, #1316), from the
/// preferences read before the window opens (`services::saved_prefs`). The frame decision
/// (`window_policy::decide_for`) turns it into the frame the platform allows.
fn title_bar_pref(prefs: &photocraft_engine::prefs::Preferences) -> TitleBarPref {
    if prefs.interface.system_title_bar { TitleBarPref::System } else { TitleBarPref::Integrated }
}

/// The automation roots: `--automation-read-root` / `--automation-write-root` (or their
/// variables) win; a direction without one takes Preferences › AI Integrations' folder, and with
/// that empty too the channel's default agent folder: stable uses
/// `Documents/ArtCraft/Agents/PhotoCraft`; Nightly uses its private profile's `AgentFiles`.
/// It is created only when first used (`AgentSettings::folders_with`). A flag's
/// or variable's root that can't be opened is an error ([`control_setup`] decides whether it stops the launch). A preference's root that
/// can't be opened, or isn't an absolute path (it would depend on the folder the app was started
/// from), is left out, so that direction fails closed, and the warning says why: a folder moved
/// since it was chosen must not stop the app from starting. Each folder is opened once, so one
/// that goes away during the launch can't turn into an error, and the same folder for reading
/// and writing shares one capability, as it does when given by flags.
fn automation_workspace(
    flags: &photocraft_automation::args::AutomationArgs,
    prefs: &craft::automation::agents::AgentSettings,
) -> Result<(photocraft_automation::workspace::AuthorizedWorkspace, Option<String>), photocraft_automation::AutomationError> {
    automation_workspace_for_profile(flags, prefs, launch_profile::current(), || craft::control::agents::default_folder(AGENT_APP_NAME))
}

fn automation_workspace_for_profile(
    flags: &photocraft_automation::args::AutomationArgs,
    prefs: &craft::automation::agents::AgentSettings,
    profile: &launch_profile::Profile,
    stable_default: impl FnOnce() -> Option<std::path::PathBuf>,
) -> Result<(photocraft_automation::workspace::AuthorizedWorkspace, Option<String>), photocraft_automation::AutomationError> {
    let default = match profile.root() {
        Some(root) => Some(profile_root::agent_directory(root).map_err(photocraft_automation::AutomationError::BadRequest)?),
        None => stable_default(),
    };
    automation_workspace_in(flags, prefs, default.as_deref())
}

/// The app's name in its default agent folder, `Documents/ArtCraft/Agents/PhotoCraft`.
const AGENT_APP_NAME: &str = "PhotoCraft";

/// The default agent folder of this launch's profile, as [`automation_workspace`] uses it; `None`
/// when it can't be had.
fn agent_default_folder() -> Option<std::path::PathBuf> {
    match launch_profile::current().root() {
        Some(root) => profile_root::agent_directory(root).ok(),
        None => craft::control::agents::default_folder(AGENT_APP_NAME),
    }
}

/// [`automation_workspace`] with `default` as the default agent folder (tests use a temporary one).
fn automation_workspace_in(
    flags: &photocraft_automation::args::AutomationArgs,
    prefs: &craft::automation::agents::AgentSettings,
    default: Option<&std::path::Path>,
) -> Result<(photocraft_automation::workspace::AuthorizedWorkspace, Option<String>), photocraft_automation::AutomationError> {
    let mut workspace = flags.workspace()?;
    let mut warnings = Vec::new();
    let (read_given, write_given) = (!flags.automation_read_root.is_empty(), flags.automation_write_root.is_some());
    // The default folder is created only when a direction no flag names has no folder of the
    // person's own; otherwise it would be made and never used.
    let needs_default = (!read_given && prefs.read_folder().is_none()) || (!write_given && prefs.write_folder().is_none());
    let folders = prefs.folders_with(default.filter(|_| needs_default));
    for read in [true, false] {
        let given = if read { read_given } else { write_given };
        let Some(root) = (if read { folders.read.clone() } else { folders.write.clone() }).filter(|_| !given) else {
            continue;
        };
        let own = if read { prefs.read_folder() } else { prefs.write_folder() }.is_some();
        let opened = if !root.is_absolute() {
            Err(photocraft_automation::AutomationError::BadRequest(format!("`{}` is not an absolute path", root.display())))
        } else if read {
            workspace.with_read_root(&root)
        } else {
            workspace.with_write_root(&root)
        };
        match opened {
            Ok(w) => workspace = w,
            Err(e) if own => {
                let which = if read { "Automation Read Folder" } else { "Automation Write Folder" };
                warnings.push(format!("Preferences › AI Integrations › {which} is not used: {e}"));
            }
            Err(e) => warnings.push(format!("The default agent folder {} is not used: {e}", root.display())),
        }
    }
    Ok((workspace, (!warnings.is_empty()).then(|| warnings.join("\n"))))
}

/// The control port this launch listens on, and the warning to print when a request was refused.
/// Only `--control` (or `PHOTOCRAFT_CONTROL_PORT`) opens one at launch: the agent link starts and
/// stops its own while the app runs (`craft::automation::agents::AgentLink`). Allow Agent Control
/// off refuses the flag too, and says so rather than ignoring it silently.
fn control_port_for(cli: Option<u16>, prefs: &photocraft_engine::prefs::Integrations) -> (Option<u16>, Option<String>) {
    if !prefs.agents.allow_agent_control {
        let warning = cli.map(|p| {
            format!(
                "photocraft: Preferences › AI Integrations › Allow Agent Control is off: not listening on port {p}
"
            )
        });
        return (None, warning);
    }
    (cli, None)
}

/// The main window: 1440 × 900 (shrunk to fit the monitor, and maximized on the first frame
/// when it still doesn't fit, `embed::before_ui`), centred on the main monitor. Without
/// `centered`, Windows cascades each new window from the top-left corner, so it opened at a
/// different offset every launch (#419). A later launch restores the saved position instead
/// (`main` turns `centered` off, #4826). Wayland compositors place windows themselves.
fn native_options(frame: &Frame) -> eframe::NativeOptions {
    let viewport = egui::ViewportBuilder::default().with_icon(app_icon::viewport_icon(std::env::current_exe().ok().as_deref()));
    let viewport = viewport
        .with_app_id(os_window::app_id())
        .with_title(os_window::name_for(os_window::identity()))
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size(MIN_WINDOW_SIZE)
        .with_drag_and_drop(true);
    eframe::NativeOptions {
        viewport: window_policy::apply(viewport, frame),
        centered: true,
        // PhotoCraft owns its fallback fonts (`cjk_fonts`, craft-fonts): eframe's system-font
        // provider would compete with it and make glyph choice machine-dependent (#8512).
        system_font_fallback: false,
        // eframe saves native window geometry and egui panel/window sizes on exit.
        // Keep that state beside preferences, including config overrides and portable mode.
        persistence_path: services::config_dir().map(|dir| dir.join("ui.ron")),
        window_builder: Some(Box::new(restored_window)),
        ..Default::default()
    }
}

/// The window eframe restores from `ui.ron`, corrected before it is created: at least the
/// minimum size, and not full screen. On Windows and macOS eframe still makes a window saved full
/// screen full screen after creating it, so `ui_state` keeps full screen out of `ui.ron` too
/// (#19901). PhotoCraft always starts in Standard Screen Mode, but
/// eframe also saves and restores full screen, and a window closed in a full-screen mode is
/// saved full screen and maximized at once: the overlap the window's screen-mode sequence
/// (`AppShell`'s `ScreenModeFollow`) keeps apart at run time. [OBSERVED 2026-10-12, Windows 11] Restored that way, View › Screen Mode ›
/// Full Screen did nothing until `F` had cycled through Standard.
fn restored_window(builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
    at_least_min_size(builder).with_fullscreen(false)
}

/// Grow a restored window that is smaller than the minimum size, keeping its centre. On
/// Windows, eframe saves a minimized window's size (160 pt wide, 64 pt tall once eframe has
/// clamped it), and the minimum size isn't applied to a restored one: PhotoCraft then reopened
/// as a 160 × 64 strip on every launch.
fn at_least_min_size(mut builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
    let (Some(size), Some(min)) = (builder.inner_size, builder.min_inner_size) else { return builder };
    let grown = size.max(min);
    if grown != size {
        builder.position = builder.position.map(|pos| pos - (grown - size) / 2.0);
        builder.inner_size = Some(grown);
    }
    builder
}

/// Attach the log file under the settings directory. Called after the arguments are parsed, so
/// `--version` and usage errors leave no file behind. Records logged until now are written first.
fn attach_log_file(logger: Option<&'static logging::AppLogger>) {
    if let (Some(logger), Some(dir)) = (logger, services::config_dir()) {
        match logger.attach_dir(&dir.join("logs")) {
            Ok(path) => log::info!("PhotoCraft {}, log file {}", photocraft_engine::build_info::long_version(), path.display()),
            // Standard error only by now (`attach_dir` gave up on the file); unlike `eprintln!`, never panics.
            Err(e) => log::warn!("no log file: {e}"),
        }
    }
}

/// Configure the user plug-ins folder next to the other settings and reload persisted WebAssembly
/// plug-ins installed in previous sessions (`Filter › Plug-ins › Install Plug-in…`, #24159).
fn init_user_plugins() {
    if let Some(dir) = services::config_dir() {
        photocraft_engine::plugin_cmds::set_user_dir(Some(dir.join("Plugins")));
        let report = photocraft_engine::plugin_cmds::load_user_dir();
        for (file, error) in &report.failed {
            log::warn!("couldn't reload plug-in {file}: {error}");
        }
    }
}

/// One PhotoCraft per user (#3708). Only with the per-user settings folder (a portable copy's may
/// be shared between users), and not for automation, `--new-instance` or per-process options.
/// `Break` when the files were handed to the running PhotoCraft and this launch is done.
#[cfg(not(target_os = "macos"))]
fn claim_single_instance(
    files: &[String],
    new_instance: bool,
    control: bool,
    unreadable_paths: bool,
    mut launch_options: Vec<launch_args::PerProcess>,
) -> std::ops::ControlFlow<(), Option<single_instance::Primary>> {
    use std::ops::ControlFlow::{Break, Continue};
    let nightly = launch_profile::current().is_nightly();
    let new_instance_env = if nightly { None } else { std::env::var("PHOTOCRAFT_NEW_INSTANCE").ok() };
    // A variable documented as the equivalent of a per-launch flag counts as that flag: a
    // launch that sets only `PHOTOCRAFT_PRESENT_MODE` (say) has per-process options too, so it
    // keeps its own process instead of handing its files over and being ignored.
    launch_options.extend_from_slice(&single_instance::env_launch_options());
    // The CPU-compatibility relaunch's `--safe-gpu` is not a person's: it takes part.
    let launch_options = single_instance::without_relaunch_safe_gpu(launch_options, std::env::var_os("PHOTOCRAFT_GPU_STARTUP_FAILURE").as_deref());
    let context = single_instance::LaunchContext {
        per_user_settings: launch_profile::current().is_nightly() || app_dirs::current().mode == app_dirs::Mode::Platform,
        new_instance_flag: new_instance && !nightly,
        new_instance_env: new_instance_env.as_deref(),
        control: control && !nightly,
        unreadable_paths,
        launch_options: if nightly { &[] } else { &launch_options },
    };
    match (single_instance::skip_reason(&context), services::config_dir()) {
        (Some(reason), _) => {
            log::info!("running as a separate PhotoCraft: {reason}");
            Continue(None)
        }
        (None, None) => Continue(None),
        (None, Some(dir)) => {
            let paths: Vec<String> = files.iter().map(|f| single_instance::absolute(f)).collect();
            match single_instance::claim(&dir, &paths) {
                single_instance::Launch::Forwarded => {
                    log::info!("handed {} file(s) to the running PhotoCraft", paths.len());
                    Break(())
                }
                single_instance::Launch::Primary(primary) => Continue(Some(primary)),
                single_instance::Launch::Unconfirmed(reason) => {
                    log::warn!("file-open handoff unconfirmed: {reason}");
                    let message = photocraft_ui_egui::i18n::t(
                        "PhotoCraft could not confirm that the running window received the files. Check its tabs before opening them again.",
                    );
                    use std::io::Write as _;
                    let _ = writeln!(std::io::stderr(), "{message}");
                    #[cfg(any(windows, target_os = "linux"))]
                    if startup_report::needs_dialog(control) {
                        let _ = rfd::MessageDialog::new()
                            .set_title("PhotoCraft")
                            .set_description(message)
                            .set_level(rfd::MessageLevel::Warning)
                            .set_buttons(rfd::MessageButtons::Ok)
                            .show();
                    }
                    std::process::exit(1);
                }
                single_instance::Launch::Standalone(reason) => {
                    log::warn!("starting a separate PhotoCraft: {reason}");
                    Continue(None)
                }
            }
        }
    }
}

/// The notice for Linux display server = X11 when there is no X server to open on (#17998): its
/// title and lines, translated, with `flatpak_override` (the command that gives a Flatpak X11) when
/// this is a Flatpak.
#[cfg(any(target_os = "linux", test))]
fn x11_unavailable_notice(flatpak_override: Option<&str>) -> (&'static str, Vec<String>) {
    use photocraft_ui_egui::i18n;
    let why = i18n::t(
        "Preferences › Performance › Linux display server is set to X11, but this session has no X server (DISPLAY is not set), so PhotoCraft opened on Wayland.",
    );
    let fix = match flatpak_override {
        Some(command) => i18n::fmt(
            i18n::t("A Flatpak gets an X server only without its Wayland socket. To open PhotoCraft on X11 from the next launch on, run: `{command}`"),
            &[("command", command)],
        ),
        None => i18n::t("Install or enable Xwayland, or set the preference back to Auto.").to_owned(),
    };
    (i18n::t("X11 isn't available"), vec![why.to_owned(), fix])
}

/// The display server to open the window on: the session's own (native Wayland with a pen too,
/// see `tablet.rs`), or Xwayland by preference. Exits with the package to install when its
/// libraries are missing. The second value is set when Linux display server = X11 couldn't take
/// effect for want of an X server (#17998): the Flatpak command that fixes it, if this is a Flatpak.
#[cfg(target_os = "linux")]
fn linux_display_session(display_server: photocraft_engine::prefs::LinuxDisplayServer) -> (linux_libs::DisplaySession, Option<Option<String>>) {
    let session = linux_libs::session_from_env(|name| std::env::var(name).ok());
    // Preferences › Performance › Linux display server = X11: Xwayland on a Wayland session too,
    // where native file drops work (winit 0.30 has none on Wayland, #386). Only when Xwayland can
    // run the window ($DISPLAY set, X11 libraries installed); otherwise the session's own.
    let choice = linux_libs::x11_choice(
        display_server == photocraft_engine::prefs::LinuxDisplayServer::X11,
        session,
        |name| std::env::var(name).ok(),
        || linux_libs::available(linux_libs::DisplaySession::X11),
    );
    let (session, no_x_server) = match choice {
        linux_libs::X11Choice::Xwayland => {
            eprintln!("photocraft: opening the window through Xwayland (Preferences › Performance › Linux display server)");
            (linux_libs::DisplaySession::X11, None)
        }
        linux_libs::X11Choice::NoXServer { flatpak_override } => {
            let hint = flatpak_override.as_deref().map(|command| format!("; to use X11 in this Flatpak, run `{command}`")).unwrap_or_default();
            log::warn!("Preferences › Performance › Linux display server is X11, but DISPLAY is not set: opening on Wayland{hint}");
            (session, Some(flatpak_override))
        }
        linux_libs::X11Choice::Session => (session, None),
    };
    // winit and wgpu dlopen the windowing and GPU libraries, and some of those crates panic when
    // one is missing (issue #201). Name the package to install and exit instead.
    if let Err(message) = linux_libs::preflight(session) {
        eprint!("{message}");
        std::process::exit(1);
    }
    (session, no_x_server)
}

/// The control server: its listener, token and workspace.
type Control = (std::net::TcpListener, String, photocraft_automation::workspace::AuthorizedWorkspace);

/// What [`control_setup`] set up: the control server when it is on, and a notice for the window
/// (a preference's automation folder that wasn't used, or a server that couldn't start).
struct ControlSetup {
    control: Option<Control>,
    warning: Option<ControlNotice>,
    /// Only variables asked for the server and it couldn't start. Unlike a launch nobody asked a
    /// server of, the window then opens no agent link either: Let Agents Connect, or a port saved
    /// in the preferences, would start a server under other credentials and folders on the port
    /// the failed request named.
    env_failed: bool,
}

/// A notice for the window about the control server: a Dock launch has no console.
struct ControlNotice {
    title: &'static str,
    lines: Vec<String>,
    /// The server is off: the notice stays until it is dismissed.
    failed: bool,
    /// `{name}` values for the lines, filled in once the window has set the language.
    args: Vec<(String, String)>,
}

/// Why the control server can't start.
struct ControlError {
    reason: String,
    /// The token file that was refused. Without it, the next start creates a new one.
    refused_token: Option<std::path::PathBuf>,
}

impl From<String> for ControlError {
    fn from(reason: String) -> Self {
        Self { reason, refused_token: None }
    }
}

/// The `--control` server's port, token and workspace, when it is on. A server that can't start
/// exits 2 when a flag asked for it, so a script sees the failure; when only variables did
/// (`from_env`), the app opens without it and a notice says why (#35237). Preferences › AI
/// Integrations (`prefs`, read before the window opens) decide whether agents may drive this
/// launch, and its folders stand in for automation roots no flag names. The server the agents switch starts is the agent link's, not this.
fn control_setup(
    prefs: &photocraft_engine::prefs::Integrations,
    cli_port: Option<u16>,
    from_env: bool,
    auth: photocraft_automation::args::ControlArgs,
    automation: &photocraft_automation::args::AutomationArgs,
) -> ControlSetup {
    control_setup_in(services::config_dir(), prefs, cli_port, from_env, auth, automation)
}

/// [`control_setup`] with the settings folder and Preferences › AI Integrations given.
fn control_setup_in(
    settings: Option<std::path::PathBuf>,
    prefs: &photocraft_engine::prefs::Integrations,
    cli_port: Option<u16>,
    from_env: bool,
    auth: photocraft_automation::args::ControlArgs,
    automation: &photocraft_automation::args::AutomationArgs,
) -> ControlSetup {
    let (port, warning) = control_port_for(cli_port, prefs);
    if let Some(warning) = &warning {
        eprint!("{warning}");
    }
    // A file a crashed (or, on macOS, quit) launch left behind names a port nothing serves. Before
    // binding, so this launch's own listener doesn't keep it.
    if let Some(dir) = &settings {
        craft::automation::agents::remove_stale_connection(dir);
    }
    let Some(port) = port else {
        return ControlSetup { control: None, warning: None, env_failed: false };
    };
    match open_control(port, auth, automation, &prefs.agents) {
        Ok(setup) => setup,
        Err(error) => {
            // The log file too: a launcher discards standard error (#35237).
            log::error!("{}", error.reason);
            if !from_env {
                eprintln!("photocraft: {}", error.reason);
                std::process::exit(2);
            }
            ControlSetup { control: None, warning: Some(control_not_started_notice(&error)), env_failed: true }
        }
    }
}

/// The notice for a control server that only variables asked for and that couldn't start.
fn control_not_started_notice(error: &ControlError) -> ControlNotice {
    use photocraft_ui_egui::i18n;
    let why = i18n::t(
        "The environment variable PHOTOCRAFT_CONTROL_PORT asks PhotoCraft to let add-ons and scripts connect. That could not be set up, so they can't connect through it:",
    );
    let mut lines = vec![why.to_owned(), error.reason.clone()];
    let mut args = Vec::new();
    if let Some(file) = &error.refused_token {
        lines.push(i18n::t("If you still use the add-on, delete the file {file}. PhotoCraft creates a new one at the next start.").to_owned());
        args.push(("file".to_owned(), file.display().to_string()));
    }
    let remove =
        i18n::t("If you no longer use the add-on, remove the environment variables whose names start with PHOTOCRAFT_CONTROL_ or PHOTOCRAFT_AUTOMATION_.");
    lines.push(remove.to_owned());
    // The window's own agent connection is off too (`own_agent_link`). Translated when shown.
    lines.push(photocraft_ui_egui::CONTROL_SERVER_FAILED.to_owned());
    ControlNotice { title: i18n::t("Add-ons can't connect"), lines, failed: true, args }
}

/// The control server on `port`: its listener, token and workspace, or why it can't start.
fn open_control(
    port: u16,
    auth: photocraft_automation::args::ControlArgs,
    automation: &photocraft_automation::args::AutomationArgs,
    agents: &craft::automation::agents::AgentSettings,
) -> Result<ControlSetup, ControlError> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).map_err(|error| format!("control server failed to bind 127.0.0.1:{port}: {error}"))?;
    let (supplied, token_file) = (auth.control_token, auth.control_token_file);
    let token = photocraft_automation::security::server_token(supplied.as_deref(), token_file.as_deref()).map_err(|e| ControlError {
        reason: format!("cannot configure control authentication: {e}"),
        refused_token: token_file.clone().filter(|file| file.is_file()),
    })?;
    if let Some(path) = &token_file {
        eprintln!("photocraft: control token file: {}", path.display());
    } else if supplied.is_none() {
        eprintln!("photocraft: control token: {token}");
    } else {
        eprintln!("photocraft: using supplied control token");
    }
    let (workspace, warning) = automation_workspace(automation, agents).map_err(|error| format!("cannot configure automation workspace: {error}"))?;
    if let Some(warning) = &warning {
        eprintln!("photocraft: {warning}");
        log::warn!("{warning}");
    }
    let warning =
        warning.map(|w| ControlNotice { title: "Automation folder not used", lines: w.lines().map(str::to_owned).collect(), failed: false, args: Vec::new() });
    Ok(ControlSetup { control: Some((listener, token, workspace)), warning, env_failed: false })
}

/// The agent link of a window with no launch server: the agents switch and Preferences › AI
/// Integrations start and stop its own server. None after a server that only variables asked for
/// couldn't start (`env_failed`): a server that came up on the same port meanwhile would run under
/// other credentials and folders. The window then keeps why, for the Agents page and Window › Agent.
fn own_agent_link(app: &mut PhotocraftApp, env_failed: bool) -> Option<craft::automation::agents::AgentLink> {
    if env_failed {
        app.services.agent_link_problem = Some(photocraft_ui_egui::CONTROL_SERVER_FAILED);
        return None;
    }
    app.services.agent_automation = Some(Box::new(services::agent_automation));
    Some(craft::automation::agents::AgentLink::new(services::config_dir(), photocraft_engine::build_info::long_version()))
}

/// Record this start's backend in the GPU startup marker, if the marker is locked.
fn write_start_marker(sentinel: &gpu_startup::SharedSentinel, plan: &gpu_startup::Plan) {
    if let Some(s) = sentinel.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_mut() {
        let backend = match &plan.env {
            Some(v) => format!("env:{v}"),
            None => plan.backend.name().to_string(),
        };
        let marker = gpu_startup::Marker { backend, version: photocraft_engine::build_info::long_version().to_string(), ..Default::default() };
        if let Err(e) = s.write(marker) {
            log::warn!("GPU startup marker: {e}");
        }
    }
}

/// Counts every heap byte the process allocates, whoever allocates it, for the memory budget
/// (`photocraft_raster::memory::set_heap_counter`): buffers outside the tile store then push
/// image tiles to the scratch disk as they are allocated, not two seconds later. No limit is set
/// here; the budget decides.
///
/// It wraps the allocator each platform already uses. On Windows that is mimalloc instead of the
/// system heap: the UI builds and frees many small values every frame, and the system heap's alloc
/// and free took about 14 % of the UI thread (#15493). Linux keeps glibc, which `malloc_tuning`
/// tunes to give closed documents' memory back (#8743); macOS keeps its system allocator.
#[cfg(all(not(target_arch = "wasm32"), windows))]
#[global_allocator]
static ALLOCATOR: cap::Cap<mimalloc::MiMalloc> = cap::Cap::new(mimalloc::MiMalloc, usize::MAX);

#[cfg(all(not(target_arch = "wasm32"), not(windows)))]
#[global_allocator]
static ALLOCATOR: cap::Cap<std::alloc::System> = cap::Cap::new(std::alloc::System, usize::MAX);

fn initialize_nightly_process_identity() -> Result<(), process_identity::IdentityError> {
    process_identity::initialize(build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1, os_window::id_for(os_window::LaunchIdentity::NightlyV1))
}

/// Whether a refusal may also open a native message box. Standard error always carries the reason;
/// this only adds a box where one renders without the app's event loop. Never on macOS: rfd's alert
/// there needs the AppKit run loop this start has not reached, so a refused nightly launch hangs in
/// an invisible modal instead of exiting (GridCraft Mac smoke, 2026-11-26). PhotoCraft's own Mac
/// smoke passed, so this is preventive here.
fn refusal_dialog(flavor: build_flavor::BuildFlavor, desktop_session: bool, macos: bool) -> bool {
    build_flavor::needs_native_error(flavor, desktop_session) && !macos
}

fn report_launch_profile_error(error: &str) {
    eprintln!("PhotoCraft launch profile: {error}");
    let desktop_session = cfg!(windows)
        || cfg!(target_os = "macos")
        || (cfg!(target_os = "linux") && ["DISPLAY", "WAYLAND_DISPLAY"].into_iter().any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty())));
    if refusal_dialog(build_flavor::COMPILED, desktop_session, cfg!(target_os = "macos")) {
        if let Err(error) = initialize_nightly_process_identity() {
            eprintln!("PhotoCraft launch profile: {error}");
            return;
        }
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        let _ = rfd::MessageDialog::new()
            .set_title("PhotoCraft Nightly")
            .set_description(error)
            .set_level(rfd::MessageLevel::Error)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

/// Select the immutable launch profile before any startup service or side effect.
fn prepare_launch() -> Option<Vec<std::ffi::OsString>> {
    // The trusted Launcher protocol and direct nightly self-isolation are decided before
    // logger/crash/update/font/prefs access.
    let argv: Vec<_> = std::env::args_os().skip(1).collect();
    if build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1 && build_flavor::version_query(&argv) {
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), "PhotoCraft {}", build_flavor::version(build_flavor::COMPILED, env!("PHOTOCRAFT_BUILT_VERSION")));
        return None;
    }
    let spec = launch_profile::profile_spec();
    let options = launch_profile::startup_options();
    let early = craft_nightly::prepare_launch(build_flavor::COMPILED, &spec, argv, &options).unwrap_or_else(|error| {
        report_launch_profile_error(&error.to_string());
        std::process::exit(2)
    });
    // Plain `--version`, or the Launcher's `--launch-profile nightly-v1 --profile-root <dir>
    // --version`: answered before process identity, IPC or any window.
    if build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1 && early.is_version_query() {
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), "PhotoCraft {}", build_flavor::version(build_flavor::COMPILED, env!("PHOTOCRAFT_BUILT_VERSION")));
        return None;
    }
    if let Err(error) = initialize_nightly_process_identity() {
        report_launch_profile_error(&error.to_string());
        std::process::exit(2);
    }
    let identity = if early.profile.is_nightly() { os_window::LaunchIdentity::NightlyV1 } else { os_window::LaunchIdentity::Stable };
    if let Err(error) = os_window::select_identity(identity) {
        report_launch_profile_error(&error);
        std::process::exit(2);
    }

    Some(launch_profile::app_args(early))
}

fn main() -> eframe::Result {
    #[cfg(not(target_arch = "wasm32"))]
    photocraft_raster::memory::set_heap_counter(|| ALLOCATOR.allocated() as u64);
    let Some(arguments) = prepare_launch() else { return Ok(()) };

    // Before anything starts a thread: may re-execute this process with glibc tuned to return
    // the memory of closed documents (#8743).
    photocraft_engine::malloc_tuning::apply();
    // The git commit of a dev build's checkout, for `--version` and About (build.rs, #5247).
    photocraft_engine::build_info::set_checkout(option_env!("PHOTOCRAFT_CHECKOUT_SHA"));
    // Then, so the panic hook and every start-up warning are recorded (`logging`).
    let logger = logging::install();
    crash_guard::install_hook();
    #[cfg(not(target_arch = "wasm32"))]
    if !launch_profile::current().is_nightly()
        && let Some(done) = craft_update::self_update::finish(&photocraft_ui_egui::UPDATE_APP, &std::env::args_os().skip(1).collect::<Vec<_>>())
    {
        if let Err(e) = done {
            eprintln!("PhotoCraft update helper failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    // The system font scan can take seconds (minutes on some Macs): run it off the UI thread.
    photocraft_ui_egui::type_tool::warm_fonts();
    // `--help` and `--version` print to standard output and exit 0. A usage error (an unknown
    // option, a missing or bad value, a bad PHOTOCRAFT_CONTROL_PORT for Stable: issues #701, #6429, #6431)
    // names the argument on standard error and exits 2, so a launcher sees the failure. Neither
    // panics when the stream is closed or a pipe (`photocraft --help | head -1`).
    let launch = launch_args::parse(launch_args::command_for_profile(launch_profile::current().is_nightly()), arguments).unwrap_or_else(|e| e.exit());
    let launch_args::FileNames { openable: files, unreadable: unreadable_paths } = launch.file_names();
    let launch_args::LaunchArgs {
        files: _,
        safe_gpu,
        reset_preferences,
        in_window_menus,
        new_instance,
        present_mode,
        frame_latency,
        stroke_trace,
        control: control_port,
        auth,
        automation,
        mut launch_options,
        control_from_env,
    } = launch;

    // Imported ICC profiles (Edit › Color Settings › Load…, `edit.importProfile`) live next to
    // the other settings and stay available as working spaces, proofs and printer profiles.
    if let Some(dir) = services::config_dir() {
        photocraft_engine::installed_profiles::set_user_dir(Some(dir.join("Profiles")));
    }

    attach_log_file(logger);
    let reset_request = std::sync::Arc::new(reset_preferences::Request::watch(
        reset_preferences,
        control_port.is_some() && !control_from_env,
        control_port.is_some() && control_from_env,
    ));

    // The saved preferences the launch needs before the window opens, read once without opening
    // the settings store (the app opens it later).
    let saved = services::saved_prefs();
    let prefs = &saved.prefs;
    // An adapter named in the environment is chosen at startup, which a forwarded launch never reaches.
    let rendering_mode = gpu_startup::rendering_prefs(&prefs.performance).1;
    if gpu_startup::adapter_override_is_process_specific(std::env::var("PHOTOCRAFT_GPU_ADAPTER").ok().as_deref(), rendering_mode, gpu_startup::ADAPTER_CHOICE) {
        launch_options.push(launch_args::PerProcess::GpuAdapterEnv);
    }
    // A new process can only take over after a lost window device if it would start the same way
    // (`window_loss`): no per-process options, no control port (CLI or Preferences), no separate
    // instance, and no unreadable paths.
    #[cfg(not(target_os = "macos"))]
    let effective_control =
        control_port.is_some() || (!launch_profile::current().is_nightly() && control_port_for(control_port, &prefs.integrations).0.is_some());
    #[cfg(not(target_os = "macos"))]
    let plain_launch = window_loss::plain_launch(
        &launch_options,
        &single_instance::env_launch_options(),
        effective_control,
        new_instance,
        std::env::var("PHOTOCRAFT_NEW_INSTANCE").ok().as_deref(),
        !unreadable_paths.is_empty(),
    );
    // One PhotoCraft per user (#3708): files opened from Explorer or a file manager while it runs
    // become tabs in its window. Lives until the event loop returns, then `shutdown` lets the next
    // launch become the primary.
    #[cfg(not(target_os = "macos"))]
    let single_instance = match claim_single_instance(&files, new_instance, control_port.is_some(), !unreadable_paths.is_empty(), launch_options) {
        std::ops::ControlFlow::Break(()) => {
            if reset_request.by_flag() {
                reset_preferences::tell_already_running(&prefs.interface.language);
            }
            return Ok(());
        }
        std::ops::ControlFlow::Continue(primary) => primary,
    };
    #[cfg(not(target_os = "macos"))]
    let single_instance = &single_instance;
    #[cfg(target_os = "macos")]
    let single_instance = &None::<single_instance::Primary>;
    #[cfg(target_os = "macos")]
    let _ = (new_instance, &launch_options);
    if reset_request.wanted_early() {
        reset_preferences::ask_and_restart(&prefs.interface.language, single_instance.as_ref(), Vec::new(), &Vec::new);
        return Ok(());
    }
    // LaunchServices keeps macOS to one PhotoCraft, except for the program run directly, as with
    // `--reset-preferences`: that one finds this lock taken.
    #[cfg(target_os = "macos")]
    let instance_lock = services::config_dir().and_then(|dir| single_instance::lock_alone(&dir).ok());

    // Bind and authenticate the authorized control listener before display/GPU initialization.
    // Here, ahead of the plugins and the settings-store thread: a launch that only variables asked
    // a server for may still end in the reset question below, which nothing may be reading the
    // settings file for.
    let ControlSetup { control, warning: control_warning, env_failed } = if launch_profile::current().is_nightly() {
        // No inherited stable token file/Launcher agent switch is consulted by this first protocol.
        ControlSetup { control: None, warning: None, env_failed: false }
    } else {
        control_setup(&prefs.integrations, control_port, control_from_env, auth, &automation)
    };
    // The keys held meanwhile belong to a person's launch: a server that variables asked for and
    // that runs is a script's, which nobody could answer for.
    reset_request.control_started(control.is_some());
    if reset_request.wanted_early() {
        reset_preferences::ask_and_restart(&prefs.interface.language, single_instance.as_ref(), Vec::new(), &Vec::new);
        return Ok(());
    }
    // Leftover variables whose server is off don't make this launch a script's.
    let automated = control_port.is_some() && (control.is_some() || !control_from_env);

    init_user_plugins();

    // The primary's one-time work that doesn't need the window runs while the window and the
    // graphics device are created (#20818): opening the settings store (a second read of the
    // file), the brush tips, interface fonts and catalogs. The window's callback takes the store.
    let settings = match std::thread::Builder::new().name("settings-store".into()).spawn(services::settings_store) {
        Ok(handle) => Some(handle),
        Err(e) => {
            log::warn!("could not start the settings-store thread: {e}");
            None
        }
    };
    // Shared with the window's callback, which takes it; what is left when the window never got
    // that far is joined before a reset.
    let settings = std::sync::Arc::new(std::sync::Mutex::new(settings));
    let settings_in_callback = settings.clone();
    photocraft_ui_egui::warm::startup(&prefs.interface.language);

    #[cfg(target_os = "linux")]
    let native_session = linux_libs::session_from_env(|name| std::env::var(name).ok());
    #[cfg(target_os = "linux")]
    let (session, x11_unavailable) = linux_display_session(prefs.performance.linux_display_server);

    // Finder / Dock / Open With deliver files as Apple events, not arguments; catch the one that
    // launched us as well as later ones. Lives until the event loop returns.
    #[cfg(target_os = "macos")]
    let apple_events = apple_events::AppleEvents::install();
    #[cfg(target_os = "macos")]
    let apple_events = &apple_events;

    // Read the displays' ICC profiles while the window opens (colour-managed canvas; `None`
    // where the platform has no reader).
    #[cfg(target_os = "linux")]
    let monitor = monitor_profile::detect_async_for_session(native_session);
    #[cfg(not(target_os = "linux"))]
    let monitor = monitor_profile::detect_async();
    // Brush presets load in the background; the app attaches them when they arrive.
    let presets = services::presets_dir().map(photocraft_engine::preset_store::open_dir_async);
    // Who draws the window frame, decided once: the viewport below and the runtime's root frame both follow it.
    // `PHOTOCRAFT_TITLEBAR`, `PHOTOCRAFT_CAPTION_STYLE` and `PHOTOCRAFT_CAPTION_LAYOUT` are read by the decision.
    let decision = window_policy::decide_for(Prefix::new("PHOTOCRAFT"), Backend::from_env(), title_bar_pref(prefs));
    let integrated_frame = matches!(decision.frame, Frame::Integrated(_));
    let mut options = native_options(&decision.frame);
    // winit picks Wayland whenever `WAYLAND_DISPLAY` is set; open on X11 when that was chosen.
    #[cfg(target_os = "linux")]
    if session == linux_libs::DisplaySession::X11 {
        use winit::platform::x11::EventLoopBuilderExtX11 as _;
        options.event_loop_builder = Some(Box::new(|builder| {
            builder.with_x11();
        }));
    }
    // eframe restores the saved window layout before our code runs; drop values that would crash it.
    ui_state::sanitize(options.persistence_path.as_deref());
    // Centre only the first window: eframe centres after restoring the saved position, so a
    // window closed on another monitor reopened in the middle of the main one (#4826).
    options.centered = !ui_state::has_saved_position(options.persistence_path.as_deref());
    // Crash-safe GPU startup (#4): pick the backend (a marker left by a start that died in the
    // driver moves to a safer one), and lock this start's marker until the first frames render.
    let t_sentinel = std::time::Instant::now();
    let os = gpu_startup::Os::current();
    let (pref, mode) = gpu_startup::rendering_prefs(&prefs.performance);
    let (previous, sentinel) = match services::config_dir() {
        Some(dir) => gpu_startup::Sentinel::begin(&dir),
        None => (gpu_startup::Previous::Clean, None),
    };
    let env_backend = std::env::var("WGPU_BACKEND").ok();
    let plan = gpu_startup::plan_with_mode(pref, mode, previous.crashed(), env_backend.as_deref(), safe_gpu, os);
    if let Some(m) = previous.crashed() {
        log::warn!("the previous start didn't finish (GPU backend {}, adapter {:?}); {}", m.backend, m.adapter, plan.reason.as_deref().unwrap_or(""));
    }
    let sentinel: gpu_startup::SharedSentinel = std::sync::Arc::new(std::sync::Mutex::new(sentinel));
    // Logout, `kill` or Ctrl+C before the first frames is not a driver crash (#12401).
    #[cfg(target_os = "linux")]
    gpu_startup::release_on_termination(sentinel.clone(), previous.crashed().cloned());
    write_start_marker(&sentinel, &plan);
    let gpu_note: std::sync::Arc<std::sync::Mutex<Option<String>>> = Default::default();
    // The adapter's real texture limits (egui asks for 8192 px), so big documents stay on the GPU.
    let wanted_adapter = gpu_startup::wanted_adapter(std::env::var("PHOTOCRAFT_GPU_ADAPTER").ok().as_deref(), &gpu_startup::gpu_adapter(&prefs.performance));
    gpu_startup::configure(&mut options.wgpu_options.wgpu_setup, &plan, os, wanted_adapter, sentinel.clone(), gpu_note.clone());
    // Preferences › Performance › Low-Latency Drawing (#1343): without vsync a stroke shows about
    // 50 ms sooner; wgpu picks Immediate, else Mailbox, else Fifo by what the driver offers.
    if prefs.performance.low_latency_drawing {
        options.wgpu_options.surface.present_mode = eframe::wgpu::PresentMode::AutoNoVsync;
    }
    // Testers' present mode and frame latency overrides (#1343), after the preference.
    let present = presentation::Overrides::from_args_or_env(present_mode, frame_latency);
    options.wgpu_options.surface = present.apply(options.wgpu_options.surface);
    let present_desc = presentation::describe(&options.wgpu_options.surface, &present);
    // Without vsync, frames are capped at 240 fps (#4472) so repaint loops don't spin flat out.
    let uncapped = !matches!(
        options.wgpu_options.surface.present_mode,
        eframe::wgpu::PresentMode::Fifo | eframe::wgpu::PresentMode::FifoRelaxed | eframe::wgpu::PresentMode::AutoVsync
    );
    log::info!("presentation: {present_desc}");
    let sentinel_ms = t_sentinel.elapsed().as_secs_f64() * 1000.0;
    log::info!("GPU startup: {:?} ({sentinel_ms:.2} ms)", plan);
    let retry_cpu = !safe_gpu && plan.backend != photocraft_engine::prefs::GpuBackend::Cpu;
    let keep_marker = gpu_startup::keep_marker_after_error(&plan, os);
    // For the failure dialog below: the plan itself moves into the window closure. With
    // `WGPU_BACKEND` set (`plan.env`) wgpu picks the backend, so name that rather than `auto`.
    let started_renderer = plan.env.clone().unwrap_or_else(|| plan.backend.name().to_string());
    let started_note = plan.reason.clone();
    let app_created = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let created_in_callback = app_created.clone();
    #[cfg(not(target_os = "macos"))]
    let window_restart = window_loss::Pending::default();
    #[cfg(not(target_os = "macos"))]
    let restart_service = window_restart.clone();
    // Set once the window has presented its first frames (`on_started`): an error before that is
    // a failed start even when the app had been created (a compositor that disconnects while
    // the first frames are drawn), and one after it is a window lost mid-session.
    let window_shown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let shown_in_hook = window_shown.clone();
    let started_sentinel = sentinel.clone();
    let crashed_before = previous.crashed().cloned();
    // After primary IPC claim, before entering the window loop. Stable and secondaries do not
    // own a Nightly record. No document names, paths or diagnostic payload is collected.
    let (nightly_session, session_health_warning) = match nightly_session::Session::begin_with_health(
        launch_profile::current().root(),
        photocraft_engine::build_info::VERSION,
        photocraft_engine::build_info::git_sha(),
    ) {
        Ok(state) => state,
        Err(error) => {
            log::warn!("Nightly session health is unavailable: {error}");
            (None, true)
        }
    };
    let previous_nightly_unclean = nightly_session.as_ref().is_some_and(nightly_session::Session::previous_unclean);
    // Set once a window has posted the interruption notice; until then the record must survive.
    let unclean_notice_shown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let notice_shown_in_callback = unclean_notice_shown.clone();
    let nightly_session: nightly_session::Shared = std::sync::Arc::new(std::sync::Mutex::new(nightly_session));
    // The app's exit hook is the controlled return on macOS, where every quit ends the process
    // inside AppKit's terminate (craft::quit) and `run_native` never returns. Elsewhere the
    // return path below finishes, as before.
    #[cfg(target_os = "macos")]
    let finish_at_exit = {
        let shared = nightly_session.clone();
        let shown = unclean_notice_shown.clone();
        move || nightly_session::finish_once(&shared, shown.load(std::sync::atomic::Ordering::Relaxed))
    };
    // The reset keys were pressed after the start had read the settings: the window closes before
    // its first frame, and the question follows below.
    let reset_wanted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reset_in_callback = reset_wanted.clone();
    let request_in_callback = reset_request.clone();
    let result = eframe::run_native(
        os_window::name_for(os_window::identity()),
        options,
        Box::new(move |cc| {
            created_in_callback.store(true, std::sync::atomic::Ordering::Relaxed);
            let settings = settings_in_callback.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
            if request_in_callback.finish() {
                reset_in_callback.store(true, std::sync::atomic::Ordering::Relaxed);
                // Nothing may still be reading the settings file when it is reset.
                drop(settings.map(std::thread::JoinHandle::join));
                return Err("the preferences are about to be reset".into());
            }
            gpu_startup::watch_passes(&cc.egui_ctx, &started_sentinel, crashed_before);
            let automation = control.as_ref().map(|(_, _, workspace)| workspace.clone());
            let wake = {
                let ctx = cc.egui_ctx.clone();
                craft::host::Wake::new(move || ctx.request_repaint())
            };
            let settings = settings.and_then(|thread| thread.join().ok()).unwrap_or_else(services::settings_store);
            let interface = settings.0.get().prefs.interface.clone();
            let mut services = services::native(
                automation,
                wake,
                settings,
                #[cfg(target_os = "linux")]
                cc.winit_window().cloned(),
            );
            services.preset_store = presets;
            services.scratch_disk_keys_held = launch_keys::ctrl_alt_held(cc);
            #[cfg(target_os = "linux")]
            {
                use eframe::wgpu::rwh::{HasDisplayHandle, RawDisplayHandle};
                services.is_wayland = matches!(cc.display_handle().map(|d| d.as_raw()), Ok(RawDisplayHandle::Wayland(_)));
                if services.is_wayland {
                    let var = |name| std::env::var(name).ok();
                    services.xwayland_command =
                        services::xwayland_command(var("FLATPAK_ID").as_deref(), var("APPIMAGE").as_deref(), std::env::var_os("DISPLAY").is_some());
                }
            }
            let mut session = Session::new();
            session.presets_mut().tool_presets_folder = services::tool_presets_dir();
            #[cfg(target_os = "linux")]
            {
                *session.print_spooler_mut() = print_portal::spooler();
            }
            // Before the first pass: the one install of the craft runtime must see every pass from
            // the first (R71); the app then runs on that context. Its window system lists the
            // connected monitors through winit, so menus and dialogs stay on the monitor that
            // shows the window and a floating panel's window reopens on a monitor that is still there (#13599).
            let windows = craft::ui::shell::embed::listed_monitors(cc);
            PhotocraftApp::setup_window_with_preferences(&cc.egui_ctx, Default::default(), decision, services::config_dir().as_deref(), &interface, windows);
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, services);
            app.open_suite(&cc.egui_ctx, app_dirs::suite_themes_dir(app_dirs::current()).as_deref());
            app.min_frame_ms = uncapped.then_some(1000.0 / 240.0);
            // Only the title bar's free gap drags the window, never the menus (mac_window.rs).
            #[cfg(target_os = "macos")]
            mac_window::disable_native_title_drag();
            // Long commands and file opens run as background jobs with progress and Cancel (#210).
            app.background_jobs = std::env::var_os("PHOTOCRAFT_INLINE_JOBS").is_none();
            if let Some(dir) = app_dirs::recent_thumbnails_dir() {
                app.keep_recent_thumbnails(dir);
            }
            // Displays and their profiles (#569): wait briefly so the first frames already use
            // the right profile; a slower reading is applied when it arrives, and the shell reads
            // again when the displays may have changed.
            if let Some(rx) = monitor {
                #[cfg(target_os = "linux")]
                {
                    app.services.read_displays = Some(std::sync::Arc::new(move || monitor_profile::detect_async_for_session(native_session)));
                }
                #[cfg(not(target_os = "linux"))]
                {
                    app.services.read_displays = Some(std::sync::Arc::new(monitor_profile::detect_async));
                }
                match rx.recv_timeout(std::time::Duration::from_secs(2)) {
                    Ok(r) => photocraft_ui_egui::monitor_status::apply(&mut app, r),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => photocraft_ui_egui::monitor_status::pending(&mut app, rx),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        photocraft_ui_egui::monitor_status::apply(&mut app, Err("the display profile reader stopped without an answer".into()));
                    }
                }
            }
            // Preferences › Performance › Use Graphics Processor (and the GPU backend: `cpu`
            // composites on the CPU).
            let info = &mut app.perf.gpu_info;
            info.preference = pref.name().to_string();
            info.present = present_desc.clone();
            if let Some(v) = &stroke_trace {
                app.stroke_trace.set(v);
            }
            info.selected = if plan.env.is_some() { "env".into() } else { plan.backend.name().to_string() };
            info.fallback = match (plan.reason.clone(), gpu_note.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()) {
                (Some(reason), Some(note)) => Some(format!("{reason}. {note}")),
                (reason, note) => reason.or(note),
            };
            info.canvas = "cpu".into();
            if let Some(rs) = cc.wgpu_render_state.clone() {
                app.perf.gpu_info.set_adapter(&rs.adapter.get_info());
                app.perf.gpu_info.set_available(&rs.available_adapters);
                // Every egui texture uploads through this adapter, whichever canvas draws:
                // Iris Xe on DX12 shows stale memory in all-zero texels (texel_guard.rs).
                photocraft_ui_egui::texel_guard::install(&cc.egui_ctx, &rs.adapter.get_info());
                let software_window = rs.adapter.get_info().device_type == eframe::wgpu::DeviceType::Cpu;
                if software_window && mode != photocraft_engine::prefs::RenderingMode::Cpu {
                    // Keep an earlier note, such as a requested adapter that couldn't be used.
                    let software = "No compatible hardware graphics adapter; using software graphics.";
                    let fallback = &mut app.perf.gpu_info.fallback;
                    *fallback = Some(match fallback.take() {
                        Some(earlier) => format!("{earlier}. {software}"),
                        None => software.into(),
                    });
                }
                if !software_window
                    && plan.backend != photocraft_engine::prefs::GpuBackend::Cpu
                    && std::env::var_os("PHOTOCRAFT_CPU_CANVAS").is_none()
                    && app.session.prefs().performance.effective_rendering_mode() != photocraft_engine::prefs::RenderingMode::Cpu
                {
                    app.set_wgpu(rs);
                    app.start_compositor(&cc.egui_ctx);
                } else {
                    // The window still draws with wgpu: record its errors instead of panicking,
                    // and notice when the device is lost (#3438).
                    app.watch_window_device(&rs.device);
                }
            }
            let fallback_reason = std::env::var("PHOTOCRAFT_GPU_STARTUP_FAILURE").ok().or_else(|| {
                (app.perf.gpu_info.canvas == "cpu" && mode != photocraft_engine::prefs::RenderingMode::Cpu)
                    .then(|| app.perf.gpu_info.fallback.clone())
                    .flatten()
            });
            if let Some(reason) = fallback_reason {
                photocraft_ui_egui::gpu_status::queue_fallback_notice(&mut app, &reason);
            }
            app.perf.span("gpuSentinel", sentinel_ms);
            // CPU rendering after a failed GPU start is temporary. Only the
            // recovery-dialog choice may persist it (#3483).
            let remember = gpu_startup::backend_to_remember(&plan);
            app.on_started(move |app| {
                shown_in_hook.store(true, std::sync::atomic::Ordering::Relaxed);
                if let Some(s) = started_sentinel.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
                    s.finish();
                }
                if let Some(b) = remember
                    && app.session.prefs().performance.gpu_backend != b
                    && let Err(e) = app.run("prefs.set", serde_json::json!({"path": "performance.gpuBackend", "value": b.name()}))
                {
                    log::warn!("couldn't remember GPU backend {}: {e}", b.name());
                }
            });
            // Agents in the open window. Behind the suite's AI-MCP flag the ArtCraft Launcher's
            // switch (Settings › AI agents) is the one consent; without it, as before, a Control
            // Port saved in the preferences. The launch flags (`--control`) manage the connection
            // for the whole run instead.
            if !launch_profile::current().is_nightly() {
                app.services.agent_switch = Some(craft::automation::agents::AgentSwitch::watch(photocraft_automation::agent_link::LAUNCHER_APP_ID, {
                    let ctx = cc.egui_ctx.clone();
                    move || ctx.request_repaint()
                }));
                app.services.agent_link = if let Some((listener, token, _)) = control {
                    let host = craft::ui::runtime::windows::WindowHost::of(&cc.egui_ctx);
                    let (requests, server) = craft::automation::server::serve(listener, token, host)?;
                    eprintln!("photocraft: control server listening on {}", server.addr);
                    app = app.with_control(requests);
                    Some(craft::automation::agents::AgentLink::from_launch(server))
                } else {
                    own_agent_link(&mut app, env_failed)
                };
                // Window › Agent works through the same link (`photocraft_automation::in_app`).
                app.services.agent_tools = Some(services::agent_tools());
            }

            #[cfg(target_os = "macos")]
            {
                app.services.os_events = Some(apple_events.connect(&cc.egui_ctx));
                // The macOS menu bar, installed now so winit's default menu doesn't stay up.
                if !in_window_menus {
                    app.services.native_menu = photocraft_ui_egui::native_menu::install(&cc.egui_ctx, &mut app);
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = in_window_menus;
            // Files from later launches (Explorer, file managers) open here as new tabs.
            #[cfg(not(target_os = "macos"))]
            if let Some(primary) = single_instance {
                app.services.os_events = Some(primary.connect(&cc.egui_ctx));
            }
            // Where file drags and drops are (winit 0.30 doesn't say).
            app.services.cursor_pos = cursor::service(cc);
            // The physical primary button: it ends a floating document window's OS move by its title bar (#16415).
            app.services.primary_down = cursor::primary_down_service();
            // Ctrl (Cmd on macOS) held in that move reverses Enable Floating Document Window Docking (#26018).
            app.services.command_down = Some(Box::new(|| {
                use craft::window::system::{SystemWindows, WindowSystem as _};
                SystemWindows.command_held()
            }));
            // The custom title bar's undecorated window must stay borderless, or its caption and
            // border offset the content and the pointer on some Windows systems (#2246).
            app.services.window_frame = window_frame::service(cc, integrated_frame);
            // Every launch opens in Standard Screen Mode's window, also after a quit in a full-screen mode (#19901).
            app.services.save_window = Some(Box::new(ui_state::save_window));
            // Caps Lock state: the canvas shows the precise crosshair for painting tools while it is
            // toggled on (#1758).
            app.services.caps_lock = caps_lock::service(cc);
            // Tablet pressure/tilt/eraser (winit drops them) into the stylus feed, and on native Wayland the pen's
            // moves and presses into the window's input. It starts here, not before the event loop: AppKit's shared
            // application only exists once winit created it (#759). The poll keeps the readers until the app drops.
            let wintab = app.session.prefs().tools.tablet_input == photocraft_engine::prefs::TabletInput::WinTab;
            let mut pen = tablet::start(cc, &app.stylus.feed, wintab);
            app.services.tablet_poll = Some(Box::new(move |ctx, raw_input| pen.raw_input_hook(ctx, raw_input)));
            app.services.right_button_down = tablet::right_button_service();
            app.services.pen_barrel = tablet::pen_barrel_service(&app.stylus.feed);
            app.services.pen_end = tablet::pen_end_service();
            // Paths on the command line (Linux/Windows file associations, `photocraft a.psd`).
            app.open_paths(&files);
            if !unreadable_paths.is_empty() {
                use photocraft_ui_egui::i18n;
                let line = i18n::t("{path}: the path is not valid Unicode; rename the file and open it again.");
                let lines = unreadable_paths.iter().map(|p| i18n::fmt(line, &[("path", p.as_str())])).collect();
                photocraft_ui_egui::notices::post(&mut app, i18n::t("Could not open"), lines, craft::theme::variant::Tone::Bad, None);
            }
            if previous_nightly_unclean || session_health_warning {
                use photocraft_ui_egui::i18n;
                let message = if previous_nightly_unclean {
                    i18n::t(
                        "The previous PhotoCraft Nightly session did not finish normally. You can report a problem from About. No diagnostics have been sent.",
                    )
                } else {
                    i18n::t(
                        "PhotoCraft Nightly could not record session health in its private profile. You can still edit, but abnormal-exit detection is unavailable.",
                    )
                };
                photocraft_ui_egui::notices::post(
                    &mut app,
                    i18n::t("PhotoCraft Nightly"),
                    vec![message.to_owned()],
                    craft::theme::variant::Tone::Neutral,
                    None,
                );
                notice_shown_in_callback.store(previous_nightly_unclean, std::sync::atomic::Ordering::Relaxed);
            }
            #[cfg(target_os = "macos")]
            {
                app.services.at_exit = Some(Box::new(finish_at_exit));
            }
            // Portable marker found but its data folder isn't writable (#228): say where settings went.
            if let Some(w) = &app_dirs::current().warning {
                photocraft_ui_egui::notices::post(&mut app, "Portable mode is off", vec![w.clone()], craft::theme::variant::Tone::Neutral, None);
            }
            // The previous process lost its window's graphics device and started this one
            // (`window_loss`): its unsaved documents come back from crash recovery.
            let lost_reason = std::env::var(window_loss::REASON).ok();
            let left_out = std::env::var(window_loss::LEFT_OUT).ok();
            if let Some((title, lines, args)) = window_loss::notice(lost_reason.as_deref(), left_out.as_deref()) {
                let id = photocraft_ui_egui::notices::post(&mut app, title, lines, craft::theme::variant::Tone::Neutral, None);
                if let Some(notice) = app.ui.notices.iter_mut().find(|n| n.id == id) {
                    notice.args.extend(args);
                }
            }
            // The next device loss starts a new process instead of just closing. Not on macOS,
            // where AppKit ends the process itself (`quit`) before this function can run again.
            #[cfg(not(target_os = "macos"))]
            if plain_launch {
                app.services.restart_after_window_loss = Some(restart_service.service());
            }
            // Linux display server = X11 with no X server to open on, as in a Flatpak on Wayland
            // (#17998): say why the window is on Wayland all the same, and how to get X11.
            #[cfg(target_os = "linux")]
            if let Some(flatpak_override) = x11_unavailable {
                let (title, lines) = x11_unavailable_notice(flatpak_override.as_deref());
                photocraft_ui_egui::notices::post(&mut app, title, lines, craft::theme::variant::Tone::Neutral, None);
            }
            // A preference's automation folder that couldn't be opened, or a control server that
            // variables asked for and that couldn't start: a Dock launch has no console.
            if let Some(ControlNotice { title, lines, failed, args }) = control_warning {
                let tone = if failed { craft::theme::variant::Tone::Bad } else { craft::theme::variant::Tone::Neutral };
                let id = photocraft_ui_egui::notices::post(&mut app, title, lines, tone, None);
                if let Some(notice) = app.ui.notices.iter_mut().find(|n| n.id == id) {
                    notice.sticky = failed;
                    notice.args = args;
                }
            }
            Ok(app)
        }),
    );
    // This is a controlled return, even for a handled startup error or CPU relaunch. Release
    // health ownership BEFORE primary IPC, so a successor never observes a stale busy owner.
    // A renderer failure before the window (and so before the CPU retry) has not shown an
    // earlier interruption: keep that record so the retry, or the next start, still reports it.
    // On macOS a window that was created has already finished in its exit hook; this is then a no-op.
    nightly_session::finish_once(&nightly_session, unclean_notice_shown.load(std::sync::atomic::Ordering::Relaxed));
    // Without graphics the callback never ran, and a reset may be what the start needs.
    let reset_wanted = reset_wanted.load(std::sync::atomic::Ordering::Relaxed)
        || (result.is_err() && !app_created.load(std::sync::atomic::Ordering::Relaxed) && reset_request.finish());
    #[cfg(target_os = "macos")]
    drop(instance_lock);
    // The window is gone: refuse further files and free the lock, so a launch that is waiting (or
    // the CPU-compatibility relaunch below) becomes the primary instead of handing its files to a
    // process that is exiting. The reset question keeps both until its own relaunch.
    #[cfg(not(target_os = "macos"))]
    if let Some(primary) = single_instance
        && !reset_wanted
    {
        primary.shutdown();
    }
    // Closed or failed outside graphics initialization: not a driver crash. A renderer error
    // keeps the marker, so the next start tries a safer backend, unless there is no safer one:
    // a failed CPU start would otherwise pin every later start to CPU.
    let renderer_error = gpu_startup::keep_marker_after_run(&result);
    if result.is_err() && !renderer_error {
        // This failure supplies no new graphics-crash evidence: clear the marker, or put back a
        // crashed previous start's, rather than recording this attempt's fallback backend.
        gpu_startup::release_without_crash(&sentinel, previous.crashed());
    } else if !(renderer_error && keep_marker)
        && let Some(s) = sentinel.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
    {
        s.finish();
    }
    if reset_wanted {
        // Dropped, not finished: the lock is free for the restart, and a marker kept above (a
        // renderer error with a safer backend to try) stays for the restarted start to read.
        drop(sentinel.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take());
        // When the window never got to its callback, the settings-store thread is still detached:
        // nothing may be reading the settings file when it is reset.
        drop(settings.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().map(std::thread::JoinHandle::join));
        #[cfg(target_os = "macos")]
        let files = apple_events.take_files();
        #[cfg(not(target_os = "macos"))]
        let files = Vec::new();
        // Documents opened from Finder while the question is up arrive as Apple events.
        #[cfg(target_os = "macos")]
        let more_files = || apple_events.take_files();
        #[cfg(not(target_os = "macos"))]
        let more_files = Vec::new;
        reset_preferences::ask_and_restart(&prefs.interface.language, single_instance.as_ref(), files, &more_files);
        return Ok(());
    }
    // The window's graphics device was lost and every unsaved document is in crash recovery
    // (`gpu_status::check_window`): start PhotoCraft again, with a new device.
    #[cfg(not(target_os = "macos"))]
    if result.is_ok()
        && let Some(request) = window_restart.take()
    {
        match window_loss::relaunch(&request, launch_profile::current().root()) {
            Ok(()) => return Ok(()),
            Err(why) => log::warn!("PhotoCraft is not restarting after the lost graphics device: {why}"),
        }
    }
    // Retry in a fresh process: winit event loops cannot be recreated reliably in-process.
    // Only renderer initialization failures qualify; never restart after editing has begun.
    if retry_cpu && !app_created.load(std::sync::atomic::Ordering::Relaxed) && matches!(&result, Err(eframe::Error::Wgpu(_))) {
        let reason = result.as_ref().err().map(ToString::to_string).unwrap_or_default();
        if let Some(s) = sentinel.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            s.finish();
        }
        if let Ok(exe) = std::env::current_exe() {
            // `--safe-gpu` first: after a `--`, it would be a file name.
            let launched = std::process::Command::new(exe)
                .arg("--safe-gpu")
                .args(std::env::args_os().skip(1))
                .env_remove("WGPU_BACKEND")
                .env("PHOTOCRAFT_GPU_STARTUP_FAILURE", &reason)
                .spawn();
            match launched {
                Ok(_) => return Ok(()),
                Err(error) => log::error!("could not start CPU compatibility mode: {error}"),
            }
        }
    }
    // A launch that fails before a window exists leaves nothing on screen, and a desktop launch
    // has no console for the `Err` above: log it, then say why in a native dialog with the log
    // file to attach (#7643). A terminal or automation launch can read standard error or the
    // exit status instead, so it keeps the silent exit.
    if let Err(error) = &result {
        // An error after the window has shown is a lost window (on Wayland, the compositor
        // dropping a client that stopped answering), not a failed start.
        let started = window_shown.load(std::sync::atomic::Ordering::Relaxed);
        log::error!("{}: {error}", startup_report::log_headline(started));
        if startup_report::needs_dialog(automated) {
            startup_report::show(&error.to_string(), &started_renderer, started_note.as_deref(), logger.and_then(logging::AppLogger::path).as_deref(), started);
        }
    }
    result
}

/// Tests that spawn child processes hold this for reading, tests that check who holds a file lock
/// for writing ([`no_child_spawns`]): until its `exec`, a child holds a copy of every open file,
/// `flock`s included, so a spawn in another test could keep a lock this process just dropped held
/// for a moment.
#[cfg(test)]
pub(crate) static CHILD_SPAWNS: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// Held by a test that checks who holds a file lock: no other test spawns a child meanwhile.
#[cfg(test)]
pub(crate) fn no_child_spawns() -> std::sync::RwLockWriteGuard<'static, ()> {
    CHILD_SPAWNS.write().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use photocraft_engine::prefs::SavedPrefsExt;

    /// Linux display server = X11 without an X server (#17998): the notice says why the window is
    /// on Wayland, and gives a Flatpak the `flatpak override` command.
    #[test]
    fn the_x11_unavailable_notice_names_the_flatpak_override() {
        let command = "flatpak override --user --nosocket=wayland --socket=x11 ai.storyteller.photocraft";
        let (title, lines) = super::x11_unavailable_notice(Some(command));
        assert_eq!(title, "X11 isn't available");
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("DISPLAY is not set") && lines[0].contains("opened on Wayland"), "{lines:?}");
        assert!(lines[1].ends_with(&format!("`{command}`")), "{lines:?}");
        let (_, lines) = super::x11_unavailable_notice(None);
        assert!(!lines.iter().any(|line| line.contains("flatpak")), "{lines:?}");
        assert!(lines[1].contains("back to Auto"), "{lines:?}");
    }

    /// Schema-probe `ui.ron` shapes *reconstructed* from the documented 0.14/0.15/0.37 layouts,
    /// not recorded machine saves: 0.14 and 0.15 both store the flat window entry, which the
    /// first 0.37 launch rewrites; a 0.37 file is left alone. Keeping all three probes makes a
    /// future change to any migration rule fail here first. They do not prove eframe's real
    /// `Memory`/`PanelState` deserialization.
    #[test]
    fn the_ui_ron_schema_probe_fixtures_migrate() {
        for (name, fixture) in [("0.14", include_str!("../tests/fixtures/ui-0.14.ron")), ("0.15", include_str!("../tests/fixtures/ui-0.15.ron"))] {
            let text = super::ui_state::migrate_for_test(fixture).unwrap_or_else(|e| panic!("{name}: {e}")).unwrap_or_else(|| panic!("{name}: not rewritten"));
            assert!(text.contains("normal_geometry"), "{name}: the flat window entry is gone: {text}");
            assert!(!super::ui_state::saved_position_for_test(fixture), "{name}: a flat entry is not what 0.37 restores");
        }
        let old = include_str!("../tests/fixtures/ui-0.14.ron");
        assert!(super::ui_state::migrate_for_test(old).expect("migratable").expect("rewritten").contains("x:1100.0"), "the 0.14 size is preserved");
        let current = include_str!("../tests/fixtures/ui-0.15.ron");
        assert!(
            super::ui_state::migrate_for_test(current).expect("migratable").expect("rewritten").contains("maximized:true"),
            "0.15 maximized state survives"
        );
        // Already 0.37-shaped: no rewrite, and (with no saved position) the window centres.
        let current = include_str!("../tests/fixtures/ui-0.37.ron");
        assert_eq!(super::ui_state::migrate_for_test(current), Ok(None));
        assert!(!super::ui_state::saved_position_for_test(current));
        // And a 0.37 file with a restorable outer position is a saved position.
        let with_position = current.replace("outer_position_pixels:None", "outer_position_pixels:Some((x:2048.0,y:1228.0))");
        assert!(super::ui_state::saved_position_for_test(&with_position));
    }

    #[test]
    fn the_window_opens_centred_at_its_default_size() {
        let o = super::native_options(&super::Frame::Native);
        assert!(o.centered, "#419: centred, not cascaded from the top-left corner");
        assert_eq!(o.viewport.inner_size, Some(egui::vec2(1440.0, 900.0)));
        // eframe shrinks the start size to the monitor, so the centred position is on-screen.
        assert_ne!(o.viewport.clamp_size_to_monitor_size, Some(false));
    }

    #[test]
    fn a_window_saved_while_minimized_reopens_at_the_minimum_size() {
        let hook = super::native_options(&super::Frame::Native).window_builder.expect("a window builder hook");
        // Saved minimized on Windows, then centred on a 1920 × 1080 monitor by eframe.
        let saved = super::native_options(&super::Frame::Native).viewport.with_inner_size([160.0, 64.0]).with_position([880.0, 508.0]);
        let opened = hook(saved);
        assert_eq!(opened.inner_size, Some(egui::vec2(760.0, 480.0)));
        assert_eq!(opened.position, Some(egui::pos2(580.0, 300.0)), "still centred");
        // Too narrow only: only the width grows.
        let opened = super::at_least_min_size(super::native_options(&super::Frame::Native).viewport.with_inner_size([500.0, 900.0]));
        assert_eq!(opened.inner_size, Some(egui::vec2(760.0, 900.0)));
        // A window at or above the minimum, or with no size, is left alone.
        for size in [[760.0, 480.0], [1100.0, 760.0]] {
            let builder = super::native_options(&super::Frame::Native).viewport.with_inner_size(size).with_position([10.0, 20.0]);
            let opened = super::at_least_min_size(builder);
            assert_eq!((opened.inner_size, opened.position), (Some(egui::Vec2::from(size)), Some(egui::pos2(10.0, 20.0))));
        }
        let mut builder = super::native_options(&super::Frame::Native).viewport;
        builder.inner_size = None;
        assert_eq!(super::at_least_min_size(builder).inner_size, None);
    }

    #[test]
    fn a_window_saved_in_full_screen_reopens_maximized_not_full_screen() {
        let hook = super::native_options(&super::Frame::Native).window_builder.expect("a window builder hook");
        // What eframe restores from a ui.ron saved in a full-screen mode on Windows.
        let saved = super::native_options(&super::Frame::Native)
            .viewport
            .with_inner_size([2560.0, 1392.0])
            .with_position([0.0, 0.0])
            .with_fullscreen(true)
            .with_maximized(true);
        let opened = hook(saved);
        assert_eq!(opened.fullscreen, Some(false), "Standard Screen Mode is where PhotoCraft starts");
        assert_eq!(opened.maximized, Some(true), "the rest of the saved geometry is kept");
        assert_eq!(opened.inner_size, Some(egui::vec2(2560.0, 1392.0)));
    }

    /// The preferences the launch reads from the settings folder `dir` (`services::saved_prefs`).
    fn launch_prefs(dir: Option<&std::path::Path>) -> photocraft_engine::prefs::Preferences {
        photocraft_engine::prefs::read_saved(dir).prefs
    }

    #[test]
    fn the_system_title_bar_preference_is_read_from_the_saved_preferences() {
        // #1271, #1316: Preferences › Interface › System Title Bar asks for the system's bar; the frame
        // decision (craft-window) turns the preference into the frame the platform allows.
        use super::TitleBarPref;
        let dir = std::env::temp_dir().join(format!("pc-titlebar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(photocraft_engine::prefs::LEGACY_PREFS_FILE);
        let read = || super::title_bar_pref(&launch_prefs(Some(&dir)));
        assert_eq!(super::title_bar_pref(&launch_prefs(None)), TitleBarPref::default(), "no settings folder: the default");
        assert_eq!(read(), TitleBarPref::default(), "nothing saved: the default");
        std::fs::write(&file, "not json").unwrap();
        assert_eq!(read(), TitleBarPref::default(), "an unreadable file: the default");
        std::fs::write(&file, r#"{"interface":{}}"#).unwrap();
        assert_eq!(read(), TitleBarPref::default(), "an older preference file: the default");
        std::fs::write(&file, r#"{"interface":{"systemTitleBar":true}}"#).unwrap();
        assert_eq!(read(), TitleBarPref::System);
        std::fs::write(&file, r#"{"interface":{"systemTitleBar":false}}"#).unwrap();
        assert_eq!(read(), TitleBarPref::Integrated);

        // Once the app's settings store has saved config.toml, the launch reads that, not the older file.
        let (mut store, _) = craft::settings::SettingsStore::open_with(photocraft_engine::prefs::store_options(Some(&dir)));
        store.update(|saved| saved.prefs.interface.system_title_bar = true);
        store.flush().unwrap();
        assert_eq!(read(), TitleBarPref::System, "config.toml wins over preferences.json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn integrations_preferences_decide_the_control_port() {
        let (off, on, preferred) = (agent_prefs(false, 0), agent_prefs(true, 0), agent_prefs(true, 7878));

        // Nothing asked for, nothing listening.
        assert_eq!(super::control_port_for(None, &on), (None, None));
        // --control wins over the preference.
        assert_eq!(super::control_port_for(Some(9000), &preferred), (Some(9000), None));
        // The preference alone opens nothing at launch: the agent link starts it while the app
        // runs.
        assert_eq!(super::control_port_for(None, &preferred), (None, None));

        // Allow Agent Control off refuses both, and says so when --control asked for one
        // rather than ignoring the flag.
        assert_eq!(super::control_port_for(None, &off), (None, None));
        let (port, warning) = super::control_port_for(Some(9000), &off);
        assert_eq!(port, None);
        assert!(warning.is_some_and(|w| w.contains("Allow Agent Control") && w.contains("9000")), "the refusal names the port");
        assert_eq!(super::control_port_for(None, &agent_prefs(false, 7878)), (None, None), "off beats a preferred port");
    }

    /// #35237: variables an add-on left behind name a token file that is refused. The app starts
    /// without the server, and the notice names the file to delete.
    #[test]
    fn a_token_file_only_variables_name_is_refused_without_stopping_the_launch() {
        let dir = temp_dir("stale-control-token");
        let file = dir.join("control.token");
        std::fs::write(&file, "not a token").unwrap();
        let auth = photocraft_automation::args::ControlArgs { control_token: None, control_token_file: Some(file.clone()) };
        let setup = super::control_setup_in(None, &agent_prefs(true, 0), Some(0), true, auth, &flags(Some(&dir), Some(&dir)));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(setup.control.is_none(), "a refused token must not open the server");
        assert!(setup.env_failed, "and the window must not start a replacement through the agent link");
        let notice = setup.warning.expect("the window says why");
        assert!(notice.failed, "it stays until dismissed");
        assert!(notice.lines.iter().any(|l| l.contains("delete") && l.contains("{file}")), "{:?}", notice.lines);
        assert_eq!(notice.args, [("file".to_owned(), file.display().to_string())]);
    }

    /// #35237: after a server that only variables asked for failed, the window has no agent link,
    /// so a saved Let Agents Connect (or Control Port) can't start a server on that port; with no
    /// such request the link is there as before.
    #[test]
    fn a_failed_variable_request_leaves_the_window_without_an_agent_link() {
        let mut app = super::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        assert!(super::own_agent_link(&mut app, true).is_none());
        assert!(app.services.agent_automation.is_none(), "no policy for a server that isn't there");
        assert!(app.services.agent_link_problem.is_some(), "the window keeps why");
        let mut app = super::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        assert!(super::own_agent_link(&mut app, false).is_some());
        assert!(app.services.agent_automation.is_some());
        assert!(app.services.agent_link_problem.is_none());
    }

    fn agent_prefs(allow: bool, port: u32) -> photocraft_engine::prefs::Integrations {
        let mut prefs = photocraft_engine::prefs::Integrations::default();
        prefs.agents.allow_agent_control = allow;
        prefs.agents.control_port = port;
        prefs
    }

    #[test]
    fn integrations_fall_back_to_the_defaults_without_a_readable_file() {
        let dir = std::env::temp_dir().join(format!("pc-integrations-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(photocraft_engine::prefs::LEGACY_PREFS_FILE);
        let default = photocraft_engine::prefs::Integrations::default();

        assert_eq!(launch_prefs(None).integrations, default, "no settings folder");
        assert_eq!(launch_prefs(Some(&dir)).integrations, default, "nothing saved");
        std::fs::write(&file, "not json").unwrap();
        assert_eq!(launch_prefs(Some(&dir)).integrations, default, "an unreadable file");
        std::fs::write(&file, r#"{"integrations":{"allowAgentControl":false,"controlPort":7878}}"#).unwrap();
        let read = launch_prefs(Some(&dir)).integrations;
        assert!(!read.agents.allow_agent_control);
        assert_eq!(read.agents.control_port, 7878);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The app loads preferences leniently (#6611): one wrong-typed value resets only itself. So
    /// a bad value elsewhere, or in the port, must not turn Allow Agent Control back on.
    #[test]
    fn a_bad_value_elsewhere_keeps_agent_control_off() {
        let dir = std::env::temp_dir().join(format!("pc-integrations-lenient-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(photocraft_engine::prefs::LEGACY_PREFS_FILE);
        // What the Preferences dialog shows for the same file.
        let shown = |text: &str| {
            let mut session = photocraft_engine::Session::new();
            session.load_prefs_json(text).unwrap();
            session.prefs().integrations.clone()
        };
        let read = |text: &str| {
            std::fs::write(&file, text).unwrap();
            let read = launch_prefs(Some(&dir)).integrations;
            assert_eq!(read, shown(text), "{text}");
            read
        };

        let r = read(r#"{"interface":{"showTooltips":"nope"},"integrations":{"allowAgentControl":false,"controlPort":7878}}"#);
        assert!(!r.agents.allow_agent_control, "a bad value in another section");
        assert_eq!(r.agents.control_port, 7878);
        let r = read(r#"{"integrations":{"allowAgentControl":false,"controlPort":"x"}}"#);
        assert!(!r.agents.allow_agent_control, "a bad port");
        assert_eq!(r.agents.control_port, 0, "the bad port alone takes its default");
        // A bad Allow Agent Control alone takes its default.
        let r = read(r#"{"integrations":{"allowAgentControl":"no","controlPort":7878}}"#);
        // (A saved port from before the agents switch turns it on, in both reads.)
        assert_eq!(r, photocraft_engine::prefs::Integrations { connect_agents: true, ..agent_prefs(true, 7878) });
        read(r#"{"integrations":{"allowAgentControl":false,"controlPort":-1}}"#);
        read(r#"{"integrations":{"allowAgentControl":false,"controlPort":4294967296}}"#);
        read(r#"{"integrations":"off"}"#);
        // A section that isn't an object keeps the defaults, in both reads.
        read(r#"{"integrations":[false,7878]}"#);
        // The automation folders: a bad one takes its default alone, too.
        let r = read(r#"{"integrations":{"allowAgentControl":false,"readRoot":5,"writeRoot":"/w"}}"#);
        assert!(!r.agents.allow_agent_control, "a bad folder");
        assert_eq!((r.agents.read_root.as_str(), r.agents.write_root.as_str()), ("", "/w"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn flags(read: Option<&std::path::Path>, write: Option<&std::path::Path>) -> photocraft_automation::args::AutomationArgs {
        photocraft_automation::args::AutomationArgs {
            automation_read_root: read.map(Into::into).into_iter().collect(),
            automation_write_root: write.map(Into::into),
        }
    }

    fn roots(read: &std::path::Path, write: &std::path::Path) -> craft::automation::agents::AgentSettings {
        let mut prefs = craft::automation::agents::AgentSettings::default();
        prefs.read_root = read.to_string_lossy().into_owned();
        prefs.write_root = write.to_string_lossy().into_owned();
        prefs
    }

    /// Preferences › AI Integrations' folders are the automation roots when no flag names one, and
    /// a flag wins over its preference, direction by direction.
    #[test]
    fn automation_folders_come_from_the_preferences_unless_a_flag_names_one() {
        let dir = temp_dir("automation-roots");
        let (pref, flag) = (dir.join("pref"), dir.join("flag"));
        std::fs::create_dir_all(&pref).unwrap();
        std::fs::create_dir_all(&flag).unwrap();

        // No flags: both directions from the preferences.
        let (ws, warning) = super::automation_workspace(&flags(None, None), &roots(&pref, &pref)).unwrap();
        assert_eq!(warning, None);
        ws.write("a.txt", b"pref").unwrap();
        assert_eq!(std::fs::read(pref.join("a.txt")).unwrap(), b"pref");
        assert_eq!(ws.read("a.txt").unwrap(), b"pref");
        // One folder for both shares one capability, as the flags do: an implicit save is allowed.
        assert_eq!(ws.read_with_save_path("a.txt").unwrap().1.as_deref(), Some("a.txt"));

        // A write flag wins over the write folder; reads still come from the preference.
        let (ws, _) = super::automation_workspace(&flags(None, Some(&flag)), &roots(&pref, &pref)).unwrap();
        ws.write("b.txt", b"flag").unwrap();
        assert!(flag.join("b.txt").is_file() && !pref.join("b.txt").exists(), "the flag's folder takes the write");
        assert_eq!(ws.read("a.txt").unwrap(), b"pref");
        assert_eq!(ws.read_with_save_path("a.txt").unwrap().1, None, "read and write folders differ: no implicit save");

        // A read folder spelled like the write flag shares the flag's capability.
        let (ws, _) = super::automation_workspace(&flags(None, Some(&flag)), &roots(&flag, &pref)).unwrap();
        assert_eq!(ws.read_with_save_path("b.txt").unwrap().1.as_deref(), Some("b.txt"));

        // Empty preferences and no default agent folder grant nothing, as no flags do.
        let (ws, warning) = super::automation_workspace_in(&flags(None, None), &craft::automation::agents::AgentSettings::default(), None).unwrap();
        assert_eq!(warning, None);
        assert!(ws.read("a.txt").is_err() && ws.write("c.txt", b"x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nightly_agent_workspace_uses_its_private_profile_not_stable_documents() {
        let dir = temp_dir("nightly-agent-roots");
        let private = dir.join("nightly profile");
        let stable = dir.join("redirected Documents/ArtCraft/Agents/PhotoCraft");
        std::fs::create_dir_all(&private).unwrap();
        std::fs::create_dir_all(&stable).unwrap();
        std::fs::write(stable.join("existing-document"), b"stable document bytes").unwrap();
        let profile = super::launch_profile::Profile::NightlyV1(private.clone());
        let (ws, warning) = super::automation_workspace_for_profile(&flags(None, None), &craft::automation::agents::AgentSettings::default(), &profile, || {
            panic!("Nightly must never consult the stable agent-folder fallback")
        })
        .unwrap();
        assert_eq!(warning, None);
        let canonical_private = std::fs::canonicalize(&private).unwrap();
        assert!(ws.read_folders().iter().all(|p| p.starts_with(&canonical_private)));
        assert!(ws.write_folder().unwrap().starts_with(&canonical_private));
        ws.write("nightly-document", b"nightly document bytes").unwrap();
        assert_eq!(ws.read("nightly-document").unwrap(), b"nightly document bytes");
        assert_eq!(std::fs::read(stable.join("existing-document")).unwrap(), b"stable document bytes");
        assert_eq!(std::fs::read_dir(&stable).unwrap().count(), 1);
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stable_agent_workspace_preserves_the_resolved_default_folder() {
        let dir = temp_dir("stable-agent-roots");
        let stable = dir.join("redirected Documents/ArtCraft/Agents/PhotoCraft");
        let (ws, warning) = super::automation_workspace_for_profile(
            &flags(None, None),
            &craft::automation::agents::AgentSettings::default(),
            &super::launch_profile::Profile::Stable,
            || Some(stable.clone()),
        )
        .unwrap();
        assert_eq!(warning, None);
        // These accessors preserve the configured spelling, not Windows' canonical
        // verbatim prefix or expanded short names. The held capability still opens it.
        assert_eq!(ws.read_folders(), vec![stable.clone()]);
        assert_eq!(ws.write_folder(), Some(stable.clone()));
        ws.write("stable-document", b"stable document bytes").unwrap();
        assert_eq!(std::fs::read(stable.join("stable-document")).unwrap(), b"stable document bytes");
        assert_eq!(ws.read("stable-document").unwrap(), b"stable document bytes");
        assert_eq!(ws.read_with_save_path("stable-document").unwrap().1.as_deref(), Some("stable-document"));
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Empty preferences fall back to the default agent folder, created when first used, for
    /// both directions (one shared capability); a flag or the person's own folder still wins.
    #[test]
    fn empty_folder_preferences_use_the_default_agent_folder() {
        let dir = temp_dir("automation-roots-default");
        let default = dir.join("ArtCraft").join("Agents").join("PhotoCraft");
        let empty = craft::automation::agents::AgentSettings::default();

        let (ws, warning) = super::automation_workspace_in(&flags(None, None), &empty, Some(&default)).unwrap();
        assert_eq!(warning, None);
        assert!(default.is_dir(), "the default agent folder is created");
        ws.write("out.png", b"x").unwrap();
        assert_eq!(std::fs::read(default.join("out.png")).unwrap(), b"x");
        assert_eq!(ws.read_with_save_path("out.png").unwrap().1.as_deref(), Some("out.png"), "one folder for both: an implicit save is allowed");

        let flag = dir.join("flag");
        std::fs::create_dir_all(&flag).unwrap();
        let (ws, _) = super::automation_workspace_in(&flags(None, Some(&flag)), &empty, Some(&default)).unwrap();
        assert_eq!((ws.read_folders(), ws.write_folder()), (vec![default.clone()], Some(flag.clone())));

        // A write flag and the person's own read folder leave nothing for the default: not created.
        let unused = dir.join("unused");
        let mut own = empty.clone();
        own.read_root = flag.to_string_lossy().into_owned();
        let (ws, _) = super::automation_workspace_in(&flags(None, Some(&flag)), &own, Some(&unused)).unwrap();
        assert_eq!((ws.read_folders(), ws.write_folder()), (vec![flag.clone()], Some(flag.clone())));
        assert!(!unused.exists(), "an unused default folder is not created");

        let (ws, _) = super::automation_workspace_in(&flags(None, None), &own, Some(&default)).unwrap();
        assert_eq!((ws.read_folders(), ws.write_folder()), (vec![flag.clone()], Some(default.clone())));

        // A default that can't be made is left out with a warning; the app still starts.
        let file = dir.join("file");
        std::fs::write(&file, b"x").unwrap();
        let (ws, warning) = super::automation_workspace_in(&flags(None, None), &empty, Some(&file.join("PhotoCraft"))).unwrap();
        assert_eq!(warning, None, "a folder that couldn't be created is no folder at all");
        assert!(ws.read_folders().is_empty() && ws.write_folder().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A preference's folder that can't be opened is left out (that direction fails closed) and
    /// named in the warning; the app still starts. A flag's still stops the launch.
    #[test]
    fn a_missing_preference_folder_is_left_out_and_a_missing_flag_root_is_an_error() {
        let dir = temp_dir("automation-roots-missing");
        let missing = dir.join("gone");
        let (ws, warning) = super::automation_workspace(&flags(None, None), &roots(&dir, &missing)).unwrap();
        let warning = warning.expect("the missing write folder is named");
        assert!(warning.contains("Automation Write Folder") && !warning.contains("Read Folder"), "{warning}");
        std::fs::write(dir.join("in.txt"), b"x").unwrap();
        assert_eq!(ws.read("in.txt").unwrap(), b"x", "the read folder still applies");
        assert!(ws.write("out.txt", b"x").is_err(), "no write access without its folder");

        assert!(super::automation_workspace(&flags(Some(&missing), None), &roots(&dir, &dir)).is_err(), "a flag's root must open");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A relative folder preference would depend on the folder the app was started from: left
    /// out with a warning, like a missing one.
    #[test]
    fn a_relative_preference_folder_is_left_out() {
        let dir = temp_dir("automation-roots-relative");
        let mut relative = roots(&dir, &dir);
        relative.read_root = ".".into();
        let (ws, warning) = super::automation_workspace(&flags(None, None), &relative).unwrap();
        let warning = warning.expect("the relative read folder is named");
        assert!(warning.contains("Automation Read Folder") && warning.contains("not an absolute path"), "{warning}");
        assert!(ws.read("anything").is_err(), "no read access from a relative folder");
        ws.write("out.txt", b"x").unwrap();
        assert!(dir.join("out.txt").is_file(), "the absolute write folder still applies");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// X11 startup notification and docks match a window to its launcher by `StartupWMClass`,
    /// so it has to be the class the window carries: the app id, on Wayland and X11 alike.
    #[test]
    fn the_desktop_entry_names_the_window_class() {
        let entry = include_str!("../../../packaging/linux/ai.storyteller.photocraft.desktop");
        let class = entry.lines().find_map(|line| line.strip_prefix("StartupWMClass="));
        assert_eq!(class, Some(super::os_window::APP_ID));
    }

    /// Both flatpak manifests build with the craft-i18n commit `craft-i18n.rev` pins: CI and
    /// releases read the file, and the manifests have to name the commit themselves. The pin may
    /// have a trailing newline or CRLF (a Windows checkout), so it is trimmed, as every reader does.
    #[test]
    fn the_flatpak_manifests_pin_the_craft_i18n_rev() {
        let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string());
        let root = std::path::Path::new(&manifest_dir).join("../..");
        let rev = std::fs::read_to_string(root.join("craft-i18n.rev")).unwrap();
        let rev = rev.trim();
        assert!(rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()), "craft-i18n.rev holds one full SHA: {rev:?}");
        for manifest in ["ai.storyteller.photocraft.yml", "ai.storyteller.photocraft.bundle.yml"] {
            let text = std::fs::read_to_string(root.join("packaging/linux/flatpak").join(manifest)).unwrap();
            let source = text.split("url: https://github.com/storytold/craft-i18n").nth(1).unwrap_or_else(|| panic!("{manifest}: a craft-i18n git source"));
            let source = source.split("- type:").next().unwrap_or(source);
            let commit =
                source.lines().find_map(|l| l.trim().strip_prefix("commit:")).unwrap_or_else(|| panic!("{manifest}: the craft-i18n source pins a commit"));
            assert_eq!(commit.trim().trim_matches(['\'', '"']), rev, "{manifest}");
            assert!(text.contains("CRAFT_I18N_DIR: /run/build/photocraft/craft-i18n"), "{manifest}: the build names the catalogs");
        }
    }
}

#[cfg(test)]
mod refusal_dialog_tests {
    use super::refusal_dialog;
    use crate::build_flavor::BuildFlavor;

    #[test]
    fn a_refusal_never_blocks_on_a_modal_before_the_event_loop_on_macos() {
        assert!(refusal_dialog(BuildFlavor::NightlyV1, true, false), "a desktop refusal still shows the box where one renders");
        assert!(!refusal_dialog(BuildFlavor::NightlyV1, true, true), "macOS has no run loop yet: the modal would hang");
        assert!(!refusal_dialog(BuildFlavor::NightlyV1, false, false), "a headless session has no box");
        assert!(!refusal_dialog(BuildFlavor::Stable, true, false), "only a nightly refusal explains itself in a box");
    }
}
