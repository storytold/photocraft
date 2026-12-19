use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedImageSize;
use craft::ui::runtime::env::UnitKind;
use serde_json::{Value, json};

use super::*;

fn app_with(width: u32, height: u32, resolution: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": width, "height": height, "resolution": resolution})).unwrap();
    app
}

/// Opens `command` on the host and returns its id.
fn open_hosted(app: &mut PhotocraftApp, command: &str) -> DialogId {
    open(app, command).expect("a document is open")
}

/// Writes a field as `ui.dialog.set` does.
fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap_or_else(|e| panic!("{field}: {e}"));
}

/// Answers OK, which runs the command through `take`.
fn confirm_by_id(app: &mut PhotocraftApp, id: DialogId) {
    crate::dialogs::testing::confirm(app, id).unwrap();
}

fn doc_size(app: &PhotocraftApp) -> photocraft_doc::Size {
    app.session.active().unwrap().doc.size
}

/// The fields of the open Image Size `id`.
fn image_fields(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.get_by_id::<HostedImageSize>(id).expect("Image Size is open").json_fields().expect("it has fields")
}

fn unit(kind: UnitKind) -> Value {
    serde_json::to_value(kind).unwrap()
}

/// #6214: 2 columns on the Width at 300 ppi are 1550 px (the default 180 pt columns with 12 pt
/// gutters). Image Size's Height follows the proportions; Canvas Size keeps its Height.
#[test]
fn typed_columns_resize_the_document() {
    for command in ["image.imageSize", "image.canvasSize"] {
        let mut app = app_with(1000, 500, 300);
        let id = open_hosted(&mut app, command);
        set(&mut app, id, "widthUnit", unit(UnitKind::Columns));
        set(&mut app, id, "width", json!(2));
        confirm_by_id(&mut app, id);
        let want = if command == "image.imageSize" { photocraft_doc::Size::new(1550, 775) } else { photocraft_doc::Size::new(1550, 500) };
        assert_eq!(doc_size(&app), want, "{command}");
    }
}

#[test]
fn dialog_maps_to_engine_command() {
    let mut app = app_with(200, 100, 72);
    let id = open_hosted(&mut app, "image.imageSize");
    set(&mut app, id, "width", json!(100));
    set(&mut app, id, "height", json!(50));
    confirm_by_id(&mut app, id);
    assert_eq!(doc_size(&app), photocraft_doc::Size::new(100, 50));
    let id = open_hosted(&mut app, "image.canvasSize");
    set(&mut app, id, "width", json!(120));
    set(&mut app, id, "anchor", serde_json::to_value(craft::behavior::Anchor9::TopLeft).unwrap());
    confirm_by_id(&mut app, id);
    assert_eq!(doc_size(&app), photocraft_doc::Size::new(120, 50));
}

/// #9260: OK with a new Width resizes a document whose own resolution is outside the range the
/// dialog accepts (an imported PNG's pHYs of 1 px/m is 0.0254 ppi); the document keeps it.
#[test]
fn ok_resizes_a_document_with_an_imported_resolution_out_of_range() {
    for own in [0.0254_f32, 40_000.0] {
        let mut app = app_with(200, 100, 72);
        app.session
            .edit("ppi", |doc, _| {
                doc.resolution_dpi = own;
                Ok(())
            })
            .unwrap();
        let id = open_hosted(&mut app, "image.imageSize");
        set(&mut app, id, "width", json!(100));
        set(&mut app, id, "height", json!(50));
        confirm_by_id(&mut app, id);
        let doc = &app.session.active().unwrap().doc;
        assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(100, 50), own), "{own}");
    }
}

/// #6019 and the Image Interpolation preference: the dialog opens on the preference's method; an
/// Indexed Color document keeps Automatic, turns any other into Nearest Neighbor and offers only those two.
#[test]
fn indexed_color_resamples_with_nearest_neighbor_only() {
    let method = |m: Resample| serde_json::to_value(m).unwrap();
    let ctx_of = |app: &PhotocraftApp| app.ctx().clone();

    let mut app = app_with(200, 100, 72);
    for (pref, want) in [
        ("bicubicAutomatic", Resample::Automatic),
        ("bicubicSharper", Resample::BicubicSharper),
        ("bicubicSmoother", Resample::BicubicSmoother),
        ("nearestNeighbor", Resample::NearestNeighbor),
    ] {
        app.session.execute("prefs.set", json!({"path": "general.imageInterpolation", "value": pref})).unwrap();
        let id = open_hosted(&mut app, "image.imageSize");
        assert_eq!(image_fields(&app, id)["resample"], method(want), "{pref}");
        let ctx = ctx_of(&app);
        app.framework.dialogs.cancel_by_id(&ctx, id);
    }

    app.session.execute("image.mode.indexedColor", json!({})).unwrap();
    for (pref, want) in [("bicubic", Resample::NearestNeighbor), ("bicubicAutomatic", Resample::Automatic), ("nearestNeighbor", Resample::NearestNeighbor)] {
        app.session.execute("prefs.set", json!({"path": "general.imageInterpolation", "value": pref})).unwrap();
        let id = open_hosted(&mut app, "image.imageSize");
        assert_eq!(image_fields(&app, id)["resample"], method(want), "{pref}");
        let ctx = ctx_of(&app);
        assert!(app.framework.dialogs.set_json_field(&ctx, id, "resample", method(Resample::Bicubic)).is_err(), "{pref}: Bicubic is not offered");
        assert!(app.framework.dialogs.set_json_field(&ctx, id, "resample", method(Resample::Automatic)).is_ok(), "{pref}: Automatic is offered");
        app.framework.dialogs.cancel_by_id(&ctx, id);
    }
}

/// #5756: points follow Preferences › Units & Rulers › Point/Pica Size. With Traditional (72.27 pt/in)
/// and Resample off, 100 px typed as 72.27 pt wide is 100 ppi.
#[test]
fn traditional_point_size_drives_points_and_picas() {
    let mut app = app_with(100, 50, 72);
    app.session.execute("prefs.set", json!({"path": "unitsAndRulers.pointSize", "value": "traditional"})).unwrap();
    let id = open_hosted(&mut app, "image.imageSize");
    set(&mut app, id, "resample", Value::Null);
    set(&mut app, id, "unit", unit(UnitKind::Points));
    set(&mut app, id, "width", json!(72.27));
    confirm_by_id(&mut app, id);
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.size, photocraft_doc::Size::new(100, 50));
    assert!((doc.resolution_dpi - 100.0).abs() < 1e-2, "{}", doc.resolution_dpi);
}

/// #4162: a document wider than 30000 units in a physical unit (40000 px at 72 ppi is 40000 pt)
/// keeps its size on OK with no edit.
#[test]
fn large_documents_in_physical_units_open_unchanged() {
    for command in ["image.imageSize", "image.canvasSize"] {
        let mut app = app_with(40000, 4, 72);
        let id = open_hosted(&mut app, command);
        set(&mut app, id, "unit", unit(UnitKind::Points));
        confirm_by_id(&mut app, id);
        assert_eq!(doc_size(&app), photocraft_doc::Size::new(40000, 4), "{command}");
    }
}

/// #14768: Image Size's readout counts the flat image: the mode's colour channels at the document's depth, no alpha;
/// Indexed one index byte and Bitmap one bit, though both are stored expanded.
#[test]
fn the_image_size_readout_counts_the_flat_image() {
    let bpp = |new: Value, commands: &[&str]| {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", new).unwrap();
        for c in commands {
            s.execute(c, json!({})).unwrap();
        }
        flat_bytes_per_pixel(&s.active().unwrap().doc)
    };
    assert_eq!(bpp(json!({"width": 4, "height": 4}), &[]), 3.0, "RGB 8 bit, no alpha");
    assert_eq!(bpp(json!({"width": 4, "height": 4, "depth": 16}), &[]), 6.0);
    assert_eq!(bpp(json!({"width": 4, "height": 4, "depth": 32}), &[]), 12.0);
    assert_eq!(bpp(json!({"width": 4, "height": 4, "mode": "cmyk"}), &[]), 4.0);
    assert_eq!(bpp(json!({"width": 4, "height": 4, "mode": "gray"}), &[]), 1.0);
    assert_eq!(bpp(json!({"width": 4, "height": 4, "mode": "lab"}), &[]), 3.0);
    assert_eq!(bpp(json!({"width": 4, "height": 4}), &["image.mode.indexedColor"]), 1.0);
    assert_eq!(bpp(json!({"width": 4, "height": 4}), &["image.mode.grayscale", "image.mode.bitmap"]), 1.0 / 8.0);
}

/// #15483: Image Size on a 1600 x 1000 px document, opened as the menu opens it and drawn in the whole app, shows its
/// Width and Height with their values and the Pixels unit; editing the Width with Constrain on moves the Height.
#[test]
fn image_size_draws_width_and_height_with_values_and_unit() {
    use egui::vec2;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(8).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 1600, "height": 1000, "resolution": 72})).unwrap();
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(4);
    open(h.state_mut(), "image.imageSize").expect("a document is open");
    h.run_steps(6);

    let value_of = |h: &Harness<'_, Box<PhotocraftApp>>, label: &str| -> Vec<String> {
        h.query_all_by_label(label).filter_map(|n| n.accesskit_node().value().map(|v| v.to_string())).collect()
    };
    for (label, want) in [("Width", "1600"), ("Height", "1000"), ("Resolution", "72")] {
        let shown = value_of(&h, label);
        assert!(shown.iter().any(|v| v == want), "{label} shows {want}: {shown:?}");
    }
    for unit in ["Width unit", "Height unit"] {
        let shown = value_of(&h, unit);
        assert!(shown.iter().any(|v| v == "Pixels"), "the {unit} select shows Pixels: {shown:?}");
    }

    let width = h.query_all_by_label("Width").find(|n| n.accesskit_node().value().is_some()).expect("the Width field");
    width.click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.get_all_by_label("Width").find(|n| n.accesskit_node().value().is_some()).expect("the Width field").type_text("800");
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert!(value_of(&h, "Width").iter().any(|v| v == "800"), "Width: {:?}", value_of(&h, "Width"));
    assert!(value_of(&h, "Height").iter().any(|v| v == "500"), "Height follows: {:?}", value_of(&h, "Height"));
}

#[test]
fn menu_image_size_leaves_fields_unfocused_until_tab() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 200, "height": 100, "resolution": 72})).unwrap();
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default())
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "image.imageSize", json!({})).unwrap();
    h.run_steps(4);
    let id = h.state().framework.dialogs.stack().top().expect("Image Size opened");
    for role in [Role::SpinButton, Role::TextInput] {
        assert!(!h.query_all_by_role(role).any(|node| node.is_focused()), "no field starts focused");
    }
    h.event(egui::Event::Text("5".into()));
    h.run_steps(2);
    assert_eq!(image_fields(h.state(), id)["width"].as_f64(), Some(200.0));

    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert!(h.query_all_by_role(Role::Button).any(|node| node.is_focused()) || h.query_all_by_role(Role::SpinButton).any(|node| node.is_focused()));
    set(h.state_mut(), id, "width", json!(150));
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().framework.dialogs.get_by_id::<HostedImageSize>(id).is_none());
    assert_eq!(doc_size(h.state()).width, 200);

    crate::menus::invoke(h.state_mut(), &ctx, "image.imageSize", json!({})).unwrap();
    h.run_steps(3);
    set(h.state_mut(), id, "width", json!(160));
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().framework.dialogs.get_by_id::<HostedImageSize>(id).is_none());
    assert_eq!(doc_size(h.state()).width, 160);

    open_with(h.state_mut(), "image.imageSize", &json!({"width": 200})).expect("the recorded action can show Image Size");
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Width").is_focused(), "recorded actions open on Width");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);

    crate::menus::invoke(h.state_mut(), &ctx, "image.canvasSize", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Width").is_focused(), "Canvas Size keeps its initial Width focus");
}

/// Records Image Size with `edit` on a 400 x 200 px image and plays the action on a 100 x 300 px one.
fn play_recorded_on_portrait(edit: impl Fn(&mut PhotocraftApp, DialogId)) -> photocraft_doc::Size {
    let mut app = app_with(400, 200, 72);
    app.run("actions.record", json!({"name": "Resize"})).unwrap();
    let id = open_hosted(&mut app, "image.imageSize");
    edit(&mut app, id);
    confirm_by_id(&mut app, id);
    app.run("actions.stop", json!({})).unwrap();
    app.session.execute("file.new", json!({"width": 100, "height": 300, "resolution": 72})).unwrap();
    app.run("actions.play", json!({"action": "Resize"})).unwrap();
    doc_size(&app)
}

/// #11722, #15451, #11721: with Constrain Proportions on, a recorded Image Size keeps what was typed, so played on an
/// image of another orientation it keeps that image's proportions instead of forcing the recording image's size.
#[test]
fn a_recorded_image_size_keeps_each_images_proportions() {
    let portrait = |size: photocraft_doc::Size| (f64::from(size.height) / f64::from(size.width) - 3.0).abs() < 0.05;
    let width = play_recorded_on_portrait(|app, id| set(app, id, "width", json!(200)));
    assert!(portrait(width) && width.width == 200, "a typed width alone: {width:?}");
    let height = play_recorded_on_portrait(|app, id| set(app, id, "height", json!(150)));
    assert!(portrait(height) && height.height == 150, "a typed height alone: {height:?}");
    let percent = play_recorded_on_portrait(|app, id| {
        set(app, id, "unit", unit(UnitKind::Percent));
        set(app, id, "width", json!(50));
    });
    assert!(portrait(percent) && percent.width == 50, "a percentage scales the other image: {percent:?}");
    let resolution = play_recorded_on_portrait(|app, id| {
        set(app, id, "unit", unit(UnitKind::Pixels));
        set(app, id, "resolution", json!(96));
    });
    assert_eq!(resolution, photocraft_doc::Size::new(100, 300), "a new resolution alone keeps the pixels");
    let print = play_recorded_on_portrait(|app, id| {
        set(app, id, "unit", unit(UnitKind::Inches));
        set(app, id, "resolution", json!(144));
    });
    assert_eq!(print, photocraft_doc::Size::new(200, 600), "the pixels follow the resolution in a physical unit");
    // Unlinked sides are a fixed size, as before.
    let fixed = play_recorded_on_portrait(|app, id| {
        set(app, id, "constrain", json!(false));
        set(app, id, "width", json!(200));
    });
    assert_eq!(fixed, photocraft_doc::Size::new(200, 200), "unlinked sides record both");
}

/// A recorded step reopened with its dialog (Record Again, a step played with its dialog) and confirmed unchanged
/// records the same kind of step: played on a landscape image, one side keeps its proportions, a percentage scales it,
/// both sides stay fixed, a print-size step follows the resolution, also reopened on an image already at that
/// resolution, and a resolution alone keeps the pixels though the ruler unit is a physical one.
#[test]
fn a_reopened_step_records_the_same_kind_of_step() {
    for (params, dpi, want) in [
        (json!({"width": 200, "resample": "bicubic"}), 72, (200, 67)),
        (json!({"percent": 50, "resample": "bicubic"}), 72, (150, 50)),
        (json!({"width": 200, "height": 100, "resample": "bicubic"}), 72, (200, 100)),
        (json!({"width": 100, "height": 300, "resample": "bicubic"}), 72, (100, 300)),
        (json!({"width": 100, "percent": 100, "resample": "bicubic"}), 72, (100, 300)),
        (json!({"resolution": 144, "keepPrintSize": true, "resample": "bicubic"}), 72, (600, 200)),
        (json!({"resolution": 144, "keepPrintSize": true, "resample": "bicubic"}), 144, (600, 200)),
        (json!({"resolution": 144, "resample": "bicubic"}), 72, (300, 100)),
    ] {
        let mut app = app_with(100, 300, dpi);
        app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "inches"})).unwrap();
        app.run("actions.record", json!({"name": "Again"})).unwrap();
        let id = open_with(&mut app, "image.imageSize", &params).expect("a document is open");
        confirm_by_id(&mut app, id);
        app.run("actions.stop", json!({})).unwrap();
        app.session.execute("file.new", json!({"width": 300, "height": 100, "resolution": 72})).unwrap();
        app.run("actions.play", json!({"action": "Again"})).unwrap();
        assert_eq!(doc_size(&app), photocraft_doc::Size::new(want.0, want.1), "{params} at {dpi} ppi");
    }
}

/// A new resolution alone, recorded with Resample on, is a step an action file can state: saving the action keeps it.
#[test]
fn a_recorded_resolution_alone_saves_to_an_action_file() {
    let mut app = app_with(400, 200, 72);
    app.run("actions.record", json!({"name": "Resolution"})).unwrap();
    let id = open_hosted(&mut app, "image.imageSize");
    set(&mut app, id, "unit", unit(UnitKind::Pixels));
    set(&mut app, id, "resolution", json!(96));
    confirm_by_id(&mut app, id);
    app.run("actions.stop", json!({})).unwrap();
    let saved = app.run("actions.save", json!({"action": "Resolution"})).expect("the action saves");
    assert_eq!(saved["skipped"], json!([]), "no step is left out");
    assert_eq!(doc_size(&app), photocraft_doc::Size::new(400, 200), "the pixels stay");
}

/// A percentage typed into one side of a narrow image: the size the fields show is the size OK runs, and both are
/// that percentage of each side (CodeRabbit on #24996).
#[test]
fn a_typed_percentage_shows_what_ok_runs() {
    for field in ["width", "height"] {
        let mut app = app_with(100, 10_000, 72);
        let id = open_hosted(&mut app, "image.imageSize");
        set(&mut app, id, "unit", unit(UnitKind::Percent));
        set(&mut app, id, field, json!(1.5));
        let fields = image_fields(&app, id);
        // The fields show percentages of the pixels the dialog holds.
        let shown = |key: &str, side: f64| (fields[key].as_f64().unwrap_or(f64::NAN) * side / 100.0).round() as u32;
        let shown = photocraft_doc::Size::new(shown("width", 100.0), shown("height", 10_000.0));
        confirm_by_id(&mut app, id);
        assert_eq!(doc_size(&app), shown, "{field}: OK runs the size the dialog shows: {fields}");
        assert_eq!(shown, photocraft_doc::Size::new(2, 150), "{field}: 1.5 % of each side");
    }
}
