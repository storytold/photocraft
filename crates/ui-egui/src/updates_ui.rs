//! Help ▸ Check for Updates and the check at startup, both driven by craft-update's `Updater`.

use serde_json::Value;

use crate::PhotocraftApp;

#[cfg(windows)]
type UpdateObserver = Box<dyn FnMut(&mut PhotocraftApp) -> bool>;
#[cfg(windows)]
type ExplicitOpen = std::rc::Rc<dyn Fn(&mut PhotocraftApp, String) -> Result<(), String>>;
#[cfg(windows)]
pub(crate) const OPEN_IN_UPDATED_EDITOR: &str = "help.openInUpdatedEditor";
#[cfg(windows)]
pub(crate) const REOPEN_UPDATED_EDITOR: &str = "help.reopenUpdatedEditor";

#[cfg(windows)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ReopenAction {
    #[default]
    Hidden,
    Ready,
    Requested,
    Starting,
}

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
    #[cfg(windows)]
    observer: Option<UpdateObserver>,
    #[cfg(windows)]
    explicit_open: Option<ExplicitOpen>,
    #[cfg(windows)]
    reopen: ReopenAction,
}

#[cfg(not(target_arch = "wasm32"))]
fn stable_updater<T>(identity: crate::os_window::LaunchIdentity, make: impl FnOnce() -> T) -> Option<T> {
    crate::os_window::stable_services_for(identity).then(make)
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            updater: stable_updater(crate::os_window::identity(), || {
                craft::update::updater::Updater::new(&crate::UPDATE_APP, photocraft_engine::build_info::VERSION)
            }),
            #[cfg(not(target_arch = "wasm32"))]
            result_dialog: None,
            #[cfg(not(target_arch = "wasm32"))]
            outcome_announced: false,
            #[cfg(windows)]
            observer: None,
            #[cfg(windows)]
            explicit_open: None,
            #[cfg(windows)]
            reopen: ReopenAction::Hidden,
        }
    }
}

#[cfg(windows)]
impl PhotocraftApp {
    /// Poll the desktop's current update until it finishes or requires recovery.
    pub fn observe_explicit_update(&mut self, observe: impl FnMut(&mut Self) -> bool + 'static) {
        self.updates_rt.observer = Some(Box::new(observe));
        self.ctx().request_repaint();
    }

    /// Register the ordinary desktop host's one-document open action.
    pub fn enable_explicit_update_open(&mut self, start: impl Fn(&mut Self, String) -> Result<(), String> + 'static) {
        self.updates_rt.explicit_open = Some(std::rc::Rc::new(start));
    }

    pub(crate) fn has_explicit_update_open(&self) -> bool {
        self.updates_rt.explicit_open.is_some()
    }

    pub(crate) fn can_open_in_updated_editor(&self) -> bool {
        self.has_explicit_update_open()
            && self.updates_rt.observer.is_none()
            && self.update_file_ownership.is_none()
            && !self.file_dialog_open()
            && self.stable_update_release().is_some()
    }

    /// Offer a local action only while the old source is retaining a recoverable grant.
    pub fn offer_update_reopen(&mut self, show: bool) {
        self.updates_rt.reopen = if show { ReopenAction::Ready } else { ReopenAction::Hidden };
        self.ctx().request_repaint();
    }

    /// The host consumes the user request exactly once and keeps the action disabled while starting.
    pub fn take_update_reopen_request(&mut self) -> bool {
        if self.updates_rt.reopen != ReopenAction::Requested {
            return false;
        }
        self.updates_rt.reopen = ReopenAction::Starting;
        true
    }

    pub(crate) fn update_reopen_enabled(&self) -> Option<bool> {
        (self.updates_rt.reopen != ReopenAction::Hidden).then(|| self.updates_rt.reopen == ReopenAction::Ready && !self.file_dialog_open())
    }

    /// Readiness confirms the window and its writer. Its own recovery may still be running.
    pub fn report_update_reopened(&mut self) {
        self.offer_update_reopen(false);
        update_status(self, tl!("The updated editor reopened and is restoring its saved work."));
    }

    fn stable_update_release(&self) -> Option<&craft::update::Release> {
        self.updates_rt
            .updater
            .as_ref()
            .and_then(craft::update::updater::Updater::available)
            .filter(|release| !release.prerelease && release.version.as_ref().is_some_and(|version| version.pre.is_empty()))
    }

    /// Reserve the ordinary installer before the desktop starts a side-by-side receiver.
    pub fn prepare_explicit_update(&mut self) -> Result<(craft::update::Release, craft::update::updater::InstallHold), String> {
        let release = self.stable_update_release().cloned().ok_or_else(|| tl!("No stable PhotoCraft update is available.").to_owned())?;
        let hold = self.hold_update_installer()?;
        Ok((release, hold))
    }

    /// Hold the ordinary installer for a writer decision recovered at startup.
    pub fn hold_update_installer(&mut self) -> Result<craft::update::updater::InstallHold, String> {
        self.updates_rt
            .updater
            .as_mut()
            .and_then(craft::update::updater::Updater::try_hold_installation)
            .ok_or_else(|| tl!("PhotoCraft cannot protect the updated editor while an ordinary update is pending.").to_owned())
    }

    /// Reflect the native receiver's receipt without treating queued work as an open tab.
    pub fn report_explicit_update(&mut self, outcome: crate::update_receiver::OfferOutcome) {
        use crate::update_receiver::OfferOutcome;
        let status = match outcome {
            OfferOutcome::Open => tl!("The document is open in the updated editor."),
            OfferOutcome::NotSent(reason) | OfferOutcome::Refused(reason) | OfferOutcome::Indeterminate(reason) => {
                crate::notices::error(self, reason);
                return;
            }
        };
        self.ui.status = status.into();
        self.ui.status_error = false;
    }
}

#[cfg(windows)]
pub(crate) fn pick_explicit_open(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    if app.automation_input || app.session.authorize.is_some() || app.programmatic_playback {
        return Err(tl!("Use the Help menu to choose a document for the updated editor.").into());
    }
    if !(params.is_null() || params.as_object().is_some_and(serde_json::Map::is_empty)) {
        return Err(tl!("Choose the document in the file picker.").into());
    }
    if !app.can_open_in_updated_editor() {
        return Err(tl!("The updated editor is unavailable for this open.").into());
    }
    app.pick_update_document()
}

#[cfg(windows)]
pub(crate) fn start_explicit_open(app: &mut PhotocraftApp, path: String) -> Result<Value, String> {
    if !app.can_open_in_updated_editor() {
        return Err(tl!("The updated editor is unavailable for this open.").into());
    }
    if let Some(existing) = app.reveal_existing_open(&path) {
        use crate::file_open::ExistingOpen;
        let target = app.stable_update_release().and_then(|release| release.version.as_ref()).map(ToString::to_string);
        let Some(target) = target else {
            return Err(tl!("The updated editor is unavailable for this open.").into());
        };
        let reason = match existing {
            ExistingOpen::Document if app.session.active().is_some_and(|document| document.is_dirty()) => {
                tl!("This tab has unsaved edits. The handoff opens closed files only.")
            }
            ExistingOpen::Document => tl!("This handoff can only open files that are closed in the current editor."),
            ExistingOpen::Pending => tl!("The file is already opening in the current editor."),
        };
        let message = crate::i18n::fmt(
            tl!("{document} will stay in PhotoCraft {current}. It could not move to PhotoCraft {target}. {reason}"),
            &[
                ("document", &crate::file_open::display_name(&path)),
                ("current", photocraft_engine::build_info::VERSION),
                ("target", &target),
                ("reason", reason),
            ],
        );
        craft::ui::runtime::access::announce(app.ctx(), message.clone(), craft::ui::runtime::access::Politeness::Polite);
        crate::dialogs::alerts::alert(app, message.clone());
        return Err(message);
    }
    let start = app.updates_rt.explicit_open.clone().ok_or("the desktop update host is unavailable")?;
    start(app, path)?;
    update_status(app, tl!("Starting the updated editor."));
    Ok(serde_json::json!({"status": "starting"}))
}

#[cfg(windows)]
pub(crate) fn reopen_updated_editor(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    if app.automation_input || app.session.authorize.is_some() || app.programmatic_playback {
        return Err(tl!("Use the Help menu to reopen the updated editor.").into());
    }
    if !(params.is_null() || params.as_object().is_some_and(serde_json::Map::is_empty)) || app.update_reopen_enabled() != Some(true) {
        return Err(tl!("The updated editor is unavailable to reopen.").into());
    }
    app.updates_rt.reopen = ReopenAction::Requested;
    app.ctx().request_repaint();
    update_status(app, tl!("Reopening the updated editor."));
    Ok(serde_json::json!({"status": "starting"}))
}

#[cfg(windows)]
fn update_status(app: &mut PhotocraftApp, message: &str) {
    craft::ui::runtime::access::announce(app.ctx(), message.to_owned(), craft::ui::runtime::access::Politeness::Polite);
    app.ui.status = message.into();
    app.ui.status_error = false;
}

/// Help ▸ Check for Updates: starts a check whose outcome the result window shows.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn check(app: &mut PhotocraftApp, _ctx: &egui::Context, _params: Value) -> Result<Value, String> {
    let updater = app.updates_rt.updater.as_mut().ok_or("Nightly updates are managed by ArtCraft Launcher")?;
    updater.check_now();
    app.ui.updates_open = true;
    Ok(serde_json::json!({"status": "checking"}))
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
    #[cfg(windows)]
    if let Some(mut observe) = app.updates_rt.observer.take()
        && observe(app)
    {
        app.updates_rt.observer = Some(observe);
    }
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
    let status = updater.status().clone();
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
    app.updates_rt.updater.as_ref()?.status_message()
}

/// The web build has no updater, so no message.
#[cfg(target_arch = "wasm32")]
pub(crate) fn status_message(_app: &PhotocraftApp) -> Option<String> {
    None
}

/// Offers `version` as an available release, as a check at start would, for the snapshot example.
#[cfg(not(target_arch = "wasm32"))]
pub fn preview_release(app: &mut PhotocraftApp, version: &str, url: &str) {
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

    #[cfg(windows)]
    #[test]
    fn the_explicit_help_action_requires_a_host_release_and_local_picker() {
        let mut app = app();
        assert!(!app.can_open_in_updated_editor());
        app.enable_explicit_update_open(|_, _| panic!("the desktop launcher ran without a picker"));
        assert!(!app.can_open_in_updated_editor());
        let context = app.ctx().clone();
        preview_release(&mut app, "99.0.0", "https://example.invalid");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !app.can_open_in_updated_editor() {
            assert!(std::time::Instant::now() < deadline, "the updater did not publish the inspected release");
            app.updates_rt.updater.as_mut().expect("the stable editor has an updater").tick(&context);
            std::thread::sleep(Duration::from_millis(5));
        }
        let result = menus::invoke(&mut app, &context, OPEN_IN_UPDATED_EDITOR, serde_json::json!({"path": "ordinary.pcraft"}));
        assert!(result.is_err());
        assert!(!app.file_dialog_open());
        app.observe_explicit_update(|_| true);
        assert!(!app.can_open_in_updated_editor());
    }

    #[cfg(windows)]
    #[test]
    fn a_dirty_open_tab_stays_editable_when_the_updated_editor_cannot_take_it() {
        use egui::accesskit::Role;
        use egui_kittest::{
            Harness,
            kittest::{NodeT, Queryable},
        };

        let mut app = app();
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("untouched.pcraft");
        app.run("file.new", serde_json::json!({"width": 32, "height": 32})).unwrap();
        let original = photocraft_format::save_to_bytes(&app.session.active().unwrap().doc, &Default::default()).unwrap();
        std::fs::write(&path, &original).unwrap();
        let path = path.to_str().unwrap();
        app.session.saved_to(path.into());
        app.run("layer.new.layer", serde_json::json!({})).unwrap();
        let document = app.session.active().unwrap();
        let (id, revision) = (document.doc.id, document.revision);
        assert!(document.is_dirty());

        let offered = std::rc::Rc::new(std::cell::RefCell::new(None));
        let observed = offered.clone();
        app.enable_explicit_update_open(move |_, path| {
            observed.replace(Some(path));
            Ok(())
        });
        preview_release(&mut app, "99.0.0", "https://example.invalid");
        let ctx = app.ctx().clone();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !app.can_open_in_updated_editor() {
            assert!(std::time::Instant::now() < deadline, "the updater did not publish the inspected release");
            app.updates_rt.updater.as_mut().unwrap().tick(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }

        let refusal = start_explicit_open(&mut app, path.into()).unwrap_err();
        assert!(refusal.contains("untouched.pcraft") && refusal.contains("unsaved edits"));
        assert!(refusal.contains(photocraft_engine::build_info::VERSION) && refusal.contains("99.0.0"));
        assert!(offered.borrow().is_none(), "a refused tab must never reach the host");
        let document = app.session.active().unwrap();
        assert_eq!((document.doc.id, document.revision), (id, revision));
        assert_eq!(std::fs::read(path).unwrap(), original);

        crate::theme::install_fonts(&ctx);
        crate::theme::apply(&ctx, &crate::theme::AppTheme::pro());
        let mut harness = Harness::builder()
            .with_context(ctx)
            .with_size(egui::vec2(640.0, 480.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        harness.run_steps(4);
        let alert = harness.get_by_role(Role::AlertDialog);
        assert_eq!(alert.accesskit_node().description().as_deref(), Some(refusal.as_str()));
        harness.key_press(egui::Key::Escape);
        harness.run_steps(4);
        assert!(harness.query_all_by_role(Role::AlertDialog).next().is_none());

        let app = harness.state_mut();
        app.run("layer.new.layer", serde_json::json!({})).unwrap();
        let document = app.session.active().unwrap();
        assert_eq!(document.doc.id, id);
        assert!(document.is_dirty() && document.revision != revision);

        let other = fixture.path().join("unopened.pcraft");
        std::fs::write(&other, &original).unwrap();
        let other = other.to_string_lossy().into_owned();
        start_explicit_open(app, other.clone()).unwrap();
        assert_eq!(offered.borrow().as_deref(), Some(other.as_str()));
    }

    #[cfg(windows)]
    #[test]
    fn reopening_uses_the_retained_grant_and_accepts_one_local_request() {
        let mut app = app();
        let context = app.ctx().clone();
        assert!(menus::invoke(&mut app, &context, REOPEN_UPDATED_EDITOR, Value::Null).is_err());
        app.offer_update_reopen(true);
        assert!(menus::invoke(&mut app, &context, REOPEN_UPDATED_EDITOR, serde_json::json!({"path": "another.pcraft"})).is_err());
        app.programmatic_playback = true;
        assert!(menus::invoke(&mut app, &context, REOPEN_UPDATED_EDITOR, Value::Null).is_err());
        app.programmatic_playback = false;
        assert!(menus::invoke(&mut app, &context, REOPEN_UPDATED_EDITOR, Value::Null).is_ok());
        assert!(menus::invoke(&mut app, &context, REOPEN_UPDATED_EDITOR, Value::Null).is_err());
        assert!(app.take_update_reopen_request());
        assert!(!app.take_update_reopen_request());
        assert_eq!(app.update_reopen_enabled(), Some(false));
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
        app.updates_rt.updater = Some(craft::update::updater::Updater::new(&crate::UPDATE_APP, photocraft_engine::build_info::VERSION).with_source(source));
        app.session.edit_prefs(|p| p.general.automatically_check_updates = false);

        tick(&mut app);
        assert!(checks.recv_timeout(Duration::from_millis(100)).is_err(), "no automatic check while the preference is off");
        assert_eq!(*app.updates_rt.updater.as_ref().unwrap().status(), craft::update::updater::Status::Idle);

        let ctx = app.ctx().clone();
        menus::invoke(&mut app, &ctx, "help.checkForUpdates", serde_json::json!({})).unwrap();
        assert!(app.ui.updates_open);
        assert_ne!(*app.updates_rt.updater.as_ref().unwrap().status(), craft::update::updater::Status::Idle);
        assert!(checks.recv_timeout(Duration::from_secs(5)).is_ok(), "the manual check ran");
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
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod profile_tests {
    use super::*;
    use crate::os_window::LaunchIdentity;
    #[test]
    fn a_nightly_never_even_constructs_the_stable_updater() {
        let calls = std::cell::Cell::new(0);
        let nightly = stable_updater(LaunchIdentity::NightlyV1, || {
            calls.set(calls.get() + 1);
            42
        });
        assert_eq!(nightly, None);
        assert_eq!(calls.get(), 0, "Updater::new reads stable installed-version state");
        assert_eq!(
            stable_updater(LaunchIdentity::Stable, || {
                calls.set(calls.get() + 1);
                42
            }),
            Some(42)
        );
        assert_eq!(calls.get(), 1);
    }
}
