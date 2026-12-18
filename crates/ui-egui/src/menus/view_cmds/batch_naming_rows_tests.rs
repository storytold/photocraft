//! #13661: authored Batch naming controls, command output and legacy recorded settings.
use super::*;
use craft::automation::actions::{Action, ActionStep};
use craft::automation::ui::actions::ActionSelection;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::actions_cmds::ActionsExt;

const BATCH: &str = "file.automate.batch";
#[derive(Debug)]
struct H {
    // Fields drop in declaration order: keep the GPU lock until after the harness/device is gone.
    harness: Harness<'static, Box<PhotocraftApp>>,
    _gpu: Option<std::sync::MutexGuard<'static, ()>>,
}

impl std::ops::Deref for H {
    type Target = Harness<'static, Box<PhotocraftApp>>;

    fn deref(&self) -> &Self::Target {
        &self.harness
    }
}

impl std::ops::DerefMut for H {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.harness
    }
}

fn harness() -> H {
    let gpu = std::env::var_os("PHOTOCRAFT_BATCH_NAMING_SNAPSHOTS").map(|_| photocraft_testkit::gpu_lock());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":8,"height":8})).unwrap();
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    app.sync_views();
    let builder = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1400.0, 1600.0)).with_max_steps(64);
    let builder = if gpu.is_some() { builder.wgpu() } else { builder };
    let h = builder.build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    H { harness: h, _gpu: gpu }
}

fn capture(h: &mut H, name: &str) {
    if let Some(folder) = std::env::var_os("PHOTOCRAFT_BATCH_NAMING_SNAPSHOTS") {
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        h.render().unwrap().save(folder.join(format!("{name}.png"))).unwrap();
        std::fs::write(folder.join(format!("{name}.tree.txt")), format!("{h:#?}")).unwrap();
    }
}

fn open(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, BATCH, json!({})).unwrap();
    let id = h
        .state()
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .find(|open| Some(open.id.value().to_string()) == reply["dialog"].as_str().map(str::to_owned))
        .unwrap()
        .id;
    h.run_steps(4);
    id
}

fn params(h: &H, id: DialogId) -> Value {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    crate::filter_dialog::command_params(BATCH, dialog.fields())
}

fn field_value(h: &H, id: DialogId, key: &str) -> Value {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    batch_naming_value(dialog.fields(), key)
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    h.run_steps(3);
}

fn pick(h: &mut H, row: usize, label: &str) {
    h.get_by_role_and_label(Role::ComboBox, &format!("File Naming rule {row}")).click();
    h.run_steps(3);
    h.get_by_label(label).click();
    h.run_steps(3);
}

#[test]
fn batch_naming_rows_show_six_named_pairs_nineteen_rules_and_the_default_example() {
    let mut h = harness();
    let id = open(&mut h);
    for row in 1..=6 {
        h.get_by_role_and_label(Role::TextInput, &format!("File Naming text {row}"));
        h.get_by_role_and_label(Role::ComboBox, &format!("File Naming rule {row}"));
    }
    assert_eq!(h.query_all_by_label("+").count(), 5);
    h.get_by_label("Example: MyFile.gif");
    assert_eq!(field_value(&h, id, "namingComponents"), json!([{"component":"name"},{"component":"extension"}]));
    for key in ["namingComponents", "compatibility", "flatOutput"] {
        assert!(params(&h, id).get(key).is_none(), "the untouched native default keeps its implicit {key} contract");
    }
    let windows = h.get_by_role_and_label(Role::CheckBox, "Windows");
    assert_eq!(windows.accesskit_node().is_disabled(), cfg!(windows));
    assert_eq!(field_value(&h, id, "compatibility"), json!({"windows":cfg!(windows),"macintosh":false,"unix":false}));
    capture(&mut h, "01-default");
    h.get_by_role_and_label(Role::ComboBox, "File Naming rule 1").click();
    h.run_steps(3);
    let labels = [
        "Document Name",
        "document name",
        "DOCUMENT NAME",
        "1 Digit Serial Number",
        "2 Digit Serial Number",
        "3 Digit Serial Number",
        "4 Digit Serial Number",
        "Serial Letter (a, b, c...)",
        "Serial Letter (A, B, C...)",
        "mmddyy (date)",
        "mmdd (date)",
        "yyyymmdd (date)",
        "yymmdd (date)",
        "yyddmm (date)",
        "ddmmyy (date)",
        "ddmm (date)",
        "extension",
        "EXTENSION",
        "None",
    ];
    let positions: Vec<_> = labels.into_iter().map(|label| h.get_by_label(label).rect().top()).collect();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    capture(&mut h, "02-rules");
}

#[test]
fn batch_naming_rows_typing_makes_a_literal_and_none_clears_the_rule_label() {
    let mut h = harness();
    let id = open(&mut h);
    h.get_by_role_and_label(Role::TextInput, "File Naming text 1").click();
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert!(params(&h, id).get("namingComponents").is_none(), "focus alone keeps the native implicit naming policy");
    h.get_by_role_and_label(Role::TextInput, "File Naming text 1").click();
    h.key_press(egui::Key::End);
    h.event(egui::Event::Text("Z".into()));
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "File Naming rule 1").accesskit_node().value().as_deref(), Some("None"));
    h.get_by_label("Example: Document NameZ.gif");
    assert_eq!(params(&h, id)["namingComponents"], json!([{"text":"Document NameZ"},{"component":"extension"}]));
    pick(&mut h, 1, "Document Name");
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "File Naming text 1").accesskit_node().value().as_deref(), Some("Document Name"));
    pick(&mut h, 1, "None");
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "File Naming text 1").accesskit_node().value().as_deref(), Some(""));
    assert_eq!(params(&h, id)["namingComponents"], json!([{"component":"extension"}]));
    pick(&mut h, 2, "None");
    h.get_by_label("Example: ");
    let p = params(&h, id);
    assert_eq!(photocraft_engine::file_cmds::preview_batch_name("MyFile.gif", &p).unwrap(), "");
    let input = photocraft_engine::file_cmds::BatchInput { path: "source.png".into(), rel_dir: String::new() };
    assert!(photocraft_engine::file_cmds::plan_batch_names(&[input], "output", "same", &p).is_err(), "an empty example cannot write an empty filename");
}

#[test]
fn batch_naming_rows_escape_closes_the_dialog_and_discards_edits() {
    let mut h = harness();
    let id = open(&mut h);
    h.get_by_role_and_label(Role::TextInput, "File Naming text 1").click();
    h.key_press(egui::Key::End);
    h.event(egui::Event::Text("Z".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none());
    let id = open(&mut h);
    assert_eq!(field_value(&h, id, "namingComponents"), json!([{"component":"name"},{"component":"extension"}]));
    assert!(params(&h, id).get("namingComponents").is_none());
}

#[test]
fn batch_naming_rows_parent_cancel_discards_edits() {
    let mut h = harness();
    let id = open(&mut h);
    pick(&mut h, 1, "3 Digit Serial Number");
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    let id = open(&mut h);
    assert_eq!(field_value(&h, id, "namingComponents"), json!([{"component":"name"},{"component":"extension"}]));
    assert!(params(&h, id).get("namingComponents").is_none());
}

#[test]
fn batch_naming_rows_preview_and_command_use_serial_extension_and_literal_in_the_same_order() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    let output = dir.path().join("out");
    std::fs::create_dir(&input).unwrap();
    let mut h = harness();
    for name in ["a.png", "b.jpg"] {
        h.state_mut().run("file.saveACopy", json!({"path":input.join(name)})).unwrap();
    }
    let id = open(&mut h);
    pick(&mut h, 1, "3 Digit Serial Number");
    h.get_by_role_and_label(Role::TextInput, "File Naming text 3").click();
    h.event(egui::Event::Text("_x".into()));
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    set(&mut h, id, "startingSerial", json!(5));
    h.get_by_label("Example: 005gif_x");
    set(&mut h, id, "input", json!(input));
    set(&mut h, id, "output", json!(output));
    let p = params(&h, id);
    assert_eq!(p["namingComponents"], json!([{"component":"serial3"},{"component":"extension"},{"text":"_x"}]));
    assert_eq!(p["flatOutput"], true, "editing native rows keeps fresh Batch output flat");
    let reply = h.state_mut().session.execute(BATCH, p).unwrap();
    let names: Vec<_> = reply["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|path| std::path::Path::new(path.as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["005png_x", "006jpg_x"]);
    assert!(std::fs::read(output.join("005png_x")).unwrap().starts_with(b"\x89PNG"));
    assert!(std::fs::read(output.join("006jpg_x")).unwrap().starts_with(b"\xff\xd8"));
}

#[test]
fn batch_naming_rows_keep_recorded_legacy_components_compatibility_and_non_folder_modes() {
    for original in [
        json!({"action":"Invert","destination":"folder","naming":"{NAME}_{serial:2}.{ext}"}),
        json!({"action":"Invert","destination":"saveAndClose","namingComponents":[{"component":"name"},{"text":""},{"component":"EXTENSION"}],"compatibility":{"windows":false,"unix":true}}),
        json!({"action":"Invert","destination":"none"}),
    ] {
        let mut h = harness();
        let id = crate::actions::open_recorded_editor(h.state_mut(), BATCH, &original).unwrap();
        h.run_steps(4);
        let actual = params(&h, id);
        for key in ["naming", "namingComponents", "compatibility", "destination"] {
            assert_eq!(actual.get(key), original.get(key), "untouched recorded {key}");
        }
        if original["destination"] != "folder" {
            assert!(h.get_by_role_and_label(Role::TextInput, "File Naming text 1").accesskit_node().is_disabled());
        }
    }
}

#[test]
fn batch_naming_rows_compatibility_normalizes_only_supported_characters_and_keeps_path_guards() {
    let mut h = harness();
    let id = open(&mut h);
    set(&mut h, id, "namingComponents", json!([{"text":"a a:b;c="}]));
    h.get_by_role_and_label(Role::CheckBox, "Unix").click();
    h.run_steps(3);
    let expected = if cfg!(windows) { "a-a-b;c=" } else { "a a:b;c=" };
    h.get_by_label(&format!("Example: {expected}"));
    capture(&mut h, "03-unix-example");
    let p = params(&h, id);
    let input = photocraft_engine::file_cmds::BatchInput { path: "source.png".into(), rel_dir: String::new() };
    let names = photocraft_engine::file_cmds::plan_batch_names(&[input], "output", "same", &p).unwrap().unwrap();
    assert_eq!(std::path::Path::new(&names[0]).file_name().unwrap().to_string_lossy(), expected);
    // Unmeasured hosts keep the old flags' rejection semantics, rather than adopting Windows substitutions.
    for flag in ["windows", "macintosh"] {
        let mut flagged = p.clone();
        flagged["compatibility"][flag] = json!(true);
        assert_eq!(photocraft_engine::file_cmds::preview_batch_name("MyFile.gif", &flagged).unwrap(), expected);
        let input = photocraft_engine::file_cmds::BatchInput { path: "source.png".into(), rel_dir: String::new() };
        assert_eq!(photocraft_engine::file_cmds::plan_batch_names(&[input], "output", "same", &flagged).is_ok(), cfg!(windows));
    }
    for text in ["../escape", "C:\\outside", "bad\u{0}name"] {
        let mut bad = p.clone();
        bad["namingComponents"] = json!([{"text":text}]);
        let input = photocraft_engine::file_cmds::BatchInput { path: "source.png".into(), rel_dir: String::new() };
        assert!(photocraft_engine::file_cmds::plan_batch_names(&[input], "output", "same", &bad).is_err());
    }
}

#[test]
fn batch_naming_rows_pure_padding_control_does_not_change_the_actual_serial_range() {
    for (serial, expected) in [(0, "000gif_x"), (1, "001gif_x"), (25, "025gif_x"), (1000, "1000gif_x")] {
        let p = json!({"namingComponents":[{"component":"serial3"},{"component":"extension"},{"text":"_x"}],"startingSerial":serial});
        assert_eq!(photocraft_engine::file_cmds::preview_batch_name("MyFile.gif", &p).unwrap(), expected);
        if serial == 0 {
            let input = photocraft_engine::file_cmds::BatchInput { path: "source.png".into(), rel_dir: String::new() };
            assert!(photocraft_engine::file_cmds::plan_batch_names(&[input], "output", "same", &p).is_err());
        }
    }
}

#[test]
fn batch_naming_rows_recorded_and_scripted_structured_names_keep_relative_folders() {
    for flat in [None, Some(false)] {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        let output = dir.path().join("out");
        std::fs::create_dir_all(input.join("sub")).unwrap();
        let mut h = harness();
        h.state_mut().run("file.saveACopy", json!({"path":input.join("sub/a.png")})).unwrap();
        let mut original = json!({"action":"Invert","destination":"folder","input":input,"output":output,"includeSubfolders":true,
            "namingComponents":[{"component":"name"},{"component":"extension"}]});
        if let Some(flat) = flat {
            original["flatOutput"] = json!(flat);
        }
        let id = crate::actions::open_recorded_editor(h.state_mut(), BATCH, &original).unwrap();
        h.run_steps(4);
        let p = params(&h, id);
        assert_eq!(p.get("flatOutput"), original.get("flatOutput"));
        let plan_input = photocraft_engine::file_cmds::BatchInput { path: input.join("sub/a.png").to_string_lossy().into_owned(), rel_dir: "sub".into() };
        let scripted = photocraft_engine::file_cmds::plan_batch_names(&[plan_input], &output.to_string_lossy(), "same", &original).unwrap().unwrap();
        assert_eq!(std::path::Path::new(&scripted[0]), output.join("sub/a.png"));
        let reply = h.state_mut().session.execute(BATCH, p).unwrap();
        assert_eq!(reply["errors"], json!([]));
        let files = reply["files"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::path::Path::new(files[0].as_str().unwrap()), output.join("sub/a.png"));
        assert!(output.join("sub/a.png").is_file());
        assert!(!output.join("a.png").exists());
    }
}

#[test]
fn batch_naming_rows_legacy_compatibility_waits_for_an_explicit_component_replacement() {
    let mut h = harness();
    let original = json!({"action":"Invert","destination":"folder","naming":"{name}.{ext}","startingSerial":42});
    let id = crate::actions::open_recorded_editor(h.state_mut(), BATCH, &original).unwrap();
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::CheckBox, "Unix").accesskit_node().is_disabled());
    let ctx = h.ctx.clone();
    let refused = h.state_mut().framework.dialogs.set_json_field(&ctx, id, "compatibility", json!({"unix":true}));
    assert!(refused.unwrap_err().contains("existing naming template"));
    assert_eq!(params(&h, id)["naming"], original["naming"]);
    assert!(params(&h, id).get("compatibility").is_none());
    set(&mut h, id, "namingComponents", json!([{"text":"new "},{"component":"name"}]));
    assert!(params(&h, id).get("naming").is_none());
    assert_eq!(params(&h, id)["namingComponents"], json!([{"text":"new "},{"component":"name"}]));
    assert_eq!(params(&h, id)["startingSerial"], 42, "replacing a legacy template keeps its serial");
    assert!(!h.get_by_role_and_label(Role::CheckBox, "Unix").accesskit_node().is_disabled());
    h.get_by_label("Example: new MyFile");
    set(&mut h, id, "compatibility", json!({"unix":true}));
    assert_eq!(params(&h, id)["compatibility"], json!({"unix":true}));
    let expected = if cfg!(windows) { "Example: new-MyFile" } else { "Example: new MyFile" };
    h.get_by_label(expected);
}

#[test]
fn batch_naming_rows_validate_structure_even_when_only_the_sample_name_is_too_long() {
    let mut h = harness();
    let id = open(&mut h);
    set(&mut h, id, "startingSerial", json!(37));
    let components = json!([{"text":"x".repeat(250)},{"component":"name"}]);
    set(&mut h, id, "namingComponents", components.clone());
    let p = params(&h, id);
    assert_eq!(p["namingComponents"], components);
    assert_eq!(p["startingSerial"], 37, "component setters do not reset the serial");
    assert!(photocraft_engine::file_cmds::preview_batch_name("MyFile.gif", &p).is_err());
    assert!(h.query_all_by_role(Role::Label).any(|node| node.accesskit_node().label().is_some_and(|label| label.contains("at most 255 bytes"))));
    let input = photocraft_engine::file_cmds::BatchInput { path: "a.png".into(), rel_dir: String::new() };
    let names = photocraft_engine::file_cmds::plan_batch_names(&[input], "output", "same", &p).unwrap().unwrap();
    assert_eq!(std::path::Path::new(&names[0]).file_name().unwrap().to_string_lossy(), "x".repeat(250) + "a");
}

#[test]
fn batch_naming_rows_structural_refusals_and_null_preserve_the_legacy_fallback() {
    let mut h = harness();
    let original = json!({"action":"Invert","destination":"folder","naming":"{NAME}_{serial:2}.{ext}"});
    let id = crate::actions::open_recorded_editor(h.state_mut(), BATCH, &original).unwrap();
    h.run_steps(4);
    let before = params(&h, id);
    for invalid in [
        json!([]),
        json!([{"component":"unknown"}]),
        json!([{"text":"x".repeat(256)}]),
        json!([{"text":7}]),
        json!([{"component":"name","text":"extra"}]),
        json!(7),
        json!(vec![json!({"component":"name"}); 7]),
    ] {
        let ctx = h.ctx.clone();
        assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "namingComponents", invalid).is_err());
        assert_eq!(params(&h, id), before);
    }
    set(&mut h, id, "namingComponents", Value::Null);
    assert_eq!(params(&h, id)["naming"], original["naming"]);
    assert!(params(&h, id).get("namingComponents").is_none());
    set(&mut h, id, "compatibility", Value::Null);
    assert_eq!(params(&h, id)["naming"], original["naming"]);
    assert!(params(&h, id).get("compatibility").is_none());
    set(&mut h, id, "namingComponents", json!([{"component":"name"}]));
    let before = params(&h, id);
    for invalid in [json!({"unix":"yes"}), json!({"unknown":true}), json!(7)] {
        let ctx = h.ctx.clone();
        assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "compatibility", invalid).is_err());
        assert_eq!(params(&h, id), before);
    }
}

fn colliding_sources(input: &std::path::Path) -> [std::path::PathBuf; 2] {
    let paths = [input.join("sub1/a.png"), input.join("sub2/a.png")];
    let mut source = photocraft_engine::Session::new();
    for (path, color) in paths.iter().zip(["#ff0000", "#0000ff"]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        source.execute("file.new", json!({"width":2,"height":2,"background":color})).unwrap();
        source.execute("file.saveACopy", json!({"path":path})).unwrap();
    }
    paths
}

#[test]
fn batch_naming_rows_untouched_native_collisions_keep_the_later_result_but_explicit_structured_requests_refuse() {
    for source in ["folder", "open"] {
        for mode in ["native", "row", "compatibility", "set", "recorded", "scripted"] {
            assert_colliding_batch_result(source, mode);
        }
    }
}

fn assert_colliding_batch_result(source: &str, mode: &str) {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    let paths = colliding_sources(&input);
    let output = dir.path().join("out");
    let mut h = harness();
    if source == "open" {
        h.state_mut().session.execute("file.close", json!({"save":"discard"})).unwrap();
        for path in &paths {
            h.state_mut().run("file.openAs", json!({"path":path})).unwrap();
        }
        assert_eq!(h.state().session.documents().len(), 2);
    }
    let before = (source == "open").then(|| {
        let second = &h.state().session.documents()[1];
        (second.doc.id, second.history.past_len(), std::fs::read(&paths[1]).unwrap())
    });
    let mut original = json!({"action":"Invert","source":source,"destination":"folder","output":output,"format":"jpg"});
    if source == "folder" {
        original["input"] = json!(input);
        original["includeSubfolders"] = json!(true);
    }
    let p = if mode == "scripted" {
        original["namingComponents"] = json!([{"component":"name"},{"component":"extension"}]);
        original["flatOutput"] = json!(true);
        original
    } else if mode == "recorded" {
        original["namingComponents"] = json!([{"component":"name"},{"component":"extension"}]);
        original["flatOutput"] = json!(true);
        let id = crate::actions::open_recorded_editor(h.state_mut(), BATCH, &original).unwrap();
        h.run_steps(4);
        params(&h, id)
    } else {
        let id = open(&mut h);
        set(&mut h, id, "source", json!(source));
        if source == "folder" {
            set(&mut h, id, "input", json!(input));
            set(&mut h, id, "includeSubfolders", json!(true));
        }
        set(&mut h, id, "output", json!(output));
        set(&mut h, id, "format", json!("jpg"));
        if mode == "row" {
            h.get_by_role_and_label(Role::ComboBox, "File Naming rule 1").focus();
            h.run_steps(3);
            for _ in 0..2 {
                h.key_press(egui::Key::ArrowDown);
                h.run_steps(3);
            }
            assert_eq!(h.get_by_role_and_label(Role::ComboBox, "File Naming rule 1").accesskit_node().value().as_deref(), Some("DOCUMENT NAME"));
        } else if mode == "compatibility" {
            h.get_by_role_and_label(Role::CheckBox, "Unix").focus();
            h.run_steps(3);
            h.key_press(egui::Key::Space);
            h.run_steps(3);
            assert_eq!(field_value(&h, id, "compatibility")["unix"], true);
        } else if mode == "set" {
            set(&mut h, id, "namingComponents", json!([{"component":"name"},{"component":"extension"}]));
        }
        h.get_by_label(if mode == "row" { "Example: MYFILE.gif" } else { "Example: MyFile.gif" });
        params(&h, id)
    };
    let native = mode == "native";
    assert_eq!(p.get("namingComponents").is_none(), native, "{source} {mode}: only the untouched native default is implicit");
    assert_eq!(p["format"], "jpg", "the chosen output format is kept");
    let result = h.state_mut().session.execute(BATCH, p).unwrap();
    let saved = assert_batch_collision_result(&result, source, mode, native);
    let path = output.join(if mode == "row" { "A.jpg" } else { "a.jpg" });
    assert_eq!(std::path::Path::new(saved), path);
    assert_saved_batch_color(&path, native);
    if let Some((second_id, before_history, before_bytes)) = before {
        let documents = h.state().session.documents();
        assert_eq!(std::fs::read(&paths[1]).unwrap(), before_bytes, "Batch must not overwrite the second source");
        if native {
            assert!(documents.is_empty(), "both successful Opened Files copies close their source tabs");
        } else {
            assert_eq!(documents.len(), 1, "only the successfully written source closes");
            let second = &documents[0];
            assert_eq!(second.doc.id, second_id, "the refused second source remains open");
            assert_eq!(second.history.past_len(), before_history, "structured Opened Files refuses before editing the second source");
        }
    }
}

fn assert_batch_collision_result<'a>(result: &'a Value, source: &str, mode: &str, native: bool) -> &'a str {
    let files = result["files"].as_array().unwrap();
    let errors = result["errors"].as_array().unwrap();
    assert_eq!((files.len(), errors.len()), if native { (2, 0) } else { (1, 1) }, "{source} {mode}: {result}");
    if native {
        assert_eq!(files[0], files[1], "both native inputs target the same flat output");
    } else {
        assert!(errors[0]["error"].as_str().unwrap().contains("not written"), "{result}");
    }
    files[0].as_str().unwrap()
}

fn assert_saved_batch_color(path: &std::path::Path, native: bool) {
    let saved = photocraft_io::import("output.jpg", &std::fs::read(path).unwrap()).unwrap().document;
    let pixel = photocraft_compose::render(&saved, photocraft_geom::Rect::new(0, 0, 1, 1)).px[0];
    if native {
        assert!(pixel[0] > 0.9 && pixel[1] > 0.9 && pixel[2] < 0.1, "the later blue source was inverted to yellow: {pixel:?}");
    } else {
        assert!(pixel[0] < 0.1 && pixel[1] > 0.9 && pixel[2] > 0.9, "the first red source's cyan result remains: {pixel:?}");
    }
}
