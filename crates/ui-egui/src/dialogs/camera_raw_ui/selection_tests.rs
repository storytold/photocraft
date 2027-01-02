//! The open-time dialog with several raws selected in its filmstrip: an edit reaches each selected raw, one undo
//! takes it back on each, and Open opens only the selected raws.

use craft::imaging::raw::RawDevelopSettings as CameraRaw;
use serde_json::{Value, json};

use super::{PhotocraftApp, filmstrip, menu};

/// Three raws in the filmstrip, the first shown.
fn three_raws() -> (Box<PhotocraftApp>, egui::Context) {
    // The other raw-open tests' fixture: it takes their turn at the process-wide decode cache.
    let (mut app, dng) = super::tests::raw_app();
    let ctx = app.ctx().clone();
    for name in ["one.dng", "two.dng", "three.dng"] {
        app.open_bytes(name, &dng).unwrap();
    }
    assert_eq!(app.raw_shelf.len(), 3);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    (app, ctx)
}

/// A RAW Develop control request, then frames so the workspace reports what it did and the app takes it.
fn ui(app: &mut PhotocraftApp, ctx: &egui::Context, request: Value) -> Value {
    let reply = menu(app, ctx, "filter.cameraRaw", &json!({ "ui": request })).expect("RAW Develop answers").expect("the request applies");
    for _ in 0..3 {
        crate::canvas::testing::frame(app);
    }
    reply
}

/// The settings filmstrip raw `index` keeps.
fn kept(app: &PhotocraftApp, index: usize) -> Option<CameraRaw> {
    app.raw_shelf.get(index).and_then(|held| held.kept.as_ref()).map(|(settings, _)| settings.clone())
}

#[test]
fn an_edit_with_several_selected_reaches_each_and_one_undo_takes_it_back() {
    let (mut app, ctx) = three_raws();
    ui(&mut app, &ctx, json!({"set": {"select": [1]}}));
    let before = picture(&app, 1);
    ui(&mut app, &ctx, json!({"set": {"exposure": 2.0}}));
    assert_eq!(kept(&app, 1).map(|s| s.exposure), Some(2.0), "the selected raw takes the edit");
    assert_eq!(kept(&app, 2), None, "the raw not selected is left alone");
    assert!(picture(&app, 1).is_some() && picture(&app, 1) != before, "its tile shows a new picture");

    ui(&mut app, &ctx, json!({"undo": true}));
    assert_eq!(kept(&app, 1).map(|s| s.exposure), Some(0.0), "one undo takes it back on the other raw too");
    ui(&mut app, &ctx, json!({"redo": true}));
    assert_eq!(kept(&app, 1).map(|s| s.exposure), Some(2.0));

    // Shown, the raw has the settings the edit gave it.
    ui(&mut app, &ctx, json!({"set": {"show": 1}}));
    let shown = super::settings(&app).cloned().expect("RAW Develop is open");
    assert_eq!(shown.exposure, 2.0);
}

#[test]
fn open_opens_only_the_selected_raws_with_the_edit() {
    let (mut app, ctx) = three_raws();
    let names: Vec<String> = app.raw_shelf.iter().map(|held| held.raw.name.clone()).collect();
    ui(&mut app, &ctx, json!({"set": {"select": [2]}}));
    // The edit and Open in one request: Open reads the other raw's settings before any frame reports them.
    let reply = ui(&mut app, &ctx, json!({"set": {"exposure": 1.0}, "commit": true}));
    let opened = reply.pointer("/result/opened").or_else(|| reply.get("opened")).and_then(Value::as_array).map(Vec::len);
    assert_eq!(opened, Some(2), "{reply}");
    assert!(app.raw_shelf.is_empty() && app.raw.is_none());
    let open: Vec<String> = app.session.documents().iter().map(|st| st.doc.name.clone()).collect();
    assert_eq!(open.len(), 2, "the raw not selected is closed: {open:?}");
    assert!(!open.iter().any(|name| name.contains(names[1].trim_end_matches(".dng"))), "{open:?}");
    let third = app.session.documents().iter().find(|st| st.doc.name.contains("three")).expect("the selected third raw opened");
    let first = app.session.documents().iter().find(|st| st.doc.name.contains("one")).expect("the shown raw opened");
    assert!(mean(&third.doc) > 0.0 && (mean(&third.doc) - mean(&first.doc)).abs() < 1e-3, "both open with the same Exposure");
}

/// The picture filmstrip tile `index` shows.
fn picture(app: &PhotocraftApp, index: usize) -> Option<egui::TextureId> {
    super::hosted(app)?.workspace().filmstrip().get(index)?.picture.map(|picture| picture.id)
}

/// The mean of the red channel of a document's first pixel layer.
fn mean(doc: &photocraft_doc::Document) -> f32 {
    let Some(surf) = doc.layers.iter().find_map(|l| l.surface()) else { return 0.0 };
    let area = doc.bounds();
    let mut sum = 0.0f32;
    let mut n = 0.0f32;
    for y in (area.y0..area.y1).step_by(4) {
        for x in (area.x0..area.x1).step_by(4) {
            sum += surf.rgba(x, y)[0];
            n += 1.0;
        }
    }
    sum / n.max(1.0)
}

/// An Open where every selected raw fails closes nothing: the raw not selected stays, and each tile still names the raw
/// at its place in the filmstrip, so a retry opens and keeps the same raws.
#[test]
fn an_open_where_every_selected_raw_fails_keeps_the_others_in_place() {
    let (mut app, ctx) = three_raws();
    let ids: Vec<_> = app.raw_shelf.iter().map(|held| held.raw.document).collect();
    ui(&mut app, &ctx, json!({"set": {"select": [2]}}));
    ui(&mut app, &ctx, json!({"set": {"exposure": 1.0}}));
    let bad = Some(std::sync::Arc::new(b"not a raw file".to_vec()));
    app.raw_shelf[2].raw.bytes = bad.clone();
    if let Some(raw) = app.raw.as_mut().and_then(|session| session.raw_open.as_mut()) {
        raw.bytes = bad;
    }
    let refused = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).expect("RAW Develop answers");
    assert!(refused.is_err(), "both selected raws fail: {refused:?}");
    let left: Vec<_> = app.raw_shelf.iter().map(|held| held.raw.document).collect();
    assert_eq!(left, ids, "every raw stays at its place, the one not selected too");
    assert!(app.session.documents().is_empty(), "no failed raw stays behind as a document");
    assert!(app.raw.is_some(), "the dialog stays open");
}

/// Open's reply names the opened raw's tab as it is after the raws not selected closed.
#[test]
fn open_replies_with_the_tab_the_raw_has_after_the_others_close() {
    let (mut app, ctx) = three_raws();
    ui(&mut app, &ctx, json!({"set": {"show": 2}}));
    let third = app.raw_shelf[2].raw.document;
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).expect("RAW Develop answers").expect("Open");
    let index = reply.pointer("/result/document").or_else(|| reply.get("document")).and_then(Value::as_u64).expect("a document index");
    assert_eq!(app.session.documents().len(), 1, "only the raw selected is a document");
    assert_eq!(app.session.documents().get(index as usize).map(|st| st.doc.id), Some(third), "{reply}");
}

/// Open gives the raws their tabs in the order of the filmstrip, whichever of them is shown.
#[test]
fn open_adds_the_raws_in_the_order_of_the_filmstrip() {
    let (mut app, ctx) = three_raws();
    ui(&mut app, &ctx, json!({"set": {"show": 2}}));
    ui(&mut app, &ctx, json!({"set": {"selectAll": true}, "commit": true}));
    let names: Vec<&str> = app.session.documents().iter().map(|st| st.doc.name.as_str()).collect();
    assert_eq!(names, ["one.dng", "two.dng", "three.dng"]);
}

/// A raw that opened after the dialog has no tile in it. Done, Open and Cancel leave it alone, and it gets the next
/// dialog.
#[test]
fn a_raw_the_dialog_does_not_show_waits_for_the_next_one() {
    for action in ["done", "commit", "cancel"] {
        let (mut app, dng) = super::tests::raw_app();
        let ctx = app.ctx().clone();
        app.open_bytes("one.dng", &dng).unwrap();
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        app.open_bytes("late.dng", &dng).unwrap();
        let late = app.raw_shelf[1].raw.document;
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {(action): true}})).unwrap().unwrap();
        // Done is answered, and the next dialog opened, on the frames after.
        for _ in 0..4 {
            crate::canvas::testing::frame(&mut app);
        }
        assert_eq!(app.raw_shelf.iter().map(|h| h.raw.document).collect::<Vec<_>>(), [late], "{action}");
        assert!(super::open::raw_document(&app, &app.raw_shelf[0].raw).is_some(), "{action}: its document is still held");
        let shown = app.raw.as_ref().and_then(|session| session.raw_open.as_ref()).map(|raw| raw.document);
        assert_eq!(shown, Some(late), "{action}: the next dialog shows it");
    }
}

#[test]
fn an_edited_unselected_raw_returns_after_a_successful_subset_open() {
    for (field, change) in [
        ("settings", json!({"contrast": 24.0})),
        ("method", json!({"demosaic":"bilinear"})),
        ("rating", json!({"rating": 3})),
        ("label", json!({"label":"approved"})),
        ("deletion", json!({"markedForDeletion":true})),
    ] {
        let (mut app, ctx) = three_raws();
        let first = app.raw_shelf[0].raw.document;
        let third = app.raw_shelf[2].raw.document;
        ui(&mut app, &ctx, json!({"set": change}));
        ui(&mut app, &ctx, json!({"set":{"show":2}}));
        assert!(app.has_unsaved_work(), "{field}");
        ui(&mut app, &ctx, json!({"commit":true}));
        assert_eq!(app.session.documents().len(), 1, "{field}");
        assert_eq!(app.session.documents()[0].doc.id, third);
        assert_eq!(app.raw_shelf.len(), 1, "{field}: only the edited companion returns");
        assert_eq!(app.raw_shelf[0].raw.document, first);
        assert_eq!(app.raw.as_ref().and_then(|s| s.raw_open.as_ref()).unwrap().document, first);
        assert!(app.has_unsaved_work(), "{field}");
        let held = &app.raw_shelf[0].raw;
        match field {
            "settings" => assert_eq!(super::settings(&app).unwrap().contrast, 24.0),
            "method" => assert_ne!(held.demosaic, held.developed_with),
            "rating" => assert_eq!(held.marks.rating, 3),
            "label" => assert!(held.marks.label.is_some()),
            _ => assert!(held.trash),
        }
        ui(&mut app, &ctx, json!({"cancel":true}));
        assert!(app.raw_shelf.is_empty() && app.raw.is_none());
        assert_eq!(app.session.documents().len(), 1);
        assert_eq!(app.session.documents()[0].doc.id, third);
    }
}

#[test]
fn an_oversized_edited_companion_does_not_fall_back_to_defaults() {
    let (mut app, ctx) = three_raws();
    let ids: Vec<_> = app.raw_shelf.iter().map(|h| h.raw.document).collect();
    let set_width = |app: &mut PhotocraftApp, width| {
        std::sync::Arc::make_mut(app.raw_shelf[1].raw.developed.as_mut().unwrap()).size.width = width;
    };
    let width = app.raw_shelf[1].raw.developed.as_ref().unwrap().size.width;
    set_width(&mut app, 2_000_000);
    ui(&mut app, &ctx, json!({"set":{"select":[1]}}));
    ui(&mut app, &ctx, json!({"set":{"contrast":24}}));
    assert_eq!(kept(&app, 1).unwrap().contrast, 24.0);
    ui(&mut app, &ctx, json!({"set":{"select":[]}}));
    let request = json!({"ui":{"commit":true}});
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &request).unwrap();
    for _ in 0..3 {
        super::take(&mut app, &ctx);
    }
    assert!(reply.unwrap_err().contains("too large"));
    assert!(app.session.documents().is_empty());
    assert_eq!(app.raw_shelf.iter().map(|h| h.raw.document).collect::<Vec<_>>(), ids);
    assert!(app.raw.is_some() && app.has_unsaved_work());
    assert_eq!(kept(&app, 1).unwrap().contrast, 24.0);
    // Remove the synthetic preview fault. One Open admits the shown raw and the companion returns, still edited.
    set_width(&mut app, width);
    ui(&mut app, &ctx, json!({"commit":true}));
    assert_eq!(app.session.documents().len(), 1);
    assert_eq!(app.raw_shelf.len(), 1);
    assert_eq!(app.raw_shelf[0].raw.document, ids[1]);
    assert_eq!(super::settings(&app).unwrap().contrast, 24.0);
}
