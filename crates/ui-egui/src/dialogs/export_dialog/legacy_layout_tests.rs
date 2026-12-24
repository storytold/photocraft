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

fn harness(doc: Document, enabled: bool) -> (H, Writes) {
    harness_rendered(doc, enabled, false)
}

fn harness_rendered(doc: Document, enabled: bool, gpu: bool) -> (H, Writes) {
    let files = Arc::new(craft::host::ScriptedFiles::answering([craft::host::Picked::Paths(vec!["compact.png".into()])]));
    harness_with_files(doc, enabled, gpu, files)
}

fn harness_with_files(doc: Document, enabled: bool, gpu: bool, files: Arc<craft::host::ScriptedFiles>) -> (H, Writes) {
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
    let builder = Harness::builder().with_size(egui::vec2(1300.0, 1000.0)).with_max_steps(64);
    let builder = if gpu { builder.wgpu() } else { builder };
    let mut h = builder.build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services);
        // The tests type `13.5`: not the machine's own number region.
        app.framework.use_number_region("en-US");
        app.session.add_document(doc, None);
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.run("prefs.set", json!({"path": "export.useLegacyExportAs", "value": enabled})).unwrap();
        app
    });
    h.run_steps(4);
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
fn legacy_export_preference_is_off_for_new_and_old_preferences() {
    let default = photocraft_engine::prefs::Export::default();
    assert!(!default.use_legacy_export_as);
    let mut old = serde_json::to_value(default).unwrap();
    old.as_object_mut().unwrap().remove("useLegacyExportAs");
    let loaded: photocraft_engine::prefs::Export = serde_json::from_value(old).unwrap();
    assert!(!loaded.use_legacy_export_as);
}

#[test]
fn the_normal_export_command_selects_only_the_opted_in_dialog() {
    let (mut h, _) = harness(document(), false);
    let mut ordinary = None;
    for enabled in [false, true, false] {
        h.state_mut().run("prefs.set", json!({"path": "export.useLegacyExportAs", "value": enabled})).unwrap();
        invoke(&mut h, COMMAND);
        assert_eq!(h.state().framework.dialogs.get::<legacy::HostedLegacyExportAs>().is_some(), enabled);
        assert_eq!(h.state().framework.dialogs.get::<HostedExportAs>().is_some(), !enabled);
        if !enabled {
            let options = h.state().framework.dialogs.get::<HostedExportAs>().unwrap().options().clone();
            if let Some(before) = &ordinary {
                assert_eq!(&options, before, "switching back retains the ordinary defaults");
            }
            ordinary = Some(options);
        }
        let id = h.state().export_open.as_ref().unwrap().dialog;
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
        h.run_steps(3);
    }
}

#[test]
fn the_existing_export_shortcut_respects_the_same_preference() {
    for enabled in [false, true] {
        let (mut h, _) = harness(document(), enabled);
        let mac = cfg!(target_os = "macos");
        h.key_press_modifiers(Modifiers { ctrl: !mac, mac_cmd: mac, alt: true, shift: true, command: true }, Key::W);
        h.run_steps(6);
        assert_eq!(h.state().framework.dialogs.get::<legacy::HostedLegacyExportAs>().is_some(), enabled);
        assert_eq!(h.state().framework.dialogs.get::<HostedExportAs>().is_some(), !enabled);
    }
}

#[test]
fn export_preferences_label_click_opts_in_through_its_options_group() {
    let (mut h, _) = harness(document(), false);
    invoke(&mut h, "file.export.exportPreferences");
    let checkbox = h.get_by_role_and_label(Role::CheckBox, "Use legacy “Export As”");
    assert_eq!(checkbox.accesskit_node().toggled(), Some(Toggled::False));
    let rect = checkbox.rect();
    // The trailing part of this labelled checkbox is text, beyond its check box.
    crate::layers_panel_nodes::click(&mut h, egui::pos2(rect.right() - 8.0, rect.center().y), Modifiers::NONE);
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Use legacy “Export As”").accesskit_node().toggled(), Some(Toggled::True));
    click(&mut h, Role::Button, "OK");
    assert!(h.state().session.prefs().export.use_legacy_export_as);
    invoke(&mut h, COMMAND);
    assert!(h.state().framework.dialogs.get::<legacy::HostedLegacyExportAs>().is_some());
}

#[test]
fn image_canvas_and_reset_controls_change_the_real_export_without_editing_the_document() {
    let source = document();
    let (mut h, writes) = harness(source.clone(), true);
    invoke(&mut h, COMMAND);
    let original = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    number(&mut h, "Width", "16");
    assert_eq!(fields(&h)["size"], json!(DialogSize::pixels(16, 10)));
    number(&mut h, "Scale", "13.5");
    assert_eq!(fields(&h)["size"], json!(DialogSize::Scale(13.5)), "Scale retains the requested decimal despite pixel rounding");
    let displayed_scale = h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::SpinButton, "Scale").value().unwrap();
    assert_eq!(
        displayed_scale.trim_end_matches('%').trim().parse::<f64>().unwrap(),
        13.5,
        "the displayed percentage remains exact after the field loses focus"
    );
    number(&mut h, "Scale", "50");
    number(&mut h, "Canvas Width", "40");
    number(&mut h, "Canvas Height", "24");
    click(&mut h, Role::Button, "Reset");
    assert_eq!((fields(&h)["canvasWidth"].as_u64(), fields(&h)["canvasHeight"].as_u64()), (Some(16), Some(10)));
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
    let files = Arc::new(craft::host::ScriptedFiles::answering([
        craft::host::Picked::Paths(vec!["first.png".into()]),
        craft::host::Picked::Paths(vec!["second.png".into()]),
    ]));
    let (mut h, writes) = harness_with_files(document(), true, false, files);
    invoke(&mut h, COMMAND);
    number(&mut h, "Scale", "100");
    number(&mut h, "Canvas Width", "40");
    number(&mut h, "Canvas Height", "24");
    click(&mut h, Role::Button, "Export");
    h.run_steps(8);
    {
        let bytes = writes.borrow();
        assert_eq!(bytes.len(), 1, "the first export succeeded");
        assert_eq!(photocraft_codecs::decode(&bytes[0]).unwrap().dimensions(), (40, 24));
    }

    // Reopening on this source still remembers the intentional independent canvas.
    invoke(&mut h, COMMAND);
    assert_eq!(fields(&h)["canvasWidth"], 40);
    assert_eq!(fields(&h)["canvasHeight"], 24);
    let id = h.state().export_open.as_ref().unwrap().dialog;
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(3);

    // A differently sized document must not silently inherit that old canvas crop.
    h.state_mut().run("file.new", json!({"width": 64, "height": 48, "background": "white", "name": "different-source"})).unwrap();
    h.run_steps(4);
    invoke(&mut h, COMMAND);
    assert_eq!((fields(&h)["canvasWidth"].as_u64(), fields(&h)["canvasHeight"].as_u64()), (Some(64), Some(48)));
    click(&mut h, Role::Button, "Export");
    h.run_steps(8);
    let bytes = writes.borrow();
    assert_eq!(bytes.len(), 2, "the second export succeeded");
    assert_eq!(photocraft_codecs::decode(&bytes[1]).unwrap().dimensions(), (64, 48));
}

#[test]
fn old_compact_settings_keep_options_but_not_an_unqualified_canvas() {
    let (mut h, _) = harness(document(), true);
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
fn compact_metadata_and_color_controls_have_real_encoder_effects_and_ignore_quick_export_conversion() {
    use craft::cms::Builtin;
    for (metadata, srgb, embed) in [(false, true, true), (true, true, true), (true, false, true), (true, false, false), (false, false, false)] {
        let mut source = document();
        source.icc_profile = Some(Builtin::DisplayP3.profile().to_bytes());
        source.metadata.xmp = Some(r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">legacy-export-fixture</rdf:li></rdf:Alt></dc:title><dc:description>private-fixture-note</dc:description></rdf:Description></rdf:RDF></x:xmpmeta>"#.into());
        let (mut h, writes) = harness(source.clone(), true);
        h.state_mut().run("prefs.set", json!({"path": "export.convertToSrgb", "value": false})).unwrap();
        invoke(&mut h, COMMAND);
        assert_eq!(
            h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::CheckBox, "Convert to sRGB").accesskit_node().toggled(),
            Some(Toggled::True)
        );
        allow_smaller_file(&mut h);
        click(&mut h, Role::CheckBox, "Smaller File");
        assert_eq!(fields(&h)["smallerFile"], true);
        click(&mut h, Role::RadioButton, if metadata { "Copyright and Contact Info" } else { "None" });
        if !srgb {
            click(&mut h, Role::CheckBox, "Convert to sRGB");
        }
        if embed {
            click(&mut h, Role::CheckBox, "Embed Color Profile");
        }
        assert_eq!(fields(&h)["smallerFile"], !embed && !metadata);
        if embed || metadata {
            h.get_by_label("Smaller File requires Metadata: None and Embed Color Profile off.");
            let ctx = h.ctx.clone();
            let dialog = h.state_mut().framework.dialogs.get_mut::<legacy::HostedLegacyExportAs>().unwrap();
            assert!(dialog.set_json_field(&ctx, "smallerFile", json!(true)).is_err());
        }
        click(&mut h, Role::Button, "Export");
        h.run_steps(8);
        let bytes = writes.borrow();
        assert_eq!(bytes.len(), 1);
        assert_eq!(photocraft_codecs::png_palette(&bytes[0]).unwrap().is_some(), !embed && !metadata);
        let imported = photocraft_io::import("compact.png", &bytes[0]).unwrap().document;
        assert_eq!(imported.icc_profile.is_some(), embed);
        if embed {
            let profile = Profile::parse(imported.icc_profile.as_deref().unwrap()).unwrap();
            assert!(profile.same_colors(if srgb { Builtin::Srgb.profile() } else { Builtin::DisplayP3.profile() }));
        }
        let packet = imported.metadata.xmp.as_deref().unwrap_or("");
        assert_eq!(packet.contains("legacy-export-fixture"), metadata);
        assert!(!packet.contains("private-fixture-note"), "Copyright retains upstream privacy filtering");
        assert!(!h.state().session.prefs().export.convert_to_srgb);
        assert_eq!(*h.state().session.active().unwrap().doc, source);
    }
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
fn the_smaller_file_checkbox_reaches_the_actual_png_encoder() {
    let (mut h, writes) = harness(document(), true);
    invoke(&mut h, COMMAND);
    allow_smaller_file(&mut h);
    click(&mut h, Role::CheckBox, "Smaller File");
    assert_eq!(fields(&h)["smallerFile"], true);
    click(&mut h, Role::Button, "Export");
    h.run_steps(8);
    let bytes = writes.borrow();
    assert_eq!(bytes.len(), 1);
    assert!(photocraft_codecs::png_palette(&bytes[0]).unwrap().is_some(), "the checkbox produced an indexed PNG");
}

#[test]
fn fit_and_zoom_work_in_the_original_compact_layout() {
    let screenshots = std::env::var_os("PHOTOCRAFT_LEGACY_EXPORT_SNAPSHOTS").map(std::path::PathBuf::from);
    let (mut h, _) = harness_rendered(document(), true, screenshots.is_some());
    invoke(&mut h, COMMAND);
    let fit = h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::Button, "Fit to screen").rect();
    let out = h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::Button, "Zoom out").rect();
    assert!(fit.right() <= out.left(), "Fit precedes the zoom controls");
    h.get_by_role_and_label(Role::Dialog, "Export As").get_by_label("Export preview");
    h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::RadioButton, "None");
    h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::CheckBox, "Embed Color Profile");
    number(&mut h, "Zoom", "100");
    let at_100 = h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::SpinButton, "Zoom").value();
    click(&mut h, Role::Button, "Fit to screen");
    assert_ne!(
        h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::SpinButton, "Zoom").value(),
        at_100,
        "Fit changes the magnification of this small generated image"
    );
    if let Some(dir) = screenshots {
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(dir.join("compact-export-as.png")).unwrap();
    }
}

#[test]
fn format_and_control_channel_path_are_effective_but_setting_a_path_does_not_export() {
    let (mut h, writes) = harness(document(), true);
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
    let (mut h, writes) = harness(document(), true);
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
    let (mut h, _) = harness(document(), true);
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
    assert!(export_document(&source, &fields, None, &profile).is_err());
    fields.remove("canvasWidth");
    fields.remove("canvasHeight");
    let error = export_document(&source, &fields, None, &profile).expect_err("without canvas the image limit remains");
    assert!(error.contains("export scale"), "{error}");
    assert_eq!(source, before);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn oversized_compact_ico_canvas_points_to_the_oversized_control() {
    let files = Arc::new(craft::host::ScriptedFiles::held());
    // Keep the success status free from normal flattening warnings.
    let mut source = document();
    source.layers.retain(|layer| layer.name == "Generated blocks");
    let (mut h, writes) = harness_with_files(source, true, false, files.clone());
    for (canvas_width, succeeds) in [(300, false), (32, true)] {
        invoke(&mut h, COMMAND);
        click(&mut h, Role::ComboBox, "Format");
        h.get_by_role_and_label(Role::ListBoxOption, "ICO").click();
        h.run_steps(4);
        assert_eq!(fields(&h)["format"], "ico");
        let embed = h.get_by_role_and_label(Role::Dialog, "Export As").get_by_role_and_label(Role::CheckBox, "Embed Color Profile");
        if embed.accesskit_node().toggled() == Some(Toggled::True) {
            click(&mut h, Role::CheckBox, "Embed Color Profile");
        }
        number(&mut h, "Canvas Width", &canvas_width.to_string());
        assert_eq!(fields(&h)["canvasWidth"], canvas_width);
        assert_eq!(fields(&h)["canvasHeight"], 20);
        click(&mut h, Role::Button, "Export");
        files.answer(craft::host::Picked::Paths(vec!["compact.ico".into()])).unwrap();
        h.state_mut().poll_file_dialog();
        h.run_steps(6);
        assert_eq!(writes.borrow().len(), usize::from(succeeds));
        assert_eq!(h.state().ui.status_error, !succeeds, "{}", h.state().ui.status);
        if !succeeds {
            assert!(h.state().ui.status.contains("canvas size"), "{}", h.state().ui.status);
            assert!(!h.state().ui.status.contains("export scale"));
        } else {
            assert_eq!(photocraft_codecs::decode(&writes.borrow()[0]).unwrap().dimensions(), (32, 20));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn cancelling_a_picker_opening_cannot_export_the_next_compact_dialog() {
    let files = Arc::new(craft::host::ScriptedFiles::held());
    let (mut h, writes) = harness_with_files(document(), true, false, files.clone());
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
fn a_wrong_picker_extension_reports_an_error_without_writing_then_allows_retry() {
    let files = Arc::new(craft::host::ScriptedFiles::held());
    let (mut h, writes) = harness_with_files(document(), true, false, files.clone());
    invoke(&mut h, COMMAND);
    allow_smaller_file(&mut h);
    click(&mut h, Role::CheckBox, "Smaller File");
    click(&mut h, Role::Button, "Export");
    files.answer(craft::host::Picked::Paths(vec!["wrong.jpg".into()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    assert!(writes.borrow().is_empty());
    assert!(h.state().ui.status_error);
    assert!(h.state().ui.status.contains("extension"));
    assert!(h.state().framework.dialogs.get::<legacy::HostedLegacyExportAs>().is_some());
    click(&mut h, Role::Button, "Export");
    files.answer(craft::host::Picked::Paths(vec!["correct.PNG".into()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(5);
    let bytes = writes.borrow();
    assert_eq!(bytes.len(), 1);
    assert!(photocraft_codecs::png_palette(&bytes[0]).unwrap().is_some());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_gui_format_change_invalidates_a_control_path_before_confirm_and_retry() {
    let files = Arc::new(craft::host::ScriptedFiles::held());
    let (mut h, writes) = harness_with_files(document(), true, false, files.clone());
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
    let (mut h, writes) = harness_with_files(source, true, false, files.clone());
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
    let (mut h, writes) = harness_with_files(source, true, false, files.clone());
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
    let (mut h, writes) = harness_with_files(source, true, false, files);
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
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_format_change_under_an_open_picker_says_why_its_answer_is_not_exported() {
    let files = Arc::new(craft::host::ScriptedFiles::held());
    let (mut h, writes) = harness_with_files(document(), true, false, files.clone());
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
    let (mut h, _) = harness(document(), true);
    h.state_mut().framework.use_number_region("de-DE");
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
    let (mut h, _) = harness(document(), true);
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
    let (mut h, writes) = harness(source, true);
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

#[test]
fn sizes_stay_within_what_the_export_can_write() {
    let (mut h, _) = harness(document(), true);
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
