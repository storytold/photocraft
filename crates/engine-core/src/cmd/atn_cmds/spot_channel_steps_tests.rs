use super::*;
use crate::actions_cmds::ActionStep;
use photocraft_color::Color;

fn action_file(items: Vec<AtnItem>) -> Vec<u8> {
    let file = AtnFile {
        name: UnicodeString::new_nul("Spot Steps"),
        expanded: true,
        actions: vec![AtnAction { name: UnicodeString::new_nul("Run"), items, ..Default::default() }],
        ..Default::default()
    };
    atn::write(&file).unwrap()
}

fn atn_item(code_bytes: [u8; 4], label: &str, d: Descriptor) -> AtnItem {
    AtnItem { event: AtnEvent::Code(code_bytes), dictionary: label.as_bytes().to_vec(), descriptor: Some(d), ..Default::default() }
}

fn rgb(r: f64, g: f64, b: f64) -> D {
    D::Descriptor(desc("RGBC").with("Rd  ", D::Double(r)).with("Grn ", D::Double(g)).with("Bl  ", D::Double(b)))
}

fn book_color() -> D {
    D::Descriptor(
        desc("BkCl")
            .with("Bk  ", text("PANTONE+ Solid Coated"))
            .with("Nm  ", text("PANTONE 185 C"))
            .with("bookID", D::Integer(3002))
            .with("bookKey", D::RawData(b"185C".to_vec())),
    )
}

fn native_item(id: &str, params: &Value) -> AtnItem {
    let d = desc("null").with("command", text(id)).with("params", text(&serde_json::to_string(params).unwrap()));
    AtnItem { event: AtnEvent::name("photocraftCommand"), dictionary: id.as_bytes().to_vec(), descriptor: Some(d), ..Default::default() }
}

fn test_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s
}

#[test]
fn make_spot_channel_loads_and_plays_with_name_color_and_solidity() {
    let spot = desc("SCch").with("Nm  ", text("Metallic Gold")).with("Clr ", rgb(212.0, 175.0, 55.0)).with("Opct", D::Integer(75));
    let bytes = action_file(vec![atn_item(*b"Mk  ", "Make", desc("null").with("Nw  ", D::Descriptor(spot)))]);

    let imported = import(&bytes).unwrap();
    assert!(imported.unsupported.is_empty(), "expected no unsupported steps: {:?}", imported.unsupported);
    assert_eq!(imported.actions[0].steps.len(), 1);
    let step = &imported.actions[0].steps[0];
    assert_eq!(step.command, "channel.newSpot");
    assert_eq!(step.params, json!({"name": "Metallic Gold", "color": "#d4af37", "solidity": 75}));

    let mut s = test_session();
    s.execute(&step.command, step.params.clone()).unwrap();
    let ch = &s.active().unwrap().doc.channels[0];
    assert_eq!(ch.name, "Metallic Gold");
    let (ink, solidity) = ch.spot.expect("created channel must be a spot channel");
    let expected = Color::rgb(212.0 / 255.0, 175.0 / 255.0, 55.0 / 255.0);
    assert!((ink.to_rgb()[0] - expected.to_rgb()[0]).abs() < 1e-3);
    assert!((ink.to_rgb()[1] - expected.to_rgb()[1]).abs() < 1e-3);
    assert!((ink.to_rgb()[2] - expected.to_rgb()[2]).abs() < 1e-3);
    assert!((solidity - 0.75).abs() < 1e-6);
}

#[test]
fn set_spot_channel_options_changes_only_the_keys_it_holds() {
    let make_spot = desc("SCch").with("Nm  ", text("Ink A")).with("Clr ", rgb(0.0, 128.0, 255.0)).with("Opct", D::Integer(90));
    let set_solidity = desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(desc("SCch").with("Opct", D::Integer(55))));
    let bytes = action_file(vec![atn_item(*b"Mk  ", "Make", desc("null").with("Nw  ", D::Descriptor(make_spot))), atn_item(*b"setd", "Set", set_solidity)]);

    let imported = import(&bytes).unwrap();
    assert!(imported.unsupported.is_empty());
    assert_eq!(imported.actions[0].steps[1].command, "channel.options");
    assert_eq!(imported.actions[0].steps[1].params, json!({"solidity": 55}));

    let mut s = test_session();
    for step in &imported.actions[0].steps {
        s.execute(&step.command, step.params.clone()).unwrap();
    }
    let ch = &s.active().unwrap().doc.channels[0];
    assert_eq!(ch.name, "Ink A", "name must be unchanged");
    let (ink, solidity) = ch.spot.expect("must remain a spot channel");
    assert!((ink.to_rgb()[0] - 0.0).abs() < 1e-3, "red must be unchanged");
    assert!((ink.to_rgb()[1] - 128.0 / 255.0).abs() < 1e-3, "green must be unchanged");
    assert!((ink.to_rgb()[2] - 1.0).abs() < 1e-3, "blue must be unchanged");
    assert!((solidity - 0.55).abs() < 1e-6, "solidity must update to 55%");
}

#[test]
fn spot_make_and_set_round_trip_in_standard_atn_form() {
    let action = Action {
        name: "Spot Round Trip".into(),
        set: Some("Test".into()),
        steps: vec![
            ActionStep { command: "channel.newSpot".into(), params: json!({"name": "Varnish", "color": "#112233", "solidity": 40}) },
            ActionStep { command: "channel.options".into(), params: json!({"solidity": 65}) },
            ActionStep { command: "channel.options".into(), params: json!({"name": "Gloss Varnish", "color": "#445566"}) },
        ],
        ..Default::default()
    };

    let (bytes, skipped) = export("Test", &[&action], &[], false).unwrap();
    assert!(skipped.is_empty());

    // Inspect raw ATN items to verify standard Photoshop events (Mk / setd) were written, not photocraftCommand.
    let raw = atn::parse(&bytes).unwrap();
    let items = &raw.actions[0].items;
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].event.id(), "Mk  ");
    assert_eq!(items[1].event.id(), "setd");
    assert_eq!(items[2].event.id(), "setd");

    let reloaded = import(&bytes).unwrap();
    assert!(reloaded.unsupported.is_empty());
    let steps = &reloaded.actions[0].steps;
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0].command, "channel.newSpot");
    assert_eq!(steps[0].params, json!({"name": "Varnish", "color": "#112233", "solidity": 40}));
    assert_eq!(steps[1].command, "channel.options");
    assert_eq!(steps[1].params, json!({"solidity": 65}));
    assert_eq!(steps[2].command, "channel.options");
    assert_eq!(steps[2].params, json!({"name": "Gloss Varnish", "color": "#445566"}));
}

#[test]
fn library_color_and_unmeasured_shapes_stay_kept_and_reported() {
    let make_book = desc("SCch").with("Nm  ", text("PANTONE 185 C")).with("Clr ", book_color()).with("Opct", D::Integer(100));
    let set_book = desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(desc("SCch").with("Clr ", book_color())));
    let make_no_name = desc("SCch").with("Clr ", rgb(255.0, 0.0, 0.0)).with("Opct", D::Integer(50));
    let make_no_color = desc("SCch").with("Nm  ", text("NoColor")).with("Opct", D::Integer(50));
    let set_unknown_key =
        desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(desc("SCch").with("Opct", D::Integer(55)).with("ClrI", enm("ClrI", "SptC"))));

    let bytes = action_file(vec![
        atn_item(*b"Mk  ", "Make", desc("null").with("Nw  ", D::Descriptor(make_book))),
        atn_item(*b"setd", "Set", set_book),
        atn_item(*b"Mk  ", "Make", desc("null").with("Nw  ", D::Descriptor(make_no_name))),
        atn_item(*b"Mk  ", "Make", desc("null").with("Nw  ", D::Descriptor(make_no_color))),
        atn_item(*b"setd", "Set", set_unknown_key),
    ]);

    let imported = import(&bytes).unwrap();
    assert_eq!(imported.unsupported.len(), 5, "every library-color or unmeasured step must be reported");
    for step in &imported.actions[0].steps {
        assert_eq!(step.command, PHOTOSHOP_STEP, "step must be kept as actions.photoshopStep, not played with a wrong color");
    }
}

#[test]
fn non_standard_params_stay_native_without_losing_them() {
    let _ = crate::session();
    let action = Action {
        name: "Native Fallbacks".into(),
        set: Some("Test".into()),
        steps: vec![
            ActionStep { command: "channel.newSpot".into(), params: json!({"name": "Flat Spot", "color": "#ff0000", "solidity": 50, "fromSelection": false}) },
            ActionStep { command: "channel.options".into(), params: json!({"channel": 0, "solidity": 55}) },
            ActionStep { command: "channel.options".into(), params: json!({"channel": "Alpha 1", "indicates": "spot", "solidity": 30}) },
        ],
        ..Default::default()
    };

    let (bytes, skipped) = export("Test", &[&action], &[], false).unwrap();
    assert!(skipped.is_empty());

    let raw = atn::parse(&bytes).unwrap();
    for item in &raw.actions[0].items {
        assert!(item.event.is("photocraftCommand"), "expected native PhotoCraft step, got {}", item.event.id());
    }

    let reloaded = import(&bytes).unwrap();
    assert!(reloaded.unsupported.is_empty());
    assert_eq!(reloaded.actions[0].steps, action.steps);
}

#[test]
fn legacy_photocraft_native_steps_still_load_and_play() {
    let mut s = test_session();
    let bytes = action_file(vec![
        native_item("channel.newSpot", &json!({"name": "Legacy Spot", "color": "#00ff88", "solidity": 60, "fromSelection": false})),
        native_item("channel.options", &json!({"channel": 0, "solidity": 25})),
    ]);

    let imported = import(&bytes).unwrap();
    assert!(imported.unsupported.is_empty());
    assert_eq!(imported.actions[0].steps.len(), 2);

    for step in &imported.actions[0].steps {
        s.execute(&step.command, step.params.clone()).unwrap();
    }
    let ch = &s.active().unwrap().doc.channels[0];
    assert_eq!(ch.name, "Legacy Spot");
    let (_, solidity) = ch.spot.expect("must be a spot channel");
    assert!((solidity - 0.25).abs() < 1e-6);
}
