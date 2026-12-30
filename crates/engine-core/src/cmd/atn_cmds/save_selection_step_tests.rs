//! #31822: Save Selection steps (`Dplc`, `setd`, `Add `, `Sbtr`, `Intr`) import as
//! `select.saveSelection` and export back.

use super::*;
use crate::actions_cmds::ActionStep;
use craft_psd::atn::{AtnAction, AtnEvent, AtnFile, AtnItem};
use craft_psd::descriptor::{Descriptor, Id, ReferenceItem, UnicodeString, Value as D};
use serde_json::{Value, json};

fn item(code: &str, label: &str, d: Descriptor) -> AtnItem {
    let [a, b, c, dd] = code.as_bytes() else { panic!("4-char code required: {code}") };
    AtnItem { event: AtnEvent::Code([*a, *b, *c, *dd]), dictionary: label.as_bytes().to_vec(), descriptor: Some(d), ..Default::default() }
}

fn import_items(items: Vec<AtnItem>) -> Imported {
    let file = AtnFile {
        name: UnicodeString::new_nul("Save Selection"),
        actions: vec![AtnAction { name: UnicodeString::new_nul("Step"), items, ..Default::default() }],
        ..Default::default()
    };
    import(&atn::write(&file).unwrap()).unwrap()
}

fn fsel_ref() -> D {
    D::Reference(vec![ReferenceItem::Property { class: class("Chnl"), key: Id::new("fsel") }])
}

fn channel_ref(name: &str) -> D {
    name_ref("Chnl", name)
}

fn mask_ref() -> D {
    D::Reference(vec![ReferenceItem::Enumerated { class: class("Chnl"), type_id: Id::new("Chnl"), value: Id::new("Msk ") }])
}

fn session_with_selection(x: u32, y: u32, width: u32, height: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
    s
}

#[test]
fn save_selection_steps_import_replay_and_update_alpha_channels() {
    let new_unnamed = desc("null").with("null", fsel_ref());
    let new_named = desc("null").with("null", fsel_ref()).with("Nm  ", text("Mask A"));
    let replace = desc("null").with("null", channel_ref("Mask A")).with("T   ", fsel_ref());
    let add = desc("null").with("null", fsel_ref()).with("T   ", channel_ref("Mask A"));
    let subtract = desc("null").with("null", fsel_ref()).with("From", channel_ref("Mask A"));
    let intersect = desc("null").with("null", fsel_ref()).with("With", channel_ref("Mask A"));

    let imported = import_items(vec![
        item("Dplc", "Duplicate", new_unnamed),
        item("Dplc", "Duplicate", new_named),
        item("setd", "Set", replace),
        item("Add ", "Add", add),
        item("Sbtr", "Subtract", subtract),
        item("Intr", "Intersect", intersect),
    ]);
    assert!(imported.unsupported.is_empty(), "{:?}", imported.unsupported);
    assert_eq!(
        imported.actions[0].steps,
        vec![
            ActionStep::new("select.saveSelection", json!({"channel": "new", "operation": "new"})),
            ActionStep::new("select.saveSelection", json!({"channel": "new", "operation": "new", "name": "Mask A"})),
            ActionStep::new("select.saveSelection", json!({"channel": "Mask A", "operation": "replace"})),
            ActionStep::new("select.saveSelection", json!({"channel": "Mask A", "operation": "add"})),
            ActionStep::new("select.saveSelection", json!({"channel": "Mask A", "operation": "subtract"})),
            ActionStep::new("select.saveSelection", json!({"channel": "Mask A", "operation": "intersect"})),
        ]
    );

    let steps = &imported.actions[0].steps;
    let mut s = session_with_selection(0, 0, 2, 2);
    // Step 0: new unnamed alpha channel ("Alpha 1").
    s.execute(&steps[0].command, steps[0].params.clone()).unwrap();
    // Step 1: new named alpha channel ("Mask A").
    s.execute(&steps[1].command, steps[1].params.clone()).unwrap();
    // Step 2: replace Mask A with (4..8, 0..2).
    s.execute("select.rect", json!({"x": 4, "y": 0, "width": 4, "height": 2})).unwrap();
    s.execute(&steps[2].command, steps[2].params.clone()).unwrap();
    // Step 3: add (0..2, 0..2) to Mask A.
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 2})).unwrap();
    s.execute(&steps[3].command, steps[3].params.clone()).unwrap();
    // Step 4: subtract (4..6, 0..2) from Mask A -> pixels at (0..2,0..2) and (6..8,0..2).
    s.execute("select.rect", json!({"x": 4, "y": 0, "width": 2, "height": 2})).unwrap();
    s.execute(&steps[4].command, steps[4].params.clone()).unwrap();
    // Step 5: intersect (0..8, 0..1) with Mask A -> only y=0 remains at x=0..2 and x=6..8.
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 1})).unwrap();
    s.execute(&steps[5].command, steps[5].params.clone()).unwrap();

    let doc = &s.active().unwrap().doc;
    let mask_a = doc.channels.iter().find(|c| c.name == "Mask A").expect("Mask A created");
    assert_eq!(doc.channels.len(), 2);
    assert!(mask_a.surface.read_region(doc.bounds())[0] > 0.99);
    assert!(mask_a.surface.read_region(doc.bounds())[6] > 0.99);
    assert!(mask_a.surface.read_region(doc.bounds())[4] < 0.01);
    assert!(mask_a.surface.read_region(doc.bounds())[8] < 0.01);
}

#[test]
fn save_selection_steps_export_and_reimport_unchanged() {
    let cases = [
        (json!({"channel": "new", "name": "", "operation": "new"}), "Dplc", json!({"channel": "new", "operation": "new"})),
        (json!({"channel": "new", "name": "Mask A", "operation": "new"}), "Dplc", json!({"channel": "new", "name": "Mask A", "operation": "new"})),
        (json!({"channel": "Mask A", "name": "", "operation": "replace"}), "setd", json!({"channel": "Mask A", "operation": "replace"})),
        (json!({"channel": "Mask A", "operation": "add"}), "Add ", json!({"channel": "Mask A", "operation": "add"})),
        (json!({"channel": "Mask A", "operation": "subtract"}), "Sbtr", json!({"channel": "Mask A", "operation": "subtract"})),
        (json!({"channel": "Mask A", "operation": "intersect"}), "Intr", json!({"channel": "Mask A", "operation": "intersect"})),
    ];
    for (params, expected_code, expected_reimported) in cases {
        let action = Action::new("Save", vec![ActionStep::new("select.saveSelection", params)]);
        let (bytes, skipped) = export("Set", &[&action], &[], false).unwrap();
        assert!(skipped.is_empty());
        let archive = atn::parse(&bytes).unwrap();
        let item = &archive.actions[0].items[0];
        assert!(item.event.is(expected_code), "expected {expected_code}, got {:?}", item.event);

        let reimported = import(&bytes).unwrap();
        assert!(reimported.unsupported.is_empty());
        assert_eq!(reimported.actions[0].steps, vec![ActionStep::new("select.saveSelection", expected_reimported)]);
    }
}

/// The event the first step of a saved action is stored as.
fn saved_event_is_photoshop(params: &Value) -> bool {
    // A session installs the command registry, which decides what a library event may hold.
    let _session = crate::session();
    let action = Action::new("Probe", vec![ActionStep::new("select.saveSelection", params.clone())]);
    let (bytes, skipped) = export("Set", &[&action], &[], false).unwrap_or_else(|e| panic!("{params}: {e}"));
    assert!(skipped.is_empty(), "{params}");
    let archive = atn::parse(&bytes).unwrap();
    let photoshop = ["Dplc", "setd", "Add ", "Sbtr", "Intr"].iter().any(|code| archive.actions[0].items[0].event.is(code));
    // Whichever way it is stored, it loads back as the recorded step.
    let imported = import(&bytes).unwrap();
    if !photoshop {
        assert!(imported.unsupported.is_empty(), "{params}");
        assert_eq!(imported.actions[0].steps, vec![ActionStep::new("select.saveSelection", params.clone())], "{params}");
    }
    photoshop
}

#[test]
fn unexportable_save_selection_destinations_are_reported_as_not_exportable() {
    let cases: [Value; 8] = [
        json!({"document": "new"}),
        json!({"document": 0, "channel": "new", "operation": "new"}),
        json!({"channel": 0, "operation": "replace"}),
        json!({"channel": {"alpha": 0}, "operation": "add"}),
        json!({"channel": "new", "operation": "replace"}),
        json!({"channel": "Alpha 1", "operation": "replace", "name": "Renamed"}),
        json!({"channel": "new", "operation": "new", "color": "#00ff00"}),
        json!({"channel": "new", "operation": "new", "indicates": "selected", "opacity": 50}),
    ];
    for params in cases {
        assert!(!saved_event_is_photoshop(&params), "{params}");
        // Leaving out the steps with no Photoshop equivalent is still reported, not silent.
        let action = Action::new("Probe", vec![ActionStep::new("select.saveSelection", params.clone())]);
        let (_, skipped) = export("Set", &[&action], &[], true).unwrap();
        assert_eq!(skipped, vec![Skipped { action: "Probe".into(), step: 0, id: "select.saveSelection".into() }], "{params}");
    }
}

#[test]
fn save_selection_literal_channel_names_that_collide_with_selectors_replay_on_that_channel() {
    let reserved = ["Mask", "Red", "new"];
    let mut s = session_with_selection(0, 0, 2, 2);
    for name in reserved {
        s.execute("select.saveSelection", json!({"channel": "new", "name": name})).unwrap();
    }
    let (ops, codes): (Vec<_>, Vec<_>) = [("replace", "setd"), ("add", "Add "), ("subtract", "Sbtr"), ("intersect", "Intr")].into_iter().unzip();
    for name in reserved {
        let selectors: Vec<Value> = ops.iter().map(|op| json!({"channel": {"name": name}, "operation": op})).collect();
        // Imports as the literal-name selector, and writes back as the same event.
        let descriptors = [
            desc("null").with("null", channel_ref(name)).with("T   ", fsel_ref()),
            desc("null").with("null", fsel_ref()).with("T   ", channel_ref(name)),
            desc("null").with("null", fsel_ref()).with("From", channel_ref(name)),
            desc("null").with("null", fsel_ref()).with("With", channel_ref(name)),
        ];
        let imported = import_items(codes.iter().zip(descriptors).map(|(code, d)| item(code, "Step", d)).collect());
        assert!(imported.unsupported.is_empty(), "{name}");
        let steps = &imported.actions[0].steps;
        assert_eq!(steps.iter().map(|s| s.params.clone()).collect::<Vec<_>>(), selectors, "{name}");
        let (bytes, skipped) = export("Set", &[&imported.actions[0]], &[], false).unwrap();
        assert!(skipped.is_empty());
        assert_eq!(import(&bytes).unwrap().actions[0].steps, *steps, "{name}");
        // And a replay updates that channel, none else, and makes none.
        let before = s.active().unwrap().doc.channels.len();
        s.execute("select.rect", json!({"x": 4, "y": 0, "width": 2, "height": 2})).unwrap();
        s.execute(&steps[0].command, steps[0].params.clone()).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.channels.len(), before, "{name}");
        let channel = |n: &str| doc.channels.iter().find(|c| c.name == n).unwrap().surface.read_region(doc.bounds());
        assert!(channel(name)[4] > 0.99, "{name} is replaced");
        assert!(reserved.iter().filter(|other| **other != name).all(|other| channel(other)[4] < 0.01), "{name}: no other channel changes");
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 2})).unwrap();
        s.execute(&steps[0].command, steps[0].params.clone()).unwrap();
    }
    // A plain string for a special name is not a channel the step can name.
    for name in ["Mask", "Red", "new"] {
        let params = json!({"channel": name, "operation": "replace"});
        assert!(!saved_event_is_photoshop(&params), "{params}");
    }
    // Neither is an empty name.
    assert!(import_items(vec![item("setd", "Set", desc("null").with("null", channel_ref("")).with("T   ", fsel_ref()))]).unsupported.len() == 1);
    assert!(!saved_event_is_photoshop(&json!({"channel": {"name": ""}, "operation": "replace"})));
}

#[test]
fn save_selection_descriptors_with_more_than_the_command_takes_stay_unsupported() {
    let extra_opacity = desc("null").with("null", fsel_ref()).with("Opct", D::Integer(30));
    let twice_named = desc("null").with("null", fsel_ref()).with("Nm  ", text("Alpha A")).with("Nm  ", text("Alpha B"));
    let twice_null = desc("null").with("null", fsel_ref()).with("null", fsel_ref());
    let second_destination = desc("null").with("null", fsel_ref()).with("T   ", channel_ref("Alpha A")).with("T   ", name_ref("Dcmn", "Other.psd"));
    let extra_setting = desc("null").with("null", channel_ref("Alpha A")).with("T   ", fsel_ref()).with("Clr ", enm("Clr ", "Rd  "));
    let replace_twice = desc("null").with("null", channel_ref("Alpha A")).with("T   ", fsel_ref()).with("T   ", fsel_ref());
    let subtract_extra = desc("null").with("null", fsel_ref()).with("From", channel_ref("Alpha A")).with("With", channel_ref("Alpha B"));
    let intersect_extra = desc("null").with("null", fsel_ref()).with("With", channel_ref("Alpha A")).with("Nm  ", text("Alpha B"));
    for (code, label, d) in [
        ("Dplc", "Duplicate", extra_opacity),
        ("Dplc", "Duplicate", twice_named),
        ("Dplc", "Duplicate", twice_null),
        ("Add ", "Add", second_destination),
        ("setd", "Set", extra_setting),
        ("setd", "Set", replace_twice),
        ("Sbtr", "Subtract", subtract_extra),
        ("Intr", "Intersect", intersect_extra),
    ] {
        let imported = import_items(vec![item(code, label, d.clone())]);
        assert_eq!(imported.unsupported.len(), 1, "{code}");
        assert_eq!(imported.actions[0].steps[0].command, PHOTOSHOP_STEP, "{code}");
        // The descriptor is written back whole.
        let (bytes, _) = export("Set", &[&imported.actions[0]], &[], false).unwrap();
        assert_eq!(atn::parse(&bytes).unwrap().actions[0].items[0].descriptor, Some(d), "{code}");
    }
}

#[test]
fn save_selection_new_channel_keeps_its_default_overlay_and_refuses_a_custom_one() {
    // What accepting the New Channel dialog unchanged records.
    let default = json!({"indicates": "masked", "color": "#ff0000", "opacity": 50});
    assert!(saved_event_is_photoshop(&default));
    assert!(saved_event_is_photoshop(&json!({"channel": "new", "name": "Mask A", "indicates": "maskedAreas", "color": [1, 0, 0], "opacity": 50.0})));
    assert!(saved_event_is_photoshop(&json!({"color": [1, 0, 0, 1]})));
    assert!(saved_event_is_photoshop(&json!({"color": [1, 0, 0, f32::MAX]})));
    // Preserve the overflowing component so replay still rejects the step after import.
    for alpha in [1e100, -1e100] {
        assert!(!saved_event_is_photoshop(&json!({"color": [1, 0, 0, alpha]})));
    }
    let action = Action::new("Save", vec![ActionStep::new("select.saveSelection", default)]);
    let (bytes, _) = export("Set", &[&action], &[], false).unwrap();
    assert_eq!(import(&bytes).unwrap().actions[0].steps, vec![ActionStep::new("select.saveSelection", json!({"channel": "new", "operation": "new"}))]);
    // Each setting changed on its own.
    for changed in [
        json!({"indicates": "selected"}),
        json!({"indicates": "other"}),
        json!({"color": "#ff0001"}),
        json!({"color": "#f00"}),
        json!({"color": [0, 0, 1]}),
        json!({"opacity": 51}),
        json!({"opacity": "50"}),
    ] {
        let mut params = json!({"indicates": "masked", "color": "#ff0000", "opacity": 50});
        params.as_object_mut().unwrap().extend(changed.as_object().unwrap().clone());
        assert!(!saved_event_is_photoshop(&params), "{params}");
    }
    // The settings of an existing channel are not given a default: they are not part of what that step does.
    assert!(!saved_event_is_photoshop(&json!({"channel": "Mask A", "operation": "add", "opacity": 50})));
}

#[test]
fn save_selection_rename_is_compared_after_the_name_limit() {
    let long = "n".repeat(256);
    let limit: String = long.chars().take(255).collect();
    // A 256-character channel name is cut to 255 by the rename, so it is one.
    assert!(!saved_event_is_photoshop(&json!({"channel": long, "operation": "replace", "name": long})));
    // A name the limit cuts to the channel's own name leaves it as it is.
    assert!(saved_event_is_photoshop(&json!({"channel": limit, "operation": "replace", "name": long})));
    assert!(saved_event_is_photoshop(&json!({"channel": limit, "operation": "replace", "name": limit})));
    assert!(!saved_event_is_photoshop(&json!({"channel": limit, "operation": "replace", "name": format!("{limit}x").replace("nx", "xn")})));
    // The command does so, too.
    let mut s = session_with_selection(0, 0, 2, 2);
    s.execute("select.saveSelection", json!({"channel": "new", "name": limit})).unwrap();
    s.execute("select.saveSelection", json!({"channel": limit, "operation": "replace", "name": long})).unwrap();
    assert_eq!(s.active().unwrap().doc.channels[0].name, limit);
}

#[test]
fn save_selection_names_that_do_not_read_back_the_same_stay_apart() {
    let units = |text: &str, tail: &[u16]| UnicodeString(text.encode_utf16().chain(tail.iter().copied()).collect());
    let bad_names = [units("Q", &[0, 0]), units("Q", &[0, u16::from(b'R'), 0]), UnicodeString(vec![0xD800, 0]), UnicodeString(vec![u16::from(b'Q'), 0xDC00])];
    for name in bad_names {
        let new = desc("null").with("null", fsel_ref()).with("Nm  ", D::Text(name.clone()));
        let by_name = || D::Reference(vec![ReferenceItem::Name { class: class("Chnl"), name: name.clone() }]);
        let replace = desc("null").with("null", by_name()).with("T   ", fsel_ref());
        let add = desc("null").with("null", fsel_ref()).with("T   ", by_name());
        for (code, label, d) in [("Dplc", "Duplicate", new), ("setd", "Set", replace), ("Add ", "Add", add)] {
            let imported = import_items(vec![item(code, label, d.clone())]);
            assert_eq!(imported.unsupported.len(), 1, "{code} {name:?}");
            let (bytes, _) = export("Set", &[&imported.actions[0]], &[], false).unwrap();
            assert_eq!(atn::parse(&bytes).unwrap().actions[0].items[0].descriptor, Some(d), "{code} {name:?}");
        }
    }
    // A name with a NUL is never written into a descriptor, but kept whole as a library event, apart from the one without.
    let _session = crate::session();
    let steps = vec![
        ActionStep::new("select.saveSelection", json!({"channel": "Q", "operation": "replace"})),
        ActionStep::new("select.saveSelection", json!({"channel": "Q\u{0}", "operation": "replace"})),
        ActionStep::new("select.saveSelection", json!({"channel": {"name": "Q\u{0}"}, "operation": "add"})),
        ActionStep::new("select.saveSelection", json!({"channel": "new", "operation": "new", "name": "Q\u{0}"})),
        ActionStep::new("select.saveSelection", json!({"channel": "new", "operation": "new", "name": "Q"})),
    ];
    let action = Action::new("Save", steps.clone());
    let (bytes, skipped) = export("Set", &[&action], &[], false).unwrap();
    assert!(skipped.is_empty());
    let imported = import(&bytes).unwrap();
    assert!(imported.unsupported.is_empty());
    assert_eq!(imported.actions[0].steps, steps);
    let codes = atn::parse(&bytes).unwrap().actions[0].items.iter().map(|i| i.event.is("setd") || i.event.is("Dplc")).collect::<Vec<_>>();
    assert_eq!(codes, [true, false, false, false, true], "{:?}", atn::parse(&bytes).unwrap().actions[0].items.iter().map(|i| i.event.id()).collect::<Vec<_>>());
}

#[test]
fn save_selection_mask_and_unsupported_descriptors_stay_unsupported() {
    let set_mask = desc("null").with("null", mask_ref()).with("T   ", fsel_ref());
    let dup_to_doc = desc("null").with("null", fsel_ref()).with("T   ", name_ref("Dcmn", "Other.psd"));
    let add_wrong_target = desc("null").with("null", channel_ref("Alpha 1")).with("T   ", fsel_ref());
    let doc_qualified_replace = desc("null")
        .with(
            "null",
            D::Reference(vec![
                ReferenceItem::Name { class: class("Chnl"), name: UnicodeString::new_nul("Alpha 1") },
                ReferenceItem::Name { class: class("Dcmn"), name: UnicodeString::new_nul("Other.psd") },
            ]),
        )
        .with("T   ", fsel_ref());

    for (code, label, d) in
        [("setd", "Set", set_mask), ("Dplc", "Duplicate", dup_to_doc), ("Add ", "Add", add_wrong_target), ("setd", "Set", doc_qualified_replace)]
    {
        let item = item(code, label, d);
        if let Some(ev) = event_for(&item.event) {
            assert!(matches!((ev.from)(item.descriptor.as_ref().unwrap()), Mapped::Unsupported { harmless: false }), "{code}");
        }
        let imp = import_items(vec![item]);
        assert_eq!(imp.unsupported.len(), 1, "{code}");
        assert_eq!(imp.actions[0].steps[0].command, PHOTOSHOP_STEP, "{code}");
    }
}

#[test]
fn existing_duplicate_and_selection_set_steps_still_import_and_export() {
    let layer_dup = desc("null").with("null", target_ref("Lyr ")).with("Nm  ", text("Copy"));
    let select_all = desc("null").with("null", fsel_ref()).with("T   ", enm("Ordn", "Al  "));
    let imp = import_items(vec![item("Dplc", "Duplicate", layer_dup), item("setd", "Set", select_all)]);
    assert!(imp.unsupported.is_empty());
    assert_eq!(imp.actions[0].steps, vec![ActionStep::new("layer.duplicate", json!({"name": "Copy"})), ActionStep::new("select.all", json!({})),]);
    let (out, skipped) = export("Set", &[&imp.actions[0]], &[], false).unwrap();
    assert!(skipped.is_empty());
    assert_eq!(import(&out).unwrap().actions[0].steps, imp.actions[0].steps);
}
