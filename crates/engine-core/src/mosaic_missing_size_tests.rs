//! #31136: a scripted Mosaic without a cell size uses 2 px cells, not 10, does not
//! carry over an earlier run's size, and matches in action files and smart filters.

use craft_psd::atn::{self, AtnAction, AtnEvent, AtnFile, AtnItem};
use craft_psd::descriptor::{Descriptor, UnicodeString};
use photocraft_algo::FilterParams;
use photocraft_color::BlendMode;
use photocraft_doc::{LayerContent, SmartFilter};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const MOSAIC: &str = "filter.pixelate.mosaic";

/// A small document with a crisp colour pattern where 2 px, 10 px and 25 px cells look distinct.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    s.edit("pattern", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 0..24 {
            for x in 0..32 {
                let c = if (x + y) % 3 == 0 {
                    [0.9, 0.2, 0.1, 1.0]
                } else if x % 5 == 0 {
                    [0.1, 0.3, 0.85, 1.0]
                } else {
                    [0.95, 0.9, 0.2, 1.0]
                };
                surf.fill_rect(Rect::new(x, y, x + 1, y + 1), &c);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn rendered(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::render(&s.active().unwrap().doc, Rect::new(0, 0, 32, 24)).into_px()
}

fn reported_cell_size(reply: &Value) -> f32 {
    match serde_json::from_value::<FilterParams>(reply["filter"].clone()).unwrap() {
        FilterParams::Mosaic { cell_size } => cell_size,
        other => panic!("not Mosaic: {other:?}"),
    }
}

#[test]
fn scripted_mosaic_without_size_uses_2_even_after_a_25_px_run() {
    let mut explicit_2 = session();
    explicit_2.execute(MOSAIC, json!({"cellSize": 2})).unwrap();
    let pixels_2 = rendered(&explicit_2);

    let mut explicit_10 = session();
    explicit_10.execute(MOSAIC, json!({"cellSize": 10})).unwrap();
    assert_ne!(pixels_2, rendered(&explicit_10), "2 px and 10 px cells must differ");

    let mut omitted = session();
    let reply = omitted.execute(MOSAIC, json!({})).unwrap();
    assert_eq!(reported_cell_size(&reply), 2.0);
    assert_eq!(rendered(&omitted), pixels_2);

    // A prior run at 25 px must not carry over to a subsequent run without a size.
    let mut after_25 = session();
    after_25.execute(MOSAIC, json!({"cellSize": 25})).unwrap();
    after_25.execute("edit.undo", json!({})).unwrap();
    let reply_after = after_25.execute(MOSAIC, json!({})).unwrap();
    assert_eq!(reported_cell_size(&reply_after), 2.0);
    assert_eq!(rendered(&after_25), pixels_2);
}

#[test]
fn command_doc_line_names_2_as_default() {
    crate::install().unwrap();
    let spec = crate::commands::find(MOSAIC).expect("Mosaic is a command");
    assert_eq!(spec.params, r#"{"cellSize":2..200=2}"#);
}

#[test]
fn action_round_trip_and_imported_step_without_size_play_with_2() {
    let mut expected = session();
    expected.execute(MOSAIC, json!({"cellSize": 2})).unwrap();
    let pixels_2 = rendered(&expected);

    // A `{}` step saved to an action file and loaded again plays with 2.
    let mut saver = crate::session();
    saver.actions_mut().list.push(Action::new("M", vec![ActionStep::new(MOSAIC, json!({}))])).unwrap();
    let saved = saver.execute("actions.save", json!({"action": "M"})).unwrap();

    let mut replayed = session();
    replayed.execute("actions.load", json!({"data": saved["data"]})).unwrap();
    let play = replayed.execute("actions.play", json!({"action": "M"})).unwrap();
    assert!(play.get("failed").is_none(), "{play}");
    assert_eq!(rendered(&replayed), pixels_2);

    // An imported ATN step for Mosaic (`Msc `) without a size plays with 2.
    let file = AtnFile {
        name: UnicodeString::new_nul("Set"),
        actions: vec![AtnAction {
            name: UnicodeString::new_nul("Imported"),
            items: vec![AtnItem {
                enabled: true,
                event: AtnEvent::Code(*b"Msc "),
                descriptor: Some(Descriptor::new("null")),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let encoded = photocraft_paint::tile::b64_encode(&atn::write(&file).unwrap());
    let mut imported = session();
    imported.execute("actions.load", json!({"data": encoded})).unwrap();
    let play_imp = imported.execute("actions.play", json!({"action": "Imported"})).unwrap();
    assert!(play_imp.get("failed").is_none(), "{play_imp}");
    assert_eq!(rendered(&imported), pixels_2);
}

#[test]
fn smart_filter_without_stored_size_renders_and_exports_with_2() {
    let mut explicit = session();
    explicit.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    explicit.execute(MOSAIC, json!({"cellSize": 2})).unwrap();
    let pixels_2 = rendered(&explicit);

    let mut omitted = session();
    omitted.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    omitted.execute(MOSAIC, json!({})).unwrap();
    assert_eq!(rendered(&omitted), pixels_2);

    let st = omitted.active().unwrap();
    let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else {
        panic!("expected smart object");
    };
    assert_eq!(sm.smart_filters.len(), 1);
    let sf = &sm.smart_filters[0];
    assert_eq!(sf.params, json!({}));

    let desc = photocraft_io::smart_map::item_for_filter(sf).unwrap();
    let round_tripped = photocraft_io::smart_map::filter_from_item(&desc);
    assert_eq!(round_tripped.command, MOSAIC);
    assert_eq!(round_tripped.params["cellSize"], json!(2.0));

    // Also verify directly with a hand-constructed smart filter lacking cellSize.
    let bare = SmartFilter { command: MOSAIC.into(), params: json!({}), blend: BlendMode::Normal, opacity: 1.0, visible: true };
    let bare_desc = photocraft_io::smart_map::item_for_filter(&bare).unwrap();
    assert_eq!(photocraft_io::smart_map::filter_from_item(&bare_desc).params["cellSize"], json!(2.0));
}
