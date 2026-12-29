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
        let action = Action::new("Probe", vec![ActionStep::new("select.saveSelection", params.clone())]);
        let err = export("Set", &[&action], &[], false).unwrap_err();
        assert!(err.contains("`select.saveSelection`"), "{params}: {err}");
        let (_, skipped) = export("Set", &[&action], &[], true).unwrap();
        assert_eq!(skipped, vec![Skipped { action: "Probe".into(), step: 0, id: "select.saveSelection".into() }], "{params}");
    }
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
