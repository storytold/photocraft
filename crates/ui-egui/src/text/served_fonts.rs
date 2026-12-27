//! Fonts a host serves next to the app, for the platform shell that fetches them (the web build;
//! see `photocraft_text::served`): reading the manifest, the families to fetch, and installing
//! what arrived, which registers the files for documents and re-renders the type layers drawn
//! without them. Runtime-manifest deliveries also populate owned UI fallbacks. A build-generated
//! UI font stack takes its served faces through `UiFonts::served_faces`
//! ([`serve`]); the framework's loader fetches them and puts them in the stack.

mod loaded;

pub(crate) use loaded::append as append_loaded;

use std::sync::{Arc, Mutex, PoisonError};

use craft::ui::fonts::{FontFetcher, ServedFace};

use photocraft_doc::{LayerContent, TextLayer};
use photocraft_engine::TypeLayerRef;
pub use photocraft_text::served::{ServedFont, add_families, add_fonts, is_relative_path, parse_manifest, request_for_languages, take_requests};

use crate::PhotocraftApp;

/// Layers whose document was busy with a background job when their font arrived.
static PENDING: Mutex<Vec<TypeLayerRef>> = Mutex::new(Vec::new());

/// The served catalog is process-wide, and every family added while a font menu is open adds a
/// row that egui styles on its next pass, so `Harness::run` takes one more pass per family. Tests
/// that add families hold this for writing ([`changing_catalog`]), and tests that wait for an
/// open font menu to settle hold it for reading ([`steady_catalog`]).
#[cfg(test)]
static CATALOG: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// Held by a test while it adds families to the served catalog.
#[cfg(test)]
pub(crate) fn changing_catalog() -> std::sync::RwLockWriteGuard<'static, ()> {
    CATALOG.write().unwrap_or_else(PoisonError::into_inner)
}

/// Held by a test while it waits for an open font menu to settle: no family is added meanwhile.
#[cfg(test)]
pub(crate) fn steady_catalog() -> std::sync::RwLockReadGuard<'static, ()> {
    CATALOG.read().unwrap_or_else(PoisonError::into_inner)
}

/// The served craft-fonts faces of the UI's font stack and what fetches them.
#[derive(Clone)]
pub struct Served {
    /// The faces the host serves, in the manifest's order.
    pub faces: Vec<ServedFace>,
    /// Fetches a face's file.
    pub fetcher: Arc<dyn FontFetcher>,
}

fn served_id() -> egui::Id {
    egui::Id::unique("photocraft-served-fonts")
}

/// Gives the UI's font stack `faces`, fetched by `fetcher` when text needs them, and installs the stack again. Every
/// later install (a language change) takes them too.
pub fn serve(ctx: &egui::Context, faces: Vec<ServedFace>, fetcher: Arc<dyn FontFetcher>) {
    ctx.data_mut(|d| d.insert_temp(served_id(), Served { faces, fetcher }));
    crate::theme::install_fonts(ctx);
}

/// The served faces of `ctx`'s UI font stack, if the host serves any.
pub(crate) fn served(ctx: &egui::Context) -> Option<Served> {
    ctx.data(|d| d.get_temp::<Served>(served_id()))
}

/// Registers delivered font files (`(family, bytes)`, the family as the manifest lists it) for documents and
/// re-renders the type layers that use those families, or whose text falls back to them (a script
/// fallback, e.g. Arabic set in Inter), and show our own layout. A PSD layer still
/// showing Photoshop's pixels (not edited yet) keeps them, as it does when its font is installed
/// from the start. Successful host deliveries also populate `ctx`'s UI fallbacks. The caller
/// must apply the manifest's integrity check before delivery. Call it every frame: it also retries
/// the layers of a document that was busy.
pub fn install(app: &mut PhotocraftApp, ctx: &egui::Context, delivered: Vec<(String, Vec<u8>)>) {
    let mut ui_changed = false;
    let mut layers = std::mem::take(&mut *PENDING.lock().unwrap_or_else(PoisonError::into_inner));
    if !delivered.is_empty() {
        let families: Vec<String> = delivered.iter().map(|(f, _)| f.clone()).collect();
        // Decided before the fonts are in: "shows our own layout" compares the layer's pixels
        // with what the engine draws now, that is with the fallback font.
        pick(&app.session, &families, &mut layers);
        let mut eng = photocraft_text::shared().lock().unwrap_or_else(PoisonError::into_inner);
        for (family, bytes) in delivered {
            ui_changed |= loaded::cache(ctx, &bytes);
            let added = eng.fonts.register_font_data(bytes);
            if !added.contains(&family) {
                log::warn!("a served font file listed as {family:?} registers {added:?}; the family in fonts/manifest.txt must be the font's own");
            }
        }
    }
    if ui_changed {
        crate::theme::install_fonts(ctx);
    }
    if !layers.is_empty() {
        let busy = app.session.refresh_type_layers(&layers);
        PENDING.lock().unwrap_or_else(PoisonError::into_inner).extend(busy);
    }
}

/// Adds to `layers` the type layers to redraw once `families` arrive (served, or installed while
/// the app runs: `installed_fonts`), in every open document and in its first History snapshot
/// (the document as opened), which is checked on its own: since then its layers may have been
/// edited (a PSD layer re-rendered) or deleted (#6087).
pub(super) fn pick(session: &photocraft_engine::Session, families: &[String], layers: &mut Vec<TypeLayerRef>) {
    for st in session.documents() {
        // The kept one, or the first snapshot once the kept one was released.
        let opened = st.opened_or_first_snapshot();
        // While it still is the open document, a layer picked there is picked in the snapshot too
        // (without checking it twice): a busy document is refreshed later, and by then a finished
        // job can have moved the open document on.
        let shared = opened.is_some_and(|opened| Arc::ptr_eq(opened, &st.doc));
        let first = opened.filter(|_| !shared);
        for (doc, first_snapshot) in std::iter::once((&st.doc, false)).chain(first.map(|d| (d, true))) {
            for (_, _, l) in doc.walk() {
                if let LayerContent::Text(t) = &l.content
                    && redraws_for(t, families)
                    && crate::type_tool::shows_own_layout(doc, t)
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
}

/// Should the layer be redrawn when `families` arrive: it uses one of them, or its text, its text
/// as its digit style draws it, or a list marker it draws is in a script one of them is the served
/// fallback for? (Layout asks for the fallbacks of all three.)
fn redraws_for(t: &TextLayer, families: &[String]) -> bool {
    let digits = photocraft_text::restyled_digits_text(t);
    uses_family(t, families)
        || families.iter().any(|f| {
            photocraft_text::served::falls_back_to(&t.text, f)
                || digits.as_deref().is_some_and(|d| photocraft_text::served::falls_back_to(d, f))
                || list_markers(t).any(|m| photocraft_text::served::falls_back_to(m, f))
        })
}

/// The typed text of the layer's list markers: bullets and number suffixes (the numbers are Latin
/// letters and digits).
fn list_markers(t: &TextLayer) -> impl Iterator<Item = &str> {
    t.paragraphs.iter().filter_map(|p| p.style.list.as_ref()).map(|l| match &l.marker {
        photocraft_doc::text::ListMarker::Bullet { marker } => marker.as_str(),
        photocraft_doc::text::ListMarker::Numbered { suffix, .. } => suffix.as_str(),
    })
}

/// Does the layer use one of `families`, by name or through the PostScript name a PSD gave?
fn uses_family(t: &TextLayer, families: &[String]) -> bool {
    t.char_runs().iter().any(|r| {
        families.contains(&r.style.font_family)
            || r.style.postscript_name.as_deref().is_some_and(|ps| families.contains(&photocraft_text::fonts::guess_from_postscript(ps).family))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layer_uses_a_family_by_name_or_postscript_name() {
        let t = TextLayer { text: "Hi".into(), font_family: "Open Sans".into(), ..Default::default() };
        assert!(uses_family(&t, &["Open Sans".into()]));
        assert!(!uses_family(&t, &["Lato".into()]));
        let mut psd = TextLayer { text: "Hi".into(), font_family: "Inter".into(), ..Default::default() };
        psd.runs = vec![photocraft_doc::text::TextRun {
            len: 2,
            style: photocraft_doc::text::CharStyle { font_family: "Inter".into(), postscript_name: Some("Lato-Bold".into()), ..Default::default() },
        }];
        assert!(uses_family(&psd, &["Lato".into()]));
    }

    /// #6087: the first History snapshot is picked on its own, so a type layer deleted since the
    /// document opened still gets the font there, and one still shared with the open document is
    /// picked in both without being checked twice.
    #[test]
    fn the_first_snapshot_is_picked_on_its_own() {
        use photocraft_doc::LayerId;
        use serde_json::json;
        let family = "Served Test Pick";
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
        let id = LayerId(s.execute("type.create", json!({"text": "Hello", "size": 24, "font": family})).unwrap()["layer"].as_u64().unwrap());
        let doc = (*s.active().unwrap().doc).clone();
        s.add_document(doc, None);
        let doc_id = s.active().unwrap().doc.id;
        let key = |first_snapshot| TypeLayerRef { doc: doc_id, layer: id, first_snapshot };
        let picked = |s: &photocraft_engine::Session| {
            let mut layers = Vec::new();
            pick(s, &[family.into()], &mut layers);
            layers.retain(|l| l.doc == doc_id);
            layers
        };
        assert_eq!(picked(&s), [key(false), key(true)], "the snapshot still is the open document");
        s.execute("layer.new.layer", json!({})).unwrap();
        assert_eq!(picked(&s), [key(false), key(true)]);
        s.execute("layer.delete", json!({"layer": id.0})).unwrap();
        assert_eq!(picked(&s), [key(true)], "deleted from the open document, still in the snapshot");
    }

    #[test]
    fn a_layer_in_a_script_redraws_when_that_scripts_fallback_arrives() {
        // Thai: other tests use other scripts (the served catalog is process-wide).
        let thai = "Served Test Thai";
        {
            let _catalog = changing_catalog();
            photocraft_text::served::add_fonts(&parse_manifest(&format!("{thai} | Regular | fonts/t/T.ttf | Thai\n")).0);
        }
        let layer = |text: &str| TextLayer { text: text.into(), font_family: "Inter".into(), ..Default::default() };
        assert!(redraws_for(&layer("สวัสดี"), &[thai.into()]), "Thai text set in Inter falls back to it");
        assert!(!redraws_for(&layer("hello"), &[thai.into()]));
        assert!(redraws_for(&layer("hello"), &["Inter".into()]), "and a layer still redraws for its own family");
    }

    /// #26422: digits drawn Arabic-Indic or Persian need the Arab fallback though the typed text is
    /// Latin, so the layer redraws once it arrives.
    #[test]
    fn a_layer_whose_digit_style_needs_a_fallback_redraws_when_it_arrives() {
        use photocraft_doc::text::{CharStyle, Digits, TextRun};
        {
            let _catalog = changing_catalog();
            photocraft_text::served::add_fonts(&parse_manifest("Served Test Arabic Digits | Regular | fonts/a/A.ttf | Arab\n").0);
        }
        // Another test may have served an Arab family first: the first one is the fallback.
        let arab = photocraft_text::served::fallback_for_language("ar").expect("an Arab fallback is served");
        // A family no test serves, so only the digits can pick the layer.
        let family = "Served Test Latin Only";
        let layer = |digits: Digits| TextLayer {
            text: "Room 42".into(),
            font_family: family.into(),
            runs: vec![TextRun { len: 7, style: CharStyle { font_family: family.into(), digits, ..Default::default() } }],
            ..Default::default()
        };
        assert!(redraws_for(&layer(Digits::ArabicIndic), std::slice::from_ref(&arab)), "Arabic-Indic digits");
        assert!(redraws_for(&layer(Digits::Persian), std::slice::from_ref(&arab)), "Persian digits");
        assert!(!redraws_for(&layer(Digits::AsTyped), &[arab]), "digits as typed stay Latin");
    }

    /// #6725: a list marker in a script the text does not use asks for that script's fallback when
    /// laid out, so the layer redraws once it arrives.
    #[test]
    fn a_layer_whose_list_marker_needs_a_fallback_redraws_when_it_arrives() {
        use photocraft_doc::text::{ListStyle, Numbering, ParagraphRun, ParagraphStyle};
        // Lao: other tests use other scripts (the served catalog is process-wide).
        let lao = "Served Test Lao";
        {
            let _catalog = changing_catalog();
            photocraft_text::served::add_fonts(&parse_manifest(&format!("{lao} | Regular | fonts/l/L.ttf | Laoo\n")).0);
        }
        let layer = |list: ListStyle| TextLayer {
            text: "hello".into(),
            font_family: "Inter".into(),
            paragraphs: vec![ParagraphRun { len: 5, style: ParagraphStyle { list: Some(list), ..Default::default() } }],
            ..Default::default()
        };
        assert!(redraws_for(&layer(ListStyle::bullet("\u{0E81}")), &[lao.into()]), "a Lao bullet");
        assert!(redraws_for(&layer(ListStyle::numbered(Numbering::Decimal, "\u{0E81}")), &[lao.into()]), "a Lao number suffix");
        assert!(!redraws_for(&layer(ListStyle::default()), &[lao.into()]));
    }
}
