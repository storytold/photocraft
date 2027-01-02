//! A family installed while the app runs, picked from the Type tool's font menu.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::{PhotocraftApp, Services};

/// JetBrains Mono renamed to `family` in its name table (ASCII and UTF-16BE records; `family` has the same length).
fn renamed_font(family: &str) -> Vec<u8> {
    let mut bytes = photocraft_text::fonts::JETBRAINS_MONO_REGULAR.clone();
    let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
    for (from, to) in [(b"JetBrains Mono".to_vec(), family.as_bytes().to_vec()), (utf16("JetBrains Mono"), utf16(family))] {
        let mut i = 0;
        while let Some(at) = bytes[i..].windows(from.len()).position(|w| w == from) {
            bytes[i + at..i + at + to.len()].copy_from_slice(&to);
            i += at + to.len();
        }
    }
    bytes
}

/// A pointer press and release at the centre of the row labelled `label`, as a mouse click.
fn click_row(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str) {
    let at = h.get_by_role_and_label(Role::ListBoxOption, label).rect().center();
    h.hover_at(at);
    h.run();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    h.run();
}

fn layer_font(app: &PhotocraftApp) -> String {
    let st = app.session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => t.font_family.clone(),
        _ => panic!("type layer"),
    }
}

#[test]
fn a_family_installed_while_the_menu_is_open_is_picked_on_the_first_click() {
    let family = "Zetbrains Pick";
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.run("type.create", json!({"text": "Sample", "font": "Inter", "size": 18})).unwrap();
    app.ui.tool = crate::state::Tool::Type;
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        app
    });
    h.run_steps(4);
    h.query_all_by_label("Font family").next().expect("the family field").click();
    h.run();
    h.query_all_by_label("Font family").next().expect("the family field").type_text("Zetbrains");
    h.run();

    // The launcher installs the family into the store while the list is open.
    let dir = std::env::temp_dir().join(format!("photocraft-pick-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("ZetbrainsPick-Regular.ttf");
    std::fs::write(&path, renamed_font(family)).unwrap();
    let _catalog = crate::served_fonts::changing_catalog();
    photocraft_text::fonts::catalog().add_file(&path, craft::font_catalog::Source::Store, &craft::font_catalog::Limits::default()).unwrap();
    super::follow_catalog(h.state_mut());
    h.run();

    // The search lists the family's faces as "Family Style" rows (#17345).
    click_row(&mut h, &format!("{family} Regular"));
    assert_eq!(layer_font(h.state()), family);
    let _ = std::fs::remove_dir_all(&dir);
}

fn layer_text_and_rendered(app: &PhotocraftApp, id: photocraft_doc::LayerId) -> (String, Option<photocraft_raster::Surface>) {
    let doc = &app.session.active().unwrap().doc;
    let photocraft_doc::LayerContent::Text(t) = &doc.layer(id).unwrap().content else {
        panic!("not a type layer");
    };
    (t.text.clone(), t.cache.clone())
}

fn data_set_preview_harness(family: &str) -> (Harness<'static, Box<PhotocraftApp>>, photocraft_doc::LayerId, Option<photocraft_raster::Surface>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    let id = photocraft_doc::LayerId(app.run("type.create", json!({"text": "Old", "font": family, "size": 18})).unwrap()["layer"].as_u64().unwrap());
    app.run("image.variables.define", json!({"defs": [{"name": "headline", "layer": id.0, "type": "textReplacement"}]})).unwrap();
    app.run("image.variables.dataSets", json!({"dataSets": [{"name": "Set 1", "values": [{"variable": "headline", "kind": "text", "value": "Alpha"}]}]}))
        .unwrap();
    {
        let st = app.session.active_mut().unwrap();
        st.saved_revision = st.revision;
    }
    let (_, fallback_px) = layer_text_and_rendered(&app, id);
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "image.applyDataSet", json!({})).unwrap();
    h.run_steps(3);
    h.get_by_label("Preview").click();
    h.run_steps(3);
    assert_eq!(layer_text_and_rendered(h.state(), id).0, "Alpha");
    assert!(!h.state().session.active().unwrap().is_dirty());
    (h, id, fallback_px)
}

#[test]
fn font_installed_during_data_set_preview_reverts_cleanly_on_untick_and_cancel() {
    let family = "Zetbrains Inst";
    let (mut h, id, fallback_px) = data_set_preview_harness(family);

    let dir = std::env::temp_dir().join(format!("photocraft-ds-inst-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("ZetbrainsInst-Regular.ttf");
    std::fs::write(&path, renamed_font(family)).unwrap();
    {
        let _catalog = crate::served_fonts::changing_catalog();
        photocraft_text::fonts::catalog().add_file(&path, craft::font_catalog::Source::Store, &craft::font_catalog::Limits::default()).unwrap();
        super::follow_catalog(h.state_mut());
    }
    h.run_steps(3);
    assert_eq!(layer_text_and_rendered(h.state(), id).0, "Alpha");
    assert!(!h.state().session.active().unwrap().is_dirty());

    // Unticking Preview puts back the original text, still clean and redrawn with the arrived font.
    h.get_by_label("Preview").click();
    h.run_steps(3);
    let (text, refreshed_px) = layer_text_and_rendered(h.state(), id);
    assert_eq!(text, "Old");
    assert_ne!(refreshed_px, fallback_px);
    assert!(!h.state().session.active().unwrap().is_dirty());

    // Re-ticking Preview and cancelling also leaves the original document untouched.
    h.get_by_label("Preview").click();
    h.run_steps(3);
    assert_eq!(layer_text_and_rendered(h.state(), id).0, "Alpha");
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(layer_text_and_rendered(h.state(), id).0, "Old");
    assert!(!h.state().session.active().unwrap().is_dirty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A font no layer uses arrives while Preview shows a set whose replacement image can no longer be
/// read: the preview stays, as it was built, and Cancel still puts the document back.
#[test]
fn an_unrelated_font_arriving_keeps_a_preview_whose_image_is_gone() {
    let family = "Zetbrains Unrel";
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("photo.png");
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    std::fs::write(&png, photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes).unwrap();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let layer = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    app.run("image.variables.define", json!({"defs": [{"name": "photo", "layer": layer, "type": "pixelReplacement"}]})).unwrap();
    app.run(
        "image.variables.dataSets",
        json!({"dataSets": [{"name": "Set 1", "values": [{"variable": "photo", "kind": "pixels", "value": png.to_string_lossy()}]}]}),
    )
    .unwrap();
    {
        let st = app.session.active_mut().unwrap();
        st.saved_revision = st.revision;
    }
    let original = app.session.active().unwrap().doc.clone();
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "image.applyDataSet", json!({})).unwrap();
    h.run_steps(3);
    h.get_by_label("Preview").click();
    h.run_steps(3);
    assert!(crate::panels::apply_data_set_ui::previewing(h.state()), "the set is previewed");
    let previewed = h.state().session.active().unwrap().doc.clone();
    assert!(!std::sync::Arc::ptr_eq(&previewed, &original));

    std::fs::remove_file(&png).unwrap();
    {
        let _catalog = crate::served_fonts::changing_catalog();
        super::super::served_fonts::install(h.state_mut(), &ctx, vec![(family.to_string(), renamed_font(family))]);
    }
    h.run_steps(3);
    assert!(crate::panels::apply_data_set_ui::previewing(h.state()), "the arrival did not end the preview");
    assert!(std::sync::Arc::ptr_eq(&h.state().session.active().unwrap().doc, &previewed), "the canvas still shows the previewed set");
    assert!(!h.state().session.active().unwrap().is_dirty());

    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!crate::panels::apply_data_set_ui::previewing(h.state()));
    assert!(std::sync::Arc::ptr_eq(&h.state().session.active().unwrap().doc, &original), "Cancel puts the document back");
    assert!(!h.state().session.active().unwrap().is_dirty());
}

#[test]
fn served_font_arriving_during_data_set_preview_reverts_cleanly() {
    let family = "Zetbrains Srvd";
    let (mut h, id, fallback_px) = data_set_preview_harness(family);

    let ctx = h.ctx.clone();
    {
        let _catalog = crate::served_fonts::changing_catalog();
        super::super::served_fonts::install(h.state_mut(), &ctx, vec![(family.to_string(), renamed_font(family))]);
    }
    h.run_steps(3);
    assert_eq!(layer_text_and_rendered(h.state(), id).0, "Alpha");
    assert!(!h.state().session.active().unwrap().is_dirty());

    h.get_by_label("Cancel").click();
    h.run_steps(3);
    let (text, refreshed_px) = layer_text_and_rendered(h.state(), id);
    assert_eq!(text, "Old");
    assert_ne!(refreshed_px, fallback_px);
    assert!(!h.state().session.active().unwrap().is_dirty());
}
