//! Help ▸ Check for Updates and the check at startup, both driven by craft-update's `Updater`.

use serde_json::Value;

use crate::PhotocraftApp;
#[cfg(windows)]
use crate::{
    dialogs::alerts,
    update_file_ownership::{SavedUpdateDocument, UpdateSaveRequest},
};

#[cfg(windows)]
mod new_document_route;
#[cfg(windows)]
use new_document_route::{IncomingNewDocuments, NewDocumentRoute};

#[cfg(windows)]
type UpdateObserver = Box<dyn FnMut(&mut PhotocraftApp) -> bool>;
#[cfg(windows)]
type ExplicitOpen = std::rc::Rc<dyn Fn(&mut PhotocraftApp, ExplicitUpdateOpen) -> Result<(), String>>;
#[cfg(windows)]
type SessionUpdate = std::rc::Rc<dyn Fn(&mut PhotocraftApp, craft::update::Release) -> Result<(), String>>;
/// The file picker can choose a separate file or, with explicit consent, a saved source tab.
#[cfg(windows)]
pub enum ExplicitUpdateOpen {
    File(String),
    Saved(SavedUpdateDocument),
    Save(UpdateSaveRequest),
}

#[cfg(windows)]
impl ExplicitUpdateOpen {
    pub fn path(&self) -> &str {
        match self {
            Self::File(path) => path,
            Self::Saved(saved) => saved.path(),
            Self::Save(save) => save.path(),
        }
    }

    fn still_matches(&self, app: &PhotocraftApp) -> bool {
        match self {
            Self::File(_) => false,
            Self::Saved(saved) => saved.still_matches(app),
            Self::Save(save) => save.still_matches(app),
        }
    }
}
#[cfg(windows)]
pub(crate) const OPEN_IN_UPDATED_EDITOR: &str = "help.openInUpdatedEditor";
#[cfg(windows)]
pub(crate) const SAVE_AS_IN_UPDATED_EDITOR: &str = "help.saveAsInUpdatedEditor";
#[cfg(windows)]
pub(crate) const REOPEN_UPDATED_EDITOR: &str = "help.reopenUpdatedEditor";

/// The version that owns the displayed document, the ordinary new-document editor, and a stable
/// release found by the updater. Finding a release does not change the ordinary launch route.
#[cfg(windows)]
#[derive(Hash)]
pub(crate) struct EditorVersions<'a> {
    pub editing: Option<&'static str>,
    pub new_documents: Option<&'a str>,
    pub unavailable_new_documents: Option<&'a str>,
    pub available: Option<&'a craft::update::Version>,
}

#[cfg(windows)]
impl EditorVersions<'_> {
    pub(crate) fn new_document_label(&self) -> Option<String> {
        if let Some(version) = self.unavailable_new_documents {
            return Some(crate::i18n::fmt(tl!("New documents {version} unavailable"), &[("version", version)]));
        }
        self.new_documents.map(|version| crate::i18n::fmt(tl!("New documents {version}"), &[("version", version)]))
    }
}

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
    session_update: Option<SessionUpdate>,
    #[cfg(windows)]
    #[cfg(windows)]
    #[cfg(windows)]
    #[cfg(windows)]
    live_file: Option<(String, ExplicitOpen)>,
    #[cfg(windows)]
    live_file_observer: Option<UpdateObserver>,
    #[cfg(windows)]
    session_update_stop: Option<std::sync::Arc<craft::update::Stop>>,
    #[cfg(windows)]
    reopen: ReopenAction,
    #[cfg(windows)]
    new_document_route: Option<NewDocumentRoute>,
    #[cfg(windows)]
    updated_editor_new_requests: Option<IncomingNewDocuments>,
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
            session_update: None,
            #[cfg(windows)]
            #[cfg(windows)]
            #[cfg(windows)]
            #[cfg(windows)]
            live_file: None,
            #[cfg(windows)]
            live_file_observer: None,
            #[cfg(windows)]
            session_update_stop: None,
            #[cfg(windows)]
            reopen: ReopenAction::Hidden,
            #[cfg(windows)]
            new_document_route: None,
            #[cfg(windows)]
            updated_editor_new_requests: None,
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

    /// Keep the user able to stop preparation while the current editor is still usable.
    pub fn observe_session_update(&mut self, stop: std::sync::Arc<craft::update::Stop>, mut observe: impl FnMut(&mut Self) -> bool + 'static) {
        self.updates_rt.session_update_stop = Some(stop);
        self.observe_explicit_update(move |app| {
            let active = observe(app);
            if !active {
                app.end_session_update_cancellation();
            }
            active
        });
    }

    pub(crate) fn session_update_can_cancel(&self) -> bool {
        self.updates_rt.session_update_stop.is_some()
    }

    pub(crate) fn cancel_session_update(&mut self) {
        if let Some(stop) = self.updates_rt.session_update_stop.take() {
            stop.cancel();
            update_status(self, tl!("Cancelling the PhotoCraft update."));
            self.ctx().request_repaint();
        }
    }

    /// The desktop calls this when a writer grant may have reached disk.
    pub fn end_session_update_cancellation(&mut self) {
        self.updates_rt.session_update_stop = None;
    }

    pub(crate) fn poll_update_observer(&mut self) {
        if let Some(mut observe) = self.updates_rt.observer.take()
            && observe(self)
        {
            self.updates_rt.observer = Some(observe);
        }
        if let Some(mut observe) = self.updates_rt.live_file_observer.take()
            && observe(self)
        {
            self.updates_rt.live_file_observer = Some(observe);
        }
    }

    pub fn observe_live_file(&mut self, observe: impl FnMut(&mut Self) -> bool + 'static) {
        self.updates_rt.live_file_observer = Some(Box::new(observe));
        self.ctx().request_repaint();
    }

    pub fn enable_live_file(&mut self, version: String, start: impl Fn(&mut Self, ExplicitUpdateOpen) -> Result<(), String> + 'static) {
        self.updates_rt.live_file = Some((version, std::rc::Rc::new(start)));
    }

    fn live_file(&self) -> Option<&(String, ExplicitOpen)> {
        self.updates_rt.live_file.as_ref().filter(|(version, _)| self.live_choice_available(version))
    }

    fn live_choice_available(&self, version: &str) -> bool {
        !self.file_dialog_open()
            && self.updates_rt.live_file_observer.is_none()
            && self.updates_rt.new_document_route.as_ref().is_some_and(|route| route.is_live_for(version))
    }

    fn update_file_version(&self) -> Option<String> {
        if let Some((version, _)) = self.live_file() {
            return Some(version.clone());
        }
        self.stable_update_release().and_then(|release| release.version.as_ref()).map(ToString::to_string)
    }

    /// Register the ordinary desktop host's one-document open action.
    pub fn enable_explicit_update_open(&mut self, start: impl Fn(&mut Self, ExplicitUpdateOpen) -> Result<(), String> + 'static) {
        self.updates_rt.explicit_open = Some(std::rc::Rc::new(start));
    }

    /// Register the stable desktop host's whole-session update path.
    pub fn enable_session_update(&mut self, start: impl Fn(&mut Self, craft::update::Release) -> Result<(), String> + 'static) {
        self.updates_rt.session_update = Some(std::rc::Rc::new(start));
    }

    /// Surface progress or a refusal from the host through the existing status UI.
    pub fn report_session_update(&mut self, result: Result<&str, String>) {
        match result {
            Ok(message) => update_status(self, message),
            Err(error) => crate::notices::error(self, error),
        }
    }

    pub(crate) fn has_explicit_update_open(&self) -> bool {
        self.updates_rt.explicit_open.is_some()
    }

    pub(crate) fn editor_versions(&self, has_document: bool) -> EditorVersions<'_> {
        let local = self.has_explicit_update_open();
        let current = photocraft_engine::build_info::VERSION;
        EditorVersions {
            editing: (has_document && (local || self.update_file_ownership.is_some())).then_some(current),
            new_documents: match &self.updates_rt.new_document_route {
                Some(route) => route.connected_version(),
                None => (local
                    || self.active_session_recovery.is_some()
                    || self.update_file_ownership.as_ref().is_some_and(crate::update_file_ownership::UpdateFileOwnership::receives_only_new_documents))
                .then_some(current),
            },
            unavailable_new_documents: self.updates_rt.new_document_route.as_ref().and_then(NewDocumentRoute::unavailable_version),
            available: if local { self.stable_update_release().and_then(|release| release.version.as_ref()) } else { None },
        }
    }

    pub(crate) fn can_open_in_updated_editor(&self) -> bool {
        self.live_file().is_some() || self.can_launch_another_editor()
    }

    fn can_launch_another_editor(&self) -> bool {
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

    pub(super) fn request_default_editor_for_new_document(&mut self) -> Result<(), String> {
        match self.updates_rt.reopen {
            ReopenAction::Ready => {
                reopen_updated_editor(self, &Value::Null)?;
                Ok(())
            }
            ReopenAction::Requested | ReopenAction::Starting => Ok(()),
            ReopenAction::Hidden => Err(tl!("The updated editor is unavailable for new documents.").into()),
        }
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

    /// Readiness confirms the window and its writer.
    pub fn report_update_reopened(&mut self) {
        self.offer_update_reopen(false);
        update_status(self, tl!("The updated editor reopened."));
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

    pub fn report_update_source_tab_retained(&mut self) {
        update_status(self, tl!("The saved file opened in updated PhotoCraft. The original tab is still open."));
    }
}

#[cfg(windows)]
pub(crate) fn pick_explicit_open(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    require_update_picker(app, params)?;
    app.pick_update_document()
}

#[cfg(windows)]
pub(crate) fn pick_explicit_save_as(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    require_update_picker(app, params)?;
    let document = app.active_doc_id()?;
    pick_explicit_save_as_for(app, document)
}

#[cfg(windows)]
fn pick_explicit_save_as_for(app: &mut PhotocraftApp, document: crate::DocId) -> Result<Value, String> {
    let state = app.session.documents().iter().find(|state| state.doc.id == document).ok_or_else(|| tl!("Open a document first.").to_owned())?;
    let tab = state.open_tab_id();
    let revision = state.revision;
    let original = state.path.clone();
    let suggested = std::path::PathBuf::from(state.path.as_deref().unwrap_or(&state.doc.name));
    app.pick_update_save_as(&suggested, move |app, path| {
        let request = ExplicitUpdateOpen::Save(app.update_save_as_request(document, tab, revision, original, path)?);
        ask_update_open_consent(app, request, tl!("Save As and Open in Updated PhotoCraft"), tl!("Save As and Open"))
    })
}

#[cfg(windows)]
fn require_update_picker(app: &PhotocraftApp, params: &Value) -> Result<(), String> {
    if app.automation_input || app.session.authorize.is_some() || app.programmatic_playback {
        return Err(tl!("Use the Help menu to choose a document for the updated editor.").into());
    }
    if !(params.is_null() || params.as_object().is_some_and(serde_json::Map::is_empty)) {
        return Err(tl!("Choose the document in the file picker.").into());
    }
    if !app.can_open_in_updated_editor() {
        return Err(tl!("The updated editor is unavailable for this open.").into());
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn start_explicit_open(app: &mut PhotocraftApp, path: String) -> Result<Value, String> {
    if !app.can_open_in_updated_editor() {
        return Err(tl!("The updated editor is unavailable for this open.").into());
    }
    if let Some((document, dirty)) =
        app.session.documents().iter().find(|state| state.path.as_deref() == Some(path.as_str())).map(|state| (state.doc.id, state.is_dirty()))
    {
        if dirty {
            return pick_explicit_save_as_for(app, document);
        }
        let request = ExplicitUpdateOpen::Saved(app.saved_update_document(document)?);
        return ask_update_open_consent(app, request, tl!("Open Saved Document in Updated PhotoCraft"), tl!("Open Saved Document"));
    }
    if let Some(existing) = app.reveal_existing_open(&path) {
        use crate::file_open::ExistingOpen;
        let target = app.update_file_version();
        let Some(target) = target else {
            return Err(tl!("The updated editor is unavailable for this open.").into());
        };
        let reason = match existing {
            ExistingOpen::Document if app.session.active().is_some_and(|document| document.is_dirty()) => {
                tl!("This selection could not verify the tab with unsaved edits. Choose Save As and Open from that tab.")
            }
            ExistingOpen::Document => tl!("This selection could not be matched to a verified open tab."),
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
    launch_explicit_open(app, ExplicitUpdateOpen::File(path))
}

#[cfg(windows)]
fn ask_update_open_consent(app: &mut PhotocraftApp, request: ExplicitUpdateOpen, title: &'static str, proceed: &'static str) -> Result<Value, String> {
    use craft::ui::dialog::{PromptChoice, StandardPrompt};

    let version = app.update_file_version().ok_or_else(|| tl!("The updated editor is unavailable for this open.").to_owned())?;
    let message = crate::i18n::fmt(
        tl!("Open {document} in PhotoCraft {target} as a fresh session?"),
        &[("document", &crate::file_open::display_name(request.path())), ("target", &version)],
    );
    let warning = crate::i18n::fmt(
        tl!(
            "The new tab starts without this tab's undo and redo history, tool state, and view settings. PhotoCraft {current} will close this tab only after the updated editor opens the saved file."
        ),
        &[("current", photocraft_engine::build_info::VERSION)],
    );
    let prompt = StandardPrompt::custom(message)
        .title(title)
        .paragraph(warning)
        .button(PromptChoice::Proceed, proceed)
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .default_choice(PromptChoice::Cancel)
        .tag(UpdateFileConsent { request, version });
    let dialog = alerts::open_prompt(app, prompt).map_err(|_| tl!("Answer the current prompt before opening in updated PhotoCraft.").to_owned())?;
    Ok(serde_json::json!({"dialog": dialog.value(), "confirmationPending": true}))
}

#[cfg(windows)]
pub(crate) struct UpdateFileConsent {
    request: ExplicitUpdateOpen,
    version: String,
}

#[cfg(windows)]
pub(crate) fn answer_saved_update_open(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut craft::ui::dialog::PromptAnswer) -> bool {
    let Some(UpdateFileConsent { request, version }) = answer.take_tag::<UpdateFileConsent>() else { return false };
    if answer.choice == craft::ui::dialog::PromptChoice::Proceed {
        let result = if app.automation_input || app.session.authorize.is_some() || app.programmatic_playback {
            Err(tl!("Confirm this open in PhotoCraft.").into())
        } else if app.update_file_version().as_deref() != Some(version.as_str()) {
            Err(tl!("The updated editor changed. This tab stayed in the current editor. Start the open again.").into())
        } else if !request.still_matches(app) {
            Err(tl!("The document changed. Start the open again from the current tab.").into())
        } else {
            launch_explicit_open(app, request)
        };
        alerts::report(app, result);
    }
    true
}

#[cfg(windows)]
fn launch_explicit_open(app: &mut PhotocraftApp, request: ExplicitUpdateOpen) -> Result<Value, String> {
    if !app.can_open_in_updated_editor() {
        return Err(tl!("The updated editor is unavailable for this open.").into());
    }
    if let Some((_, start)) = app.live_file().cloned() {
        start(app, request)?;
        update_status(app, tl!("Sending the file to the updated editor."));
    } else {
        let start = app.updates_rt.explicit_open.clone().ok_or("the desktop update host is unavailable")?;
        start(app, request)?;
        update_status(app, tl!("Starting the updated editor."));
    }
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
    {
        app.poll_update_observer();
        if app.source_handoff_is_fenced() {
            return;
        }
        app.poll_new_document_route();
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

    let Some(updater) = app.updates_rt.updater.as_mut() else { return };
    updater.tick(ctx);
    #[cfg(windows)]
    take_session_update_request(app);

    let clean = !app.has_unsaved_work();
    let Some(updater) = app.updates_rt.updater.as_mut() else { return };
    let action = updater.run(&mut app.framework.dialogs, clean);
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

#[cfg(windows)]
fn take_session_update_request(app: &mut PhotocraftApp) {
    use craft::update::{
        pins::{Choice, Pins},
        stack_dialogs::UpdatePromptDialog,
        updater::Status,
    };

    let Some(start) = app.updates_rt.session_update.clone() else { return };
    let Some(updater) = app.updates_rt.updater.as_ref() else { return };
    // Leave an ordinary restart in charge once the installer has started. An
    // empty editor can take that same path without transferring a session.
    if app.session.documents().is_empty() || updater.is_installing() || *updater.status() == Status::Ready {
        return;
    }
    let Some(release) = app.stable_update_release().cloned() else { return };
    let Some(prompt) = app.framework.dialogs.get_mut::<UpdatePromptDialog>() else { return };
    if prompt.release() != &release || !prompt.take_update_request() {
        return;
    }
    prompt.withdraw();
    if app.updates_rt.observer.is_some() {
        app.report_session_update(Err(tl!("A PhotoCraft update is already running.").into()));
    } else if Pins::load_default().choice(crate::UPDATE_APP.id) != Choice::Stable {
        app.report_session_update(Err(tl!("The launcher now manages PhotoCraft's version.").into()));
    } else if let Err(error) = start(app, release) {
        app.report_session_update(Err(error));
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
    fn the_status_bar_can_cancel_before_the_source_is_frozen() {
        use egui_kittest::{Harness, kittest::Queryable};

        let mut editor = app();
        let stop = Arc::new(craft::update::Stop::default());
        editor.observe_session_update(stop.clone(), |_| true);
        assert!(!editor.source_handoff_is_fenced());

        let mut harness = Harness::new_ui(move |ui| crate::panels::status_bar::status_bar(&mut editor, ui));
        harness.run();
        assert!(stop.check().is_ok());
        harness.get_by_label("Cancel update").click();
        harness.run();
        assert!(stop.check().is_err());
        assert!(harness.query_by_label("Cancel update").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn update_prompt_acceptance_offers_the_exact_release_once() {
        use craft::update::stack_dialogs::UpdatePromptDialog;
        use egui_kittest::kittest::Queryable;

        let profile = tempfile::tempdir().unwrap();
        let mut app = app();
        app.updates_rt.updater = Some(
            craft::update::updater::Updater::new(&crate::UPDATE_APP, photocraft_engine::build_info::VERSION)
                .with_paths(craft::update::Paths::under(profile.path()))
                .with_pins_path(profile.path().join("versions.json")),
        );
        app.session.execute("file.new", serde_json::json!({"name":"Synthetic update fixture", "width":8, "height":8})).unwrap();
        let (send, received) = mpsc::channel();
        app.enable_session_update(move |_, release| {
            send.send(release).unwrap();
            Ok(())
        });
        preview_release(&mut app, "99.0.0", "https://example.invalid");
        let context = app.ctx().clone();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let release = loop {
            if let Some(release) = app.stable_update_release() {
                break release.clone();
            }
            assert!(std::time::Instant::now() < deadline);
            app.updates_rt.updater.as_mut().unwrap().tick(&context);
            std::thread::sleep(Duration::from_millis(5));
        };
        // The test binary is not an installable Windows package. Render the
        // same SDK prompt with the self-update button explicitly visible.
        app.framework.dialogs.open(UpdatePromptDialog::new(release.clone(), photocraft_engine::build_info::VERSION, true));
        let mut ui = egui_kittest::Harness::builder().with_context(context).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
            |ui, app: &mut Box<PhotocraftApp>| {
                take_session_update_request(app);
                app.framework.dialogs.run(ui);
            },
            app,
        );
        assert!(received.try_recv().is_err());
        ui.get_by_label("Update and Restart").click();
        ui.run();
        assert_eq!(received.try_recv().unwrap(), release);
        ui.run();
        assert!(received.try_recv().is_err());
    }

    #[cfg(windows)]
    #[test]
    fn the_explicit_help_action_requires_a_host_release_and_local_picker() {
        let mut app = app();
        let profile = tempfile::tempdir().unwrap();
        app.updates_rt.updater = Some(
            craft::update::updater::Updater::new(&crate::UPDATE_APP, photocraft_engine::build_info::VERSION)
                .with_paths(craft::update::Paths::under(profile.path()))
                .with_pins_path(profile.path().join("versions.json")),
        );
        assert!(!app.can_open_in_updated_editor());
        assert!(app.editor_versions(true).editing.is_none());
        app.enable_explicit_update_open(|_, _| panic!("the desktop launcher ran without a picker"));
        assert!(!app.can_open_in_updated_editor());
        assert!(app.editor_versions(false).editing.is_none());
        let context = app.ctx().clone();
        preview_release(&mut app, "99.0.0", "https://example.invalid");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !app.can_open_in_updated_editor() {
            assert!(std::time::Instant::now() < deadline, "the updater did not publish the inspected release");
            app.updates_rt.updater.as_mut().expect("the stable editor has an updater").tick(&context);
            std::thread::sleep(Duration::from_millis(5));
        }
        let versions = app.editor_versions(true);
        assert_eq!(versions.editing, Some(photocraft_engine::build_info::VERSION));
        assert_eq!(versions.new_documents, versions.editing);
        assert_eq!(versions.available.map(ToString::to_string).as_deref(), Some("99.0.0"));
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
        app.enable_explicit_update_open(move |_, request| {
            observed.replace(Some(request.path().to_owned()));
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

        let alternate_path = format!("{}/./untouched.pcraft", fixture.path().display());
        let refusal = start_explicit_open(&mut app, alternate_path).unwrap_err();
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
    fn the_status_bar_exposes_editing_and_new_document_versions_when_the_host_joins() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable as _;

        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().to_owned();
        let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(32).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut session = Session::new();
            session.edit_prefs(|prefs| prefs.general.automatically_check_updates = false);
            session.execute("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Services::default());
            app.updates_rt.updater = Some(
                craft::update::updater::Updater::new(&crate::UPDATE_APP, photocraft_engine::build_info::VERSION)
                    .with_paths(craft::update::Paths::under(&root))
                    .with_pins_path(root.join("versions.json")),
            );
            app
        });

        let version = photocraft_engine::build_info::VERSION;
        let editing = format!("Editing {version}");
        let default = format!("New documents {version}");
        h.run_steps(4);
        assert!(h.query_by_label(&editing).is_none());
        assert!(h.query_by_label(&default).is_none());

        h.state_mut().enable_explicit_update_open(|_, _| panic!("a status readout must not start an update"));
        h.run_steps(4);
        assert!(h.query_by_label(&editing).is_some());
        assert!(h.query_by_label(&default).is_some());
        let app = h.state();
        let inspected = crate::control::inspect(app, app.ctx());
        let versions = &inspected["updates"]["versions"];
        assert_eq!(versions["editing"], version);
        assert_eq!(versions["newDocuments"], version);
        assert!(versions["availableVersion"].is_null());
    }

    #[cfg(windows)]
    fn proceed_with_saved_update(app: &mut PhotocraftApp, context: &egui::Context, prompt: craft::ui::dialog::DialogId) {
        use craft::ui::dialog::{PromptChoice, StandardPrompt};

        app.framework.dialogs.get_mut_by_id::<StandardPrompt>(prompt).unwrap().set_choice(PromptChoice::Proceed);
        assert!(app.framework.dialogs.confirm_by_id(context, prompt));
        crate::dialogs::take_results(app, context);
    }

    #[cfg(windows)]
    #[test]
    fn consent_to_a_running_editor_cannot_move_to_a_different_version() {
        use std::{cell::Cell, rc::Rc};

        let mut app = PhotocraftApp::new(Session::new(), Services::default());
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("saved.pcraft");
        let document =
            photocraft_doc::Document::new("Saved", photocraft_geom::Size::new(8, 8), photocraft_doc::ColorMode::Rgb, photocraft_color::SampleType::U8);
        std::fs::write(&path, photocraft_format::save_to_bytes(&document, &Default::default()).unwrap()).unwrap();
        let identity = photocraft_io::FileIdentity::of_path(&path).unwrap();
        let path = path.to_str().unwrap().to_owned();
        app.session.add_document(document, Some(path.clone()));
        app.session.active_mut().unwrap().opened_file = Some(photocraft_engine::jobs::OpenedFile { path: path.clone(), identity, content_digest: None });
        let launched = Rc::new(Cell::new(0));
        let install = |app: &mut PhotocraftApp, version: &str| {
            let captured = launched.clone();
            app.enable_live_file(version.into(), move |_, request| {
                assert!(matches!(request, ExplicitUpdateOpen::Saved(_)));
                captured.set(captured.get() + 1);
                Ok(())
            });
            let (route, _new) = mpsc::sync_channel(1);
            app.bind_update_new_document_route(version.into(), route);
        };
        let ctx = app.ctx().clone();
        install(&mut app, "99.0.1");
        start_explicit_open(&mut app, path.clone()).unwrap();
        let prompt = alerts::prompt_tagged::<UpdateFileConsent>(&app).unwrap();
        assert!(crate::dialogs::confirm(&mut app, &ctx, prompt).is_err());
        install(&mut app, "99.0.2");
        proceed_with_saved_update(&mut app, &ctx, prompt);
        assert_eq!(launched.get(), 0);

        start_explicit_open(&mut app, path).unwrap();
        let prompt = alerts::prompt_tagged::<UpdateFileConsent>(&app).unwrap();
        proceed_with_saved_update(&mut app, &ctx, prompt);
        assert_eq!(launched.get(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn a_saved_tab_offer_requires_local_assent_for_the_current_revision() {
        use egui::accesskit::Role;
        use egui_kittest::{Harness, kittest::Queryable};
        use std::{cell::Cell, rc::Rc};

        let files = std::sync::Arc::new(craft::host::ScriptedFiles::held());
        let mut app = PhotocraftApp::new(Session::new(), Services { files: Some(files.clone()), ..Services::default() });
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("saved.pcraft");
        let new = fixture.path().join("new.pcraft");
        let document =
            photocraft_doc::Document::new("Saved", photocraft_geom::Size::new(8, 8), photocraft_doc::ColorMode::Rgb, photocraft_color::SampleType::U8);
        std::fs::write(&path, photocraft_format::save_to_bytes(&document, &Default::default()).unwrap()).unwrap();
        let identity = photocraft_io::FileIdentity::of_path(&path).unwrap();
        let path = path.to_str().unwrap().to_owned();
        app.session.add_document(document, Some(path.clone()));
        app.session.active_mut().unwrap().opened_file = Some(photocraft_engine::jobs::OpenedFile { path: path.clone(), identity, content_digest: None });
        app.updates_rt.updater = Some(
            craft::update::updater::Updater::new(&crate::UPDATE_APP, photocraft_engine::build_info::VERSION)
                .with_paths(craft::update::Paths::under(fixture.path()))
                .with_pins_path(fixture.path().join("versions.json")),
        );
        let launches = Rc::new(Cell::new(0));
        let captured = Rc::clone(&launches);
        let expected = path.clone();
        let expected_new = new.to_str().unwrap().to_owned();
        app.enable_explicit_update_open(move |_, request| {
            if captured.get() == 0 {
                assert!(matches!(request, ExplicitUpdateOpen::Saved(_)));
            } else {
                assert!(matches!(request, ExplicitUpdateOpen::Save(_)));
            }
            assert_eq!(request.path(), if captured.get() == 0 { &expected } else { &expected_new });
            captured.set(captured.get() + 1);
            Ok(())
        });
        preview_release(&mut app, "99.0.0", "https://example.invalid");
        let context = app.ctx().clone();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !app.can_open_in_updated_editor() {
            assert!(std::time::Instant::now() < deadline, "the updater did not expose the fixture release");
            app.updates_rt.updater.as_mut().unwrap().tick(&context);
            std::thread::sleep(Duration::from_millis(5));
        }

        start_explicit_open(&mut app, path.clone()).unwrap();
        let prompt = alerts::prompt_tagged::<UpdateFileConsent>(&app).unwrap();
        assert_eq!(launches.get(), 0);
        assert!(crate::dialogs::confirm(&mut app, &context, prompt).is_err());
        assert_eq!(launches.get(), 0);
        crate::dialogs::cancel(&mut app, &context, prompt).unwrap();
        assert_eq!(launches.get(), 0);

        start_explicit_open(&mut app, path.clone()).unwrap();
        let prompt = alerts::prompt_tagged::<UpdateFileConsent>(&app).unwrap();
        proceed_with_saved_update(&mut app, &context, prompt);
        assert_eq!(launches.get(), 1);

        start_explicit_open(&mut app, path.clone()).unwrap();
        let prompt = alerts::prompt_tagged::<UpdateFileConsent>(&app).unwrap();
        app.session.execute("layer.new.layer", serde_json::json!({})).unwrap();
        proceed_with_saved_update(&mut app, &context, prompt);
        assert_eq!(launches.get(), 1);
        assert!(app.session.active().unwrap().is_dirty());

        start_explicit_open(&mut app, path).unwrap();
        assert!(alerts::prompt_tagged::<UpdateFileConsent>(&app).is_none());
        files.answer(craft::host::Picked::Paths(vec![new.clone()])).unwrap();
        app.poll_file_dialog();
        let prompt = alerts::prompt_tagged::<UpdateFileConsent>(&app).unwrap();
        proceed_with_saved_update(&mut app, &context, prompt);
        assert_eq!(launches.get(), 2);

        menus::invoke(&mut app, &context, SAVE_AS_IN_UPDATED_EDITOR, Value::Null).unwrap();
        files.answer(craft::host::Picked::Cancelled).unwrap();
        app.poll_file_dialog();
        assert!(alerts::prompt_tagged::<UpdateFileConsent>(&app).is_none());
        assert_eq!(launches.get(), 2);
        assert!(app.session.active().unwrap().is_dirty());

        menus::invoke(&mut app, &context, SAVE_AS_IN_UPDATED_EDITOR, Value::Null).unwrap();
        files.answer(craft::host::Picked::Paths(vec![new.clone()])).unwrap();
        app.poll_file_dialog();
        let mut ui = Harness::builder().with_context(context.clone()).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
            |ui, app: &mut Box<PhotocraftApp>| {
                app.framework.dialogs.run(ui);
                crate::dialogs::prompts_take(app, ui.ctx());
            },
            app,
        );
        ui.run();
        ui.get_by_label("Open new.pcraft in PhotoCraft 99.0.0 as a fresh session?");
        ui.get_by_label(&format!(
            "The new tab starts without this tab's undo and redo history, tool state, and view settings. PhotoCraft {} will close this tab only after the updated editor opens the saved file.",
            photocraft_engine::build_info::VERSION,
        ));
        ui.get_by_role_and_label(Role::Button, "Cancel");
        ui.key_press(egui::Key::Enter);
        ui.run();
        assert!(alerts::prompt_tagged::<UpdateFileConsent>(ui.state()).is_none());
        assert_eq!(launches.get(), 2);
        assert!(ui.state().session.active().unwrap().is_dirty());
        assert!(!new.exists());

        menus::invoke(ui.state_mut(), &context, SAVE_AS_IN_UPDATED_EDITOR, Value::Null).unwrap();
        files.answer(craft::host::Picked::Paths(vec![new.clone()])).unwrap();
        ui.state_mut().poll_file_dialog();
        ui.run();
        ui.get_by_role_and_label(Role::Button, "Save As and Open").focus();
        ui.run();
        assert!(ui.get_by_role_and_label(Role::Button, "Save As and Open").is_focused());
        ui.key_press(egui::Key::Space);
        ui.run();
        assert_eq!(launches.get(), 3);
        assert!(!new.exists());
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
