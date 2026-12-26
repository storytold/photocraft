use super::*;
use craft::cms::Builtin;
use egui::accesskit::{Role, Toggled};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::{Color, SampleType, Size};
use std::{cell::RefCell, rc::Rc};

const CONVERT: &str = "Convert to sRGB";
const EMBED: &str = "Embed Color Profile";
type Writes = Rc<RefCell<Vec<Vec<u8>>>>;

fn harness() -> (Harness<'static, Box<PhotocraftApp>>, Writes) {
    let writes = Writes::default();
    let captured = writes.clone();
    let files = std::sync::Arc::new(craft::host::ScriptedFiles::answering([
        craft::host::Picked::Paths(vec!["converted.png".into()]),
        craft::host::Picked::Paths(vec!["original.png".into()]),
    ]));
    let services = crate::Services {
        files: Some(files),
        export: Some(Box::new(|doc, path, settings| {
            photocraft_io::export(doc, path, &settings.io_options()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())
        })),
        write: Some(Box::new(move |_, bytes| {
            captured.borrow_mut().push(bytes.to_vec());
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let mut doc = Document::with_background("Wide gamut", Size::new(200, 150), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let blue = [30.0 / 255.0, 30.0 / 255.0, 200.0 / 255.0, 1.0];
    let surface = doc.layers[0].surface_mut().unwrap();
    surface.fill_rect(photocraft_geom::Rect::new(50, 25, 150, 125), &photocraft_raster::from_rgba(&surface.format(), blue));
    doc.icc_profile = Some(Builtin::AdobeRgbCompat.profile().to_bytes());
    app.session.add_document(doc, None);
    // The dialog host and the file service's answers, as a frame of the app runs them, without its panels and canvas.
    let h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1100.0, 800.0)).with_max_steps(64).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.poll_file_dialog();
            crate::dialogs::run(app, ui);
        },
        app,
    );
    (h, writes)
}

fn checkbox(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> Toggled {
    h.get_by_role_and_label(Role::CheckBox, label).accesskit_node().toggled().unwrap()
}

fn click(h: &mut Harness<'_, Box<PhotocraftApp>>, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(6);
}

fn open_dialog(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(6);
}

fn verify_png(bytes: &[u8], want: [u8; 3], tolerance: u8, embedded: bool) {
    let doc = photocraft_io::import("out.png", bytes).unwrap().document;
    let pixel = doc.layers[0].surface().unwrap().rgba(100, 75);
    for (channel, (got, want)) in pixel.into_iter().zip(want).enumerate() {
        let got = (got * 255.0).round() as u8;
        assert!(got.abs_diff(want) <= tolerance, "channel {channel}: expected {want} ± {tolerance}, got {got}");
    }
    assert_eq!(doc.icc_profile.is_some(), embedded);
    if let Some(icc) = doc.icc_profile.as_deref() {
        assert!(Profile::parse(icc).unwrap().same_colors(Builtin::AdobeRgbCompat.profile()));
    }
}

#[test]
fn checkbox_defaults_on_and_controls_png_pixels_and_embedding() {
    let (mut h, writes) = harness();
    let source = h.state().session.active().unwrap().doc.clone();
    open_dialog(&mut h);
    assert!(h.query_all_by_label("Color Space").next().is_some(), "the dialog shows the Color Space section");
    assert_eq!(checkbox(&h, CONVERT), Toggled::True);
    assert_eq!(checkbox(&h, EMBED), Toggled::True);

    click(&mut h, Role::CheckBox, EMBED);
    click(&mut h, Role::Button, "Export…");
    verify_png(&writes.borrow()[0], [24, 24, 205], 1, false);

    open_dialog(&mut h);
    assert_eq!(checkbox(&h, CONVERT), Toggled::True);
    assert_eq!(checkbox(&h, EMBED), Toggled::False);
    click(&mut h, Role::CheckBox, CONVERT);
    click(&mut h, Role::CheckBox, EMBED);
    click(&mut h, Role::Button, "Export…");
    verify_png(&writes.borrow()[1], [30, 30, 200], 0, true);

    assert!(Arc::ptr_eq(&source, &h.state().session.active().unwrap().doc));
}

/// A saved preset or a recorded step from before the default changed keeps the document profile it names; only a
/// missing setting takes the new default.
#[test]
fn an_existing_document_profile_setting_keeps_its_choice() {
    let preset = json!({"profile": "document", "format": "jpg"});
    assert_eq!(options_of(preset.as_object().unwrap()).profile, ExportProfile::Document, "existing JPEG preset");
    assert!(options_of(preset.as_object().unwrap()).embed_profile);
    assert_eq!(options_of(&Map::new()).profile, ExportProfile::Srgb, "a preset without the setting takes the default");
}
