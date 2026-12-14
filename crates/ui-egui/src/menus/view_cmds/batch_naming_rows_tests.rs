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
type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":8,"height":8})).unwrap();
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    app.sync_views();
    let builder = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1400.0, 1600.0)).with_max_steps(64);
    let builder = if std::env::var_os("PHOTOCRAFT_BATCH_NAMING_SNAPSHOTS").is_some() { builder.wgpu() } else { builder };
    let h = builder.build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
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
    let _gpu = std::env::var_os("PHOTOCRAFT_BATCH_NAMING_SNAPSHOTS").map(|_| photocraft_testkit::gpu_lock());
    let mut h = harness();
    let id = open(&mut h);
    for row in 1..=6 {
        h.get_by_role_and_label(Role::TextInput, &format!("File Naming text {row}"));
        h.get_by_role_and_label(Role::ComboBox, &format!("File Naming rule {row}"));
    }
    assert_eq!(h.query_all_by_label("+").count(), 5);
    h.get_by_label("Example: MyFile.gif");
    assert_eq!(params(&h, id)["namingComponents"], json!([{"component":"name"},{"component":"extension"}]));
    let windows = h.get_by_role_and_label(Role::CheckBox, "Windows");
    assert_eq!(windows.accesskit_node().is_disabled(), cfg!(windows));
    assert_eq!(params(&h, id)["compatibility"], json!({"windows":cfg!(windows),"macintosh":false,"unix":false}));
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
    assert_eq!(
        params(&h, id)["namingComponents"],
        json!([{"component":"name"},{"component":"extension"}]),
        "focus alone does not turn a rule into literal text"
    );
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
fn batch_naming_rows_escape_restores_the_original_component_and_parent_cancel_discards_edits() {
    let mut h = harness();
    let id = open(&mut h);
    h.get_by_role_and_label(Role::TextInput, "File Naming text 1").click();
    h.key_press(egui::Key::End);
    h.event(egui::Event::Text("Z".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(params(&h, id)["namingComponents"], json!([{"component":"name"},{"component":"extension"}]));
    pick(&mut h, 1, "3 Digit Serial Number");
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    let id = open(&mut h);
    assert_eq!(params(&h, id)["namingComponents"], json!([{"component":"name"},{"component":"extension"}]));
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
    let _gpu = std::env::var_os("PHOTOCRAFT_BATCH_NAMING_SNAPSHOTS").map(|_| photocraft_testkit::gpu_lock());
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
