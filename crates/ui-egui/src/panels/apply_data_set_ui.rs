//! Image › Apply Data Set… (#14495): a small dialog with the document's data sets in a list and
//! Apply / Cancel beside it, as in the reference application, hosted on the framework's dialog
//! host. It only applies a set (`image.applyDataSet`); the variables and data sets are edited in
//! Image › Variables.
//!
//! The selected row is the dialog's `index` field, so the control channel picks a set with
//! `ui.dialog.set` and applies it with `ui.dialog.confirm`.
//!
//! Preview (#14496, the `preview` field) shows the selected set in the document: the canvas and
//! the Layers panel show the document as Apply would leave it, but no history state is made and
//! a clean document stays clean. Unticking it, Cancel, Escape and the close box put the document
//! back as it was. Apply puts it back first and then runs the command, so it leaves the same
//! document and the one history state Apply without Preview does. The box keeps its state for
//! the next open after Apply, and is off again after Cancel. A set Preview cannot show (a file that
//! is missing, or one the automation policy refuses) leaves the document as it was, and the dialog
//! says why, in a notice and in the `previewError` field.
//!
//! The Data Sets page of Image › Variables shows its current set the same way (#26705, `variables_ui`): it
//! builds the document itself, from the values as edited, and hands it to [`show`].

use std::borrow::Cow;
use std::sync::Arc;

use craft::behavior::{DisplayOrder, ItemSource, Selection};
use craft::theme::variant::Tone;
use craft::ui::contract::{Bind, CollectionEvent, Politeness, SelectMode, Show as _, ShowCollection as _};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::Text;
use craft::ui::list::{List, ListRow};
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::overlay::CloseReason;
use photocraft_doc::{DocId, Document};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::automation_preview::PreviewOwner;

fn label(text: &str) -> Label {
    Label::from(text.to_string())
}

/// What a preview shows, and with it the dialog it belongs to.
#[derive(PartialEq)]
pub(crate) enum Source {
    /// A data set of the document, by position: this dialog.
    Set(usize),
    /// The Data Sets page's current set as edited there.
    Edited(Box<crate::variables_ui::Previewed>),
}

/// The set Preview shows and the document as it was before.
pub(crate) struct Preview {
    doc: DocId,
    source: Source,
    owner: Option<PreviewOwner>,
    original: Arc<Document>,
    /// The revision showing the preview left. Anything that moved it since changed the previewed
    /// document itself, so putting `original` back would undo that change: the preview is dropped.
    revision: u64,
    was_clean: bool,
}

/// Preview's state for the session (not saved, as the checkbox is per session).
#[derive(Default)]
pub(crate) struct PreviewState {
    shown: Option<Preview>,
    /// The preview that could not be built (document, revision, set) and why, so it isn't retried each frame.
    failed: Option<((DocId, u64, usize, PreviewOwner), String)>,
    /// The checkbox on the next open: what Apply left, off after Cancel.
    remembered: bool,
    /// The Data Sets page's checkbox on its next open: what OK left, off after Cancel.
    pub(crate) data_sets_page: bool,
}

/// The data set names as the list's display order, keyed by position (names may repeat).
struct Names<'a>(&'a [String]);

impl DisplayOrder<usize> for Names<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|n| Cow::Borrowed(n.as_str()))
    }
}

impl ItemSource<usize> for Names<'_> {}

/// What Apply answers with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplyAnswer {
    /// The row to apply; `None` when the document has no data sets.
    pub index: Option<usize>,
    /// The Preview box, kept for the next open.
    pub preview: bool,
}

/// The Apply Data Set dialog: the document's set names, one of them selected, and Preview.
pub struct ApplyDataSetDialog {
    names: Vec<String>,
    selected: Selection<usize>,
    preview: bool,
    /// Why Preview shows nothing of the selected set, when it cannot ([`sync`] keeps it).
    preview_error: Option<String>,
}

impl ApplyDataSetDialog {
    /// The selected row, when it is one of the sets.
    fn index(&self) -> Option<usize> {
        self.selected.items.first().copied().filter(|i| *i < self.names.len())
    }

    /// The set Preview should show now.
    fn previewed(&self) -> Option<usize> {
        self.preview.then(|| self.index()).flatten()
    }
}

impl StackDialog for ApplyDataSetDialog {
    type Result = ApplyAnswer;

    fn id(&self) -> DialogId {
        dialog_id("photocraft.applyDataSet")
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<ApplyAnswer>> {
        let ApplyDataSetDialog { names, selected, preview, preview_error } = self;
        let mut toggle = false;
        let shown = FormDialog::new(label(tl!("Apply Data Set")), Bind::bound(selected))
            .ok_label(label(tl!("Apply")))
            .button_place(craft::ui::dialog::ButtonPlace::Side)
            // Holding Alt keeps Cancel: the dialog has nothing to reset.
            .alt_resets(false)
            .preview(Some(Bind::bound(&mut *preview)))
            .show(ui, |ui, form, selected| {
                Text::new(label(tl!("Data Set:"))).show(ui);
                let list = List::<usize>::new(label(tl!("Data Set:")))
                    .select(SelectMode::Single)
                    .max_rows(12)
                    .selection(Bind::bound(&mut *selected))
                    .show_items(ui, &Names(names), &mut |key, _| ListRow::new(label(names.get(*key).map_or("", String::as_str))));
                // A double-click (or Enter on the list) applies the row it is on.
                for event in list.events {
                    if let CollectionEvent::Activate(key) = event {
                        *selected = Selection::single(key);
                        form.request_close_as(CloseReason::Activated);
                    }
                }
                // Alt+P toggles Preview, its mnemonic in the reference application.
                toggle = ui.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::P));
                if let Some(problem) = preview_error.as_deref() {
                    Notice::new(Tone::Bad, label(problem)).layout(NoticeLayout::Inline).announce(Politeness::Polite).show(ui);
                }
                true
            });
        if toggle {
            *preview = !*preview;
        }
        let answer = |items: &[usize]| ApplyAnswer { index: items.first().copied().filter(|i| *i < names.len()), preview: *preview };
        match (shown.accepted, shown.closed) {
            (Some(picked), _) => Some(DialogResult::Ok(answer(&picked.items))),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<ApplyAnswer> {
        Some(ApplyAnswer { index: self.index(), preview: self.preview })
    }

    fn json_fields(&self) -> Option<Value> {
        Some(json!({
            "__command": "image.applyDataSet",
            "index": self.index(),
            "preview": self.preview,
            "previewError": self.preview_error,
            "dataSets": self.names,
        }))
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        match field {
            "index" => {
                // Checked against the document's sets here: an index past `usize` (wasm32) must
                // not wrap around to a valid row.
                let index = value
                    .as_u64()
                    .and_then(|i| usize::try_from(i).ok())
                    .filter(|i| *i < self.names.len())
                    .ok_or_else(|| format!("field `index` takes a row of the {} data sets, got {value}", self.names.len()))?;
                self.selected = Selection::single(index);
            }
            "preview" => self.preview = value.as_bool().ok_or_else(|| format!("field `preview` takes true or false, got {value}"))?,
            _ => return Err(format!("the Apply Data Set dialog has no field `{field}`")),
        }
        ctx.request_repaint();
        Ok(())
    }
}

/// The document's data set names, in document order.
fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().map(|st| st.doc.variables.data_sets.iter().map(|s| s.name.clone()).collect()).unwrap_or_default()
}

/// Opens the dialog with the first set selected, as on every open in the reference application,
/// and Preview as the last Apply left it.
pub fn open(app: &mut PhotocraftApp) -> DialogId {
    let names = names(app);
    let selected = if names.is_empty() { Selection::default() } else { Selection::single(0) };
    let preview = app.data_set_preview.remembered;
    app.framework.dialogs.open(ApplyDataSetDialog { names, selected, preview, preview_error: None })
}

/// Show set `wanted` in the active document, or nothing. A set that can't be applied (a missing
/// or unreadable replacement file, an index past the list) shows nothing rather than part of it,
/// and the dialog gets the reason.
fn sync(app: &mut PhotocraftApp, ctx: &egui::Context, wanted: Option<usize>) {
    let problem = wanted.and_then(|index| sync_set(app, index).err());
    if wanted.is_none() {
        revert(app);
    }
    if let Some(dialog) = app.framework.dialogs.get_mut::<ApplyDataSetDialog>()
        && dialog.preview_error != problem
    {
        dialog.preview_error = problem;
        ctx.request_repaint();
    }
}

/// Restore the original document when the displayed preview no longer belongs to its dialog or policy.
pub(crate) fn discard_stale_owner(app: &mut PhotocraftApp) {
    let stale = app.data_set_preview.shown.as_ref().is_some_and(|preview| {
        let dialog = match &preview.source {
            Source::Set(_) => dialog_id("photocraft.applyDataSet"),
            Source::Edited(_) => dialog_id("photocraft.variables"),
        };
        preview.owner.is_none() || preview.owner != crate::automation_preview::settled_preview_owner(app, dialog)
    });
    if stale {
        revert(app);
        app.ctx().request_repaint();
    }
}

/// A preview from another owner must not supply pixels to the next build, even for an empty replacement value.
pub(crate) fn begin_preview(app: &mut PhotocraftApp, dialog: DialogId) -> Option<PreviewOwner> {
    let owner = crate::automation_preview::render_preview_owner(app, dialog);
    if app
        .data_set_preview
        .shown
        .as_ref()
        .is_some_and(|p| owner.is_none() || owner != p.owner || !app.session.active().is_some_and(|st| st.doc.id == p.doc && st.revision == p.revision))
    {
        revert(app);
    }
    owner
}

/// Show set `index` in the active document, or put the document back and say why the set cannot show.
fn sync_set(app: &mut PhotocraftApp, index: usize) -> Result<(), String> {
    let dialog = dialog_id("photocraft.applyDataSet");
    let owner = begin_preview(app, dialog);
    // In a dialog automation opened or edited, a set whose image the policy refuses shows nothing.
    let set = app.session.active().and_then(|st| st.doc.variables.data_sets.get(index));
    let paths = set.into_iter().flat_map(|set| &set.values).filter_map(|v| match &v.value {
        photocraft_doc::variables::Value::Pixels(path) => Some(path.as_str()),
        _ => None,
    });
    if let Some(message) = refused(app, dialog, paths) {
        revert(app);
        return Err(message);
    }
    let active = app.session.active().map(|st| st.doc.id);
    if app.data_set_preview.shown.as_ref().is_some_and(|p| Some(p.doc) == active && p.source == Source::Set(index)) {
        return Ok(());
    }
    // Also when another document became active: the previewed one gets its own document back.
    revert(app);
    let Some(st) = app.session.active() else { return Ok(()) };
    let key = owner.map(|owner| (st.doc.id, st.revision, index, owner));
    if let Some((_, message)) = app.data_set_preview.failed.as_ref().filter(|(failed, _)| Some(*failed) == key) {
        return Err(message.clone());
    }
    match engine_preview(app, dialog, index) {
        Ok(previewed) => {
            show(app, previewed, Source::Set(index), owner);
            Ok(())
        }
        Err(error) => {
            let message = crate::variables_ui::preview_problem(&error.to_string());
            app.data_set_preview.failed = key.map(|key| (key, message.clone()));
            Err(message)
        }
    }
}

/// Why the automation policy refuses a preview in dialog `dialog` that reads the image files `paths`, or None
/// when it may be built: the previews of dialogs automation opened or edited are judged as the command is
/// (`automation_preview`), the user's own never. Without this a frame after the request would read, and the
/// canvas show, a file from outside the automation folders.
pub(crate) fn refused<'a>(app: &PhotocraftApp, dialog: DialogId, paths: impl IntoIterator<Item = &'a str>) -> Option<String> {
    paths
        .into_iter()
        .filter(|path| !path.is_empty())
        .find_map(|path| crate::automation_preview::refusal(app, dialog, "image.applyDataSet", &json!({"path": path})))
}

/// Set `index` of the active document as `image.applyDataSet` would leave it, built for dialog `dialog`. In a
/// dialog automation opened or edited the build runs under the automation policy, as the command does: placing
/// an image in a smart object renders the filters stored on that layer again, and one whose map or lookup file
/// the policy refuses fails the preview before the file is read.
pub(crate) fn engine_preview(app: &mut PhotocraftApp, dialog: DialogId, index: usize) -> photocraft_engine::Result<Document> {
    let gate = crate::automation_preview::render_gate(app, dialog)?;
    if gate.is_some() {
        app.session.authorize = gate;
    }
    let built = photocraft_engine::data_set_preview(&app.session, index);
    if gate.is_some() {
        app.session.authorize = None;
    }
    built
}

/// The active document as it was before the Data Sets page's preview that shows in it; None when none shows,
/// or the document changed since.
pub(crate) fn before_edited(app: &PhotocraftApp) -> Option<Arc<Document>> {
    let (p, st) = (app.data_set_preview.shown.as_ref()?, app.session.active()?);
    (p.doc == st.doc.id && p.revision == st.revision && matches!(p.source, Source::Edited(_))).then(|| p.original.clone())
}

/// Shows `previewed` in place of the active document. Over a preview already showing there the document to go
/// back to stays the one from before the first; a preview of another document, or of one changed since, is put
/// back first.
pub(crate) fn show(app: &mut PhotocraftApp, previewed: Document, source: Source, owner: Option<PreviewOwner>) {
    let showing = |app: &PhotocraftApp| match (&app.data_set_preview.shown, app.session.active()) {
        (Some(p), Some(st)) => p.doc == st.doc.id && p.revision == st.revision,
        _ => false,
    };
    if !showing(app) {
        revert(app);
    }
    let held = app.data_set_preview.shown.take();
    let Some(st) = app.session.active_mut() else { return };
    let (original, was_clean) = match held {
        Some(p) => {
            *st.doc_mut() = Arc::new(previewed);
            (p.original, p.was_clean)
        }
        None => {
            let was_clean = st.at_saved_revision();
            (std::mem::replace(st.doc_mut(), Arc::new(previewed)), was_clean)
        }
    };
    shown(st, was_clean);
    app.data_set_preview.shown = Some(Preview { doc: original.id, source, owner, original, revision: st.revision, was_clean });
}

/// Whether the active document shows `wanted`, the Data Sets page's set as edited.
pub(crate) fn shows_edited(app: &PhotocraftApp, wanted: &crate::variables_ui::Previewed) -> bool {
    let active = app.session.active().map(|st| st.doc.id);
    app.data_set_preview.shown.as_ref().is_some_and(|p| Some(p.doc) == active && matches!(&p.source, Source::Edited(shown) if **shown == *wanted))
}

/// Puts the document back when the Data Sets page's preview shows; this dialog's own preview stays.
pub(crate) fn end_edited(app: &mut PhotocraftApp) {
    if app.data_set_preview.shown.as_ref().is_some_and(|p| matches!(p.source, Source::Edited(_))) {
        revert(app);
    }
}

/// A new revision for a document swapped in by Preview: everything is redrawn, a clean document
/// stays clean. One that stopped being clean since (a save over its file took it, which does not move the
/// revision) stays so.
fn shown(st: &mut photocraft_engine::DocState, was_clean: bool) {
    let keep_clean = was_clean && st.at_saved_revision();
    st.revision += 1;
    // A swap of the document for its preview, or back, leaves the document as it is.
    st.quiet_revision += 1;
    if keep_clean {
        st.saved_revision = st.revision;
    }
    st.last_damage = None;
}

/// Put the document back as it was before Preview showed a set, whether it is active or not. A
/// document changed since keeps that change (and with it the preview).
pub(crate) fn revert(app: &mut PhotocraftApp) {
    let Some(p) = app.data_set_preview.shown.take() else { return };
    if let Some(st) = app.session.document_mut(p.doc)
        && st.revision == p.revision
    {
        *st.doc_mut() = p.original;
        shown(st, p.was_clean);
    }
}

/// Before any command runs: the document goes back to itself, so the command neither works on
/// nor saves the preview. The dialog, still open with Preview on, shows the set again.
pub(crate) fn end_preview(app: &mut PhotocraftApp) {
    revert(app);
}

/// Whether Preview is showing a set (autosave waits for it to end).
pub(crate) fn previewing(app: &PhotocraftApp) -> bool {
    app.data_set_preview.shown.is_some()
}

/// The dialog's result pump (a `TAKERS` row), after every host pass. While the dialog is open it
/// keeps Preview in step with the box and the selected row. Apply, Enter or a double-click puts
/// the document back and applies the selected set once; Cancel, Escape and the close box put it
/// back and turn Preview off for the next open. The variables and data sets are never written here.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    match app.framework.dialogs.take::<ApplyDataSetDialog>() {
        Some(DialogResult::Ok(answer)) => {
            revert(app);
            app.data_set_preview.remembered = answer.preview;
            let outcome = match answer.index {
                Some(index) => app.run("image.applyDataSet", json!({"index": index})).map(|_| ()),
                None => Err(tl!("Select a data set to apply.").to_string()),
            };
            if let Err(error) = outcome {
                app.ui.status = error;
                app.ui.status_error = true;
            }
        }
        // Cancel, Escape, the close box, and any other ending the host may add: nothing applies.
        Some(_) => {
            revert(app);
            app.data_set_preview.remembered = false;
        }
        None => match app.framework.dialogs.get::<ApplyDataSetDialog>().map(ApplyDataSetDialog::previewed) {
            Some(wanted) => sync(app, ctx, wanted),
            // Not open: only this dialog's own preview ends here, the Data Sets page ends its own.
            None => {
                if app.data_set_preview.shown.as_ref().is_some_and(|p| matches!(p.source, Source::Set(_))) {
                    revert(app);
                }
            }
        },
    }
}

#[cfg(test)]
mod preview_owner_tests {
    use super::*;
    use crate::automation_preview;

    fn allow(_: &str, _: &Value) -> photocraft_engine::Result<()> {
        Ok(())
    }

    #[test]
    fn a_marked_preview_never_falls_back_to_unrestricted_reads_when_the_policy_is_removed() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let dialog = open(&mut app);
        automation_preview::note_open(&mut app);
        app.services.set_automation(Default::default());
        assert!(automation_preview::render_gate(&app, dialog).is_err());
        app.session.automation_gate = Some(allow);
        assert!(automation_preview::render_gate(&app, dialog).unwrap().is_some());
        app.services.automation_command = Some(Box::new(allow));
        assert!(automation_preview::render_gate(&app, dialog).is_err());
    }

    #[test]
    fn a_preview_cannot_survive_a_change_of_dialog_owner_or_policy() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
        let original = app.session.active().unwrap().doc.clone();
        let dialog = open(&mut app);
        let local = begin_preview(&mut app, dialog).unwrap();
        show(&mut app, (*original).clone(), Source::Set(0), Some(local));
        let before = automation_preview::snapshot(&app);
        app.session.authorize = Some(allow);
        automation_preview::note_changes(&mut app, &before);
        assert!(previewing(&app), "an inspection did not change the dialog");
        app.session.authorize = None;

        automation_preview::note_open(&mut app);
        assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &original));
        let controlled = begin_preview(&mut app, dialog).unwrap();
        assert_ne!(controlled, local);
        show(&mut app, (*original).clone(), Source::Set(0), Some(controlled));
        assert_eq!(begin_preview(&mut app, dialog), Some(controlled));
        assert!(previewing(&app));
        app.services.set_automation(Default::default());
        discard_stale_owner(&mut app);
        assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &original));
        assert_ne!(begin_preview(&mut app, dialog), Some(controlled));

        app.session.authorize = Some(allow);
        assert_eq!(begin_preview(&mut app, dialog), None);
        show(&mut app, (*original).clone(), Source::Set(0), None);
        app.session.authorize = None;
        discard_stale_owner(&mut app);
        assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &original));
    }
}
