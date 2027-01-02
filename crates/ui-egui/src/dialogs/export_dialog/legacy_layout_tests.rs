//! PhotoCraft #13800. Every image and metadata packet below is generated here in memory.

use super::*;
use craft::ui::dialog::StackDialog as _;
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use std::cell::RefCell;
use std::rc::Rc;

type H = Harness<'static, Box<PhotocraftApp>>;
type Writes = Rc<RefCell<Vec<Vec<u8>>>>;

fn document() -> Document {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 32, "height": 20, "background": "transparent", "name": "export-fixture"})).unwrap();
    session.execute("layer.new.layer", json!({"name": "Generated blocks"})).unwrap();
    let state = session.active_mut().unwrap();
    let layer = state.active_layer.unwrap();
    let doc = Arc::make_mut(state.doc_mut());
    let surface = doc.layer_mut(layer).unwrap().surface_mut().unwrap();
    surface.fill_rect(photocraft_geom::Rect::new(4, 4, 16, 16), &[1.0, 0.0, 0.0, 1.0]);
    surface.fill_rect(photocraft_geom::Rect::new(16, 4, 28, 16), &[0.0, 0.0, 1.0, 1.0]);
    doc.clone()
}

fn harness(doc: Document) -> (H, Writes) {
    let files = Arc::new(craft::host::ScriptedFiles::answering([craft::host::Picked::Paths(vec!["compact.png".into()])]));
    harness_with_files(doc, files)
}

fn harness_with_files(doc: Document, files: Arc<craft::host::ScriptedFiles>) -> (H, Writes) {
    let writes = Writes::default();
    let captured = writes.clone();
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
    // The tests type `13.5`: not the machine's own number region.
    app.use_en_us_number_region_in_raw_ui();
    app.session.add_document(doc, None);
    app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
    app.run("prefs.set", json!({"path": "export.useLegacyExportAs", "value": true})).unwrap();
    // The dialog host and the file service's answers, as a frame of the app runs them, without its panels and canvas.
    let h = Harness::builder().with_size(egui::vec2(1300.0, 1000.0)).with_max_steps(64).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.poll_file_dialog();
            crate::dialogs::run(app, ui);
        },
        app,
    );
    (h, writes)
}

fn invoke(h: &mut H, command: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(5);
}

fn fields(h: &H) -> Value {
    h.state().framework.dialogs.get::<legacy::HostedLegacyExportAs>().expect("compact Export As").json_fields().unwrap()
}

fn number(h: &mut H, name: &str, text: &str) {
    h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.key_press(Key::Tab);
    h.run_steps(3);
}

fn click(h: &mut H, role: Role, name: &str) {
    if let Some(modal) = h.query_by_role_and_label(Role::Dialog, "Export As") {
        modal.get_by_role_and_label(role, name).click();
    } else {
        h.get_by_role_and_label(role, name).click();
    }
    h.run_steps(5);
}

#[test]
fn image_canvas_and_reset_controls_change_the_real_export_without_editing_the_document() {
    let source = document();
    let (mut h, writes) = harness(source.clone());
    invoke(&mut h, COMMAND);
    let original = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    number(&mut h, "Scale", "13.5");
    assert_eq!(fields(&h)["size"], json!(DialogSize::Scale(13.5)), "Scale retains the requested decimal despite pixel rounding");
    let displayed_scale = h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::SpinButton, "Scale").value().unwrap();
    assert_eq!(
        displayed_scale.trim_end_matches('%').trim().parse::<f64>().unwrap(),
        13.5,
        "the displayed percentage remains exact after the field loses focus"
    );
    number(&mut h, "Canvas Width", "40");
    click(&mut h, Role::Button, "Reset");
    assert_eq!((fields(&h)["canvasWidth"].as_u64(), fields(&h)["canvasHeight"].as_u64()), (Some(4), Some(3)), "the canvas follows the image again");
    number(&mut h, "Canvas Width", "40");
    number(&mut h, "Canvas Height", "24");
    click(&mut h, Role::Button, "Export");
    h.run_steps(8);
    let bytes = writes.borrow();
    assert_eq!(bytes.len(), 1, "one actual encoded file was written");
    let decoded = photocraft_codecs::decode(&bytes[0]).unwrap();
    assert_eq!(decoded.dimensions(), (40, 24));
    let rgba = decoded.convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8);
    assert_eq!(rgba.data()[3], 0, "the larger canvas has transparent borders");
    let current = h.state().session.active().unwrap();
    assert_eq!(*current.doc, source);
    assert!(Arc::ptr_eq(&original, &current.doc));
    assert_eq!(current.history.past_len(), history);
}

#[test]
fn a_custom_canvas_follows_the_source_size_it_was_saved_for() {
    let (mut h, writes) = harness(document());
    invoke(&mut h, COMMAND);
    number(&mut h, "Canvas Width", "40");
    click(&mut h, Role::Button, "Export");
    h.run_steps(8);
    assert_eq!(writes.borrow().len(), 1, "the export succeeded");

    // Reopening on this source still remembers the intentional independent canvas.
    invoke(&mut h, COMMAND);
    assert_eq!((fields(&h)["canvasWidth"].as_u64(), fields(&h)["canvasHeight"].as_u64()), (Some(40), Some(20)));
    let id = h.state().export_open.as_ref().unwrap().dialog;
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(3);

    // A differently sized document must not silently inherit that old canvas crop.
    h.state_mut().run("file.new", json!({"width": 64, "height": 48, "background": "white", "name": "different-source"})).unwrap();
    h.run_steps(4);
    invoke(&mut h, COMMAND);
    assert_eq!((fields(&h)["canvasWidth"].as_u64(), fields(&h)["canvasHeight"].as_u64()), (Some(64), Some(48)));
}

#[test]
fn old_compact_settings_keep_options_but_not_an_unqualified_canvas() {
    let (mut h, _) = harness(document());
    let key = SaveKey::new("photocraft.file.export.legacy");
    let mut options = ExportOptions::default();
    options.embed_profile = false;
    options.metadata = ExportMetadata::None;
    // The old saved shape has all three settings but no source size.
    let legacy = legacy::Values { options, canvas: Some([40, 24]), smaller_file: true, no_palette_mode: false };
    craft::ui::runtime::memory::set_saved_value(&h.ctx, &key, Some(legacy));
    invoke(&mut h, COMMAND);
    assert_eq!(fields(&h)["smallerFile"], true, "other remembered settings survive the migration");
    assert_eq!((fields(&h)["canvasWidth"].as_u64(), fields(&h)["canvasHeight"].as_u64()), (Some(32), Some(20)));
}

#[test]
fn smaller_file_is_effective_png_palette_encoding_with_existing_transparency_behavior() {
    let source = document();
    let before = source.clone();
    let profile = photocraft_engine::color_cmds::document_profile(&source);
    for transparent in [false, true] {
        let mut f = json!({"format": "png", "scale": 100, "profile": "document", "transparency": transparent, "embedProfile": false, "metadata": "none"})
            .as_object()
            .unwrap()
            .clone();
        let full = export_for_encoding(&source, &f, None, &profile).unwrap();
        let full = photocraft_io::export(&full, "full.png", &settings(&f).io_options()).unwrap().bytes;
        assert!(photocraft_codecs::png_palette(&full).unwrap().is_none());
        f.insert("smallerFile".into(), json!(true));
        let indexed = export_for_encoding(&source, &f, None, &profile).unwrap();
        assert_eq!(indexed.mode, ColorMode::Indexed);
        let small = photocraft_io::export(&indexed, "small.png", &settings(&f).io_options()).unwrap().bytes;
        let palette = photocraft_codecs::png_palette(&small).unwrap().expect("an actual indexed PNG");
        assert!(palette.colors.len() <= 256);
        assert_eq!(palette.transparent.is_some(), transparent);
    }
    assert_eq!(source, before, "conversion does not mutate the source");
}

#[test]
fn metadata_and_color_controls_reach_the_file_and_metadata_blocks_smaller_file() {
    use craft::cms::Builtin;
    let mut source = document();
    source.icc_profile = Some(Builtin::DisplayP3.profile().to_bytes());
    source.metadata.xmp = Some(r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">legacy-export-fixture</rdf:li></rdf:Alt></dc:title><dc:description>private-fixture-note</dc:description></rdf:Description></rdf:RDF></x:xmpmeta>"#.into());
    let (mut h, writes) = harness(source.clone());
    h.state_mut().run("prefs.set", json!({"path": "export.convertToSrgb", "value": false})).unwrap();
    invoke(&mut h, COMMAND);
    assert_eq!(
        h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::CheckBox, "Convert to sRGB").accesskit_node().toggled(),
        Some(Toggled::True),
        "Quick Export's conversion setting is not this dialog's"
    );
    allow_smaller_file(&mut h);
    click(&mut h, Role::CheckBox, "Smaller File");
    click(&mut h, Role::CheckBox, "Convert to sRGB");
    assert_eq!(fields(&h)["smallerFile"], true, "an RGB document needs no conversion for it");
    click(&mut h, Role::RadioButton, "Copyright and Contact Info");
    assert_eq!(fields(&h)["smallerFile"], false);
    h.get_by_label("Smaller File requires Metadata: None and Embed Color Profile off.");
    let ctx = h.ctx.clone();
    let dialog = h.state_mut().framework.dialogs.get_mut::<legacy::HostedLegacyExportAs>().unwrap();
    assert!(dialog.set_json_field(&ctx, "smallerFile", json!(true)).is_err());
    click(&mut h, Role::CheckBox, "Embed Color Profile");
    click(&mut h, Role::Button, "Export");
    h.run_steps(8);
    let bytes = writes.borrow();
    assert_eq!(bytes.len(), 1);
    assert!(photocraft_codecs::png_palette(&bytes[0]).unwrap().is_none());
    let imported = photocraft_io::import("compact.png", &bytes[0]).unwrap().document;
    let profile = Profile::parse(imported.icc_profile.as_deref().unwrap()).unwrap();
    assert!(profile.same_colors(Builtin::DisplayP3.profile()));
    let packet = imported.metadata.xmp.as_deref().unwrap_or("");
    assert!(packet.contains("legacy-export-fixture"));
    assert!(!packet.contains("private-fixture-note"), "Copyright retains upstream privacy filtering");
    assert_eq!(*h.state().session.active().unwrap().doc, source);
}

#[test]
fn canvas_preview_is_bounded_and_bad_canvas_params_are_refused() {
    let doc = document();
    let profile = photocraft_engine::color_cmds::document_profile(&doc);
    let mut f = json!({"format": "png", "scale": 1000, "canvasWidth": 1000, "canvasHeight": 500}).as_object().unwrap().clone();
    let proxy = export_document(&doc, &f, Some(64), &profile).unwrap();
    assert!(proxy.size.width <= 64 && proxy.size.height <= 64);
    f.insert("canvasWidth".into(), json!(0));
    assert!(export_document(&doc, &f, None, &profile).is_err());
    f.remove("canvasWidth");
    assert!(export_document(&doc, &f, None, &profile).is_err());
    f.insert("canvasWidth".into(), json!(300_000));
    f.insert("canvasHeight".into(), json!(300_000));
    assert!(export_document(&doc, &f, None, &profile).is_err(), "an absurd canvas is rejected before allocating its pixels");
}

#[test]
fn changing_the_preference_does_not_change_quick_export_png_or_jpg_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = photocraft_engine::Session::new();
    session.add_document(document(), None);
    for (format, png_smaller) in [("png", false), ("png", true), ("jpg", false)] {
        session.execute("prefs.set", json!({"path": "export.quickExportFormat", "value": format})).unwrap();
        session.execute("prefs.set", json!({"path": "export.pngSmallerFile", "value": png_smaller})).unwrap();
        session.execute("prefs.set", json!({"path": "export.metadata", "value": "none"})).unwrap();
        let mut outputs = Vec::new();
        for enabled in [false, true] {
            session.execute("prefs.set", json!({"path": "export.useLegacyExportAs", "value": enabled})).unwrap();
            let path = dir.path().join(format!("quick-{enabled}.{format}"));
            session.execute("file.export.quickExport", json!({"path": path.to_string_lossy()})).unwrap();
            outputs.push(std::fs::read(path).unwrap());
        }
        assert_eq!(outputs[0], outputs[1], "Quick Export {format} encoding is unchanged");
    }
}

fn allow_smaller_file(h: &mut H) {
    click(h, Role::RadioButton, "None");
    let embed = h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::CheckBox, "Embed Color Profile");
    if embed.accesskit_node().toggled() == Some(Toggled::True) {
        click(h, Role::CheckBox, "Embed Color Profile");
    }
}

#[test]
fn format_and_control_channel_path_are_effective_but_setting_a_path_does_not_export() {
    let (mut h, writes) = harness(document());
    invoke(&mut h, COMMAND);
    let ctx = h.ctx.clone();
    let dialog = h.state_mut().framework.dialogs.get_mut::<legacy::HostedLegacyExportAs>().unwrap();
    assert!(dialog.set_json_field(&ctx, "quality", json!("bad")).unwrap_err().contains("takes no input"), "PNG has no quality row");
    click(&mut h, Role::ComboBox, "Format");
    h.get_by_role_and_label(Role::ListBoxOption, "JPG").click();
    h.run_steps(4);
    assert_eq!(fields(&h)["format"], "jpg");
    let dialog = h.state_mut().framework.dialogs.get_mut::<legacy::HostedLegacyExportAs>().unwrap();
    assert!(dialog.set_json_field(&ctx, "smallerFile", json!("bad")).unwrap_err().contains("takes no input"));
    dialog.set_json_field(&ctx, "path", json!("script.jpg")).unwrap();
    h.run_steps(3);
    assert!(writes.borrow().is_empty(), "preparing a destination does not silently export");
    let id = h.state().export_open.as_ref().unwrap().dialog;
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(6);
    let bytes = writes.borrow();
    assert_eq!(bytes.len(), 1);
    assert_eq!(bytes[0].get(..2), Some([0xff, 0xd8].as_slice()), "the selected format reached the JPEG encoder");
}

#[test]
fn compact_export_preserves_the_current_artboard_union_crop() {
    let (mut h, writes) = harness(document());
    h.state_mut().run("layer.new.artboard", json!({"rect": [4, 3, 16, 10], "background": "white"})).unwrap();
    let before = h.state().session.active().unwrap().doc.clone();
    invoke(&mut h, COMMAND);
    assert_eq!(fields(&h)["canvasWidth"], 16);
    assert_eq!(fields(&h)["canvasHeight"], 10);
    click(&mut h, Role::Button, "Export");
    h.run_steps(8);
    let bytes = writes.borrow();
    assert_eq!(bytes.len(), 1);
    let decoded = photocraft_codecs::decode(&bytes[0]).unwrap();
    assert_eq!(decoded.dimensions(), (16, 10));
    let rgba = decoded.convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8);
    assert_eq!(rgba.data()[3], 255, "the white board begins at the cropped corner, not scaled transparent ground");
    assert!(Arc::ptr_eq(&before, &h.state().session.active().unwrap().doc));
}

#[test]
fn compact_replay_keeps_optional_canvas_and_palette_settings_without_destination_state() {
    let mut options = ExportOptions::default();
    options.metadata = ExportMetadata::None;
    options.embed_profile = false;
    let mut fields = settings_from(&options, PixelSize::new(32, 20));
    let legacy = legacy::Values { options: options.clone(), canvas: Some([40, 24]), smaller_file: true, no_palette_mode: false };
    legacy.augment(&mut fields);
    fields.insert("path".into(), json!("owned-output.png"));
    fields.insert("layer".into(), json!(42));
    fields.insert("__area".into(), json!([4, 3, 16, 10]));
    let replay = settings_of(&fields);
    assert_eq!(replay["canvasWidth"], 40);
    assert_eq!(replay["canvasHeight"], 24);
    assert_eq!(replay["smallerFile"], true);
    for key in ["path", "layer", "__area"] {
        assert!(!replay.contains_key(key), "destination/document state is not a dialog setting: {key}");
    }
    assert_eq!(legacy_canvas(&replay).unwrap(), Some((40.0, 24.0)));
    assert_eq!(options_of(&replay), options, "the common options still round-trip");
}

#[test]
fn constrained_repeated_pixel_edits_always_use_the_source_aspect_ratio() {
    let (mut h, _) = harness(document());
    invoke(&mut h, COMMAND);
    number(&mut h, "Width", "1");
    number(&mut h, "Width", "32");
    assert_eq!(fields(&h)["size"], json!(DialogSize::pixels(32, 20)));
    number(&mut h, "Height", "1");
    number(&mut h, "Height", "20");
    assert_eq!(fields(&h)["size"], json!(DialogSize::pixels(32, 20)));
    click(&mut h, Role::CheckBox, "Constrain proportions");
    number(&mut h, "Width", "16");
    assert_eq!(fields(&h)["size"], json!(DialogSize::pixels(16, 20)), "unlocked edits keep the other dimension");
    click(&mut h, Role::CheckBox, "Constrain proportions");
    assert_eq!(fields(&h)["size"], json!(DialogSize::pixels(16, 10)), "constrained again, the height follows the width");
}

#[test]
fn ico_limits_the_final_canvas_and_encodes_a_valid_cropped_icon() {
    let mut source = document();
    source.size = Size::new(512, 512);
    let before = source.clone();
    let profile = photocraft_engine::color_cmds::document_profile(&source);
    let mut fields = json!({"format": "ico", "scale": 100, "canvasWidth": 32, "canvasHeight": 32}).as_object().unwrap().clone();
    let out = export_for_encoding(&source, &fields, None, &profile).unwrap();
    assert_eq!(out.size, Size::new(32, 32));
    let encoded = photocraft_io::export(&out, "cropped.ico", &settings(&fields).io_options()).unwrap();
    assert_eq!(photocraft_codecs::decode(&encoded.bytes).unwrap().dimensions(), (32, 32));
    fields.insert("canvasWidth".into(), json!(257));
    let error = export_document(&source, &fields, None, &profile).expect_err("the canvas is over the limit");
    assert!(error.contains("canvas size"), "{error}");
    fields.remove("canvasWidth");
    fields.remove("canvasHeight");
    let error = export_document(&source, &fields, None, &profile).expect_err("without canvas the image limit remains");
    assert!(error.contains("export scale"), "{error}");
    assert_eq!(source, before);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn cancelling_a_picker_opening_cannot_export_the_next_compact_dialog() {
    let files = Arc::new(craft::host::ScriptedFiles::held());
    let (mut h, writes) = harness_with_files(document(), files.clone());
    invoke(&mut h, COMMAND);
    click(&mut h, Role::Button, "Export");
    assert!(h.state().file_dialog_open());
    let id = h.state().framework.dialogs.get::<legacy::HostedLegacyExportAs>().unwrap().id();
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    assert!(h.state().file_dialog_open(), "retain the owned continuation until the host answers");
    assert_eq!(files.open(), 1);
    invoke(&mut h, COMMAND);
    let before = fields(&h);
    let folder = h.state().session.prefs().export.last_folder.clone();
    let old = files.answer(craft::host::Picked::Paths(vec!["old.png".into()])).unwrap();
    h.state_mut().poll_file_dialog();
    assert!(!h.state().file_dialog_open(), "the old Pending is consumed through its exact guard");
    assert!(craft::host::Files::take_answer(files.as_ref(), old).is_none(), "the service ticket was drained");
    h.run_steps(3);
    assert!(writes.borrow().is_empty());
    assert_eq!(fields(&h), before, "the late answer changed no field or destination");
    assert_eq!(h.state().session.prefs().export.last_folder, folder, "stale picks do not update remembered folders");
    assert!(!h.state().ui.status_error, "a stale answer is a quiet cancellation");
    assert!(h.state().framework.dialogs.get::<legacy::HostedLegacyExportAs>().is_some());
    click(&mut h, Role::Button, "Export");
    files.answer(craft::host::Picked::Paths(vec!["new.png".into()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(5);
    assert_eq!(writes.borrow().len(), 1, "the new opening needs its own Export and path");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_gui_format_change_invalidates_a_control_path_before_confirm_and_retry() {
    let files = Arc::new(craft::host::ScriptedFiles::held());
    let (mut h, writes) = harness_with_files(document(), files.clone());
    invoke(&mut h, COMMAND);
    let original = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    let call = |h: &mut H, method: &str, params: Value| {
        let ctx = h.ctx.clone();
        let (request, _reply) = crate::control::ControlRequest::new(method, params);
        let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("an immediate control reply") };
        assert_eq!(reply["ok"], true, "{method}: {reply}");
    };
    call(&mut h, "ui.dialog.set", json!({"dialog":"top","field":"path","value":"stale.png"}));
    assert_eq!(fields(&h)["path"], "stale.png");
    click(&mut h, Role::ComboBox, "Format");
    h.get_by_role_and_label(Role::ListBoxOption, "JPG").click();
    h.run_steps(4);
    assert_eq!(fields(&h)["format"], "jpg");
    call(&mut h, "ui.dialog.confirm", json!({"dialog":"top","wait":false}));
    h.run_steps(3);
    assert!(writes.borrow().is_empty(), "confirm must not write PNG through the stale path after selecting JPG");
    assert!(h.state().file_dialog_open(), "the selected JPG format needs its own destination");
    assert_eq!(fields(&h)["path"], Value::Null);
    files.answer(craft::host::Picked::Paths(vec!["wrong.png".into()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    assert!(writes.borrow().is_empty(), "the new pick still validates its extension");
    assert!(h.state().ui.status_error && h.state().ui.status.contains("extension"));
    click(&mut h, Role::Button, "Export");
    files.answer(craft::host::Picked::Paths(vec!["selected.JPEG".into()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(5);
    let bytes = writes.borrow();
    assert_eq!(bytes.len(), 1, "only the valid selected destination writes");
    assert_eq!(bytes[0].get(..2), Some([0xff, 0xd8].as_slice()), "the selected format reaches the JPEG encoder");
    let current = h.state().session.active().unwrap();
    assert!(Arc::ptr_eq(&original, &current.doc));
    assert_eq!(current.history.past_len(), history);
}

#[test]
fn old_smaller_file_fields_preserve_requested_png_metadata_in_preview_and_replay() {
    let mut source = document();
    source.icc_profile = Some(craft::cms::Builtin::DisplayP3.profile().to_bytes());
    source.metadata.xmp = Some(r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">compact-old-step</rdf:li></rdf:Alt></dc:title></rdf:Description></rdf:RDF></x:xmpmeta>"#.into());
    let profile = photocraft_engine::color_cmds::document_profile(&source);
    for (embed, metadata) in [(true, "none"), (false, "copyright"), (true, "copyright"), (false, "none")] {
        let f = json!({"format": "png", "profile": "document", "smallerFile": true, "embedProfile": embed, "metadata": metadata}).as_object().unwrap().clone();
        let f = settings_of(&f);
        let indexed = !embed && metadata == "none";
        for limit in [Some(16), None] {
            let out = export_for_encoding(&source, &f, limit, &profile).unwrap();
            assert_eq!(out.mode == ColorMode::Indexed, indexed);
            let bytes = photocraft_io::export(&out, "compact.png", &settings(&f).io_options()).unwrap().bytes;
            assert_eq!(photocraft_codecs::png_palette(&bytes).unwrap().is_some(), indexed);
            let imported = photocraft_io::import("compact.png", &bytes).unwrap().document;
            assert_eq!(imported.icc_profile.is_some(), embed);
            assert_eq!(imported.metadata.xmp.as_deref().is_some_and(|xmp| xmp.contains("compact-old-step")), metadata == "copyright");
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn compact_picker_remembers_folders_only_after_a_successful_write() {
    use std::path::PathBuf;

    let files = Arc::new(craft::host::ScriptedFiles::held());
    // A single plain layer avoids the real PNG exporter's normal flattening warning.
    let mut source = document();
    source.layers.retain(|layer| layer.name == "Generated blocks");
    assert_eq!(source.layers.len(), 1);
    let (mut h, writes) = harness_with_files(source, files.clone());
    let origin = h.state().session.active().unwrap().doc.id;
    let old = PathBuf::from("prior-folder");
    h.state_mut().save_dirs.insert(origin, old.clone());
    h.state_mut().session.prefs.edit(|prefs| prefs.export.last_folder = "prior-folder".into());
    let mut managed_write = h.state_mut().services.write.take().unwrap();
    let mut refuse = true;
    h.state_mut().services.write =
        Some(Box::new(
            move |path, bytes| {
                if std::mem::take(&mut refuse) { Err("fixture writer refused this export".into()) } else { managed_write(path, bytes) }
            },
        ));

    for (folder, succeeds) in [("failed-folder", false), ("successful-folder", true)] {
        invoke(&mut h, COMMAND);
        click(&mut h, Role::Button, "Export");
        files.answer(craft::host::Picked::Saved { path: PathBuf::from(folder).join("compact.png"), file_type: None }).unwrap();
        h.state_mut().poll_file_dialog();
        assert_eq!(h.state().session.prefs().export.last_folder, "prior-folder", "accepting a path is not writing");
        assert_eq!(h.state().save_dirs.get(&origin), Some(&old));
        h.run_steps(6);
        let remembered = if succeeds { folder } else { "prior-folder" };
        assert_eq!(h.state().session.prefs().export.last_folder, remembered);
        assert_eq!(h.state().save_dirs.get(&origin), Some(&PathBuf::from(remembered)));
        assert_eq!(writes.borrow().len(), usize::from(succeeds));
        assert_eq!(h.state().ui.status_error, !succeeds, "{}", h.state().ui.status);
        if !succeeds {
            assert!(h.state().ui.status.contains("fixture writer refused this export"));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn compact_export_starts_the_next_documents_picker_in_the_last_successful_folder() {
    let dirs = tempfile::tempdir().unwrap();
    let exported = dirs.path().join("exported");
    let document_folder = dirs.path().join("document");
    std::fs::create_dir(&exported).unwrap();
    std::fs::create_dir(&document_folder).unwrap();

    let files = Arc::new(craft::host::ScriptedFiles::held());
    let mut source = document();
    source.layers.retain(|layer| layer.name == "Generated blocks");
    let (mut h, writes) = harness_with_files(source, files.clone());
    let first = h.state().session.active().unwrap().doc.id;
    invoke(&mut h, COMMAND);
    click(&mut h, Role::Button, "Export");
    files.answer(craft::host::Picked::Paths(vec![exported.join("first.png")])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(6);
    assert_eq!(writes.borrow().len(), 1);
    assert_eq!(h.state().session.prefs().export.last_folder, exported.to_string_lossy());

    // A different open document has its own valid folder; that is the fallback, not the
    // first choice when a previous export actually succeeded somewhere else.
    h.state_mut().session.add_document(document(), Some(document_folder.join("fixture.pcraft").to_string_lossy().into_owned()));
    h.run_steps(4);
    assert_ne!(h.state().session.active().unwrap().doc.id, first);
    invoke(&mut h, COMMAND);
    click(&mut h, Role::Button, "Export");
    assert!(h.state().file_dialog_open());
    assert_eq!(files.requests().last().unwrap().directory.as_deref(), Some(exported.as_path()));
    files.answer(craft::host::Picked::Cancelled).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    assert_eq!(writes.borrow().len(), 1);

    // A vanished remembered test folder falls back to the document's existing directory.
    std::fs::remove_dir(&exported).unwrap();
    click(&mut h, Role::Button, "Export");
    assert_eq!(files.requests().last().unwrap().directory.as_deref(), Some(document_folder.as_path()));
    files.answer(craft::host::Picked::Cancelled).unwrap();
    h.state_mut().poll_file_dialog();
}

#[test]
fn temporarily_ineligible_export_keeps_the_requested_smaller_file_setting() {
    let files = Arc::new(craft::host::ScriptedFiles::answering([
        craft::host::Picked::Paths(vec!["profile.png".into()]),
        craft::host::Picked::Paths(vec!["indexed.png".into()]),
    ]));
    let mut source = document();
    source.icc_profile = Some(craft::cms::Builtin::DisplayP3.profile().to_bytes());
    let (mut h, writes) = harness_with_files(source, files);
    h.state_mut().run("prefs.set", json!({"path": "export.convertToSrgb", "value": false})).unwrap();
    invoke(&mut h, COMMAND);
    allow_smaller_file(&mut h);
    click(&mut h, Role::CheckBox, "Smaller File");
    assert_eq!(fields(&h)["smallerFile"], true);

    click(&mut h, Role::CheckBox, "Embed Color Profile");
    assert_eq!(fields(&h)["smallerFile"], false, "an embedded profile disables indexed output");
    click(&mut h, Role::Button, "Export");
    h.run_steps(8);
    {
        let bytes = writes.borrow();
        assert_eq!(bytes.len(), 1);
        assert!(photocraft_codecs::png_palette(&bytes[0]).unwrap().is_none());
        assert!(photocraft_io::import("profile.png", &bytes[0]).unwrap().document.icc_profile.is_some());
    }

    invoke(&mut h, COMMAND);
    click(&mut h, Role::CheckBox, "Embed Color Profile");
    assert_eq!(fields(&h)["smallerFile"], true, "the previous request returns when the profile gate clears");
    click(&mut h, Role::Button, "Export");
    h.run_steps(8);
    let bytes = writes.borrow();
    assert_eq!(bytes.len(), 2);
    assert!(photocraft_codecs::png_palette(&bytes[1]).unwrap().is_some());
    assert!(!h.state().session.prefs().export.convert_to_srgb, "the dialog's own Convert to sRGB choice is not Quick Export's");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_format_change_under_an_open_picker_says_why_its_answer_is_not_exported() {
    let files = Arc::new(craft::host::ScriptedFiles::held());
    let (mut h, writes) = harness_with_files(document(), files.clone());
    invoke(&mut h, COMMAND);
    click(&mut h, Role::Button, "Export");
    assert!(h.state().file_dialog_open());
    click(&mut h, Role::ComboBox, "Format");
    h.get_by_role_and_label(Role::ListBoxOption, "JPG").click();
    h.run_steps(4);
    assert_eq!(fields(&h)["format"], "jpg");
    files.answer(craft::host::Picked::Paths(vec!["old.png".into()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    assert!(writes.borrow().is_empty(), "a destination picked for PNG is not used for JPG");
    assert!(h.state().ui.status_error && h.state().ui.status.contains("format changed"), "{}", h.state().ui.status);
    // The dialog is still usable: a new Export asks again and writes the new format.
    click(&mut h, Role::Button, "Export");
    files.answer(craft::host::Picked::Paths(vec!["new.jpg".into()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(5);
    let bytes = writes.borrow();
    assert_eq!(bytes.len(), 1);
    assert_eq!(bytes[0].get(..2), Some([0xff, 0xd8].as_slice()));
}

#[test]
fn the_size_caption_uses_the_locales_file_size_units() {
    let (mut h, _) = harness(document());
    h.state_mut().framework.use_number_region("de-DE");
    let host = Arc::clone(h.state().framework.host());
    let input = craft::ui::runtime::frame::FrameInput::new(craft::ui::runtime::env::RootEnv::default()).host(host);
    craft::ui::runtime::frame::set_input(&h.ctx, input);
    invoke(&mut h, COMMAND);
    let revision = h.state().export_open.as_ref().unwrap().last.as_ref().unwrap().0;
    for (estimate, approximate) in [(SizeEstimate::Exact(1_300_000), false), (SizeEstimate::Proxy(1_300_000), true)] {
        // Stop the app's own estimate from replacing this one.
        h.state_mut().export_open.as_mut().unwrap().work = None;
        let preview = ExportPreview::new(revision, PreviewState::Pending(None)).estimate(estimate);
        h.state_mut().framework.dialogs.get_mut::<legacy::HostedLegacyExportAs>().unwrap().set_preview(preview);
        h.run_steps(2);
        let shown = h.get_by_role_and_label(Role::Dialog, "Export As").get_by_label_contains("1,2 MB");
        let node = shown.accesskit_node();
        let text = node.label().or_else(|| node.value()).unwrap();
        assert_eq!(text != "1,2 MB", approximate, "only an estimate is marked as one: {text}");
    }
    h.state_mut().export_open.as_mut().unwrap().work = None;
    let failed = ExportPreview::new(revision, PreviewState::Failed("fixture".into()));
    h.state_mut().framework.dialogs.get_mut::<legacy::HostedLegacyExportAs>().unwrap().set_preview(failed);
    h.run_steps(2);
    assert!(h.query_by_label_contains("Calculating").is_none(), "a failed preview is not still being measured");
}

#[test]
fn the_ico_limit_is_shown_before_export_for_the_size_the_file_gets() {
    let (mut h, _) = harness(document());
    invoke(&mut h, COMMAND);
    click(&mut h, Role::ComboBox, "Format");
    h.get_by_role_and_label(Role::ListBoxOption, "ICO").click();
    h.run_steps(4);
    let warned = |h: &H| h.query_by_label_contains("ICO is limited").is_some();
    assert!(!warned(&h));
    number(&mut h, "Width", "320");
    assert!(warned(&h), "the image is too large");
    number(&mut h, "Canvas Width", "32");
    number(&mut h, "Canvas Height", "32");
    assert!(!warned(&h), "the canvas is the size of the file");
    number(&mut h, "Canvas Width", "300");
    assert!(warned(&h), "the canvas is too large");
}

#[test]
fn smaller_file_follows_what_the_document_can_be_converted_to() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 32, "height": 20, "mode": "grayscale", "depth": 16, "background": "white", "name": "gray16"})).unwrap();
    let source = (*session.active().unwrap().doc).clone();
    assert_eq!((source.mode, source.depth), (ColorMode::Grayscale, SampleType::U16));
    let (mut h, writes) = harness(source);
    invoke(&mut h, COMMAND);
    allow_smaller_file(&mut h);
    click(&mut h, Role::CheckBox, "Smaller File");
    assert_eq!(fields(&h)["smallerFile"], true, "Convert to sRGB makes the copy RGB");
    click(&mut h, Role::CheckBox, "Convert to sRGB");
    assert_eq!(fields(&h)["smallerFile"], false);
    assert!(h.query_by_label_contains("not available for this color mode").is_some());
    click(&mut h, Role::Button, "Export");
    h.run_steps(8);
    let bytes = writes.borrow();
    assert_eq!(bytes.len(), 1, "{}", h.state().ui.status);
    assert!(photocraft_codecs::png_palette(&bytes[0]).unwrap().is_none());
}

/// #30414: Indexed Color is greyed in RGB 16 and 32 bit, Grayscale 32 bit, CMYK and Lab, but Smaller File converts an
/// exported copy to 8-bit RGB first.
#[test]
fn smaller_file_exports_a_16_bit_rgb_cmyk_or_lab_document_as_an_indexed_png() {
    for (mode, depth) in [("rgb", 16), ("rgb", 32), ("grayscale", 32), ("cmyk", 8), ("cmyk", 16), ("lab", 8), ("lab", 16)] {
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 32, "height": 20, "mode": mode, "depth": depth, "background": "white", "name": "indexed-source"})).unwrap();
        let source = (*session.active().unwrap().doc).clone();
        let profile = photocraft_engine::color_cmds::document_profile(&source);
        let f = json!({"format": "png", "profile": "document", "smallerFile": true, "embedProfile": false, "metadata": "none"}).as_object().unwrap().clone();
        let f = settings_of(&f);
        let out = export_for_encoding(&source, &f, None, &profile).unwrap_or_else(|e| panic!("{mode} {depth}: {e}"));
        assert_eq!(out.mode, ColorMode::Indexed, "{mode} {depth}");
        let depth_type = match depth {
            16 => SampleType::U16,
            32 => SampleType::F32,
            _ => SampleType::U8,
        };
        assert_eq!((source.mode, source.depth), (out_source_mode(mode), depth_type), "{mode} {depth}: the source keeps its mode and depth");
        let (mut h, writes) = harness(source);
        invoke(&mut h, COMMAND);
        allow_smaller_file(&mut h);
        click(&mut h, Role::CheckBox, "Smaller File");
        assert_eq!(fields(&h)["smallerFile"], true, "{mode} {depth}: the dialog still offers it");
        click(&mut h, Role::Button, "Export");
        h.run_steps(8);
        let bytes = writes.borrow();
        assert_eq!(bytes.len(), 1, "{mode} {depth}: {}", h.state().ui.status);
        assert!(photocraft_codecs::png_palette(&bytes[0]).unwrap().is_some(), "{mode} {depth}: an indexed PNG");
    }
}

/// A CMYK or Lab document with a white layer at 50 % over black: Smaller File with Transparency on shows the layers as
/// they blend in the document's own mode, the same grey as with Transparency off (which flattens first), not as they
/// would blend after converting each layer to RGB.
#[test]
fn smaller_file_blends_a_cmyk_or_lab_document_in_its_own_mode() {
    for mode in ["cmyk", "lab"] {
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 4, "height": 4, "mode": mode, "depth": 8, "background": "black"})).unwrap();
        session.execute("layer.new.layer", json!({})).unwrap();
        session.execute("edit.fill", json!({"contents": "color", "color": "#ffffff"})).unwrap();
        let mut source = (*session.active().unwrap().doc).clone();
        let top = source.layers.len() - 1;
        source.layers[top].opacity = 0.5;
        let profile = photocraft_engine::color_cmds::document_profile(&source);
        let grey = |transparency: bool| {
            let f =
                json!({"format": "png", "profile": "document", "smallerFile": true, "embedProfile": false, "metadata": "none", "transparency": transparency});
            let f = settings_of(f.as_object().unwrap());
            let out = export_for_encoding(&source, &f, None, &profile).unwrap_or_else(|e| panic!("{mode}: {e}"));
            assert_eq!(out.mode, ColorMode::Indexed, "{mode}");
            let png = photocraft_io::export(&out, "out.png", &Default::default()).unwrap().bytes;
            photocraft_codecs::decode(&png).unwrap().data()[0]
        };
        let (layered, flat) = (grey(true), grey(false));
        assert!(layered.abs_diff(flat) <= 1, "{mode}: {layered} with Transparency on, {flat} flattened");
    }
}

/// One visible layer with a live effect is composited in the document's own mode too: a Multiply Color Overlay blends
/// in CMYK or Lab, as the flattened export does, not in RGB after the conversion.
#[test]
fn smaller_file_blends_a_single_layers_effects_in_the_documents_own_mode() {
    use photocraft_doc::{BlendMode, Color, Effect, FxCommon};
    for mode in ["cmyk", "lab"] {
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 4, "height": 4, "mode": mode, "depth": 8, "background": "transparent"})).unwrap();
        session.execute("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
        let mut source = (*session.active().unwrap().doc).clone();
        assert_eq!(source.layers.iter().filter(|l| l.visible).count(), 1, "{mode}: one visible layer");
        let layer = &mut source.layers[0];
        layer.effects.enabled = true;
        layer.effects.items.push(Effect::ColorOverlay { common: FxCommon::new(BlendMode::Multiply, 1.0), color: Color::rgb(0.5, 0.5, 0.5) });
        let profile = photocraft_engine::color_cmds::document_profile(&source);
        let grey = |transparency: bool| {
            let f =
                json!({"format": "png", "profile": "document", "smallerFile": true, "embedProfile": false, "metadata": "none", "transparency": transparency});
            let f = settings_of(f.as_object().unwrap());
            let out = export_for_encoding(&source, &f, None, &profile).unwrap_or_else(|e| panic!("{mode}: {e}"));
            assert_eq!(out.mode, ColorMode::Indexed, "{mode}");
            let png = photocraft_io::export(&out, "out.png", &Default::default()).unwrap().bytes;
            photocraft_codecs::decode(&png).unwrap().data()[0]
        };
        let (layered, flat) = (grey(true), grey(false));
        assert!(layered.abs_diff(flat) <= 1, "{mode}: {layered} with Transparency on, {flat} flattened");
        // A locked layer exports too.
        source.layers[0].locks.all = true;
        let f = json!({"format": "png", "profile": "document", "smallerFile": true, "embedProfile": false, "metadata": "none", "transparency": true});
        let out = export_for_encoding(&source, &settings_of(f.as_object().unwrap()), None, &profile).unwrap_or_else(|e| panic!("{mode} locked: {e}"));
        assert_eq!(out.mode, ColorMode::Indexed, "{mode} locked");
    }
}

/// A layer clipped to a hidden base is not drawn, as in the document. Merge Visible would draw it unclipped once its
/// base is gone, so the Smaller File copy of a CMYK or Lab document hides it first: the file is the same as with the
/// clipped layer hidden too, with a lone visible layer with effects and with another visible layer.
#[test]
fn smaller_file_leaves_out_a_layer_clipped_to_a_hidden_base() {
    use photocraft_doc::{BlendMode, Color, Effect, FxCommon};
    for mode in ["cmyk", "lab"] {
        for (lone, background) in [(true, "transparent"), (false, "white")] {
            let mut session = photocraft_engine::Session::new();
            session.execute("file.new", json!({"width": 4, "height": 4, "mode": mode, "depth": 8, "background": background})).unwrap();
            for color in ["#808080", "#000000"] {
                if !lone || color == "#000000" {
                    session.execute("layer.new.layer", json!({})).unwrap();
                }
                session.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
            }
            let mut source = (*session.active().unwrap().doc).clone();
            let top = source.layers.len() - 1;
            source.layers[top].clipped = true;
            source.layers[top - 1].visible = false;
            if lone {
                let effects = &mut source.layers[top].effects;
                effects.enabled = true;
                effects.items.push(Effect::ColorOverlay { common: FxCommon::new(BlendMode::Multiply, 1.0), color: Color::rgb(0.5, 0.5, 0.5) });
            }
            assert_eq!(source.layers.iter().filter(|l| l.visible).count(), if lone { 1 } else { 2 }, "{mode} lone={lone}");
            let profile = photocraft_engine::color_cmds::document_profile(&source);
            let png = |source: &Document| {
                let f = json!({"format": "png", "profile": "document", "smallerFile": true, "embedProfile": false, "metadata": "none", "transparency": true});
                let out = export_for_encoding(source, &settings_of(f.as_object().unwrap()), None, &profile).unwrap_or_else(|e| panic!("{mode}: {e}"));
                assert_eq!(out.mode, ColorMode::Indexed, "{mode} lone={lone}");
                let png = photocraft_io::export(&out, "out.png", &Default::default()).unwrap().bytes;
                photocraft_codecs::decode(&png).unwrap().data().to_vec()
            };
            let shown = png(&source);
            assert!(source.layers[top].visible, "{mode} lone={lone}: the source keeps its layer shown");
            let mut without = source.clone();
            without.layers[top].visible = false;
            assert_eq!(shown, png(&without), "{mode} lone={lone}: nothing of the clipped layer");
        }
    }
}

fn out_source_mode(mode: &str) -> ColorMode {
    match mode {
        "cmyk" => ColorMode::Cmyk,
        "lab" => ColorMode::Lab,
        "grayscale" => ColorMode::Grayscale,
        _ => ColorMode::Rgb,
    }
}

#[test]
fn sizes_stay_within_what_the_export_can_write() {
    let (mut h, _) = harness(document());
    invoke(&mut h, COMMAND);
    number(&mut h, "Width", "3000");
    let size: DialogSize = serde_json::from_value(fields(&h)["size"].clone()).unwrap();
    let DialogSize::Pixels { width, height, .. } = size else { panic!("{size:?}") };
    assert!(f64::from(width) <= 32.0 * EXPORT_MAX_SCALE / 100.0, "{width}");
    assert_eq!(u64::from(width) * 20, u64::from(height) * 32, "the proportions are kept");
    // A large or long source reaches the pixel limit before the greatest scale.
    for source in [PixelSize::new(10_000, 40), PixelSize::new(100, 10_000), PixelSize::new(32, 20)] {
        let mut options = ExportOptions::default();
        options.size = DialogSize::Scale(legacy::max_scale(source));
        let made = options.output_size(source);
        assert!(f64::from(made.width.max(made.height)) <= MAX_PX);
        assert!(made.width > source.width, "the scale applies instead of falling back to 100 percent");
        let widest = *legacy::side_range(source.width, source.height, true).end();
        assert!(widest * f64::from(source.height) / f64::from(source.width) <= MAX_PX);
    }
}
