//! "Rasterize?" prompt: painting the pixels of a type, shape, Smart Object, fill or generative
//! layer with a pixel tool asks first, as Photoshop does ("This type layer must be rasterized before
//! proceeding. Its text will no longer be editable. Rasterize the type?"), instead of failing
//! with a status-bar message.
//!
//! The prompt is a `StandardPrompt` on the dialog host (`ui.inspect` shows it, `ui.dialog.confirm`
//! and `ui.dialog.cancel` answer it). OK runs the matching `layer.rasterize.*` command and nothing
//! else: the click that opened the prompt is not replayed, as in Photoshop (#8806), so the next
//! click paints. Cancel does nothing. The Patch tool's prompt is the exception (#12121): its drag is
//! over when that prompt opens, so OK also applies the `paint.patch` the drag worked out.
//!
//! A filter on a type layer, except Last Filter (#30213), asks the same question (#4303), with Photoshop's Convert to Smart
//! Object / Rasterize / Cancel: the layer is converted or rasterized, then the filter is chosen
//! again from the menu (its dialog, window or mode opens, or it runs), a smart filter on the Smart
//! Object. `ui.dialog.set` with `"choice": "alternate"` picks the conversion (the control adapter's `smartObject`);
//! on a painting tool's question the same Alternate is Learn More (the adapter's `learnMore`).
//!
//! The Classic gradient asks nothing on a type layer or a Smart Object: it shows the reference's
//! alert and paints nothing (#12016). The Smart Object's alert also has Learn More, which opens the
//! user guide's page about painting on a Smart Object (#12584). A painting tool's question about a type
//! layer or a Smart Object has the same Learn More between OK and Cancel (#28508).

use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use std::sync::Mutex;

use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;
use crate::state::Tool;

/// A layer kind that must be rasterized before its pixels can be painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Type,
    Shape,
    SmartObject,
    Fill,
    /// A generative layer: its pixels are one of its variations (#17243).
    Generative,
}

/// What the prompt asked about: rasterize `layer` (a `kind` layer); with `filter`, then run that
/// filter and its params on it; with `patch`, then run `paint.patch` with those params (#12121); with
/// `cam`, then drop the selection as the Content-Aware Move drag had worked out (#12187).
// Whether Convert is offered is fixed when the prompt opens (the button exists or not), so the tag does not carry it.
pub(crate) struct Rasterize {
    kind: Kind,
    /// The document `layer` was taken from. A document read back from a file keeps the layer ids
    /// stored in it, so one number can name a layer of another open document; see
    /// [`active_doc`].
    doc: u64,
    layer: u64,
    filter: Option<(String, Value)>,
    patch: Option<Value>,
    /// With a Content-Aware Move drop, then run `paint.contentAwareMove` for it (#12187). Behind a lock
    /// because a second drop while the prompt is open replaces it and an open prompt's tag is read-only.
    cam: Option<Mutex<CamDrop>>,
}

impl Rasterize {
    /// Whether this is a filter's question, the only one whose Alternate converts to a Smart Object; on a painting
    /// tool's question Alternate is Learn More (#28508).
    pub(crate) fn is_filter(&self) -> bool {
        self.filter.is_some()
    }
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Type, Kind::Shape, Kind::SmartObject, Kind::Fill, Kind::Generative];

    /// The command that rasterizes it.
    pub fn command(self) -> &'static str {
        match self {
            Kind::Type => "layer.rasterize.type",
            Kind::Shape => "layer.rasterize.shape",
            Kind::SmartObject => "layer.rasterize.smartObject",
            Kind::Fill => "layer.rasterize.fillContent",
            // Rasterize › Layer keeps the pixels showing and drops the other variations.
            Kind::Generative => "layer.rasterize.layer",
        }
    }

    /// The user guide's page that Learn More opens from a painting tool's question about this kind (#28508). `None`: the
    /// question has no Learn More.
    fn help(self) -> Option<&'static str> {
        match self {
            Kind::Type => Some(crate::links::TYPE_LAYER_HELP),
            Kind::SmartObject => Some(crate::links::SMART_OBJECT_HELP),
            Kind::Shape | Kind::Fill | Kind::Generative => None,
        }
    }

    /// Photoshop's question.
    pub fn message(self) -> &'static str {
        match self {
            Kind::Type => "This type layer must be rasterized before proceeding. Its text will no longer be editable. Rasterize the type?",
            Kind::Shape => "This shape layer must be rasterized before proceeding. It will no longer be editable as a shape. Rasterize the shape?",
            // As measured in the reference application (#11899): lower-case "smart object".
            Kind::SmartObject => {
                "This smart object must be rasterized before proceeding. Edit Contents will no longer be available. Rasterize the smart object?"
            }
            Kind::Fill => "The fill for this layer must be rasterized before proceeding. It will no longer be editable as a fill. Rasterize the fill?",
            // Not measured: the reference's generative layer is a smart object, worded here for what is lost.
            Kind::Generative => {
                "This generative layer must be rasterized before proceeding. Its other variations will no longer be available. Rasterize the generative layer?"
            }
        }
    }
}

/// Does `tool` paint the layer's pixels (so a vector or Smart Object layer must be rasterized)?
pub fn paints_pixels(app: &PhotocraftApp, tool: Tool) -> bool {
    tool.is_brushlike()
        || matches!(tool, Tool::PaintBucket | Tool::MagicEraser | Tool::RedEye)
        || (tool == Tool::Gradient && app.ui.tool_options.gradient_classic && !crate::gradient_ui::live_mode(app))
}

/// The active layer's kind when painting its pixels needs rasterizing first: the tool targets
/// the layer's pixels (not its mask, an alpha channel or the Quick Mask) and the layer is a
/// type, shape, Smart Object, fill or generative layer that isn't locked.
pub fn needed(app: &PhotocraftApp) -> Option<(Kind, photocraft_doc::LayerId)> {
    let (kind, id) = target(app)?;
    let locks = app.session.active()?.doc.effective_locks(id);
    (!locks.all && !locks.pixels).then_some((kind, id))
}

/// [`needed`] for a layer with any locks.
fn target(app: &PhotocraftApp) -> Option<(Kind, photocraft_doc::LayerId)> {
    if crate::canvas::paint_target(app) != json!("pixels") {
        return None;
    }
    let st = app.session.active()?;
    let id = st.active_layer?;
    let l = st.doc.layer(id)?;
    use photocraft_doc::LayerContent as C;
    let kind = match &l.content {
        _ if l.generative.is_some() => Kind::Generative,
        C::Text(_) => Kind::Type,
        C::Shape(_) => Kind::Shape,
        C::Smart(_) => Kind::SmartObject,
        C::Fill(_) => Kind::Fill,
        _ => return None,
    };
    Some((kind, id))
}

/// The tag of the Classic gradient's Smart Object alert: its Learn More opens the help page about
/// painting on a Smart Object (#12584).
pub(crate) struct GradientSmartObjectAlert;

/// A tool's pointer press: when it would paint a layer that must be rasterized first, open the
/// prompt, or drop the press (the Remove tool on a type layer), and return true (the tool must not
/// see the press). The Remove tool on a Smart Object layer is the one press that goes on without an
/// answer: its fill lands on a new layer above the smart object, which keeps its content (#12555).
/// The Classic gradient (the only Gradient mode that gets here, see [`paints_pixels`]) does not
/// offer to rasterize a type layer or a Smart Object: it says why it cannot paint and changes
/// nothing, as the reference does (#12016). Shape and fill layers were not measured and still ask.
pub fn intercept(app: &mut PhotocraftApp, tool: Tool, x: f64, y: f64, pressure: f32) -> bool {
    if !paints_pixels(app, tool) {
        return false;
    }
    if press_paints_new_layer(app, tool) {
        return !brush_on_new_layer(app);
    }
    let Some((kind, layer)) = needed(app) else { return false };
    match (tool, kind) {
        // The reference's Remove tool ignores a type layer: no prompt and no stroke (#12553).
        (Tool::Remove, Kind::Type) => return true,
        (Tool::Remove, Kind::SmartObject) => return false,
        // OK only (#12584): the same message again while it is up adds nothing (`alerts::show`).
        (Tool::Gradient, Kind::Type) => {
            // The reference application's wording, as measured (#12016).
            let _ = alerts::alert(
                app,
                tl!("Could not use the gradient tool because the pixels in a type layer cannot be edited without first rasterizing the layer."),
            );
            return true;
        }
        (Tool::Gradient, Kind::SmartObject) => {
            gradient_smart_object_alert(app);
            return true;
        }
        _ => {}
    }
    open(app, kind, layer, tool, [x, y, f64::from(pressure)]);
    true
}

/// Whether a press of `tool` now would paint a new layer above the active Smart Object or type layer instead of asking
/// to rasterize: Preferences › General › Create new layer when brushing (#25924). Its cursor is then not refused
/// (#28282). The layer's own locks do not matter, as it stays as it is (#31702); a lock on a group around it does, as
/// the new layer would be in that group too.
pub(crate) fn press_paints_new_layer(app: &PhotocraftApp, tool: Tool) -> bool {
    if tool != Tool::Brush || !app.session.prefs().general.create_new_layer_when_brushing {
        return false;
    }
    let Some((Kind::SmartObject | Kind::Type, layer)) = target(app) else { return false };
    let Some(doc) = app.session.active().map(|st| &st.doc) else { return false };
    let Some(path) = doc.path_of(layer) else { return false };
    let around = path.split_last().map_or_else(photocraft_doc::Locks::default, |(_, group)| doc.locks_at(group));
    !around.all && !around.pixels
}

/// The coalesce keys of the steps Brush presses open with a new layer (#25924). Each press's key carries the
/// document's revision, so a later press's step never joins an earlier one.
const NEW_LAYER_KEY: &str = "brushNewLayer-";

/// The step's name once the stroke has joined it, as the reference application names it (#25924).
const BRUSH_STEP: &str = "Brush Tool";

/// Preferences › General › Create new layer when brushing (#25924): a Brush press on a Smart Object or type layer adds
/// a pixel layer directly above it, which becomes the active layer, and the press paints there. The new layer opens a
/// history step that the stroke joins ([`brush_new_layer_step`]). False when the layer could not be added: the press is
/// then dropped, with the engine's reason in the status bar.
fn brush_on_new_layer(app: &mut PhotocraftApp) -> bool {
    let Some(revision) = app.session.active().map(|st| st.revision) else { return false };
    match app.run("layer.new.layer", json!({ "coalesce": format!("{NEW_LAYER_KEY}{revision}") })) {
        Ok(_) => true,
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            false
        }
    }
}

/// The coalesce key a Brush stroke commits with, and the revision before it: the key of the step a press opened with a
/// new layer ([`brush_on_new_layer`]) while that step is still open and has no stroke yet, so the layer and the stroke
/// are one history step and one Undo takes both away (#25924). `None` for any other stroke.
pub(crate) fn brush_new_layer_step(app: &PhotocraftApp, tool: Tool) -> Option<(String, u64)> {
    let st = app.session.active()?;
    let key = st.coalesce.as_deref().filter(|key| key.starts_with(NEW_LAYER_KEY))?;
    (tool == Tool::Brush && st.history.undo_label() != Some(BRUSH_STEP)).then(|| (key.to_owned(), st.revision))
}

/// Forgets the open new-layer step's key when its stroke ends without a commit (a pen stroke cancelled with Escape, or a
/// document switch that ended the stroke), so a later stroke does not join the layer's creation step and one Undo of it
/// takes the layer away too (#25924). The stroke may belong to a document that is no longer the active one, and only one
/// gesture runs at a time, so every document's open key goes: a key left on any of them can only be this stroke's.
pub(crate) fn forget_brush_new_layer_step(app: &mut PhotocraftApp) {
    let ids = app.session.documents().iter().map(|st| st.doc.id).collect::<Vec<_>>();
    for id in ids {
        if let Some(st) = app.session.document_mut(id)
            && st.coalesce.as_deref().is_some_and(|key| key.starts_with(NEW_LAYER_KEY))
        {
            st.coalesce = None;
        }
    }
}

/// Names the step "Brush Tool" once the stroke joined it (#25924): the step is still open under the key and the commit
/// changed the document. A stroke that did not commit leaves the step as the new layer's.
pub(crate) fn name_brush_new_layer_step(app: &mut PhotocraftApp, step: Option<(String, u64)>) {
    if let Some((key, revision)) = step
        && let Some(st) = app.session.active_mut()
        && st.coalesce.as_deref() == Some(key.as_str())
        && st.revision != revision
    {
        st.history.set_current_label(BRUSH_STEP);
    }
}

/// The Classic gradient's Smart Object alert: OK, then Learn More, which opens PhotoCraft's own
/// help page about painting on a Smart Object and closes the alert (#12584). Escape answers OK. A
/// prompt already open (this one, on a second press) keeps the input and nothing else opens.
fn gradient_smart_object_alert(app: &mut PhotocraftApp) {
    // The reference application's wording, as measured (#12016).
    let prompt = StandardPrompt::custom(tl!("Could not use the gradient tool because the smart object is not directly editable.").to_owned())
        .title(tl!("PhotoCraft").to_owned())
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Alternate, tl!("Learn More").to_owned())
        .escape(PromptChoice::Proceed)
        .tag(GradientSmartObjectAlert);
    let _ = alerts::open_prompt(app, prompt);
}

/// The document a prompt is opened for, as the id of the active document. The tag carries numbers,
/// and `Session::add_document` only re-picks a document id, so two documents read from files can hold
/// the same layer id (`photocraft_format` keeps the ids stored in a native file). `u64::MAX` means no
/// document: nothing matches it, so the answer refuses. See [`stale_document`].
fn active_doc(app: &PhotocraftApp) -> u64 {
    app.session.active().map_or(u64::MAX, |st| st.doc.id.0)
}

/// The refusal the writing answers share. The tag names its target by number, and a document read
/// back from a file keeps the layer ids stored in it, so that number can name a layer of another
/// open document: when the active document is not the one the question was opened for, the answer
/// writes in neither of them (#12121).
fn stale_document(app: &PhotocraftApp, doc: u64) -> Option<String> {
    (active_doc(app) != doc).then(|| "the document this question was about is no longer the active document, so nothing was rasterized".to_owned())
}

/// Opens the same question for a Patch drag on a `layer` that must be rasterized first: OK rasterizes
/// it and then runs `paint.patch` with `params`, the params the finished drag had worked out, so the
/// patch lands on the rasterized layer (#12121). Cancel does nothing.
pub fn open_patch(app: &mut PhotocraftApp, kind: Kind, layer: photocraft_doc::LayerId, params: Value) -> DialogId {
    let prompt = StandardPrompt::custom(tl!(kind.message()).to_owned())
        .title(tl!("PhotoCraft").to_owned())
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(Rasterize { kind, doc: active_doc(app), layer: layer.0, filter: None, patch: Some(params), cam: None });
    alerts::open_prompt(app, prompt).unwrap_or_else(|open| open)
}

/// The Content-Aware Move drop a prompt waits on: the offset the drag worked out, and the selection it
/// was made on, which must still be the selection when OK comes (#12187).
struct CamDrop {
    offset: [i32; 2],
    selection: String,
}

/// A Content-Aware Move drag released with non-zero `offset`: when Sample All Layers is off and
/// the active type layer or Smart Object must be rasterized first, open the prompt and return true
/// (#12187, #33348). A locked or hidden one gets the tool's alert instead of the question, as OK would
/// rasterize it for a move that is then refused. Shape, fill and generative layers were not measured
/// and keep the engine's refusal. A second drop on the layer while that prompt is open replaces its offset and
/// selection; behind any other open question it can't be asked about and says so.
pub fn intercept_content_aware_move(app: &mut PhotocraftApp, offset: [i32; 2]) -> bool {
    if app.ui.tool_options.sample_all.content_aware_move {
        return false;
    }
    let Some((kind @ (Kind::Type | Kind::SmartObject), layer)) = target(app) else { return false };
    if let Some(message) = cam_refusal(app) {
        let _ = alerts::alert(app, message);
        return true;
    }
    let Some(selection) = app.session.active().and_then(super::equalize_ui::selection_fingerprint) else { return false };
    let drop = CamDrop { offset, selection };
    if let Some(open) = alerts::prompt_tag::<Rasterize>(app) {
        if let Some(pending) = open.cam.as_ref().filter(|_| (open.kind, open.doc, open.layer) == (kind, active_doc(app), layer.0)) {
            // The tag of an open prompt is read-only, so the pending drop is swapped in place.
            *pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = drop;
            return true;
        }
    } else if open_cam(app, kind, active_doc(app), layer, drop, None).is_some() {
        return true;
    }
    alerts::report_error(app, tl!("Answer the open question first."));
    true
}

/// The Content-Aware Move tool's alert when its target, a type layer or Smart Object ([`target`]), is hidden or locked.
fn cam_refusal(app: &PhotocraftApp) -> Option<&'static str> {
    if photocraft_engine::hidden_target::refusal(&app.session, "paint.patch", &json!({"target": "pixels"})).is_some() {
        Some(tl!("Could not use the Content-Aware Move tool because the target layer is hidden."))
    } else if needed(app).is_none() {
        Some(tl!("Could not use the Content-Aware Move tool because the layer is locked."))
    } else {
        None
    }
}

/// Opens the Content-Aware Move prompt for `layer`; OK rasterizes it and then drops the selection by
/// `drop.offset`. `error` is why an earlier answer was refused, shown above the question. `None` when
/// another prompt is open.
fn open_cam(app: &mut PhotocraftApp, kind: Kind, doc: u64, layer: photocraft_doc::LayerId, drop: CamDrop, error: Option<&str>) -> Option<DialogId> {
    let message = match error {
        Some(error) => format!("{}\n\n{}", tl!(error), tl!(kind.message())),
        None => tl!(kind.message()).to_owned(),
    };
    let prompt = StandardPrompt::custom(message)
        .title(tl!("PhotoCraft").to_owned())
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(Rasterize { kind, doc, layer: layer.0, filter: None, patch: None, cam: Some(Mutex::new(drop)) });
    alerts::open_prompt(app, prompt).ok()
}

/// Opens the prompt for `layer`; OK rasterizes it, and the id of the prompt already open comes back
/// when there is one. A type layer's and a Smart Object's prompt has Learn More between OK and Cancel
/// (#28508). `tool` and `at` (x, y, pressure) name the press that opened it; the press is
/// never replayed, so they change nothing.
pub fn open(app: &mut PhotocraftApp, kind: Kind, layer: photocraft_doc::LayerId, _tool: Tool, _at: [f64; 3]) -> DialogId {
    let mut prompt =
        StandardPrompt::custom(tl!(kind.message()).to_owned()).title(tl!("PhotoCraft").to_owned()).button(PromptChoice::Proceed, tl!("OK").to_owned());
    if kind.help().is_some() {
        prompt = prompt.button(PromptChoice::Alternate, tl!("Learn More").to_owned());
    }
    let prompt = prompt.button(PromptChoice::Cancel, tl!("Cancel").to_owned()).tag(Rasterize {
        kind,
        doc: active_doc(app),
        layer: layer.0,
        filter: None,
        patch: None,
        cam: None,
    });
    alerts::open_prompt(app, prompt).unwrap_or_else(|open| open)
}

/// The active type layer when `id` is a filter that only needs it rasterized: the engine greys it
/// for not being a pixel layer, and the layer is not locked. The flag says whether the filter also
/// runs on a Smart Object, as a smart filter (Vanishing Point doesn't).
pub fn filter_needs(app: &PhotocraftApp, id: &str) -> Option<(photocraft_doc::LayerId, bool)> {
    if !id.starts_with("filter.") {
        return None;
    }
    let st = app.session.active()?;
    let layer = st.active_layer?;
    if !matches!(st.doc.layer(layer)?.content, photocraft_doc::LayerContent::Text(_)) {
        return None;
    }
    let locks = st.doc.effective_locks(layer);
    if locks.all || locks.pixels {
        return None;
    }
    // A hidden layer refuses every filter (#10476): the item stays
    // grey and no prompt opens, so the layer is not rasterized for a filter that is then refused.
    if photocraft_engine::hidden_target::refusal(&app.session, id, &json!({})).is_some() {
        return None;
    }
    // Last Filter checks the layer before the journal: with no filter to repeat it stays grey.
    if id == "filter.lastFilter" && photocraft_engine::filters::last_filter(&app.session).is_none() {
        return None;
    }
    // The engine's reason for a type layer: "filters need a pixel layer (active layer is a Type
    // layer)" from filters::has_filterable_layer, which also takes Smart Objects, or a filter's own
    // wording ("Vanishing Point needs a pixel layer (…)", "active layer is a Type layer, not a pixel
    // layer"). Any other reason (a job running) keeps the item grey. The target the menu sends
    // counts: with the layer's mask targeted in the Layers panel the filter edits the mask, and
    // rasterizing the text would be for nothing (#10469).
    let reason = app.session.disabled_reason_with(id, &app.with_mask_target(id, Value::Null))?;
    (reason.contains("active layer is a Type layer") && reason.contains("pixel layer")).then(|| (layer, reason.starts_with("filters need a pixel layer")))
}

/// A filter chosen on a type layer: open the prompt instead and return its answer to the caller. Last Filter asks
/// nothing: it rasterizes the layer and filters it, as one history step, or does nothing when the last filter was
/// Picture Frame (#30213). After another filter it can't repeat, it still asks.
pub fn intercept_filter(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let (layer, smart) = filter_needs(app, id)?;
    if id == "filter.lastFilter" {
        // A call with params says itself what it filters and whether it may rasterize.
        if !(params.is_null() || params.as_object().is_some_and(|fields| fields.is_empty())) {
            return Some(app.run(id, params.clone()));
        }
        // `last_filter` passes over the filters it can't repeat, and an older one would run in their place. Picture
        // Frame does nothing here; after the others, not measured, the prompt still opens.
        let known = photocraft_engine::filters::last_filter(&app.session).map(|(known, _)| known);
        let newest = app.session.journal.iter().rev().map(|(id, _)| id).find(|id| id.starts_with("filter."));
        if newest.is_some_and(|newest| newest == "filter.render.pictureFrame") {
            return Some(Ok(Value::Null));
        }
        if newest == known.as_ref() {
            return Some(app.run(id, json!({"rasterize": true})));
        }
    }
    let mut prompt = StandardPrompt::custom(tl!(Kind::Type.message()).to_owned())
        .title(tl!("PhotoCraft").to_owned())
        .button(PromptChoice::Proceed, tl!("Rasterize").to_owned());
    if smart {
        prompt = prompt.button(PromptChoice::Alternate, tl!("Convert to Smart Object").to_owned());
    }
    let prompt = prompt.button(PromptChoice::Cancel, tl!("Cancel").to_owned()).tag(Rasterize {
        kind: Kind::Type,
        doc: active_doc(app),
        layer: layer.0,
        filter: Some((id.to_owned(), params.clone())),
        patch: None,
        cam: None,
    });
    let dialog = alerts::open_prompt(app, prompt).unwrap_or_else(|open| open);
    Some(Ok(json!({"dialog": dialog.value()})))
}

/// The `PROMPTS` entry: Proceed rasterizes, Alternate converts to a Smart Object (the filter prompt)
/// or opens the help page (a painting tool's Learn More, #28508), Cancel does nothing. The filter of
/// a filter prompt runs at once, as the menu would, now that the layer can take it. A patch prompt's
/// Proceed runs `paint.patch` on the layer it just rasterized (#12121). Every answer that writes first refuses when the active document is not the
/// one the question was opened for ([`stale_document`]). The Classic gradient's Smart Object alert
/// changes nothing on OK, and its Learn More only opens the help page (#12584). `false` for another
/// family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if answer.take_tag::<GradientSmartObjectAlert>().is_some() {
        if answer.choice == PromptChoice::Alternate {
            let _ = crate::links::open(app, ctx, crate::links::SMART_OBJECT_HELP);
        }
        return true;
    }
    let Some(Rasterize { kind, doc, layer, filter, patch, cam }) = answer.take_tag::<Rasterize>() else { return false };
    let result = match (answer.choice, filter, patch) {
        (PromptChoice::Proceed, None, None) => match cam {
            Some(drop) => rasterize_then_move(app, kind, doc, layer, drop.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner)),
            None => rasterize(app, kind, doc, layer),
        },
        // The Patch drag had already ended when this prompt opened, so its params re-run here.
        (PromptChoice::Proceed, None, Some(params)) => rasterize_then_patch(app, kind, doc, layer, params),
        (PromptChoice::Proceed | PromptChoice::Alternate, Some((filter, params)), None) => {
            convert_for_filter(app, ctx, answer.choice == PromptChoice::Alternate, &filter, params, doc, layer)
        }
        // Learn More on a painting tool's prompt (#28508): the page opens, the document stays as it is.
        (PromptChoice::Alternate, None, None) => {
            if let Some(url) = kind.help() {
                let _ = crate::links::open(app, ctx, url);
            }
            return true;
        }
        _ => return true,
    };
    alerts::report(app, result);
    true
}

/// OK: rasterize the layer. The click that opened the prompt does not paint.
fn rasterize(app: &mut PhotocraftApp, kind: Kind, doc: u64, layer: u64) -> Result<Value, String> {
    if let Some(why) = stale_document(app, doc) {
        return Err(why);
    }
    let revision = app.session.active().map(|st| st.revision);
    let r = app.run(kind.command(), json!({ "layer": layer }))?;
    // A painting tool's prompt names its step "Rasterize Layer" for every layer kind (#12888, #17562,
    // #27756); Layer › Rasterize › … keeps its own names. Only a step this run added is renamed.
    if let Some(st) = app.session.active_mut().filter(|st| Some(st.revision) != revision) {
        st.history.set_current_label("Rasterize Layer");
    }
    // The press that opened the prompt is not replayed: Photoshop only converts the layer, the
    // next click paints (#8806). A Patch or Content-Aware Move drop goes on in the caller.
    Ok(json!({ "rasterized": r }))
}

/// OK on the Patch tool's prompt: rasterize the layer, then apply the patch the drag had worked out.
/// A patch the engine refuses for the layer's pixels is decided before the rasterize and shown as the Patch alert; any
/// other failure afterwards leaves the layer rasterized and reports the error in the status bar.
fn rasterize_then_patch(app: &mut PhotocraftApp, kind: Kind, doc: u64, layer: u64, params: Value) -> Result<Value, String> {
    // A patch the engine refuses (an empty area, say) must not cost the user the text: the refusal comes first, as the
    // alert the Patch tool shows, and the Type layer stays as it was. Only while the question still stands for the active
    // layer; any other case goes the way below.
    if active_doc(app) == doc
        && app.session.active().and_then(|st| st.active_layer).map(|id| id.0) == Some(layer)
        && let Err(e) = photocraft_engine::retouch_cmds::patch_check(&app.session, &params)
        && let Some(alert) = crate::tools::retouch_ui::patch_refusal(&e.to_string())
    {
        let _ = alerts::alert(app, alert);
        return Ok(json!({ "refused": alert }));
    }
    // `rasterize` answers for the document the question was opened for, so a patch can never follow
    // it into another document whose layers happen to carry the same ids (#12121).
    let rasterized = rasterize(app, kind, doc, layer)?;
    // The patch params name no layer: run as they stand, its pixels go to whatever is active when OK
    // comes. The rasterize above settled the layer the question was about, so a different active
    // layer now refuses the patch instead of painting somewhere else (#12121).
    if app.session.active().and_then(|st| st.active_layer).map(|id| id.0) != Some(layer) {
        return Err("the layer this question was about is no longer the active layer, so the patch was not applied".into());
    }
    let patch = app.run("paint.patch", params)?;
    Ok(json!({ "rasterized": rasterized, "patched": patch }))
}

/// OK on the Content-Aware Move prompt: rasterize the layer, then drop the selection by the offset the
/// drag worked out (#12187). A change of the active layer or the selection since the drop refuses the
/// answer before anything is rasterized and asks the question again with the reason. Another document in front, or
/// a layer whose pixels the move no longer works on, ends it with an error, and a layer hidden or locked meanwhile
/// gets the tool's alert. A move the engine refuses right away, without the box, is undone with the
/// rasterizing so the layer stays as it was. One refused later (in its background job, or at Enter in the box)
/// keeps the layer rasterized, as cancelling it does: Undo brings it back.
fn rasterize_then_move(app: &mut PhotocraftApp, kind: Kind, doc: u64, layer: u64, drop: CamDrop) -> Result<Value, String> {
    if let Some(why) = stale_document(app, doc) {
        return Err(why);
    }
    let layer_id = photocraft_doc::LayerId(layer);
    let still_active = app.session.active().and_then(|st| st.active_layer) == Some(layer_id);
    if still_active {
        // Asking again would not help here: the question is about this layer's pixels as the target.
        if target(app) != Some((kind, layer_id)) || app.ui.tool_options.sample_all.content_aware_move {
            return Err("the layer or what the tool works on changed, so nothing was rasterized".into());
        }
        if let Some(message) = cam_refusal(app) {
            let _ = alerts::alert(app, message);
            return Ok(json!({ "refused": message }));
        }
    }
    let changed = if !still_active {
        Some("the active layer changed")
    } else if app.session.active().and_then(super::equalize_ui::selection_fingerprint).as_deref() != Some(drop.selection.as_str()) {
        Some("the selection changed")
    } else {
        None
    };
    if let Some(why) = changed {
        if app.session.active().is_some_and(|st| st.doc.layer(layer_id).is_some()) {
            open_cam(app, kind, doc, layer_id, drop, Some(why));
        }
        return Err(why.to_owned());
    }
    let rasterized = rasterize(app, kind, doc, layer)?;
    let tool = std::mem::replace(&mut app.ui.tool, Tool::ContentAwareMove);
    let before = app.session.active().map(|st| st.history.current_id());
    let moved = crate::retouch_ui::apply_content_aware_move(app, drop.offset);
    if let Err(err) = moved {
        app.ui.tool = tool;
        let told = !app.ui.status_error;
        // Not an Undo: in non-linear history that lands on a later state the rasterize step moved below itself, and
        // Toggle Last State would grey out (#29663). A recorded action doesn't keep the step either.
        if app.session.rollback() && app.session.journal.last().is_some_and(|(id, _)| id == kind.command()) {
            app.session.journal.pop();
        }
        if told {
            // The refusal is on screen as an alert already.
            return Ok(json!({ "refused": err }));
        }
        app.ui.status = err.clone();
        app.ui.status_error = true;
        return Err(err);
    }
    let painted = app.session.active().map(|st| st.history.current_id()) != before;
    Ok(json!({ "rasterized": rasterized, "painted": painted }))
}

/// The filter prompt's answer: convert (`smart`) or rasterize the layer, then run the filter.
fn convert_for_filter(app: &mut PhotocraftApp, ctx: &egui::Context, smart: bool, filter: &str, params: Value, doc: u64, layer: u64) -> Result<Value, String> {
    if let Some(why) = stale_document(app, doc) {
        return Err(why);
    }
    let command = if smart { "layer.smartObjects.convertToSmartObject" } else { Kind::Type.command() };
    let converted = app.run(command, json!({ "layer": layer }))?;
    crate::menus::invoke(app, ctx, filter, params)?;
    Ok(json!({ "converted": converted, "filter": filter }))
}

#[cfg(test)]
#[path = "gradient_rasterize_alert_tests.rs"]
mod gradient_rasterize_alert_tests;
#[cfg(test)]
mod learn_more_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../cam_rasterize_prompt_tests.rs"]
mod cam_rasterize_prompt_tests;

#[cfg(test)]
#[path = "../rasterize_prompt_text_tests.rs"]
mod rasterize_prompt_text_tests;

#[cfg(test)]
#[path = "rasterize_prompt_fill_text_tests.rs"]
mod rasterize_prompt_fill_text_tests;

#[cfg(test)]
#[path = "../rasterize_prompt_history_name_tests.rs"]
mod rasterize_prompt_history_name_tests;

#[cfg(test)]
#[path = "../fill_layer_mask_rasterize_prompt_tests.rs"]
mod fill_layer_mask_rasterize_prompt_tests;

#[cfg(test)]
#[path = "../tools/remove_type_layer_tests.rs"]
mod remove_type_layer_tests;

#[cfg(test)]
#[path = "../tools/remove_smart_object_tests.rs"]
mod remove_smart_object_tests;

#[cfg(test)]
#[path = "gradient_smart_object_learn_more_tests.rs"]
mod gradient_smart_object_learn_more_tests;

#[cfg(test)]
#[path = "shape_rasterize_history_tests.rs"]
mod shape_rasterize_history_tests;
