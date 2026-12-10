use super::*;

#[test]
fn unit_conversions_round_trip() {
    for ppi in [72.0, 72.27] {
        for unit in ["px", "percent", "in", "cm", "mm", "pt", "pica"] {
            let v = to_unit(1500.0, unit, 3000.0, 300.0, ppi);
            assert!((from_unit(v, unit, 3000.0, 300.0, ppi) - 1500.0).abs() < 1e-9, "{unit} at {ppi} pt/in");
        }
    }
    assert_eq!(to_unit(1500.0, "percent", 3000.0, 300.0, 72.0), 50.0);
    assert_eq!(to_unit(600.0, "in", 3000.0, 300.0, 72.0), 2.0);
    assert_eq!(human_bytes(6016.0 * 6016.0 * 4.0), "138.1M");
}

/// #5756: points and picas use the Point/Pica Size preference (Traditional is 72.27 pt/in),
/// and a dialog without the field (or with a bad one) falls back to PostScript's 72.
#[test]
fn points_and_picas_use_the_points_per_inch() {
    assert!((to_unit(72.0, "pt", 72.0, 72.0, 72.27) - 72.27).abs() < 1e-9);
    assert!((to_unit(72.0, "pica", 72.0, 72.0, 72.27) - 72.27 / 12.0).abs() < 1e-9);
    assert_eq!(to_unit(72.0, "pt", 72.0, 72.0, 72.0), 72.0);
    assert_eq!(to_unit(72.0, "pica", 72.0, 72.0, 72.0), 6.0);
    assert!((from_unit(72.27, "pt", 72.0, 72.0, 72.27) - 72.0).abs() < 1e-9);
    let mut f = Map::new();
    assert_eq!(pt_per_in(&f), 72.0);
    for bad in [json!(0.0), json!(-3.0), json!("x")] {
        f.insert("__ptPerIn".into(), bad);
        assert_eq!(pt_per_in(&f), 72.0);
    }
    f.insert("__ptPerIn".into(), json!(72.27));
    assert_eq!(pt_per_in(&f), 72.27);
}

/// #6214: `n` columns are `n × width + (n − 1) × gutter` points. Photoshop's default Column
/// Size (180 pt, 12 pt gutter) at 300 ppi: 1 column is 2.5 in (750 px), 2 are 372 pt
/// (1550 px), 3 are 564 pt (2350 px).
#[test]
fn columns_convert_both_ways() {
    let cols = (180.0, 12.0);
    for (n, px) in [(1.0, 750.0), (2.0, 1550.0), (3.0, 2350.0), (0.5, 350.0)] {
        assert!((columns_to_px(n, 300.0, 72.0, cols, false) - px).abs() < 1e-9, "{n} columns");
        assert!((px_to_columns(px, 300.0, 72.0, cols, false) - n).abs() < 1e-9, "{px} px");
    }
    // Traditional points (72.27 pt/in) and other resolutions round-trip too.
    for (ppi, res, cols) in [(72.27, 72.0, (100.0, 0.0)), (72.0, 150.0, (240.0, 18.0)), (72.0, 1.0, (1.0, 10_000.0))] {
        for n in [1.0, 2.0, 4.0, 12.0, 0.25] {
            // A relative delta under one column can be shorter than the gutter: it's zero.
            for relative in [false, true].into_iter().filter(|r| !*r || n >= 1.0) {
                let px = columns_to_px(n, res, ppi, cols, relative);
                assert!((px_to_columns(px, res, ppi, cols, relative) - n).abs() < 1e-9, "{n} at {res} ppi, {cols:?}, relative {relative}");
            }
        }
    }
    // Canvas Size's relative deltas: zero stays zero, and shrinking mirrors growing.
    assert_eq!(columns_to_px(0.0, 300.0, 72.0, cols, true), 0.0);
    assert_eq!(px_to_columns(0.0, 300.0, 72.0, cols, true), 0.0);
    assert_eq!(columns_to_px(-2.0, 300.0, 72.0, cols, true), -1550.0);
}

/// #6214: a zero, negative, NaN or missing Column Size falls back instead of dividing by zero.
#[test]
fn degenerate_column_size_does_not_panic() {
    let mut f = Map::new();
    assert_eq!(column_size(&f), (180.0, 12.0));
    for (w, g, want) in [
        (json!(0.0), json!(0.0), (180.0, 0.0)),
        (json!(-5.0), json!(-3.0), (180.0, 0.0)),
        (json!(f64::NAN), json!(f64::INFINITY), (180.0, 12.0)),
        (json!("x"), json!(null), (180.0, 12.0)),
        (json!(90.0), json!(6.0), (90.0, 6.0)),
    ] {
        f.insert("__colWidth".into(), w);
        f.insert("__colGutter".into(), g);
        let cols = column_size(&f);
        assert_eq!(cols, want);
        for px in [0.0, 1.0, 750.0, -10.0, 1e12] {
            assert!(px_to_columns(px, 300.0, 72.0, cols, false).is_finite());
            assert!(px_to_columns(px, 0.0, 72.0, cols, true).is_finite());
        }
    }
}

/// #6214: the dialogs read Column Size from the preferences; Columns is a Width-only unit and
/// picking another unit on Width leaves it.
#[test]
fn columns_unit_is_width_only_and_follows_the_preference() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.session.execute("prefs.set", json!({"path": "unitsAndRulers.columnWidth", "value": 0})).unwrap();
    app.session.execute("prefs.set", json!({"path": "unitsAndRulers.gutter", "value": 6})).unwrap();
    for command in ["image.imageSize", "image.canvasSize"] {
        let id = open(&mut app, command).unwrap();
        let f = &mut app.ui.dialog_mut(id).unwrap().fields;
        assert_eq!((f.get("__colWidth"), f.get("__colGutter")), (Some(&json!(0.0)), Some(&json!(6.0))), "{command}");
        assert_eq!(column_size(f), (180.0, 6.0), "{command}: a zero width falls back");
        f.insert("__unit".into(), json!("in"));
        set_unit(f, "width", "col");
        assert_eq!((field_unit(f, "width"), field_unit(f, "height")), ("col".to_string(), "in".to_string()), "{command}");
        set_unit(f, "height", "col");
        assert_eq!(field_unit(f, "height"), "in", "{command}: Height has no Columns");
        set_unit(f, "height", "mm");
        assert_eq!((field_unit(f, "width"), field_unit(f, "height")), ("col".to_string(), "mm".to_string()), "{command}");
        set_unit(f, "width", "pt");
        assert_eq!((field_unit(f, "width"), field_unit(f, "height")), ("pt".to_string(), "pt".to_string()), "{command}");
        // A stray shared `col` (automation) shows Height in pixels rather than as columns.
        f.insert("__unit".into(), json!("col"));
        assert_eq!(field_unit(f, "height"), "px", "{command}");
        app.ui.close_dialog(id);
    }
}

/// #6214: 2 columns typed into Image Size's Width at 300 ppi resize to 1550 px wide (the
/// default 180 pt columns with 12 pt gutters), Height following the proportions; Canvas Size
/// counts whole inches, so its 2 columns are 600 px.
#[test]
fn typed_columns_resize_the_document() {
    use egui_kittest::Harness;
    for command in ["image.imageSize", "image.canvasSize"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 1000, "height": 500, "resolution": 300})).unwrap();
        let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(|ui, app| crate::dialogs::show(app, ui.ctx()), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
        let id = open(h.state_mut(), command).unwrap();
        set_unit(&mut h.state_mut().ui.dialog_mut(id).unwrap().fields, "width", "col");
        h.run_steps(3);
        type_width(&mut h, "2");
        let f = fields(&h);
        let px = if command == "image.imageSize" { 1550.0 } else { 600.0 };
        assert!((num(&f, "width") - px).abs() < 1e-6, "{command}: {f:?}");
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        let want = if command == "image.imageSize" { photocraft_doc::Size::new(1550, 775) } else { photocraft_doc::Size::new(600, 500) };
        assert_eq!(h.state().session.active().unwrap().doc.size, want, "{command}");
    }
}

/// Canvas Size's Columns as measured in the reference application: a column is one inch at the
/// document resolution whatever Column Size says, and only whole columns count. At 300 ppi with
/// Column Size 360 pt / 24 pt: a 1001 px canvas shows as 3 columns, typed 1.5 is 2 columns
/// (600 px), and Relative +1 column adds 300 px.
#[test]
fn canvas_size_columns_are_whole_inches() {
    use egui_kittest::Harness;
    assert_eq!(canvas_px_to_columns(1001.0, 300.0), 3.0);
    assert_eq!(canvas_px_to_columns(1001.0, 72.0), 14.0);
    assert_eq!(canvas_columns_to_px(1.5, 72.0), 144.0);
    assert_eq!(canvas_columns_to_px(-1.0, 300.0), -300.0);
    assert!(canvas_px_to_columns(1000.0, 0.0).is_finite());
    for (relative, typed, want) in [(false, "1.5", 600), (true, "1", 1301)] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 1001, "height": 500, "resolution": 300})).unwrap();
        app.session.execute("prefs.set", json!({"path": "unitsAndRulers.columnWidth", "value": 360})).unwrap();
        app.session.execute("prefs.set", json!({"path": "unitsAndRulers.gutter", "value": 24})).unwrap();
        let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(|ui, app| crate::dialogs::show(app, ui.ctx()), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
        let id = open(h.state_mut(), "image.canvasSize").unwrap();
        let f = &mut h.state_mut().ui.dialog_mut(id).unwrap().fields;
        set_unit(f, "width", "col");
        if relative {
            f.insert("relative".into(), json!(true));
            f.insert("width".into(), json!(0.0));
            f.insert("height".into(), json!(0.0));
        }
        h.run_steps(3);
        type_width(&mut h, typed);
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        assert_eq!(h.state().session.active().unwrap().doc.size, photocraft_doc::Size::new(want, 500), "relative {relative}");
    }
}

#[test]
fn dialog_maps_to_engine_command() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let id = open(&mut app, "image.imageSize").unwrap();
    let d = app.ui.dialog_mut(id).unwrap();
    d.fields.insert("width".into(), json!(100));
    d.fields.insert("height".into(), json!(50));
    crate::dialogs::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.size, photocraft_doc::Size::new(100, 50));
    let id = open(&mut app, "image.canvasSize").unwrap();
    let d = app.ui.dialog_mut(id).unwrap();
    d.fields.insert("width".into(), json!(120));
    d.fields.insert("anchor".into(), json!("topLeft"));
    crate::dialogs::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.size, photocraft_doc::Size::new(120, 50));
}

/// #9260: OK with a new Width resizes a document whose own resolution is outside the range
/// the command accepts (an imported PNG's pHYs of 1 px/m is 0.0254 ppi); the dialog sends that
/// resolution back unchanged.
#[test]
fn ok_resizes_a_document_with_an_imported_resolution_out_of_range() {
    for own in [0.0254_f32, 40_000.0] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 200, "height": 100, "resolution": 72})).unwrap();
        app.session
            .edit("ppi", |doc, _| {
                doc.resolution_dpi = own;
                Ok(())
            })
            .unwrap();
        let id = open(&mut app, "image.imageSize").unwrap();
        let d = app.ui.dialog_mut(id).unwrap();
        d.fields.insert("width".into(), json!(100));
        d.fields.insert("height".into(), json!(50));
        crate::dialogs::confirm(&mut app, id).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(100, 50), own), "{own}");
    }
}

#[test]
fn alt_reset_restores_open_dimensions() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 100, "resolution": 72})).unwrap();
    let id = open(&mut app, "image.imageSize").unwrap();
    let d = app.ui.dialog_mut(id).unwrap();
    d.fields.insert("width".into(), json!(50));
    d.fields.insert("height".into(), json!(25));
    d.fields.insert("resolution".into(), json!(300));
    d.fields.insert("__constrain".into(), json!(false));
    reset(&mut d.fields);
    assert_eq!((num(&d.fields, "width"), num(&d.fields, "height"), num(&d.fields, "resolution")), (200.0, 100.0, 72.0));
    assert_eq!(d.fields.get("__constrain"), Some(&json!(true)));
    assert!(app.ui.dialogs.iter().any(|x| x.id == id), "reset leaves the dialog open");
}

#[test]
fn canvas_extension_dropdown_is_named_for_its_setting() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 100, "height": 50})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(|ui, app: &mut PhotocraftApp| crate::dialogs::show(app, ui.ctx()), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
    open(h.state_mut(), "image.canvasSize").unwrap();
    h.run_steps(3);
    let labels: Vec<String> = h.query_all_by_role(Role::ComboBox).filter_map(|n| n.accesskit_node().label()).collect();
    assert!(labels.iter().any(|label| label == "Canvas extension color:"), "{labels:?}");
    assert!(!labels.iter().any(|label| label == "Size"), "the dialog's Size label names a different field: {labels:?}");
}

/// #6019: on an Indexed Color document the dialog opens on, and offers only, Automatic and Nearest Neighbor.
#[test]
fn indexed_color_resamples_with_nearest_neighbor_only() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.session.execute("image.mode.indexedColor", json!({})).unwrap();
    for (pref, method) in [("bicubic", "nearest"), ("bicubicAutomatic", "automatic"), ("nearestNeighbor", "nearest")] {
        app.session.execute("prefs.set", json!({"path": "general.imageInterpolation", "value": pref})).unwrap();
        let id = open(&mut app, "image.imageSize").unwrap();
        let f = &app.ui.dialog_mut(id).unwrap().fields;
        assert_eq!(f.get("resample"), Some(&json!(method)), "{pref}");
        assert_eq!(f.get("__indexed"), Some(&json!(true)));
        app.ui.close_dialog(id);
    }
    // The open list offers only Automatic and Nearest Neighbor.
    use egui_kittest::{Harness, kittest::Queryable};
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(|ui, app| crate::dialogs::show(app, ui.ctx()), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
    open(h.state_mut(), "image.imageSize").unwrap();
    h.run_steps(3);
    let combo = h.query_all_by_role(egui::accesskit::Role::ComboBox).find(|n| n.value().as_deref() == Some("Nearest Neighbor (hard edges)"));
    combo.expect("the Resample list shows Nearest Neighbor").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Automatic").is_some(), "Automatic is offered");
    for gone in ["Bicubic", "Bilinear", "Lanczos", "Preserve Details"] {
        assert!(h.query_by_label_contains(gone).is_none(), "{gone} is not offered for Indexed Color");
    }
}

/// The dialog starts on Preferences › General › Image Interpolation: Bicubic Automatic opens
/// as Automatic and the others as themselves (Bicubic Sharper used to open as Lanczos).
#[test]
fn resample_follows_the_interpolation_preference() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    for (pref, method) in
        [("bicubicAutomatic", "automatic"), ("bicubicSharper", "bicubicSharper"), ("bicubicSmoother", "bicubicSmoother"), ("nearestNeighbor", "nearest")]
    {
        app.session.execute("prefs.set", json!({"path": "general.imageInterpolation", "value": pref})).unwrap();
        let id = open(&mut app, "image.imageSize").unwrap();
        let f = &app.ui.dialog_mut(id).unwrap().fields;
        assert_eq!((f.get("resample"), f.get("__resample")), (Some(&json!(method)), Some(&json!(method))), "{pref}");
        app.ui.close_dialog(id);
    }
    let id = open(&mut app, "image.imageSize").unwrap();
    let d = app.ui.dialog_mut(id).unwrap();
    d.fields.insert("width".into(), json!(50));
    d.fields.insert("height".into(), json!(25));
    crate::dialogs::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.size, photocraft_doc::Size::new(50, 25));
}

/// #441: a typed zero width showed "0 px × 1 px" while OK resized to 1×1.
#[test]
fn typed_zero_width_shows_the_applied_size() {
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(|ui, app| crate::dialogs::show(app, ui.ctx()), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
    let id = open(h.state_mut(), "image.imageSize").unwrap();
    h.run_steps(3);
    // The dialog opens on Width, selected (#2329): the typed 0 replaces the 4.
    assert!(h.query_all_by_role(Role::SpinButton).next().expect("the Width field").is_focused());
    h.event(egui::Event::Text("0".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    let f = h.state().ui.dialogs.first().map(|d| d.fields.clone()).expect("the dialog is open");
    assert_eq!((num(&f, "width"), num(&f, "height")), (1.0, 1.0), "{f:?}");
    crate::dialogs::confirm(h.state_mut(), id).unwrap();
    assert_eq!(h.state().session.active().unwrap().doc.size, photocraft_doc::Size::new(1, 1));
}

/// An Image Size dialog for a 100 x 50 px, 72 ppi document with Resample off, shown in `unit`.
fn resample_off_dialog(unit: &str) -> (egui_kittest::Harness<'static, PhotocraftApp>, u64) {
    resolution_dialog((100, 50), 72.0, unit, "none")
}

fn resolution_dialog(size: (u32, u32), resolution: f64, unit: &str, resample: &str) -> (egui_kittest::Harness<'static, PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": size.0, "height": size.1, "resolution": resolution})).unwrap();
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, app: &mut PhotocraftApp| crate::dialogs::show(app, ui.ctx()), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
    let id = open(h.state_mut(), "image.imageSize").unwrap();
    let d = h.state_mut().ui.dialog_mut(id).unwrap();
    d.fields.insert("resample".into(), json!(resample));
    d.fields.insert("__unit".into(), json!(unit));
    h.run_steps(3);
    (h, id)
}

/// #5756: points and picas follow Preferences › Units & Rulers › Point/Pica Size. With
/// Traditional (72.27 pt/in) and Resample off, 100 px typed as 72.27 pt wide is 100 ppi.
#[test]
fn traditional_point_size_drives_points_and_picas() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 100, "height": 50, "resolution": 72})).unwrap();
    app.session.execute("prefs.set", json!({"path": "unitsAndRulers.pointSize", "value": "traditional"})).unwrap();
    for command in ["image.imageSize", "image.canvasSize"] {
        let id = open(&mut app, command).unwrap();
        assert_eq!(app.ui.dialog_mut(id).unwrap().fields.get("__ptPerIn"), Some(&json!(72.27)), "{command}");
        app.ui.close_dialog(id);
    }
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, app: &mut PhotocraftApp| crate::dialogs::show(app, ui.ctx()), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
    let id = open(h.state_mut(), "image.imageSize").unwrap();
    let d = h.state_mut().ui.dialog_mut(id).unwrap();
    d.fields.insert("resample".into(), json!("none"));
    d.fields.insert("__unit".into(), json!("pt"));
    h.run_steps(3);
    type_width(&mut h, "72.27");
    let f = fields(&h);
    assert_eq!((num(&f, "width"), num(&f, "height")), (100.0, 50.0), "{f:?}");
    assert!((num(&f, "resolution") - 100.0).abs() < 1e-2, "{f:?}");
}

/// Types `text` into the Width field and leaves it with Tab.
fn type_width(h: &mut egui_kittest::Harness<'static, PhotocraftApp>, text: &str) {
    type_into(h, 0, text);
}

/// Types `text` into the `n`th number field (Width, Height, Resolution) and leaves it with Tab.
fn type_into(h: &mut egui_kittest::Harness<'static, PhotocraftApp>, n: usize, text: &str) {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    let width = h.query_all_by_role(Role::SpinButton).nth(n).map(|n| n.rect()).expect("the number field");
    h.hover_at(width.center());
    h.run_steps(1);
    h.drag_at(width.center());
    h.run_steps(1);
    h.drop_at(width.center());
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

fn fields(h: &egui_kittest::Harness<'static, PhotocraftApp>) -> Map<String, Value> {
    h.state().ui.dialogs.first().map(|d| d.fields.clone()).expect("the dialog is open")
}

/// #2393: with Resample off, a pixel Width can't be edited and the readouts keep showing the
/// pixels OK keeps (they showed "200 px × 50 px" and "39K (was 20K)").
#[test]
fn resample_off_keeps_pixel_dimensions_in_the_dialog() {
    use egui_kittest::kittest::Queryable;
    let (mut h, id) = resample_off_dialog("px");
    type_width(&mut h, "200");
    let f = fields(&h);
    assert_eq!((num(&f, "width"), num(&f, "height"), num(&f, "resolution")), (100.0, 50.0, 72.0), "{f:?}");
    assert!(h.query_by_label("100 px × 50 px").is_some(), "the Dimensions line shows the kept pixels");
    assert!(h.query_by_label_contains("20K (was 20K)").is_some(), "the Image Size estimate is unchanged");
    crate::dialogs::confirm(h.state_mut(), id).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(100, 50), 72.0));
}

/// With Resample off, a physical Width changes the resolution and keeps the pixels (Photoshop):
/// 100 px at 72 ppi is 1.39 in; 2 in wide is 50 ppi.
#[test]
fn resample_off_physical_width_changes_the_resolution() {
    let (mut h, id) = resample_off_dialog("in");
    type_width(&mut h, "2");
    let f = fields(&h);
    assert_eq!((num(&f, "width"), num(&f, "height")), (100.0, 50.0), "{f:?}");
    assert!((num(&f, "resolution") - 50.0).abs() < 1e-3, "{f:?}");
    crate::dialogs::confirm(h.state_mut(), id).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!(doc.size, photocraft_doc::Size::new(100, 50));
    assert!((doc.resolution_dpi - 50.0).abs() < 1e-3, "{}", doc.resolution_dpi);
}

/// #6979: with Resample on, a new Resolution keeps the print size in a physical unit and
/// resamples the pixels (Photoshop): 720 x 576 px at 72 ppi is 10 x 8 in, so 300 ppi is
/// 3000 x 2400 px. In pixels or percent the pixel count stays.
#[test]
fn resample_on_resolution_keeps_the_physical_size() {
    use egui_kittest::kittest::Queryable;
    for (unit, size, halved) in [
        ("in", (3000.0, 2400.0), "1440 px × 1152 px"),
        ("cm", (3000.0, 2400.0), "1440 px × 1152 px"),
        ("px", (720.0, 576.0), "720 px × 576 px"),
        ("percent", (720.0, 576.0), "720 px × 576 px"),
    ] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 720, "height": 576, "resolution": 72})).unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1400.0, 900.0))
            .build_ui_state(|ui, app: &mut PhotocraftApp| crate::dialogs::show(app, ui.ctx()), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
        let id = open(h.state_mut(), "image.imageSize").unwrap();
        let d = h.state_mut().ui.dialog_mut(id).unwrap();
        d.fields.insert("resample".into(), json!("bicubic"));
        d.fields.insert("__unit".into(), json!(unit));
        h.run_steps(3);
        type_into(&mut h, 2, "300");
        let f = fields(&h);
        assert_eq!((num(&f, "width"), num(&f, "height"), num(&f, "resolution")), (size.0, size.1, 300.0), "{unit}: {f:?}");
        type_into(&mut h, 2, "144");
        assert!(h.query_by_label(halved).is_some(), "{unit}: decreasing Resolution");
        type_into(&mut h, 2, "300");
        assert!(h.query_by_label(&format!("{} px × {} px", size.0, size.1)).is_some(), "{unit}: repeated edits use the current resolution");
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(size.0 as u32, size.1 as u32), 300.0), "{unit}");
    }
}

/// #6979 with #6214's per-field units: Width in Columns (physical) beside Height in pixels.
/// A new Resolution with Resample on keeps the print width; linked, the height follows the
/// proportions, unlinked it keeps its pixels. 372 x 300 px at 72 ppi is 2 columns (the default
/// 180 pt columns, 12 pt gutter) wide; at 300 ppi 2 columns are 1550 px.
#[test]
fn resample_on_resolution_with_width_in_columns() {
    for (constrain, size) in [(true, (1550.0, 1250.0)), (false, (1550.0, 300.0))] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 372, "height": 300, "resolution": 72})).unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1400.0, 900.0))
            .build_ui_state(|ui, app: &mut PhotocraftApp| crate::dialogs::show(app, ui.ctx()), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
        let id = open(h.state_mut(), "image.imageSize").unwrap();
        let d = h.state_mut().ui.dialog_mut(id).unwrap();
        d.fields.insert("resample".into(), json!("bicubic"));
        d.fields.insert("__unit".into(), json!("px"));
        d.fields.insert("__constrain".into(), json!(constrain));
        set_unit(&mut d.fields, "width", "col");
        h.run_steps(3);
        type_into(&mut h, 2, "300");
        let f = fields(&h);
        assert_eq!((num(&f, "width"), num(&f, "height"), num(&f, "resolution")), (size.0, size.1, 300.0), "constrain {constrain}: {f:?}");
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!(doc.size, photocraft_doc::Size::new(size.0 as u32, size.1 as u32), "constrain {constrain}");
    }
}

/// Unlinked, a Columns width past the pixel limit is bounded on its own: the untouched height
/// keeps its pixels.
#[test]
fn unlinked_columns_width_past_the_limit_keeps_the_height() {
    let (mut h, id) = resolution_dialog((1000, 1000), 72.0, "px", "bicubic");
    let d = h.state_mut().ui.dialog_mut(id).unwrap();
    d.fields.insert("__constrain".into(), json!(false));
    set_unit(&mut d.fields, "width", "col");
    h.run_steps(3);
    type_into(&mut h, 0, "30000");
    let f = fields(&h);
    assert_eq!((num(&f, "width"), num(&f, "height")), (MAX_PIXEL_DIMENSION, 1000.0), "{f:?}");
    crate::dialogs::confirm(h.state_mut(), id).unwrap();
    assert_eq!(h.state().session.active().unwrap().doc.size, photocraft_doc::Size::new(300_000, 1000));
}

/// #4162: a document wider than 30000 units in a physical unit (40000 px at 72 ppi is 40000 pt)
/// kept its size in the fields and on OK; the fields clamped it to 30000 on open, so OK with
/// no edit resized (Image Size) or cropped (Canvas Size) it.
#[test]
fn large_documents_in_physical_units_open_unchanged() {
    use egui_kittest::Harness;
    let mut wrong = Vec::new();
    for command in ["image.imageSize", "image.canvasSize"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 40000, "height": 4, "resolution": 72})).unwrap();
        let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(|ui, app| crate::dialogs::show(app, ui.ctx()), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
        let id = open(h.state_mut(), command).unwrap();
        h.state_mut().ui.dialog_mut(id).unwrap().fields.insert("__unit".into(), json!("pt"));
        h.run_steps(3);
        let f = fields(&h);
        let shown = (num(&f, "width"), num(&f, "height"));
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        let size = h.state().session.active().unwrap().doc.size;
        if shown != (40000.0, 4.0) || size != photocraft_doc::Size::new(40000, 4) {
            wrong.push(format!("{command}: fields {shown:?}, document {size:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// #2329: Image Size and Canvas Size open on Width with its value selected, as in Photoshop:
/// typing replaces it and Enter applies it.
#[test]
fn sizing_dialogs_open_on_width_selected() {
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};
    for command in ["image.imageSize", "image.canvasSize"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
        let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(|ui, app| crate::dialogs::show(app, ui.ctx()), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
        open(h.state_mut(), command).unwrap();
        h.run_steps(3);
        assert!(h.query_all_by_role(Role::SpinButton).next().expect("the Width field").is_focused(), "{command}: Width has focus");
        h.event(egui::Event::Text("50".into()));
        h.run_steps(1);
        let f = h.state().ui.dialogs.first().map(|d| d.fields.clone()).expect("the dialog is open");
        assert_eq!(num(&f, "width"), 50.0, "{command}: typing replaced the selected 200");
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert!(h.state().ui.dialogs.is_empty(), "{command}: Enter is OK");
        assert_eq!(h.state().session.active().unwrap().doc.size.width, 50, "{command}");
    }
}

#[test]
fn resolution_edit_without_resampling_keeps_pixels_in_every_unit() {
    for unit in ["px", "percent", "in"] {
        let (mut h, id) = resample_off_dialog(unit);
        type_into(&mut h, 2, "300");
        let f = fields(&h);
        assert_eq!((num(&f, "width"), num(&f, "height"), num(&f, "resolution")), (100.0, 50.0, 300.0), "{unit}");
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(100, 50), 300.0), "{unit}");
    }
}

#[test]
fn tiny_resolution_round_trip_preserves_dimensions() {
    use egui_kittest::kittest::Queryable;
    for unit in ["in", "cm"] {
        let (mut h, id) = resolution_dialog((16, 8), 300.0, unit, "nearest");
        type_into(&mut h, 2, "30");
        assert!(h.query_by_label("2 px × 1 px").is_some(), "{unit}: valid preview dimensions");
        type_into(&mut h, 2, "300");
        assert!(h.query_by_label("16 px × 8 px").is_some(), "{unit}: round trip must retain the original print size: {:?}", fields(&h));
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(16, 8), 300.0), "{unit}");
    }
}

#[test]
fn tiny_resolution_preview_matches_confirmed_minimum_size() {
    use egui_kittest::kittest::Queryable;
    for unit in ["in", "cm"] {
        let (mut h, id) = resolution_dialog((4, 2), 300.0, unit, "nearest");
        type_into(&mut h, 2, "1");
        assert!(h.query_by_label("1 px × 1 px").is_some(), "{unit}");
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(1, 1), 1.0), "{unit}");
    }
}

#[test]
fn dimension_edit_between_resolution_edits_sets_a_new_print_size() {
    use egui_kittest::kittest::Queryable;
    let (mut h, id) = resolution_dialog((16, 8), 300.0, "in", "nearest");
    type_into(&mut h, 2, "30");
    type_into(&mut h, 0, "0.2");
    assert!(h.query_by_label("6 px × 3 px").is_some());
    type_into(&mut h, 2, "300");
    assert!(h.query_by_label("60 px × 30 px").is_some());
    crate::dialogs::confirm(h.state_mut(), id).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(60, 30), 300.0));
}

#[test]
fn resolution_edits_respect_the_engine_resolution_limit() {
    // 14,400 ppi is within the engine's limit and is kept; anything above 30,000 is capped.
    for (resample, typed, resolution, expected) in [
        ("bicubic", "14400", 14_400.0, (2400, 1200)),
        ("none", "14400", 14_400.0, (12, 6)),
        ("bicubic", "40000", 30_000.0, (5000, 2500)),
        ("none", "40000", 30_000.0, (12, 6)),
    ] {
        let (mut h, id) = resolution_dialog((12, 6), 72.0, "in", resample);
        type_into(&mut h, 2, typed);
        assert_eq!(num(&fields(&h), "resolution"), resolution, "{resample} {typed}");
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(expected.0, expected.1), resolution as f32), "{resample} {typed}");
    }
}

#[test]
fn resolution_edits_respect_the_maximum_pixel_dimension() {
    use egui_kittest::kittest::Queryable;
    for (original, expected, label) in [((200_000, 1), (300_000, 2), "300000 px × 2 px"), ((1, 200_000), (2, 300_000), "2 px × 300000 px")] {
        let (mut h, id) = resolution_dialog(original, 72.0, "in", "nearest");
        type_into(&mut h, 2, "144");
        assert_eq!(num(&fields(&h), "resolution"), 108.0, "cap DPI before dimensions are clamped independently");
        assert!(h.query_by_label(label).is_some());
        type_into(&mut h, 2, "72");
        let f = fields(&h);
        assert_eq!((num(&f, "width").round(), num(&f, "height").round()), (f64::from(original.0), f64::from(original.1)));
        type_into(&mut h, 2, "144");
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(expected.0, expected.1), 108.0));
    }
}

#[test]
fn fractional_resolution_limit_survives_focus_changes() {
    use egui_kittest::kittest::Queryable;
    let (mut h, id) = resolution_dialog((200_001, 1), 72.0, "in", "nearest");
    type_into(&mut h, 2, "144");
    let limited = num(&fields(&h), "resolution");
    assert!(limited > 107.99 && limited < 108.0);
    let field = h.query_all_by_role(egui::accesskit::Role::SpinButton).nth(2).unwrap().rect();
    h.hover_at(field.center());
    h.drag_at(field.center());
    h.drop_at(field.center());
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert!(h.query_by_label("300000 px × 1 px").is_some());
    assert_eq!(num(&fields(&h), "resolution"), limited);
    crate::dialogs::confirm(h.state_mut(), id).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!(doc.size, photocraft_doc::Size::new(300_000, 1));
    assert_eq!(doc.resolution_dpi, limited as f32);
}

#[test]
fn resolution_without_resampling_is_not_limited_by_pixel_size() {
    let (mut h, id) = resolution_dialog((200_000, 1), 72.0, "px", "none");
    type_into(&mut h, 2, "144");
    assert_eq!(num(&fields(&h), "resolution"), 144.0);
    crate::dialogs::confirm(h.state_mut(), id).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(200_000, 1), 144.0));
}

#[test]
fn non_pixel_dimension_edits_respect_the_pixel_limit() {
    use egui_kittest::kittest::Queryable;
    for (unit, text) in [("percent", "200"), ("in", "5555.556"), ("cm", "14111.11"), ("mm", "141111.11"), ("pt", "400000"), ("pica", "33333.33")] {
        let (mut h, id) = resolution_dialog((200_000, 1), 72.0, unit, "nearest");
        type_width(&mut h, text);
        let f = fields(&h);
        assert!(num(&f, "width") <= MAX_PIXEL_DIMENSION, "{unit}: {f:?}");
        assert!(h.query_by_label("300000 px × 2 px").is_some(), "{unit}: {f:?}");
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        assert_eq!(h.state().session.active().unwrap().doc.size, photocraft_doc::Size::new(300_000, 2), "{unit}");
    }
}

#[test]
fn linked_dimension_edits_bound_both_axes_proportionally() {
    for (size, field) in [((200_000, 100), 1), ((100, 200_000), 0)] {
        let (mut h, id) = resolution_dialog(size, 72.0, "px", "nearest");
        type_into(&mut h, field, "200");
        let f = fields(&h);
        let expected = if field == 1 { (300_000.0, 150.0) } else { (150.0, 300_000.0) };
        assert_eq!((num(&f, "width"), num(&f, "height"), num(&f, "resolution")), (expected.0, expected.1, 72.0));
        // In pixels a new Resolution keeps the pixel count, so the pixel limit doesn't cap it.
        type_into(&mut h, 2, "144");
        assert_eq!(num(&fields(&h), "resolution"), 144.0);
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(expected.0 as u32, expected.1 as u32), 144.0));
    }
}

#[test]
fn linked_dimension_bound_keeps_fractional_edits_below_the_limit() {
    let (mut h, _) = resolution_dialog((200_000, 100), 72.0, "percent", "nearest");
    type_into(&mut h, 1, "100.25");
    let f = fields(&h);
    assert_eq!((num(&f, "width"), num(&f, "height")), (200_500.0, 100.25));
}

#[test]
fn physical_size_without_resampling_keeps_its_existing_range() {
    let (mut h, id) = resolution_dialog((200_000, 1), 72.0, "in", "none");
    type_width(&mut h, "5000");
    assert_eq!(num(&fields(&h), "resolution"), 40.0);
    crate::dialogs::confirm(h.state_mut(), id).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!((doc.size, doc.resolution_dpi), (photocraft_doc::Size::new(200_000, 1), 40.0));
}
