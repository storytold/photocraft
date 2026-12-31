//! File › Open as Smart Object… with one SVG chosen (#28429): a dialog asks for the size, resolution
//! and mode first; OK opens the document at that size, Cancel opens nothing.

use super::*;
use craft::host::{Picked, ScriptedFiles};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::ColorMode;
use photocraft_doc::LayerContent;
use std::sync::Arc;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The issue's test file: a 100 × 60 page, a red rectangle and a blue circle.
const DRAWING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60" viewBox="0 0 100 60"><rect width="50" height="60" fill="#f00"/><circle cx="75" cy="30" r="20" fill="#00f"/></svg>"##;

/// Files named `names` holding `bytes` in a fresh folder for `case`; returns their paths.
fn files(case: &str, names: &[&str], bytes: &[u8]) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("photocraft-svg-so-ui-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    names
        .iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        })
        .collect()
}

/// An app whose file pick answers with `paths`, under a harness whose passes run the dialog host.
fn harness(paths: &[String]) -> H {
    let picked = Picked::Paths(paths.iter().map(std::path::PathBuf::from).collect());
    let services = crate::Services { files: Some(Arc::new(ScriptedFiles::answering(vec![picked]))), ..Default::default() };
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    Harness::<'static, Box<PhotocraftApp>>::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 800.0))
        .build_ui_state(|ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app)
}

/// File › Open as Smart Object… from the menu, with the pick answered.
fn choose(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.openAsSmartObject", json!({})).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
}

fn dialog(h: &H) -> Option<DialogId> {
    h.state().framework.dialogs.open_dialogs().iter().find(|d| d.key.as_deref() == Some(KIND)).map(|d| d.id)
}

fn fields(h: &H) -> Value {
    let open = h.state().framework.dialogs.open_dialogs();
    open.iter().find(|d| d.key.as_deref() == Some(KIND)).and_then(|d| d.fields.clone()).expect("the dialog is open")
}

fn size(h: &H) -> (i64, i64) {
    let f = fields(h);
    (f["width"].as_i64().unwrap(), f["height"].as_i64().unwrap())
}

fn set(h: &mut H, key: &str, value: Value) {
    let (id, ctx) = (dialog(h).expect("the dialog is open"), h.ctx.clone());
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    h.run_steps(3);
}

fn alerts(h: &H) -> usize {
    h.state().framework.dialogs.open_dialogs().iter().filter(|d| d.key.as_deref() == Some("alert")).count()
}

/// One SVG chosen: the dialog shows before any document opens, with the measured first values.
#[test]
fn one_svg_asks_for_its_size_first() {
    let paths = files("asks", &["drawing.svg"], DRAWING.as_bytes());
    let mut h = harness(&paths);
    choose(&mut h);
    assert!(dialog(&h).is_some(), "the size dialog is open");
    assert!(h.state().session.documents().is_empty(), "no document before OK");
    let f = fields(&h);
    assert_eq!((f["width"].as_i64(), f["height"].as_i64(), f["resolution"].as_f64()), (Some(417), Some(250), Some(300.0)));
    assert_eq!((f["mode"].as_str(), f["antiAlias"].as_bool(), f["constrain"].as_bool()), (Some("rgb"), Some(true), Some(true)));
    for label in ["Width", "Height", "Resolution", "Mode", "Constrain Proportions"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "the {label} row");
    }
    assert!(h.get_by_label("Anti-aliased").accesskit_node().is_disabled(), "Anti-aliased is greyed until it can be turned off");
}

/// A new resolution changes the pixel size at 1/72 inch per SVG unit; with Constrain Proportions on a new width keeps
/// the drawing's proportions, and off it doesn't.
#[test]
fn the_size_follows_the_resolution_and_the_proportions() {
    let paths = files("follows", &["drawing.svg"], DRAWING.as_bytes());
    let mut h = harness(&paths);
    choose(&mut h);
    set(&mut h, "resolution", json!(144));
    assert_eq!(size(&h), (200, 120));
    set(&mut h, "resolution", json!(300));
    assert_eq!(size(&h), (417, 250));
    set(&mut h, "width", json!(500));
    assert_eq!(size(&h), (500, 300));
    set(&mut h, "height", json!(60));
    assert_eq!(size(&h), (100, 60));
    set(&mut h, "constrain", json!(false));
    set(&mut h, "width", json!(150));
    assert_eq!(size(&h), (150, 60), "unconstrained, the height stays");
    set(&mut h, "resolution", json!(600));
    assert_eq!(size(&h), (300, 120), "the size in inches stays");
}

/// OK at 144 ppi opens a 200 × 120 document at 144 ppi holding one embedded smart object, in the mode chosen.
#[test]
fn ok_opens_the_document_at_the_size_chosen() {
    let paths = files("ok", &["drawing.svg"], DRAWING.as_bytes());
    let mut h = harness(&paths);
    choose(&mut h);
    set(&mut h, "resolution", json!(144));
    set(&mut h, "mode", json!("cmyk"));
    let id = dialog(&h).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(dialog(&h).is_none());
    let docs = h.state().session.documents();
    assert_eq!(docs.len(), 1, "one document");
    let d = &docs[0].doc;
    assert_eq!((d.size.width, d.size.height, d.resolution_dpi, d.mode), (200, 120, 144.0, ColorMode::Cmyk));
    assert_eq!(d.layers.len(), 1);
    assert!(matches!(&d.layers[0].content, LayerContent::Smart(_)), "one smart object");
    assert_eq!(alerts(&h), 0);
}

/// Cancel opens nothing and shows no alert.
#[test]
fn cancel_opens_nothing() {
    let paths = files("cancel", &["drawing.svg"], DRAWING.as_bytes());
    let mut h = harness(&paths);
    choose(&mut h);
    let id = dialog(&h).unwrap();
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(dialog(&h).is_none());
    assert!(h.state().session.documents().is_empty());
    assert_eq!(alerts(&h), 0);
}

/// Files that are not SVG, and several files at once, open as before without the dialog.
#[test]
fn other_files_open_without_the_dialog() {
    let png = {
        let img = photocraft_codecs::Image::from_u8(8, 6, photocraft_codecs::ChannelLayout::Rgb, vec![200; 8 * 6 * 3]).unwrap();
        photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
    };
    let paths = files("png", &["small.png"], &png);
    let mut h = harness(&paths);
    choose(&mut h);
    assert!(dialog(&h).is_none());
    assert_eq!(h.state().session.documents().len(), 1);

    let mut paths = files("two-svg", &["a.svg", "b.svg"], DRAWING.as_bytes());
    paths.sort();
    let mut h = harness(&paths);
    choose(&mut h);
    assert!(dialog(&h).is_none(), "several files keep today's behaviour");
    let docs = h.state().session.documents();
    assert_eq!(docs.len(), 2);
    assert!(docs.iter().all(|d| (d.doc.size.width, d.doc.size.height) == (100, 60)));
}

/// `ui.dialog.open` names the dialog by its kind and the SVG's path; a file that is not an SVG is refused.
#[test]
fn the_dialog_opens_by_kind_for_an_svg_path() {
    let paths = files("kind", &["drawing.svg", "notes.txt"], DRAWING.as_bytes());
    std::fs::write(&paths[1], b"plain text").unwrap();
    let mut h = harness(&[]);
    assert!(open_path(h.state_mut(), &paths[1]).is_err());
    open_path(h.state_mut(), &paths[0]).unwrap();
    h.run_steps(3);
    assert_eq!(size(&h), (417, 250));
}

/// Review of #35165: a page of 100.4 pt keeps its exact size in inches when the dialog opens, so 1200 ppi gives the
/// 1673 px that 100.4 pt at 1200 ppi is, not 1672 from the rounded 418 px at 300 ppi.
#[test]
fn a_new_resolution_draws_the_page_at_its_own_size() {
    let mut f = fields_of((100.4, 60.0));
    assert_eq!(f.int("width"), Some(418));
    f.set("resolution", FieldValue::Number(1200.0));
    resolution_changed(&mut f);
    assert_eq!((f.int("width"), f.int("height")), (Some(1673), Some(1000)));
}

/// Review of #35165: at the 300,000 px limit both sides scale together, so Constrain Proportions keeps a 10,000:1 page
/// at 10,000:1 instead of clamping the long side alone.
#[test]
fn the_proportions_hold_at_the_size_limit() {
    let mut f = fields_of((100_000.0, 10.0));
    assert_eq!((f.int("width"), f.int("height")), (Some(300_000), Some(30)));
    f.set("width", FieldValue::Int(150_000));
    width_changed(&mut f);
    assert_eq!((f.int("width"), f.int("height")), (Some(150_000), Some(15)));
    let mut tall = fields_of((10.0, 100_000.0));
    tall.set("height", FieldValue::Int(300_000));
    height_changed(&mut tall);
    assert_eq!((tall.int("width"), tall.int("height")), (Some(30), Some(300_000)));
    tall.set("resolution", FieldValue::Number(600.0));
    resolution_changed(&mut tall);
    assert_eq!((tall.int("width"), tall.int("height")), (Some(30), Some(300_000)), "a higher resolution stays at the limit");
}

/// Review of #35165: `ui.dialog.open` of this dialog is judged as `file.openAsSmartObject` of its path before the file
/// is read, so a control client the policy refuses gets an error and no dialog.
#[test]
fn a_control_client_refused_the_open_gets_no_dialog() {
    let paths = files("authority", &["drawing.svg"], DRAWING.as_bytes());
    let mut h = harness(&[]);
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    h.state_mut().services.automation_command = Some(Box::new(move |id: &str, p: &Value| {
        seen.lock().unwrap().push((id.to_string(), p.clone()));
        Err(photocraft_engine::EngineError::Other(format!("automation command `{id}` is disabled")))
    }));
    let (_, opener) = crate::control::dialogs::KINDS.iter().find(|(kind, _)| *kind == KIND).unwrap();
    let ctx = h.ctx.clone();
    assert!(opener(h.state_mut(), &ctx, &json!({"path": paths[0]})).is_err());
    h.run_steps(3);
    assert!(dialog(&h).is_none(), "no dialog");
    assert_eq!(*asked.lock().unwrap(), [("file.openAsSmartObject".to_string(), json!({"path": paths[0]}))]);
}
