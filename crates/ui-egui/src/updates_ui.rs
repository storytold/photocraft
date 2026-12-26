//! Help ▸ Check for Updates and the check at startup, both driven by craft-update's `Updater`.

use serde_json::Value;

use crate::PhotocraftApp;

/// The update checker's state (desktop); the web build has none.
pub(crate) struct Runtime {
    /// The one checker: the startup prompt, the manual check, the installation and the last update's outcome.
    #[cfg(not(target_arch = "wasm32"))]
    updater: Option<craft::update::updater::Updater>,
    /// The check-result dialog on the dialog host, while one is open.
    #[cfg(not(target_arch = "wasm32"))]
    result_dialog: Option<craft::ui::dialog::DialogId>,
    /// The last update's outcome opened the result window; it opens once, so closing it with `ui.set` stays closed.
    #[cfg(not(target_arch = "wasm32"))]
    outcome_announced: bool,
}

impl Runtime {
    /// Whether this launch can check for updates.
    pub(crate) fn available(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.updater.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn stable_updater<T>(identity: Option<crate::os_window::LaunchIdentity>, make: impl FnOnce() -> T) -> Option<T> {
    identity.is_some_and(crate::os_window::stable_services_for).then(make)
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            updater: stable_updater(crate::os_window::selected_identity(), || {
                craft::update::updater::Updater::new(&crate::UPDATE_APP, photocraft_engine::build_info::VERSION)
                    .with_source(std::sync::Arc::new(check_skipping_a_failed_install))
            }),
            #[cfg(not(target_arch = "wasm32"))]
            result_dialog: None,
            #[cfg(not(target_arch = "wasm32"))]
            outcome_announced: false,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
const FAILED_INSTALL_PREFIX: &str = "PhotoCraft ";
#[cfg(not(target_arch = "wasm32"))]
const FAILED_INSTALL_MIDDLE: &str = " was installed a moment ago, but the copy that is running still reports ";
#[cfg(not(target_arch = "wasm32"))]
const FAILED_INSTALL_SUFFIX: &str = ", so the installer did not replace it.";
#[cfg(not(target_arch = "wasm32"))]
const FAILED_INSTALL_MSG: &str =
    "PhotoCraft {version} was installed a moment ago, but the copy that is running still reports {running}, so the installer did not replace it.";

#[cfg(not(target_arch = "wasm32"))]
fn format_failed_install_reason(version: &str, running: &str) -> String {
    crate::i18n::fmt(FAILED_INSTALL_MSG, &[("version", version), ("running", running)])
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_failed_install_reason(reason: &str) -> Option<(&str, &str)> {
    let rest = reason.strip_prefix(FAILED_INSTALL_PREFIX)?.strip_suffix(FAILED_INSTALL_SUFFIX)?;
    let (version, running) = rest.split_once(FAILED_INSTALL_MIDDLE)?;
    (!version.is_empty() && !running.is_empty()).then_some((version, running))
}

/// Translates the loop-guard reason produced on the background `update-check` thread on the UI
/// thread, where `crate::i18n::current()` holds the active UI language (per `AGENTS.md` rule 16,
/// English is the key and translations live in `storytold/craft-i18n`). Other errors pass through.
#[cfg(not(target_arch = "wasm32"))]
fn translate_failed_install_reason(reason: &str) -> String {
    translate_failed_install_reason_with(reason, crate::i18n::t)
}

#[cfg(not(target_arch = "wasm32"))]
fn translate_failed_install_reason_with<'a>(reason: &str, translate: impl FnOnce(&'static str) -> &'a str) -> String {
    let Some((version, running)) = parse_failed_install_reason(reason) else {
        return reason.to_owned();
    };
    crate::i18n::fmt(translate(FAILED_INSTALL_MSG), &[("version", version), ("running", running)])
}

/// The `Updater`'s own check, except for a release this copy installed itself a moment ago and
/// still is not: the install did not take effect here, so offering it again would only loop
/// (update, restart, the same prompt). The check says why instead (#10477).
#[cfg(not(target_arch = "wasm32"))]
fn check_skipping_a_failed_install() -> Result<Option<craft::update::Release>, craft::update::CheckError> {
    let app = &crate::UPDATE_APP;
    let running = photocraft_engine::build_info::VERSION;
    let http = craft::update::Http::new(&format!("{}/Update", app.name))?;
    let found = craft::update::check_for_update(app, &http, running)?;
    match found {
        Some(release) if craft::update::Paths::for_app(app).is_ok_and(|paths| installed_in(&paths, &release.tag)) => {
            let version = release.tag.trim_start_matches(['v', 'V']);
            Err(format_failed_install_reason(version, running).into())
        }
        found => Ok(found),
    }
}

/// Whether the release tagged `tag` is the one this copy installed itself within the last day. The
/// marker holds the tag as GitHub published it, and releases may be tagged with or without the
/// `v` (docs/releasing.md), so `tag` matches in either form.
#[cfg(not(target_arch = "wasm32"))]
fn installed_in(paths: &craft::update::Paths, tag: &str) -> bool {
    let bare = tag.trim_start_matches(['v', 'V']);
    [bare.to_owned(), format!("v{bare}"), format!("V{bare}")]
        .into_iter()
        .any(|tag| craft::update::self_update::just_updated_to(paths, &craft::update::Release { tag, ..Default::default() }))
}

/// Help ▸ Check for Updates: starts a check whose outcome the result window shows.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn check(app: &mut PhotocraftApp, _ctx: &egui::Context, _params: Value) -> Result<Value, String> {
    let updater = app.updates_rt.updater.as_mut().ok_or_else(|| {
        if crate::os_window::stable_services_allowed() { "Update checks are not available here" } else { "Nightly updates are managed by ArtCraft Launcher" }
    })?;
    updater.check_now();
    app.ui.updates_open = true;
    status(app, &Value::Null)
}

/// `updates.status`: whether this frontend checks for updates, the running version and the
/// update check's outcome, `{"supported", "currentVersion", "result"}`. `result` is tagged by
/// `status` (camelCase): `idle`, `checking`, `upToDate`, `available` (with `release`:
/// `{version, url}`) or `failed` (with `message`). The command takes no parameters.
pub(crate) fn status(app: &PhotocraftApp, params: &Value) -> Result<Value, String> {
    // No parameters: null (Help ▸ Check for Updates) or an empty object, nothing else.
    if !(params.is_null() || params.as_object().is_some_and(serde_json::Map::is_empty)) {
        return Err("updates.status takes no parameters".into());
    }
    Ok(serde_json::json!({
        "supported": supported(app),
        "currentVersion": photocraft_engine::build_info::VERSION,
        "result": result(app),
    }))
}

/// Whether an update checker exists: not on the web, and not in a nightly the launcher manages.
#[cfg(not(target_arch = "wasm32"))]
fn supported(app: &PhotocraftApp) -> bool {
    app.updates_rt.updater.is_some()
}

#[cfg(target_arch = "wasm32")]
fn supported(_app: &PhotocraftApp) -> bool {
    false
}

/// The `Updater`'s state as `updates.status` words it. A release a check found, or the startup
/// check offered, is `available` whether or not its prompt is open (a requested check that finds
/// one leaves the updater's own status at `Idle`).
#[cfg(not(target_arch = "wasm32"))]
fn result(app: &PhotocraftApp) -> Value {
    use craft::update::updater::Status;
    use serde_json::json;
    let Some(updater) = app.updates_rt.updater.as_ref() else { return json!({"status": "idle"}) };
    let available = |release: &craft::update::Release| json!({"status": "available", "release": {"version": release.version_label(), "url": release.html_url}});
    let failed = |message: &str| json!({"status": "failed", "message": message});
    match updater.status() {
        Status::Checking => json!({"status": "checking"}),
        Status::UpToDate => json!({"status": "upToDate"}),
        Status::Updated(_) => match updater.available() {
            Some(release) => available(release),
            None => json!({"status": "upToDate"}),
        },
        Status::Failed(message) | Status::InstallFailed(message) => failed(message),
        Status::RateLimited => failed("GitHub's request limit was reached"),
        Status::Managed => failed("Updates are managed by ArtCraft Launcher"),
        Status::Off => failed("Update checks are turned off"),
        // Idle, or an update already installing or ready: the release found, if any.
        Status::Idle | Status::Installing | Status::Ready => match updater.available() {
            Some(release) => available(release),
            None => json!({"status": "idle"}),
        },
        _ => json!({"status": "idle"}),
    }
}

#[cfg(target_arch = "wasm32")]
fn result(_app: &PhotocraftApp) -> Value {
    serde_json::json!({"status": "idle"})
}

/// Update checks need a desktop install.
#[cfg(target_arch = "wasm32")]
pub(crate) fn check(_app: &mut PhotocraftApp, _ctx: &egui::Context, _params: Value) -> Result<Value, String> {
    Err("Update checks are not available here".into())
}

/// Once per pass: the check at start when the preference is on (the `Updater` runs it once per
/// launch), else only the read of the last update's outcome (also once, inside the `Updater`).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn tick(app: &mut PhotocraftApp) {
    use craft::update::updater::Status;
    let Some(updater) = app.updates_rt.updater.as_mut() else { return };
    if app.session.prefs().general.automatically_check_updates {
        updater.check_at_start();
    } else {
        updater.read_last_update();
    }
    if !app.updates_rt.outcome_announced && matches!(updater.status(), Status::Updated(_) | Status::InstallFailed(_)) {
        app.updates_rt.outcome_announced = true;
        app.ui.updates_open = true;
    }
}

/// The web build has no checker.
#[cfg(target_arch = "wasm32")]
pub(crate) fn tick(_app: &mut PhotocraftApp) {}

/// The web build has no checker.
#[cfg(target_arch = "wasm32")]
pub(crate) fn show(_app: &mut PhotocraftApp, _ctx: &egui::Context) {}

/// Drives the updater's own prompt and the check-result dialog on the framework dialog host. Runs
/// before `DialogHost::run`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn show(app: &mut PhotocraftApp, ctx: &egui::Context) {
    use craft::update::stack_dialogs::{CheckChoice, UpdateCheckDialog};
    use craft::update::updater::{Action, Status};

    // An update starts, and a ready one asks the app to close, only while no work is unsaved.
    let clean = !app.has_unsaved_work();
    let action = match app.updates_rt.updater.as_mut() {
        Some(updater) => {
            updater.tick(ctx);
            updater.run(&mut app.framework.dialogs, clean)
        }
        None => return,
    };
    match action {
        Action::None => {}
        Action::OpenUrl(url) => {
            let _ = crate::links::open(app, ctx, &url);
        }
        // The guarded close path asks about unsaved work and waits for saves; the restart helper
        // relaunches once the process exits.
        Action::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        _ => {}
    }

    // A cancelled result (the dialog withdrawn below) answers nothing.
    if let Some(choice) = app.framework.dialogs.take::<UpdateCheckDialog>().and_then(|result| result.ok()) {
        app.updates_rt.result_dialog = None;
        let Some(updater) = app.updates_rt.updater.as_mut() else { return };
        match choice {
            CheckChoice::CheckNow | CheckChoice::CheckAgain => updater.check_now(),
            CheckChoice::RestartToUpdate => updater.restart_to_update(),
            CheckChoice::Close => {
                updater.dismiss_status();
                app.ui.updates_open = false;
            }
            _ => {}
        }
    }

    // An available release shows in the updater's prompt instead of the result window.
    let Some(updater) = app.updates_rt.updater.as_ref() else { return };
    let wanted = app.ui.updates_open && *updater.status() != Status::Idle && !updater.prompt_open();
    let status = match updater.status().clone() {
        Status::Failed(reason) => Status::Failed(translate_failed_install_reason(&reason)),
        other => other,
    };
    let dialogs = &mut app.framework.dialogs;
    if wanted {
        if let Ok(id) = dialogs.open_unless_open(UpdateCheckDialog::new(photocraft_engine::build_info::VERSION)) {
            app.updates_rt.result_dialog = Some(id);
        }
        if let Some(dialog) = app.updates_rt.result_dialog.and_then(|id| dialogs.get_mut_by_id::<UpdateCheckDialog>(id)) {
            dialog.set_status(status);
        }
    } else if let Some(id) = app.updates_rt.result_dialog.take() {
        dialogs.cancel_by_id(ctx, id);
    }
}

/// The updater's installation progress or error line, for `ui.inspect`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn status_message(app: &PhotocraftApp) -> Option<String> {
    let updater = app.updates_rt.updater.as_ref()?;
    if let Some(msg) = updater.status_message() {
        return Some(translate_failed_install_reason(&msg));
    }
    match updater.status() {
        craft::update::updater::Status::Failed(reason) => Some(translate_failed_install_reason(reason)),
        _ => None,
    }
}

/// The web build has no updater, so no message.
#[cfg(target_arch = "wasm32")]
pub(crate) fn status_message(_app: &PhotocraftApp) -> Option<String> {
    None
}

/// Offers `version` as an available release, as a check at start would, for the snapshot example.
#[cfg(not(target_arch = "wasm32"))]
pub fn preview_release(app: &mut PhotocraftApp, version: &str, url: &str) {
    if app.updates_rt.updater.is_none() {
        // The snapshot harness can offer a synthetic release without enabling live checks.
        app.updates_rt.updater = stable_updater(Some(crate::os_window::identity()), || {
            let mut updater = craft::update::updater::Updater::new(&crate::UPDATE_APP, photocraft_engine::build_info::VERSION);
            updater.set_checks_enabled(false);
            updater
        });
    }
    let Some(updater) = app.updates_rt.updater.as_mut() else { return };
    updater.offer(craft::update::Release {
        tag: format!("v{version}"),
        version: craft::update::parse_version(version),
        name: format!("PhotoCraft {version}"),
        html_url: url.into(),
        ..Default::default()
    });
    app.ui.updates_open = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Services, menus};
    use photocraft_engine::Session;
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    fn app() -> Box<PhotocraftApp> {
        PhotocraftApp::new(Session::new(), Services::default())
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_ui_harness_has_no_updater_even_with_automatic_checks_on() {
        let mut app = app();
        assert!(app.session.prefs().general.automatically_check_updates);
        assert!(app.updates_rt.updater.is_none(), "a harness must not construct the desktop updater");
        tick(&mut app);
        assert!(!app.ui.updates_open);
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn manual_check_works_when_automatic_checks_are_off_and_opens_status() {
        let (started, checks) = mpsc::channel();
        let started = Mutex::new(started);
        let source: craft::update::updater::CheckSource = Arc::new(move || {
            let _ = started.lock().unwrap().send(());
            Err("offline".into())
        });
        let mut app = app();
        let ctx = app.ctx().clone();
        let command = "help.checkForUpdates";
        let menu_enabled = |app: &mut PhotocraftApp| menus::row(menus::model(app, &ctx).rows(), command).unwrap().enabled;
        app.updates_rt.updater = None;
        assert!(!menu_enabled(&mut app), "a desktop launch without an updater must keep the menu item disabled");
        assert!(menus::invoke(&mut app, &ctx, command, serde_json::json!({})).is_err());
        assert!(!app.ui.updates_open);

        app.updates_rt.updater = Some(craft::update::updater::Updater::new(&crate::UPDATE_APP, photocraft_engine::build_info::VERSION).with_source(source));
        app.session.edit_prefs(|p| p.general.automatically_check_updates = false);

        tick(&mut app);
        assert!(checks.recv_timeout(Duration::from_millis(100)).is_err(), "no automatic check while the preference is off");
        assert_eq!(*app.updates_rt.updater.as_ref().unwrap().status(), craft::update::updater::Status::Idle);

        assert!(menu_enabled(&mut app), "Help must offer a manual check with automatic checks off and no document");
        menus::invoke(&mut app, &ctx, command, serde_json::json!({})).unwrap();
        assert!(app.ui.updates_open);
        assert_ne!(*app.updates_rt.updater.as_ref().unwrap().status(), craft::update::updater::Status::Idle);
        assert!(checks.recv_timeout(Duration::from_secs(5)).is_ok(), "the manual check ran");
    }

    fn status_of(app: &PhotocraftApp) -> Value {
        status(app, &serde_json::json!({})).unwrap()
    }

    /// `updates.status` reads the checker's state: idle, checking, up to date, available and failed.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn updates_status_reports_each_outcome_of_a_check() {
        let source_for = |outcome: Result<Option<craft::update::Release>, String>| -> craft::update::updater::CheckSource {
            let outcome = Mutex::new(outcome);
            Arc::new(move || outcome.lock().unwrap().clone().map_err(Into::into))
        };
        let mut app = app();
        let release = craft::update::Release {
            tag: "v99.0.0".into(),
            version: craft::update::parse_version("99.0.0"),
            name: "PhotoCraft 99.0.0".into(),
            html_url: "https://example.invalid/release".into(),
            ..Default::default()
        };
        // An empty pins file, so the developer's launcher pins can't stand in for the injected source.
        let pins = tempfile::tempdir().unwrap();
        let pins_path = pins.path().join("pins.json");
        let updater = |source| {
            craft::update::updater::Updater::new(&crate::UPDATE_APP, photocraft_engine::build_info::VERSION)
                .with_source(source)
                .with_pins_path(pins_path.clone())
        };
        let wait_for = |app: &mut PhotocraftApp, want: &str| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                let ctx = app.ctx().clone();
                app.updates_rt.updater.as_mut().unwrap().tick(&ctx);
                let result = status_of(app)["result"].clone();
                if result["status"] == want {
                    return result;
                }
                assert!(std::time::Instant::now() < deadline, "never became {want}: {result}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };

        app.updates_rt.updater = Some(updater(source_for(Ok(None))));
        let idle = status_of(&app);
        assert_eq!((idle["supported"].clone(), idle["result"]["status"].clone()), (true.into(), "idle".into()));
        assert_eq!(idle["currentVersion"], photocraft_engine::build_info::VERSION);
        app.updates_rt.updater.as_mut().unwrap().check_now();
        assert!(matches!(status_of(&app)["result"]["status"].as_str(), Some("checking" | "upToDate")));
        wait_for(&mut app, "upToDate");

        app.updates_rt.updater = Some(updater(source_for(Err("offline".into()))));
        app.updates_rt.updater.as_mut().unwrap().check_now();
        assert_eq!(wait_for(&mut app, "failed")["message"], "offline");

        app.updates_rt.updater = Some(updater(source_for(Ok(Some(release.clone())))));
        app.updates_rt.updater.as_mut().unwrap().check_now();
        let found = wait_for(&mut app, "available");
        assert_eq!(found["release"], serde_json::json!({"version": "99.0.0", "url": "https://example.invalid/release"}));

        // After an installation finishes, `check_at_start` preserves `Status::Updated(_)` even when
        // it finds a newer release; `updates.status` still reports that newer release as `available`.
        let dir = tempfile::tempdir().unwrap();
        let paths = craft::update::Paths::under(dir.path());
        std::fs::create_dir_all(&paths.data).unwrap();
        std::fs::write(paths.data.join("self-update-done.txt"), photocraft_engine::build_info::VERSION).unwrap();
        let mut after_install = updater(source_for(Ok(Some(release)))).with_paths(paths).with_pins_path(dir.path().join("pins.json"));
        after_install.read_last_update();
        assert!(matches!(after_install.status(), craft::update::updater::Status::Updated(_)));
        app.updates_rt.updater = Some(after_install);
        assert_eq!(status_of(&app)["result"]["status"], "upToDate");

        app.updates_rt.updater.as_mut().unwrap().check_at_start();
        let found = wait_for(&mut app, "available");
        assert!(matches!(app.updates_rt.updater.as_ref().unwrap().status(), craft::update::updater::Status::Updated(_)));
        assert_eq!(found["release"], serde_json::json!({"version": "99.0.0", "url": "https://example.invalid/release"}));
    }

    #[test]
    fn updates_status_takes_no_parameters_and_without_a_checker_is_unsupported() {
        let mut app = app();
        assert!(status(&app, &serde_json::json!({"x": 1})).is_err());
        // Only no parameters (null, as Help ▸ Check for Updates sends) or an empty object pass.
        for wrong in [serde_json::json!([]), serde_json::json!("x"), serde_json::json!(1), serde_json::json!(true)] {
            assert!(status(&app, &wrong).is_err(), "{wrong} is refused");
        }
        assert!(status(&app, &Value::Null).is_ok());
        // The command id a CLI or MCP client calls reaches it, and `help.checkForUpdates` answers with the same object.
        let ctx = app.ctx().clone();
        let by_id = menus::invoke(&mut app, &ctx, "updates.status", serde_json::json!({})).unwrap();
        assert_eq!(by_id, status_of(&app));
        assert!(menus::invoke(&mut app, &ctx, "updates.status", serde_json::json!({"x": 1})).is_err());
        #[cfg(not(target_arch = "wasm32"))]
        {
            app.updates_rt.updater = None;
            let none = status_of(&app);
            assert_eq!((none["supported"].clone(), none["result"]["status"].clone()), (false.into(), "idle".into()));
            assert!(menus::invoke(&mut app, &ctx, "help.checkForUpdates", serde_json::json!({})).is_err());
        }
        let _ = &mut app;
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn updates_status_polls_through_control_while_update_dialog_is_open() {
        let mut app = app();
        let ctx = app.ctx().clone();
        let source: craft::update::updater::CheckSource = Arc::new(|| Ok(None));
        let pins = tempfile::tempdir().unwrap();
        app.updates_rt.updater = Some(
            craft::update::updater::Updater::new(&crate::UPDATE_APP, photocraft_engine::build_info::VERSION)
                .with_source(source)
                .with_pins_path(pins.path().join("pins.json")),
        );
        let call = |app: &mut PhotocraftApp, method: &str, params: Value| {
            let (req, _) = crate::control::ControlRequest::new(method, params);
            match crate::control::handle(app, &ctx, &req) {
                crate::control::Reply::Done(value) => value,
                _ => panic!("expected an immediate reply"),
            }
        };

        let started = call(&mut app, "ui.menu.invoke", serde_json::json!({"command": "help.checkForUpdates"}));
        assert_eq!(started["ok"], true, "{started}");
        assert_eq!(started["result"]["supported"], true);
        show(&mut app, &ctx);
        assert!(app.dialog_open(), "UpdateCheckDialog opens on the next pass");

        // Ordinary commands remain blocked by the modal dialog, while `updates.status` stays pollable.
        let blocked = call(&mut app, "engine.execute", serde_json::json!({"command": "select.all"}));
        assert_eq!(blocked["ok"], false, "{blocked}");

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            show(&mut app, &ctx);
            assert!(app.dialog_open());
            let exec = call(&mut app, "engine.execute", serde_json::json!({"command": "updates.status"}));
            let menu = call(&mut app, "ui.menu.invoke", serde_json::json!({"command": "updates.status"}));
            assert_eq!(exec["ok"], true, "engine.execute blocked under modal: {exec}");
            assert_eq!(menu["ok"], true, "ui.menu.invoke blocked under modal: {menu}");
            assert_eq!(exec["result"], menu["result"]);
            if exec["result"]["result"]["status"] == "upToDate" {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "never reached upToDate: {exec}");
            std::thread::sleep(Duration::from_millis(10));
        }

        // Authorization still guards `updates.status` despite the modal exemption.
        app.services.automation_command =
            Some(Box::new(|id, _| if id == "updates.status" { Err(photocraft_engine::EngineError::Other("denied by policy".into())) } else { Ok(()) }));
        let denied = call(&mut app, "engine.execute", serde_json::json!({"command": "updates.status"}));
        assert_eq!(denied["ok"], false, "{denied}");
        assert!(denied["error"].as_str().is_some_and(|e| e.contains("denied by policy")), "{denied}");
    }

    #[test]
    fn update_window_is_drivable_and_bad_state_changes_are_atomic() {
        let mut app = app();
        let ctx = app.ctx().clone();
        let call = |app: &mut PhotocraftApp, method: &str, params: Value| {
            let (req, _) = crate::control::ControlRequest::new(method, params);
            match crate::control::handle(app, &ctx, &req) {
                crate::control::Reply::Done(value) => value,
                _ => panic!("expected an immediate reply"),
            }
        };
        assert_eq!(call(&mut app, "ui.set", serde_json::json!({"updatesOpen": true}))["ok"], true);
        let inspected = call(&mut app, "ui.inspect", serde_json::json!({}));
        assert_eq!(inspected["result"]["updatesOpen"], true);
        assert_eq!(inspected["result"]["updates"]["supported"], true);
        assert_eq!(call(&mut app, "ui.set", serde_json::json!({"updatesOpen": false, "maskTarget": "bad"}))["ok"], false);
        assert!(app.ui.updates_open);
        assert_eq!(call(&mut app, "ui.set", serde_json::json!({"updatesOpen": false}))["ok"], true);
        assert!(!app.ui.updates_open);
    }

    fn paths() -> (tempfile::TempDir, craft::update::Paths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = craft::update::Paths::under(dir.path());
        (dir, paths)
    }

    /// #10477: a release this copy installed a moment ago is recognised, so the check explains the
    /// failed install instead of offering the same release again.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_release_installed_a_moment_ago_is_recognised_only_for_that_tag() {
        let (_dir, paths) = paths();
        assert!(!installed_in(&paths, "v0.18.0"), "no record");
        let marker = paths.data.join("self-update.txt");
        std::fs::create_dir_all(&paths.data).unwrap();
        let now = craft::update::now();
        std::fs::write(
            &marker,
            format!(
                "v0.18.0
{now}
"
            ),
        )
        .unwrap();
        assert!(installed_in(&paths, "v0.18.0"));
        assert!(!installed_in(&paths, "v0.19.0"), "another release is still on offer");
        std::fs::write(
            &marker,
            format!(
                "v0.18.0
{}
",
                now - 2 * 24 * 3600
            ),
        )
        .unwrap();
        assert!(!installed_in(&paths, "v0.18.0"), "a day later the record no longer blocks an install");
        std::fs::write(&marker, "garbage").unwrap();
        assert!(!installed_in(&paths, "v0.18.0"));
    }

    /// docs/releasing.md allows tags without the `v`; the marker then holds `0.18.0` while the
    /// release found is `v0.18.0`, and the loop must still be caught.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_release_with_a_bare_tag_is_recognised_whichever_way_it_is_asked_for() {
        let (_dir, paths) = paths();
        std::fs::create_dir_all(&paths.data).unwrap();
        std::fs::write(
            paths.data.join("self-update.txt"),
            format!(
                "0.18.0
{}
",
                craft::update::now()
            ),
        )
        .unwrap();
        assert!(installed_in(&paths, "v0.18.0"));
        assert!(installed_in(&paths, "0.18.0"));
        assert!(!installed_in(&paths, "v0.19.0"));
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn failed_install_reason_is_translated_and_exposed_to_ui_inspect() {
        let english = format_failed_install_reason("0.18.0", "0.17.0");
        assert_eq!(parse_failed_install_reason(&english), Some(("0.18.0", "0.17.0")));
        assert_eq!(
            translate_failed_install_reason_with(&english, |key| {
                assert_eq!(key, FAILED_INSTALL_MSG);
                "PhotoCraft {version} wurde installiert, es läuft jedoch noch {running}."
            }),
            "PhotoCraft 0.18.0 wurde installiert, es läuft jedoch noch 0.17.0."
        );
        assert_eq!(parse_failed_install_reason("network timeout"), None);
        assert_eq!(translate_failed_install_reason_with("network timeout", |_| panic!("unrelated errors must not be translated")), "network timeout");

        // End-to-end: a background check failing with the loop-guard reason surfaces through
        // `status_message` (`ui.inspect`) after `show` polls the updater on the UI thread.
        let source: craft::update::updater::CheckSource = Arc::new(move || Err(format_failed_install_reason("0.18.0", "0.17.0").into()));
        let mut app = app();
        app.updates_rt.updater = Some(craft::update::updater::Updater::new(&crate::UPDATE_APP, "0.17.0").with_source(source));
        let ctx = app.ctx().clone();
        menus::invoke(&mut app, &ctx, "help.checkForUpdates", serde_json::json!({})).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while status_message(&app).is_none() && std::time::Instant::now() < deadline {
            show(&mut app, &ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(status_message(&app).as_deref(), Some(english.as_str()));
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod profile_tests {
    use super::*;
    use crate::os_window::LaunchIdentity;
    #[test]
    fn a_nightly_never_even_constructs_the_stable_updater() {
        let calls = std::cell::Cell::new(0);
        let nightly = stable_updater(Some(LaunchIdentity::NightlyV1), || {
            calls.set(calls.get() + 1);
            42
        });
        assert_eq!(nightly, None);
        assert_eq!(calls.get(), 0, "Updater::new reads stable installed-version state");
        assert_eq!(
            stable_updater(Some(LaunchIdentity::Stable), || {
                calls.set(calls.get() + 1);
                42
            }),
            Some(42)
        );
        assert_eq!(calls.get(), 1);
    }
}
