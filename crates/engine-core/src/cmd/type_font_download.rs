//! Type › Resolve Missing Fonts… with `download` (#7532): installs the document's missing font
//! families that the suite's font store lists (craft-libs' `craft-font-store`: the Google Fonts
//! and Noto indexes, and index URLs the user added), then registers them for documents and redraws
//! the type layers that were drawn with a fallback face.
//!
//! The store's rules hold: it downloads only while the user has font downloads turned on (a
//! setting the whole suite shares), every file is checked against the index's size and sha256
//! before it is installed, and a failed install leaves nothing behind. This command never turns
//! downloads on; with them off it says so and changes nothing. Families the index doesn't list,
//! and families the document doesn't miss, are never downloaded.

use std::sync::{Arc, PoisonError};

use craft_font_manager::store::{Installer, Progress};
use photocraft_doc::{Document, TextLayer};
use serde_json::{Value, json};

use super::{missing_font_name, missing_fonts, type_layers};
use crate::{EngineError, Result, Session};

/// Why nothing was downloaded while the user has font downloads off.
const DOWNLOADS_OFF: &str = "downloading fonts is turned off; the user turns it on in the font manager's settings (this command never does)";

/// Why there is nothing to install into (the web build, a machine with no per-user folder).
const NO_STORE: &str = "this build has no font store to install fonts into";

/// `type.resolveMissingFonts` with `"download": true`. A missing face of an installed family is
/// fetched with its family, which is what the store lists (#26999). The reply has the missing fonts
/// after the installs (`missing`, as the reports name them), the families installed (`installed`),
/// the ones the store's index doesn't list (`unavailable`), the ones whose install failed with why
/// (`failed`), the names asked for in `families` that the document doesn't miss (`ignored`), the
/// index sources that couldn't be loaded (`sourceProblems`, which is why a family may be
/// `unavailable`) and `replaced: 0`. Fails, changing nothing, when downloads are off (with a family
/// to install or not), or when every install failed.
pub(super) fn download_missing(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let (missing, fonts) = (missing_fonts(doc), missing_with_families(doc));
    let wanted = requested_families(p)?;
    // Names are matched as the store's index and the engine match them: ignoring case.
    let lower = |f: &str| f.to_lowercase();
    let wanted_lower: Option<Vec<String>> = wanted.as_ref().map(|w| w.iter().map(|f| lower(f)).collect());
    // `families` names a missing font by its family or as the reports name it.
    let is_named = |(name, family): &(String, String), asked: &str| lower(name) == asked || lower(family) == asked;
    let mut targets: Vec<String> = Vec::new();
    for font in &fonts {
        // Spellings that differ only in case are one family of the store: the first one stands for them.
        let is_new = !targets.iter().any(|family| lower(family) == lower(&font.1));
        if is_new && wanted_lower.as_ref().is_none_or(|w| w.iter().any(|asked| is_named(font, asked))) {
            targets.push(font.1.clone());
        }
    }
    let ignored: Vec<String> = wanted.iter().flatten().filter(|name| !fonts.iter().any(|font| is_named(font, &lower(name)))).cloned().collect();
    let mut notes = Notes { ignored, problems: Vec::new() };
    if targets.is_empty() {
        return Ok(reply(missing, &[], &[], Vec::new(), &notes));
    }
    let store = store(s)?;
    if !store.downloads_allowed() {
        return Err(EngineError::Other(DOWNLOADS_OFF.into()));
    }
    let index = store.indexes().map_err(|e| EngineError::Other(format!("the font store's index could not be read: {e}")))?;
    notes.problems = index.problems().iter().map(|p| json!({"source": p.name, "error": p.error})).collect();
    let (listed, unavailable): (Vec<String>, Vec<String>) = targets.into_iter().partition(|f| index.family(f).is_some());
    if listed.is_empty() {
        return Ok(reply(missing, &[], &unavailable, Vec::new(), &notes));
    }
    let mut installed: Vec<String> = Vec::new();
    let mut failed: Vec<Value> = Vec::new();
    for name in &listed {
        let Some(family) = index.family(name) else { continue };
        match store.install(&index, family, &mut |_: Progress| {}) {
            Ok(()) => installed.push(name.clone()),
            Err(e) => failed.push(json!({"family": name, "error": e.to_string()})),
        }
    }
    if installed.is_empty() {
        let why: Vec<String> =
            failed.iter().map(|f| format!("{}: {}", f["family"].as_str().unwrap_or_default(), f["error"].as_str().unwrap_or_default())).collect();
        return Err(EngineError::Other(format!("no font was installed ({})", why.join("; "))));
    }
    new_fonts::register(s);
    let still = missing_fonts(&s.active().ok_or(EngineError::NoDocument)?.doc);
    Ok(reply(still, &installed, &unavailable, failed, &notes))
}

/// The document's missing fonts as the reports name them ([`missing_font_name`]), each with its
/// family, without repeats. The two differ for a missing face of an installed family.
fn missing_with_families(doc: &Document) -> Vec<(String, String)> {
    let layers = type_layers(doc);
    // As in `missing_fonts`: without type, the shared engine's first use is not waited for (#7332).
    if layers.is_empty() {
        return Vec::new();
    }
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(PoisonError::into_inner);
    let mut out: Vec<(String, String)> = Vec::new();
    for run in layers.into_iter().flat_map(TextLayer::char_runs) {
        if let Some(name) = missing_font_name(&mut engine.fonts, &run.style) {
            let font = (name, run.style.font_family);
            if !out.contains(&font) {
                out.push(font);
            }
        }
    }
    out
}

/// What the reply says besides the installs.
struct Notes {
    /// Names in `families` the document doesn't miss.
    ignored: Vec<String>,
    /// The index sources that couldn't be loaded.
    problems: Vec<Value>,
}

fn reply(missing: Vec<String>, installed: &[String], unavailable: &[String], failed: Vec<Value>, notes: &Notes) -> Value {
    json!({
        "missing": missing, "installed": installed, "unavailable": unavailable, "failed": failed,
        "ignored": notes.ignored, "sourceProblems": notes.problems, "replaced": 0
    })
}

/// The `families` param: `None` for every missing family.
fn requested_families(p: &Value) -> Result<Option<Vec<String>>> {
    match p.get("families") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(names)) => names
            .iter()
            .map(|n| n.as_str().map(str::to_string).ok_or_else(|| EngineError::Other("\"families\" lists family names".into())))
            .collect::<Result<Vec<String>>>()
            .map(Some),
        Some(_) => Err(EngineError::Other("\"families\" is a list of family names".into())),
    }
}

/// The store installs go to: the session's (tests), else the suite's store in the user's folder.
fn store(s: &Session) -> Result<Arc<dyn Installer>> {
    if let Some(store) = &s.font_store {
        return Ok(Arc::clone(store));
    }
    default_store().ok_or_else(|| EngineError::Other(NO_STORE.into()))
}

/// The suite's store, which rescans the installed-font catalog after each install, so the fonts
/// reach [`photocraft_text::fonts::installed_catalog`] at once.
#[cfg(not(target_arch = "wasm32"))]
fn default_store() -> Option<Arc<dyn Installer>> {
    let catalog = Arc::clone(photocraft_text::fonts::installed_catalog());
    craft_font_manager::store::SuiteStore::for_user(catalog).map(|store| Arc::new(store) as Arc<dyn Installer>)
}

#[cfg(target_arch = "wasm32")]
fn default_store() -> Option<Arc<dyn Installer>> {
    None
}

/// Registering what the catalog gained, as the desktop shell does for a family the launcher
/// installs (`ui-egui`'s `text::installed_fonts`), so the CLI and MCP see the fonts too.
#[cfg(not(target_arch = "wasm32"))]
mod new_fonts {
    use std::sync::{Arc, PoisonError};

    use photocraft_doc::{Document, LayerContent, TextLayer};

    use crate::{Session, TypeLayerRef};

    /// Registers the fonts the installed catalog gained with the shared text engine and redraws
    /// the type layers that use their families and show our own layout. A layer still showing the
    /// pixels its file came with (a PSD layer not edited yet) keeps them, as it does when its font
    /// is installed from the start. No History step; a clean document stays clean.
    pub(super) fn register(s: &mut Session) {
        // Layers an earlier install could not redraw (their document was busy) are tried again.
        let mut layers = std::mem::take(&mut s.stale_type_layers);
        let engine = photocraft_text::shared();
        let update = {
            let text = engine.lock().unwrap_or_else(PoisonError::into_inner);
            text.fonts.installed_update()
        };
        if let Some(update) = update {
            // Picked before the fonts are in: whether a layer shows our own layout compares its pixels
            // with what the engine draws without them.
            if !update.families.is_empty() {
                for key in pick(s, &update.families) {
                    if !layers.contains(&key) {
                        layers.push(key);
                    }
                }
            }
            engine.lock().unwrap_or_else(PoisonError::into_inner).fonts.apply_installed(update);
        }
        if layers.is_empty() {
            return;
        }
        // A document a background job is computing from is left as it is; its layers are kept in
        // the session to be redrawn by the next install or by the desktop shell once the job ends,
        // and meanwhile at their next edit or with Type › Update All Text Layers.
        s.stale_type_layers = s.refresh_type_layers(&layers);
    }

    /// The type layers of every open document (and of the document as opened, which its first History
    /// snapshot shows) that use one of `families` and show our own layout.
    fn pick(s: &Session, families: &[String]) -> Vec<TypeLayerRef> {
        let mut layers: Vec<TypeLayerRef> = Vec::new();
        for st in s.documents() {
            // The kept one, or the first snapshot once the kept one was released.
            let opened = st.opened_or_first_snapshot();
            // While it still is the open document, a layer picked there is picked in the snapshot
            // too (without checking it twice).
            let shared = opened.is_some_and(|opened| Arc::ptr_eq(opened, &st.doc));
            let first = opened.filter(|_| !shared);
            for (doc, first_snapshot) in std::iter::once((&st.doc, false)).chain(first.map(|d| (d, true))) {
                for (_, _, l) in doc.walk() {
                    if let LayerContent::Text(t) = &l.content
                        && uses_family(t, families)
                        && shows_own_layout(doc, t)
                    {
                        let also = (shared && !first_snapshot).then_some(true);
                        for first_snapshot in std::iter::once(first_snapshot).chain(also) {
                            let key = TypeLayerRef { doc: st.doc.id, layer: l.id, first_snapshot };
                            if !layers.contains(&key) {
                                layers.push(key);
                            }
                        }
                    }
                }
            }
        }
        layers
    }

    /// Does the layer use one of `families`, by name or through the PostScript name a PSD gave?
    fn uses_family(t: &TextLayer, families: &[String]) -> bool {
        t.char_runs().iter().any(|r| {
            families.contains(&r.style.font_family)
                || r.style.postscript_name.as_deref().is_some_and(|ps| families.contains(&photocraft_text::fonts::guess_from_postscript(ps).family))
        })
    }

    /// Whether the layer's pixels are the engine's own layout (not the pixels its file came with).
    fn shows_own_layout(doc: &Document, t: &TextLayer) -> bool {
        let Some(cache) = &t.cache else { return false };
        let mut eng = photocraft_text::shared().lock().unwrap_or_else(PoisonError::into_inner);
        let ours = eng.render(t, doc.resolution_dpi, doc.pixel_format()).1.surface.content_bounds();
        let have = cache.content_bounds();
        [(ours.x0, have.x0), (ours.y0, have.y0), (ours.x1, have.x1), (ours.y1, have.y1)].iter().all(|(a, b)| (a - b).abs() <= 1)
    }
}

#[cfg(target_arch = "wasm32")]
mod new_fonts {
    use crate::Session;

    /// The web build installs no fonts into a store.
    pub(super) fn register(_: &mut Session) {}
}
