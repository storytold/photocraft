use super::*;
use crate::{Services, menus};
use craft::host::{Picked, ScriptedFiles};
use craft::ui::runtime::drag::OsFile;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Document;
use photocraft_engine::actions_cmds::ActionsExt;
use photocraft_geom::Size;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Writes recorded by the fake writer: (path, bytes).
type Written = Rc<RefCell<Vec<(String, Vec<u8>)>>>;

/// An app whose importer names the document after the file (like `photocraft-io`) and reports a
/// warning for names containing "warn", and fails for bytes "bad"; the exporter warns for ".png"
/// and the writer records what it wrote. Its file picks answer with `answers`, in order; a pick past the
/// last answer is cancelled.
fn app_with(answers: Vec<Picked>) -> (Box<PhotocraftApp>, Written) {
    app_over(Arc::new(ScriptedFiles::answering(answers)))
}

/// [`app_with`] over a file service the test keeps, to read the requests it was asked. The framework takes the
/// service when the app is built.
fn app_over(files: Arc<ScriptedFiles>) -> (Box<PhotocraftApp>, Written) {
    let written: Written = Rc::default();
    let w = written.clone();
    let services = Services {
        import: Some(Box::new(|name: &str, bytes: &[u8], _opts: &photocraft_io::ImportOptions| {
            if bytes == b"bad" {
                return Err("not an image".into());
            }
            let warnings = if name.contains("warn") { vec!["Adjustment layer \"Curves 1\" was flattened".to_string()] } else { Vec::new() };
            Ok((Document::new(name, Size::new(4, 4), ColorMode::Rgb, SampleType::U8), warnings))
        })),
        export: Some(Box::new(|_doc: &Document, path: &str, _s: &crate::ExportSettings| {
            let warnings = if path.ends_with(".png") { vec!["Layers were flattened".to_string()] } else { Vec::new() };
            Ok((b"out".to_vec(), warnings))
        })),
        files: Some(files),
        write: Some(Box::new(move |p: &str, b: &[u8]| {
            w.borrow_mut().push((p.to_string(), b.to_vec()));
            Ok(())
        })),
        ..Default::default()
    };
    (PhotocraftApp::new(photocraft_engine::Session::new(), services), written)
}

/// The end of a frame: the dialog asked for is shown, and its answer acted on.
fn answer(app: &mut PhotocraftApp) {
    app.poll_file_dialog();
}

/// The pick answered with the files at `paths`.
fn chosen(paths: &[String]) -> Picked {
    Picked::Paths(paths.iter().map(std::path::PathBuf::from).collect())
}

/// Files named `names` (holding `bytes`) in a fresh directory for `tag`: (directory, paths).
fn files(tag: &str, names: &[&str], bytes: &[u8]) -> (std::path::PathBuf, Vec<String>) {
    // A private, unpredictable directory (callers remove it): a planted symlink cannot redirect the writes.
    let dir = tempfile::Builder::new().prefix(&format!("photocraft-file-open-{tag}-")).tempdir().unwrap().keep();
    let paths = names
        .iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        })
        .collect();
    (dir, paths)
}

#[test]
fn display_name_is_the_file_name() {
    assert_eq!(display_name("/a/b/photo.psd"), "photo.psd");
    assert_eq!(display_name("photo.psd"), "photo.psd");
    assert_eq!(display_name(""), "");
    assert_eq!(display_name("/"), "/");
}

#[test]
fn open_file_sets_name_path_and_recent() {
    let (mut app, _) = app_with(Vec::new());
    let w = app.open_file("/pics/cat.psd", b"x").unwrap();
    assert!(w.is_empty());
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.name, "cat.psd");
    assert_eq!(st.path.as_deref(), Some("/pics/cat.psd"));
    assert_eq!(*app.ui.recent_files, vec!["/pics/cat.psd".to_string()]);
    assert!(!app.ui.status_error);
    assert!(app.ui.notices.is_empty());
}

/// A `.tx` render texture opens read-only on the inline and automation paths too (the
/// background open gets it from the importer): Save asks for a new file instead of writing a
/// plain TIFF over the texture.
#[test]
fn tx_texture_does_not_acquire_its_path() {
    let img = photocraft_codecs::Image::from_u8(2, 2, photocraft_codecs::ChannelLayout::Gray, vec![40; 4]).unwrap();
    let tiff = photocraft_codecs::encode(&img, photocraft_codecs::Format::Tiff, &Default::default()).unwrap();
    for automation in [false, true] {
        let (mut app, _written) = app_with(vec![Picked::Cancelled]);
        if automation {
            app.open_automation_bytes("wall.tx", &tiff).unwrap();
        } else {
            app.open_file("/tex/wall.tx", &tiff).unwrap();
        }
        let st = app.session.active().unwrap();
        assert!(st.source_read_only, "automation: {automation}");
        assert!(st.path.is_none(), "automation: {automation}");
        assert!(st.source_filename.is_none(), "automation: {automation}");
        assert_eq!(menus::invoke(&mut app, &egui::Context::default(), "file.save", json!({})).unwrap(), json!({"fileDialog": "save"}));
    }
    // The same bytes under a TIFF name keep their path, as before.
    let (mut app, _written) = app_with(vec![Picked::Cancelled]);
    app.open_file("/tex/wall.tif", &tiff).unwrap();
    assert!(!app.session.active().unwrap().source_read_only);
}

#[test]
fn affinity_preview_does_not_acquire_the_source_path_even_when_renamed() {
    for automation in [false, true] {
        for path in ["/pics/source.af", "/pics/renamed.psd"] {
            let (mut app, written) = app_with(vec![Picked::Cancelled]);
            // The fake importer supplies the preview; its source signature controls path policy.
            if automation {
                app.open_automation_bytes(&display_name(path), b"\x00\xffKA").unwrap();
                app.opened_from(path);
            } else {
                app.open_file(path, b"\x00\xffKA").unwrap();
            }
            assert!(app.session.active().unwrap().source_read_only);
            assert!(app.session.active().unwrap().path.is_none());
            assert_eq!(app.ui.recent_files.first().map(String::as_str), Some(path));
            // Save asks for a new file (cancelled here) instead of writing over the source.
            let ctx = app.ctx().clone();
            assert_eq!(menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap(), json!({"fileDialog": "save"}));
            answer(&mut app);
            assert!(written.borrow().is_empty());
        }
    }
}

#[test]
fn file_open_dialog_sets_path_so_save_writes_in_place() {
    // The dialog returns a full path: the document is named after the file, not the path.
    let (dir, paths) = files("in-place", &["cat.psd"], b"x");
    let (mut app, written) = app_with(vec![chosen(&paths)]);
    let ctx = app.ctx().clone();
    assert_eq!(menus::invoke(&mut app, &ctx, "file.open", json!({})).unwrap(), json!({"fileDialog": "open"}));
    answer(&mut app);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.name, "cat.psd");
    assert_eq!(st.path.as_ref(), paths.first());
    assert_eq!(app.ui.recent_files.first(), paths.first());
    // File › Save goes straight back to the file, without a dialog.
    let r = menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    assert_eq!(r["path"], paths[0]);
    assert!(!app.file_dialog_open());
    assert_eq!(written.borrow().last().map(|(p, _)| p), paths.first());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_open_dialog_opens_every_selected_path() {
    let (dir, paths) = files("issue-595", &["one.psd", "two.png"], b"x");
    let (mut app, _) = app_with(vec![chosen(&paths)]);

    menus::invoke(&mut app, &egui::Context::default(), "file.open", json!({})).unwrap();
    answer(&mut app);

    assert_eq!(app.session.documents().len(), 2);
    assert_eq!(
        app.session.documents().iter().map(|doc| doc.path.as_deref()).collect::<Vec<_>>(),
        paths.iter().map(|path| Some(path.as_str())).collect::<Vec<_>>()
    );
    assert_eq!(*app.ui.recent_files, vec![paths[1].clone(), paths[0].clone()]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancelling_file_open_opens_nothing() {
    let (mut app, _) = app_with(vec![Picked::Cancelled]);

    menus::invoke(&mut app, &egui::Context::default(), "file.open", json!({})).unwrap();
    answer(&mut app);

    assert!(app.session.documents().is_empty());
    assert!(!app.ui.status_error, "Cancel is not an error");
    assert!(!app.file_dialog_open());
}

#[test]
fn the_web_hands_over_contents_rather_than_paths() {
    let (mut app, _) = app_with(vec![Picked::Contents(vec![("cat.png".into(), b"x".to_vec())])]);
    menus::invoke(&mut app, &egui::Context::default(), "file.open", json!({})).unwrap();
    answer(&mut app);
    let st = app.session.active().unwrap();
    assert_eq!((st.doc.name.as_str(), st.path.as_deref()), ("cat.png", None));
}

#[test]
fn pathless_import_save_uses_source_filename_without_using_a_new_document_title() {
    let image = photocraft_codecs::Image::from_u8(4, 4, photocraft_codecs::ChannelLayout::Rgb, vec![120; 4 * 4 * 3]).unwrap();
    let jpeg = photocraft_codecs::encode(&image, photocraft_codecs::Format::Jpeg, &Default::default()).unwrap();
    let tiff = photocraft_codecs::encode(&image, photocraft_codecs::Format::Tiff, &Default::default()).unwrap();
    let files = Arc::new(ScriptedFiles::held());
    let (mut app, written) = app_over(files.clone());
    app.services.import =
        Some(Box::new(|name, bytes, opts| photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())));

    for (name, bytes) in [("photo.jpg", jpeg.as_slice()), ("scan.tiff", tiff.as_slice())] {
        app.open_bytes(name, bytes).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.path, None);
        assert_eq!(st.source_filename.as_deref(), Some(name));
        for command in ["file.save", "file.saveAs"] {
            menus::invoke(&mut app, &egui::Context::default(), command, json!({})).unwrap();
            let request = files.requests().pop().expect("save picker request");
            assert_eq!(request.file_name.as_deref(), Some(name), "{command} for {name}");
            files.answer(Picked::Cancelled).unwrap();
            answer(&mut app);
        }
        if name == "photo.jpg" {
            app.run("layer.new.layer", json!({})).unwrap();
            menus::invoke(&mut app, &egui::Context::default(), "file.saveAs", json!({})).unwrap();
            let request = files.requests().pop().expect("layered JPEG save picker request");
            assert_eq!(request.file_name.as_deref(), Some("photo.psd"), "layered JPEG must keep the editable layered format");
            files.answer(Picked::Cancelled).unwrap();
            answer(&mut app);
        }
    }

    let psdt = photocraft_io::export(&app.session.active().unwrap().doc, "poster.psb", &Default::default()).unwrap().bytes;
    app.open_bytes("poster.psdt", &psdt).unwrap();
    assert_eq!(app.session.active().unwrap().source_filename, None, "templates stay untitled for save suggestions");

    let psb_doc = app.session.active().unwrap().doc.clone();
    let psb = photocraft_io::export(&psb_doc, "poster.psb", &Default::default()).unwrap().bytes;
    app.open_bytes("poster.psb", &psb).unwrap();
    for command in ["file.save", "file.saveAs"] {
        menus::invoke(&mut app, &egui::Context::default(), command, json!({})).unwrap();
        let request = files.requests().pop().expect("save picker request");
        assert_eq!(request.file_name.as_deref(), Some("poster.psb"), "{command}");
        files.answer(Picked::Cancelled).unwrap();
        answer(&mut app);
    }

    app.run("file.new", json!({"width": 4, "height": 4, "name": "mockup.v4"})).unwrap();
    assert_eq!(app.session.active().unwrap().source_filename, None);
    menus::invoke(&mut app, &egui::Context::default(), "file.saveAs", json!({})).unwrap();
    let request = files.requests().pop().expect("save picker request");
    assert_eq!(request.file_name.as_deref(), Some("mockup.psd"));
    files.answer(Picked::Cancelled).unwrap();
    answer(&mut app);
    assert!(written.borrow().is_empty(), "cancelled picker does not write");
}

#[test]
fn the_web_opens_every_selected_file() {
    let files = vec![("one.png".into(), b"x".to_vec()), ("broken.png".into(), b"bad".to_vec()), ("two.jpg".into(), b"x".to_vec())];
    let (mut app, _) = app_with(vec![Picked::Contents(files)]);
    menus::invoke(&mut app, &egui::Context::default(), "file.open", json!({})).unwrap();
    answer(&mut app);
    // Each good file is its own tab; the broken one is reported without stopping the rest.
    let names: Vec<_> = app.session.documents().iter().map(|st| st.doc.name.as_str()).collect();
    assert_eq!(names, ["one.png", "two.jpg"]);
    assert!(open_error_messages(&app).iter().any(|message| message.contains("broken.png")), "{:?}", app.ui.notices);
}

/// #5749: the web shell reads dropped files itself, so it asks where they landed: image files
/// dropped on the canvas are placed from their bytes, presets and drops elsewhere are opened.
#[test]
fn web_drops_onto_the_canvas_are_placed_from_their_bytes() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let names = vec!["photo.png".to_string(), "brushes.abr".to_string()];
    // No pointer known: nothing is placed.
    assert_eq!(app.dropped_on_canvas(&ctx, &names).0, [false, false]);
    let at = Rc::new(std::cell::Cell::new(egui::pos2(400.0, 300.0)));
    let reported = at.clone();
    app.services.cursor_pos = Some(Box::new(move |_: &egui::Context| Some(reported.get())));
    assert_eq!(app.dropped_on_canvas(&ctx, &names).0, [true, false]);
    at.set(egui::pos2(20.0, 20.0));
    assert_eq!(app.dropped_on_canvas(&ctx, &names).0, [false, false], "off the canvas: opened");
    let layers = layer_count(&app);
    let doc = app.session.active().unwrap().doc.id;
    app.drop_places.push_back((doc, crate::file_open::DropPlace::Bytes("photo.png".into(), png_bytes(4, 3))));
    app.drop_places.push_back((doc, crate::file_open::DropPlace::Bytes("bad.png".into(), b"bad".to_vec())));
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 1);
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
    crate::transform_tool::commit(&mut app);
    // The undecodable one is reported, not placed.
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 1);
    assert!(app.ui.notices.iter().any(|n| n.tone == craft::theme::variant::Tone::Bad && n.title.contains("bad.png")), "{:?}", app.ui.notices);
    assert!(app.drop_places.is_empty());
}

#[test]
fn web_drop_does_not_commit_an_isolated_channel_transform() {
    let ctx = egui::Context::default();
    let mut app = app_with_canvas();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color":"#123456"})).unwrap();
    app.run("channel.target", json!({"channel":"green"})).unwrap();
    crate::transform_tool::begin(&mut app, &ctx).unwrap();
    let shifted = app.ui.transform.as_ref().unwrap().quad_array().map(|[x, y]| [x + 1.0, y]);
    crate::channel_transform_preview::edit(&mut app, |t| {
        t.quad = shifted;
    });
    let captured = app.ui.transform.clone();
    let before = app.session.active().unwrap().doc.clone();
    let steps = history_steps(&app);
    let layers = layer_count(&app);
    let view = app.session.active().unwrap().channel_view.clone();
    app.services.cursor_pos = Some(Box::new(|_| Some(egui::pos2(400.0, 300.0))));
    assert_eq!(app.dropped_on_canvas(&ctx, &["next.png".into()]), (vec![true], None));
    assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
    assert_eq!(history_steps(&app), steps);
    assert_eq!(app.session.active().unwrap().channel_view, view);
    assert_eq!(app.ui.transform, captured);
    assert!(photocraft_engine::channel_transform::locked(&app.session));
    app.drop_places.push_back((app.session.active().unwrap().doc.id, crate::file_open::DropPlace::Bytes("next.png".into(), png_bytes(2, 2))));
    app.place_next_dropped(&ctx);
    assert_eq!(app.drop_places.len(), 1);
    crate::transform_tool::cancel(&mut app);
    app.place_next_dropped(&ctx);
    assert!(app.drop_places.is_empty());
    assert_eq!(layer_count(&app), layers + 1);
}

#[test]
fn pcraft_documents_save_in_place_but_flat_files_ask() {
    let (mut app, written) = app_with(vec![Picked::Cancelled]);
    let ctx = egui::Context::default();
    app.open_file("/pics/work.pcraft", b"x").unwrap();
    let r = menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    assert_eq!(r["path"], "/pics/work.pcraft");
    assert_eq!(written.borrow().len(), 1);
    // A PNG goes through Save As (cancelled here), not silently flattened over the original.
    app.open_file("/pics/flat.png", b"x").unwrap();
    assert_eq!(menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap(), json!({"fileDialog": "save"}));
    answer(&mut app);
    assert_eq!(written.borrow().len(), 1);
    assert!(!app.ui.status_error);
}

/// #5733: like Photoshop's Save, a flat file still holding the whole document (one plain layer
/// it can store) is written back in place; once it would lose something (a second layer, or
/// transparency a JPEG can't keep) Save goes through Save As.
#[test]
fn a_flat_file_that_keeps_the_document_saves_in_place() {
    let (mut app, written) = app_with(vec![Picked::Cancelled; 2]);
    let ctx = egui::Context::default();
    app.open_file("/pics/flat.png", b"x").unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let r = menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    assert_eq!(r["path"], "/pics/flat.png", "{r}");
    assert_eq!(written.borrow().len(), 1);
    // A second layer: PNG can't keep it, so Save asks (cancelled).
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap(), json!({"fileDialog": "save"}));
    answer(&mut app);
    assert_eq!(written.borrow().len(), 1);
    // A JPEG with one transparent-capable layer that isn't the Background: JPEG has no alpha.
    app.open_file("/pics/photo.jpg", b"x").unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap(), json!({"fileDialog": "save"}));
    answer(&mut app);
    assert_eq!(written.borrow().len(), 1);
}

/// #5733: Save doesn't write one image back over a file that held more (here a two-size icon;
/// animations and multi-page TIFFs are recorded the same way), nor through an encoder that
/// quantises (GIF), nor a Grayscale document into a format that stores only colour.
#[test]
fn save_in_place_skips_files_it_would_write_back_with_less() {
    let (mut app, written) = app_with(vec![Picked::Cancelled; 3]);
    app.services.import = Some(Box::new(|name: &str, bytes: &[u8], _opts: &photocraft_io::ImportOptions| {
        photocraft_io::import(name, bytes).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
    }));
    let ctx = egui::Context::default();
    let save = |app: &mut PhotocraftApp| menus::invoke(app, &ctx, "file.save", json!({})).unwrap();
    // One icon size: written back.
    app.open_file("/pics/one.ico", &ico(1)).unwrap();
    assert_eq!(save(&mut app)["path"], "/pics/one.ico");
    assert_eq!(written.borrow().len(), 1);
    // Two sizes: the document holds one, so Save asks (cancelled).
    app.open_file("/pics/two.ico", &ico(2)).unwrap();
    assert_eq!(save(&mut app), json!({"fileDialog": "save"}));
    answer(&mut app);
    // A recorded Save played on it doesn't write over the other sizes either.
    assert!(app.replay_save("file.save", &json!({})).is_err());
    // A GIF: its palette and on/off transparency would lose colours.
    app.open_file("/pics/still.gif", &gif_bytes()).unwrap();
    assert_eq!(save(&mut app), json!({"fileDialog": "save"}));
    answer(&mut app);
    // Grayscale in a BMP, which stores only colour.
    app.open_file("/pics/gray.bmp", &png_bytes(4, 3)).unwrap();
    app.run("image.mode.grayscale", json!({})).unwrap();
    assert_eq!(save(&mut app), json!({"fileDialog": "save"}));
    answer(&mut app);
    assert_eq!(written.borrow().len(), 1);
}

/// #5733: Save doesn't write in place where the format's writer would drop what the document has:
/// a gray layer's transparency in DPX, an embedded colour profile in BMP, or a clipped layer.
#[test]
fn save_in_place_skips_alpha_profiles_and_layer_state_the_file_would_drop() {
    let (mut app, written) = app_with(vec![Picked::Cancelled; 3]);
    let ctx = egui::Context::default();
    let edit = |app: &mut PhotocraftApp, f: &dyn Fn(&mut Document)| f(std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()));
    // An RGB layer with transparency: DPX keeps its alpha, so it is written back.
    app.open_file("/pics/rgb.dpx", b"x").unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap()["path"], "/pics/rgb.dpx");
    assert_eq!(written.borrow().len(), 1);
    // A gray one: DPX writes gray without alpha.
    app.open_file("/pics/gray.dpx", b"x").unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    edit(&mut app, &|d| d.mode = ColorMode::Grayscale);
    assert_eq!(menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap(), json!({"fileDialog": "save"}));
    answer(&mut app);
    // A profile BMP can't embed.
    app.open_file("/pics/tagged.bmp", b"x").unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    edit(&mut app, &|d| d.icc_profile = Some(std::sync::Arc::new(vec![0; 128])));
    assert_eq!(menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap(), json!({"fileDialog": "save"}));
    answer(&mut app);
    // A clipped layer: the flat file keeps only its pixels.
    app.open_file("/pics/clipped.png", b"x").unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    edit(&mut app, &|d| d.layers[0].clipped = true);
    assert_eq!(menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap(), json!({"fileDialog": "save"}));
    answer(&mut app);
    assert_eq!(written.borrow().len(), 1);
}

/// An icon file whose `entries` directory entries all point at one 4×3 PNG image.
fn ico(entries: u16) -> Vec<u8> {
    let one = export_as(&png_bytes(4, 3), "i.ico");
    // ICONDIR (6 bytes) + one 16-byte ICONDIRENTRY whose last 4 bytes are the image offset.
    let (entry, image) = (&one[6..22], &one[22..]);
    let offset = 6 + 16 * u32::from(entries);
    let mut out = vec![0, 0, 1, 0];
    out.extend(entries.to_le_bytes());
    for _ in 0..entries {
        out.extend(&entry[..12]);
        out.extend(offset.to_le_bytes());
    }
    out.extend(image);
    out
}

/// A one-frame GIF.
fn gif_bytes() -> Vec<u8> {
    export_as(&png_bytes(4, 3), "g.gif")
}

/// `bytes` (a PNG) re-encoded for the file name `name`.
fn export_as(bytes: &[u8], name: &str) -> Vec<u8> {
    let doc = photocraft_io::import("p.png", bytes).unwrap().document;
    photocraft_io::export(&doc, name, &Default::default()).unwrap().bytes
}

#[test]
fn templates_open_as_new_untitled_documents() {
    let files = Arc::new(ScriptedFiles::answering([Picked::Cancelled]));
    let (mut app, written) = app_over(files.clone());
    let ctx = egui::Context::default();
    app.open_file("/pics/card.PSDT", b"x").unwrap();
    app.open_file("/pics/card.psdt", b"x").unwrap();
    let names: Vec<_> = app.session.documents().iter().map(|d| d.doc.name.clone()).collect();
    assert_eq!(names, ["Untitled-1", "Untitled-2"]);
    assert!(app.session.documents().iter().all(|d| d.path.is_none()));
    assert_eq!(app.ui.recent_files.first().map(String::as_str), Some("/pics/card.psdt"));
    // File › Save asks for a new name (cancelled here) rather than suggesting the template.
    menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    answer(&mut app);
    let asked: Vec<_> = files.requests().into_iter().map(|r| r.file_name).collect();
    assert_eq!(asked, [Some("Untitled-2.psd".to_string())]);
    assert!(written.borrow().is_empty());
}

#[test]
fn import_warnings_reach_status_notice_and_control_response() {
    let (dir, paths) = files("warn", &["warn.psd"], b"x");
    let p = paths[0].clone();
    let (mut app, _) = app_with(Vec::new());
    let ctx = egui::Context::default();
    let r = menus::invoke(&mut app, &ctx, "file.open", json!({ "path": p })).unwrap();
    assert_eq!(r["warnings"][0], "Adjustment layer \"Curves 1\" was flattened");
    assert!(app.ui.status.contains("was flattened"), "{}", app.ui.status);
    assert!(app.ui.status_error);
    assert_eq!(app.ui.notices.len(), 1);
    assert_ne!(app.ui.notices[0].tone, craft::theme::variant::Tone::Bad);
    assert_eq!(app.ui.notices[0].lines.len(), 1);
    // The document still opened, with its path.
    assert_eq!(app.session.active().and_then(|s| s.path.clone()), Some(p));
    let _ = std::fs::remove_dir_all(&dir);
}

/// An inline open shows the fonts it left out, not only returns them.
#[test]
fn skipped_document_fonts_reach_the_notice_of_an_inline_open() {
    let (dir, paths) = files("skipped-fonts", &["flat.png"], b"x");
    let folder = dir.join(photocraft_engine::document_fonts::FOLDER);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("broken.ttf"), b"not a font").unwrap();
    let (mut app, _) = app_with(Vec::new());
    app.background_jobs = false;
    let warnings = app.open_path(&paths[0]).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let skipped = |w: &String| w.contains(photocraft_engine::document_fonts::FOLDER);
    assert!(warnings.iter().any(skipped), "{warnings:?}");
    assert!(app.ui.notices.iter().any(|n| n.lines.iter().any(skipped)), "{:?}", app.ui.notices);
}

#[test]
fn export_warnings_reach_status_notice_and_control_response() {
    let (mut app, _) = app_with(Vec::new());
    let ctx = egui::Context::default();
    app.open_file("/pics/cat.psd", b"x").unwrap();
    // File › Save with a path: Save As refuses a PNG that can't keep the document (#26060).
    let r = menus::invoke(&mut app, &ctx, "file.save", json!({ "path": "/pics/cat.png" })).unwrap();
    assert_eq!(r["path"], "/pics/cat.png");
    assert_eq!(r["warnings"][0], "Layers were flattened");
    assert!(app.ui.status.contains("Saved cat.png"), "{}", app.ui.status);
    assert_eq!(app.ui.notices.len(), 1);
    // No warnings: no notice, and the response says so.
    let r = menus::invoke(&mut app, &ctx, "file.saveAs", json!({ "path": "/pics/cat.psd" })).unwrap();
    assert_eq!(r["warnings"], json!([]));
    assert_eq!(app.ui.notices.len(), 1);
}

#[test]
fn open_failures_are_errors_and_leave_no_document() {
    let (dir, paths) = files("broken", &["broken.psd"], b"bad");
    let (mut app, _) = app_with(vec![chosen(&paths)]);
    let ctx = egui::Context::default();
    menus::invoke(&mut app, &ctx, "file.open", json!({})).unwrap();
    answer(&mut app);
    assert!(app.session.documents().is_empty());
    assert!(app.ui.recent_files.is_empty());
    assert!(app.ui.status_error);
    assert!(app.ui.status.starts_with("Couldn't open broken.psd"), "{}", app.ui.status);
    assert_eq!(open_error_messages(&app).len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_picked_file_that_cannot_be_read_is_reported_like_any_open_failure() {
    let missing = std::env::temp_dir().join("photocraft-missing-dir").join("big.psb").to_string_lossy().into_owned();
    let picked = || chosen(std::slice::from_ref(&missing));
    let (mut app, _) = app_with(vec![picked(), picked(), Picked::Cancelled]);
    app.open_dialog_file().unwrap();
    answer(&mut app);
    assert!(app.session.documents().is_empty());
    assert!(app.ui.status_error);
    let messages = open_error_messages(&app);
    assert_eq!(messages.len(), 1);
    assert!(messages[0].starts_with("Couldn't open big.psb: "), "{}", messages[0]);
    // Commands that read a picked file (scripts, notes, Place) fail with the file's name.
    app.ui.status_error = false;
    app.pick_file_bytes(|_, _, _| Err("read".into())).unwrap();
    answer(&mut app);
    assert!(app.ui.status_error && app.ui.status.starts_with("big.psb: "), "{}", app.ui.status);
    app.ui.status_error = false;
    app.pick_file_bytes(|_, _, _| Err("read".into())).unwrap();
    answer(&mut app);
    assert!(!app.ui.status_error, "cancelled");
}

#[test]
fn open_paths_reports_each_failure_without_panicking() {
    let (mut app, _) = app_with(Vec::new());
    let missing = std::env::temp_dir().join("photocraft-definitely-missing-file.psd").to_string_lossy().to_string();
    let dir = std::env::temp_dir().to_string_lossy().to_string();
    let n = app.open_paths(&[missing, String::new(), dir, "\u{0}".into()]);
    assert_eq!(n, 0);
    assert!(app.session.documents().is_empty());
    assert!(app.ui.status_error);
    let messages = open_error_messages(&app);
    assert_eq!(messages.len(), 1, "one grouped alert for the batch's failures: {messages:?}");
    assert_eq!(messages[0].lines().count(), 4, "every failure is a line of it: {}", messages[0]);
    assert!(app.ui.notices.is_empty());
    // Bad control params error instead of panicking.
    let ctx = egui::Context::default();
    assert!(menus::invoke(&mut app, &ctx, "file.open", json!({ "path": "" })).is_err());
}

#[test]
fn os_open_events_open_files_with_paths() {
    let dir = std::env::temp_dir().join(format!("photocraft-os-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.psd");
    let b = dir.join("b.png");
    std::fs::write(&a, b"x").unwrap();
    std::fs::write(&b, b"x").unwrap();
    let paths: Vec<String> = [&a, &b].iter().map(|p| p.to_string_lossy().to_string()).collect();
    let (mut app, _) = app_with(Vec::new());
    let mut queue = vec![OsEvent::Open(paths.clone())];
    app.services.os_events = Some(Box::new(move || std::mem::take(&mut queue)));
    let ctx = egui::Context::default();
    app.drain_os_events(&ctx);
    assert_eq!(app.session.documents().len(), 2);
    assert_eq!(app.session.active().and_then(|s| s.path.clone()).as_deref(), Some(paths[1].as_str()));
    assert_eq!(*app.ui.recent_files, vec![paths[1].clone(), paths[0].clone()]);
    // Drained: a second poll opens nothing more.
    app.drain_os_events(&ctx);
    assert_eq!(app.session.documents().len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The viewport commands an `Open` event sends, on a context the runtime is installed on (the window
/// host refuses commands otherwise).
fn raise_commands() -> Vec<egui::ViewportCommand> {
    let (mut app, _) = app_with(Vec::new());
    let mut queue = vec![OsEvent::Open(Vec::new())];
    app.services.os_events = Some(Box::new(move || std::mem::take(&mut queue)));
    let ctx = egui::Context::default();
    // PLAN: assumed `setup_context` installs the runtime whose shell reports window commands
    PhotocraftApp::setup_context(&ctx, Default::default());
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| app.drain_os_events(ui.ctx()));
    out.textures_delta.clear();
    out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default()
}

#[test]
fn an_os_open_raises_the_root_window() {
    // The minimize-restore and the Wayland attention request are the window host's (dl.K16).
    let commands = raise_commands();
    assert!(commands.contains(&egui::ViewportCommand::Focus), "{commands:?}");
}

#[test]
fn os_quit_and_empty_events_do_not_panic() {
    let (mut app, _) = app_with(Vec::new());
    let mut queue = vec![OsEvent::Open(Vec::new()), OsEvent::Quit];
    app.services.os_events = Some(Box::new(move || std::mem::take(&mut queue)));
    app.drain_os_events(&egui::Context::default());
    assert!(app.session.documents().is_empty());
}

/// A dropped file as the drop targets hand it over: an absolute `path` is a native drop (path, no bytes); any other
/// path is a drop that carries its `bytes` (none for `Err`).
fn dropped(path: impl Into<std::path::PathBuf>, bytes: Result<Vec<u8>, String>) -> OsFile {
    let path = path.into();
    let mut f = OsFile::default();
    f.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if path.is_absolute() {
        f.path = Some(path);
    } else {
        f.bytes = bytes.ok().map(Into::into);
    }
    f
}

fn doc_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.documents().iter().map(|d| d.doc.name.clone()).collect()
}

#[test]
fn dropped_files_open_with_path_and_recent() {
    let (mut app, _) = app_with(Vec::new());
    let dir = std::env::temp_dir().join(format!("photocraft-drop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let abs = dir.join("dropped.psd");
    std::fs::write(&abs, b"x").unwrap();
    let abs_s = abs.to_string_lossy().to_string();
    // Dropped where the pointer can't be read: each file opens as a document.
    app.open_dropped(
        &egui::Context::default(),
        vec![
            // A desktop drop (absolute path) is read from disk like File › Open (#375), never
            // through egui's whole-file `std::fs::read`.
            dropped(abs, Err("egui's reader must not be used".into())),
            // Unreadable and undecodable drops are errors; no path means no recent entry.
            // They open in name order: "dropped" (no name), dropped.psd, rel.psd, unreadable.psd.
            dropped("unreadable.psd", Err("permission denied".into())),
            dropped("rel.psd", Ok(b"x".to_vec())),
            dropped("", Ok(b"bad".to_vec())),
        ],
        DropTo::Window,
    );
    assert_eq!(app.session.documents().len(), 2);
    assert_eq!(app.session.documents()[0].path.as_deref(), Some(abs_s.as_str()));
    assert_eq!(app.session.documents()[0].doc.name, "dropped.psd");
    assert_eq!(app.session.documents()[1].path, None);
    assert_eq!(*app.ui.recent_files, vec![abs_s]);
    assert!(app.ui.status_error);
    // The alerts come in the order the files open, and the status shows the last.
    assert_eq!(open_error_messages(&app), ["Couldn't open dropped: not an image", "Couldn't open unreadable.psd: couldn't read the file"]);
    assert!(app.ui.notices.is_empty(), "open failures use modal alerts, not corner notices");
    assert_eq!(app.ui.status, "Couldn't open unreadable.psd: couldn't read the file");
    let _ = std::fs::remove_dir_all(&dir);
}

/// PNG bytes of a white `w`×`h` image.
fn png_bytes(w: u32, h: u32) -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": w, "height": h, "background": "white"})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes
}

/// An app with one open document whose canvas showed at (100, 50)–(700, 550) last frame.
fn app_with_canvas() -> Box<PhotocraftApp> {
    let (mut app, _) = app_with(Vec::new());
    app.open_bytes("canvas.psd", b"x").unwrap();
    app.drop_canvas_rect = Some(egui::Rect::from_min_max(egui::pos2(100.0, 50.0), egui::pos2(700.0, 550.0)));
    app
}

fn layer_count(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn history_steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// As in the reference app, files dropped on the canvas are placed one at a time, each in Free
/// Transform; the next is placed once the previous transform is committed or cancelled.
#[test]
fn files_dropped_onto_the_canvas_are_placed_in_free_transform_one_by_one() {
    let dir = std::env::temp_dir().join(format!("photocraft-drop-place-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let abs = dir.join("photo.png");
    std::fs::write(&abs, png_bytes(200, 100)).unwrap();
    let svg = dir.join("logo.svg");
    std::fs::write(&svg, b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"10\"><rect width=\"20\" height=\"10\" fill=\"red\"/></svg>")
        .unwrap();
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let (layers, steps) = (layer_count(&app), history_steps(&app));
    app.open_dropped(
        &ctx,
        vec![
            // Read from its path, placed like File › Place Embedded (fitted to the canvas).
            dropped(abs, Err("egui's reader must not be used".into())),
            // Undecodable: an error, skipped.
            dropped("bad.png", Ok(b"bad".to_vec())),
            // No path: placed from the dropped bytes.
            dropped("small.png", Ok(png_bytes(2, 2))),
        ],
        DropTo::Canvas { at: None },
    );
    app.place_next_dropped(&ctx);
    assert_eq!(app.session.documents().len(), 1, "drops onto the canvas don't open documents");
    assert_eq!(layer_count(&app), layers + 1, "one at a time");
    let t = app.ui.transform.as_ref().expect("the placed layer is in Free Transform");
    assert_eq!(t.made, Some(crate::state::MadeLayer::Place));
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "photo");
    // ↩ without changes: the place stays as it is.
    crate::transform_tool::commit(&mut app);
    assert_eq!((layer_count(&app), history_steps(&app)), (layers + 1, steps + 1));
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Place Embedded Smart Object"));
    // Next frame: the undecodable file is reported, the next one placed and transformed.
    app.place_next_dropped(&ctx);
    assert_eq!(app.ui.notices.iter().filter(|n| n.tone == craft::theme::variant::Tone::Bad).count(), 1);
    assert_eq!(layer_count(&app), layers + 2);
    let st = app.session.active().unwrap();
    let top = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(top.name, "small");
    assert!(matches!(top.content, photocraft_doc::LayerContent::Smart(_)));
    // Esc takes the place back, leaving nothing to redo.
    crate::transform_tool::cancel(&mut app);
    assert_eq!((layer_count(&app), history_steps(&app)), (layers + 1, steps + 1));
    assert!(!app.session.active().unwrap().history.can_redo());
    app.place_next_dropped(&ctx);
    assert!(app.ui.transform.is_none() && app.drop_places.is_empty());
    assert!(app.ui.recent_files.is_empty(), "placing isn't opening");
    app.open_dropped(&ctx, vec![dropped(svg, Err("egui's reader must not be used".into()))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    let st = app.session.active().unwrap();
    let placed_svg = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(placed_svg.name, "logo");
    assert!(matches!(placed_svg.content, photocraft_doc::LayerContent::Smart(_)), "SVG drops use Place Embedded");
    assert!(app.ui.transform.is_some(), "SVG drop should enter Free Transform");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #4833: a file dropped on the canvas on its own while the previous one is still in Free
/// Transform applies that box and is placed at once, instead of waiting unseen for ↩.
#[test]
fn a_separate_drop_applies_the_open_transform_and_places_at_once() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let (layers, steps) = (layer_count(&app), history_steps(&app));
    app.open_dropped(&ctx, vec![dropped("first.png", Ok(png_bytes(4, 4)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    assert!(app.ui.transform.is_some(), "the first file is in Free Transform");
    app.open_dropped(&ctx, vec![dropped("second.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "second", "placed without waiting for ↩");
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
    // The first place was applied, not taken back: both layers, one Place Embedded step each.
    assert_eq!(layer_count(&app), layers + 2);
    assert!(app.drop_places.is_empty());
    crate::transform_tool::commit(&mut app);
    assert_eq!(history_steps(&app), steps + 2);
}

#[test]
fn a_canvas_drop_waits_for_the_isolated_channel_transform_to_end() {
    for commit in [false, true] {
        let ctx = egui::Context::default();
        let mut app = app_with_canvas();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color":"#123456"})).unwrap();
        app.run("channel.target", json!({"channel":"green"})).unwrap();
        crate::transform_tool::begin(&mut app, &ctx).unwrap();
        crate::channel_transform_preview::edit(&mut app, |t| {
            t.quad = t.quad.map(|[x, y]| [x + 1.0, y]);
        });
        let captured = app.ui.transform.clone();
        let st = app.session.active().unwrap();
        let before = st.doc.clone();
        let (layers, history, target) = (layer_count(&app), history_steps(&app), st.channel_view.target);
        app.open_dropped(&ctx, vec![dropped("next.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
        app.place_next_dropped(&ctx);
        let st = app.session.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&before, &st.doc));
        assert_eq!(st.channel_view.target, target);
        assert_eq!(app.ui.transform, captured);
        assert_eq!(history_steps(&app), history);
        assert_eq!(layer_count(&app), layers);
        assert_eq!(app.drop_places.len(), 1);
        assert!(photocraft_engine::channel_transform::locked(&app.session));
        if commit {
            crate::transform_tool::commit(&mut app);
        } else {
            crate::transform_tool::cancel(&mut app);
        }
        assert!(!app.ui.status_error, "{}", app.ui.status);
        app.place_next_dropped(&ctx);
        assert!(app.drop_places.is_empty());
        assert_eq!(layer_count(&app), layers + 1);
        assert_eq!(app.ui.transform.as_ref().unwrap().made, Some(crate::state::MadeLayer::Place));
        assert!(app.ui.transform.as_ref().unwrap().target.is_none(), "placement transforms the entire new layer");
        assert_eq!(app.session.active().unwrap().channel_view.target, target);
    }
}

/// Apply the jobs that have finished, frame by frame, until `done` holds (or 30 s pass).
fn tick_until(app: &mut PhotocraftApp, ctx: &egui::Context, done: impl Fn(&PhotocraftApp) -> bool) {
    let t = std::time::Instant::now();
    while !done(app) {
        assert!(t.elapsed() < std::time::Duration::from_secs(30), "not done after 30 s");
        crate::jobs_ui::tick(app, ctx);
        app.place_next_dropped(ctx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// #10031: with background jobs a dropped file is decoded on a worker. Free Transform starts when
/// the layer has landed, and the next file is started only after that transform is applied.
#[test]
fn background_drops_are_placed_by_a_job_one_after_another() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.background_jobs = true;
    let (layers, steps) = (layer_count(&app), history_steps(&app));
    app.open_dropped(&ctx, vec![dropped("first.png", Ok(png_bytes(4, 4))), dropped("second.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    let place = app.jobs.place.clone().expect("the first file is being placed");
    assert_eq!(place.name, "first.png");
    assert!(app.session.job(place.job).is_some(), "as a background job");
    assert_eq!((layer_count(&app), history_steps(&app)), (layers, steps), "nothing lands before the job is applied");
    assert!(app.ui.transform.is_none(), "Free Transform waits for the layer");
    // Frames while it runs don't start the second file next to it.
    app.place_next_dropped(&ctx);
    assert_eq!(app.drop_places.len(), 1);
    assert_eq!(app.jobs.place.as_ref().map(|p| p.job), Some(place.job));

    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    assert_eq!(layer_count(&app), layers + 1);
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "first");
    // The second file waits for the first transform.
    app.place_next_dropped(&ctx);
    assert!(app.jobs.place.is_none() && app.drop_places.len() == 1);
    crate::transform_tool::commit(&mut app);
    app.place_next_dropped(&ctx);
    assert_eq!(app.jobs.place.as_ref().map(|p| p.name.as_str()), Some("second.png"));
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "second");
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
    crate::transform_tool::commit(&mut app);
    assert_eq!((layer_count(&app), history_steps(&app)), (layers + 2, steps + 2));
    assert!(app.drop_places.is_empty());
}

/// #10031: where there are no threads (the web build) a dropped file is placed in slices, a few
/// milliseconds per frame, with `background_jobs` still off. Free Transform starts when the
/// layer has landed, and the next file waits for it.
#[test]
fn a_dropped_file_is_placed_over_several_frames_without_background_jobs() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    assert!(!app.background_jobs);
    app.session.set_cooperative_jobs(true);
    // One unit of work per frame, so the number of frames does not depend on the machine.
    app.session.set_job_step_budget(std::time::Duration::ZERO);
    let (layers, steps) = (layer_count(&app), history_steps(&app));
    app.open_dropped(&ctx, vec![dropped("first.png", Ok(png_bytes(40, 40))), dropped("second.png", Ok(png_bytes(8, 8)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    let place = app.jobs.place.clone().expect("the first file is being placed");
    assert_eq!(place.name, "first.png");
    assert!(app.session.job(place.job).is_some() && app.session.has_jobs());
    assert!(crate::jobs_ui::keep_polling(&app, &ctx), "frames keep coming while it runs");
    assert!(app.ui.transform.is_none(), "Free Transform waits for the layer");
    assert_eq!((layer_count(&app), history_steps(&app)), (layers, steps));
    // The status bar shows it, and it can be cancelled like any job.
    assert_eq!(crate::jobs_ui::job_in_view(&app).map(|j| j.id), Some(place.job));

    let mut frames = 0;
    while app.jobs.place.is_some() {
        frames += 1;
        assert!(frames < 10_000, "the place never landed");
        assert_eq!(layer_count(&app), layers, "nothing lands before the last frame");
        crate::jobs_ui::tick(&mut app, &ctx);
        app.place_next_dropped(&ctx);
    }
    assert!(frames > 10, "placed in {frames} frames");
    assert!(!app.background_jobs);
    assert_eq!(layer_count(&app), layers + 1);
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "first");
    // The second file waits for the first transform, then is placed the same way.
    app.place_next_dropped(&ctx);
    assert!(app.jobs.place.is_none() && app.drop_places.len() == 1);
    crate::transform_tool::commit(&mut app);
    app.place_next_dropped(&ctx);
    assert_eq!(app.jobs.place.as_ref().map(|p| p.name.as_str()), Some("second.png"));
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    crate::transform_tool::commit(&mut app);
    assert_eq!((layer_count(&app), history_steps(&app)), (layers + 2, steps + 2));
    assert!(app.drop_places.is_empty());
}

/// A file dropped from a path, a damaged file and a cancel all end as they do with worker threads.
#[test]
fn stepped_places_from_a_path_fail_and_cancel_like_background_ones() {
    let dir = std::env::temp_dir().join(format!("photocraft-drop-place-steps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let good = dir.join("good.png");
    std::fs::write(&good, png_bytes(30, 30)).unwrap();
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.session.set_cooperative_jobs(true);
    app.session.set_job_step_budget(std::time::Duration::ZERO);
    let (layers, steps) = (layer_count(&app), history_steps(&app));
    app.open_dropped(
        &ctx,
        vec![dropped(&good, Ok(Vec::new())), dropped("bad.png", Ok(b"bad".to_vec())), dropped("last.png", Ok(png_bytes(4, 4)))],
        DropTo::Canvas { at: None },
    );
    app.place_next_dropped(&ctx);
    // The first is a path: the `file.placeEmbedded` job, tracked like the others.
    let first = app.jobs.place.clone().expect("being placed");
    assert_eq!(first.name, "good.png");
    assert!(crate::jobs_ui::cancel(&mut app, first.job));
    crate::jobs_ui::tick(&mut app, &ctx);
    assert_eq!((layer_count(&app), history_steps(&app)), (layers, steps), "a cancelled place leaves the document alone");
    assert!(!app.ui.status_error);
    // The queue went on to the damaged file, which fails by name.
    assert_eq!(app.jobs.place.as_ref().map(|p| p.name.as_str()), Some("bad.png"));
    tick_until(&mut app, &ctx, |app| app.ui.notices.iter().any(|n| n.tone == craft::theme::variant::Tone::Bad && n.title.contains("bad.png")));
    assert_eq!(app.jobs.place.as_ref().map(|p| p.name.as_str()), Some("last.png"));
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    assert_eq!(layer_count(&app), layers + 1);
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A cooperative drop from a path completes in slices (the path read and the placement job, not
/// egui's reader), making its layer once.
#[test]
fn a_cooperative_drop_from_a_path_completes_in_slices() {
    let dir = std::env::temp_dir().join(format!("photocraft-drop-path-slices-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let good = dir.join("good.png");
    std::fs::write(&good, png_bytes(30, 30)).unwrap();
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.session.set_cooperative_jobs(true);
    app.session.set_job_step_budget(std::time::Duration::ZERO);
    let layers = layer_count(&app);
    app.open_dropped(&ctx, vec![dropped(&good, Ok(Vec::new()))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    assert_eq!(app.jobs.place.as_ref().map(|p| p.name.as_str()), Some("good.png"));
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    assert_eq!(layer_count(&app), layers + 1);
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file that can't be decoded is reported by name and the files dropped after it go on.
#[test]
fn a_background_place_that_fails_reports_it_and_the_queue_continues() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.background_jobs = true;
    let layers = layer_count(&app);
    app.open_dropped(&ctx, vec![dropped("bad.png", Ok(b"bad".to_vec())), dropped("good.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    assert_eq!(app.jobs.place.as_ref().map(|p| p.name.as_str()), Some("bad.png"));
    tick_until(&mut app, &ctx, |app| app.ui.notices.iter().any(|n| n.tone == craft::theme::variant::Tone::Bad && n.title.contains("bad.png")));
    assert_eq!(layer_count(&app), layers, "nothing was placed");
    assert_eq!(app.jobs.place.as_ref().map(|p| p.name.as_str()), Some("good.png"), "the next file started at once");
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    assert_eq!(layer_count(&app), layers + 1);
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
    assert_eq!(app.ui.notices.iter().filter(|n| n.tone == craft::theme::variant::Tone::Bad).count(), 1);
}

/// #23908: opening more files than the background job limit queues the rest instead of failing
/// them; they start as running opens end, and a queued file that cannot open reports once,
/// grouped with its set's other failures.
#[test]
fn batch_opens_past_the_job_limit_queue_instead_of_failing() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.background_jobs = true;
    let before = app.session.documents().len();
    let dir = tempfile::Builder::new().prefix("photocraft-batch-limit-").tempdir().unwrap().keep();
    let write = |name: &str| {
        let path = dir.join(name);
        std::fs::write(&path, png_bytes(800, 800)).unwrap();
        path.to_string_lossy().into_owned()
    };
    let first: Vec<String> = (0..16).map(|i| write(&format!("img{i:02}.png"))).collect();
    app.open_paths(&first);
    // The second set starts while the first still runs: whatever has not finished is queued,
    // never refused at the limit.
    let mut second: Vec<String> = (16..20).map(|i| write(&format!("img{i:02}.png"))).collect();
    second.push(dir.join("gone.png").to_string_lossy().into_owned());
    app.open_paths(&second);
    tick_until(&mut app, &ctx, |app| app.jobs.pending_opens.is_empty() && app.jobs.opens.is_empty());
    assert_eq!(app.session.documents().len(), before + 20, "every queued file opened");
    let messages = open_error_messages(&app);
    assert_eq!(messages.len(), 1, "only the missing file reports, in one grouped alert: {messages:?}");
    assert!(messages[0].contains("gone.png"), "{}", messages[0]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Cancelling the place says so, places nothing and goes on with the queue.
#[test]
fn cancelling_a_background_place_continues_the_queue() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.background_jobs = true;
    let (layers, steps) = (layer_count(&app), history_steps(&app));
    app.open_dropped(&ctx, vec![dropped("first.png", Ok(png_bytes(4, 4))), dropped("second.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    let first = app.jobs.place.clone().expect("being placed");
    assert!(crate::jobs_ui::cancel(&mut app, first.job));
    crate::jobs_ui::tick(&mut app, &ctx);
    assert_eq!((layer_count(&app), history_steps(&app)), (layers, steps));
    let second = app.jobs.place.clone().expect("the queue went on");
    assert_eq!(second.name, "second.png");
    assert_ne!(second.job, first.job);
    assert!(!app.ui.status_error);
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "second");
    assert_eq!(layer_count(&app), layers + 1);
}

/// #8492: with Skip Transform when Placing on, dropped files still go through the background place
/// job one at a time, but no Free Transform opens when a layer lands: the next file starts as soon
/// as the previous one has landed, without waiting for ↩.
#[test]
fn skip_transform_when_placing_places_background_drops_without_free_transform() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.background_jobs = true;
    app.session.execute("prefs.set", json!({"path": "general.skipTransformWhenPlacing", "value": true})).unwrap();
    let (layers, steps) = (layer_count(&app), history_steps(&app));
    app.open_dropped(&ctx, vec![dropped("first.png", Ok(png_bytes(4, 4))), dropped("second.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    let first = app.jobs.place.clone().expect("the first file is being placed");
    assert_eq!(first.name, "first.png");
    assert!(app.session.job(first.job).is_some(), "as a background job");
    assert_eq!(app.drop_places.len(), 1, "the second file waits for the first job");
    tick_until(&mut app, &ctx, |app| app.jobs.place.as_ref().is_some_and(|p| p.name == "second.png"));
    assert!(app.ui.transform.is_none(), "no Free Transform on the first file");
    assert_eq!(layer_count(&app), layers + 1);
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    assert!(app.ui.transform.is_none() && app.drop_places.is_empty());
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "second");
    assert_eq!((layer_count(&app), history_steps(&app)), (layers + 2, steps + 2), "one Place Embedded Smart Object step each");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Place Embedded Smart Object"));
}

/// #8492: inline (background jobs off, as on the web) the preference places every queued drop
/// without Free Transform, a file that can't be placed reported on the way.
#[test]
fn skip_transform_when_placing_places_inline_drops_without_free_transform() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.session.execute("prefs.set", json!({"path": "general.skipTransformWhenPlacing", "value": true})).unwrap();
    let (layers, steps) = (layer_count(&app), history_steps(&app));
    app.open_dropped(
        &ctx,
        vec![dropped("first.png", Ok(png_bytes(4, 4))), dropped("bad.png", Ok(b"bad".to_vec())), dropped("second.png", Ok(png_bytes(2, 2)))],
        DropTo::Canvas { at: None },
    );
    app.place_next_dropped(&ctx);
    assert!(app.ui.transform.is_none() && app.drop_places.is_empty());
    assert_eq!((layer_count(&app), history_steps(&app)), (layers + 2, steps + 2));
    assert_eq!(app.ui.notices.iter().filter(|n| n.tone == craft::theme::variant::Tone::Bad && n.title.contains("bad.png")).count(), 1);
}

/// #8492: Skip Transform when Placing only concerns the interactive place. `file.placeEmbedded`
/// with a `path` (actions, scripts, the control channel, MCP) runs the engine command, which never
/// opens Free Transform, whatever the preference.
#[test]
fn a_scripted_place_never_opens_free_transform() {
    let dir = std::env::temp_dir().join(format!("pc-scripted-place-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dot.png");
    std::fs::write(&path, png_bytes(4, 3)).unwrap();
    let mut app = app_with_canvas();
    for skip in [false, true] {
        app.session.execute("prefs.set", json!({"path": "general.skipTransformWhenPlacing", "value": skip})).unwrap();
        let layers = layer_count(&app);
        app.run("file.placeEmbedded", json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(layer_count(&app), layers + 1, "skip={skip}");
        assert!(app.ui.transform.is_none(), "skip={skip}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Frames with nothing to wait for: jobs applied and the drop queue served.
fn idle_frames(app: &mut PhotocraftApp, ctx: &egui::Context) {
    for _ in 0..3 {
        crate::jobs_ui::tick(app, ctx);
        app.place_next_dropped(ctx);
    }
}

/// Drops two files on the canvas of document A (the app's only one) with background jobs on, starts
/// placing the first, then opens document B, which becomes active. Returns A's id and layer count.
fn two_drops_then_switch(app: &mut PhotocraftApp, ctx: &egui::Context) -> (photocraft_doc::DocId, usize) {
    app.background_jobs = true;
    let (a, layers) = (app.session.active().unwrap().doc.id, layer_count(app));
    app.open_dropped(ctx, vec![dropped("first.png", Ok(png_bytes(4, 4))), dropped("second.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    app.place_next_dropped(ctx);
    assert_eq!(app.jobs.place.as_ref().map(|p| (p.name.as_str(), p.doc)), Some(("first.png", a)));
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    assert_ne!(app.session.active().unwrap().doc.id, a);
    (a, layers)
}

/// FredApps' review of #10147: files dropped on A stay A's when the tab changes while the first is
/// placed. It lands in A, no Free Transform opens over B, the second waits rather than going into B,
/// and goes on in A when A is back in view.
#[test]
fn background_drops_stay_with_their_document_when_the_tab_changes() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let (a, layers) = two_drops_then_switch(&mut app, &ctx);
    let (b_layers, b_steps) = (layer_count(&app), history_steps(&app));
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    idle_frames(&mut app, &ctx);
    assert!(app.jobs.place.is_none() && app.ui.transform.is_none());
    assert_eq!((layer_count(&app), history_steps(&app)), (b_layers, b_steps), "nothing placed in B");
    assert_eq!(app.session.documents()[0].doc.layers.len(), layers + 1, "the first landed in A");
    assert_eq!(app.drop_places.len(), 1, "the second waits for A");

    assert!(app.session.set_active(0));
    app.sync_views();
    app.place_next_dropped(&ctx);
    assert_eq!(app.jobs.place.as_ref().map(|p| (p.name.as_str(), p.doc)), Some(("second.png", a)));
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    assert_eq!(layer_count(&app), layers + 2);
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
    assert!(app.drop_places.is_empty());
    assert_eq!(app.session.documents()[1].doc.layers.len(), b_layers);
}

/// Cancelling A's place while B is in view doesn't hand A's next file to B.
#[test]
fn cancelling_a_background_place_from_another_tab_keeps_the_queue_in_its_document() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let (a, layers) = two_drops_then_switch(&mut app, &ctx);
    let (b_layers, b_steps) = (layer_count(&app), history_steps(&app));
    let first = app.jobs.place.clone().unwrap();
    assert!(crate::jobs_ui::cancel(&mut app, first.job));
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    idle_frames(&mut app, &ctx);
    assert!(app.jobs.place.is_none());
    assert_eq!((layer_count(&app), history_steps(&app)), (b_layers, b_steps), "nothing placed in B");
    assert_eq!(app.session.documents()[0].doc.layers.len(), layers, "the cancelled file wasn't placed");
    assert_eq!(app.drop_places.len(), 1);
    assert!(app.session.set_active(0));
    app.place_next_dropped(&ctx);
    assert_eq!(app.jobs.place.as_ref().map(|p| (p.name.as_str(), p.doc)), Some(("second.png", a)));
}

/// Closing A drops its waiting files with a message; none goes into B.
#[test]
fn closing_the_document_discards_its_dropped_files() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    two_drops_then_switch(&mut app, &ctx);
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    app.run("file.close", json!({"document": 0})).unwrap();
    let (b_layers, b_steps) = (layer_count(&app), history_steps(&app));
    app.place_next_dropped(&ctx);
    assert!(app.drop_places.is_empty());
    assert!(app.ui.status.contains("closed") && !app.ui.status_error, "{}", app.ui.status);
    idle_frames(&mut app, &ctx);
    assert!(app.jobs.place.is_none() && app.ui.transform.is_none());
    assert_eq!((layer_count(&app), history_steps(&app)), (b_layers, b_steps));
}

/// The closed-document notice survives the same call that would start the next queued file: the
/// placement waits one frame, so the message is drawn. That frame is asked for at once, so B's file
/// doesn't wait for the next input event.
#[test]
fn the_closed_document_notice_stays_when_the_next_queued_file_starts() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let a = app.session.active().unwrap().doc.id;
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let b = app.session.active().unwrap().doc.id;
    let b_layers = layer_count(&app);
    app.drop_places.push_back((a, crate::file_open::DropPlace::Bytes("a.png".into(), png_bytes(4, 3))));
    app.drop_places.push_back((b, crate::file_open::DropPlace::Bytes("b.png".into(), png_bytes(4, 3))));
    app.run("file.close", json!({"document": 0})).unwrap();
    for _ in 0..4 {
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    }
    assert!(!ctx.has_requested_repaint(), "idle");
    app.place_next_dropped(&ctx);
    assert!(app.ui.status.contains("closed"), "{}", app.ui.status);
    assert_eq!(app.drop_places.len(), 1, "B's file waits for the next frame");
    assert!(ctx.has_requested_repaint(), "and asks for it");
    assert!(app.jobs.place.is_none() && app.ui.transform.is_none());
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), b_layers + 1);
    assert!(app.drop_places.is_empty());
}

/// The drop queue is bounded: files dropped on another tab wait, and a browser drop holds its whole
/// file, so neither a flood of drops nor a huge one grows it without limit.
#[test]
fn the_drop_queue_is_bounded() {
    let mut app = app_with_canvas();
    let doc = app.session.active().unwrap().doc.id;
    for _ in 0..crate::file_open::MAX_QUEUED_DROPS {
        app.queue_drop(doc, crate::file_open::DropPlace::Bytes("p.png".into(), vec![0]));
    }
    assert_eq!(app.drop_places.len(), crate::file_open::MAX_QUEUED_DROPS);
    app.queue_drop(doc, crate::file_open::DropPlace::Bytes("over.png".into(), vec![0]));
    assert_eq!(app.drop_places.len(), crate::file_open::MAX_QUEUED_DROPS, "the queue keeps its cap");
    assert!(app.ui.status.contains("too many") && app.ui.status_error, "{}", app.ui.status);
    assert!(crate::file_open::queue_takes_drop(0, crate::file_open::MAX_QUEUED_DROP_BYTES, 0));
    assert!(!crate::file_open::queue_takes_drop(0, crate::file_open::MAX_QUEUED_DROP_BYTES, 1));
    assert!(!crate::file_open::queue_takes_drop(crate::file_open::MAX_QUEUED_DROPS, 0, 0));
}

/// Path drops hold no file contents while they wait, so the cap on browser drops doesn't apply to
/// them: dropping 40 files on the canvas queues all of them, and a browser drop after them still fits.
#[test]
fn many_path_drops_all_queue() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let doc = app.session.active().unwrap().doc.id;
    // More than the browser drops' cap; none is read while it waits.
    let n = crate::file_open::MAX_QUEUED_DROPS + 8;
    let dir = std::env::temp_dir();
    app.open_dropped(&ctx, (0..n).map(|i| dropped(dir.join(format!("p{i}.png")), Err("read from the path".into()))).collect(), DropTo::Canvas { at: None });
    assert_eq!(app.drop_places.len(), n);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    app.queue_drop(doc, crate::file_open::DropPlace::Bytes("web.png".into(), vec![0]));
    assert_eq!(app.drop_places.len(), n + 1, "path drops don't use up the browser drops' room");
}

/// The shell's place inbox, which the browser's reads fill between two frames, takes no more than
/// the drop queue it is drained into.
#[test]
fn the_place_inbox_has_the_drop_queues_limits() {
    use crate::file_open::{MAX_QUEUED_DROP_BYTES, MAX_QUEUED_DROPS, place_inbox_takes};
    assert!(place_inbox_takes(0, MAX_QUEUED_DROP_BYTES - 1, 1));
    assert!(!place_inbox_takes(0, MAX_QUEUED_DROP_BYTES, 1), "a read that would pass the byte cap is refused");
    assert!(!place_inbox_takes(MAX_QUEUED_DROPS, 0, 0), "so is one past the file cap");
}

/// Closing A while its file is being placed: nothing lands anywhere, and A's next file is dropped.
#[test]
fn closing_the_document_while_its_file_is_placed_places_nothing_elsewhere() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    two_drops_then_switch(&mut app, &ctx);
    let (b_layers, b_steps) = (layer_count(&app), history_steps(&app));
    app.run("file.close", json!({"document": 0})).unwrap();
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    idle_frames(&mut app, &ctx);
    assert!(app.drop_places.is_empty() && app.jobs.place.is_none() && app.ui.transform.is_none());
    assert_eq!(app.session.documents().len(), 1);
    assert_eq!((layer_count(&app), history_steps(&app)), (b_layers, b_steps));
}

/// Without background jobs too: leaving A's Free Transform for B applies that place in A (#9735)
/// and A's next file waits for A instead of going into B.
#[test]
fn inline_drops_stay_with_their_document_when_the_tab_changes() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let layers = layer_count(&app);
    app.open_dropped(&ctx, vec![dropped("first.png", Ok(png_bytes(4, 4))), dropped("second.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    assert!(app.ui.transform.is_some());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    crate::transform_tool::end_if_left(&mut app);
    let (b_layers, b_steps) = (layer_count(&app), history_steps(&app));
    app.place_next_dropped(&ctx);
    assert!(app.ui.transform.is_none());
    assert_eq!((layer_count(&app), history_steps(&app)), (b_layers, b_steps), "nothing placed in B");
    assert_eq!(app.drop_places.len(), 1);
    assert!(app.session.set_active(0));
    app.sync_views();
    app.place_next_dropped(&ctx);
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
    assert_eq!(layer_count(&app), layers + 2, "the first was applied in A on leaving it, the second placed");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "second");
}

/// A web drop goes to the document it was dropped on, even when the tab changes before the shell
/// has read the files.
#[test]
fn web_drops_go_to_the_document_they_were_dropped_on() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let layers = layer_count(&app);
    let inbox: crate::PlaceInbox = Default::default();
    app.services.place_inbox = Some(inbox.clone());
    app.services.cursor_pos = Some(Box::new(|_: &egui::Context| Some(egui::pos2(400.0, 300.0))));
    assert_eq!(app.dropped_on_canvas(&ctx, &["photo.png".to_string()]).0, [true]);
    let target = app.session.active().map(|st| st.doc.id).unwrap();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let (b_layers, b_steps) = (layer_count(&app), history_steps(&app));
    inbox.lock().unwrap().push((target, "photo.png".into(), png_bytes(4, 3), None));
    app.queue_web_places();
    app.place_next_dropped(&ctx);
    assert_eq!((layer_count(&app), history_steps(&app)), (b_layers, b_steps), "nothing placed in B");
    assert!(app.session.set_active(0));
    app.sync_views();
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 1);
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
}

#[test]
fn overlapping_web_drop_deliveries_keep_each_target() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let a = app.session.active().unwrap().doc.id;
    let a_layers = layer_count(&app);
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let b = app.session.active().unwrap().doc.id;
    let b_layers = layer_count(&app);
    let inbox: crate::PlaceInbox = Default::default();
    app.services.place_inbox = Some(inbox.clone());
    // B's read finishes before A's, although A was dropped first.
    inbox.lock().unwrap().extend([(b, "b.png".into(), png_bytes(3, 2), None), (a, "a.png".into(), png_bytes(4, 3), None)]);
    app.queue_web_places();
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), b_layers + 1);
    crate::transform_tool::commit(&mut app);
    assert!(app.session.set_active(0));
    app.sync_views();
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), a_layers + 1);
    assert!(app.drop_places.is_empty());
}

/// A file dropped from a path is placed by the `file.placeEmbedded` job, read on its worker, and a
/// drop that arrives meanwhile queues behind it.
#[test]
fn a_background_drop_from_a_path_is_tracked_and_later_drops_queue() {
    let dir = std::env::temp_dir().join(format!("photocraft-drop-place-job-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let abs = dir.join("photo.png");
    std::fs::write(&abs, png_bytes(40, 20)).unwrap();
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.background_jobs = true;
    let layers = layer_count(&app);
    app.open_dropped(&ctx, vec![dropped(abs, Err("egui's reader must not be used".into()))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    let place = app.jobs.place.clone().expect("being placed");
    assert_eq!(place.name, "photo.png");
    assert_eq!(app.jobs.last_started, Some(place.job));
    // A drop while it runs is queued, not started beside it.
    app.open_dropped(&ctx, vec![dropped("later.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    assert_eq!(app.drop_places.len(), 1);
    assert_eq!(app.session.jobs().len(), 1);
    tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
    assert_eq!(layer_count(&app), layers + 1);
    assert_eq!(app.drop_places.len(), 1, "waiting for the transform");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #1099: switching tabs after an actual canvas drop cancels the place in its source document.
#[test]
fn switching_documents_after_a_canvas_drop_undoes_only_the_place() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let original = app.session.active().unwrap().doc.clone();
    let steps = history_steps(&app);
    app.open_dropped(&ctx, vec![dropped("dot.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    assert_eq!(app.ui.transform.as_ref().unwrap().made, Some(crate::state::MadeLayer::Place));
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    assert!(app.session.undo());
    let st = app.session.active().unwrap();
    let (other, history, redo, revision) = (st.doc.clone(), st.history.entries(), st.history.redo_labels().map(str::to_owned).collect::<Vec<_>>(), st.revision);
    crate::transform_tool::end_if_left(&mut app);
    assert!(app.ui.transform.is_none() && app.transform_preview.is_none());
    let st = app.session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&st.doc, &other));
    assert_eq!((st.history.entries(), st.revision), (history, revision));
    assert_eq!(st.history.redo_labels().collect::<Vec<_>>(), redo);
    let origin = &app.session.documents()[0];
    assert!(std::sync::Arc::ptr_eq(&origin.doc, &original));
    assert_eq!(origin.history.past_len(), steps);
    assert!(!origin.history.can_redo());
}

/// Moving a placed file in its Free Transform and committing makes one Place Embedded Smart Object step.
#[test]
fn a_transformed_place_is_one_history_step() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let (layers, steps) = (layer_count(&app), history_steps(&app));
    app.open_dropped(&ctx, vec![dropped("dot.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    let t = app.ui.transform.as_mut().expect("in Free Transform");
    let before = *t.session.state();
    let moved = before.moved(craft::behavior::kurbo::Vec2::new(-1.0, -1.0));
    let event = craft::behavior::EditEvent::set(craft::behavior::Mixed::Same(before), moved, "Move".into(), None);
    t.session.apply(craft::draw::ui::transform::TransformEdit::Box(event), 0.0);
    crate::transform_tool::commit(&mut app);
    assert_eq!((layer_count(&app), history_steps(&app)), (layers + 1, steps + 1));
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Place Embedded Smart Object"));
    app.session.undo();
    assert_eq!(layer_count(&app), layers, "one undo removes the place and the move");
}

#[test]
fn files_dropped_on_the_tabs_open_at_that_slot() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.ui.views[0].zoom = 3.0;
    let files = vec![dropped("first.png", Ok(b"x".to_vec())), dropped("bad.png", Ok(b"bad".to_vec())), dropped("second.png", Ok(b"x".to_vec()))];
    app.open_dropped(&ctx, files, DropTo::Slot(0));
    assert_eq!(doc_names(&app), ["first.png", "second.png", "canvas.psd"], "in drop order from the slot");
    assert_eq!(app.session.active_index(), Some(1), "the last one opened is active");
    assert_eq!(app.ui.views.len(), 3);
    assert_eq!(app.ui.views[2].zoom, 3.0, "views move with their documents");
    // Past the last tab: opened at the end.
    let end = app.session.documents().len();
    app.open_dropped(&ctx, vec![dropped("last.png", Ok(b"x".to_vec()))], DropTo::Slot(end));
    assert_eq!(app.session.documents().last().map(|d| d.doc.name.as_str()), Some("last.png"));
}

#[test]
fn views_and_windows_stay_with_their_documents() {
    let (mut app, _) = app_with(Vec::new());
    for name in ["a.psd", "b.psd", "c.psd", "d.psd"] {
        app.open_bytes(name, b"x").unwrap();
    }
    for (i, v) in app.ui.views.iter_mut().enumerate() {
        v.zoom = i as f32 + 1.0;
    }
    // Each document also has a floating window; a window follows its document through moves and closes.
    let ids: Vec<photocraft_doc::DocId> = app.session.documents().iter().map(|d| d.doc.id).collect();
    let made: Vec<u64> = ids.iter().map(|id| app.ui.document_windows.new_window_for(&crate::state::ViewKey::first(*id), egui::Rect::NOTHING)).collect();
    let zooms = |app: &PhotocraftApp| app.ui.views.iter().map(|v| v.zoom).collect::<Vec<_>>();
    // Each floating window with the index of the document it shows.
    let windows = |app: &PhotocraftApp| {
        let docs = app.session.documents();
        app.ui
            .document_windows
            .floating
            .iter()
            .map(|(group, _)| (group.id, docs.iter().position(|d| d.doc.id == group.documents[0].doc).unwrap()))
            .collect::<Vec<_>>()
    };
    assert_eq!(app.run("document.move", json!({"document": 0, "to": 3})).unwrap(), json!({"document": 3}));
    assert_eq!(doc_names(&app), ["b.psd", "c.psd", "d.psd", "a.psd"]);
    assert_eq!(zooms(&app), [2.0, 3.0, 4.0, 1.0]);
    assert_eq!(windows(&app), [(made[0], 3), (made[1], 0), (made[2], 1), (made[3], 2)]);
    // Out of range: an error, nothing moves.
    assert!(app.run("document.move", json!({"document": 7, "to": 0})).is_err());
    assert_eq!(zooms(&app), [2.0, 3.0, 4.0, 1.0]);
    // Closing a middle tab takes its view and windows with it; the others keep theirs.
    app.run("file.close", json!({"document": 1})).unwrap();
    assert_eq!(doc_names(&app), ["b.psd", "d.psd", "a.psd"]);
    assert_eq!(zooms(&app), [2.0, 4.0, 1.0]);
    assert_eq!(windows(&app), [(made[0], 2), (made[1], 0), (made[3], 1)]);
}

/// CodeRabbit on #10390: with Open Documents as Tabs off, a document is shown only in its floating
/// window, so closing that window closes the document through File › Close: a clean one closes,
/// one with changes asks first and, cancelled, keeps its window. It never turns back into a tab.
#[test]
fn closing_a_documents_only_floating_window_closes_the_document() {
    use craft::window::policy::{Decision, Desktop, DesktopKind, Frame};
    use egui::{RawInput, Rect, ViewportEvent, ViewportId, ViewportIdMap, ViewportInfo, pos2, vec2};

    let (mut app, _) = app_with(Vec::new());
    let ctx = app.ctx().clone();
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    PhotocraftApp::setup_window(&ctx, crate::theme::AppTheme::pro(), Decision { frame: Frame::Native, overridden: None, desktop }, None);
    ctx.set_embed_viewports(false);
    // An OS-window stand-in: it notes each window's title and reports the events queued for it.
    let windows = Rc::new(RefCell::new(ViewportIdMap::<(String, ViewportInfo)>::default()));
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0));
    let shared = windows.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut window| {
        let id = window.ids.this;
        let info = {
            let mut windows = shared.borrow_mut();
            let (title, info) = windows.entry(id).or_default();
            if let Some(new) = window.builder.title.clone() {
                *title = new;
            }
            info.inner_rect = Some(screen);
            info.outer_rect = Some(screen);
            info.native_pixels_per_point = Some(1.0);
            info.clone()
        };
        let input = RawInput { viewport_id: id, viewports: std::iter::once((id, info)).collect(), screen_rect: Some(screen), ..Default::default() };
        ctx.run_ui(input, |ui| (window.viewport_ui_cb)(ui)).textures_delta.clear();
    });
    let frame = |app: &mut PhotocraftApp| {
        let input = RawInput { screen_rect: Some(screen), ..Default::default() };
        ctx.run_ui(input, |ui| crate::canvas::extra_windows(app, ui)).textures_delta.clear();
    };
    // Presses the Close of the window showing the document `name`, for one frame.
    let close = |app: &mut PhotocraftApp, name: &str| {
        // Only the windows shown now: after a close, a later window may be drawn under another viewport id.
        windows.borrow_mut().clear();
        frame(app);
        let viewport: ViewportId = *windows.borrow().iter().find(|(_, (title, _))| title.contains(name)).map(|(id, _)| id).unwrap();
        windows.borrow_mut().get_mut(&viewport).unwrap().1.events = vec![ViewportEvent::Close];
        frame(app);
        windows.borrow_mut().get_mut(&viewport).unwrap().1.events.clear();
    };

    app.session.edit_prefs(|p| p.workspace.open_documents_as_tabs = false);
    app.run("file.new", json!({"name": "First", "width": 40, "height": 40})).unwrap();
    app.run("file.new", json!({"name": "Second", "width": 40, "height": 40})).unwrap();
    assert_eq!((app.session.documents().len(), app.ui.document_windows.floating.len()), (2, 2));
    frame(&mut app);
    // A clean document: closing its window closes it.
    close(&mut app, "First");
    assert_eq!(app.session.documents().len(), 1, "the document closed with its window");
    assert_eq!(app.ui.document_windows.floating.len(), 1);
    assert!(crate::canvas::tabs::docked_view_keys(&app).is_empty(), "nothing became a tab");
    // One with changes: asked about, and cancelling keeps the window.
    app.session.set_active(0);
    app.run("edit.fillForeground", json!({})).unwrap();
    assert!(app.session.documents()[0].is_dirty());
    let edited = app.ui.document_windows.floating[0].0.id;
    close(&mut app, "Second");
    assert!(app.discard.is_some(), "asked whether to save");
    // The app's next pass puts the question up.
    crate::discard_ui::take(&mut app, &ctx);
    let (cancel, _reply) = crate::control::ControlRequest::new("ui.dialog.cancel", json!({"dialog": crate::discard_ui::CONTROL_ID}));
    let crate::control::Reply::Done(cancelled) = crate::control::handle(&mut app, &ctx, &cancel) else { panic!("cancel replies at once") };
    assert_eq!(cancelled["ok"], true, "{cancelled}");
    frame(&mut app);
    assert!(app.discard.is_none(), "the question is answered");
    assert_eq!(app.session.documents().len(), 1, "cancelled: the document stays open");
    assert!(app.ui.document_windows.floating.iter().any(|(group, _)| group.id == edited), "and so does its window");
}

#[test]
fn open_documents_as_tabs_preference_controls_floating_windows() {
    let (mut app, _) = app_with(Vec::new());
    app.session.edit_prefs(|p| p.workspace.open_documents_as_tabs = false);
    app.open_bytes("a.psd", b"x").unwrap();
    let floating = |app: &PhotocraftApp| {
        app.ui.document_windows.floating.iter().map(|(group, _)| group.documents.iter().map(|k| k.doc).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    let id = |app: &PhotocraftApp, at: usize| app.session.documents()[at].doc.id;
    assert_eq!(floating(&app), [vec![id(&app, 0)]]);

    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    assert_eq!(floating(&app), [vec![id(&app, 0)], vec![id(&app, 1)]]);
    // #9728: each opens in its own floating window only, not as a tab as well.
    assert!((0..2).all(|d| crate::view_cmds::document_is_floating(&app, id(&app, d))), "no document is also a tab");
    // CodeRabbit on #10390: as the tab strip itself filters them.
    assert!(crate::canvas::tabs::docked_view_keys(&app).is_empty(), "the tab strip lists none");

    // Opening with preference true docks into tabs, creating no new floating window
    app.session.edit_prefs(|p| p.workspace.open_documents_as_tabs = true);
    app.open_bytes("b.psd", b"x").unwrap();
    assert_eq!(floating(&app).len(), 2);
    // #9728 review: the preference says where a document opens, so turning it back on leaves the
    // two already floating where they are, as Photoshop does. Consolidate All to Tabs docks them.
    assert!((0..2).all(|d| crate::view_cmds::document_is_floating(&app, id(&app, d))), "the open windows keep floating");
    crate::menus::invoke(&mut app, &egui::Context::default(), "window.arrange.consolidateAllToTabs", json!({})).unwrap();
    assert!(floating(&app).is_empty(), "every document is a tab again: {:?}", floating(&app));
    assert_eq!(crate::canvas::tabs::docked_view_keys(&app).len(), 3);
}

#[test]
fn natural_order_counts_numbers_by_value() {
    use std::cmp::Ordering;
    assert_eq!(natural_cmp("File_2.psd", "File_10.psd"), Ordering::Less);
    assert_eq!(natural_cmp("file_1.psd", "File_2.psd"), Ordering::Less, "case-insensitive");
    assert_eq!(natural_cmp("File_03.psd", "File_10.psd"), Ordering::Less, "leading zeros");
    assert_eq!(natural_cmp("a.psd", "a.psd"), Ordering::Equal);
    assert_eq!(natural_cmp("a", "ab"), Ordering::Less);
    assert_eq!(natural_cmp("File_02.psd", "File_2.psd").then(Ordering::Equal), "File_02.psd".cmp("File_2.psd"), "equal by value: by text");
    let mut names = vec!["File_10.psd", "File_9.psd", "file_1.psd", "File_100.psd", "b.psd", "A.psd", "File_03.psd"];
    names.sort_by(|a, b| natural_cmp(a, b));
    assert_eq!(names, ["A.psd", "b.psd", "file_1.psd", "File_03.psd", "File_9.psd", "File_10.psd", "File_100.psd"]);
}

/// Files on the command line open before the first frame applies the interface language: their
/// status line follows the preference, not the English default.
#[test]
fn open_paths_reports_in_the_interface_language_before_the_first_frame() {
    if !crate::i18n::needs_catalogs() {
        return;
    }
    let pattern = |i: u8| {
        let mut surface = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
        surface.fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[f32::from(i) / 3.0, 0.5, 0.2, 1.0]);
        let mut p = photocraft_doc::Pattern::new("Launch", surface, 4, 4);
        p.id = format!("6f1c2c1e-0000-4000-8000-00000000000{i}");
        p
    };
    let bytes = photocraft_io::pattern_map::write_pat(&[pattern(1), pattern(2), pattern(3)]).unwrap();
    let (dir, paths) = files("launch-language", &["launch.pat"], &bytes);
    let (mut app, _) = app_with(Vec::new());
    app.session.edit_prefs(|p| p.interface.language = "ar".into());
    crate::i18n::set_current(crate::i18n::Lang::EN);
    assert_eq!(app.open_paths(&paths), 1);
    let ar = crate::i18n::Lang::from_code("ar").unwrap();
    let want =
        crate::i18n::fmt(&crate::i18n::trn(ar, 3, "Imported {n} pattern from {file}", "Imported {n} patterns from {file}"), &[("n", "3"), ("file", "launch")]);
    assert_eq!(app.ui.status, want);
    crate::i18n::set_current(crate::i18n::Lang::EN);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #3248: several files opened at once (File › Open, the command line, Finder) open in name order.
#[test]
fn open_paths_opens_a_set_in_name_order() {
    let (dir, paths) = files("sorted", &["File_10.psd", "File_2.psd", "file_1.psd", "File_03.psd"], b"x");
    let (mut app, _) = app_with(Vec::new());
    assert_eq!(app.open_paths(&paths), 4);
    assert_eq!(doc_names(&app), ["file_1.psd", "File_2.psd", "File_03.psd", "File_10.psd"]);
    assert_eq!(app.session.active().and_then(|s| s.path.clone()).as_deref(), Some(paths[0].as_str()), "the last in order is active");
    assert!(app.jobs.batches.is_empty(), "nothing left opening");
    // The next set goes after.
    let (dir2, more) = files("sorted-2", &["b.psd", "a.psd"], b"x");
    assert_eq!(app.open_paths(&more), 2);
    assert_eq!(doc_names(&app), ["file_1.psd", "File_2.psd", "File_03.psd", "File_10.psd", "a.psd", "b.psd"]);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

/// #3248: a set opening in the background keeps its order however the opens finish (a small file
/// decodes before a big one named before it).
#[test]
fn a_set_of_background_opens_keeps_its_order_however_they_finish() {
    use crate::jobs_ui::{self, OpenOrder, OpenTab};
    use photocraft_engine::jobs::JobId;
    let (mut app, _) = app_with(Vec::new());
    app.open_bytes("existing.psd", b"x").unwrap();
    let batch = jobs_ui::begin_batch(&mut app);
    let tab = |seq: usize| OpenTab {
        job: JobId(100 + seq as u64),
        name: format!("f{seq}.psd"),
        path: None,
        error_source: None,
        slot: None,
        order: Some(OpenOrder { batch, seq }),
    };
    app.jobs.opens.extend((0..4).map(tab));
    // f1 opened at once (a preset file, say, or background jobs off for it).
    app.jobs.opens.remove(1);
    let index = app.session.add_document(Document::new("f1.psd", Size::new(4, 4), ColorMode::Rgb, SampleType::U8), None);
    assert_eq!(index, 1);
    let id = app.session.documents()[index].doc.id;
    jobs_ui::opened_in_order(&mut app, OpenOrder { batch, seq: 1 }, id);
    jobs_ui::end_batch(&mut app);
    assert_eq!(app.jobs.batches.len(), 1, "kept while members are opening");
    // The rest finish out of order: last, first, third.
    for seq in [3usize, 0, 2] {
        let i = app.jobs.opens.iter().position(|o| o.order.is_some_and(|x| x.seq == seq)).unwrap();
        let tab = app.jobs.opens.remove(i);
        let index = app.session.add_document(Document::new(&tab.name, Size::new(4, 4), ColorMode::Rgb, SampleType::U8), None);
        let id = app.session.documents()[index].doc.id;
        jobs_ui::finish_open_tab(&mut app, &tab, &json!({"document": index, "docId": id.0})).unwrap();
    }
    assert_eq!(doc_names(&app), ["existing.psd", "f0.psd", "f1.psd", "f2.psd", "f3.psd"]);
    assert_eq!(app.session.active().map(|d| d.doc.name.as_str()), Some("f3.psd"), "the last of the set is active, though f2 opened after it");
    assert_eq!(app.ui.views.len(), 5, "views follow their documents");
    assert!(app.jobs.batches.is_empty(), "forgotten once every member opened");
    // A tab with a slot (dropped on the tabs) keeps it; one from a forgotten set goes to the end.
    let dropped = OpenTab { job: JobId(200), name: "dropped.psd".into(), path: None, error_source: None, slot: Some(0), order: None };
    let index = app.session.add_document(Document::new("dropped.psd", Size::new(4, 4), ColorMode::Rgb, SampleType::U8), None);
    let id = app.session.documents()[index].doc.id;
    jobs_ui::finish_open_tab(&mut app, &dropped, &json!({"document": index, "docId": id.0})).unwrap();
    let late = OpenTab { job: JobId(201), name: "late.psd".into(), path: None, error_source: None, slot: None, order: Some(OpenOrder { batch: 999, seq: 0 }) };
    let index = app.session.add_document(Document::new("late.psd", Size::new(4, 4), ColorMode::Rgb, SampleType::U8), None);
    let id = app.session.documents()[index].doc.id;
    jobs_ui::finish_open_tab(&mut app, &late, &json!({"document": index, "docId": id.0})).unwrap();
    assert_eq!(doc_names(&app), ["dropped.psd", "existing.psd", "f0.psd", "f1.psd", "f2.psd", "f3.psd", "late.psd"]);
}

/// #12806: files dropped together open in name order, not the order the OS lists them in.
#[test]
fn dropped_files_open_in_name_order() {
    let ctx = egui::Context::default();
    let pages = || ["page_10.png", "page_2.png", "Page_01.png", "page_03.png"].map(|name| dropped(name, Ok(b"x".to_vec()))).to_vec();
    // On the window away from the tab strip: after the documents already there.
    let (mut app, _) = app_with(Vec::new());
    app.open_bytes("existing.psd", b"x").unwrap();
    app.open_dropped(&ctx, pages(), DropTo::Window);
    assert_eq!(doc_names(&app), ["existing.psd", "Page_01.png", "page_2.png", "page_03.png", "page_10.png"]);
    assert!(app.jobs.batches.is_empty(), "nothing left opening");
    // On the tab strip, before the first tab: in name order from that slot.
    let mut app = app_with_canvas();
    app.open_dropped(&ctx, pages(), DropTo::Slot(0));
    assert_eq!(doc_names(&app), ["Page_01.png", "page_2.png", "page_03.png", "page_10.png", "canvas.psd"]);
    assert!(app.jobs.batches.is_empty(), "a slot needs no set");
}

/// #12806: dropped files opening in the background are a set, like File › Open's: their tabs
/// end up in name order however the opens finish.
#[test]
fn dropped_files_opening_in_the_background_keep_their_name_order() {
    use crate::jobs_ui;
    let ctx = egui::Context::default();
    let (mut app, _) = app_with(Vec::new());
    app.open_bytes("existing.psd", b"x").unwrap();
    app.background_jobs = true;
    let pages = ["page_10.png", "page_2.png", "page_1.png"].map(|name| dropped(name, Ok(b"x".to_vec()))).to_vec();
    app.open_dropped(&ctx, pages, DropTo::Window);
    let opening: Vec<_> = app.jobs.opens.iter().map(|o| (o.name.clone(), o.slot, o.order.map(|x| x.seq))).collect();
    assert_eq!(opening, [("page_1.png".to_string(), None, Some(0)), ("page_2.png".to_string(), None, Some(1)), ("page_10.png".to_string(), None, Some(2))]);
    assert_eq!(app.jobs.batches.len(), 1, "kept while its members are opening");
    // They finish last, first, middle.
    for seq in [2usize, 0, 1] {
        let i = app.jobs.opens.iter().position(|o| o.order.is_some_and(|x| x.seq == seq)).unwrap();
        let tab = app.jobs.opens.remove(i);
        let index = app.session.add_document(Document::new(&tab.name, Size::new(4, 4), ColorMode::Rgb, SampleType::U8), None);
        let id = app.session.documents()[index].doc.id;
        jobs_ui::finish_open_tab(&mut app, &tab, &json!({"document": index, "docId": id.0})).unwrap();
    }
    assert_eq!(doc_names(&app), ["existing.psd", "page_1.png", "page_2.png", "page_10.png"]);
    assert!(app.jobs.batches.is_empty(), "forgotten once every member opened");
}

/// #4373: Save a Copy is recorded in an action, like Save and Save As, and played back as a copy:
/// the document keeps its own file and unsaved changes.
#[test]
fn save_a_copy_is_recorded_and_replayed_as_a_copy() {
    let (mut app, written) = app_with(vec![chosen(&["/pics/copy.png".into()])]);
    let ctx = egui::Context::default();
    app.open_file("/pics/work.pcraft", b"x").unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("actions.record", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    answer(&mut app);
    app.run("actions.stop", json!({})).unwrap();
    // PLAN: assumed panels-w29's `ActionStep` is `craft::automation::actions::ActionStep`
    let saved = craft::automation::actions::ActionStep::new("file.saveACopy", json!({"path": "/pics/copy.png"}));
    assert_eq!(app.session.actions().list.actions()[0].steps.last(), Some(&saved));
    assert_eq!(crate::actions::label_of("file.saveACopy"), "Save a Copy");
    written.borrow_mut().clear();
    let played = app.run("actions.play", json!({"action": 0})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(written.borrow().iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["/pics/copy.png"]);
    let st = app.session.active().unwrap();
    assert_eq!(st.path.as_deref(), Some("/pics/work.pcraft"), "the document keeps its file");
    assert!(st.is_dirty(), "and its unsaved changes");
}

/// #7207: File › Export › Export As is recorded in an action with its destination and settings,
/// as Save a Copy is, and played back without the dialog: on another document it exports that
/// document, with the recorded format, quality and scale.
#[test]
fn export_as_is_recorded_and_replayed() {
    type Exported = Rc<RefCell<Vec<(String, u32, u32, Option<u8>)>>>;
    let exported: Exported = Rc::default();
    let e = exported.clone();
    let services = Services {
        export: Some(Box::new(move |doc: &Document, path: &str, s: &crate::ExportSettings| {
            e.borrow_mut().push((path.to_string(), doc.size.width, doc.size.height, s.jpeg_quality));
            Ok((b"out".to_vec(), Vec::new()))
        })),
        files: Some(Arc::new(ScriptedFiles::answering([chosen(&["/pics/out.jpg".into()])]))),
        write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    app.run("actions.record", json!({})).unwrap();
    let id = menus::invoke(&mut app, &ctx, "file.export.exportAs", json!({})).unwrap()["dialog"].clone();
    let control = |app: &mut PhotocraftApp, method: &str, params: serde_json::Value| {
        let (request, _reply) = crate::control::ControlRequest::new(method, params);
        match crate::control::handle(app, &ctx, &request) {
            crate::control::Reply::Done(reply) => assert_eq!(reply["ok"], true, "{method}: {reply}"),
            _ => panic!("{method} answers at once"),
        }
    };
    for (field, value) in [("format", json!("jpg")), ("quality", json!(70)), ("scale", json!(50))] {
        control(&mut app, "ui.dialog.set", json!({"dialog": id, "field": field, "value": value}));
    }
    control(&mut app, "ui.dialog.confirm", json!({"dialog": id}));
    answer(&mut app);
    // The dialog's next pass takes the answered path and exports.
    control(&mut app, "ui.dialog.confirm", json!({"dialog": id}));
    app.run("actions.stop", json!({})).unwrap();
    // The control channel still carries the old 1..100 quality 70, which Export As maps to the
    // lower of the two nearest steps, encoder quality 65 (#13722).
    assert_eq!(*exported.borrow(), [("/pics/out.jpg".to_string(), 20, 10, Some(65))]);
    let craft::automation::actions::ActionStep { command: step_id, params: step } = app.session.actions().list.actions()[0].steps.last().cloned().unwrap();
    assert_eq!(step_id, "file.export.exportAs");
    // The scale is the dialog's percentage, a number whatever its JSON form (`50` or `50.0`).
    assert_eq!((&step["path"], &step["format"], &step["quality"]), (&json!("/pics/out.jpg"), &json!("jpg"), &json!(70)));
    assert_eq!(step["scale"].as_f64(), Some(50.0));
    assert!(step.as_object().unwrap().keys().all(|k| !k.starts_with("__")), "only the destination and the dialog's settings: {step}");
    assert_eq!(crate::actions::label_of("file.export.exportAs"), "Export As");

    app.run("file.new", json!({"width": 100, "height": 60})).unwrap();
    exported.borrow_mut().clear();
    let played = app.run("actions.play", json!({"action": 0})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(*exported.borrow(), [("/pics/out.jpg".to_string(), 50, 30, Some(65))], "the played document, scaled as recorded");
    assert!(!app.dialog_open(), "no dialog on playback");
}

/// #19865: a Save a Copy step with Alpha Channels off, played in the window, leaves the Quick Mask and the alpha
/// channels out of the copy as `file.saveACopy` does; without it the copy keeps them. The open document stays in
/// Quick Mask either way.
#[test]
fn a_played_save_a_copy_with_alpha_channels_off_leaves_out_the_quick_mask() {
    type Exported = Rc<RefCell<Vec<(String, bool, usize)>>>;
    let exported: Exported = Rc::default();
    let e = exported.clone();
    let services = Services {
        export: Some(Box::new(move |doc: &Document, path: &str, _s: &crate::ExportSettings| {
            e.borrow_mut().push((path.to_string(), doc.quick_mask.is_some(), doc.channels.len()));
            Ok((b"out".to_vec(), Vec::new()))
        })),
        write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.session.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let steps = [("/pics/off.psd", json!(false)), ("/pics/on.psd", json!(true)), ("/pics/default.psd", serde_json::Value::Null)];
    for (path, alpha) in &steps {
        let mut params = json!({"path": path});
        if !alpha.is_null() {
            params["alphaChannels"] = alpha.clone();
        }
        app.session
            .actions_mut()
            .list
            .push(craft::automation::actions::Action::new(*path, vec![craft::automation::actions::ActionStep::new("file.saveACopy", params)]))
            .unwrap();
    }
    for index in 0..steps.len() {
        let played = app.run("actions.play", json!({"action": index})).unwrap();
        assert!(played.get("failed").is_none(), "{played}");
    }
    assert_eq!(
        *exported.borrow(),
        [("/pics/off.psd".to_string(), false, 0), ("/pics/on.psd".to_string(), true, 1), ("/pics/default.psd".to_string(), true, 1)]
    );
    let st = app.session.active().unwrap();
    assert!(st.doc.quick_mask.is_some() && st.doc.channels.len() == 1, "the open document keeps its Quick Mask and channel");
}

/// #4400: a new document saved under a name is listed in Open Recent (and on the Home screen),
/// as opening it is; a Save a Copy isn't, since the document doesn't live there.
#[test]
fn saving_a_new_document_lists_it_in_recent_files() {
    let (mut app, _written) = app_with(vec![chosen(&["/pics/new.psd".into()]), chosen(&["/pics/copy.png".into()])]);
    let ctx = egui::Context::default();
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    assert!(app.ui.recent_files.is_empty());
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    answer(&mut app);
    assert_eq!(*app.ui.recent_files, ["/pics/new.psd"]);
    assert_eq!(app.session.prefs().file_handling.recent_files, ["/pics/new.psd"], "kept for the next launch");
    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    answer(&mut app);
    assert_eq!(*app.ui.recent_files, ["/pics/new.psd"], "a copy isn't the document's file");
}

/// #4559: a file whose type uses a font that isn't installed opens with a notice naming it, as
/// Photoshop warns on open (the CLI and automation already did); the file still opens. Type in
/// an installed face adds nothing, and a font the importer already warned about isn't repeated.
#[test]
fn opening_type_in_a_missing_font_warns() {
    fn doc_with_type(font: Option<&str>) -> Document {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
        let mut p = json!({"text": "Hi", "x": 2, "y": 12, "size": 10});
        if let Some(f) = font {
            p["font"] = json!(f);
        }
        s.execute("type.create", p).unwrap();
        (*s.active().unwrap().doc).clone()
    }
    const MISSING: &str = "NoSuchFamily4559";
    let warning = format!("font '{MISSING}' is not installed; text may render using a fallback face");
    let (with_missing, installed) = (doc_with_type(Some(MISSING)), doc_with_type(None));
    let already = warning.clone();
    let services = Services {
        import: Some(Box::new(move |name: &str, _bytes: &[u8], _opts: &photocraft_io::ImportOptions| {
            Ok(match name {
                "installed.psd" => (installed.clone(), Vec::new()),
                "warned.psd" => (with_missing.clone(), vec![already.clone()]),
                _ => (with_missing.clone(), Vec::new()),
            })
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let warnings = app.open_bytes("poster.psd", b"x").unwrap();
    assert_eq!(warnings, vec![warning.clone()]);
    assert!(app.ui.status.contains(MISSING), "{}", app.ui.status);
    assert_eq!(app.ui.notices.len(), 1);
    assert_eq!(app.ui.notices[0].lines, vec![warning.clone()]);
    assert_eq!(app.session.documents().len(), 1, "the file still opens");
    // Type in an installed face: no notice.
    assert!(app.open_bytes("installed.psd", b"x").unwrap().is_empty());
    assert_eq!(app.ui.notices.len(), 1);
    // The importer's own warning for the same font isn't doubled.
    assert_eq!(app.open_bytes("warned.psd", b"x").unwrap(), vec![warning]);
}

/// A file name that isn't valid Unicode on this platform: non-UTF-8 bytes on Unix, an unpaired
/// surrogate on Windows.
fn non_unicode_path() -> std::path::PathBuf {
    #[cfg(unix)]
    let name = {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(b"img\xFF.png").to_owned()
    };
    #[cfg(windows)]
    let name = {
        use std::os::windows::ffi::OsStringExt;
        let mut wide: Vec<u16> = "img".encode_utf16().collect();
        wide.push(0xD800);
        wide.extend(".png".encode_utf16());
        std::ffi::OsString::from_wide(&wide)
    };
    std::env::temp_dir().join(name)
}

/// #6601: a lossy copy of such a name is another file's name, so it is refused instead.
#[test]
fn a_path_that_is_not_valid_unicode_is_refused_not_rewritten() {
    let bad = non_unicode_path();
    let open = path_text(&bad, false).unwrap_err();
    assert!(open.contains("not valid Unicode") && open.contains("open it again"), "{open}");
    let save = path_text(&bad, true).unwrap_err();
    assert!(save.contains("not valid Unicode") && save.contains("another name"), "{save}");
    let good = std::env::temp_dir().join("img é.png");
    assert_eq!(path_text(&good, true).as_deref(), Ok(good.to_str().unwrap()));
}

/// #6598: opening a file that is already open shows its document, as Photoshop does, rather than
/// a second copy bound to the same file (saving one would overwrite the other). The path is
/// compared as the file it names: another spelling of it, a symlink to it or, with background
/// opens, a file still opening finds the same tab.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn opening_an_open_file_again_shows_its_tab() {
    let (dir, paths) = files("already-open", &["a.psd", "b.psd"], b"x");
    let (a, b) = (&paths[0], &paths[1]);
    let (mut app, _) = app_with(Vec::new());
    app.open_path(a).unwrap();
    app.open_path(b).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.chrome.home = Some(2);
    // Open Recent, File › Open, a drop: all go through `open_path`.
    #[allow(unused_mut)]
    let mut spellings = vec![a.clone(), dir.join(".").join("a.psd").to_string_lossy().into_owned()];
    #[cfg(unix)]
    {
        let link = dir.join("link.psd");
        std::os::unix::fs::symlink(a, &link).unwrap();
        spellings.push(link.to_string_lossy().into_owned());
    }
    for again in spellings {
        app.session.set_active(1);
        app.ui.chrome.home = Some(2);
        app.open_path(&again).unwrap();
        assert_eq!(doc_names(&app), ["a.psd", "b.psd"], "{again}");
        assert_eq!(app.session.active_index(), Some(0), "{again}");
        assert_eq!(app.ui.chrome.home, None, "the Home screen gives way to the document");
    }
    assert!(app.session.documents()[1].is_dirty(), "b keeps its unsaved changes");
    // A set holding an open file opens only the others.
    let (dir2, more) = files("already-open-set", &["c.psd"], b"x");
    assert_eq!(app.open_paths(&[b.clone(), more[0].clone()]), 1);
    assert_eq!(doc_names(&app), ["a.psd", "b.psd", "c.psd"]);
    // In the background: an open document, then a file still opening, show their tabs.
    app.background_jobs = true;
    app.open_path(a).unwrap();
    assert!(app.jobs.opens.is_empty());
    assert_eq!(app.session.active_index(), Some(0));
    let (dir3, late) = files("already-open-bg", &["d.psd"], b"x");
    app.open_path(&late[0]).unwrap();
    let job = app.jobs.opens[0].job;
    app.jobs.focus = None;
    app.open_path(&late[0]).unwrap();
    assert_eq!(app.jobs.opens.len(), 1, "one tab for the file still opening");
    assert_eq!(app.jobs.focus, Some(job));
    // A template still loading opens again as another Untitled, as it does once loaded.
    let (dir4, template) = files("already-open-template", &["e.psdt"], b"x");
    app.open_path(&template[0]).unwrap();
    app.open_path(&template[0]).unwrap();
    assert_eq!(app.jobs.opens.len(), 3, "two Untitleds from the template");
    for d in [dir, dir2, dir3, dir4] {
        let _ = std::fs::remove_dir_all(&d);
    }
}

// ---- Where a drop goes (#10492) ----

/// The canvas of the web build's drop path: below the tab strip.
fn canvas() -> Option<egui::Rect> {
    Some(egui::Rect::from_min_max(egui::pos2(100.0, 50.0), egui::pos2(700.0, 550.0)))
}

#[test]
fn only_a_canvas_drop_of_a_non_preset_file_is_placed() {
    let files =
        ["photo.png", "photo.JPG", "layers.psd", "big.psb", "scan.tif", "shot.heic", "notes.txt", "no_extension", "", "C:\\pics\\a.webp", "/pics/b.svg"];
    let presets = ["brushes.abr", "Sunsets.GRD", "/lib/set.abr", "C:\\lib\\x.grd"];
    for target in [DropTo::Canvas { at: None }, DropTo::Slot(0), DropTo::Slot(7), DropTo::Window] {
        for name in files {
            let want = if matches!(target, DropTo::Canvas { .. }) { DropRoute::Place } else { DropRoute::Open };
            assert_eq!(target.route(name), want, "{target:?} {name:?}");
        }
        for name in presets {
            assert_eq!(target.route(name), DropRoute::Open, "presets go to their libraries: {target:?} {name:?}");
        }
    }
}

/// A scratch folder, removed by the test.
fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("photocraft-drop-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn error_titles(app: &PhotocraftApp) -> Vec<String> {
    app.ui.notices.iter().filter(|n| n.tone == craft::theme::variant::Tone::Bad).map(|n| n.title.clone()).chain(open_error_messages(app)).collect()
}

fn open_error_messages(app: &PhotocraftApp) -> Vec<String> {
    app.framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter(|d| d.key.as_deref() == Some("alert"))
        .filter_map(|d| d.fields.and_then(|f| f.get("message").and_then(serde_json::Value::as_str).map(str::to_owned)))
        .collect()
}

/// The Home screen (no document open) is where a first drop lands: every file opens as its own
/// document, in drop order, whatever the type, and nothing is placed.
#[test]
fn files_dropped_with_no_document_open_all_open() {
    let dir = scratch("home");
    let names = ["a.png", "b.jpg", "c.psd", "d.tif"];
    let files: Vec<_> = names
        .iter()
        .map(|n| {
            let p = dir.join(n);
            std::fs::write(&p, b"x").unwrap();
            dropped(p, Err("read from the path".into()))
        })
        .collect();
    let (mut app, _) = app_with(Vec::new());
    // A canvas rectangle left from an earlier document must not turn the drop into a placement.
    app.drop_canvas_rect = canvas();
    let to = app.drop_to(&egui::Context::default(), Some(egui::pos2(300.0, 300.0)));
    assert_eq!(to, DropTo::Window);
    app.open_dropped(&egui::Context::default(), files, to);
    assert_eq!(doc_names(&app), names);
    assert!(app.drop_places.is_empty());
    assert!(error_titles(&app).is_empty(), "{:?}", app.ui.notices);
    assert!(open_error_messages(&app).is_empty(), "{:?}", app.framework.dialogs.open_dialogs());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A folder dragged in says it is a folder (Windows' own error for reading one is "Access is
/// denied"), opens nothing and places nothing, and the files dropped with it still go through.
#[test]
fn a_dropped_folder_is_refused_with_a_clear_message() {
    let dir = scratch("folder");
    let folder = dir.join("Holiday photos");
    std::fs::create_dir_all(&folder).unwrap();
    let file = dir.join("ok.psd");
    std::fs::write(&file, b"x").unwrap();
    // Opened (no document, or off the canvas).
    let (mut app, _) = app_with(Vec::new());
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![dropped(folder.clone(), Err("read from the path".into())), dropped(file, Err("read from the path".into()))], DropTo::Window);
    assert_eq!(doc_names(&app), ["ok.psd"]);
    let errors = error_titles(&app);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].starts_with("Couldn't open Holiday photos: ") && errors[0].contains("folder"), "{errors:?}");
    // On the canvas: not queued for placing, and the layers stay as they were.
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let layers = layer_count(&app);
    app.open_dropped(&ctx, vec![dropped(folder, Err("read from the path".into()))], DropTo::Canvas { at: None });
    assert!(app.drop_places.is_empty());
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers);
    assert_eq!(app.session.documents().len(), 1);
    let errors = error_titles(&app);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].starts_with("Couldn't place Holiday photos: ") && errors[0].contains("folder"), "{errors:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file that isn't an image is an error the user can read, on either route, not a silent no-op.
#[test]
fn a_dropped_file_that_is_not_an_image_reports_why() {
    let dir = scratch("text");
    let file = dir.join("notes.txt");
    std::fs::write(&file, b"bad").unwrap();
    let (mut app, _) = app_with(Vec::new());
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![dropped(file.clone(), Err("read from the path".into()))], DropTo::Window);
    assert!(app.session.documents().is_empty());
    assert!(app.ui.status_error);
    assert!(error_titles(&app).iter().any(|t| t.starts_with("Couldn't open notes.txt: ")), "{:?}", app.ui.notices);
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    let layers = layer_count(&app);
    app.open_dropped(&ctx, vec![dropped(file, Err("read from the path".into()))], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers);
    assert!(app.ui.status_error);
    assert!(error_titles(&app).iter().any(|t| t.starts_with("Couldn't place notes.txt: ")), "{:?}", app.ui.notices);
    assert!(app.ui.transform.is_none(), "a failed place starts no Free Transform");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Several files dropped on the canvas together are all queued, in order; a preset file among
/// them goes to its library instead.
#[test]
fn several_files_dropped_on_the_canvas_are_queued_in_order() {
    let mut app = app_with_canvas();
    let ctx = app.ctx().clone();
    app.open_dropped(
        &ctx,
        vec![dropped("/pics/one.png", Err("unused".into())), dropped("/pics/set.abr", Err("unused".into())), dropped("/pics/two.jpg", Err("unused".into()))],
        DropTo::Canvas { at: None },
    );
    let queued: Vec<String> = app
        .drop_places
        .iter()
        .map(|(_, p)| match p {
            DropPlace::At { source, .. } => match source.as_ref() {
                DropPlace::File(f) => dropped_name(f),
                _ => panic!("expected a native file"),
            },
            _ => panic!("expected a drop with a captured destination"),
        })
        .collect();
    assert_eq!(queued, ["one.png", "two.jpg"]);
    assert!(open_error_messages(&app).iter().any(|t| t.starts_with("Couldn't open set.abr: ")), "{:?}", app.framework.dialogs.open_dialogs());
}

#[test]
fn delayed_canvas_drop_never_places_into_a_different_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({"width":32,"height":32})).unwrap();
    let origin = app.session.active().unwrap().doc.id;
    app.run("file.new", serde_json::json!({"width":32,"height":32})).unwrap();
    let documents: Vec<_> = app.session.documents().iter().map(|st| st.doc.clone()).collect();
    app.drop_places.push_back((origin, crate::file_open::DropPlace::Bytes("late.png".into(), png_bytes(2, 2))));
    app.place_next_dropped(&egui::Context::default());
    assert_eq!(app.drop_places.len(), 1, "the inactive document keeps its drop");
    assert!(app.ui.transform.is_none());
    assert!(app.session.documents().iter().zip(documents).all(|(st, doc)| std::sync::Arc::ptr_eq(&st.doc, &doc)));
    assert!(app.session.set_active(0));
    app.place_next_dropped(&egui::Context::default());
    assert!(app.drop_places.is_empty());
    assert!(app.ui.transform.is_some());
    assert_eq!(app.session.active().unwrap().doc.layers.len(), 2);
}

#[test]
fn native_canvas_drop_queued_during_a_channel_transform_does_not_follow_a_tab_switch() {
    let ctx = egui::Context::default();
    let mut app = app_with_canvas();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color":"#123456"})).unwrap();
    app.run("channel.target", json!({"channel":"green"})).unwrap();
    crate::transform_tool::begin(&mut app, &ctx).unwrap();
    let captured = app.ui.transform.clone();
    app.open_dropped(&ctx, vec![dropped("queued.png", Ok(png_bytes(2, 2)))], DropTo::Canvas { at: None });
    assert_eq!(app.drop_places.len(), 1);
    assert_eq!(app.ui.transform, captured, "even an untouched channel box keeps its target until explicit commit or cancel");
    assert!(photocraft_engine::channel_transform::locked(&app.session));
    crate::channel_transform_preview::edit(&mut app, |geometry| {
        geometry.quad = geometry.quad.map(|[x, y]| [x + 5.0, y]);
    });
    let original = app.session.active().unwrap().doc.clone();
    app.session.add_document(Document::new("other", Size::new(8, 8), ColorMode::Rgb, SampleType::U8), None);
    let other = app.session.active().unwrap().doc.clone();
    crate::transform_tool::end_if_left(&mut app);
    app.place_next_dropped(&ctx);
    assert_eq!(app.drop_places.len(), 1);
    assert!(app.ui.transform.is_none());
    assert!(std::sync::Arc::ptr_eq(&original, &app.session.documents()[0].doc));
    assert!(std::sync::Arc::ptr_eq(&other, &app.session.active().unwrap().doc));
    assert!(app.session.set_active(0));
    app.place_next_dropped(&ctx);
    assert!(app.drop_places.is_empty());
    assert!(app.ui.transform.is_some());
}

#[test]
fn queued_native_drop_keeps_its_frame_and_document() {
    for background in [false, true] {
        let ctx = egui::Context::default();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width":128,"height":128})).unwrap();
        let frame = photocraft_doc::LayerId(app.run("layer.new.frame", json!({"x":20,"y":20,"width":40,"height":40})).unwrap()["layer"].as_u64().unwrap());
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color":"#123456"})).unwrap();
        app.run("channel.target", json!({"channel":"green"})).unwrap();
        app.last_canvas_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(128.0, 128.0));
        app.drop_canvas_rect = Some(app.last_canvas_rect);
        app.ui.views[0].center = [64.0, 64.0];
        app.ui.views[0].zoom = 1.0;
        let document = app.session.active().unwrap().doc.id;
        crate::transform_tool::begin(&mut app, &ctx).unwrap();
        app.background_jobs = background;
        app.open_dropped(&ctx, vec![dropped("in-frame.png", Ok(png_bytes(4, 3)))], DropTo::Canvas { at: Some([40.0, 40.0]) });
        app.place_next_dropped(&ctx);
        assert_eq!(app.drop_places.len(), 1, "the channel transform keeps the drop queued");

        app.session.add_document(Document::new("other", Size::new(8, 8), ColorMode::Rgb, SampleType::U8), None);
        let other = app.session.active().unwrap().doc.clone();
        crate::transform_tool::end_if_left(&mut app);
        app.place_next_dropped(&ctx);
        assert_eq!(app.drop_places.len(), 1);
        assert!(std::sync::Arc::ptr_eq(&other, &app.session.active().unwrap().doc));

        assert!(app.session.set_active(0));
        app.place_next_dropped(&ctx);
        assert!(app.drop_places.is_empty());
        if background {
            assert_eq!(app.jobs.place.as_ref().map(|p| p.doc), Some(document));
            tick_until(&mut app, &ctx, |app| app.jobs.place.is_none());
        }
        let st = app.session.active().unwrap();
        let frame = st.doc.layer(frame).unwrap();
        let children = frame.children().unwrap();
        assert_eq!(children.len(), 1, "the drop fills the original frame");
        assert!(matches!(children[0].content, photocraft_doc::LayerContent::Smart(_)));
        assert!(app.ui.transform.is_none(), "filling the frame needs no placement transform");
    }
}

#[test]
fn inactive_drop_queues_preserve_order_and_do_not_block_active_documents() {
    let mut app = app_with_canvas();
    let ctx = egui::Context::default();
    let first = app.session.active().unwrap().doc.id;
    app.session.add_document(Document::new("other", Size::new(8, 8), ColorMode::Rgb, SampleType::U8), None);
    let second = app.session.active().unwrap().doc.id;
    for (id, name) in [(first, "first.png"), (second, "other.png"), (first, "last.png")] {
        app.drop_places.push_back((id, crate::file_open::DropPlace::Bytes(name.into(), png_bytes(2, 2))));
    }
    app.place_next_dropped(&ctx);
    assert!(app.ui.transform.is_some());
    assert_eq!(app.drop_places.len(), 2);
    let names: Vec<_> = app
        .drop_places
        .iter()
        .map(|(_, p)| match p {
            crate::file_open::DropPlace::Bytes(name, _) => name.as_str(),
            _ => panic!("byte fixture"),
        })
        .collect();
    assert_eq!(names, ["first.png", "last.png"]);
    crate::transform_tool::cancel(&mut app);
    app.session.close(0).unwrap();
    app.place_next_dropped(&ctx);
    assert!(app.drop_places.is_empty(), "closed documents release queued bytes");
    assert!(app.ui.transform.is_none());
}

#[test]
fn queued_drop_waits_for_a_command_started_channel_job() {
    let mut app = app_with_canvas();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color":"#123456"})).unwrap();
    let ctx = egui::Context::default();
    let document = app.session.active().unwrap().doc.id;
    app.drop_places.push_back((document, crate::file_open::DropPlace::Bytes("queued.png".into(), png_bytes(2, 2))));
    let photocraft_engine::jobs::Started::Job(job) =
        app.session.start("edit.transform.warp", json!({"target":{"colors":[0,2]},"style":"arc","bend":20})).unwrap()
    else {
        panic!("expected a background commit")
    };
    assert!(app.ui.transform.is_none());
    assert!(photocraft_engine::channel_transform::locked(&app.session));
    app.place_next_dropped(&ctx);
    assert_eq!(app.drop_places.len(), 1, "the queued bytes must survive the job's edit lock");
    assert!(app.session.cancel_job(job));
    app.session.join_cancelled_jobs();
    app.place_next_dropped(&ctx);
    assert!(app.drop_places.is_empty());
    assert!(app.ui.transform.is_some(), "the saved drop is placed once the job releases the lock");
}

#[test]
fn queued_drop_waits_for_an_external_document_job() {
    let mut app = app_with_canvas();
    let doc = app.session.active().unwrap().doc.id;
    app.session.start_job("test.external", json!({}), "External job", true, |_| Ok(()), |_, ()| Ok(json!(null))).unwrap();
    let job = app.session.active_job().unwrap().id;
    app.drop_places.push_back((doc, crate::file_open::DropPlace::Bytes("queued.png".into(), png_bytes(4, 3))));
    let app_ctx = app.ctx().clone();
    app.place_next_dropped(&app_ctx);
    assert_eq!(app.drop_places.len(), 1, "busy document retains its drop");
    assert!(app.jobs.place.is_none());
    let layers = layer_count(&app);
    app.session.wait_job(job).unwrap();
    let app_ctx = app.ctx().clone();
    app.place_next_dropped(&app_ctx);
    assert_eq!(layer_count(&app), layers + 1);
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place));
    assert!(app.drop_places.is_empty());
}

/// An app whose importer is the real one, so an SVG opens at the size asked for. Its file picks answer with `answers`.
fn svg_app(answers: Vec<Picked>) -> Box<PhotocraftApp> {
    let services = Services {
        import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        files: Some(Arc::new(ScriptedFiles::answering(answers))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = false;
    app
}

/// The open Open SVG dialog, if any.
fn svg_dialog(app: &PhotocraftApp) -> Option<craft::ui::dialog::DialogId> {
    let id = craft::ui::dialog::dialog_id(crate::svg_open_ui::KEY);
    app.framework.dialogs.stack().contains(id).then_some(id)
}

/// A number the open Open SVG dialog shows.
fn svg_field(app: &PhotocraftApp, key: &str) -> Option<f64> {
    let id = svg_dialog(app)?;
    app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id)?.fields().number(key)
}

/// The file the open Open SVG dialog was opened for.
fn svg_dialog_path(app: &PhotocraftApp) -> Option<String> {
    svg_dialog(app).and_then(|_| crate::dialogs::params::captured(app, crate::svg_open_ui::KEY).get("path").and_then(|v| v.as_str()).map(str::to_string))
}

/// Sets Width or Height of the open Open SVG dialog, as automation does.
fn svg_set(app: &mut PhotocraftApp, key: &str, value: f64) {
    let id = svg_dialog(app).expect("the Open SVG dialog");
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, json!(value)).unwrap();
}

/// #8910: an SVG picked in File › Open asks for its size, Width and Height starting at the
/// drawing's own size, and opens at the size chosen; `file.open` from a script never asks. With
/// background jobs the drawing's size is read on a worker, and a dropped SVG keeps its tab slot.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_svg_asks_for_its_size_when_picked_but_not_from_a_script() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect x="5" y="2" width="10" height="6" fill="#f00"/></svg>"##;
    let (_dir, paths) = files("svg-size", &["icon.svg", "logo.svg", "badge.svg", "drop.svg"], svg);
    let size = |app: &PhotocraftApp| app.session.active().map(|d| (d.doc.size.width, d.doc.size.height));
    // Picked in File › Open: a dialog at 20 × 10, nothing open yet.
    let mut app = svg_app(vec![chosen(&[paths[0].clone()])]);
    app.open_dialog_file().unwrap();
    answer(&mut app);
    assert!(app.session.documents().is_empty(), "nothing opens before the answer");
    assert_eq!((svg_field(&app, "width"), svg_field(&app, "height")), (Some(20.0), Some(10.0)));
    // Width and Height keep the drawing's proportions: Height follows Width.
    svg_set(&mut app, "width", 80.0);
    assert_eq!(svg_field(&app, "height"), Some(40.0));
    let id = svg_dialog(&app).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(size(&app), Some((80, 40)), "an 80 × 40 document whose shapes scaled with it");
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(paths[0].as_str()));
    assert!(svg_dialog(&app).is_none());
    // A script's `file.open` opens at once: the drawing's own size, or `svgScale` × it.
    let ctx = egui::Context::default();
    let mut app = svg_app(Vec::new());
    menus::invoke(&mut app, &ctx, "file.open", json!({"path": paths[1]})).unwrap();
    assert!(svg_dialog(&app).is_none());
    assert_eq!(size(&app), Some((20, 10)));
    menus::invoke(&mut app, &ctx, "file.open", json!({"path": paths[2], "svgScale": 2.5})).unwrap();
    assert_eq!(size(&app), Some((50, 25)));
    for bad in [json!(-1), json!("x"), json!(null), json!(0), json!(1e-50), json!(1e300)] {
        assert!(menus::invoke(&mut app, &ctx, "file.open", json!({"path": paths[3], "svgScale": bad})).is_err(), "{bad}");
    }
    // Dropped on the tabs with background jobs: the size is read on a worker, then the dialog
    // opens; the document opens at the slot it was dropped on.
    app.background_jobs = true;
    app.open_dropped(&ctx, vec![dropped(paths[3].as_str(), Ok(svg.to_vec()))], DropTo::Slot(0));
    tick_until(&mut app, &ctx, |app| svg_dialog(app).is_some());
    svg_set(&mut app, "width", 40.0);
    assert_eq!(svg_field(&app, "height"), Some(20.0));
    let id = svg_dialog(&app).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    tick_until(&mut app, &ctx, |app| app.session.documents().iter().any(|d| d.doc.name == "drop.svg"));
    assert_eq!(app.session.documents().first().map(|d| (d.doc.name.as_str(), d.doc.size.width)), Some(("drop.svg", 40)), "at the dropped slot, 2×");
}

/// #8910 review: a synthetic click on the Open SVG dialog's OK is judged as `file.open` for the
/// dialog's own file, like `ui.dialog.confirm` is: a denied path opens nothing.
#[test]
fn a_denied_automation_cannot_open_a_file_through_the_open_svg_dialog() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="10" height="6" fill="#f00"/></svg>"##;
    let (_dir, paths) = files("svg-gate", &["icon.svg"], svg);
    let services = Services {
        import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        automation_command: Some(Box::new(
            |id, _| {
                if id == "file.open" { Err(photocraft_engine::EngineError::Other("file.open denied".into())) } else { Ok(()) }
            },
        )),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = false;
    crate::svg_open_ui::ask(&mut app, &paths[0], None).unwrap();
    let id = svg_dialog(&app).expect("the Open SVG dialog");
    app.automation_input = true;
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    assert!(app.session.documents().is_empty(), "a denied open opens nothing");
    // A person's own click is not judged.
    app.automation_input = false;
    let id = svg_dialog(&app).expect("the dialog is still there");
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.documents().len(), 1);
}

/// #8910 review: an SVG dropped on the tabs that is already open only shows its tab, so it takes
/// no slot and the next file dropped with it goes where this one would have.
#[test]
fn a_dropped_svg_that_is_already_open_does_not_use_up_a_tab_slot() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="10" height="6" fill="#f00"/></svg>"##;
    let (_dir, paths) = files("svg-slot", &["a.svg", "b.svg", "c.svg"], svg);
    let mut app = svg_app(Vec::new());
    let ctx = egui::Context::default();
    for p in &paths[..2] {
        app.open_svg_scaled(p, 1.0, None).unwrap();
    }
    assert_eq!(doc_names(&app), ["a.svg", "b.svg"]);
    // Both on the slot after the first tab: the open one is shown, the new one takes the slot.
    app.open_dropped(&ctx, vec![dropped(paths[0].as_str(), Ok(svg.to_vec())), dropped(paths[2].as_str(), Ok(svg.to_vec()))], DropTo::Slot(1));
    let id = svg_dialog(&app).expect("the Open SVG dialog for the new file");
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(doc_names(&app), ["a.svg", "c.svg", "b.svg"]);
}

#[test]
fn a_png_dropped_with_an_svg_stays_before_the_right_tab() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="10" height="6" fill="#f00"/></svg>"##;
    let (dir, paths) = files("svg-mixed-drop", &["first.svg", "second.svg"], svg);
    let png = png_bytes(4, 3);
    let png_path = dir.join("photo.png");
    std::fs::write(&png_path, &png).unwrap();
    let ctx = egui::Context::default();
    // Answer the dialogs as they come, one at a time. The PNG can finish while they wait.
    for background in [false, true] {
        for (answers, want) in [
            (vec![(0, true)], vec!["a", "first.svg", "photo.png", "b"]),
            (vec![(0, false)], vec!["a", "photo.png", "b"]),
            (vec![(0, true), (1, true)], vec!["a", "first.svg", "photo.png", "second.svg", "b"]),
            (vec![(0, false), (1, true)], vec!["a", "photo.png", "second.svg", "b"]),
            (vec![(0, true), (1, false)], vec!["a", "first.svg", "photo.png", "b"]),
        ] {
            let mut app = svg_app(Vec::new());
            app.open_bytes("a", &png).unwrap();
            app.open_bytes("b", &png).unwrap();
            app.background_jobs = background;
            let mut drop = vec![dropped(paths[0].as_str(), Ok(svg.to_vec())), dropped(&png_path, Ok(png.clone()))];
            if answers.len() == 2 {
                drop.push(dropped(paths[1].as_str(), Ok(svg.to_vec())));
            }
            app.open_dropped(&ctx, drop, DropTo::Slot(1));
            tick_until(&mut app, &ctx, |app| svg_dialog(app).is_some() && app.jobs.opens.is_empty());
            assert_eq!(doc_names(&app), ["a", "photo.png", "b"], "background {background}, before answering {answers:?}");
            for _ in 0..answers.len() {
                tick_until(&mut app, &ctx, |app| svg_dialog(app).is_some());
                let path = svg_dialog_path(&app).expect("the dialog's file");
                let accept = answers.iter().find(|(file, _)| paths[*file] == path).expect("a dialog for a dropped SVG").1;
                let id = svg_dialog(&app).unwrap();
                if accept {
                    crate::dialogs::testing::confirm(&mut app, id).unwrap();
                } else {
                    crate::dialogs::testing::cancel(&mut app, id).unwrap();
                }
                tick_until(&mut app, &ctx, |app| app.jobs.opens.is_empty());
            }
            tick_until(&mut app, &ctx, |app| app.svg_measures.is_empty() && app.svg_waiting.is_empty() && svg_dialog(app).is_none());
            assert_eq!(doc_names(&app), want, "background {background}");
            assert!(app.jobs.batches.is_empty(), "the drop has finished");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #8910 review: a dropped SVG stays between the tabs it was dropped on when others close while
/// its dialog waits, or while the open itself runs.
#[test]
fn a_dropped_svg_stays_by_its_neighbours_when_tabs_close_before_it_opens() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="10" height="6" fill="#f00"/></svg>"##;
    for background in [false, true] {
        let (_dir, paths) = files(&format!("svg-anchor-{background}"), &["a.svg", "b.svg", "c.svg", "d.svg", "new.svg"], svg);
        let mut app = svg_app(Vec::new());
        let ctx = egui::Context::default();
        for p in &paths[..4] {
            app.open_svg_scaled(p, 1.0, None).unwrap();
        }
        app.background_jobs = background;
        // Between b and c.
        app.open_dropped(&ctx, vec![dropped(paths[4].as_str(), Ok(svg.to_vec()))], DropTo::Slot(2));
        tick_until(&mut app, &ctx, |app| svg_dialog(app).is_some());
        app.session.close(0).unwrap();
        let id = svg_dialog(&app).unwrap();
        crate::dialogs::testing::confirm(&mut app, id).unwrap();
        // With a worker, another tab left of the slot closes before the document lands.
        if background {
            app.session.close(0).unwrap();
        }
        tick_until(&mut app, &ctx, |app| app.session.documents().iter().any(|d| d.doc.name == "new.svg"));
        let want: &[&str] = if background { &["new.svg", "c.svg", "d.svg"] } else { &["b.svg", "new.svg", "c.svg", "d.svg"] };
        assert_eq!(doc_names(&app), want, "background {background}");
        assert!(app.jobs.batches.is_empty());
    }
}

/// #8910 review: OK opens the version of the file whose size the dialog showed. A file changed
/// meanwhile is read again and asks again, and the open itself refuses a later change.
#[test]
fn the_open_svg_dialog_opens_only_the_file_it_measured() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="10" height="6" fill="#f00"/></svg>"##;
    let (_dir, paths) = files("svg-changed", &["icon.svg"], svg);
    let mut app = svg_app(Vec::new());
    let ctx = app.ctx().clone();
    crate::svg_open_ui::ask(&mut app, &paths[0], None).unwrap();
    std::fs::write(&paths[0], r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="100"/>"##).unwrap();
    let id = svg_dialog(&app).unwrap();
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    assert!(app.session.documents().is_empty(), "the size on show wasn't this file's");
    // The next frame reads the file again and the dialog asks again, with the new size.
    crate::jobs_ui::tick(&mut app, &ctx);
    assert_eq!((svg_field(&app, "width"), svg_field(&app, "height")), (Some(300.0), Some(100.0)));

    // A change after OK's own check: the worker's open and the inline one both refuse it.
    let stale = photocraft_engine::jobs::SourceFingerprint::of(&photocraft_engine::jobs::OpenSource::Path(paths[0].clone())).unwrap();
    std::fs::write(&paths[0], svg).unwrap();
    for background in [false, true] {
        app.background_jobs = background;
        app.session.svg_open_source = Some(stale.clone());
        let opened = app.open_svg_scaled(&paths[0], 1.0, None);
        assert_eq!(opened.is_ok(), background, "{opened:?}");
        tick_until(&mut app, &ctx, |app| app.jobs.opens.is_empty());
        assert!(app.session.documents().is_empty(), "background {background}");
        assert!(app.session.svg_open_source.is_none());
    }
}

/// File › Open as Smart Object… (#11678) asks with File › Open's dialog and opens each chosen
/// file as its own untitled document holding one embedded smart object.
#[test]
fn open_as_smart_object_dialog_opens_one_document_per_selected_file() {
    let (dir, paths) = files("open-as-so", &["one.png", "two.png", "bad.png"], &png_bytes(8, 6));
    std::fs::write(&paths[2], b"not an image").unwrap();
    let (mut app, _) = app_with(vec![chosen(&paths)]);

    menus::invoke(&mut app, &egui::Context::default(), "file.openAsSmartObject", json!({})).unwrap();
    assert!(app.file_dialog_open(), "the menu item asks for files first");
    answer(&mut app);

    assert_eq!(app.session.documents().iter().map(|d| d.doc.name.as_str()).collect::<Vec<_>>(), ["one-1", "two-1"]);
    assert!(app.session.documents().iter().all(|d| d.path.is_none() && d.doc.layers.len() == 1));
    assert_eq!(
        open_error_messages(&app),
        ["Could not open \"bad.png\" because PhotoCraft does not recognize this type of file."],
        "the unreadable file has one exact modal alert; status: {}",
        app.ui.status
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// File > Open as Smart Object... runs each file as a tracked background job like File > Open
/// does: a tab per file, the documents landing in the order picked (#28779), untitled, failures reported.
#[test]
fn open_as_smart_object_opens_in_the_background_in_the_order_picked() {
    let ctx = egui::Context::default();
    let (dir, paths) = files("open-as-so-bg", &["two.png", "one.png", "bad.png"], &png_bytes(8, 6));
    std::fs::write(&paths[2], b"not an image").unwrap();
    let (mut app, _) = app_with(vec![chosen(&paths)]);
    app.background_jobs = true;

    menus::invoke(&mut app, &ctx, "file.openAsSmartObject", json!({})).unwrap();
    answer(&mut app);
    assert_eq!(app.jobs.opens.len(), 3, "a tab for each file while it opens");
    assert!(app.session.documents().is_empty(), "nothing is on the UI thread's critical path");

    tick_until(&mut app, &ctx, |app| app.jobs.opens.is_empty());
    assert_eq!(app.session.documents().iter().map(|d| d.doc.name.as_str()).collect::<Vec<_>>(), ["two-1", "one-1"]);
    assert!(app.session.documents().iter().all(|d| d.path.is_none() && d.doc.layers.len() == 1));
    assert_eq!(
        open_error_messages(&app),
        ["Could not open \"bad.png\" because PhotoCraft does not recognize this type of file."],
        "the unreadable file has one exact modal alert; status: {}",
        app.ui.status
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn synchronous_svg_place_displays_omitted_image_warning() {
    let mut app = app_with_canvas();
    app.background_jobs = false;
    let doc = app.session.active().unwrap().doc.id;
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><rect width="2" height="2" fill="#ff0000"/><image width="2" height="2" href="data:image/png,broken"/></svg>"##;
    app.drop_places.push_back((doc, crate::file_open::DropPlace::Bytes("omitted.svg".into(), svg.to_vec())));
    app.place_next_dropped(&egui::Context::default());
    assert!(app.ui.notices.iter().any(|notice| notice.lines.iter().any(|line| line.contains("embedded") && line.contains("omitted"))));
}

/// A PDF with one page per `(width, height)` in points, each painted black all over.
fn painted_pdf(pages: &[(u32, u32)]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    let mut object = |out: &mut Vec<u8>, n: usize, body: String| {
        offsets.push((n, out.len()));
        out.extend_from_slice(format!("{n} 0 obj\n{body}\nendobj\n").as_bytes());
    };
    let n = pages.len();
    object(&mut out, 1, "<< /Type /Catalog /Pages 2 0 R >>".into());
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i)).collect();
    object(&mut out, 2, format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")));
    for (i, (w, h)) in pages.iter().enumerate() {
        object(&mut out, 3 + i, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << >> /Contents {} 0 R >>", 3 + n + i));
    }
    for (i, (w, h)) in pages.iter().enumerate() {
        let paint = format!("0 0 0 rg 0 0 {w} {h} re f");
        object(&mut out, 3 + n + i, format!("<< /Length {} >>\nstream\n{paint}\nendstream", paint.len()));
    }
    offsets.sort();
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for (_, at) in &offsets {
        out.extend_from_slice(format!("{at:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
}

/// Width over height of what each smart object layer of the active document shows.
fn smart_layer_aspects(app: &PhotocraftApp) -> Vec<f64> {
    app.session
        .active()
        .unwrap()
        .doc
        .layers
        .iter()
        .filter_map(|l| match &l.content {
            photocraft_doc::LayerContent::Smart(sm) => sm.cache.as_ref().map(|px| px.content_bounds()),
            _ => None,
        })
        .map(|b| f64::from(b.x1 - b.x0) / f64::from(b.y1 - b.y0))
        .collect()
}

/// Width over height of the contents each smart object layer of the active document holds, as Edit
/// Contents or a new render of the layer reads them.
fn smart_contents_aspects(app: &PhotocraftApp) -> Vec<f64> {
    app.session
        .active()
        .unwrap()
        .doc
        .layers
        .iter()
        .filter_map(|l| match &l.content {
            photocraft_doc::LayerContent::Smart(sm) => match &sm.source {
                photocraft_doc::SmartSource::Embedded { file_name, bytes } => photocraft_engine::smart_cmds::decode_source(file_name, bytes).ok(),
                _ => None,
            },
            _ => None,
        })
        .map(|d| f64::from(d.size.width) / f64::from(d.size.height))
        .collect()
}

/// #13136: a three-page PDF dropped on the canvas lands as three layers, one page each, placed one
/// after another in Free Transform like files dropped together, instead of one layer holding every
/// page side by side. Each keeps showing its own page once its transform is applied.
#[test]
fn a_multi_page_pdf_dropped_on_the_canvas_is_placed_page_by_page() {
    let (mut app, _) = app_with(Vec::new());
    app.run("file.new", json!({"width": 2000, "height": 2000, "depth": 8})).unwrap();
    let ctx = app.ctx().clone();
    let doc = app.session.active().unwrap().doc.id;
    let layers = layer_count(&app);
    // A wide page, a square one and a tall one.
    let pdf = painted_pdf(&[(100, 60), (80, 80), (60, 100)]);
    app.drop_places.push_back((doc, crate::file_open::DropPlace::Bytes("pres.pdf".into(), pdf)));
    for placed in 1..=3 {
        app.place_next_dropped(&ctx);
        assert_eq!(layer_count(&app), layers + placed, "page {placed} is a layer of its own: {}", app.ui.status);
        assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place), "page {placed} is in Free Transform");
        crate::transform_tool::commit(&mut app);
    }
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 3, "three pages, three layers");
    assert!(app.drop_places.is_empty());
    let aspects = smart_layer_aspects(&app);
    assert_eq!(aspects.len(), 3, "{aspects:?}");
    assert_eq!(aspects.iter().filter(|a| **a > 1.3).count(), 1, "one wide page: {aspects:?}");
    assert_eq!(aspects.iter().filter(|a| (**a - 1.0).abs() < 0.1).count(), 1, "one square page: {aspects:?}");
    assert_eq!(aspects.iter().filter(|a| **a < 0.8).count(), 1, "one tall page: {aspects:?}");
    let contents = smart_contents_aspects(&app);
    assert!(contents.len() == 3 && contents.iter().all(|a| *a < 2.0), "each layer holds its own page, not all three side by side: {contents:?}");
}

#[test]
fn every_page_of_a_dropped_pdf_is_centred_on_the_artboard() {
    let (mut app, _) = app_with(Vec::new());
    app.run("file.new", json!({"width": 1000, "height": 900, "depth": 8})).unwrap();
    let ctx = app.ctx().clone();
    let doc = app.session.active().unwrap().doc.id;
    let result = app.run("layer.new.artboard", json!({"rect":[20,20,800,800],"name":"Target"})).unwrap();
    let id = photocraft_doc::LayerId(result["layer"].as_u64().unwrap());
    let target = CanvasDropTarget::Artboard(id);
    let source = Box::new(DropPlace::Bytes("two.pdf".into(), painted_pdf(&[(80, 60), (60, 80)])));
    app.drop_places.push_back((doc, DropPlace::At { source, target }));
    for _ in 0..2 {
        app.place_next_dropped(&ctx);
        assert!(app.ui.transform.is_some(), "{}", app.ui.status);
        let st = app.session.active().unwrap();
        let layer = st.active_layer.unwrap();
        assert_eq!(st.doc.artboard_of(layer), Some(id));
        let b = photocraft_compose::layer_bounds(st.doc.layer(layer).unwrap(), st.doc.bounds());
        let board = st.doc.layer(id).unwrap().artboard().unwrap().rect;
        assert!((b.x0 + b.x1 - board.x0 - board.x1).abs() <= 2 && (b.y0 + b.y1 - board.y0 - board.y1).abs() <= 2, "{b:?} on {board:?}");
        crate::transform_tool::commit(&mut app);
    }
    assert!(app.drop_places.is_empty());
}

/// A PDF of one page is placed as one layer, as before.
#[test]
fn a_one_page_pdf_dropped_on_the_canvas_is_placed_as_before() {
    let (mut app, _) = app_with(Vec::new());
    app.run("file.new", json!({"width": 2000, "height": 2000, "depth": 8})).unwrap();
    let ctx = app.ctx().clone();
    let doc = app.session.active().unwrap().doc.id;
    let layers = layer_count(&app);
    app.drop_places.push_back((doc, crate::file_open::DropPlace::Bytes("one.pdf".into(), painted_pdf(&[(80, 80)]))));
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 1);
    crate::transform_tool::commit(&mut app);
    assert!(app.drop_places.is_empty(), "nothing more waits");
}

/// The pages a canvas drop places follow Preferences › File Handling's PDF page range and stop at
/// the page limit.
#[test]
fn dropped_pdf_pages_follow_the_page_range_and_limit() {
    assert_eq!(pdf_drop_range(3, 0, 0), (vec![1, 2, 3], 3), "every page by default");
    assert_eq!(pdf_drop_range(5, 2, 4), (vec![2, 3, 4], 3));
    assert_eq!(pdf_drop_range(5, 4, 0), (vec![4, 5], 2), "a range with no last page runs to the end");
    assert_eq!(pdf_drop_range(3, 2, 9), (vec![2, 3], 2), "a last page past the end stops at the end");
    assert!(pdf_drop_range(3, 5, 0).0.is_empty(), "a range past the end places nothing page by page");
    assert_eq!(pdf_drop_range(3, 3, 1), (vec![3], 1), "a last page before the first is the first, as the importer reads it");
    let (pages, in_range) = pdf_drop_range(40, 0, 0);
    assert_eq!((pages.len(), in_range), (MAX_DROPPED_PDF_PAGES, 40));
    assert!(pages.windows(2).all(|w| w[0] < w[1]), "in page order");
}

/// #13136: with Preferences › File Handling's page range on one page of a multi-page PDF, a canvas
/// drop places that page alone, and its layer keeps showing that page once its transform is
/// applied, not every page squeezed into the page's box.
#[test]
fn a_one_page_range_of_a_multi_page_pdf_dropped_on_the_canvas_keeps_that_page() {
    let (mut app, _) = app_with(Vec::new());
    app.run("file.new", json!({"width": 2000, "height": 2000, "depth": 8})).unwrap();
    app.session.edit_prefs(|p| (p.file_handling.pdf_first_page, p.file_handling.pdf_last_page) = (2, 2));
    let ctx = app.ctx().clone();
    let doc = app.session.active().unwrap().doc.id;
    let layers = layer_count(&app);
    app.drop_places.push_back((doc, crate::file_open::DropPlace::Bytes("pres.pdf".into(), painted_pdf(&[(100, 60), (80, 80), (60, 100)]))));
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 1, "{}", app.ui.status);
    crate::transform_tool::commit(&mut app);
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 1, "one page in range, one layer");
    let contents = smart_contents_aspects(&app);
    assert!(contents.len() == 1 && (contents[0] - 1.0).abs() < 0.1, "the layer holds square page 2 alone: {contents:?}");
}

/// #13136 splits only drops on the canvas: a multi-page PDF chosen with other files in File › Place
/// Embedded's dialog is placed as one layer, as the dialog places a single file.
#[test]
fn a_multi_page_pdf_picked_in_place_embedded_is_one_layer() {
    let (mut app, _) = app_with(Vec::new());
    app.run("file.new", json!({"width": 2000, "height": 2000, "depth": 8})).unwrap();
    let ctx = app.ctx().clone();
    let doc = app.session.active().unwrap().doc.id;
    let layers = layer_count(&app);
    let pick = crate::file_open::DropPlace::Bytes("pres.pdf".into(), painted_pdf(&[(100, 60), (80, 80), (60, 100)]));
    app.drop_places.push_back((doc, crate::file_open::DropPlace::At { source: Box::new(pick), target: CanvasDropTarget::Canvas }));
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 1, "{}", app.ui.status);
    crate::transform_tool::commit(&mut app);
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 1, "the picked PDF is one layer");
    assert!(app.drop_places.is_empty());
}

/// A `.pdf` whose header does not start the file is read by the PDF importer all the same, so a
/// canvas drop of it is placed page by page too.
#[test]
fn a_multi_page_pdf_whose_header_is_not_first_is_placed_page_by_page() {
    let (mut app, _) = app_with(Vec::new());
    app.run("file.new", json!({"width": 2000, "height": 2000, "depth": 8})).unwrap();
    let ctx = app.ctx().clone();
    let doc = app.session.active().unwrap().doc.id;
    let layers = layer_count(&app);
    let mut pdf = b"\n".to_vec();
    pdf.extend(painted_pdf(&[(100, 60), (80, 80)]));
    app.drop_places.push_back((doc, crate::file_open::DropPlace::Bytes("pres.pdf".into(), pdf)));
    for placed in 1..=2 {
        app.place_next_dropped(&ctx);
        assert_eq!(layer_count(&app), layers + placed, "page {placed} is a layer of its own: {}", app.ui.status);
        crate::transform_tool::commit(&mut app);
    }
    assert!(app.drop_places.is_empty());
    let contents = smart_contents_aspects(&app);
    assert!(contents.len() == 2 && contents.iter().all(|a| *a < 1.8), "each layer holds its own page: {contents:?}");
}

/// #13136: a page range saved with its last page before its first places the first page alone,
/// as File › Open reads that range, and the layer keeps only that page.
#[test]
fn a_reversed_page_range_dropped_on_the_canvas_places_its_first_page() {
    let (mut app, _) = app_with(Vec::new());
    app.run("file.new", json!({"width": 2000, "height": 2000, "depth": 8})).unwrap();
    app.session.edit_prefs(|p| (p.file_handling.pdf_first_page, p.file_handling.pdf_last_page) = (2, 1));
    let ctx = app.ctx().clone();
    let doc = app.session.active().unwrap().doc.id;
    let layers = layer_count(&app);
    app.drop_places.push_back((doc, crate::file_open::DropPlace::Bytes("pres.pdf".into(), painted_pdf(&[(100, 60), (80, 80), (60, 100)]))));
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 1, "{}", app.ui.status);
    crate::transform_tool::commit(&mut app);
    app.place_next_dropped(&ctx);
    assert_eq!(layer_count(&app), layers + 1, "one page in range, one layer");
    let contents = smart_contents_aspects(&app);
    assert!(contents.len() == 1 && (contents[0] - 1.0).abs() < 0.1, "the layer holds square page 2 alone: {contents:?}");
}
