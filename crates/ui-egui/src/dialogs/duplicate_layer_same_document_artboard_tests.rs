//! #27140: Duplicate Layer puts the copy into another artboard of the same document: at its place relative to its own
//! artboard, or centred when a layer outside every artboard would lie off the picked one.

use craft::ui::dialog::DialogId;
use photocraft_doc::{Document, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};

/// The measured document: 600 x 400 with artboard One (0,0) and Two (300,100), both 200 x 150, a layer on each, and
/// Loose outside both.
fn app() -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 600, "height": 400, "name": "boards"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Loose"})).unwrap();
    fill(&mut s, Rect::from_xywh(50, 200, 40, 40));
    for (board, rect, layer, at) in [("One", [0, 0, 200, 150], "In One", (20, 20)), ("Two", [300, 100, 200, 150], "In Two", (310, 110))] {
        s.execute("layer.new.artboard", json!({"name": board, "rect": rect})).unwrap();
        s.execute("layer.new.layer", json!({"name": layer})).unwrap();
        fill(&mut s, Rect::from_xywh(at.0, at.1, 30, 30));
    }
    PhotocraftApp::new(s, crate::Services::default())
}

/// Fills `rect` of the active layer.
fn fill(s: &mut photocraft_engine::Session, rect: Rect) {
    s.edit("fill", |doc, active| {
        let surf = active.and_then(|id| doc.layer_mut(id)).and_then(photocraft_doc::Layer::surface_mut).expect("a pixel layer");
        let n = surf.channels();
        surf.write_region(rect, &vec![1.0; rect.width() as usize * rect.height() as usize * n]);
        Ok(())
    })
    .unwrap();
}

fn doc(app: &PhotocraftApp) -> &Document {
    &app.session.active().unwrap().doc
}

fn id(app: &PhotocraftApp, name: &str) -> LayerId {
    doc(app).walk().into_iter().find(|(_, _, l)| l.name == name).map(|(_, _, l)| l.id).unwrap()
}

/// The Artboard value of the artboard `name`.
fn key(app: &PhotocraftApp, name: &str) -> String {
    id(app, name).0.to_string()
}

fn bounds(app: &PhotocraftApp, layer: LayerId) -> Rect {
    photocraft_engine::layer_copy_cmds::shown_bounds(doc(app).layer(layer).unwrap()).unwrap()
}

/// The dialog on `layer`, and the artboard it preselects.
fn open(app: &mut PhotocraftApp, layer: &str) -> (DialogId, Option<String>) {
    let layer = id(app, layer);
    app.session.execute("layer.select", json!({"layer": layer.0})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "layer.duplicate", json!({})).unwrap();
    crate::dialogs::testing::show(app);
    let dialog = top(app);
    let picked = fields(app, dialog).text("artboard").map(str::to_owned);
    (dialog, picked)
}

/// OK; the copy it made, which is the active layer.
fn ok(app: &mut PhotocraftApp, dialog: DialogId) -> LayerId {
    let (ctx, count) = (app.ctx().clone(), doc(app).layer_count());
    crate::dialogs::confirm(app, &ctx, dialog).unwrap();
    for _ in 0..2 {
        crate::dialogs::testing::show(app);
    }
    assert_eq!(doc(app).layer_count(), count + 1, "one copy");
    app.session.active().unwrap().active_layer.unwrap()
}

/// Duplicates `layer` through the dialog, with the Artboard row set to `pick` (`None`: left as it opens).
fn duplicate(app: &mut PhotocraftApp, layer: &str, pick: Option<&str>) -> LayerId {
    let (dialog, _) = open(app, layer);
    if let Some(pick) = pick {
        let value = if pick == "canvas" { pick.to_owned() } else { key(app, pick) };
        set(app, dialog, "artboard", json!(value)).unwrap();
    }
    ok(app, dialog)
}

#[test]
fn the_row_preselects_the_artboard_of_the_active_layer() {
    for (layer, board) in [("In One", Some("One")), ("In Two", Some("Two")), ("Loose", None)] {
        let mut app = app();
        let expected = board.map_or("canvas".to_owned(), |b| key(&app, b));
        assert_eq!(open(&mut app, layer).1, Some(expected), "{layer}");
    }
}

#[test]
fn the_copy_lands_in_the_picked_artboard_at_the_measured_place() {
    // Layer, pick, the copy's artboard and its top left corner.
    for (layer, pick, board, at) in [
        ("In Two", "One", Some("One"), (10, 10)),
        ("In One", "Two", Some("Two"), (320, 120)),
        ("Loose", "One", Some("One"), (79, 55)),
        ("In One", "canvas", Some("One"), (20, 20)),
        ("Loose", "canvas", None, (50, 200)),
    ] {
        let mut app = app();
        let (size, original) = (bounds(&app, id(&app, layer)).size(), id(&app, layer));
        let copy = duplicate(&mut app, layer, Some(pick));
        let to = bounds(&app, copy);
        assert_eq!(((to.x0, to.y0), to.size()), (at, size), "{layer} to {pick}");
        assert_eq!(doc(&app).artboard_of(copy), board.map(|b| id(&app, b)), "{layer} to {pick}");
        if pick != "canvas" {
            let children = doc(&app).layer(id(&app, pick)).unwrap().children().unwrap();
            assert_eq!(children.last().map(|l| l.id), Some(copy), "{layer} to {pick}: on top of the board");
        }
        assert!(doc(&app).layer(original).is_some());
    }
}

/// The rounding of a centred copy never puts it beside the board.
#[test]
fn a_centred_pixel_stays_on_an_artboard_one_pixel_wide() {
    let mut app = app();
    let loose = id(&app, "Loose");
    app.session.execute("layer.select", json!({"layer": loose.0})).unwrap();
    app.session.execute("layer.new.layer", json!({"name": "Dot"})).unwrap();
    fill(&mut app.session, Rect::from_xywh(10, 10, 1, 1));
    app.session.execute("layer.new.artboard", json!({"name": "Thin", "rect": [550, 100, 1, 150]})).unwrap();
    let copy = duplicate(&mut app, "Dot", Some("Thin"));
    let to = bounds(&app, copy);
    assert!(Rect::from_xywh(550, 100, 1, 150).contains_rect(&to), "{to:?}");
}

#[test]
fn the_preselected_artboard_left_alone_is_a_plain_duplicate() {
    let mut app = app();
    let (original, board) = (id(&app, "In One"), id(&app, "One"));
    // With a layer above the original, on top of the board and beside the original are two places.
    app.session.execute("layer.select", json!({"layer": original.0})).unwrap();
    app.session.execute("layer.new.layer", json!({"name": "Over"})).unwrap();
    let copy = duplicate(&mut app, "In One", None);
    let order: Vec<_> = doc(&app).layer(board).unwrap().children().unwrap().iter().map(|l| l.id).collect();
    assert_eq!(order, [original, copy, id(&app, "Over")]);
    assert_eq!(bounds(&app, copy), bounds(&app, original));
    let step = app.session.journal.iter().rev().find(|(id, _)| id == "layer.duplicate").map(|(_, p)| p.clone()).unwrap();
    assert_eq!(step.get("artboard"), None, "{step}");
}

/// Without the dialog: by name or id, in one undo step, and journaled by name.
#[test]
fn the_command_takes_the_artboard_and_undo_takes_the_copy_back() {
    for by_id in [false, true] {
        let mut app = app();
        let (layer, one, count) = (id(&app, "In Two"), id(&app, "One"), doc(&app).layer_count());
        let pick = if by_id { json!({"layer": layer.0, "artboardId": one.0}) } else { json!({"layer": layer.0, "artboard": "One"}) };
        let copy = LayerId(app.session.execute("layer.duplicate", pick).unwrap()["layer"].as_u64().unwrap());
        assert_eq!(doc(&app).artboard_of(copy), Some(one));
        let (_, step) = app.session.journal.last().cloned().unwrap();
        assert_eq!((step["artboard"].clone(), step.get("artboardId")), (json!("One"), None));
        app.session.execute("edit.undo", json!({})).unwrap();
        assert!(doc(&app).layer(copy).is_none());
        assert_eq!(doc(&app).layer_count(), count);
    }
}

#[test]
fn an_unlinked_mask_comes_along_and_stays_unlinked() {
    let mut app = app();
    let layer = id(&app, "In Two");
    app.session
        .edit("mask", |doc, _| {
            let mut mask = photocraft_doc::LayerMask::hide_all();
            mask.surface.write_region(Rect::from_xywh(310, 110, 10, 30), &[1.0; 300]);
            mask.linked = false;
            doc.layer_mut(layer).unwrap().mask = Some(mask);
            Ok(())
        })
        .unwrap();
    let from = bounds(&app, layer);
    let copy = duplicate(&mut app, "In Two", Some("One"));
    assert_eq!(bounds(&app, copy), from.translate(-300, -100), "the same part shows");
    assert!(!doc(&app).layer(copy).unwrap().mask.as_ref().unwrap().linked);
}

/// Several layers, a group and an artboard are not measured: the row stays greyed on Canvas for them, and the command
/// refuses an artboard instead of leaving the copies elsewhere.
#[test]
fn what_is_not_measured_keeps_the_plain_duplicate() {
    let refused = |app: &mut PhotocraftApp, params: Value| {
        let count = doc(app).layer_count();
        app.session.execute("layer.duplicate", params).unwrap_err();
        assert_eq!(doc(app).layer_count(), count);
    };
    let mut app = app();
    let (two, layer) = (id(&app, "Two"), id(&app, "In Two"));
    refused(&mut app, json!({"layer": two.0, "artboard": "One"}));
    refused(&mut app, json!({"layer": layer.0, "artboard": "Nope"}));
    refused(&mut app, json!({"layer": layer.0, "artboard": "One", "document": "new"}));
    assert_eq!(open(&mut app, "Two").1.as_deref(), Some("canvas"), "an artboard");
}
