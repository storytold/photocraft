//! #26705: the Preview checkbox on the Data Sets page of Image › Variables, as in the reference application. Off on
//! the first open. On, the current set is shown in the document (canvas and Layers panel read it) without a
//! history state; another set or an edited value updates it, and a pixel value left empty keeps the pixels the
//! layer shows. OK and Cancel put the document back; the box keeps its state for the next open after OK, not
//! after Cancel. A set that can't be shown (its replacement file is missing) says so in the dialog.

use std::sync::Arc;

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_doc::{Document, Layer, LayerContent, LayerId, TextLayer};
use photocraft_geom::Rect;
use photocraft_ui_egui::PhotocraftApp;
use photocraft_ui_egui::control::{ControlRequest, Reply};
use serde_json::{Value, json};

type H = Harness<'static, Box<PhotocraftApp>>;

struct Layers {
    photo: LayerId,
    badge: LayerId,
    title: LayerId,
}

/// An 8x8 blue PNG for the Pixel Replacement variable, in a folder of its own for each fixture: tests run in
/// parallel, and rewriting a shared file could hand another test a half-written one.
fn blue_png() -> String {
    blue_image(8, 8)
}

/// A blue PNG of the given size, in a folder of its own.
fn blue_image(width: u32, height: u32) -> String {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("pc-variables-data-sets-preview-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("blue.png");
    let mut src = photocraft_engine::Session::new();
    src.execute("file.new", json!({"width": width, "height": height, "background": "#0000ff"})).unwrap();
    let bytes = photocraft_io::export(&src.active().unwrap().doc, "png", &photocraft_io::ExportOptions::default()).unwrap().bytes;
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

/// The issue's test document, small: a grey pixel layer `Photo`, a hidden red `Badge` and a text layer `Title`
/// ("Old"), with a pixel, a visibility and a text variable. Sets in document order: Data Set 1 (Photo blue, Badge
/// hidden, "Alpha"), Data Set 2 (Badge shown, "Beta", no image) and Data Set 3 (an image file that doesn't exist).
fn app() -> (Box<PhotocraftApp>, Layers) {
    crate::longer_scratch_wait();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), photocraft_ui_egui::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    let (photo, badge, title) = app
        .session
        .edit("setup", |doc, _| {
            let fmt = doc.pixel_format();
            let mut photo = Layer::raster("Photo", fmt);
            photo.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 64, 48), &photocraft_raster::from_rgba(&fmt, [0.5, 0.5, 0.5, 1.0]));
            let mut badge = Layer::raster("Badge", fmt);
            badge.surface_mut().unwrap().fill_rect(Rect::new(40, 0, 60, 20), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            badge.visible = false;
            let title = Layer::new("Title", LayerContent::Text(TextLayer { text: "Old".into(), ..Default::default() }));
            let ids = (photo.id, badge.id, title.id);
            doc.layers.push(photo);
            doc.layers.push(badge);
            doc.layers.push(title);
            Ok(ids)
        })
        .unwrap();
    app.run(
        "image.variables.define",
        json!({"defs": [
            {"name": "badge", "layer": badge.0, "type": "visibility"},
            {"name": "headline", "layer": title.0, "type": "textReplacement"},
            {"name": "picture", "layer": photo.0, "type": "pixelReplacement", "method": "conform"},
        ]}),
    )
    .unwrap();
    let missing = std::env::temp_dir().join(format!("pc-variables-data-sets-preview-{}-missing", std::process::id())).join("gone.png");
    app.run(
        "image.variables.dataSets",
        json!({"dataSets": [
            {"name": "Data Set 1", "values": [
                {"variable": "badge", "kind": "visibility", "value": false},
                {"variable": "headline", "kind": "text", "value": "Alpha"},
                {"variable": "picture", "kind": "pixels", "value": blue_png()},
            ]},
            {"name": "Data Set 2", "values": [
                {"variable": "badge", "kind": "visibility", "value": true},
                {"variable": "headline", "kind": "text", "value": "Beta"},
                {"variable": "picture", "kind": "pixels", "value": ""},
            ]},
            {"name": "Data Set 3", "values": [
                {"variable": "badge", "kind": "visibility", "value": true},
                {"variable": "headline", "kind": "text", "value": "Gamma"},
                {"variable": "picture", "kind": "pixels", "value": missing.to_string_lossy()},
            ]},
        ]}),
    )
    .unwrap();
    // As opened from disk: nothing to save yet, so a preview that marks it modified shows.
    let st = app.session.active_mut().unwrap();
    st.saved_revision = st.revision;
    (app, Layers { photo, badge, title })
}

fn harness(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            photocraft_ui_egui::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

/// One control request, as a transport sends it.
fn control(h: &mut H, method: &str, params: Value) -> Value {
    let (request, _) = ControlRequest::new(method, params);
    let ctx = h.ctx.clone();
    let reply = match photocraft_ui_egui::control::handle(h.state_mut(), &ctx, &request) {
        Reply::Done(value) => value,
        _ => panic!("{method} did not answer at once"),
    };
    h.run_steps(3);
    reply
}

fn refused(reply: &Value) -> bool {
    reply.get("error").is_some() || reply["ok"] == json!(false)
}

/// Image › Variables › Data Sets… as the menu runs it, then a few frames; the dialog's id.
fn open(h: &mut H) -> String {
    let ctx = h.ctx.clone();
    let reply = photocraft_ui_egui::menus::invoke(h.state_mut(), &ctx, "image.variables.dataSets", json!({})).unwrap();
    h.run_steps(3);
    reply["dialog"].as_str().expect("the menu opens a dialog").to_string()
}

/// The dialog open on the test document, its id, and the document as it was before.
fn opened() -> (H, Layers, Arc<Document>, String) {
    let (app, layers) = app();
    let mut h = harness(app);
    let before = doc(&h);
    let id = open(&mut h);
    (h, layers, before, id)
}

fn doc(h: &H) -> Arc<Document> {
    h.state().session.active().unwrap().doc.clone()
}

/// One field of the dialog, as `ui.inspect` lists it.
fn field(h: &mut H, id: &str, name: &str) -> Value {
    let listed = control(h, "ui.inspect", json!({}));
    let dialog = listed["result"]["dialogs"].as_array().into_iter().flatten().find(|d| d["id"] == json!(id)).expect("the dialog is listed").clone();
    dialog["fields"][name].clone()
}

fn set(h: &mut H, id: &str, name: &str, value: Value) -> Value {
    control(h, "ui.dialog.set", json!({"dialog": id, "field": name, "value": value}))
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn dirty(h: &H) -> bool {
    h.state().session.active().unwrap().is_dirty()
}

/// What the Layers panel and the canvas show of the three variables: Badge visible, Title's text, and blue at
/// the middle of Photo (the replacement image is in).
fn shown(h: &H, l: &Layers) -> (bool, String, bool) {
    let d = doc(h);
    let text = match &d.layer(l.title).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        _ => panic!("not a text layer"),
    };
    let s = d.layer(l.photo).unwrap().surface().unwrap();
    let px = photocraft_raster::to_rgba(&s.format(), &s.pixel(32, 24));
    (d.layer(l.badge).unwrap().visible, text, px[2] > 0.9 && px[0] < 0.1)
}

fn click(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

#[test]
fn preview_is_off_at_first_and_shows_the_current_set_without_history() {
    let (mut h, l, before, id) = opened();
    let past = history(&h);
    assert_eq!(field(&mut h, &id, "preview"), false);
    assert_eq!(*doc(&h), *before, "off: the document is untouched");

    click(&mut h, "Preview");
    assert_eq!(field(&mut h, &id, "preview"), true);
    assert_eq!(shown(&h, &l), (false, "Alpha".into(), true), "Data Set 1 shows");
    assert_eq!(history(&h), past, "previewing adds no history state");
    assert!(!dirty(&h), "nor marks the document modified");
    assert_eq!(doc(&h).variables, before.variables, "the variables are not written");

    click(&mut h, "Preview");
    assert_eq!(*doc(&h), *before, "unticked: the document as before the dialog");
    assert_eq!(history(&h), past);
    assert!(h.state().dialog_open(), "the dialog stays open");
}

#[test]
fn preview_follows_the_current_set_and_edited_values_and_an_empty_pixel_value_keeps_the_pixels() {
    let (mut h, l, _, id) = opened();
    let past = history(&h);
    click(&mut h, "Preview");
    assert_eq!(shown(&h, &l), (false, "Alpha".into(), true));

    click(&mut h, "Next Data Set");
    assert_eq!(shown(&h, &l), (true, "Beta".into(), true), "Data Set 2, and Photo keeps the image it showed");

    // A value edited in the dialog, not saved anywhere yet.
    let mut sets = field(&mut h, &id, "dataSets");
    let headline = sets[1]["values"].as_array_mut().unwrap().iter_mut().find(|v| v["variable"] == "headline").unwrap();
    headline["value"] = json!("Edited");
    let reply = set(&mut h, &id, "dataSets", sets);
    assert!(!refused(&reply), "{reply}");
    assert_eq!(shown(&h, &l), (true, "Edited".into(), true), "the edited value shows");
    assert_eq!(history(&h), past);
    assert!(!dirty(&h));

    // Leaving the page puts the document back; the box and the preview return with the page.
    set(&mut h, &id, "page", json!("define"));
    assert_eq!(shown(&h, &l), (false, "Old".into(), false), "the Define page shows the document itself");
    set(&mut h, &id, "page", json!("dataSets"));
    assert_eq!(shown(&h, &l).1, "Edited");
}

#[test]
fn ok_and_cancel_leave_the_layers_as_before_the_dialog() {
    for way in ["OK", "Cancel"] {
        let (mut h, l, before, _) = opened();
        let past = history(&h);
        click(&mut h, "Preview");
        click(&mut h, "Next Data Set");
        assert_eq!(shown(&h, &l).1, "Beta", "{way}");
        click(&mut h, way);
        assert!(!h.state().dialog_open(), "{way}");
        assert_eq!(doc(&h).layers, before.layers, "{way}: nothing of the previewed set stays");
        if way == "Cancel" {
            assert_eq!(*doc(&h), *before);
            assert_eq!(history(&h), past);
            assert!(!dirty(&h));
        }
        h.run_steps(5);
        assert_eq!(doc(&h).layers, before.layers, "{way}: and it does not come back");
    }
}

/// Apply changes the document for real; a set only previewed after it leaves nothing behind.
#[test]
fn apply_while_previewing_applies_once_and_a_later_preview_is_reverted() {
    let (mut h, l, _, _) = opened();
    let past = history(&h);
    click(&mut h, "Preview");
    click(&mut h, "Apply");
    assert!(history(&h) > past, "Apply is a history state");
    assert_eq!(shown(&h, &l), (false, "Alpha".into(), true));
    let applied = history(&h);
    click(&mut h, "Next Data Set");
    assert_eq!(shown(&h, &l).1, "Beta");
    assert_eq!(history(&h), applied, "the preview after Apply adds none");
    click(&mut h, "Cancel");
    assert_ne!(shown(&h, &l).1, "Beta", "the set that was only previewed is gone");
    assert!(!dirty(&h), "Cancel takes back the Apply, and a document that was clean is clean again");
}

#[test]
fn preview_is_kept_for_the_next_open_after_ok_not_after_cancel() {
    let (mut h, l, _, id) = opened();
    click(&mut h, "Preview");
    assert_eq!(field(&mut h, &id, "preview"), true);
    click(&mut h, "OK");
    let id = open(&mut h);
    assert_eq!(field(&mut h, &id, "preview"), true, "on stays on after OK");
    assert_eq!(shown(&h, &l).1, "Alpha", "and the current set shows at once");

    click(&mut h, "Cancel");
    let id = open(&mut h);
    assert_eq!(field(&mut h, &id, "preview"), false, "off after Cancel");
    assert_eq!(shown(&h, &l).1, "Old");
    click(&mut h, "OK");
    let id = open(&mut h);
    assert_eq!(field(&mut h, &id, "preview"), false, "off stays off after OK");
}

#[test]
fn a_set_whose_file_cannot_be_read_says_so_and_shows_nothing_of_itself() {
    let (mut h, l, before, id) = opened();
    let past = history(&h);
    set(&mut h, &id, "cur", json!(2));
    click(&mut h, "Preview");
    assert_eq!(*doc(&h), *before, "no partial preview: neither Badge nor the text of Data Set 3");
    let problem = field(&mut h, &id, "previewError");
    let problem = problem.as_str().expect("the dialog reports why").to_string();
    assert!(h.query_by_label_contains(&problem).is_some(), "and shows it: {problem}");
    h.run_steps(5);
    assert_eq!(*doc(&h), *before, "it isn't retried into something else");
    assert_eq!(history(&h), past);

    set(&mut h, &id, "cur", json!(1));
    assert_eq!(shown(&h, &l), (true, "Beta".into(), false), "another set still previews");
    assert_eq!(field(&mut h, &id, "previewError"), Value::Null);
    assert!(h.query_by_label_contains(&problem).is_none(), "the message goes with the problem");
    click(&mut h, "Cancel");
    assert_eq!(*doc(&h), *before);
}

/// With every set deleted the box is still there and ticking it changes nothing.
#[test]
fn preview_stays_available_with_no_data_sets() {
    let (mut h, _, before, id) = opened();
    for _ in 0..3 {
        click(&mut h, "Delete");
    }
    assert_eq!(field(&mut h, &id, "dataSets"), json!([]));
    click(&mut h, "Preview");
    assert_eq!(field(&mut h, &id, "preview"), true);
    assert_eq!(*doc(&h), *before);
}

/// The box is a named check box that takes the keyboard, and `ui.dialog.set` reads and sets it; a value it
/// cannot hold is refused and changes nothing.
#[test]
fn the_box_works_by_keyboard_and_through_the_control_channel() {
    use egui::accesskit::{Role, Toggled};
    let (mut h, l, before, id) = opened();
    let node = h.get_by_role_and_label(Role::CheckBox, "Preview");
    assert_eq!(node.accesskit_node().toggled(), Some(Toggled::False));
    node.focus();
    h.run_steps(2);
    h.key_press(egui::Key::Space);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Preview").accesskit_node().toggled(), Some(Toggled::True), "Space ticks the focused box");
    assert_eq!(shown(&h, &l).1, "Alpha");

    let off = set(&mut h, &id, "preview", json!(false));
    assert!(!refused(&off), "{off}");
    assert_eq!(*doc(&h), *before);
    let on = set(&mut h, &id, "preview", json!(true));
    assert!(!refused(&on), "{on}");
    assert_eq!(shown(&h, &l).1, "Alpha");
    for odd in [json!("yes"), json!(1), Value::Null] {
        let reply = set(&mut h, &id, "preview", odd.clone());
        assert!(refused(&reply), "{odd}: {reply}");
        assert_eq!(shown(&h, &l).1, "Alpha", "{odd}: the preview stays");
    }
    let cancelled = control(&mut h, "ui.dialog.cancel", json!({"dialog": id}));
    assert!(!refused(&cancelled), "{cancelled}");
    assert_eq!(*doc(&h), *before);
}

/// The part of the desktop automation policy a data set preview meets: `image.applyDataSet` may read no file.
fn no_files(id: &str, params: &Value) -> photocraft_engine::Result<()> {
    match params.get("path").and_then(Value::as_str) {
        Some(path) if id == "image.applyDataSet" && !path.is_empty() => {
            Err(photocraft_engine::EngineError::Other("the automation policy refuses this file".into()))
        }
        _ => Ok(()),
    }
}

/// Puts the app under [`no_files`], as a session with automation folders is.
fn confine(h: &mut H) {
    let services = &mut h.state_mut().services;
    services.automation_authorize = Some(no_files);
    services.automation_command = Some(Box::new(no_files));
}

/// A dialog the control channel edited previews no file the automation policy refuses, also when the set
/// changes by a click in a later frame, outside any request. The user's own dialog previews as before.
#[test]
fn a_dialog_automation_edited_previews_no_file_its_policy_refuses() {
    let (mut h, l, before, id) = opened();
    confine(&mut h);
    set(&mut h, &id, "cur", json!(1));
    set(&mut h, &id, "preview", json!(true));
    assert_eq!(shown(&h, &l), (true, "Beta".into(), false), "a set that reads no file previews");

    click(&mut h, "Previous Data Set");
    assert_eq!(*doc(&h), *before, "Data Set 1 names a file: nothing of it shows");
    assert!(field(&mut h, &id, "previewError").is_string(), "and the dialog says why");
    click(&mut h, "Cancel");

    let (mut h, l, _, _) = opened();
    confine(&mut h);
    click(&mut h, "Preview");
    assert_eq!(shown(&h, &l), (false, "Alpha".into(), true), "a dialog only the user touched is not judged");
}

/// The same for the Apply Data Set dialog, whose preview reads the files the document's sets name.
#[test]
fn the_apply_data_set_dialog_automation_edited_previews_no_refused_file() {
    let (mut app, l) = app();
    // A set with no pixel value: the command, and so this dialog's preview, refuses an empty one until #26703.
    let no_image = json!({"name": "No Image", "values": [{"variable": "headline", "kind": "text", "value": "Delta"}]});
    app.run("image.variables.dataSets", json!({"append": true, "dataSets": [no_image]})).unwrap();
    let mut h = harness(app);
    confine(&mut h);
    let before = doc(&h);
    let ctx = h.ctx.clone();
    let reply = photocraft_ui_egui::menus::invoke(h.state_mut(), &ctx, "image.applyDataSet", json!({})).unwrap();
    h.run_steps(3);
    let id = reply["dialog"].as_str().expect("the menu opens a dialog").to_string();
    set(&mut h, &id, "index", json!(3));
    set(&mut h, &id, "preview", json!(true));
    assert_eq!(shown(&h, &l).1, "Delta", "a set that reads no file previews");
    assert_eq!(field(&mut h, &id, "previewError"), Value::Null);

    click(&mut h, "Data Set 1");
    assert_eq!(*doc(&h), *before, "Data Set 1 names a file: nothing of it shows");
    let problem = field(&mut h, &id, "previewError");
    let problem = problem.as_str().expect("the dialog reports the refusal").to_string();
    assert!(h.query_by_label_contains(&problem).is_some(), "and shows it: {problem}");
    set(&mut h, &id, "preview", json!(false));
    assert_eq!(field(&mut h, &id, "previewError"), Value::Null, "no reason without a preview");
}

/// A set's name changes nothing in the document, so typing one builds no new preview.
#[test]
fn renaming_the_set_builds_no_new_preview() {
    let (mut h, l, _, id) = opened();
    click(&mut h, "Preview");
    let previewed = doc(&h);
    let mut sets = field(&mut h, &id, "dataSets");
    sets[0]["name"] = json!("Renamed");
    let reply = set(&mut h, &id, "dataSets", sets);
    assert!(!refused(&reply), "{reply}");
    assert!(Arc::ptr_eq(&doc(&h), &previewed), "the preview that showed still shows");
    assert_eq!(shown(&h, &l).1, "Alpha");
}

/// Without a variable the page draws no Preview box, so nothing previews behind it.
#[test]
fn no_preview_runs_while_the_page_has_no_box() {
    let (mut h, _, before, id) = opened();
    set(&mut h, &id, "defs", json!([]));
    set(&mut h, &id, "preview", json!(true));
    assert!(Arc::ptr_eq(&doc(&h), &before), "the document was not swapped for a preview");
}

/// Definitions a control client writes the way `image.variables.define` also takes them preview like the
/// dialog's own spellings; one that command refuses at OK is reported, not left out of the preview.
#[test]
fn definitions_preview_as_ok_would_save_them() {
    let (mut h, l, before, id) = opened();
    let mut defs = field(&mut h, &id, "defs");
    for def in defs.as_array_mut().unwrap() {
        match def["name"].as_str() {
            Some("headline") => def["type"] = json!("text"),
            Some("picture") => {
                def["type"] = json!("pixel");
                def["method"] = json!("some other method");
            }
            _ => {}
        }
    }
    let reply = set(&mut h, &id, "defs", defs.clone());
    assert!(!refused(&reply), "{reply}");
    click(&mut h, "Preview");
    assert_eq!(shown(&h, &l), (false, "Alpha".into(), true), "the short type names and an unknown method preview");

    defs[0]["type"] = json!("no such type");
    set(&mut h, &id, "defs", defs);
    assert_eq!(*doc(&h), *before, "nothing of a set OK would refuse shows");
    assert!(field(&mut h, &id, "previewError").is_string(), "and the dialog says why");
}

/// A preview after another one places its image as a first preview does (and so as Apply does): in the layer's
/// own bounds, not in those of the image the earlier preview put there.
#[test]
fn a_later_preview_places_its_image_as_a_first_one_does() {
    let (mut h, l, _, id) = opened();
    let mut defs = field(&mut h, &id, "defs");
    defs.as_array_mut().unwrap().iter_mut().find(|d| d["name"] == "picture").unwrap()["method"] = json!("fit");
    set(&mut h, &id, "defs", defs);
    let photo = |h: &H| doc(h).layer(l.photo).unwrap().surface().unwrap().content_bounds();
    let untouched = photo(&h);

    click(&mut h, "Preview");
    let square = photo(&h);
    assert_ne!(square, untouched, "the square image fits inside the wider layer");
    let mut sets = field(&mut h, &id, "dataSets");
    let picture = sets[0]["values"].as_array_mut().unwrap().iter_mut().find(|v| v["variable"] == "picture").unwrap();
    picture["value"] = json!(blue_image(16, 8));
    set(&mut h, &id, "dataSets", sets);
    let after_another = photo(&h);
    assert_ne!(after_another, square, "the wide image shows");

    click(&mut h, "Preview");
    click(&mut h, "Preview");
    assert_eq!(after_another, photo(&h), "and sits where it does when previewed first");
}

/// A name used twice and a layer the document does not have are refused at OK, so they are in the preview: the
/// second definition's value, or the missing layer's, would otherwise be left out without a word.
#[test]
fn a_duplicate_name_or_a_missing_layer_previews_nothing_and_says_why() {
    let (mut h, l, before, id) = opened();
    click(&mut h, "Preview");
    assert_ne!(*doc(&h), *before, "the set previews");
    let defs = field(&mut h, &id, "defs");

    let mut twice = defs.clone();
    twice[1]["name"] = twice[0]["name"].clone();
    let reply = set(&mut h, &id, "defs", twice);
    assert!(!refused(&reply), "{reply}");
    assert_eq!(*doc(&h), *before, "nothing of a set with a name used twice shows");
    assert!(field(&mut h, &id, "previewError").is_string(), "and the dialog says why");

    set(&mut h, &id, "defs", defs.clone());
    assert_ne!(*doc(&h), *before, "the set previews again");
    assert!(field(&mut h, &id, "previewError").is_null());

    let mut nowhere = defs;
    let free = [l.photo, l.badge, l.title].iter().map(|id| id.0).max().unwrap() + 1000;
    nowhere[0]["layer"] = json!(free);
    let reply = set(&mut h, &id, "defs", nowhere);
    assert!(!refused(&reply), "{reply}");
    assert_eq!(*doc(&h), *before, "nothing of a set with a variable on no layer shows");
    assert!(field(&mut h, &id, "previewError").is_string(), "and the dialog says why");
}

/// A layer that keeps the image it shows (its pixel value is empty) keeps nothing else of the earlier preview:
/// hidden by a visibility variable that is then removed, it shows again, as when Preview is ticked afresh.
#[test]
fn a_layer_that_keeps_its_image_does_not_keep_a_removed_variables_visibility() {
    let (mut h, l, _, id) = opened();
    let defs = field(&mut h, &id, "defs");
    let mut with_seen = defs.clone();
    let mut seen = with_seen[0].clone();
    seen["name"] = json!("seen");
    seen["layer"] = json!(l.photo.0);
    with_seen.as_array_mut().unwrap().push(seen);
    set(&mut h, &id, "defs", with_seen);
    let mut sets = field(&mut h, &id, "dataSets");
    let values = sets[0]["values"].as_array_mut().unwrap();
    values.retain(|v| v["variable"] != "seen");
    values.iter_mut().find(|v| v["variable"] == "picture").unwrap()["value"] = json!("");
    let mut hide = values.iter().find(|v| v["variable"] == "badge").unwrap().clone();
    hide["variable"] = json!("seen");
    hide["value"] = json!(false);
    values.push(hide);
    let reply = set(&mut h, &id, "dataSets", sets);
    assert!(!refused(&reply), "{reply}");
    let visible = |h: &H| doc(h).layer(l.photo).unwrap().visible;

    click(&mut h, "Preview");
    assert!(!visible(&h), "the set hides the layer");
    set(&mut h, &id, "defs", defs);
    assert!(visible(&h), "without the variable the layer shows as the document has it");
}

/// A type layer with a pixel variable has no image to keep: with its text variable removed while a preview shows,
/// its text is the document's again, as when Preview is ticked afresh.
#[test]
fn a_type_layer_with_an_empty_pixel_value_does_not_keep_a_removed_variables_text() {
    let (mut h, l, _, id) = opened();
    let mut defs = field(&mut h, &id, "defs");
    let mut frame = defs.as_array().unwrap().iter().find(|d| d["name"] == "picture").unwrap().clone();
    frame["name"] = json!("frame");
    frame["layer"] = json!(l.title.0);
    defs.as_array_mut().unwrap().push(frame);
    set(&mut h, &id, "defs", defs.clone());
    let mut sets = field(&mut h, &id, "dataSets");
    let values = sets[0]["values"].as_array_mut().unwrap();
    values.retain(|v| v["variable"] != "frame");
    values.push(json!({"variable": "frame", "kind": "pixels", "value": ""}));
    let reply = set(&mut h, &id, "dataSets", sets);
    assert!(!refused(&reply), "{reply}");

    click(&mut h, "Preview");
    let previewed = shown(&h, &l).1;
    defs.as_array_mut().unwrap().retain(|d| d["name"] != "headline");
    set(&mut h, &id, "defs", defs);
    assert_ne!(shown(&h, &l).1, previewed, "the removed variable's text is gone");
    assert_eq!(shown(&h, &l).1, "Old", "the layer has the document's text");
}

/// A variable the document still holds for a deleted layer (an older file) goes at OK with its values, but a name a
/// definition in the dialog uses keeps them: the preview shows that definition's value, as OK then saves it.
#[test]
fn a_value_previews_under_a_name_a_deleted_layers_variable_had() {
    let (mut app, l) = app();
    app.session
        .edit("older file", |doc, _| {
            doc.remove(l.badge).unwrap();
            Ok(())
        })
        .unwrap();
    let mut h = harness(app);
    let id = open(&mut h);
    let mut defs = field(&mut h, &id, "defs");
    assert!(defs.as_array().unwrap().iter().all(|d| d["name"] != "badge"), "the deleted layer's variable is not listed");
    let mut seen = defs[0].clone();
    seen["name"] = json!("badge");
    seen["layer"] = json!(l.photo.0);
    seen["type"] = json!("visibility");
    defs.as_array_mut().unwrap().push(seen);
    set(&mut h, &id, "defs", defs);
    let mut sets = field(&mut h, &id, "dataSets");
    let values = sets[0]["values"].as_array_mut().unwrap();
    values.retain(|v| v["variable"] != "badge");
    values.push(json!({"variable": "badge", "kind": "visibility", "value": false}));
    let reply = set(&mut h, &id, "dataSets", sets);
    assert!(!refused(&reply), "{reply}");
    let visible = |h: &H| doc(h).layer(l.photo).unwrap().visible;
    assert!(visible(&h));

    click(&mut h, "Preview");
    assert!(field(&mut h, &id, "previewError").is_null());
    assert!(!visible(&h), "the value hides the layer its variable is on now");
}

/// A value OK would refuse is refused in the preview too when its name is one that goes with a deleted layer's
/// variable: the command checks every value before it drops those, so the set cannot be saved as it previews.
#[test]
fn a_malformed_value_under_a_deleted_layers_variable_previews_nothing_and_says_why() {
    let (mut app, l) = app();
    app.session
        .edit("older file", |doc, _| {
            doc.remove(l.badge).unwrap();
            Ok(())
        })
        .unwrap();
    let mut h = harness(app);
    let id = open(&mut h);
    let before = doc(&h);
    let sets = field(&mut h, &id, "dataSets");
    let mut malformed = sets.clone();
    let values = malformed[0]["values"].as_array_mut().unwrap();
    values.retain(|v| v["variable"] != "badge");
    values.push(json!({"variable": "badge", "kind": "visibility", "value": "yes"}));
    let reply = set(&mut h, &id, "dataSets", malformed);
    assert!(!refused(&reply), "{reply}");

    click(&mut h, "Preview");
    assert_eq!(*doc(&h), *before, "nothing of a set OK would refuse shows");
    assert!(field(&mut h, &id, "previewError").is_string(), "and the dialog says why");

    set(&mut h, &id, "dataSets", sets);
    assert_ne!(*doc(&h), *before, "the set as it was previews");
    assert!(field(&mut h, &id, "previewError").is_null());
}

/// Two pixel variables on one layer, one left empty: the image the other one names is placed in the layer's own
/// bounds on a later preview too, not in those of the image an earlier preview put there.
#[test]
fn a_layer_with_an_empty_and_a_named_pixel_value_takes_the_image_in_its_own_bounds() {
    let (mut h, l, _, id) = opened();
    let mut defs = field(&mut h, &id, "defs");
    let mut other = defs.as_array().unwrap().iter().find(|d| d["name"] == "picture").unwrap().clone();
    other["name"] = json!("other");
    other["method"] = json!("fit");
    defs.as_array_mut().unwrap().push(other);
    set(&mut h, &id, "defs", defs);
    let named = |h: &mut H, path: String| {
        let mut sets = field(h, &id, "dataSets");
        let values = sets[0]["values"].as_array_mut().unwrap();
        values.retain(|v| v["variable"] != "other");
        values.iter_mut().find(|v| v["variable"] == "picture").unwrap()["value"] = json!("");
        values.push(json!({"variable": "other", "kind": "pixels", "value": path}));
        let reply = set(h, &id, "dataSets", sets);
        assert!(!refused(&reply), "{reply}");
    };
    let photo = |h: &H| doc(h).layer(l.photo).unwrap().surface().unwrap().content_bounds();
    named(&mut h, blue_png());

    click(&mut h, "Preview");
    let square = photo(&h);
    named(&mut h, blue_image(16, 8));
    let after_another = photo(&h);
    assert_ne!(after_another, square, "the wide image shows");

    click(&mut h, "Preview");
    click(&mut h, "Preview");
    assert_eq!(after_another, photo(&h), "and sits where it does when previewed first");
}

/// The part of the desktop automation policy a stored Displace filter meets: its map file may not be read.
fn no_stored_map(id: &str, params: &Value) -> photocraft_engine::Result<()> {
    match params.get("mapPath").and_then(Value::as_str) {
        Some(path) if id == "filter.distort.displace" && !path.is_empty() => {
            Err(photocraft_engine::EngineError::Other("the automation policy refuses this map".into()))
        }
        _ => Ok(()),
    }
}

/// Placing an image in a smart object renders the filters stored on that layer again. In a dialog the control
/// channel edited, a stored Displace filter whose map file the policy refuses fails the preview, as it fails the
/// command; the user's own dialog previews the set.
#[test]
fn a_dialog_automation_edited_previews_no_stored_filter_file_its_policy_refuses() {
    let fixture = || {
        let (mut app, l) = app();
        let smart = app.run("layer.smartObjects.convertToSmartObject", json!({"layer": l.photo.0})).unwrap()["layer"].clone();
        app.run("filter.distort.displace", json!({"layer": smart, "horizontal": 8, "vertical": 8, "mapPath": blue_image(64, 48)})).unwrap();
        let defs = json!([
            {"name": "badge", "layer": l.badge.0, "type": "visibility"},
            {"name": "headline", "layer": l.title.0, "type": "textReplacement"},
            {"name": "picture", "layer": smart, "type": "pixelReplacement", "method": "conform"},
        ]);
        app.run("image.variables.define", json!({"defs": defs})).unwrap();
        let mut h = harness(app);
        let services = &mut h.state_mut().services;
        services.automation_authorize = Some(no_stored_map);
        services.automation_command = Some(Box::new(no_stored_map));
        let before = doc(&h);
        let id = open(&mut h);
        (h, l, before, id)
    };
    let title = |h: &H, l: &Layers| match &doc(h).layer(l.title).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        _ => panic!("not a text layer"),
    };

    let (mut h, _, before, id) = fixture();
    let reply = set(&mut h, &id, "preview", json!(true));
    assert!(!refused(&reply), "{reply}");
    assert_eq!(*doc(&h), *before, "the layer's stored filter names a refused map: nothing of the set shows");
    assert!(field(&mut h, &id, "previewError").is_string(), "and the dialog says why");
    click(&mut h, "Cancel");

    let (mut h, l, before, _) = fixture();
    click(&mut h, "Preview");
    assert_eq!(title(&h, &l), "Alpha", "a dialog only the user touched is not judged");
    assert_ne!(*doc(&h), *before);
}
