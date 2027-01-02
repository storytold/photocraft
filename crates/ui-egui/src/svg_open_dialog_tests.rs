//! #30190: Open SVG dialog defaults, linked width/height/resolution/constrain math, invalid-entry
//! alerts, non-uniform scaling, reopening already-open SVGs, entry points (.svg/.svgz), and
//! non-GUI script/automation compatibility.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::runtime::drag::OsFile;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::file_open::DropTo;
use crate::{PhotocraftApp, Services, menus};

/// Issue #30190 reference test SVG: 100 × 60 with matching viewBox, red rect (0,0..50,60) and blue
/// circle at (75,30) radius 20.
const TEST_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60" viewBox="0 0 100 60">
  <rect x="0" y="0" width="50" height="60" fill="#ff0000"/>
  <circle cx="75" cy="30" r="20" fill="#0000ff"/>
</svg>"##;

type H = Harness<'static, Box<PhotocraftApp>>;

fn unique_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("pc-svg-30190-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Minimal RFC 1952 gzip wrapper using an uncompressed deflate block (for `.svgz` test fixtures).
fn gzip_stored(data: &[u8]) -> Vec<u8> {
    assert!(data.len() <= u16::MAX as usize);
    let mut crc: u32 = 0xffff_ffff;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    crc = !crc;
    let len = data.len() as u16;
    let nlen = !len;
    let mut out = Vec::with_capacity(data.len() + 23);
    out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]);
    out.push(0x01); // final stored deflate block
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&nlen.to_le_bytes());
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

fn png_bytes(w: u32, h: u32) -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": w, "height": h, "background": "white"})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes
}

fn dropped_path(path: PathBuf) -> OsFile {
    let mut f = OsFile::default();
    f.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    f.path = Some(path);
    f
}

fn svg_app(picks: Vec<Picked>) -> Box<PhotocraftApp> {
    let services = Services {
        import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        files: Some(Arc::new(ScriptedFiles::answering(picks))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = false;
    app.use_en_us_number_region_in_raw_ui();
    app
}

fn svg_dialog(app: &PhotocraftApp) -> Option<DialogId> {
    let id = craft::ui::dialog::dialog_id(crate::svg_open_ui::KEY);
    app.framework.dialogs.stack().contains(id).then_some(id)
}

fn svg_num(app: &PhotocraftApp, key: &str) -> Option<f64> {
    let id = svg_dialog(app)?;
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id)?.fields().number(key)
}

fn svg_bool(app: &PhotocraftApp, key: &str) -> Option<bool> {
    let id = svg_dialog(app)?;
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id)?.fields().bool(key)
}

fn svg_set(app: &mut PhotocraftApp, key: &str, value: Value) {
    let id = svg_dialog(app).expect("the Open SVG dialog");
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("set {key}: {e}"));
}

fn open_harness(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

fn dismiss_alerts(h: &mut H) {
    for _ in 0..4 {
        if alerts(h).is_empty() {
            break;
        }
        h.key_press(Key::Enter);
        h.run_steps(4);
    }
    assert!(alerts(h).is_empty(), "alerts should dismiss: {:?}", alerts(h));
}

fn focus_spin(h: &mut H, prefix: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.starts_with(prefix)))
        .unwrap_or_else(|| {
            let labels: Vec<_> = h.query_all_by_role(Role::SpinButton).filter_map(|n| n.accesskit_node().label()).collect();
            panic!("missing spin button starting with {prefix:?} among {labels:?}")
        })
        .click();
    h.run_steps(2);
}

fn type_and_leave(h: &mut H, prefix: &str, text: &str) {
    focus_spin(h, prefix);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

#[test]
fn defaults_resolution_and_document_output_match_spec() {
    let dir = unique_dir("defaults");
    let path = dir.join("sample.svg");
    std::fs::write(&path, TEST_SVG).unwrap();
    let path_str = path.to_string_lossy().to_string();

    let mut app = svg_app(Vec::new());
    crate::svg_open_ui::ask(&mut app, &path_str, None).unwrap();

    // Defaults: 417 × 250 at 300 ppi, Constrain ON, Image Size 305.4K.
    assert_eq!(svg_num(&app, "width"), Some(417.0));
    assert_eq!(svg_num(&app, "height"), Some(250.0));
    assert_eq!(svg_num(&app, "resolution"), Some(300.0));
    assert_eq!(svg_bool(&app, "constrain"), Some(true));
    let id = svg_dialog(&app).unwrap();
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
    assert_eq!(crate::chrome_ui::fmt_bytes(crate::svg_open_ui::image_size_bytes(fields)), "305.4K");

    // 144 ppi -> 200 × 120; 72 ppi -> 100 × 60; back to 300 ppi -> 417 × 250.
    svg_set(&mut app, "resolution", json!(144.0));
    assert_eq!((svg_num(&app, "width"), svg_num(&app, "height")), (Some(200.0), Some(120.0)));
    svg_set(&mut app, "resolution", json!(72.0));
    assert_eq!((svg_num(&app, "width"), svg_num(&app, "height")), (Some(100.0), Some(60.0)));
    svg_set(&mut app, "resolution", json!(300.0));
    assert_eq!((svg_num(&app, "width"), svg_num(&app, "height")), (Some(417.0), Some(250.0)));

    // Confirm at 300 ppi: document gets 417 × 250 px, 300 dpi, and keeps editable shape layers.
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let doc = &app.session.active().expect("opened doc").doc;
    assert_eq!((doc.size.width, doc.size.height), (417, 250));
    assert!((doc.resolution_dpi - 300.0).abs() < 0.01, "dpi: {}", doc.resolution_dpi);
    assert_eq!(doc.layers.len(), 2, "red rect and blue circle stay separate shape layers");
    assert!(doc.layers.iter().all(|l| matches!(l.content, LayerContent::Shape(_))), "shapes stay editable shapes");

    // Reopen at 144 ppi: creates a second document at 200 × 120 px and 144 dpi.
    crate::svg_open_ui::ask(&mut app, &path_str, None).unwrap();
    assert_eq!(svg_bool(&app, "constrain"), Some(true), "Constrain Proportions is on every time");
    svg_set(&mut app, "resolution", json!(144.0));
    let id = svg_dialog(&app).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.documents().len(), 2, "reopening an SVG creates a second document");
    let doc2 = &app.session.active().expect("second doc").doc;
    assert_eq!((doc2.size.width, doc2.size.height), (200, 120));
    assert!((doc2.resolution_dpi - 144.0).abs() < 0.01, "dpi: {}", doc2.resolution_dpi);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn linked_fields_constrain_on_and_off_and_non_uniform_stretch() {
    let dir = unique_dir("linked");
    let path = dir.join("sample.svg");
    std::fs::write(&path, TEST_SVG).unwrap();
    let path_str = path.to_string_lossy().to_string();

    let mut app = svg_app(Vec::new());
    crate::svg_open_ui::ask(&mut app, &path_str, None).unwrap();

    // Constrain ON: Width 400 -> Height 240, Height 100 -> Width 167, Width 101 -> Height 61.
    svg_set(&mut app, "width", json!(400.0));
    assert_eq!(svg_num(&app, "height"), Some(240.0));
    svg_set(&mut app, "height", json!(100.0));
    assert_eq!(svg_num(&app, "width"), Some(167.0));
    svg_set(&mut app, "width", json!(101.0));
    assert_eq!(svg_num(&app, "height"), Some(61.0));

    // Changing Resolution scales a typed size too: 400 × 240 at 144 ppi -> 200 × 120 at 72, 833 × 500 at 300.
    svg_set(&mut app, "resolution", json!(144.0));
    svg_set(&mut app, "width", json!(400.0));
    assert_eq!((svg_num(&app, "width"), svg_num(&app, "height")), (Some(400.0), Some(240.0)));
    svg_set(&mut app, "resolution", json!(72.0));
    assert_eq!((svg_num(&app, "width"), svg_num(&app, "height")), (Some(200.0), Some(120.0)));
    svg_set(&mut app, "resolution", json!(300.0));
    assert_eq!((svg_num(&app, "width"), svg_num(&app, "height")), (Some(833.0), Some(500.0)));

    // Cancel and reopen fresh (417 × 250 at 300 ppi) to test Constrain OFF sequence.
    let id = svg_dialog(&app).unwrap();
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert!(app.session.documents().is_empty(), "Cancel opens nothing");

    crate::svg_open_ui::ask(&mut app, &path_str, None).unwrap();
    assert_eq!(svg_bool(&app, "constrain"), Some(true));
    svg_set(&mut app, "constrain", json!(false));
    svg_set(&mut app, "width", json!(200.0));
    assert_eq!((svg_num(&app, "width"), svg_num(&app, "height")), (Some(200.0), Some(250.0)), "Constrain OFF leaves Height at 250");

    // Going from 300 to 150 ppi halves both to 100 × 125.
    svg_set(&mut app, "resolution", json!(150.0));
    assert_eq!((svg_num(&app, "width"), svg_num(&app, "height")), (Some(100.0), Some(125.0)));

    // Turning Constrain ON again keeps Height (125) and recomputes Width (208).
    svg_set(&mut app, "constrain", json!(true));
    assert_eq!((svg_num(&app, "width"), svg_num(&app, "height")), (Some(208.0), Some(125.0)));

    // Now test non-uniform stretched document output: Constrain OFF, 200 × 250 at 300 ppi.
    svg_set(&mut app, "resolution", json!(300.0));
    svg_set(&mut app, "constrain", json!(false));
    svg_set(&mut app, "width", json!(200.0));
    svg_set(&mut app, "height", json!(250.0));
    let id = svg_dialog(&app).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let doc = &app.session.active().expect("stretched doc").doc;
    assert_eq!((doc.size.width, doc.size.height), (200, 250));
    // Red rect was 0..50 × 0..60 in 100 × 60 SVG -> stretched to 0..100 × 0..250 in 200 × 250 doc.
    let LayerContent::Shape(rect) = &doc.layers[0].content else { panic!("expected shape layer") };
    let (x0, y0, x1, y1) = rect.path.curve_bounds().expect("rect bounds");
    assert!(((x1 - x0) - 100.0).abs() < 1.0, "rect width stretched to 100, got {}", x1 - x0);
    assert!(((y1 - y0) - 250.0).abs() < 1.0, "rect height stretched to 250, got {}", y1 - y0);

    // Opening again has Constrain Proportions back ON.
    crate::svg_open_ui::ask(&mut app, &path_str, None).unwrap();
    assert_eq!(svg_bool(&app, "constrain"), Some(true));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invalid_entries_alert_and_clamp_and_escape_shows_no_alert() {
    let dir = unique_dir("invalid");
    let path = dir.join("sample.svg");
    std::fs::write(&path, TEST_SVG).unwrap();
    let path_str = path.to_string_lossy().to_string();

    let mut app = svg_app(Vec::new());
    crate::svg_open_ui::ask(&mut app, &path_str, None).unwrap();
    let mut h = open_harness(app);

    // Width 0 -> alert & clamp to 1.
    type_and_leave(&mut h, "Width", "0");
    assert!(!alerts(&h).is_empty(), "Width 0 must show an error alert");
    assert_eq!(svg_num(h.state(), "width"), Some(1.0));
    dismiss_alerts(&mut h);

    // Width 99999 -> alert & clamp to 32000.
    type_and_leave(&mut h, "Width", "99999");
    assert!(!alerts(&h).is_empty(), "Width 99999 must show an error alert");
    assert_eq!(svg_num(h.state(), "width"), Some(32_000.0));
    dismiss_alerts(&mut h);

    // Width 100.6 -> alert & round to 101 (Height follows to 61).
    type_and_leave(&mut h, "Width", "100.6");
    assert!(!alerts(&h).is_empty(), "Width 100.6 must show an error alert");
    assert_eq!(svg_num(h.state(), "width"), Some(101.0));
    assert_eq!(svg_num(h.state(), "height"), Some(61.0));
    dismiss_alerts(&mut h);

    // Empty Width -> restores previous value (101).
    focus_spin(&mut h, "Width");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
    dismiss_alerts(&mut h);
    assert_eq!(svg_num(h.state(), "width"), Some(101.0));

    // Resolution 0 -> alert & clamp to 1.
    type_and_leave(&mut h, "Resolution", "0");
    assert!(!alerts(&h).is_empty(), "Resolution 0 must show an error alert");
    assert_eq!(svg_num(h.state(), "resolution"), Some(1.0));
    dismiss_alerts(&mut h);

    // Resolution 99999 -> alert & clamp to 29999.999.
    type_and_leave(&mut h, "Resolution", "99999");
    assert!(!alerts(&h).is_empty(), "Resolution 99999 must show an error alert");
    assert!((svg_num(h.state(), "resolution").unwrap() - 29_999.999).abs() < 0.001);
    dismiss_alerts(&mut h);

    // Escape closes with no alert and opens nothing.
    focus_spin(&mut h, "Width");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("0".into()));
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(alerts(&h).is_empty(), "Escape must show no alert: {:?}", alerts(&h));
    assert!(svg_dialog(h.state()).is_none(), "Escape closes the dialog");
    assert!(h.state().session.documents().is_empty(), "Escape opens nothing");

    // Enter confirms and opens the document.
    crate::svg_open_ui::ask(h.state_mut(), &path_str, None).unwrap();
    h.run_steps(4);
    h.key_press(Key::Enter);
    h.run_steps(6);
    assert!(svg_dialog(h.state()).is_none(), "Enter confirms the dialog");
    assert_eq!(h.state().session.documents().len(), 1);
    assert_eq!((h.state().session.active().unwrap().doc.size.width, h.state().session.active().unwrap().doc.size.height), (417, 250));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn entry_points_svgz_multiple_files_unreadable_reopen_and_scripts() {
    let dir = unique_dir("entry");
    let svg1 = dir.join("one.svg");
    let svgz = dir.join("two.svgz");
    let bad = dir.join("broken.svg");
    let png = dir.join("photo.png");
    std::fs::write(&svg1, TEST_SVG).unwrap();
    std::fs::write(&svgz, gzip_stored(TEST_SVG)).unwrap();
    std::fs::write(&bad, b"not valid svg xml").unwrap();
    std::fs::write(&png, png_bytes(10, 10)).unwrap();

    let s1 = svg1.to_string_lossy().to_string();
    let s2 = svgz.to_string_lossy().to_string();
    let s_bad = bad.to_string_lossy().to_string();
    let s_png = png.to_string_lossy().to_string();

    // 1. Startup (open_paths) with .svg and .svgz when no document is open: one dialog each.
    let mut app = svg_app(Vec::new());
    let ctx = app.ctx().clone();
    app.open_paths(&[s1.clone(), s2.clone()]);
    assert!(app.session.documents().is_empty(), "startup waits for SVG dialog");
    let id1 = svg_dialog(&app).expect("dialog for first SVG");
    assert_eq!(svg_num(&app, "width"), Some(417.0));
    crate::dialogs::testing::confirm(&mut app, id1).unwrap();
    crate::svg_open_ui::pump(&mut app, &ctx);
    let id2 = svg_dialog(&app).expect("dialog for second (.svgz)");
    assert_eq!(svg_num(&app, "width"), Some(417.0));
    crate::dialogs::testing::confirm(&mut app, id2).unwrap();
    assert_eq!(app.session.documents().len(), 2);

    // 2. Non-SVG (PNG) still shows its tab instead of duplicating.
    app.open_paths(std::slice::from_ref(&s_png));
    assert_eq!(app.session.documents().len(), 3);
    app.open_paths(std::slice::from_ref(&s_png));
    assert_eq!(app.session.documents().len(), 3, "PNG re-open shows existing tab");

    // 3. Dropped .svgz on window asks with dialog.
    app.open_dropped(&ctx, vec![dropped_path(svgz.clone())], DropTo::Window);
    let id_drop = svg_dialog(&app).expect("dropped .svgz opens dialog");
    crate::dialogs::testing::cancel(&mut app, id_drop).unwrap();
    assert_eq!(app.session.documents().len(), 3, "cancelled drop opens nothing");

    // 4. Unreadable SVG shows an error and no dialog.
    app.open_paths(std::slice::from_ref(&s_bad));
    assert!(svg_dialog(&app).is_none(), "unreadable SVG shows no dialog");
    assert!(app.ui.status_error, "unreadable SVG reports an error");

    // 5. Large size (> MAX_SIDE 16384) clamps to 16384 with warning.
    let mut app_big = svg_app(Vec::new());
    crate::svg_open_ui::ask(&mut app_big, &s1, None).unwrap();
    svg_set(&mut app_big, "width", json!(20_000.0));
    assert_eq!(svg_num(&app_big, "height"), Some(12_000.0));
    let id_big = svg_dialog(&app_big).unwrap();
    crate::dialogs::testing::confirm(&mut app_big, id_big).unwrap();
    let big_doc = &app_big.session.active().expect("scaled down doc").doc;
    assert_eq!(big_doc.size.width, photocraft_io::svg::MAX_SIDE);
    assert!(app_big.ui.status.contains("16384") || !app_big.ui.notices.is_empty(), "MAX_SIDE warning surfaced");

    // 6. Script/automation (`file.open`) never waits for the dialog and keeps 100 × 60 at 72 ppi.
    let mut app_script = svg_app(Vec::new());
    let ctx_s = app_script.ctx().clone();
    menus::invoke(&mut app_script, &ctx_s, "file.open", json!({"path": s1})).unwrap();
    assert!(svg_dialog(&app_script).is_none(), "script file.open must not open dialog");
    let script_doc = &app_script.session.active().expect("script doc").doc;
    assert_eq!((script_doc.size.width, script_doc.size.height), (100, 60));
    assert!((script_doc.resolution_dpi - 72.0).abs() < 0.01);

    let _ = std::fs::remove_dir_all(&dir);
}
