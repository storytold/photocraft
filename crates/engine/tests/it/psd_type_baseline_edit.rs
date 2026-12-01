//! #10999: entering a Photoshop paragraph type layer redraws for caret placement without
//! translating its text. The synthetic `Txt2` line stands in for Photoshop's rendered baseline;
//! Inter is bundled, so neither the public PSD nor its proprietary font is a test dependency.

use std::sync::Arc;

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::text::TextShape;
use photocraft_doc::{Document, Layer, LayerContent, Size, TextLayer};
use photocraft_engine::Session;
use photocraft_geom::Affine;
use photocraft_text::engine_data::{self, Value as E};
use serde_json::json;

/// Build a small EngineData dictionary for the synthetic rendered-line fixture.
fn dict(items: Vec<(&str, E)>) -> E {
    E::Dict(items.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

/// Create a paragraph PSD whose cached text baseline differs from the default font metrics.
fn synthetic_psd() -> Vec<u8> {
    let mut doc = Document::new("baseline", Size::new(500, 300), ColorMode::Rgb, SampleType::U8);
    let mut t = TextLayer {
        text: "Hello".into(),
        font_family: "Inter".into(),
        size_pt: 36.0,
        shape: TextShape::Box { x: 0.0, y: 0.0, width: 200.0, height: 100.0 },
        transform: Affine::translate(70.0, 80.0),
        ..Default::default()
    };
    let mut engine = photocraft_text::TextEngine::new();
    let first = engine.layout(&t, 72.0).lines[0].baseline;
    let recorded = first + 15.0;
    // Photoshop's cached pixels are drawn at its recorded baseline. The layer's editable model
    // has the same box and transform but needs the `Txt2` line to reproduce that position.
    let mut cached = t.clone();
    cached.shape = TextShape::Box { x: 0.0, y: 15.0, width: 200.0, height: 100.0 };
    t.cache = Some(engine.render(&cached, 72.0, doc.pixel_format()).1.surface);
    let tysh = photocraft_text::psd::build_tysh(&t, 72.0, None).unwrap();
    t.psd_raw = Some(Arc::new(photocraft_text::psd::set_text_index(&tysh, 0).unwrap()));

    let raw = photocraft_text::psd::build_txt2(&[(0, &t)], None);
    let mut txt2 = photocraft_text::psd::parse_txt2(&raw).unwrap();
    let E::Array(objects) = txt2.get_mut("1").and_then(|v| v.get_mut("1")).unwrap() else { panic!("text objects") };
    let object = objects.get_mut(0).unwrap();
    let line = dict(vec![
        ("99", E::Name("L".into())),
        ("10", E::Real(f64::from(recorded))),
        ("0", dict(vec![("0", E::Array(vec![E::Real(0.0), E::Real(f64::from(recorded))]))])),
    ]);
    let region = dict(vec![("99", E::Name("R".into())), ("6", E::Array(vec![line]))]);
    let region = dict(vec![("99", E::Name("R".into())), ("6", E::Array(vec![region]))]);
    let frame = dict(vec![("99", E::Name("F".into())), ("10", E::Int(0)), ("6", E::Array(vec![region]))]);
    let pc = dict(vec![("99", E::Name("PC".into())), ("6", E::Array(vec![frame]))]);
    match object.get_mut("1") {
        Some(view) => view.set("2", E::Array(vec![pc])),
        None => object.set("1", dict(vec![("2", E::Array(vec![pc]))])),
    }
    txt2.get_mut("0").unwrap().set("8", dict(vec![("0", E::Array(vec![dict(vec![("0", E::dict())])]))]));
    let E::Dict(items) = txt2 else { panic!("Txt2") };
    doc.metadata.psd_global_blocks.push((*b"8BIM", *b"Txt2", Arc::new(engine_data::write_bare(&items))));
    doc.layers.push(Layer::new("Hello", LayerContent::Text(t)));
    photocraft_io::export(&doc, "baseline.psd", &Default::default()).unwrap().bytes
}

/// Read the active text layer after a command or history operation.
fn text(session: &Session, id: photocraft_doc::LayerId) -> &TextLayer {
    let LayerContent::Text(t) = &session.active().unwrap().doc.layer(id).unwrap().content else { panic!("type layer") };
    t
}

/// Accept only finite, consistent coordinates within the text box’s baseline tolerance.
#[test]
fn txt2_line_coordinates_must_fit_the_paragraph_baseline_guards() {
    let imported = photocraft_io::import("baseline.psd", &synthetic_psd()).unwrap().document;
    let LayerContent::Text(source) = &imported.layers[0].content else { panic!("type layer") };
    let tysh = source.psd_raw.as_ref().unwrap();
    let raw = &imported.metadata.psd_global_blocks.iter().find(|(_, key, _)| key == b"Txt2").unwrap().2;
    let tree = photocraft_text::psd::parse_txt2(raw).unwrap();
    let TextShape::Box { x, width, height, .. } = source.shape else { panic!("paragraph box") };
    // A nonzero top distinguishes absolute coordinates from offsets relative to the box.
    let top = 20.0;
    let bottom = top + f64::from(height);
    let valid = top + f64::from(source.psd_first_baseline.as_ref().unwrap().offset_px);
    let mut cases = vec![
        (valid, valid, true),
        (valid, valid + 0.019, true),
        (valid, valid - 0.019, true),
        (valid, valid + 0.021, false),
        (valid, valid - 0.021, false),
        (top - 0.5, top - 0.5, true),
        (top - 0.501, top - 0.501, false),
        (bottom + 0.5, bottom + 0.5, true),
        (bottom + 0.501, bottom + 0.501, false),
    ];
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        cases.extend([(valid, invalid, false), (invalid, valid, false), (invalid, invalid, false)]);
    }
    for (baseline, origin, accepted) in cases {
        let mut layer = source.clone();
        layer.shape = TextShape::Box { x, y: top as f32, width, height };
        layer.psd_first_baseline = None;
        let mut malformed = tree.clone();
        let E::Array(objects) = malformed.get_mut("1").unwrap().get_mut("1").unwrap() else { panic!("text objects") };
        let E::Array(rendered) = objects[0].get_mut("1").unwrap().get_mut("2").unwrap() else { panic!("rendered tree") };
        let mut line = &mut rendered[0];
        for _ in 0..4 {
            let E::Array(children) = line.get_mut("6").unwrap() else { panic!("rendered children") };
            line = &mut children[0];
        }
        assert_eq!(line.get("99").and_then(E::as_str), Some("L"));
        line.set("10", E::Real(baseline));
        line.get_mut("0").unwrap().set("0", E::Array(vec![E::Real(0.0), E::Real(origin)]));
        photocraft_text::psd::apply_txt2_baseline(&mut layer, tysh, &malformed);
        let expected = accepted.then_some((baseline - top) as f32);
        assert_eq!(layer.psd_first_baseline.map(|hint| hint.offset_px), expected, "baseline={baseline}, origin={origin}");
    }
}

/// Changing vertical metrics makes the first line use the same layout as a layer without a hint.
#[test]
fn editing_vertical_metrics_invalidates_the_imported_baseline() {
    let imported = photocraft_io::import("baseline.psd", &synthetic_psd()).unwrap().document;
    let id = imported.layers[0].id;
    let mut engine = photocraft_text::TextEngine::new();
    for params in [json!({"layer": id.0, "verticalScale": 150}), json!({"layer": id.0, "baselineShift": 5})] {
        let mut session = Session::new();
        session.add_document(imported.clone(), None);
        let original = engine.layout(text(&session, id), 72.0).lines[0].baseline;
        session.execute("type.setStyle", params.clone()).unwrap();
        let layer = text(&session, id);
        let mut without_hint = layer.clone();
        without_hint.psd_first_baseline = None;
        let fallback = engine.layout(&without_hint, 72.0);
        let edited = engine.layout(layer, 72.0);
        assert_eq!(edited.lines, fallback.lines, "{params}");
        assert!((edited.lines[0].baseline - original).abs() > 1.0, "{params}");
    }
}

/// A PSD save and reopen must keep the new baseline after changing vertical font metrics.
#[test]
fn vertical_metric_edits_keep_the_new_baseline_when_reopening_psd() {
    let imported = photocraft_io::import("baseline.psd", &synthetic_psd()).unwrap().document;
    let id = imported.layers[0].id;
    let mut engine = photocraft_text::TextEngine::new();
    for params in [json!({"layer": id.0, "verticalScale": 150}), json!({"layer": id.0, "baselineShift": 5})] {
        let mut session = Session::new();
        session.add_document(imported.clone(), None);
        let original_baseline = engine.layout(text(&session, id), 72.0).lines[0].baseline;
        session.execute("type.setStyle", params.clone()).unwrap();
        let edited = text(&session, id);
        let edited_baseline = engine.layout(edited, 72.0).lines[0].baseline;
        let edited_ink = edited.cache.as_ref().unwrap().content_bounds();
        assert!((edited_baseline - original_baseline).abs() > 1.0, "{params}");
        assert!(edited_ink.height() > 0, "{params}");

        let saved = photocraft_io::export(&session.active().unwrap().doc, "baseline.psd", &Default::default()).unwrap().bytes;
        let reopened = photocraft_io::import("baseline.psd", &saved).unwrap().document;
        let reopened_id = reopened.layers[0].id;
        let mut session = Session::new();
        session.add_document(reopened, None);
        let layer = text(&session, reopened_id);
        assert_eq!(layer.cache.as_ref().unwrap().content_bounds(), edited_ink, "{params}");
        let reopened_baseline = engine.layout(layer, 72.0).lines[0].baseline;
        assert!((reopened_baseline - edited_baseline).abs() <= 0.001, "{params}: {reopened_baseline} vs {edited_baseline}");
        session.execute("type.edit", json!({"layer": reopened_id.0})).unwrap();
        let redrawn = text(&session, reopened_id).cache.as_ref().unwrap().content_bounds();
        assert!((redrawn.y0 - edited_ink.y0).abs() <= 1, "{params}: {redrawn:?} vs {edited_ink:?}");
    }
}

/// Tracking and kerning change horizontal advances without moving the imported baseline.
#[test]
fn spacing_edits_keep_the_imported_baseline_while_changing_width() {
    let imported = photocraft_io::import("baseline.psd", &synthetic_psd()).unwrap().document;
    let id = imported.layers[0].id;
    for props in [json!({"tracking": 100}), json!({"kerning": 100}), json!({"kerning": "optical"}), json!({"kerning": "off"})] {
        let mut session = Session::new();
        session.add_document(imported.clone(), None);
        // AV has nonzero pair kerning in bundled Inter, so switching it off is observable.
        session.execute("type.edit", json!({"layer": id.0, "text": "AVAVA"})).unwrap();
        let mut engine = photocraft_text::TextEngine::new();
        let before = engine.layout(text(&session, id), 72.0);
        let before_ink = text(&session, id).cache.as_ref().unwrap().content_bounds();
        let mut params = props.clone();
        params["layer"] = json!(id.0);
        session.execute("type.setStyle", params).unwrap();
        let after = engine.layout(text(&session, id), 72.0);
        assert_eq!(after.lines.len(), 1, "{props}");
        assert_eq!(after.lines[0].baseline, before.lines[0].baseline, "{props}");
        assert!((after.lines[0].x1 - before.lines[0].x1).abs() > 0.01, "spacing must change: {props}");
        assert_eq!(text(&session, id).cache.as_ref().unwrap().content_bounds().y0, before_ink.y0, "{props}");
        // Removing the hint would introduce the original 15 px jump on a spacing-only edit.
        let mut without_hint = text(&session, id).clone();
        without_hint.psd_first_baseline = None;
        let fallback = engine.layout(&without_hint, 72.0);
        assert!((after.lines[0].baseline - fallback.lines[0].baseline - 15.0).abs() < 0.001, "{props}");
    }
}

/// A change to the source font metrics restores the normal first-baseline calculation.
#[test]
fn font_metric_edits_stop_using_the_imported_baseline() {
    let imported = photocraft_io::import("baseline.psd", &synthetic_psd()).unwrap().document;
    let id = imported.layers[0].id;
    for mut params in [
        json!({"font": "JetBrains Mono"}),
        json!({"fontStyle": "SemiBold"}),
        json!({"weight": 600}),
        json!({"italic": true}),
        json!({"size": 48}),
        json!({"variations": {"wght": 650}}),
        json!({"caps": "small"}),
        json!({"baseline": "superscript"}),
    ] {
        let mut session = Session::new();
        session.add_document(imported.clone(), None);
        params["layer"] = json!(id.0);
        session.execute("type.setStyle", params.clone()).unwrap();
        let layer = text(&session, id);
        assert!(!layer.psd_first_baseline.as_ref().unwrap().matches(&layer.char_runs()[0].style), "{params}");
        let mut without_hint = layer.clone();
        without_hint.psd_first_baseline = None;
        let mut engine = photocraft_text::TextEngine::new();
        let layout = engine.layout(layer, 72.0);
        let fallback = engine.layout(&without_hint, 72.0);
        assert!(!layout.lines.is_empty(), "{params}");
        assert_eq!(layout.lines, fallback.lines, "{params}");
    }
}

/// Keep imported text aligned through edit entry, typing, undo/redo and native/PSD saves.
#[test]
fn entering_psd_type_edit_without_typing_keeps_the_recorded_baseline() {
    let bytes = synthetic_psd();
    let imported = photocraft_io::import("baseline.psd", &bytes).unwrap().document;
    let id = imported.layers[0].id;
    let mut session = Session::new();
    session.add_document(imported, None);
    let original = text(&session, id).cache.as_ref().unwrap().content_bounds();
    let original_text = text(&session, id).text.clone();
    let native = photocraft_io::export(&session.active().unwrap().doc, "baseline.pcraft", &Default::default()).unwrap().bytes;
    let native = photocraft_io::import("baseline.pcraft", &native).unwrap().document;
    let LayerContent::Text(native_type) = &native.layers[0].content else { panic!("type layer") };
    assert_eq!(native_type.psd_first_baseline, text(&session, id).psd_first_baseline);
    session.execute("type.edit", json!({"layer": id.0})).unwrap();
    let edited = text(&session, id).cache.as_ref().unwrap().content_bounds();
    assert!((edited.y0 - original.y0).abs() <= 1, "redraw shifted vertically: {original:?} → {edited:?}");
    assert!((edited.x0 - original.x0).abs() <= 1);
    assert_eq!(text(&session, id).text, original_text);
    assert!(session.undo());
    assert_eq!(text(&session, id).cache.as_ref().unwrap().content_bounds(), original);
    assert!(session.redo());
    assert_eq!(text(&session, id).cache.as_ref().unwrap().content_bounds(), edited);
    session.execute("type.edit", json!({"layer": id.0, "replace": {"start": 5, "end": 5, "text": "!"}})).unwrap();
    assert_eq!(text(&session, id).text, "Hello!");
    let layout = photocraft_text::TextEngine::new().layout(text(&session, id), 72.0);
    assert_eq!(layout.lines.len(), 1);
    assert!(layout.lines[0].baseline > 30.0, "caret layout uses the PSD baseline");
    let saved = photocraft_io::export(&session.active().unwrap().doc, "baseline.psd", &Default::default()).unwrap().bytes;
    let reopened = photocraft_io::import("baseline.psd", &saved).unwrap().document;
    let reopened_id = reopened.layers[0].id;
    let LayerContent::Text(reopened_type) = &reopened.layers[0].content else { panic!("type layer") };
    assert_eq!(reopened_type.text, "Hello!");
    let reopened_before = reopened_type.cache.as_ref().unwrap().content_bounds();
    assert_eq!(reopened_before, text(&session, id).cache.as_ref().unwrap().content_bounds());
    let mut reopened_session = Session::new();
    reopened_session.add_document(reopened, None);
    reopened_session.execute("type.edit", json!({"layer": reopened_id.0})).unwrap();
    let reopened_after = text(&reopened_session, reopened_id).cache.as_ref().unwrap().content_bounds();
    assert!((reopened_after.y0 - reopened_before.y0).abs() <= 1);
    assert!((reopened_after.x0 - reopened_before.x0).abs() <= 1);
    let recorded = text(&session, id).psd_first_baseline.as_ref().unwrap().offset_px;
    session.execute("type.setStyle", json!({"layer": id.0, "size": 48.0})).unwrap();
    let resized = photocraft_text::TextEngine::new().layout(text(&session, id), 72.0);
    assert!((resized.lines[0].baseline - recorded).abs() > 1.0, "a changed font size invalidates the PSD baseline");
}

/// Reject out-of-box baseline hints restored from native files without hiding paragraph text.
#[test]
fn invalid_native_psd_baseline_does_not_hide_the_first_line() {
    let mut imported = photocraft_io::import("baseline.psd", &synthetic_psd()).unwrap().document;
    let expected = {
        let LayerContent::Text(layer) = &imported.layers[0].content else { panic!("type layer") };
        let mut without_hint = layer.clone();
        without_hint.psd_first_baseline = None;
        photocraft_text::TextEngine::new().layout(&without_hint, 72.0).lines[0].baseline
    };
    for offset in [1000.0, -1000.0] {
        let LayerContent::Text(layer) = &mut imported.layers[0].content else { panic!("type layer") };
        layer.psd_first_baseline.as_mut().unwrap().offset_px = offset;
        let native = photocraft_io::export(&imported, "baseline.pcraft", &Default::default()).unwrap().bytes;
        let reopened = photocraft_io::import("baseline.pcraft", &native).unwrap().document;
        let LayerContent::Text(layer) = &reopened.layers[0].content else { panic!("type layer") };
        let layout = photocraft_text::TextEngine::new().layout(layer, 72.0);
        assert_eq!(layout.lines.len(), 1, "offset {offset}");
        assert_eq!(layout.lines[0].baseline, expected, "offset {offset}");
    }
}

/// Scale the hint with the paragraph box and retain the resulting baseline after PSD save/reopen.
#[test]
fn resolution_change_scales_imported_psd_baseline_with_its_box() {
    let imported = photocraft_io::import("baseline.psd", &synthetic_psd()).unwrap().document;
    let id = imported.layers[0].id;
    let mut session = Session::new();
    session.add_document(imported, None);
    let before = text(&session, id).psd_first_baseline.as_ref().unwrap().offset_px;
    session.execute("image.imageSize", json!({"resolution": 144.0, "resample": "none"})).unwrap();
    let layer = text(&session, id);
    let after = layer.psd_first_baseline.as_ref().unwrap().offset_px;
    assert!((after - before * 2.0).abs() <= 0.001);
    let TextShape::Box { y, .. } = layer.shape else { panic!("text box") };
    let doc = &session.active().unwrap().doc;
    // The resolution change leaves the old cache in place until an edit redraws it.
    let mut engine = photocraft_text::TextEngine::new();
    let (layout, rendered) = engine.render(layer, 144.0, doc.pixel_format());
    assert_eq!(layout.lines.len(), 1);
    assert!((layout.lines[0].baseline - y - after).abs() <= 0.001);
    let expected = rendered.surface.content_bounds();
    assert!(expected.height() > 0);
    let saved = photocraft_io::export(doc, "baseline.psd", &Default::default()).unwrap().bytes;
    let reopened = photocraft_io::import("baseline.psd", &saved).unwrap().document;
    let LayerContent::Text(reopened) = &reopened.layers[0].content else { panic!("type layer") };
    assert!((reopened.psd_first_baseline.as_ref().unwrap().offset_px - after).abs() <= 0.001);
    let reopened_layout = photocraft_text::TextEngine::new().layout(reopened, 144.0);
    assert_eq!(reopened_layout.lines.len(), 1);
    assert!((reopened_layout.lines[0].baseline - layout.lines[0].baseline).abs() <= 0.001);
    session.execute("type.edit", json!({"layer": id.0})).unwrap();
    assert_eq!(text(&session, id).text, "Hello");
    assert_eq!(text(&session, id).cache.as_ref().unwrap().content_bounds(), expected);
}
