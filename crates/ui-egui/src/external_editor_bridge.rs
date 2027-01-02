//! User-driven PhotoCraft → external editor → PhotoCraft round trip.
//!
//! Platform code owns process and temporary-file access. This shell module exports an owned TIFF,
//! waits without blocking the UI, validates the returned image, and adds it as a new pixel layer.
//!
//! Every tool is manifest-driven (see [`crate::external_editors`]): there is no compiled-in tool
//! table and no hard-coded launcher path. The user places a JSON manifest in the external-editors
//! directory and the bridge dispatches it.

use crate::{ExportSettings, PhotocraftApp};
use craft::ui::patterns::form_dialogs::ParamResult;
use egui::Context;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{DocId, LayerId, LayerMask};
use photocraft_raster::Surface;
use serde_json::{Value, json};
use std::sync::OnceLock;

/// The TIFF handed to the external editor and read back from it.
const TIFF_NAME: &str = "PhotoCraft-External-Editor.tif";

pub(crate) struct Tool {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    /// The manifest that declares this tool: its launcher, return policy and supported
    /// depth/mode, so the bridge can dispatch and gate it without a core table edit.
    pub(crate) manifest: &'static crate::external_editors::ManifestTool,
}

/// Manifest-driven tools, interned once so their ids stay `&'static str`.
fn manifest_tool_entries() -> &'static [(&'static str, &'static Tool)] {
    static CACHE: OnceLock<Vec<(&'static str, &'static Tool)>> = OnceLock::new();
    CACHE.get_or_init(|| {
        crate::external_editors::load()
            .iter()
            .map(|m| {
                let tool: &'static Tool = Box::leak(Box::new(Tool {
                    id: m.id.as_str(),
                    name: m.name.as_str(),
                    manifest: m,
                }));
                let command: &'static str = Box::leak(m.command_id().into_boxed_str());
                (command, tool)
            })
            .collect()
    })
}

pub(crate) fn tool_for_command(command: &str) -> Option<&'static Tool> {
    manifest_tool_entries().iter().find_map(|(id, tool)| (*id == command).then_some(*tool))
}

/// Whether the parameter dialog `key` belongs to a manifest-driven external editor. These command
/// ids are not engine commands, so the generic filter family does not own them; this family opens
/// their parameter dialog and runs the tool when OK confirms.
pub(crate) fn owns_manifest(key: &str) -> bool {
    key.starts_with(crate::external_editors::COMMAND_PREFIX)
}

/// The `ParamFamily::run` of manifest-driven external editors: resolve the confirmed dialog values
/// against the manifest schema, then run the tool. The resolved JSON is what the platform side
/// forwards to the launcher; this side validates the values and dispatches the tool. A cancelled
/// dialog never reaches here, so it runs nothing.
pub(crate) fn run_manifest(app: &mut PhotocraftApp, ctx: &Context, result: ParamResult) {
    let command = result.key.clone();
    let Some(tool) = tool_for_command(&command) else {
        return;
    };
    let given = crate::filter_dialog::command_params(&command, &result.fields);
    let resolved = match tool.manifest.resolve_params(&given) {
        Ok(value) => Value::Object(value),
        Err(error) => {
            crate::notices::error(app, error.to_string());
            return;
        }
    };
    if let Err(error) = begin_with_params(app, ctx, tool, resolved) {
        crate::notices::error(app, error);
    }
}

/// Per-process counter so every round trip gets its own history coalesce key.
static PENDING_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) struct Pending {
    document: DocId,
    revision: u64,
    /// Per-process sequence number assigned at `begin()`. Two consecutive runs of the same tool
    /// must not share a history coalesce key, or one Undo would revert both runs.
    seq: u64,
    size: photocraft_geom::Size,
    depth: SampleType,
    /// The document selection captured at `begin()`. When `Some`, the returned result layer is
    /// masked with it so the plug-in effect lands only inside the selection and the mask stays
    /// editable; `None` keeps the whole-canvas behaviour.
    selection: Option<Surface>,
    tool: &'static Tool,
    session: Box<dyn crate::ExternalEditorSession>,
}

pub(crate) fn begin(app: &mut PhotocraftApp, ctx: &Context, tool: &'static Tool) -> Result<Value, String> {
    begin_with_params(app, ctx, tool, serde_json::json!({}))
}

fn begin_with_params(app: &mut PhotocraftApp, ctx: &Context, tool: &'static Tool, params: Value) -> Result<Value, String> {
    if app.external_editor_bridge.is_some() {
        return Err("An external editor is already editing a PhotoCraft copy".into());
    }
    let state = app.session.active().ok_or_else(|| "no document open".to_string())?;
    let depth_supported = matches!(state.doc.depth, SampleType::U8 | SampleType::U16);
    if state.doc.mode != ColorMode::Rgb || !depth_supported {
        return Err(format!("{} bridge currently requires an 8- or 16-bit RGB document", tool.name));
    }
    let depth_name = match state.doc.depth { SampleType::U8 => "U8", SampleType::U16 => "U16", _ => "" };
    if !tool.manifest.supports(depth_name, "RGB") {
        return Err(format!("{} does not support this document (supported depth: {:?})", tool.name, tool.manifest.supported_depth));
    }
    let export = app.services.export.as_ref().ok_or_else(|| "TIFF export is unavailable".to_string())?;
    let settings = ExportSettings { tiff_layers: false, ..ExportSettings::default() };
    let (bytes, warnings) = export(&state.doc, TIFF_NAME, &settings)?;
    if bytes.is_empty() {
        return Err(format!("PhotoCraft produced an empty TIFF for {}", tool.name));
    }
    let document = state.doc.id;
    let revision = state.revision;
    let size = state.doc.size;
    let depth = state.doc.depth;
    let selection = state.doc.selection.clone();
    let start = app.services.external_editor.as_mut().ok_or_else(|| "The external-editor bridge is not configured".to_string())?;
    // Generic, opt-in selection contract. No provider or editor-specific information enters it.
    let selection_png = if tool.manifest.input_context {
        if let Some(mask) = &selection {
            let mut map = photocraft_doc::Document::new("Selection", size, ColorMode::Grayscale, SampleType::U8);
            map.layers.push(photocraft_doc::Layer::new("Selection", photocraft_doc::LayerContent::Raster(
                mask.convert(photocraft_color::PixelFormat::GRAY8),
            )));
            Some(export(&map, "selection.png", &ExportSettings::default())?.0)
        } else { None }
    } else { None };
    let session = start(tool.id, bytes, params, selection_png)?;
    if let Some(instructions) = session.manual_import_instructions() {
        app.ui.status = format!("{} opened; import the saved TIFF manually when finished", tool.name);
        app.ui.status_error = false;
        crate::notices::post(app, format!("{} opened", tool.name), vec![instructions], crate::notices::Tone::Neutral, None);
        if !warnings.is_empty() {
            crate::notices::post(app, format!("TIFF sent to {} with warnings", tool.name), warnings, crate::notices::Tone::Neutral, None);
        }
        return Ok(json!({"started": true, "format": "tiff", "source": "visible composite", "return_mode": "manual_import"}));
    }
    let return_instructions = session.return_instructions();
    app.external_editor_bridge = Some(Pending { document, revision, seq: PENDING_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed), size, depth, selection, tool, session });
    app.ui.status = if return_instructions.is_some() {
        format!("Editing in {} — use Save As to return the edited TIFF", tool.name)
    } else {
        format!("Editing a TIFF copy in {}…", tool.name)
    };
    app.ui.status_error = false;
    if let Some(instructions) = return_instructions {
        crate::notices::post(app, format!("Return the edited image from {}", tool.name), vec![instructions], crate::notices::Tone::Neutral, None);
    }
    if !warnings.is_empty() {
        crate::notices::post(app, format!("TIFF sent to {} with warnings", tool.name), warnings, crate::notices::Tone::Neutral, None);
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(150));
    Ok(json!({"started": true, "format": "tiff", "source": "visible composite"}))
}

pub(crate) fn poll(app: &mut PhotocraftApp, ctx: &Context) {
    let result = match app.external_editor_bridge.as_mut().and_then(|pending| pending.session.poll()) {
        Some(result) => result,
        None => {
            if app.external_editor_bridge.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
            }
            return;
        }
    };
    let Some(pending) = app.external_editor_bridge.take() else { return };
    let outcome = result.and_then(|bytes| import_result(app, &pending, bytes));
    match outcome {
        Ok(layer) => {
            app.ui.status = format!("{} result added as a new layer", pending.tool.name);
            app.ui.status_error = false;
            crate::notices::post(app, format!("{} result added", pending.tool.name), vec![format!("Layer {layer}")], crate::notices::Tone::Neutral, None);
        }
        Err(error) => {
            app.ui.status = error.clone();
            app.ui.status_error = true;
            crate::notices::error(app, error);
        }
    }
}

fn import_result(app: &mut PhotocraftApp, pending: &Pending, bytes: Vec<u8>) -> Result<u64, String> {
    // The result belongs to the document the session started from, not to whichever tab is
    // active now: switching tabs while the editor runs must not discard the edited result.
    let source_index = app.session.documents().iter()
        .position(|st| st.doc.id == pending.document)
        .ok_or_else(|| "The source document was closed while the external editor was open; no result was imported".to_string())?;
    if app.session.documents()[source_index].revision != pending.revision {
        return Err("The source document changed while the external editor was open; no result was imported".into());
    }
    let import = app.services.import.as_ref().ok_or_else(|| "TIFF import is unavailable".to_string())?;
    let import_options = photocraft_engine::jobs::import_options(app.session.prefs());
    let (returned, warnings) = import(TIFF_NAME, &bytes, &import_options)?;
    if returned.size != pending.size {
        return Err(format!(
            "The external editor returned {}×{}, but the source is {}×{}; no result was imported",
            returned.size.width, returned.size.height, pending.size.width, pending.size.height
        ));
    }
    if returned.mode != ColorMode::Rgb || returned.depth != pending.depth {
        return Err("The external editor returned an image with an unexpected colour mode or bit depth; no result was imported".into());
    }
    if !warnings.is_empty() {
        crate::notices::post(app, "External-editor TIFF opened with warnings", warnings, crate::notices::Tone::Neutral, None);
    }
    // Coalesce the whole import (place + rename + mask) into one history step, so a single Undo
    // reverts the entire plug-in effect and Redo restores it (the pasteInto pattern from extra_cmds.rs).
    // The sequence number keeps two consecutive runs of the same tool in separate history steps.
    //
    // `place_bytes` and the layer commands operate on the *active* document, so switch to the
    // source document for the duration of the import and restore the previous tab afterwards.
    let prev_active = app.session.active_index();
    app.session.set_active(source_index);
    let outcome = (|| -> Result<u64, String> {
        let coalesce = format!("external-editor-{}-{}", pending.tool.id, pending.seq);
        app.session.coalesce_request = Some(coalesce.clone());
        // `frame: false` opts out of the implicit place-into-the-active-layer's-frame behaviour: the
        // returned image is a free layer, honouring the manifest's smartObject:false (a frame would
        // force Smart Object content regardless of that flag).
        let placed = photocraft_engine::file_cmds::place_bytes(&mut app.session, TIFF_NAME, bytes, None, &json!({"fit": false, "smartObject": false, "frame": false}))
            .map_err(|error| error.to_string())?;
        let layer = placed.get("layer").and_then(Value::as_u64).ok_or_else(|| "PhotoCraft did not return the new external-editor layer id".to_string())?;
        app.session.execute("layer.renameLayer", json!({"layer": layer, "name": pending.tool.name, "coalesce": coalesce.clone()})).map_err(|error| error.to_string())?;
        // When the source document had a selection, attach it to the returned layer as an editable
        // mask (the ai_cmds.rs pattern). Pixels outside the selection then composite from the layers
        // below, so the plug-in effect cannot touch them, and the mask stays adjustable. No selection
        // leaves the layer unmasked (whole-canvas) as before.
        if let Some(selection) = pending.selection.clone() {
            let layer_id = LayerId(layer);
            app.session.coalesce_request = Some(coalesce.clone());
            app.session
                .edit("Add Layer Mask", move |doc, _| {
                    let layer = doc.layer_mut(layer_id).ok_or(photocraft_engine::EngineError::NoLayer(layer_id))?;
                    layer.mask = Some(LayerMask { surface: selection, ..LayerMask::reveal_all() });
                    Ok(())
                })
                .map_err(|error| error.to_string())?;
        }
        app.session.coalesce_request = None;
        Ok(layer)
    })();
    if let Some(prev) = prev_active {
        app.session.set_active(prev);
    }
    outcome
}

pub(crate) fn enabled(app: &PhotocraftApp, tool: &Tool) -> bool {
    app.external_editor_bridge.is_none()
        && app.services.external_editor.is_some()
        && app.session.active().is_some_and(|state| {
            state.doc.mode == ColorMode::Rgb
                && matches!(state.doc.depth, SampleType::U8 | SampleType::U16)
                && {
                    let depth_name = match state.doc.depth { SampleType::U8 => "U8", SampleType::U16 => "U16", _ => "" };
                    tool.manifest.supports(depth_name, "RGB")
                }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_engine::Session;
    use std::sync::OnceLock;

    struct Waiting;
    impl crate::ExternalEditorSession for Waiting {
        fn poll(&mut self) -> Option<Result<Vec<u8>, String>> {
            None
        }
    }

    /// A manifest tool interned for tests, so the bridge can be exercised without a real manifest
    /// directory. Mirrors what `manifest_tool_entries` produces from a loaded manifest.
    fn test_tool() -> &'static Tool {
        static TOOL: OnceLock<&'static Tool> = OnceLock::new();
        TOOL.get_or_init(|| {
            let manifest: &'static crate::external_editors::ManifestTool = Box::leak(Box::new(
                serde_json::from_str(r#"{"id":"test-tool","name":"Test Tool","launcher":"/bin/true"}"#).unwrap(),
            ));
            Box::leak(Box::new(Tool { id: manifest.id.as_str(), name: manifest.name.as_str(), manifest }))
        })
    }

    #[test]
    fn validated_parameters_reach_editor_service_unchanged() {
        use std::sync::{Arc, Mutex};
        let mut session = Session::new();
        session.add_document(photocraft_doc::Document::new("parameters", photocraft_geom::Size::new(4, 3), ColorMode::Rgb, SampleType::U16), None);
        let mut services = crate::Services::default();
        services.export = Some(Box::new(|_, _, _| Ok((vec![1, 2, 3], Vec::new()))));
        let captured = Arc::new(Mutex::new(None));
        let output = captured.clone();
        services.external_editor = Some(Box::new(move |_, bytes, params, _selection| {
            assert_eq!(bytes, vec![1, 2, 3]);
            *output.lock().unwrap() = Some(params);
            Ok(Box::new(Waiting))
        }));
        let mut app = PhotocraftApp::new(session, services);
        let tool = test_tool();
        let params = serde_json::json!({"amount": 175.0, "radius": 2.25});
        begin_with_params(&mut app, &Context::default(), tool, params.clone()).unwrap();
        assert_eq!(*captured.lock().unwrap(), Some(params));
    }

    #[test]
    fn command_requires_a_configured_editor_and_rgb8_document() {
        let mut session = Session::new();
        session.add_document(photocraft_doc::Document::new("portrait", photocraft_geom::Size::new(4, 3), ColorMode::Rgb, SampleType::U8), None);
        let mut app = PhotocraftApp::new(session, crate::Services::default());
        let tool = test_tool();
        assert!(!enabled(&app, tool));
        app.services.external_editor = Some(Box::new(|_, _, _, _| Ok(Box::new(Waiting))));
        assert!(enabled(&app, tool));
    }

    #[test]
    fn external_editor_bridge_accepts_rgb16() {
        let mut session = Session::new();
        session.add_document(photocraft_doc::Document::new("sixteen-bit", photocraft_geom::Size::new(4, 3), ColorMode::Rgb, SampleType::U16), None);
        let mut app = PhotocraftApp::new(session, crate::Services::default());
        app.services.external_editor = Some(Box::new(|_, _, _, _| Ok(Box::new(Waiting))));
        assert!(enabled(&app, test_tool()), "should accept RGB U16");
    }

    /// The manifest family owns only the manifest command ids, so engine commands keep their
    /// existing dialog handling.
    #[test]
    fn owns_manifest_matches_only_manifest_commands() {
        assert!(owns_manifest("file.externalEditors.manifest.sharpen"));
        assert!(owns_manifest("file.externalEditors.manifest.skin-smooth"));
        assert!(!owns_manifest("file.externalEditors.some-tool"));
        assert!(!owns_manifest("filter.sharpen"));
        assert!(!owns_manifest("file.open"));
    }

    /// A real bridge round trip (begin → poll → import_result) over a document with an irregular
    /// soft selection. The returned layer must carry the selection as an editable mask, the canvas
    /// size must be preserved, and every pixel outside the selection (mask == 0) must composite
    /// exactly as before — the plug-in result cannot touch them.
    #[test]
    fn selection_becomes_editable_mask_and_protects_pixels_outside() {
        use photocraft_color::PixelFormat;
        use std::sync::Arc;

        let mut app = PhotocraftApp::new(
            Session::new(),
            crate::Services {
                import: Some(Box::new(|name, bytes, opts| {
                    photocraft_io::import_with_options(name, bytes, opts)
                        .map(|r| (r.document, r.warnings))
                        .map_err(|e| e.to_string())
                })),
                export: Some(Box::new(|doc, path, _| {
                    photocraft_io::export(doc, path, &Default::default())
                        .map(|r| (r.bytes, r.warnings))
                        .map_err(|e| e.to_string())
                })),
                ..Default::default()
            },
        );
        app.run("file.new", json!({"width": 8, "height": 6, "depth": 8, "mode": "rgb", "background": "#207080"})).unwrap();

        // Irregular soft selection: one hard-white pixel and two soft-grey pixels.
        let mut mask = Surface::new(PixelFormat::GRAY8);
        mask.write_pixel(2, 2, &[1.0]);
        mask.write_pixel(3, 2, &[0.5]);
        mask.write_pixel(2, 3, &[0.25]);
        Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).selection = Some(mask.clone());

        let original = app.session.active().unwrap().doc.clone();
        let bounds = original.bounds();
        let before = photocraft_compose::flatten_to_surface(&original, original.pixel_format(), None).read_region(bounds);

        // Result: same size/mode/depth, filled red so any unprotected pixel is obvious.
        let mut result_doc = (*original).clone();
        for layer in result_doc.layers.iter_mut() {
            if let Some(surface) = layer.surface_mut() {
                surface.fill_rect(bounds, &[1.0, 0.0, 0.0, 1.0]);
            }
        }
        let result_tiff = photocraft_io::export(&result_doc, "result.tif", &Default::default()).unwrap().bytes;

        struct MockSession {
            result: Option<Result<Vec<u8>, String>>,
        }
        impl crate::ExternalEditorSession for MockSession {
            fn poll(&mut self) -> Option<Result<Vec<u8>, String>> {
                self.result.take()
            }
        }
        app.services.external_editor = Some(Box::new(move |_tool, _bytes, _params, _selection| Ok(Box::new(MockSession { result: Some(Ok(result_tiff.clone())) }))));

        let tool = test_tool();
        let ctx = egui::Context::default();
        begin(&mut app, &ctx, tool).unwrap();
        poll(&mut app, &ctx);

        let doc = app.session.active().unwrap().doc.clone();
        assert_eq!(doc.layers.len(), 2, "result layer should be added");
        assert_eq!(doc.size, original.size, "canvas size must be preserved");
        let result_layer = doc.layers.last().unwrap();
        let result_mask = result_layer.mask.as_ref().expect("result layer must carry an editable mask");
        assert_eq!(result_mask.surface.read_region(bounds), mask.read_region(bounds), "mask must equal the selection");

        // Pixels outside the selection (mask == 0) must composite identically to before.
        let after = photocraft_compose::flatten_to_surface(&doc, doc.pixel_format(), None).read_region(bounds);
        let channels = after.len() / 48;
        let values = mask.read_region(bounds);
        let mut protected = 0;
        for pixel in 0..48 {
            let range = pixel * channels..(pixel + 1) * channels;
            if values[pixel] == 0.0 {
                assert_eq!(before[range.clone()], after[range], "pixel outside selection changed");
                protected += 1;
            }
        }
        assert!(protected > 0, "test must actually protect some pixels");

        // One Undo reverts the whole plug-in effect (place + rename + mask), and Redo restores it.
        app.run("edit.undo", json!({})).unwrap();
        let undone = app.session.active().unwrap().doc.clone();
        assert_eq!(undone.layers.len(), 1, "one undo must revert the whole plug-in effect");
        app.run("edit.redo", json!({})).unwrap();
        let redone = app.session.active().unwrap().doc.clone();
        assert_eq!(redone.layers.len(), 2, "redo must restore the result layer");
        assert!(redone.layers.last().unwrap().mask.is_some(), "redo must restore the editable mask");
    }

    /// With no selection the bridge keeps its existing whole-canvas behaviour — the returned layer
    /// is placed unmasked and covers the whole frame.
    #[test]
    fn no_selection_returns_whole_canvas_result_without_mask() {
        let mut app = PhotocraftApp::new(
            Session::new(),
            crate::Services {
                import: Some(Box::new(|name, bytes, opts| {
                    photocraft_io::import_with_options(name, bytes, opts)
                        .map(|r| (r.document, r.warnings))
                        .map_err(|e| e.to_string())
                })),
                export: Some(Box::new(|doc, path, _| {
                    photocraft_io::export(doc, path, &Default::default())
                        .map(|r| (r.bytes, r.warnings))
                        .map_err(|e| e.to_string())
                })),
                ..Default::default()
            },
        );
        app.run("file.new", json!({"width": 8, "height": 6, "depth": 8, "mode": "rgb", "background": "#207080"})).unwrap();
        // No selection is set.
        let original = app.session.active().unwrap().doc.clone();
        let bounds = original.bounds();
        let mut result_doc = (*original).clone();
        for layer in result_doc.layers.iter_mut() {
            if let Some(surface) = layer.surface_mut() {
                surface.fill_rect(bounds, &[1.0, 0.0, 0.0, 1.0]);
            }
        }
        let result_tiff = photocraft_io::export(&result_doc, "result.tif", &Default::default()).unwrap().bytes;

        struct MockSession {
            result: Option<Result<Vec<u8>, String>>,
        }
        impl crate::ExternalEditorSession for MockSession {
            fn poll(&mut self) -> Option<Result<Vec<u8>, String>> {
                self.result.take()
            }
        }
        app.services.external_editor = Some(Box::new(move |_tool, _bytes, _params, _selection| Ok(Box::new(MockSession { result: Some(Ok(result_tiff.clone())) }))));

        let tool = test_tool();
        let ctx = egui::Context::default();
        begin(&mut app, &ctx, tool).unwrap();
        poll(&mut app, &ctx);

        let doc = app.session.active().unwrap().doc.clone();
        assert_eq!(doc.layers.len(), 2, "result layer should be added");
        let result_layer = doc.layers.last().unwrap();
        assert!(result_layer.mask.is_none(), "no selection → whole-canvas result, no mask");
        // The whole canvas should now be the red result (corner pixel (0,0)).
        let after = photocraft_compose::flatten_to_surface(&doc, doc.pixel_format(), None).read_region(bounds);
        assert!(after[0] > 0.99 && after[1] < 0.01 && after[2] < 0.01, "whole canvas should be the red result");
    }

    /// A round-trip harness: an app with a fresh 8×6 RGB document, real TIFF import/export, and a
    /// mock editor session that returns a red-filled copy of the document once per launch.
    fn round_trip_harness() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(
            Session::new(),
            crate::Services {
                import: Some(Box::new(|name, bytes, opts| {
                    photocraft_io::import_with_options(name, bytes, opts)
                        .map(|r| (r.document, r.warnings))
                        .map_err(|e| e.to_string())
                })),
                export: Some(Box::new(|doc, path, _| {
                    photocraft_io::export(doc, path, &Default::default())
                        .map(|r| (r.bytes, r.warnings))
                        .map_err(|e| e.to_string())
                })),
                ..Default::default()
            },
        );
        app.run("file.new", json!({"width": 8, "height": 6, "depth": 8, "mode": "rgb", "background": "#207080"})).unwrap();
        let original = app.session.active().unwrap().doc.clone();
        let mut result_doc = (*original).clone();
        let bounds = original.bounds();
        for layer in result_doc.layers.iter_mut() {
            if let Some(surface) = layer.surface_mut() {
                surface.fill_rect(bounds, &[1.0, 0.0, 0.0, 1.0]);
            }
        }
        let result_tiff = photocraft_io::export(&result_doc, "result.tif", &Default::default()).unwrap().bytes;
        struct MockSession { result: Option<Result<Vec<u8>, String>> }
        impl crate::ExternalEditorSession for MockSession {
            fn poll(&mut self) -> Option<Result<Vec<u8>, String>> {
                self.result.take()
            }
        }
        app.services.external_editor = Some(Box::new(move |_tool, _bytes, _params, _selection| Ok(Box::new(MockSession { result: Some(Ok(result_tiff.clone())) }))));
        app
    }

    /// Switching tabs while the editor runs must not discard the edited result: the result belongs
    /// to the document the session started from, wherever that document sits in the tab order.
    #[test]
    fn result_imports_into_its_source_document_when_another_tab_is_active() {
        let mut app = round_trip_harness();
        let source_id = app.session.active().unwrap().doc.id;
        let tool = test_tool();
        let ctx = egui::Context::default();
        begin(&mut app, &ctx, tool).unwrap();
        // Switch to a second document while the editor is running. `file.new` gives it a background
        // layer, so "untouched" below means it still has exactly that one layer (no result leaked in).
        app.run("file.new", json!({"width": 8, "height": 6, "depth": 8, "mode": "rgb", "background": "#207080"})).unwrap();
        assert_ne!(app.session.active().unwrap().doc.id, source_id, "the second document must be active");
        poll(&mut app, &ctx);
        let source = app.session.documents().iter().find(|st| st.doc.id == source_id).expect("source document still open");
        assert_eq!(source.doc.layers.len(), 2, "the result must be imported into its source document even when another tab is active");
        let other = app.session.active().unwrap();
        assert_eq!(other.doc.layers.len(), 1, "the active document must be untouched");
    }

    /// Two consecutive runs of the same tool must stay separate history steps: one Undo reverts
    /// only the second run, not both.
    #[test]
    fn consecutive_runs_of_the_same_tool_stay_separate_history_steps() {
        let mut app = round_trip_harness();
        let tool = test_tool();
        let ctx = egui::Context::default();
        begin(&mut app, &ctx, tool).unwrap();
        poll(&mut app, &ctx);
        assert_eq!(app.session.active().unwrap().doc.layers.len(), 2, "run 1 adds its layer");
        begin(&mut app, &ctx, tool).unwrap();
        poll(&mut app, &ctx);
        assert_eq!(app.session.active().unwrap().doc.layers.len(), 3, "run 2 adds its layer");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.layers.len(), 2, "one undo must revert only the second run");
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.layers.len(), 3, "redo must restore the second run");
    }
}
