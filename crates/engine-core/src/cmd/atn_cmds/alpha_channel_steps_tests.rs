//! #31193: New Channel (`Mk  ` with `Nw  ` = `Chnl` object) and Channel Options (`setd` on the
//! target channel with `T   ` = `Chnl` object) import, play, and export in `.atn` files.

use super::*;
use crate::actions_cmds::ActionStep;
use craft_psd::atn::{AtnAction, AtnEvent, AtnFile, AtnItem};
use craft_psd::descriptor::{Descriptor, Id, ReferenceItem, UnicodeString, Value as D};
use photocraft_color::Color;
use photocraft_doc::ColorIndicates;
use serde_json::{Value, json};

fn code_item(code: &str, label: &str, d: Descriptor) -> AtnItem {
    let [a, b, c, dd] = code.as_bytes() else { panic!("4-char code required: {code}") };
    AtnItem { event: AtnEvent::Code([*a, *b, *c, *dd]), dictionary: label.as_bytes().to_vec(), descriptor: Some(d), ..Default::default() }
}

fn name_item(name: &str, label: &str, d: Descriptor) -> AtnItem {
    AtnItem { event: AtnEvent::name(name), dictionary: label.as_bytes().to_vec(), descriptor: Some(d), ..Default::default() }
}

fn import_items(items: Vec<AtnItem>) -> Imported {
    let file = AtnFile {
        name: UnicodeString::new_nul("Alpha Channels"),
        actions: vec![AtnAction { name: UnicodeString::new_nul("Steps"), items, ..Default::default() }],
        ..Default::default()
    };
    import(&atn::write(&file).unwrap()).unwrap()
}

fn export_steps(steps: Vec<ActionStep>, skip_unsupported: bool) -> (AtnFile, Vec<Skipped>) {
    let action = Action { name: "Steps".into(), set: Some("Alpha Channels".into()), steps, ..Default::default() };
    let (bytes, skipped) = export("Alpha Channels", &[&action], &[], skip_unsupported).unwrap();
    (atn::parse(&bytes).unwrap(), skipped)
}

fn new_channel_desc(name: Option<&str>, indicates: &str, hex: &str, opacity: D) -> Descriptor {
    let mut ch = desc("Chnl");
    if let Some(n) = name {
        ch = ch.with("Nm  ", text(n));
    }
    ch = ch.with("ClrI", enm("MskI", indicates)).with("Clr ", D::Descriptor(color_desc(hex).unwrap())).with("Opct", opacity);
    desc("null").with("Nw  ", D::Descriptor(ch))
}

fn channel_options_desc(ch: Descriptor) -> Descriptor {
    desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(ch))
}

#[test]
fn make_channel_imports_and_plays_with_and_without_name() {
    let named = new_channel_desc(Some("Sky Mask"), "SlcA", "#0080ff", D::Integer(75));
    let unnamed = new_channel_desc(None, "MskA", "#ff0000", pct(40.0));
    let imported = import_items(vec![code_item("Mk  ", "Make", named), name_item("make", "Make", unnamed)]);
    assert!(imported.unsupported.is_empty(), "{:?}", imported.unsupported);
    assert_eq!(
        imported.actions[0].steps,
        vec![
            ActionStep::new("channel.new", json!({"name": "Sky Mask", "indicates": "selected", "color": "#0080ff", "opacity": 75})),
            ActionStep::new("channel.new", json!({"indicates": "masked", "color": "#ff0000", "opacity": 40})),
        ]
    );

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    for step in &imported.actions[0].steps {
        s.execute(&step.command, step.params.clone()).unwrap();
    }

    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.channels.len(), 2);
    assert_eq!(doc.channels[0].name, "Sky Mask");
    assert_eq!(doc.channels[0].indicates, ColorIndicates::SelectedAreas);
    assert_eq!(doc.channels[0].color, Color::rgb(0.0, 128.0 / 255.0, 1.0));
    assert!((doc.channels[0].opacity - 0.75).abs() < 1e-6);
    // Selected Areas unfilled channel starts white (nothing selected).
    assert!(doc.channels[0].surface.read_region(doc.bounds()).iter().all(|&v| v > 0.99));

    assert_eq!(doc.channels[1].name, "Alpha 1");
    assert_eq!(doc.channels[1].indicates, ColorIndicates::MaskedAreas);
    assert_eq!(doc.channels[1].color, Color::rgb(1.0, 0.0, 0.0));
    assert!((doc.channels[1].opacity - 0.40).abs() < 1e-6);
    // Masked Areas unfilled channel starts black (nothing selected).
    assert!(doc.channels[1].surface.read_region(doc.bounds()).iter().all(|&v| v < 0.01));
}

#[test]
fn set_current_channel_options_changes_only_present_keys_and_inverts_on_indicates() {
    let make_step = code_item("Mk  ", "Make", new_channel_desc(Some("Initial"), "MskA", "#00ff00", D::Integer(60)));
    let flip_indicates = code_item("setd", "Set", channel_options_desc(desc("Chnl").with("ClrI", enm("MskI", "SlcA"))));
    let rename_only = name_item("set", "Set", channel_options_desc(desc("Chnl").with("Nm  ", text("Renamed"))));
    let recolor_and_opacity =
        code_item("setd", "Set", channel_options_desc(desc("Chnl").with("Clr ", D::Descriptor(color_desc("#112233").unwrap())).with("Opct", D::Integer(25))));

    let imported = import_items(vec![make_step, flip_indicates, rename_only, recolor_and_opacity]);
    assert!(imported.unsupported.is_empty(), "{:?}", imported.unsupported);
    assert_eq!(
        imported.actions[0].steps,
        vec![
            ActionStep::new("channel.new", json!({"name": "Initial", "indicates": "masked", "color": "#00ff00", "opacity": 60})),
            ActionStep::new("channel.options", json!({"indicates": "selected"})),
            ActionStep::new("channel.options", json!({"name": "Renamed"})),
            ActionStep::new("channel.options", json!({"color": "#112233", "opacity": 25})),
        ]
    );

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    let steps = &imported.actions[0].steps;

    // Step 0: create "Initial" (Masked Areas -> black pixels, targets Alpha(0)).
    s.execute(&steps[0].command, steps[0].params.clone()).unwrap();
    assert!(s.active().unwrap().doc.channels[0].surface.read_region(s.active().unwrap().doc.bounds()).iter().all(|&v| v < 0.01));

    // Step 1: flip indicates -> pixels invert to white, name/color/opacity stay unchanged.
    s.execute(&steps[1].command, steps[1].params.clone()).unwrap();
    {
        let doc = &s.active().unwrap().doc;
        let ch = &doc.channels[0];
        assert_eq!(ch.name, "Initial");
        assert_eq!(ch.indicates, ColorIndicates::SelectedAreas);
        assert_eq!(ch.color, Color::rgb(0.0, 1.0, 0.0));
        assert!((ch.opacity - 0.60).abs() < 1e-6);
        assert!(ch.surface.read_region(doc.bounds()).iter().all(|&v| v > 0.99));
    }

    // Step 2: rename only -> indicates/color/opacity/pixels unchanged.
    s.execute(&steps[2].command, steps[2].params.clone()).unwrap();
    assert_eq!(s.active().unwrap().doc.channels[0].name, "Renamed");
    assert_eq!(s.active().unwrap().doc.channels[0].indicates, ColorIndicates::SelectedAreas);

    // Step 3: color + opacity -> name/indicates unchanged.
    s.execute(&steps[3].command, steps[3].params.clone()).unwrap();
    let ch = &s.active().unwrap().doc.channels[0];
    assert_eq!(ch.name, "Renamed");
    assert_eq!(ch.indicates, ColorIndicates::SelectedAreas);
    assert_eq!(ch.color, Color::rgb(0x11 as f32 / 255.0, 0x22 as f32 / 255.0, 0x33 as f32 / 255.0));
    assert!((ch.opacity - 0.25).abs() < 1e-6);
}

#[test]
fn new_channel_and_options_round_trip_through_standard_atn_form() {
    let steps = vec![
        ActionStep::new("channel.new", json!({"name": "Key", "indicates": "selected", "color": "#336699", "opacity": 80})),
        ActionStep::new("channel.new", json!({"indicates": "masked", "color": "#ff0000", "opacity": 50})),
        ActionStep::new("channel.options", json!({"indicates": "masked"})),
        ActionStep::new("channel.options", json!({"name": "Key 2", "color": "#abcdef", "opacity": 35})),
        ActionStep::new("channel.new", json!({"name": "K\0ey", "indicates": "masked", "color": "#ff0000", "opacity": 50})),
        ActionStep::new("channel.options", json!({"name": "K\0ey"})),
    ];
    let (file, skipped) = export_steps(steps.clone(), false);
    assert!(skipped.is_empty());
    let items = &file.actions[0].items;
    assert_eq!(items.len(), 6);
    assert_eq!(items[0].event, AtnEvent::Code(*b"Mk  "));
    assert_eq!(items[1].event, AtnEvent::Code(*b"Mk  "));
    assert_eq!(items[2].event, AtnEvent::Code(*b"setd"));
    assert_eq!(items[3].event, AtnEvent::Code(*b"setd"));
    assert_eq!(items[4].event, AtnEvent::Code(*b"Mk  "));
    assert_eq!(items[5].event, AtnEvent::Code(*b"setd"));

    // Verify wire details: Opct is Integer, unnamed channel omits Nm  , setd holds only changed keys.
    let nw0 = get_obj(items[0].descriptor.as_ref().unwrap(), "Nw  ").unwrap();
    assert_eq!(nw0.get("Opct"), Some(&D::Integer(80)));
    let nw1 = get_obj(items[1].descriptor.as_ref().unwrap(), "Nw  ").unwrap();
    assert!(nw1.get("Nm  ").is_none());
    let to2 = get_obj(items[2].descriptor.as_ref().unwrap(), "T   ").unwrap();
    assert_eq!(to2.items.len(), 1);
    assert!(to2.get("ClrI").is_some());

    let reimported = import(&atn::write(&file).unwrap()).unwrap();
    assert!(reimported.unsupported.is_empty(), "{:?}", reimported.unsupported);
    assert_eq!(reimported.actions[0].steps, steps);
}

#[test]
fn unrepresentable_params_stay_native_library_events_and_round_trip() {
    let _s = crate::session();
    let cases = vec![
        ActionStep::new("channel.new", json!({"fill": "white", "name": "White"})),
        ActionStep::new("channel.new", json!({"fill": "selection"})),
        ActionStep::new("channel.options", json!({"channel": 0, "indicates": "selected"})),
        ActionStep::new("channel.options", json!({"channel": "Alpha 1", "opacity": 30})),
        ActionStep::new("channel.options", json!({"channel": "quickMask", "color": "#0000ff"})),
        ActionStep::new("channel.options", json!({"channel": "mask", "opacity": 40})),
        ActionStep::new("channel.options", json!({"indicates": "spot", "solidity": 50})),
        ActionStep::new("channel.options", json!({"opacity": 33.5})),
        // A null `color` plays as red and a name is trimmed, which the standard form cannot record.
        ActionStep::new("channel.options", json!({"color": null, "opacity": 30})),
        ActionStep::new("channel.options", json!({"name": " Key "})),
        ActionStep::new("channel.options", json!({"name": "   "})),
        // Trailing NULs are stripped on ATN import, so both commands keep them in native form.
        ActionStep::new("channel.new", json!({"name": "Key\0"})),
        ActionStep::new("channel.options", json!({"name": "Key\0"})),
    ];

    let (file, skipped) = export_steps(cases.clone(), false);
    assert!(skipped.is_empty());
    assert_eq!(file.actions[0].items.len(), cases.len());
    for item in &file.actions[0].items {
        assert_eq!(item.event, AtnEvent::name("photocraftCommand"));
    }

    let reimported = import(&atn::write(&file).unwrap()).unwrap();
    assert!(reimported.unsupported.is_empty(), "{:?}", reimported.unsupported);
    assert_eq!(reimported.actions[0].steps, cases);

    // With skipUnsupported: true, each unexportable step is reported as skipped.
    let (file_skipped, skipped_list) = export_steps(cases.clone(), true);
    assert!(file_skipped.actions[0].items.is_empty());
    assert_eq!(skipped_list.len(), cases.len());
}

#[test]
fn layer_mask_and_calculations_make_steps_still_import_and_play() {
    let reveal_all = desc("null")
        .with("Nw  ", D::Class(class("Chnl")))
        .with("At  ", D::Reference(vec![ReferenceItem::Enumerated { class: class("Chnl"), type_id: code("Chnl"), value: code("Msk ") }]))
        .with("Usng", enm("UsrM", "RvlA"));
    let calc_using = desc("Clcl")
        .with("T   ", D::Reference(vec![ReferenceItem::Enumerated { class: class("Chnl"), type_id: code("Chnl"), value: code("Rd  ") }]))
        .with("Clcl", enm("Clcn", "Mltp"))
        .with("Src2", D::Reference(vec![ReferenceItem::Enumerated { class: class("Chnl"), type_id: code("Chnl"), value: code("Grn ") }]));
    let calculations = desc("null").with("Nw  ", D::Class(class("Chnl"))).with("Usng", D::Descriptor(calc_using));

    let imported = import_items(vec![code_item("Mk  ", "Make", reveal_all), code_item("Mk  ", "Make", calculations)]);
    assert!(imported.unsupported.is_empty(), "{:?}", imported.unsupported);
    assert_eq!(imported.actions[0].steps[0].command, "layer.layerMask.revealAll");
    assert_eq!(imported.actions[0].steps[1].command, "image.calculations");

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    for step in &imported.actions[0].steps {
        s.execute(&step.command, step.params.clone()).unwrap();
    }
    assert_eq!(s.active().unwrap().doc.channels.len(), 1);
}

#[test]
fn unknown_keys_and_unsupported_values_stay_kept_steps() {
    let make_unknown_inner = desc("null").with("Nw  ", D::Descriptor(desc("Chnl").with("ClrI", enm("MskI", "MskA")).with("SptC", D::Boolean(true))));
    let make_unknown_outer = new_channel_desc(Some("X"), "MskA", "#ff0000", D::Integer(50)).with("Usng", enm("UsrM", "RvlA"));
    let set_spot_key = channel_options_desc(desc("Chnl").with("ClrI", enm("MskI", "SptC")));
    let set_unknown_key = channel_options_desc(desc("Chnl").with("Nm  ", text("Spot")).with("spotChannel", D::Boolean(true)));
    let set_empty = channel_options_desc(desc("Chnl"));
    let set_bad_opacity = channel_options_desc(desc("Chnl").with("Opct", D::Integer(150)));
    // `channel.options` trims names, so these would play as another name or none.
    let set_padded_name = channel_options_desc(desc("Chnl").with("Nm  ", text(" Key ")));
    let set_blank_name = channel_options_desc(desc("Chnl").with("Nm  ", text("   ")));
    let rgb = |r: f64, g: f64, b: f64| desc("RGBC").with("Rd  ", D::Double(r)).with("Grn ", D::Double(g)).with("Bl  ", D::Double(b));
    let set_clamped_color = channel_options_desc(desc("Chnl").with("Clr ", D::Descriptor(rgb(300.0, 0.0, 0.0))));
    let set_fractional_color = channel_options_desc(desc("Chnl").with("Clr ", D::Descriptor(rgb(12.5, 0.0, 0.0))));
    let set_other_class_color = channel_options_desc(desc("Chnl").with("Clr ", D::Descriptor(desc("Grsc").with("Gry ", D::Double(50.0)))));
    let set_extra_color_key = channel_options_desc(desc("Chnl").with("Clr ", D::Descriptor(rgb(1.0, 2.0, 3.0).with("Xtra", D::Double(0.0)))));
    let set_qualified_ref = desc("null")
        .with(
            "null",
            D::Reference(vec![
                ReferenceItem::Enumerated { class: class("Chnl"), type_id: Id::new("Ordn"), value: Id::new("Trgt") },
                ReferenceItem::Name { class: class("Dcmn"), name: UnicodeString::new_nul("Other") },
            ]),
        )
        .with("T   ", D::Descriptor(desc("Chnl").with("ClrI", enm("MskI", "MskA"))));

    let cases = vec![
        code_item("Mk  ", "Make", make_unknown_inner),
        code_item("Mk  ", "Make", make_unknown_outer),
        code_item("setd", "Set", set_spot_key),
        code_item("setd", "Set", set_unknown_key),
        code_item("setd", "Set", set_empty),
        code_item("setd", "Set", set_bad_opacity),
        code_item("setd", "Set", set_qualified_ref),
        code_item("setd", "Set", set_padded_name),
        code_item("setd", "Set", set_blank_name),
        code_item("setd", "Set", set_clamped_color),
        code_item("setd", "Set", set_fractional_color),
        code_item("setd", "Set", set_other_class_color),
        code_item("setd", "Set", set_extra_color_key),
    ];

    let imported = import_items(cases.clone());
    assert_eq!(imported.unsupported.len(), cases.len());
    for step in &imported.actions[0].steps {
        assert_eq!(step.command, PHOTOSHOP_STEP);
    }
}

#[test]
fn legacy_native_photocraft_command_steps_still_load_and_play() {
    let mut s = crate::session();
    let native = |cmd: &str, params: Value| {
        let d = desc("null").with("command", text(cmd)).with("params", text(&serde_json::to_string(&params).unwrap()));
        AtnItem { event: AtnEvent::name("photocraftCommand"), dictionary: cmd.as_bytes().to_vec(), descriptor: Some(d), ..Default::default() }
    };
    let imported = import_items(vec![
        native("channel.new", json!({"name": "Legacy", "indicates": "masked", "color": "#0000ff", "opacity": 45})),
        native("channel.options", json!({"channel": 0, "indicates": "selected", "opacity": 80})),
    ]);
    assert!(imported.unsupported.is_empty(), "{:?}", imported.unsupported);
    assert_eq!(imported.actions[0].steps[0].command, "channel.new");
    assert_eq!(imported.actions[0].steps[1].command, "channel.options");

    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    for step in &imported.actions[0].steps {
        s.execute(&step.command, step.params.clone()).unwrap();
    }
    let ch = &s.active().unwrap().doc.channels[0];
    assert_eq!(ch.name, "Legacy");
    assert_eq!(ch.indicates, ColorIndicates::SelectedAreas);
    assert!((ch.opacity - 0.80).abs() < 1e-6);
}
