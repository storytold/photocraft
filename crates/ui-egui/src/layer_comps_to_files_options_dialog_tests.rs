//! #13949: Layer Comps to Files shows Include ICC Profile (ticked) below File Type for every type, then a
//! "<Type> Options:" section with the chosen type's settings and the reference application's defaults. Each type keeps
//! its own settings while the type changes, and OK sends the chosen type's settings only.
use crate::PhotocraftApp;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

const COMPS: &str = "file.export.layerCompsToFiles";
const OPTION_PARAMS: [&str; 9] =
    ["iccProfile", "bmpBits", "tgaBits", "pngInterlaced", "transparency", "tiffCompression", "maximizeCompatibility", "encoding", "quality"];

type H = Harness<'static, Box<PhotocraftApp>>;

/// A transparent document whose comp shows a red square.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "transparent"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 10})).unwrap();
    app.run("edit.fill", json!({"color": "#FF0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layerComp.new", json!({"name": "Comp"})).unwrap();
    app.sync_views();
    let h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open(h: &mut H, dir: &str, format: &str) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, COMPS, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let dialog = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    h.run_steps(4);
    set(h, dialog, "dir", json!(dir));
    set(h, dialog, "prefix", json!("out"));
    set(h, dialog, "format", json!(format));
    dialog
}

/// Sets a field as automation (`ui.dialog.set`) does, then draws.
fn set(h: &mut H, dialog: DialogId, key: &str, v: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, key, v).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(4);
}

/// The option params OK sends to the command.
fn sent(h: &H, dialog: DialogId) -> Value {
    let form = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog).unwrap();
    let p = crate::filter_dialog::command_params(COMPS, form.fields());
    assert!(p.as_object().unwrap().keys().all(|k| !k.contains('.')), "only plain params are sent: {p}");
    Value::Object(OPTION_PARAMS.iter().filter_map(|k| p.get(*k).map(|v| ((*k).to_string(), v.clone()))).collect())
}

fn ticked(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::CheckBox, label).accesskit_node().toggled() == Some(Toggled::True)
}

fn shown(h: &H, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// Whether a section titled `title` shows: the form may draw a title's trailing colon itself.
fn section_shown(h: &H, title: &str) -> bool {
    shown(h, title) || shown(h, title.trim_end_matches(':'))
}

fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(4);
}

fn tmp() -> (tempfile::TempDir, String) {
    let t = tempfile::tempdir().unwrap();
    let s = t.path().to_string_lossy().into_owned();
    (t, s)
}

/// The one file the run wrote.
fn written(dir: &std::path::Path) -> Vec<u8> {
    let file = std::fs::read_dir(dir).unwrap().next().expect("a file was written").unwrap().path();
    std::fs::read(file).unwrap()
}

#[test]
fn include_icc_profile_is_ticked_below_file_type_for_every_type() {
    let mut h = harness();
    let (_t, dir) = tmp();
    let dialog = open(&mut h, &dir, "psd");
    for format in ["bmp", "jpg", "pdf", "psd", "tga", "tiff", "png8", "png24"] {
        set(&mut h, dialog, "format", json!(format));
        assert_eq!(h.query_all_by_label("Include ICC Profile").count(), 1, "{format}");
        assert!(ticked(&h, "Include ICC Profile"), "{format}");
        assert_eq!(sent(&h, dialog)["iccProfile"], json!(true), "{format}");
    }
    let icc = h.get_by_role_and_label(Role::CheckBox, "Include ICC Profile").rect().top();
    let format = h.query_all_by_label("File Type").chain(h.query_all_by_label("File Type:")).next().unwrap().rect().top();
    assert!(icc > format, "{icc} > {format}");
    click(&mut h, Role::CheckBox, "Include ICC Profile");
    assert_eq!(sent(&h, dialog)["iccProfile"], json!(false));
}

#[test]
fn each_file_type_shows_its_options_with_the_reference_defaults() {
    let mut h = harness();
    let (_t, dir) = tmp();
    let dialog = open(&mut h, &dir, "psd");
    let cases = [
        ("bmp", "BMP Options:", vec!["16bit", "24bit", "32bit"], json!({"bmpBits": 24, "iccProfile": true})),
        ("jpg", "JPEG Options:", vec!["Quality"], json!({"quality": 8.0, "iccProfile": true})),
        ("pdf", "PDF Options:", vec!["Encoding", "ZIP", "JPEG", "Quality"], json!({"encoding": "jpeg", "quality": 8.0, "iccProfile": true})),
        ("psd", "PSD Options:", vec!["Maximize Compatibility"], json!({"maximizeCompatibility": true, "iccProfile": true})),
        ("tga", "Targa Options:", vec!["16bit", "24bit", "32bit"], json!({"tgaBits": 24, "iccProfile": true})),
        ("tiff", "TIFF Options:", vec!["Image Compression", "Quality"], json!({"tiffCompression": "none", "iccProfile": true})),
        ("png8", "PNG-8 Options:", vec!["Transparency", "Interlaced"], json!({"transparency": true, "pngInterlaced": false, "iccProfile": true})),
        ("png24", "PNG-24 Options:", vec!["Transparency", "Interlaced"], json!({"transparency": true, "pngInterlaced": false, "iccProfile": true})),
    ];
    for (format, title, labels, defaults) in &cases {
        set(&mut h, dialog, "format", json!(format));
        assert!(section_shown(&h, title), "{format}: its section");
        for (_, other, _, _) in cases.iter().filter(|(f, ..)| f != format) {
            assert!(!section_shown(&h, other), "{format}: {other} is hidden");
        }
        for l in labels {
            assert!(shown(&h, l), "{format}: {l}");
        }
        assert_eq!(&sent(&h, dialog), defaults, "{format}");
    }
    assert!(ticked(&h, "Transparency") && !ticked(&h, "Interlaced"));
    set(&mut h, dialog, "format", json!("bmp"));
    let radio = |h: &H, l: &str| h.get_by_role_and_label(Role::RadioButton, l).accesskit_node().toggled() == Some(Toggled::True);
    assert!(radio(&h, "24bit") && !radio(&h, "16bit") && !radio(&h, "32bit"));
}

#[test]
fn each_type_keeps_its_own_options_while_the_type_changes() {
    let mut h = harness();
    let (_t, dir) = tmp();
    let dialog = open(&mut h, &dir, "tiff");
    set(&mut h, dialog, "tiff.tiffCompression", json!("lzw"));
    set(&mut h, dialog, "format", json!("bmp"));
    click(&mut h, Role::RadioButton, "32bit");
    set(&mut h, dialog, "format", json!("png8"));
    click(&mut h, Role::CheckBox, "Interlaced");
    set(&mut h, dialog, "format", json!("png24"));
    assert_eq!(sent(&h, dialog)["pngInterlaced"], json!(false), "PNG-24 has its own Interlaced");
    set(&mut h, dialog, "format", json!("tga"));
    assert_eq!(sent(&h, dialog)["tgaBits"], json!(24), "Targa has its own depth");
    for (format, key, value) in [("tiff", "tiffCompression", json!("lzw")), ("bmp", "bmpBits", json!(32)), ("png8", "pngInterlaced", json!(true))] {
        set(&mut h, dialog, "format", json!(format));
        assert_eq!(sent(&h, dialog)[key], value, "{format}");
    }
}

#[test]
fn tiff_quality_is_greyed_unless_the_compression_is_jpeg() {
    let mut h = harness();
    let (_t, dir) = tmp();
    let dialog = open(&mut h, &dir, "tiff");
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "tiff.quality", json!(5)).is_err(), "the greyed Quality takes no input");
    assert!(sent(&h, dialog).get("quality").is_none());
    // JPEG compression is greyed until the TIFF exporter writes it, so the Quality stays greyed and unsent.
    set(&mut h, dialog, "tiff.tiffCompression", json!("lzw"));
    assert_eq!(sent(&h, dialog), json!({"tiffCompression": "lzw", "iccProfile": true}));
}

/// The choices the encoders can't write yet (16-bit BMP and Targa, TIFF JPEG compression) show greyed and take no pick,
/// so OK never sends a value the command refuses.
#[test]
fn choices_the_encoders_cannot_write_are_greyed() {
    let mut h = harness();
    let (t, dir) = tmp();
    let dialog = open(&mut h, &dir, "bmp");
    let ctx = h.ctx.clone();
    for (format, key, depth) in [("bmp", "bmp.bmpBits", "bmpBits"), ("tga", "tga.tgaBits", "tgaBits")] {
        set(&mut h, dialog, "format", json!(format));
        assert!(h.get_by_role_and_label(Role::RadioButton, "16bit").accesskit_node().is_disabled(), "{format}: 16bit is greyed");
        assert!(!h.get_by_role_and_label(Role::RadioButton, "24bit").accesskit_node().is_disabled(), "{format}: 24bit takes a pick");
        assert!(!h.get_by_role_and_label(Role::RadioButton, "32bit").accesskit_node().is_disabled(), "{format}: 32bit takes a pick");
        click(&mut h, Role::RadioButton, "16bit");
        assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, key, json!("16")).is_err(), "{format}: 16 is refused");
        assert_eq!(sent(&h, dialog)[depth], json!(24), "{format}: the depth stays 24");
        set(&mut h, dialog, key, json!("32"));
        assert_eq!(sent(&h, dialog)[depth], json!(32), "{format}: 32 is taken");
    }
    set(&mut h, dialog, "format", json!("tiff"));
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "tiff.tiffCompression", json!("jpeg")).is_err(), "TIFF JPEG is refused");
    assert_eq!(sent(&h, dialog)["tiffCompression"], json!("none"));
    for kept in ["none", "lzw", "zip"] {
        set(&mut h, dialog, "tiff.tiffCompression", json!(kept));
    }
    // The Targa run with the defaults the dialog leaves writes its file.
    set(&mut h, dialog, "format", json!("tga"));
    set(&mut h, dialog, "tga.tgaBits", json!("24"));
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    assert_eq!(written(t.path())[16], 24);
}

/// A run whose file could not hold an option (PNG-8 has no interlacing writer) reports the reply's warnings with the
/// success alert; a run without warnings posts no notice.
#[test]
fn the_runs_warnings_are_reported() {
    let warned = |h: &H| h.state().ui.notices.iter().any(|n| n.lines.iter().any(|l| l.contains("without interlacing")));
    let mut h = harness();
    let (_t, dir) = tmp();
    let dialog = open(&mut h, &dir, "png8");
    h.state_mut().ui.notices.clear();
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    assert!(!warned(&h), "nothing to report");
    let (_t, dir) = tmp();
    let dialog = open(&mut h, &dir, "png8");
    click(&mut h, Role::CheckBox, "Interlaced");
    h.state_mut().ui.notices.clear();
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    assert!(warned(&h), "the PNG-8 interlacing warning is reported: {:?}", h.state().ui.notices.iter().map(|n| (&n.title, &n.lines)).collect::<Vec<_>>());
    assert!(h.state().ui.status.contains("without interlacing"), "{}", h.state().ui.status);
}

#[test]
fn the_quality_takes_0_to_12_and_keeps_its_value_for_bad_input() {
    let mut h = harness();
    let (_t, dir) = tmp();
    let dialog = open(&mut h, &dir, "jpg");
    set(&mut h, dialog, "jpg.quality", json!(0));
    assert_eq!(sent(&h, dialog)["quality"], json!(0.0));
    set(&mut h, dialog, "jpg.quality", json!(5.5));
    assert_eq!(sent(&h, dialog)["quality"], json!(5.5), "a fraction is kept");
    let ctx = h.ctx.clone();
    for bad in [json!(99), json!(-5), json!("abc")] {
        assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "jpg.quality", bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(sent(&h, dialog)["quality"], json!(5.5), "a refused value leaves the last one");
}

#[test]
fn the_options_reach_the_written_file() {
    let mut h = harness();
    // BMP at the default 24bit: 24 bits per pixel, the transparent areas white.
    let (t, dir) = tmp();
    let dialog = open(&mut h, &dir, "bmp");
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    let bmp = written(t.path());
    assert_eq!(u16::from_le_bytes([bmp[28], bmp[29]]), 24);
    // PNG-24 with Transparency off and Interlaced on: RGB without alpha, interlaced.
    let (t, dir) = tmp();
    let dialog = open(&mut h, &dir, "png24");
    click(&mut h, Role::CheckBox, "Interlaced");
    click(&mut h, Role::CheckBox, "Transparency");
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    let png = written(t.path());
    assert_eq!((png[25], png[28]), (2, 1));
    // Include ICC Profile off: no profile in the PNG.
    let (t, dir) = tmp();
    let dialog = open(&mut h, &dir, "png24");
    click(&mut h, Role::CheckBox, "Include ICC Profile");
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    assert!(!written(t.path()).windows(4).any(|w| w == b"iCCP"));
}

/// The editor of a recorded step has the command's plain params, no type rows: a PDF's quality reaches the command, and a
/// type without one sends none.
#[test]
fn a_recorded_steps_quality_is_kept_for_a_pdf() {
    use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
    let sent = |format: &str| {
        let fields = DialogFields::from_pairs([
            ("format", FieldValue::Text(format.into())),
            ("encoding", FieldValue::Text("jpeg".into())),
            ("quality", FieldValue::Number(3.0)),
        ]);
        crate::filter_dialog::command_params(COMPS, &fields)
    };
    assert_eq!(sent("pdf")["quality"].as_f64(), Some(3.0));
    assert!(sent("png24").get("quality").is_none());
}

/// Types `text` into the shown Quality row's number field and commits it with Tab; a range alert a value past an end
/// opens is closed.
fn type_quality(h: &mut H, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Quality").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_role_and_label(Role::SpinButton, "Quality").type_text(text);
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    let ctx = h.ctx.clone();
    let alerts: Vec<DialogId> = h.state().framework.dialogs.open_dialogs().into_iter().filter(|d| d.key.as_deref() == Some("alert")).map(|d| d.id).collect();
    for alert in alerts {
        crate::dialogs::cancel(h.state_mut(), &ctx, alert).unwrap();
        h.run_steps(4);
    }
}

/// CodeRabbit on #22334: typed into the field, as a person does, 99 lands on 12 and a non-number keeps the value.
#[test]
fn a_typed_quality_past_the_top_is_12_and_a_non_number_keeps_the_value() {
    let mut h = harness();
    let (_t, dir) = tmp();
    let dialog = open(&mut h, &dir, "jpg");
    type_quality(&mut h, "5");
    assert_eq!(sent(&h, dialog)["quality"], json!(5.0));
    type_quality(&mut h, "abc");
    assert_eq!(sent(&h, dialog)["quality"], json!(5.0), "a non-number keeps the value");
    type_quality(&mut h, "99");
    assert_eq!(sent(&h, dialog)["quality"], json!(12.0), "past the top lands on 12");
}

/// The editor of a recorded step (Record Again, and playback with the step's dialog on) opens on the step's own params:
/// OK runs it, and sends no option the step did not record at some default of the editor's.
#[test]
fn a_recorded_steps_editor_runs_and_sends_only_what_was_recorded() {
    for step in [json!({"format": "png24"}), json!({"format": "bmp"}), json!({"format": "bmp", "bmpBits": 32}), json!({"format": "jpeg", "quality": 3})] {
        let mut h = harness();
        h.state_mut().run("layerComp.new", json!({"name": "Other"})).unwrap();
        let first = h.state().session.active().unwrap().doc.layer_comps[0].id;
        let (t, dir) = tmp();
        let mut recorded = step.clone();
        recorded["dir"] = json!(dir);
        recorded["comps"] = json!([first]);
        let dialog = crate::panels::actions::open_recorded_editor(h.state_mut(), COMPS, &recorded).unwrap();
        h.run_steps(4);
        let form = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog).unwrap();
        let mut sent = crate::filter_dialog::command_params(COMPS, form.fields());
        // A quality comes back as a fraction.
        if let Some(quality) = sent.get("quality").and_then(Value::as_f64) {
            assert_eq!(quality, 3.0, "{step}");
            sent["quality"] = json!(3);
        }
        assert_eq!(sent, recorded, "{step}");
        crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
        h.run_steps(4);
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 1, "{step}: the recorded comp's file is written");
    }
}
