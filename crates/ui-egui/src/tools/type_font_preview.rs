//! Live canvas preview for hovered fonts in the Type tool's font picker (#2315), and for the face
//! a Match Font row shows on the selected type layers (#17510). The Hyphenation (#29152) and Justification (#29164)
//! dialogs preview their paragraph values the same way.
//!
//! Laying a long text out in another family and rasterizing it takes hundreds of milliseconds on a big document, and
//! sweeping the pointer down the font list hovers a new family every frame or two (#13488). So where background jobs
//! run (the desktop app), a worker renders the hovered family's copy of the layers, one render at a time, and the
//! newest family wins: while a render computes, the canvas keeps the last result it has (or the document), and the
//! render that starts when it lands is for the family hovered then, not for every row passed on the way. Without
//! background jobs (tests, scripts, the web build) the preview renders on the UI thread when the canvas asks for it.

use std::collections::{HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError, TryLockError};

use photocraft_color::PixelFormat;
use photocraft_doc::{DocId, Document, LayerContent, LayerId, TextLayer};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const TAG: u64 = 1 << 60;

/// Which font control owns the live preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviewOwner {
    OptionsBar,
    TaskBar,
    CharacterPanel,
    PropertiesPanel,
}

/// The live preview of a hovered family: the layers as they would look in that family.
pub struct TypeFontPreview {
    document: DocId,
    revision: u64,
    /// The previewed type layers: the font picker's one, or Match Font's selected ones.
    layers: Vec<LayerId>,
    /// Characters of the one layer (the font picker's selection); `None`: the whole text.
    range: Option<[usize; 2]>,
    /// The font control whose hover started the preview (`None`: one that is always showing, as Match Font).
    owner: Option<PreviewOwner>,
    /// The family hovered now (`None`: the preview ended), and its key.
    family: Option<String>,
    /// The keys the preview applies: the family, for Match Font also its style, or paragraph keys (`paragraphs`).
    props: Value,
    /// `props` are paragraph keys for the paragraphs `range` touches (the Hyphenation and Justification dialogs, #29152,
    /// #29164): no font to wait
    /// for, and `family` is empty.
    paragraphs: bool,
    key: u64,
    /// Counts the hovers of this target: a pointer that leaves a family and comes back is a new attempt.
    attempt: u64,
    /// The newest rendered family of this target: its key and the document showing it.
    shown: Option<(u64, Arc<Document>)>,
    /// The render computing in the background, if any.
    running: Option<Running>,
    /// The done flag of a render whose preview ended or moved to another target before it finished: its result is
    /// dropped, but no other render starts until it finishes, so one render runs at a time.
    stale: Option<Arc<AtomicBool>>,
    /// The key of a family whose background render failed: not tried again while that hover attempt lasts.
    failed: Option<u64>,
    original_area: Rect,
    areas: VecDeque<(u64, Rect)>,
    /// Test-only count of background renders started.
    #[cfg(test)]
    spawned: usize,
}

/// A background render: the key of the family it draws and the hover attempt that started it, the styled layers it
/// draws, and where their pixels arrive, in the layers' order.
struct Running {
    key: u64,
    attempt: u64,
    layers: Vec<(LayerId, TextLayer)>,
    rx: Receiver<Option<Vec<Surface>>>,
    /// Set by the worker once its result is sent, so the canvas version changes and the canvas takes it.
    done: Arc<AtomicBool>,
}

impl TypeFontPreview {
    /// [`availability`] of what the preview draws, `None` once it ended. Paragraph keys need no new font.
    fn ready(&self, wait: bool) -> Option<Option<bool>> {
        self.family.as_deref().map(|family| if self.paragraphs { Some(true) } else { availability(family, wait) })
    }
}

/// Whether the font control that owns the live preview can currently be showing.
pub(crate) fn owner_shown(app: &PhotocraftApp) -> bool {
    let Some(p) = app.type_font_preview.as_ref().filter(|p| p.family.is_some()) else {
        return true;
    };
    let Some(owner) = p.owner else {
        return true;
    };
    let chrome = craft::ui::shell::chrome_state(app.ctx(), egui::ViewportId::ROOT);
    match owner {
        PreviewOwner::OptionsBar => {
            let hidden = chrome.hidden || chrome.chrome_hidden;
            let revealed = chrome.revealed == Some(craft::ui::runtime::env::RevealEdge::Top);
            app.ui.panels.options_bar
                && (!hidden || revealed)
                && app.ui.tool.is_type()
                && crate::dialogs::canvas_input::drag_hint(app).is_none()
                && app.ui.transform.is_none()
                && !crate::symmetry_ui::is_open(app)
                && crate::puppet_ui::bar_key(app).is_none()
                && crate::perspective_ui::bar_key(app).is_none()
        }
        PreviewOwner::TaskBar => crate::type_tool::task_bar::eligible(app),
        PreviewOwner::CharacterPanel => panel_shown(app, chrome, "character"),
        PreviewOwner::PropertiesPanel => {
            panel_shown(app, chrome, "properties")
                && crate::type_tool::target(app).is_some_and(|(layer, _)| p.layers.iter().any(|l| l.0 == layer) && !mask_shown(app, layer))
        }
    }
}

/// The Properties panel shows the mask controls of type layer `layer` in place of its Character controls (#23896).
fn mask_shown(app: &PhotocraftApp, layer: u64) -> bool {
    let Some(l) = app.session.active().and_then(|st| st.doc.layer(LayerId(layer))) else { return false };
    crate::mask_props_ui::targeted(app, l) || crate::mask_props_ui::vector_targeted(app, l)
}

/// Whether panel `id` shows: in front in the layout, and not hidden with the shell's panels unless an edge reveal
/// shows them again.
pub(crate) fn panel_shown(app: &PhotocraftApp, chrome: craft::ui::shell::ChromeState, id: &str) -> bool {
    let hidden = chrome.hidden || chrome.chrome_hidden || chrome.panels_hidden;
    let revealed = matches!(chrome.revealed, Some(craft::ui::runtime::env::RevealEdge::Start | craft::ui::runtime::env::RevealEdge::End));
    (!hidden || revealed || crate::panel_docking::shows_over_hidden(app, id)) && crate::panel_docking::is_front(app, id)
}

/// Follows the family a font picker or the type bar reports: `preview` is the family under the
/// pointer or keyboard lead (`None`: none, which ends the preview), `rested` the one the lead has
/// rested on. An installed family previews at once. A served family is not on the box yet and
/// previewing it asks the host for the whole family, so it previews only once `rested` names it;
/// sweeping a menu would otherwise download every family the pointer passes.
#[cfg(test)]
pub(crate) fn follow(app: &mut PhotocraftApp, preview: Option<&str>, rested: Option<&str>) {
    follow_from(app, None, preview, rested);
}

/// Follows a hovered family reported by `owner`. Ending reports clear only the preview owned by
/// that control so another font control's preview stays intact (#5152).
pub(crate) fn follow_from(app: &mut PhotocraftApp, owner: Option<PreviewOwner>, preview: Option<&str>, rested: Option<&str>) {
    let Some(family) = preview else {
        if app.type_font_preview.as_ref().is_some_and(|p| p.family.is_some() && (owner.is_none() || p.owner == owner)) {
            clear(app);
        }
        return;
    };
    let installed = match availability(family, false) {
        Some(found) => found,
        // The engine is busy and its family list does not know the family: a family the host serves still waits for
        // a rest, any other previews now and the canvas shows it once the engine is free. The font list reports a
        // hover once, so dropping it here would lose it.
        None => !photocraft_text::served::families().iter().any(|f| f == family),
    };
    if installed || rested == Some(family) {
        set_with_owner(app, owner, family.to_owned());
    }
}

/// What the canvas shows of the preview, for its version (`region_versions::canvas`): the hovered family's key, the
/// rendered one's and whether a background render has finished. The hover is input to the font list, not to the
/// canvas, and a background render lands with no input at all.
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<(u64, Option<u64>, bool, bool)> {
    let p = app.type_font_preview.as_ref().filter(|p| p.family.is_some() && owner_shown(app))?;
    // A finished stale render frees the render slot, so the hovered family can start.
    let done = p.running.as_ref().is_some_and(|r| r.done.load(Ordering::Acquire)) || p.stale.as_ref().is_some_and(|d| d.load(Ordering::Acquire));
    // A family found once the shared text engine is free again: the canvas asks for it then.
    let installed = p.ready(false).flatten().unwrap_or(false);
    Some((p.key, p.shown.as_ref().map(|(key, _)| *key), done, installed))
}

/// Whether hovered families render in the background here.
fn in_background(app: &PhotocraftApp) -> bool {
    cfg!(not(target_arch = "wasm32")) && app.background_jobs
}

/// The document to show for document `idx`: the session document with the newest rendered hovered family, or `None`
/// (the document itself) while there is none.
pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    if !owner_shown(app) {
        clear(app);
        return None;
    }
    let p = app.type_font_preview.as_ref()?;
    let st = app.session.documents().get(idx)?;
    if st.doc.id != p.document || st.revision != p.revision {
        return None;
    }
    // A served family not fetched yet shows the document until it arrives.
    // Without background jobs the preview renders here and waits for the engine anyway.
    let wait = !in_background(app);
    match p.ready(wait) {
        Some(Some(true)) => {}
        // The engine is busy and its family list does not know the family yet: ask again shortly, never wait.
        Some(None) => {
            app.ctx().request_repaint_after(BUSY_RETRY);
            return None;
        }
        _ => return None,
    }
    if in_background(app) {
        poll(app);
        spawn_if_idle(app, idx);
    } else if app.type_font_preview.as_ref().is_some_and(|p| p.shown.as_ref().is_none_or(|(key, _)| *key != p.key)) {
        render_here(app, idx);
    }
    let p = app.type_font_preview.as_ref()?;
    // The hovered family failed to render: the document shows, not an earlier family's preview.
    if p.failed == Some(p.key) {
        return None;
    }
    let (key, doc) = p.shown.as_ref()?;
    Some((doc.clone(), *key))
}

/// How soon the canvas asks again for a family [`availability`] could not answer while the engine was busy.
const BUSY_RETRY: std::time::Duration = std::time::Duration::from_millis(50);

/// Whether `family` is installed, `None` while the shared text engine is busy and its family list lacks the family
/// (unless `wait`, which waits for the engine then).
///
/// Asked on the UI thread for every hovered family and every canvas frame, while a background render may hold the
/// shared text engine for its layout, so there it never waits for the engine. Fonts are only ever added, so a family
/// that any list of the engine's families ([`FAMILIES`]) has is installed. For a family the list lacks (a font
/// registered since, or a hidden family the list leaves out) it asks the engine itself without waiting, and rebuilds
/// the list when the font generation has moved. While the engine is busy that answer is unknown: the canvas shows the
/// document and asks again ([`BUSY_RETRY`], and [`canvas_key`] changes once the family is found). The first call of
/// the process waits for the startup font scan, as every use of [`photocraft_text::shared`] does.
fn availability(family: &str, wait: bool) -> Option<bool> {
    let generation = photocraft_text::fonts::shared_generation();
    let key = family_key(family);
    let mut known = FAMILIES.lock().unwrap_or_else(PoisonError::into_inner);
    if known.as_ref().is_some_and(|(_, names)| names.contains(&key)) {
        return Some(true);
    }
    let mut engine = match photocraft_text::shared().try_lock() {
        Ok(engine) => engine,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) if wait => photocraft_text::shared().lock().unwrap_or_else(PoisonError::into_inner),
        Err(TryLockError::WouldBlock) => return None,
    };
    if known.as_ref().is_none_or(|(seen, _)| *seen != generation) {
        *known = Some((generation, engine.fonts.families().iter().map(|f| family_key(f)).collect()));
    }
    Some(engine.fonts.has_family(family))
}

/// The installed families of the shared text engine at a font generation (`photocraft_text::fonts::shared_generation`),
/// by [`family_key`], so [`installed`] can answer while a layout holds the engine.
static FAMILIES: Mutex<Option<(u64, HashSet<String>)>> = Mutex::new(None);

/// A family name as the engine matches it: letter case does not count.
fn family_key(family: &str) -> String {
    family.chars().flat_map(char::to_lowercase).collect()
}

/// The type layers a preview renders, each with its id.
type StyledLayers = Vec<(LayerId, TextLayer)>;

/// The preview's text layers in document `idx`, with the hovered family set on the previewed characters, and the
/// document's resolution and pixel format for rendering them. `None` when the family isn't installed yet or a layer
/// is no text layer.
fn styled(app: &PhotocraftApp, idx: usize) -> Option<(StyledLayers, f32, PixelFormat)> {
    let p = app.type_font_preview.as_ref()?;
    // While the engine is busy the family counts: the layout waits for the engine anyway.
    if p.ready(false)? == Some(false) {
        return None;
    }
    let st = app.session.documents().get(idx)?;
    let mut layers = Vec::with_capacity(p.layers.len());
    for &id in &p.layers {
        let LayerContent::Text(t) = &st.doc.layer(id)?.content else { return None };
        let mut t = t.clone();
        let (start, end) = p.range.map_or((0, t.text.len()), |[a, b]| (photocraft_text::byte_index(&t.text, a), photocraft_text::byte_index(&t.text, b)));
        if p.paragraphs {
            photocraft_engine::type_cmds::style_paragraphs(&mut t, start, end, &|style| {
                photocraft_engine::type_cmds::apply_para_props(style, &p.props);
            });
        } else {
            photocraft_engine::type_cmds::style_range(&mut t, start, end, &|style| {
                photocraft_engine::type_cmds::apply_char_props(style, &p.props);
            });
        }
        layers.push((id, t));
    }
    Some((layers, st.doc.resolution_dpi, st.doc.pixel_format()))
}

/// Renders the hovered family on the UI thread and shows it.
fn render_here(app: &mut PhotocraftApp, idx: usize) {
    let Some((mut layers, dpi, format)) = styled(app, idx) else { return };
    for (_, t) in &mut layers {
        photocraft_engine::type_cmds::refresh_at(dpi, format, t);
    }
    let Some(key) = app.type_font_preview.as_ref().map(|p| p.key) else { return };
    publish(app, idx, key, layers);
}

/// Shows the session document with the preview's layers replaced by `layers`, a render of the family with `key`.
fn publish(app: &mut PhotocraftApp, idx: usize, key: u64, layers: Vec<(LayerId, TextLayer)>) {
    let Some(st) = app.session.documents().get(idx) else { return };
    let mut doc = (*st.doc).clone();
    let mut area = Rect::EMPTY;
    for (layer, t) in layers {
        let Some(l) = doc.layer_mut(layer) else { return };
        let LayerContent::Text(text) = &mut l.content else { return };
        *text = t;
        area = area.union(&doc.layer(layer).and_then(|l| l.surface()).map_or(Rect::EMPTY, |surface| surface.tile_bounds()));
    }
    let shown = Arc::new(photocraft_engine::mode_cmds::display_document(&doc).unwrap_or(doc));
    let Some(p) = app.type_font_preview.as_mut() else { return };
    if p.areas.len() >= 128 {
        p.areas.pop_front();
    }
    p.areas.push_back((key, area));
    p.shown = Some((key, shown));
}

/// Takes a finished background render, if there is one, and shows it: a render of a family the pointer has left is
/// still newer than what the canvas shows.
fn poll(app: &mut PhotocraftApp) {
    let Some(p) = app.type_font_preview.as_mut() else { return };
    let Some(r) = p.running.as_ref() else { return };
    let result = match r.rx.try_recv() {
        Ok(surface) => surface,
        Err(TryRecvError::Disconnected) => None,
        Err(TryRecvError::Empty) => return,
    };
    let Some(done) = p.running.take() else { return };
    let Some(surfaces) = result else {
        // A failure holds back retries only for the hover that started it: a pointer that left the family and came
        // back before the failure landed tries it again.
        if done.attempt == p.attempt {
            p.failed = Some(done.key);
        }
        return;
    };
    // The hovered family is shown already (the pointer came back to it): this render is of another family.
    if done.key != p.key && p.shown.as_ref().is_some_and(|(k, _)| *k == p.key) {
        return;
    }
    let Some(idx) = app.session.documents().iter().position(|st| st.doc.id == p.document && st.revision == p.revision) else { return };
    let mut layers = done.layers;
    for ((_, t), surface) in layers.iter_mut().zip(surfaces) {
        t.cache = Some(surface);
        t.cache_from_file = Some(false);
    }
    publish(app, idx, done.key, layers);
}

/// Starts a background render of the hovered family if none runs (a stale one included) and it isn't shown already.
fn spawn_if_idle(app: &mut PhotocraftApp, idx: usize) {
    let Some(p) = app.type_font_preview.as_mut() else { return };
    if p.stale.as_ref().is_some_and(|d| !d.load(Ordering::Acquire)) {
        return;
    }
    p.stale = None;
    let (key, attempt) = (p.key, p.attempt);
    if p.running.is_some() || p.failed == Some(key) || p.shown.as_ref().is_some_and(|(k, _)| *k == key) {
        return;
    }
    let Some((layers, dpi, format)) = styled(app, idx) else { return };
    let running = spawn(key, attempt, layers, dpi, format, app.ctx().clone());
    if let Some(p) = app.type_font_preview.as_mut() {
        #[cfg(test)]
        {
            p.spawned += 1;
        }
        if running.is_none() {
            p.failed = Some(key);
        }
        p.running = running;
    }
}

/// Starts a worker thread that renders `layers` and sends back their pixels; `None` if no thread could be started.
fn spawn(key: u64, attempt: u64, layers: Vec<(LayerId, TextLayer)>, dpi: f32, format: PixelFormat, ctx: egui::Context) -> Option<Running> {
    let (tx, rx) = std::sync::mpsc::channel();
    let done = Arc::new(AtomicBool::new(false));
    let (worker_layers, worker_done) = (layers.clone(), done.clone());
    #[cfg(test)]
    let gate = tests::GATE.with(|g| g.borrow().clone());
    #[cfg(test)]
    let fail = tests::FAIL.with(std::cell::Cell::get);
    std::thread::Builder::new()
        .name("type-font-preview".into())
        .spawn(move || {
            #[cfg(test)]
            tests::wait(gate.as_ref());
            // A panic leaves this family unpreviewed; the document stays as it is.
            let surface = std::panic::catch_unwind(AssertUnwindSafe(|| {
                worker_layers.iter().map(|(_, t)| crate::type_box_preview::render(t, dpi, format, 1)).collect::<Option<Vec<Surface>>>()
            }))
            .ok()
            .flatten();
            #[cfg(test)]
            let surface = surface.filter(|_| !fail);
            // The receiver is gone when the preview ended or moved to another layer meanwhile.
            let _ = tx.send(surface);
            worker_done.store(true, Ordering::Release);
            ctx.request_repaint();
        })
        .ok()?;
    Some(Running { key, attempt, layers, rx, done })
}

#[cfg(test)]
pub(crate) fn set(app: &mut PhotocraftApp, family: String) {
    set_with_owner(app, None, family);
}

fn set_with_owner(app: &mut PhotocraftApp, owner: Option<PreviewOwner>, family: String) {
    // A caret's font formats subsequent typing, not the existing layer's pixels.
    if app.ui.text_edit.as_ref().is_some_and(|ed| ed.caret == ed.anchor) {
        clear(app);
        return;
    }
    let Some((layer, range)) = crate::type_tool::target(app) else {
        clear(app);
        return;
    };
    let layer = LayerId(layer);
    let Some(st) = app.session.active() else {
        clear(app);
        return;
    };
    if !matches!(st.doc.layer(layer).map(|l| &l.content), Some(LayerContent::Text(_))) {
        clear(app);
        return;
    }
    photocraft_text::served::request(&family);
    let props = json!({"font": family});
    show(app, owner, vec![layer], range, family, props, false);
}

/// Previews the face a Match Font row stands for on `layers` (the selected type layers); `props`
/// are its character keys (`type_match_font_cmds::Face::props`). The document is not touched.
pub(crate) fn set_face(app: &mut PhotocraftApp, layers: Vec<LayerId>, family: String, props: Value) {
    let Some(st) = app.session.active() else {
        clear(app);
        return;
    };
    if layers.is_empty() || !layers.iter().all(|id| matches!(st.doc.layer(*id).map(|l| &l.content), Some(LayerContent::Text(_)))) {
        clear(app);
        return;
    }
    show(app, None, layers, None, family, props, false);
}

/// Previews paragraph keys (`type.setStyle`'s) on the paragraphs of `layer` that the characters `range` touch, a bare
/// caret's own included. The document is not touched.
pub(crate) fn set_paragraphs(app: &mut PhotocraftApp, layer: LayerId, range: [usize; 2], props: Value) {
    let text = app.session.active().is_some_and(|st| matches!(st.doc.layer(layer).map(|l| &l.content), Some(LayerContent::Text(_))));
    if text {
        show(app, None, vec![layer], Some(range), String::new(), props, true);
    } else {
        clear_paragraphs(app);
    }
}

/// Ends a preview [`set_paragraphs`] started; a font's stays.
pub(crate) fn clear_paragraphs(app: &mut PhotocraftApp) {
    if app.type_font_preview.as_ref().is_some_and(|p| p.paragraphs) {
        clear(app);
    }
}

fn show(app: &mut PhotocraftApp, owner: Option<PreviewOwner>, layers: Vec<LayerId>, range: Option<[usize; 2]>, family: String, props: Value, paragraphs: bool) {
    let Some(st) = app.session.active() else {
        clear(app);
        return;
    };
    let (doc_id, revision) = (st.doc.id, st.revision);
    let same_target =
        |p: &TypeFontPreview| p.paragraphs == paragraphs && p.document == doc_id && p.revision == revision && p.layers == layers && p.range == range;
    if let Some(p) = app.type_font_preview.as_mut().filter(|p| p.family.as_deref() == Some(family.as_str()) && p.props == props && same_target(p)) {
        p.owner = owner;
        return;
    }
    let original_area = layers.iter().filter_map(|id| st.doc.layer(*id).and_then(|l| l.surface())).fold(Rect::EMPTY, |all, s| all.union(&s.tile_bounds()));
    let key = preview_key(revision, &layers, range, &family, &props);
    // Another family of the same text keeps what is rendered and rendering: the canvas shows it until the new
    // family's render lands. A failed family is tried again once the pointer comes back to it.
    if let Some(p) = app.type_font_preview.as_mut().filter(|p| same_target(p)) {
        p.owner = owner;
        p.family = Some(family);
        p.props = props;
        p.key = key;
        p.attempt = p.attempt.wrapping_add(1);
        p.failed = None;
        return;
    }
    // A render of the previous target still holds the render slot until it finishes.
    let stale = app.type_font_preview.take().and_then(|p| p.running.map(|r| r.done).or(p.stale));
    app.type_font_preview = Some(TypeFontPreview {
        document: doc_id,
        revision,
        layers,
        range,
        owner,
        family: Some(family),
        props,
        paragraphs,
        key,
        attempt: 0,
        shown: None,
        running: None,
        stale,
        failed: None,
        original_area,
        areas: VecDeque::new(),
        #[cfg(test)]
        spawned: 0,
    });
}

/// The family the preview shows now, if any.
pub(crate) fn shown_family(app: &PhotocraftApp) -> Option<&str> {
    app.type_font_preview.as_ref().and_then(|p| p.family.as_deref()).filter(|family| !family.is_empty())
}

/// Ends the preview. A render still computing becomes stale: its result is dropped when it lands, and it keeps the
/// render slot until then.
pub(crate) fn clear(app: &mut PhotocraftApp) {
    if let Some(p) = app.type_font_preview.as_mut()
        && p.family.is_some()
    {
        p.family = None;
        p.owner = None;
        p.shown = None;
        if let Some(r) = p.running.take() {
            p.stale = Some(r.done);
        }
        p.failed = None;
        app.ctx().request_repaint();
    }
}

pub(crate) fn damage(app: &PhotocraftApp, doc: DocId, revision: u64, before: u64, after: u64) -> Option<Rect> {
    if before == after {
        return None;
    }
    let p = app.type_font_preview.as_ref().filter(|p| p.document == doc && p.revision == revision)?;
    // Under the Type Mask preview the shown keys carry its tag, and its base key stands for the session document.
    let mask_base = app.ui.text_edit.as_ref().map(|e| crate::canvas::type_mask_base_key(LayerId(e.layer)));
    let area = |key: u64| {
        if key == 0 || Some(key) == mask_base {
            return Some(p.original_area);
        }
        let key = key & !crate::canvas::TYPE_MASK_PREVIEW;
        p.areas.iter().find(|(k, _)| *k == key).map(|(_, r)| *r)
    };
    Some(area(before)?.union(&area(after)?))
}

fn preview_key(revision: u64, layers: &[LayerId], range: Option<[usize; 2]>, family: &str, props: &Value) -> u64 {
    let range_key = range.map_or(0, |[start, end]| (start as u64).rotate_left(17) ^ end as u64);
    let layer_key = layers.iter().fold(0u64, |h, id| h.wrapping_mul(0x100_0000_01b3) ^ id.0);
    let seed = revision.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ layer_key ^ range_key;
    let h = family.bytes().chain(props.to_string().into_bytes()).fold(seed, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b)));
    // Without the Type Mask preview's tag bit, so clearing it in [`damage`] gives this key back.
    (h & (TAG - 1) & !crate::canvas::TYPE_MASK_PREVIEW) | TAG
}

#[cfg(test)]
mod tests {
    use std::sync::Condvar;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::Services;

    type Gate = Arc<(Mutex<bool>, Condvar)>;

    thread_local! {
        /// While set and closed, the background renders this thread starts wait before computing.
        pub(super) static GATE: std::cell::RefCell<Option<Gate>> = const { std::cell::RefCell::new(None) };
        /// While set, the background renders this thread starts report failure, as a render that panicked does.
        pub(super) static FAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Holds a render back until `gate` opens.
    pub(super) fn wait(gate: Option<&Gate>) {
        if let Some(gate) = gate {
            let mut open = gate.0.lock().unwrap_or_else(PoisonError::into_inner);
            while !*open {
                open = gate.1.wait(open).unwrap_or_else(PoisonError::into_inner);
            }
        }
    }

    /// Holds every background render this thread starts until the returned gate opens.
    fn hold() -> Gate {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        GATE.with(|g| *g.borrow_mut() = Some(gate.clone()));
        gate
    }

    fn open(gate: &Gate) {
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
    }

    /// Waits for the running background render to send its result.
    fn finish(app: &PhotocraftApp) {
        let start = Instant::now();
        while app.type_font_preview.as_ref().and_then(|p| p.running.as_ref()).is_some_and(|r| !r.done.load(Ordering::Acquire)) {
            assert!(start.elapsed() < Duration::from_secs(300), "the render finishes");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The family of the first character of the type layer in what the canvas shows, `None` for the document itself.
    fn shown_family(app: &mut PhotocraftApp) -> Option<String> {
        let (doc, _) = display_doc(app, 0)?;
        let layer = app.session.active().unwrap().active_layer.unwrap();
        let LayerContent::Text(t) = &doc.layer(layer).unwrap().content else { panic!("type layer") };
        Some(t.char_runs()[0].style.font_family.clone())
    }

    /// Installed families other than the layer's Inter.
    fn other_families(n: usize) -> Vec<String> {
        let all = crate::type_tool::families();
        let found: Vec<String> = all.iter().filter(|f| f.as_str() != "Inter" && availability(f, true) == Some(true)).take(n).cloned().collect();
        assert_eq!(found.len(), n, "enough installed families");
        found
    }

    fn spawned(app: &PhotocraftApp) -> usize {
        app.type_font_preview.as_ref().map_or(0, |p| p.spawned)
    }

    /// #13488: with background jobs, hovering a family returns at once with the document shown while the family
    /// renders; families passed while a render runs are never rendered, and the newest hovered one is.
    #[test]
    fn hovered_families_render_in_the_background_and_the_newest_wins() {
        let mut app = app_with_type_layer();
        app.background_jobs = true;
        let [a, b, c] = <[String; 3]>::try_from(other_families(3)).unwrap();
        let gate = hold();
        follow(&mut app, Some(&a), None);
        assert_eq!(shown_family(&mut app), None, "the document shows while the first family renders");
        follow(&mut app, Some(&b), None);
        assert_eq!(shown_family(&mut app), None);
        follow(&mut app, Some(&c), None);
        assert_eq!(shown_family(&mut app), None);
        assert_eq!(spawned(&app), 1, "one render at a time");
        let before = canvas_key(&app);
        open(&gate);
        finish(&app);
        assert_ne!(canvas_key(&app), before, "a finished render changes the canvas version, so the canvas takes it");
        assert_eq!(shown_family(&mut app).as_deref(), Some(a.as_str()), "the finished render is newer than the document");
        assert_eq!(spawned(&app), 2, "the next render starts once one lands");
        finish(&app);
        assert_eq!(shown_family(&mut app).as_deref(), Some(c.as_str()), "the newest hovered family renders, not the one passed");
        assert_eq!(spawned(&app), 2, "the family passed on the way is never rendered");
        follow(&mut app, Some(&c), None);
        assert_eq!(shown_family(&mut app).as_deref(), Some(c.as_str()));
        assert_eq!(spawned(&app), 2, "resting on a rendered family renders nothing again");
        follow(&mut app, None, None);
        assert_eq!(shown_family(&mut app), None, "leaving the list shows the document");
        GATE.with(|g| *g.borrow_mut() = None);
    }

    /// Ending the preview while a render computes leaves that render the only one: the next hovered family starts once
    /// it finishes, and its result is dropped.
    #[test]
    fn a_render_of_an_ended_preview_holds_back_the_next_one() {
        let mut app = app_with_type_layer();
        app.background_jobs = true;
        let [a, b] = <[String; 2]>::try_from(other_families(2)).unwrap();
        let gate = hold();
        follow(&mut app, Some(&a), None);
        assert_eq!(shown_family(&mut app), None, "the document shows while the first family renders");
        let first = app.type_font_preview.as_ref().and_then(|p| p.running.as_ref()).map(|r| r.done.clone()).expect("a render runs");
        follow(&mut app, None, None);
        follow(&mut app, Some(&b), None);
        assert_eq!(shown_family(&mut app), None, "the document shows while the ended preview's render computes");
        assert_eq!(spawned(&app), 1, "no second render starts while the first computes");
        let before = canvas_key(&app);
        open(&gate);
        let start = Instant::now();
        while !first.load(Ordering::Acquire) {
            assert!(start.elapsed() < Duration::from_secs(300), "the first render finishes");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_ne!(canvas_key(&app), before, "the freed render slot changes the canvas version, so the next render starts");
        assert_eq!(shown_family(&mut app), None, "the ended preview's render is not shown");
        assert_eq!(spawned(&app), 2, "the hovered family starts once the first render finished");
        finish(&app);
        assert_eq!(shown_family(&mut app).as_deref(), Some(b.as_str()), "the hovered family shows");
        GATE.with(|g| *g.borrow_mut() = None);
    }

    /// A family whose render failed is not tried again while it stays hovered, but is once the pointer comes back to
    /// it from another family.
    #[test]
    fn a_failed_family_renders_again_when_hovered_again() {
        let mut app = app_with_type_layer();
        app.background_jobs = true;
        let [a, b] = <[String; 2]>::try_from(other_families(2)).unwrap();
        FAIL.with(|f| f.set(true));
        follow(&mut app, Some(&a), None);
        let _ = display_doc(&mut app, 0);
        finish(&app);
        FAIL.with(|f| f.set(false));
        assert_eq!(shown_family(&mut app), None, "a failed render shows the document");
        assert_eq!(shown_family(&mut app), None);
        assert_eq!(spawned(&app), 1, "a failed family is not tried again while it stays hovered");
        follow(&mut app, Some(&b), None);
        let _ = display_doc(&mut app, 0);
        finish(&app);
        assert_eq!(shown_family(&mut app).as_deref(), Some(b.as_str()));
        follow(&mut app, Some(&a), None);
        let _ = display_doc(&mut app, 0);
        finish(&app);
        assert_eq!(shown_family(&mut app).as_deref(), Some(a.as_str()), "coming back to a failed family tries it again");
        assert_eq!(spawned(&app), 3);
    }

    /// A render that fails after the pointer left its family and came back belongs to the earlier hover: the family is
    /// tried again for the new one.
    #[test]
    fn a_failure_of_an_earlier_hover_does_not_hold_back_the_family() {
        let mut app = app_with_type_layer();
        app.background_jobs = true;
        let [a, b] = <[String; 2]>::try_from(other_families(2)).unwrap();
        let gate = hold();
        FAIL.with(|f| f.set(true));
        follow(&mut app, Some(&a), None);
        assert_eq!(shown_family(&mut app), None, "the first family's render starts");
        FAIL.with(|f| f.set(false));
        follow(&mut app, Some(&b), None);
        follow(&mut app, Some(&a), None);
        open(&gate);
        finish(&app);
        assert_eq!(shown_family(&mut app), None, "the failed render shows the document");
        assert_eq!(spawned(&app), 2, "the family hovered again renders again");
        finish(&app);
        assert_eq!(shown_family(&mut app).as_deref(), Some(a.as_str()), "the new hover's render shows");
        GATE.with(|g| *g.borrow_mut() = None);
    }

    /// A render of a family the pointer left must not replace the preview of the family it came back to, nor start
    /// another render.
    #[test]
    fn a_render_of_a_family_left_does_not_replace_the_shown_hovered_one() {
        let mut app = app_with_type_layer();
        app.background_jobs = true;
        let [a, b] = <[String; 2]>::try_from(other_families(2)).unwrap();
        follow(&mut app, Some(&a), None);
        let _ = display_doc(&mut app, 0);
        finish(&app);
        assert_eq!(shown_family(&mut app).as_deref(), Some(a.as_str()));
        let gate = hold();
        follow(&mut app, Some(&b), None);
        let _ = display_doc(&mut app, 0);
        assert_eq!(spawned(&app), 2, "the second family renders");
        follow(&mut app, Some(&a), None);
        open(&gate);
        finish(&app);
        assert_eq!(shown_family(&mut app).as_deref(), Some(a.as_str()), "the family hovered again stays shown");
        assert_eq!(spawned(&app), 2, "no render is wasted on it");
        GATE.with(|g| *g.borrow_mut() = None);
    }

    /// A failed render of the hovered family shows the document, not an earlier family's preview.
    #[test]
    fn a_failed_hovered_family_shows_the_document_not_the_earlier_preview() {
        let mut app = app_with_type_layer();
        app.background_jobs = true;
        let [a, b] = <[String; 2]>::try_from(other_families(2)).unwrap();
        follow(&mut app, Some(&a), None);
        let _ = display_doc(&mut app, 0);
        finish(&app);
        assert_eq!(shown_family(&mut app).as_deref(), Some(a.as_str()));
        FAIL.with(|f| f.set(true));
        follow(&mut app, Some(&b), None);
        let _ = display_doc(&mut app, 0);
        finish(&app);
        FAIL.with(|f| f.set(false));
        assert_eq!(shown_family(&mut app), None, "the failed family shows the document");
    }

    /// The background render shows the same pixels as the render on the UI thread.
    #[test]
    fn a_background_render_draws_what_the_ui_thread_draws() {
        let pixels = |background: bool| {
            let mut app = app_with_type_layer();
            app.background_jobs = background;
            let family = other_families(1).remove(0);
            follow(&mut app, Some(&family), None);
            let _ = display_doc(&mut app, 0);
            finish(&app);
            let (doc, _) = display_doc(&mut app, 0).expect("preview document");
            let layer = app.session.active().unwrap().active_layer.unwrap();
            let LayerContent::Text(t) = &doc.layer(layer).unwrap().content else { panic!("type layer") };
            let surface = t.cache.clone().expect("rendered pixels");
            let r = surface.content_bounds();
            assert!(!r.is_empty(), "the preview has ink");
            let rows: Vec<Vec<_>> = (r.y0..r.y1).map(|y| (r.x0..r.x1).map(|x| surface.rgba(x, y)).collect()).collect();
            (r, rows)
        };
        assert_eq!(pixels(true), pixels(false));
    }

    /// #13488: a background render holds the shared text engine while it lays out. Hovering another family, and the
    /// canvas asking for the preview, must not wait for that layout.
    #[test]
    fn a_hover_change_does_not_wait_for_a_layout_in_flight() {
        let mut app = app_with_type_layer();
        app.background_jobs = true;
        let [a, b] = <[String; 2]>::try_from(other_families(2)).unwrap();
        let gate = hold();
        follow(&mut app, Some(&a), None);
        assert_eq!(shown_family(&mut app), None, "the first family's render starts");
        assert_eq!(spawned(&app), 1);
        // Another thread holds the engine, as that render's layout does, until this test lets go or a minute passes.
        let (held_tx, held_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _engine = photocraft_text::shared().lock().unwrap_or_else(PoisonError::into_inner);
            let _ = held_tx.send(());
            release_rx.recv_timeout(Duration::from_secs(60)).is_ok()
        });
        held_rx.recv().unwrap();
        follow(&mut app, Some(&b), None);
        assert_eq!(previewed(&app), Some(b.as_str()), "the hovered installed family previews while the engine is busy");
        assert_eq!(shown_family(&mut app), None, "the canvas keeps the document while the layout runs");
        let _ = release_tx.send(());
        assert!(holder.join().unwrap(), "the hover and the canvas returned while the layout still held the engine");
        open(&gate);
        finish(&app);
        assert_eq!(shown_family(&mut app).as_deref(), Some(a.as_str()));
        finish(&app);
        assert_eq!(shown_family(&mut app).as_deref(), Some(b.as_str()), "the hovered family renders once the layout is done");
        GATE.with(|g| *g.borrow_mut() = None);
    }

    /// #13488: a font registered while a layout holds the shared text engine moves the font generation. The next hover
    /// and canvas frame must not wait for that layout to rebuild the family list: a family an earlier list has still
    /// previews, and one it lacks is found once the engine is free.
    #[test]
    fn a_new_font_generation_does_not_wait_for_a_layout_in_flight() {
        const ADDED: &str = "Font Hover Generation Test";
        let mut app = app_with_type_layer();
        app.background_jobs = true;
        let [a, b] = <[String; 2]>::try_from(other_families(2)).unwrap();
        let gate = hold();
        follow(&mut app, Some(&a), None);
        assert_eq!(shown_family(&mut app), None, "the first family's render starts");
        // Another thread holds the engine, as a layout does, and registers a font meanwhile.
        let (held_tx, held_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let mut engine = photocraft_text::shared().lock().unwrap_or_else(PoisonError::into_inner);
            let added = engine.fonts.register_font_data_as(photocraft_text::fonts::INTER_REGULAR.to_vec(), ADDED);
            let _ = held_tx.send(added);
            release_rx.recv_timeout(Duration::from_secs(60)).is_ok()
        });
        assert!(!held_rx.recv().unwrap().is_empty(), "the font registers");
        follow(&mut app, Some(&b), None);
        assert_eq!(previewed(&app), Some(b.as_str()), "a family the earlier list has previews while the engine is busy");
        follow(&mut app, Some(ADDED), None);
        assert_eq!(previewed(&app), Some(ADDED), "a family the list lacks still previews while the engine is busy");
        assert_eq!(shown_family(&mut app), None, "the canvas shows the document while the engine is busy");
        let before = canvas_key(&app);
        let _ = release_tx.send(());
        assert!(holder.join().unwrap(), "the hover and the canvas returned while the layout still held the engine");
        // Other tests of this process may hold the engine for a moment too.
        let start = Instant::now();
        while availability(ADDED, false).is_none() {
            assert!(start.elapsed() < Duration::from_secs(300), "the engine is free again");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_ne!(canvas_key(&app), before, "the canvas asks again once the engine is free");
        open(&gate);
        finish(&app);
        let _ = display_doc(&mut app, 0);
        finish(&app);
        assert_eq!(shown_family(&mut app).as_deref(), Some(ADDED), "the family registered meanwhile renders");
        GATE.with(|g| *g.borrow_mut() = None);
    }

    fn previewed(app: &PhotocraftApp) -> Option<&str> {
        app.type_font_preview.as_ref().and_then(|p| p.family.as_deref())
    }

    fn app_with_type_layer() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.run("type.create", json!({"text": "Sample", "font": "Inter", "size": 18})).unwrap();
        app
    }

    #[test]
    fn a_served_family_is_asked_for_only_once_the_pointer_rests_on_its_row() {
        // Families the host serves but hasn't sent (own names: the served catalog is process-wide).
        let (a, b) = ("Served Hover Rest A", "Served Hover Rest B");
        let (fonts, _) = photocraft_text::served::parse_manifest(&format!("{a} | Regular | fonts/a/A.ttf\n{b} | Regular | fonts/b/B.ttf\n"));
        {
            let _catalog = crate::served_fonts::changing_catalog();
            photocraft_text::served::add_fonts(&fonts);
        }
        let mut app = app_with_type_layer();

        // Passing over rows, or resting on another row, asks for nothing.
        follow(&mut app, Some(a), None);
        follow(&mut app, Some(b), None);
        follow(&mut app, Some(a), Some(b));
        assert_eq!(previewed(&app), None);

        // Resting on a row asks for the family and previews it.
        follow(&mut app, Some(a), Some(a));
        assert_eq!(previewed(&app), Some(a));

        // Leaving the menu clears the preview, and the next hover waits for a rest again.
        follow(&mut app, None, None);
        assert_eq!(previewed(&app), None);
        follow(&mut app, Some(a), None);
        assert_eq!(previewed(&app), None);
    }

    #[test]
    fn an_installed_family_previews_at_once() {
        let mut app = app_with_type_layer();
        follow(&mut app, Some("JetBrains Mono"), None);
        assert_eq!(previewed(&app), Some("JetBrains Mono"));
    }
}
