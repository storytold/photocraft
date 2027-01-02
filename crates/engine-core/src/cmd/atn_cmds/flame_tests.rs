//! #30317: a Flame step (`decoRenderFlame`) imports as `filter.render.flame` and saves back.
//! Descriptors and parameter texts are written by hand from the measured values in the issue.

use super::*;
use crate::actions_cmds::ActionStep;

const PATH: &str = "C:\\Program Files\\Reference\\Presets\\Deco\\Flame.jsx";

/// The measured default text, key by key, in the recorded order.
const DEFAULTS: [(&str, &str); 19] = [
    ("mFlameType", "2"),
    ("lines", "10"),
    ("quality", "2"),
    ("randShape", "false"),
    ("arrange", "1"),
    ("fLength1", "100"),
    ("width", "70"),
    ("interval", "30"),
    ("adjustInterval", "true"),
    ("angle", "0"),
    ("shape", "0"),
    ("turbulent", "15"),
    ("customFlameColor", "false"),
    ("jag", "0"),
    ("opacity", "25"),
    ("alignment", "30"),
    ("style", "0"),
    ("randHeight", "false"),
    ("flameColor", "[1, 0.43137254901961, 0.10980392156863]"),
];

const DEFAULT_TEXT: &str = "({mFlameType:2, lines:10, quality:2, randShape:false, arrange:1, fLength1:100, width:70, interval:30, adjustInterval:true, angle:0, shape:0, turbulent:15, customFlameColor:false, jag:0, opacity:25, alignment:30, style:0, randHeight:false, flameColor:[1, 0.43137254901961, 0.10980392156863]})";

/// A parameter text from `pairs`, written like the reference application.
fn text_of(pairs: &[(&str, &str)]) -> String {
    format!("({{{}}})", pairs.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(", "))
}

/// The defaults with some values replaced.
fn with(changes: &[(&str, &str)]) -> String {
    let pairs: Vec<(&str, &str)> = DEFAULTS.iter().map(|&(k, v)| (k, changes.iter().find(|(c, _)| *c == k).map_or(v, |(_, new)| *new))).collect();
    text_of(&pairs)
}

fn flame(path: &str, script: &str) -> Descriptor {
    desc("null")
        .with("Usng", enm("FlCn", "Ptrn"))
        .with("Opct", pct(100.0))
        .with("Md  ", enm("BlnM", "normal"))
        .with("decoScriptFile", path_value(path))
        .with("decoScriptParameters", text(script))
}

fn file(descriptor: Descriptor) -> Vec<u8> {
    atn::write(&AtnFile {
        name: UnicodeString::new_nul("Render set"),
        actions: vec![AtnAction {
            name: UnicodeString::new_nul("Render"),
            items: vec![AtnItem {
                event: AtnEvent::name("decoRenderFlame"),
                dictionary: b"Flame".to_vec(),
                descriptor: Some(descriptor),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap()
}

/// A `decoRenderFlame` item with no descriptor stays an unsupported Photoshop step, not a menu item.
#[test]
fn a_flame_item_without_a_descriptor_stays_unsupported() {
    let bytes = atn::write(&AtnFile {
        name: UnicodeString::new_nul("Render set"),
        actions: vec![AtnAction {
            name: UnicodeString::new_nul("Render"),
            items: vec![AtnItem { event: AtnEvent::name("decoRenderFlame"), dictionary: b"Flame".to_vec(), ..Default::default() }],
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap();
    let loaded = import(&bytes).unwrap();
    assert_eq!(loaded.unsupported.len(), 1);
    assert_eq!(loaded.actions[0].steps[0].command, PHOTOSHOP_STEP);
}

/// The imported step's command and its settings without engine bookkeeping (`_` keys).
fn imported(descriptor: Descriptor) -> (Imported, String, Value) {
    let loaded = import(&file(descriptor)).unwrap();
    let step = loaded.actions[0].steps[0].clone();
    let mut p = step.params.clone();
    if let Some(o) = p.as_object_mut() {
        o.retain(|k, _| !k.starts_with('_'));
    }
    (loaded, step.command, p)
}

/// The descriptor Save Actions writes for the loaded action.
fn saved(descriptor: Descriptor) -> (AtnEvent, Option<Descriptor>) {
    let mut s = crate::session();
    s.execute("actions.load", json!({"data": photocraft_paint::tile::b64_encode(&file(descriptor))})).unwrap();
    let r = s.execute("actions.save", json!({"action": "Render"})).unwrap();
    assert_eq!(r["skipped"], json!([]), "{r}");
    let back = atn::parse(&photocraft_paint::tile::b64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
    let item = back.actions[0].items[0].clone();
    (item.event, item.descriptor)
}

fn script_of(d: &Descriptor) -> String {
    match d.get("decoScriptParameters") {
        Some(D::Text(t)) => t.to_string_lossy(),
        other => panic!("no parameter text: {other:?}"),
    }
}

#[test]
fn the_measured_default_text_is_what_the_helpers_write() {
    assert_eq!(text_of(&DEFAULTS), DEFAULT_TEXT);
    assert_eq!(with(&[]), DEFAULT_TEXT);
}

/// Done when 1: the measured defaults import as Flame with the same settings.
#[test]
fn default_flame_step_imports_as_flame_with_the_same_settings() {
    let (loaded, command, p) = imported(flame(PATH, DEFAULT_TEXT));
    assert_eq!(loaded.unsupported, vec![], "a Flame step is not reported as unsupported");
    assert_eq!(command, "filter.render.flame");
    assert_eq!(
        p,
        json!({
            "flameType": "multipleFlamesOneDirection",
            "flameLines": 10,
            "quality": "medium",
            "randomizeShapes": false,
            "length": 100,
            "width": 70,
            "interval": 30,
            "adjustIntervalForLoops": true,
            "angle": 0,
            "flameShape": "parallel",
            "turbulent": 15,
            "useCustomColor": false,
            "jag": 0,
            "opacity": 25,
            "flameBottomAlignment": 30,
            "flameStyle": "normal",
            "randomizeLength": false,
            "color": "#ff6e1c",
        })
    );
}

/// Done when 2: `mFlameType` counts in the reference order and maps by name, not by PhotoCraft's list position.
#[test]
fn flame_type_numbers_pick_the_type_by_name() {
    for (n, id) in [
        ("0", "oneFlameAlongPath"),
        ("1", "multipleFlamesAlongPath"),
        ("2", "multipleFlamesOneDirection"),
        ("3", "multipleFlamesPathDirections"),
        ("4", "multipleFlamesVariousAngle"),
        ("5", "candleLight"),
    ] {
        let (loaded, command, p) = imported(flame(PATH, &with(&[("mFlameType", n)])));
        assert!(loaded.unsupported.is_empty(), "{n}");
        assert_eq!((command.as_str(), &p["flameType"]), ("filter.render.flame", &json!(id)), "{n}");
    }
}

/// The other numbered lists and the remaining fields map one to one.
#[test]
fn numbered_lists_and_fields_map_to_flame_settings() {
    let lists: [(&str, &str, &[&str]); 3] = [
        ("quality", "quality", &["draft", "low", "medium", "high", "fine"]),
        ("style", "flameStyle", &["normal", "violent", "flat"]),
        ("shape", "flameShape", &["parallel", "toCenter", "spread", "oval", "pointed"]),
    ];
    for (key, param, ids) in lists {
        for (n, id) in ids.iter().enumerate() {
            let (_, command, p) = imported(flame(PATH, &with(&[(key, &n.to_string())])));
            assert_eq!((command.as_str(), &p[param]), ("filter.render.flame", &json!(id)), "{key}:{n}");
        }
    }
    let changed = with(&[
        ("lines", "100"),
        ("randShape", "true"),
        ("fLength1", "1000"),
        ("width", "1"),
        ("interval", "12.5"),
        ("adjustInterval", "false"),
        ("angle", "-180"),
        ("turbulent", "100"),
        ("customFlameColor", "true"),
        ("jag", "7"),
        ("opacity", "0"),
        ("alignment", "100"),
        ("randHeight", "true"),
        ("flameColor", "[0, 0.50196078431373, 1]"),
    ]);
    let (_, command, p) = imported(flame(PATH, &changed));
    assert_eq!(command, "filter.render.flame");
    for (param, value) in [
        ("flameLines", json!(100)),
        ("randomizeShapes", json!(true)),
        ("length", json!(1000)),
        ("width", json!(1)),
        ("interval", json!(12.5)),
        ("adjustIntervalForLoops", json!(false)),
        ("angle", json!(-180)),
        ("turbulent", json!(100)),
        ("useCustomColor", json!(true)),
        ("jag", json!(7)),
        ("opacity", json!(0)),
        ("flameBottomAlignment", json!(100)),
        ("randomizeLength", json!(true)),
        ("color", json!("#0080ff")),
    ] {
        assert_eq!(p[param], value, "{param}");
    }
}

/// Done when 3: plain data only. Unknown, missing or repeated keys, values of the wrong kind or
/// out of range, script code and anything after the closing bracket leave the step unsupported,
/// kept as it was recorded.
#[test]
fn malformed_texts_stay_unsupported_and_save_unchanged() {
    let missing: Vec<(&str, &str)> = DEFAULTS.iter().copied().filter(|(k, _)| *k != "jag").collect();
    let mut unknown = DEFAULTS.to_vec();
    unknown.push(("futureSetting", "1"));
    let mut repeated = DEFAULTS.to_vec();
    repeated.push(("lines", "20"));
    let mut texts = vec![text_of(&missing), text_of(&unknown), text_of(&repeated)];
    for (key, value) in [
        ("lines", "true"),
        ("lines", "\"10\""),
        ("randShape", "1"),
        ("flameColor", "[1, 0]"),
        ("flameColor", "[1, 0, 0, 1]"),
        ("flameColor", "[2, 0, 0]"),
        ("flameColor", "[1, -0.1, 0]"),
        ("flameColor", "1"),
        ("lines", "0"),
        ("lines", "101"),
        ("fLength1", "1001"),
        ("width", "0"),
        ("interval", "1001"),
        ("angle", "181"),
        ("angle", "-181"),
        ("turbulent", "-1"),
        ("opacity", "100.5"),
        ("alignment", "101"),
        ("mFlameType", "6"),
        ("mFlameType", "-1"),
        ("mFlameType", "1.5"),
        ("quality", "5"),
        ("style", "3"),
        ("shape", "5"),
        ("arrange", "2"),
        ("lines", "NaN"),
        ("lines", "Infinity"),
        ("lines", "1e999"),
        ("lines", "alert(1)"),
        ("lines", "(function(){return 10})()"),
        ("lines", "10; app.quit()"),
    ] {
        texts.push(with(&[(key, value)]));
    }
    texts.extend([
        format!("{DEFAULT_TEXT};app.quit()"),
        format!("{DEFAULT_TEXT} "),
        format!(" {DEFAULT_TEXT}"),
        DEFAULT_TEXT.trim_end_matches(')').to_string(),
        DEFAULT_TEXT.replacen('(', "", 1),
        String::new(),
        "({})".into(),
    ]);
    for script in texts {
        let descriptor = flame(PATH, &script);
        let (loaded, command, _) = imported(descriptor.clone());
        assert_eq!(loaded.unsupported.len(), 1, "{script}");
        assert_eq!(command, PHOTOSHOP_STEP, "{script}");
        assert_eq!(saved(descriptor.clone()), (AtnEvent::name("decoRenderFlame"), Some(descriptor)), "{script}");
    }
}

/// Other fixed values than the measured ones are not Flame settings PhotoCraft can play.
#[test]
fn unmeasured_fixed_values_stay_unsupported() {
    let base = || flame(PATH, DEFAULT_TEXT);
    let replace = |key: &str, value: D| {
        let mut d = base();
        d.items.iter_mut().filter(|(k, _)| k.is(key)).for_each(|(_, v)| *v = value.clone());
        d
    };
    for d in [
        replace("Usng", enm("FlCn", "FrgC")),
        replace("Opct", pct(50.0)),
        replace("Md  ", enm("BlnM", "Mltp")),
        replace("decoScriptFile", D::Integer(1)),
        replace("decoScriptParameters", D::Integer(1)),
        base().with("Opct", pct(100.0)),
        base().with("futureSetting", D::Boolean(true)),
    ] {
        let (loaded, command, _) = imported(d);
        assert_eq!((loaded.unsupported.len(), command.as_str()), (1, PHOTOSHOP_STEP));
    }
}

/// Done when 4: a very long or deeply nested text is refused without a crash.
#[test]
fn long_or_deeply_nested_texts_are_refused() {
    let long = with(&[("lines", &format!("1{}", "0".repeat(100_000)))]);
    let padded = DEFAULT_TEXT.replace(", ", &format!(",{}", " ".repeat(500)));
    let deep = with(&[("flameColor", &format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000)))]);
    let shallow_but_nested = with(&[("flameColor", "[[[[[1]]]]]")]);
    let many: Vec<String> = (0..10_000).map(|i| format!("k{i}:1")).collect();
    let wide = format!("({{{}}})", many.join(","));
    for script in [long, padded, deep, shallow_but_nested, wide] {
        let (loaded, command, _) = imported(flame(PATH, &script));
        assert_eq!((loaded.unsupported.len(), command.as_str()), (1, PHOTOSHOP_STEP), "{} chars", script.len());
    }
}

/// Done when 5: the script path is kept as data. A path to no file still imports and plays.
#[test]
fn the_script_path_is_never_opened() {
    let missing = "/nonexistent/photocraft-30317/never-opened.jsx";
    let (loaded, command, _) = imported(flame(missing, DEFAULT_TEXT));
    assert!(loaded.unsupported.is_empty());
    assert_eq!(command, "filter.render.flame");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("actions.load", json!({"data": photocraft_paint::tile::b64_encode(&file(flame(missing, DEFAULT_TEXT)))})).unwrap();
    // A failing step is reported in `failed` rather than as an error, so check the step itself ran.
    let r = s.execute("actions.play", json!({"action": "Render"})).unwrap();
    assert_eq!((r.get("failed"), &r["ran"]), (None, &json!(1)), "{r}");
}

/// Done when 6: saving the imported step gives an equal text and the same other values.
#[test]
fn imported_flame_steps_save_back_unchanged() {
    for script in [
        DEFAULT_TEXT.to_string(),
        with(&[("mFlameType", "5"), ("customFlameColor", "true"), ("flameColor", "[0, 0.50196078431373, 1]"), ("angle", "-45"), ("interval", "12.5")]),
    ] {
        let descriptor = flame(PATH, &script);
        assert_eq!(imported(descriptor.clone()).1, "filter.render.flame", "{script}");
        assert_eq!(saved(descriptor.clone()), (AtnEvent::name("decoRenderFlame"), Some(descriptor)), "{script}");
    }
}

/// An edited step rewrites only the changed values in the recorded text.
#[test]
fn edited_flame_steps_rewrite_only_the_changed_values() {
    let loaded = import(&file(flame(PATH, DEFAULT_TEXT))).unwrap();
    let mut p = loaded.actions[0].steps[0].params.clone();
    p["length"] = json!(250.0);
    p["flameType"] = json!("candleLight");
    p["color"] = json!("#0080FF");
    let item = export_item("filter.render.flame", &p, "S").unwrap();
    assert_eq!(item.event, AtnEvent::name("decoRenderFlame"));
    let d = item.descriptor.unwrap();
    assert_eq!(script_of(&d), with(&[("mFlameType", "5"), ("fLength1", "250"), ("flameColor", "[0, 0.50196078431373, 1]")]));
    assert_eq!(d.get("decoScriptFile"), Some(&path_value(PATH)));
    let back = import(&file(d)).unwrap();
    let mut q = back.actions[0].steps[0].params.clone();
    q.as_object_mut().unwrap().retain(|k, _| !k.starts_with('_'));
    assert_eq!((q["flameType"].clone(), q["length"].clone(), q["color"].clone()), (json!("candleLight"), json!(250), json!("#0080ff")));
}

#[test]
fn various_angle_exports_as_flame_type_four() {
    let loaded = import(&file(flame(PATH, DEFAULT_TEXT))).unwrap();
    let mut p = loaded.actions[0].steps[0].params.clone();
    p["flameType"] = json!("multipleFlamesVariousAngle");
    let item = export_item("filter.render.flame", &p, "S").unwrap();
    assert_eq!(item.event, AtnEvent::name("decoRenderFlame"));
    assert_eq!(script_of(&item.descriptor.unwrap()), with(&[("mFlameType", "4")]));
}

/// The settings dialog also sends the arrangement, new layer and path rows with their defaults: those change
/// nothing when the step runs, so an edited step still saves as `decoRenderFlame`.
#[test]
fn defaults_the_settings_dialog_adds_do_not_stop_an_edited_step_saving_as_flame() {
    let loaded = import(&file(flame(PATH, DEFAULT_TEXT))).unwrap();
    let mut p = loaded.actions[0].steps[0].params.clone();
    p["length"] = json!(250.0);
    p["seed"] = json!(0.0);
    p["arrangement"] = json!(1.0);
    p["newLayer"] = json!(false);
    p["path"] = json!("");
    let item = export_item("filter.render.flame", &p, "S").unwrap();
    assert_eq!(item.event, AtnEvent::name("decoRenderFlame"));
    assert_eq!(script_of(&item.descriptor.unwrap()), with(&[("fLength1", "250")]));
    // Unedited, with the defaults, the descriptor is written back as recorded.
    let mut q = loaded.actions[0].steps[0].params.clone();
    q["seed"] = json!(0);
    q["arrangement"] = json!(1);
    let item = export_item("filter.render.flame", &q, "S").unwrap();
    assert_eq!(item.descriptor, Some(flame(PATH, DEFAULT_TEXT)));
}

/// Done when 7: a Flame step that can't be written exactly saves as it does today.
#[test]
fn flame_steps_that_cant_be_written_exactly_save_as_today() {
    // Saving PhotoCraft's own event checks the command against the installed registry, so this
    // test installs it rather than rely on another test in the process having done so.
    crate::install().unwrap();
    // A step recorded in PhotoCraft has no recorded script path: PhotoCraft's own event, as before.
    for p in [json!({}), json!({"length": 200, "flameType": "candleLight"})] {
        let action = Action::new("Native", vec![ActionStep::new("filter.render.flame", p.clone())]);
        let bytes = export("S", &[&action], &[], false).unwrap().0;
        let item = atn::parse(&bytes).unwrap().actions[0].items[0].clone();
        assert!(item.event.is("photocraftCommand"), "{p}");
        assert_eq!(import(&bytes).unwrap().actions[0].steps, action.steps, "{p}");
    }
}

/// An imported step given a seed its text can't hold also saves as PhotoCraft's own event, not as an error.
#[test]
fn an_imported_step_with_a_seed_saves_as_photocraft_event() {
    crate::install().unwrap();
    let mut loaded = import(&file(flame(PATH, DEFAULT_TEXT))).unwrap();
    loaded.actions[0].steps[0].params["seed"] = json!(5);
    let bytes = export("S", &[&loaded.actions[0]], &[], false).unwrap().0;
    assert!(atn::parse(&bytes).unwrap().actions[0].items[0].event.is("photocraftCommand"));
    assert_eq!(import(&bytes).unwrap().actions[0].steps[0].params["seed"], 5);
}

/// An imported step given a setting its text can't hold is not written as `decoRenderFlame`.
#[test]
fn imported_steps_with_settings_the_text_cant_hold_are_not_written_as_flame() {
    let loaded = import(&file(flame(PATH, DEFAULT_TEXT))).unwrap();
    let p = loaded.actions[0].steps[0].params.clone();
    let edit = |key: &str, value: Value| {
        let mut q = p.clone();
        q[key] = value;
        q
    };
    for q in [
        edit("seed", json!(5)),
        edit("arrangement", json!(2)),
        edit("path", json!("Work Path")),
        edit("newLayer", json!(true)),
        edit("layer", json!("Other")),
        edit("target", json!("mask")),
        edit("length", json!(5000)),
        edit("flameType", json!("unknown")),
        edit("color", json!([0.5, 0.5, 0.5])),
        edit("color", json!("#+f+f+f")),
        edit("quality", json!(2)),
    ] {
        assert!(export_item("filter.render.flame", &q, "S").is_none_or(|item| item.event != AtnEvent::name("decoRenderFlame")), "{q}");
    }
    let mut without = p.clone();
    without.as_object_mut().unwrap().remove("jag");
    assert!(export_item("filter.render.flame", &without, "S").is_none_or(|item| item.event != AtnEvent::name("decoRenderFlame")));
}

/// A rewrite that makes the descriptor longer than the import reads is not written as `decoRenderFlame`.
#[test]
fn an_edit_that_grows_the_descriptor_past_the_import_limit_is_not_written_as_flame() {
    // A long text path and a padded parameter text: the most padding the import still reads.
    let descriptor = |pad: usize| {
        let mut d = flame(PATH, &DEFAULT_TEXT.replacen("({", &format!("({}{{", " ".repeat(pad)), 1));
        d.items.iter_mut().filter(|(k, _)| k.is("decoScriptFile")).for_each(|(_, v)| *v = text(&"a".repeat(4090)));
        d
    };
    let mut pad = 0;
    while descriptor(pad + 1).to_bytes().len() <= super::steps_flame::MAX_DESCRIPTOR_BYTES {
        pad += 1;
    }
    let loaded = import(&file(descriptor(pad))).unwrap();
    assert!(loaded.unsupported.is_empty());
    assert_eq!(loaded.actions[0].steps[0].command, "filter.render.flame");
    let mut p = loaded.actions[0].steps[0].params.clone();
    // Same-length edits still write; a longer text does not fit.
    p["length"] = json!(101.0);
    assert!(export_item("filter.render.flame", &p, "S").is_some_and(|item| item.event == AtnEvent::name("decoRenderFlame")));
    p["color"] = json!("#010101");
    assert!(export_item("filter.render.flame", &p, "S").is_none_or(|item| item.event != AtnEvent::name("decoRenderFlame")));
    // A descriptor stored directly (an inserted step) that is already over the limit, with no edit, is not written either.
    let mut stored = loaded.actions[0].steps[0].params.clone();
    stored[super::steps_flame::SOURCE] = json!(photocraft_paint::tile::b64_encode(&descriptor(pad + 1).to_bytes()));
    assert!(export_item("filter.render.flame", &stored, "S").is_none_or(|item| item.event != AtnEvent::name("decoRenderFlame")));
}

/// Not measured: another script path and another key order (text and descriptor) are kept from the import.
#[test]
fn another_path_and_key_order_are_kept_from_the_import() {
    let mut reversed = DEFAULTS.to_vec();
    reversed.reverse();
    let script = text_of(&reversed);
    let mut descriptor = flame("/Users/someone/Library/Scripts/My Flame.jsx", &script);
    descriptor.items.reverse();
    assert_eq!(saved(descriptor.clone()), (AtnEvent::name("decoRenderFlame"), Some(descriptor)));
    let mut text_path = flame(PATH, DEFAULT_TEXT);
    text_path.items.iter_mut().filter(|(k, _)| k.is("decoScriptFile")).for_each(|(_, v)| *v = text("Flame.jsx"));
    assert_eq!(saved(text_path.clone()), (AtnEvent::name("decoRenderFlame"), Some(text_path)));
}

/// The imported key order and path also stay when an edited step is written.
#[test]
fn an_edited_step_keeps_the_imported_path_and_key_order() {
    let mut reversed = DEFAULTS.to_vec();
    reversed.reverse();
    let other = "/Users/someone/Library/Scripts/My Flame.jsx";
    let loaded = import(&file(flame(other, &text_of(&reversed)))).unwrap();
    let mut p = loaded.actions[0].steps[0].params.clone();
    p["jag"] = json!(40);
    let d = export_item("filter.render.flame", &p, "S").unwrap().descriptor.unwrap();
    let expected: Vec<(&str, &str)> = reversed.iter().map(|&(k, v)| (k, if k == "jag" { "40" } else { v })).collect();
    assert_eq!(script_of(&d), text_of(&expected));
    assert_eq!(d.get("decoScriptFile"), Some(&path_value(other)));
}
