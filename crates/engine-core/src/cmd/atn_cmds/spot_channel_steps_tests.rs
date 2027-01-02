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
    assert_eq!(imported.actions[0].steps[1].params, json!({"solidity": 55, "spotOnly": true}));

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
            ActionStep { command: "channel.options".into(), params: json!({"solidity": 65, "spotOnly": true}) },
            ActionStep { command: "channel.options".into(), params: json!({"name": "Gloss Varnish", "color": "#445566", "spotOnly": true}) },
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
    assert_eq!(steps[1].params, json!({"solidity": 65, "spotOnly": true}));
    assert_eq!(steps[2].command, "channel.options");
    assert_eq!(steps[2].params, json!({"name": "Gloss Varnish", "color": "#445566", "spotOnly": true}));
}

#[test]
fn fractional_rgb_round_trips_without_rounding_loss() {
    let make_spot = desc("SCch").with("Nm  ", text("Half Red")).with("Clr ", rgb(127.5, 0.0, 255.0)).with("Opct", D::Integer(80));
    let set_spot = desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(desc("SCch").with("Clr ", rgb(63.75, 191.25, 0.0))));
    let bytes = action_file(vec![atn_item(*b"Mk  ", "Make", desc("null").with("Nw  ", D::Descriptor(make_spot))), atn_item(*b"setd", "Set", set_spot)]);

    let imported = import(&bytes).unwrap();
    assert!(imported.unsupported.is_empty());
    let (saved, skipped) = export("Spot Steps", &[&imported.actions[0]], &[], false).unwrap();
    assert!(skipped.is_empty());

    let raw = atn::parse(&saved).unwrap();
    assert_eq!(raw.actions[0].items[0].event.id(), "Mk  ");
    assert_eq!(raw.actions[0].items[1].event.id(), "setd");

    let reloaded = import(&saved).unwrap();
    assert!(reloaded.unsupported.is_empty());
    let make_rgb = reloaded.actions[0].steps[0].params["color"].as_array().expect("fractional make color stays array");
    assert!((make_rgb[0].as_f64().unwrap() - 127.5 / 255.0).abs() < 1e-6);
    assert!((make_rgb[1].as_f64().unwrap() - 0.0).abs() < 1e-6);
    assert!((make_rgb[2].as_f64().unwrap() - 1.0).abs() < 1e-6);

    let set_rgb = reloaded.actions[0].steps[1].params["color"].as_array().expect("fractional set color stays array");
    assert!((set_rgb[0].as_f64().unwrap() - 63.75 / 255.0).abs() < 1e-6);
    assert!((set_rgb[1].as_f64().unwrap() - 191.25 / 255.0).abs() < 1e-6);
    assert!((set_rgb[2].as_f64().unwrap() - 0.0).abs() < 1e-6);

    // Confirm both reloaded fractional-RGB steps play and store the normalized colors.
    let mut s = test_session();
    let make_step = &reloaded.actions[0].steps[0];
    s.execute(&make_step.command, make_step.params.clone()).unwrap();
    let (ink, _) = s.active().unwrap().doc.channels[0].spot.expect("must be a spot channel");
    assert!((ink.to_rgb()[0] - (127.5 / 255.0) as f32).abs() < 1e-5);
    assert!((ink.to_rgb()[1] - 0.0).abs() < 1e-5);
    assert!((ink.to_rgb()[2] - 1.0).abs() < 1e-5);

    let set_step = &reloaded.actions[0].steps[1];
    s.execute(&set_step.command, set_step.params.clone()).unwrap();
    let (ink, _) = s.active().unwrap().doc.channels[0].spot.expect("must remain a spot channel");
    assert!((ink.to_rgb()[0] - (63.75 / 255.0) as f32).abs() < 1e-5);
    assert!((ink.to_rgb()[1] - (191.25 / 255.0) as f32).abs() < 1e-5);
    assert!((ink.to_rgb()[2] - 0.0).abs() < 1e-5);
}

#[test]
fn imported_spot_set_fails_when_plain_alpha_is_targeted() {
    let set_spot = desc("null")
        .with("null", target_ref("Chnl"))
        .with("T   ", D::Descriptor(desc("SCch").with("Nm  ", text("Should Not Apply")).with("Clr ", rgb(0.0, 255.0, 0.0)).with("Opct", D::Integer(40))));
    let bytes = action_file(vec![atn_item(*b"setd", "Set", set_spot)]);
    let imported = import(&bytes).unwrap();
    assert!(imported.unsupported.is_empty());

    let mut s = test_session();
    s.execute("channel.new", json!({"name": "Alpha 1", "color": "#0000ff"})).unwrap();
    let step = &imported.actions[0].steps[0];
    let err = s.execute(&step.command, step.params.clone()).expect_err("imported spot options must fail on plain alpha");
    assert!(err.to_string().contains("not a spot channel"), "unexpected error: {err}");

    let ch = &s.active().unwrap().doc.channels[0];
    assert_eq!(ch.name, "Alpha 1", "plain alpha name must be unchanged");
    assert!(ch.spot.is_none(), "plain alpha must not become a spot channel");
    assert!((ch.color.to_rgb()[2] - 1.0).abs() < 1e-3, "plain alpha color must be unchanged");

    // Native channel.options without spotOnly that names its channel still edits the plain alpha,
    // and stays native across save + reload (the standard form has no key for `channel`).
    let native_action = Action {
        name: "Alpha Rename".into(),
        set: Some("Test".into()),
        steps: vec![ActionStep { command: "channel.options".into(), params: json!({"channel": 0, "name": "Alpha Renamed"}) }],
        ..Default::default()
    };
    let (saved_native, skipped) = export("Test", &[&native_action], &[], false).unwrap();
    assert!(skipped.is_empty());
    let raw_native = atn::parse(&saved_native).unwrap();
    assert!(raw_native.actions[0].items[0].event.is("photocraftCommand"));
    let reloaded_native = import(&saved_native).unwrap();
    let step = &reloaded_native.actions[0].steps[0];
    s.execute(&step.command, step.params.clone()).unwrap();
    assert_eq!(s.active().unwrap().doc.channels[0].name, "Alpha Renamed");
}

#[test]
fn spot_set_with_padded_name_stays_unsupported_instead_of_trimming() {
    let set_padded = desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(desc("SCch").with("Nm  ", text(" Ink "))));
    let bytes = action_file(vec![atn_item(*b"setd", "Set", set_padded)]);

    let imported = import(&bytes).unwrap();
    assert_eq!(imported.unsupported.len(), 1);
    assert_eq!(imported.actions[0].steps[0].command, PHOTOSHOP_STEP);
}

#[test]
fn explicit_null_color_in_spot_options_stays_native_and_preserves_red_reset() {
    let _ = crate::session();
    let action = Action {
        name: "Null Color Reset".into(),
        set: Some("Test".into()),
        steps: vec![ActionStep { command: "channel.options".into(), params: json!({"color": null, "solidity": 55}) }],
        ..Default::default()
    };

    let (bytes, skipped) = export("Test", &[&action], &[], false).unwrap();
    assert!(skipped.is_empty());

    let raw = atn::parse(&bytes).unwrap();
    assert!(raw.actions[0].items[0].event.is("photocraftCommand"), "explicit null color must stay native");

    let reloaded = import(&bytes).unwrap();
    assert!(reloaded.unsupported.is_empty());
    assert_eq!(reloaded.actions[0].steps, action.steps);

    let mut s = test_session();
    s.execute("channel.newSpot", json!({"name": "Blue Ink", "color": "#0000ff", "solidity": 90})).unwrap();
    let step = &reloaded.actions[0].steps[0];
    s.execute(&step.command, step.params.clone()).unwrap();
    let (ink, solidity) = s.active().unwrap().doc.channels[0].spot.expect("must remain a spot channel");
    assert!((ink.to_rgb()[0] - 1.0).abs() < 1e-3, "explicit null color must still reset ink to default red");
    assert!((ink.to_rgb()[2] - 0.0).abs() < 1e-3);
    assert!((solidity - 0.55).abs() < 1e-6);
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
    assert_eq!(imported.actions[0].steps.len(), 5, "every unsupported step must be retained");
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

#[test]
fn fractional_solidity_round_trips_in_standard_atn_form() {
    let make_spot = desc("SCch").with("Nm  ", text("Half Ink")).with("Clr ", rgb(255.0, 0.0, 0.0)).with("Opct", pct(55.5));
    let set_spot = desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(desc("SCch").with("Opct", pct(37.25))));
    let bytes = action_file(vec![atn_item(*b"Mk  ", "Make", desc("null").with("Nw  ", D::Descriptor(make_spot))), atn_item(*b"setd", "Set", set_spot)]);

    let imported = import(&bytes).unwrap();
    assert!(imported.unsupported.is_empty());
    assert_eq!(imported.actions[0].steps[0].command, "channel.newSpot");
    assert_eq!(imported.actions[0].steps[0].params["solidity"], json!(55.5));
    assert_eq!(imported.actions[0].steps[1].command, "channel.options");
    assert_eq!(imported.actions[0].steps[1].params["solidity"], json!(37.25));

    let (saved, skipped) = export("Spot Steps", &[&imported.actions[0]], &[], false).unwrap();
    assert!(skipped.is_empty());

    let raw = atn::parse(&saved).unwrap();
    assert_eq!(raw.actions[0].items[0].event.id(), "Mk  ");
    assert_eq!(raw.actions[0].items[1].event.id(), "setd");

    let reloaded = import(&saved).unwrap();
    assert!(reloaded.unsupported.is_empty());
    assert_eq!(reloaded.actions[0].steps[0].command, "channel.newSpot");
    assert_eq!(reloaded.actions[0].steps[0].params["solidity"], json!(55.5));
    assert_eq!(reloaded.actions[0].steps[1].command, "channel.options");
    assert_eq!(reloaded.actions[0].steps[1].params["solidity"], json!(37.25));

    let mut s = test_session();
    let make_step = &reloaded.actions[0].steps[0];
    s.execute(&make_step.command, make_step.params.clone()).unwrap();
    let (_, solidity) = s.active().unwrap().doc.channels[0].spot.expect("must be a spot channel");
    assert!((solidity - 0.555).abs() < 1e-5);

    let set_step = &reloaded.actions[0].steps[1];
    s.execute(&set_step.command, set_step.params.clone()).unwrap();
    let (_, solidity) = s.active().unwrap().doc.channels[0].spot.expect("must remain a spot channel");
    assert!((solidity - 0.3725).abs() < 1e-5);
}

#[test]
fn non_lossless_spot_names_stay_kept_and_reported() {
    let unpaired = UnicodeString(vec![0x0049, 0xd800, 0x006b, 0]);
    let double_nul = UnicodeString(vec![0x0049, 0x006e, 0x006b, 0, 0]);

    let make_unpaired = desc("SCch").with("Nm  ", D::Text(unpaired.clone())).with("Clr ", rgb(255.0, 0.0, 0.0)).with("Opct", D::Integer(50));
    let set_unpaired = desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(desc("SCch").with("Nm  ", D::Text(unpaired))));
    let make_double_nul = desc("SCch").with("Nm  ", D::Text(double_nul.clone())).with("Clr ", rgb(255.0, 0.0, 0.0)).with("Opct", D::Integer(50));
    let set_double_nul = desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(desc("SCch").with("Nm  ", D::Text(double_nul))));

    let bytes = action_file(vec![
        atn_item(*b"Mk  ", "Make", desc("null").with("Nw  ", D::Descriptor(make_unpaired))),
        atn_item(*b"setd", "Set", set_unpaired),
        atn_item(*b"Mk  ", "Make", desc("null").with("Nw  ", D::Descriptor(make_double_nul))),
        atn_item(*b"setd", "Set", set_double_nul),
    ]);

    let imported = import(&bytes).unwrap();
    assert_eq!(imported.unsupported.len(), 4, "every non-lossless spot name must be reported");
    assert_eq!(imported.actions[0].steps.len(), 4, "every non-lossless spot step must be retained");
    for step in &imported.actions[0].steps {
        assert_eq!(step.command, PHOTOSHOP_STEP, "step must stay actions.photoshopStep rather than corrupting the name");
    }
}

#[test]
fn imported_spot_set_plays_on_the_lone_ink_of_a_multichannel_document() {
    let set_spot = desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(desc("SCch").with("Opct", D::Integer(45))));
    let bytes = action_file(vec![atn_item(*b"setd", "Set", set_spot)]);
    let imported = import(&bytes).unwrap();
    assert!(imported.unsupported.is_empty());
    let step = &imported.actions[0].steps[0];

    let mut s = test_session();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.channels.len(), 1, "one ink");
    s.execute(&step.command, step.params.clone()).unwrap();
    let (_, solidity) = s.active().unwrap().doc.channels[0].spot.expect("the ink is a spot channel");
    assert!((solidity - 0.45).abs() < 1e-6, "solidity must update to 45%");
}

#[test]
fn imported_spot_set_without_targeted_alpha_or_spot_reports_clear_error() {
    let set_spot = desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(desc("SCch").with("Opct", D::Integer(45))));
    let bytes = action_file(vec![atn_item(*b"setd", "Set", set_spot)]);
    let imported = import(&bytes).unwrap();
    assert!(imported.unsupported.is_empty());
    let step = &imported.actions[0].steps[0];

    let mut s = test_session();
    // Composite channel is targeted by default (no alpha or spot channel targeted).
    let err = s.execute(&step.command, step.params.clone()).expect_err("spot options must fail when composite is targeted");
    assert!(err.to_string().contains("no single alpha or spot channel is targeted; target one or pass `channel`"), "unexpected error: {err}");
}
