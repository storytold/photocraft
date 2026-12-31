//! #26744: File › Import › Video Frames to Layers asks for a file, not for a folder.

use std::path::Path;
use std::sync::Arc;

use craft::host::{PickKind, PickRequest, Picked, ScriptedFiles};
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

const COMMAND: &str = "file.import.videoFramesToLayers";

fn app_picking(answers: Vec<Picked>) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::answering(answers));
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    (app, files)
}

fn picked(path: &Path) -> Picked {
    Picked::Paths(vec![path.to_path_buf()])
}

/// Chooses the menu item with `params` and lets the dialog's answer arrive.
fn choose(app: &mut PhotocraftApp, params: Value) {
    let ctx = app.ctx().clone();
    super::invoke(app, &ctx, COMMAND, params).unwrap();
    app.poll_file_dialog();
}

/// Layers and history states.
fn state(app: &PhotocraftApp) -> (usize, usize) {
    let d = app.session.active().unwrap();
    (d.doc.walk().len(), d.history.entries().len())
}

/// Whether a picker showing `request` starts on a file type that lists a file named `name`.
fn first_type_lists(request: &PickRequest, name: &str) -> bool {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or_default();
    request.filters.first().is_some_and(|f| f.extensions.iter().any(|e| e == "*" || e.eq_ignore_ascii_case(ext)))
}

/// An animated GIF of solid 4x4 frames, one per colour.
fn write_gif(path: &Path, colours: &[[u8; 3]]) {
    use photocraft_codecs::web::{GifFrame, encode_gif_animated};
    let frames: Vec<GifFrame> = colours.iter().map(|&c| GifFrame { indices: vec![0; 16], palette: vec![c], transparent: None, delay_cs: 10 }).collect();
    std::fs::write(path, encode_gif_animated(4, 4, &frames, true).unwrap()).unwrap();
}

/// An animated WebP of solid 4x4 frames, one per colour, each a lossless still in an ANMF chunk.
fn write_webp(path: &Path, colours: &[[u8; 3]]) {
    use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image, encode};
    let chunk = |id: &[u8; 4], data: &[u8]| {
        let mut c = id.to_vec();
        c.extend_from_slice(&(data.len() as u32).to_le_bytes());
        c.extend_from_slice(data);
        if data.len() % 2 == 1 {
            c.push(0);
        }
        c
    };
    let size = [3, 0, 0, 3, 0, 0];
    let mut body = b"WEBP".to_vec();
    body.extend(chunk(b"VP8X", &[[0x02, 0, 0, 0].as_slice(), &size].concat()));
    body.extend(chunk(b"ANIM", &[0; 6]));
    for c in colours {
        let img = Image::from_u8(4, 4, ChannelLayout::Rgb, c.repeat(16)).unwrap();
        let still = encode(&img, Format::WebP, &EncodeOptions::default()).unwrap();
        let at = still.windows(4).position(|w| w == b"VP8L").unwrap();
        let len = u32::from_le_bytes(still[at + 4..at + 8].try_into().unwrap()) as usize;
        let anmf = [[0; 6].as_slice(), &size, &[100, 0, 0], &[0x02], &chunk(b"VP8L", &still[at + 8..at + 8 + len])].concat();
        body.extend(chunk(b"ANMF", &anmf));
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend(body);
    std::fs::write(path, out).unwrap();
}

/// A little-endian TIFF with one 4x4 8-bit gray page per level, chained in order.
fn write_tiff(path: &Path, levels: &[u8]) {
    let mut f = b"II".to_vec();
    f.extend_from_slice(&42u16.to_le_bytes());
    f.extend_from_slice(&0u32.to_le_bytes());
    let mut next_field = 4;
    for &level in levels {
        let pixels_at = f.len() as u32;
        f.extend([level; 16]);
        let ifd_at = f.len() as u32;
        f[next_field..next_field + 4].copy_from_slice(&ifd_at.to_le_bytes());
        let entries: [(u16, u16, u32); 10] =
            [(254, 4, 0), (256, 4, 4), (257, 4, 4), (258, 3, 8), (259, 3, 1), (262, 3, 1), (273, 4, pixels_at), (277, 3, 1), (278, 4, 4), (279, 4, 16)];
        f.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, ty, v) in entries {
            f.extend_from_slice(&tag.to_le_bytes());
            f.extend_from_slice(&ty.to_le_bytes());
            f.extend_from_slice(&1u32.to_le_bytes());
            f.extend_from_slice(&v.to_le_bytes());
        }
        next_field = f.len();
        f.extend_from_slice(&0u32.to_le_bytes());
    }
    std::fs::write(path, f).unwrap();
}

fn write_png(path: &Path) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    std::fs::write(path, photocraft_io::export(&s.active().unwrap().doc, "frame.png", &Default::default()).unwrap().bytes).unwrap();
}

#[test]
fn the_menu_item_asks_for_one_file_starting_on_all_formats() {
    let (mut app, files) = app_picking(vec![]);
    choose(&mut app, json!({}));
    let asked = files.requests();
    let [request] = asked.as_slice() else { panic!("one dialog, got {asked:?}") };
    assert_eq!(request.kind, PickKind::Open, "a file dialog for one file");
    // The type the picker starts on lists every file: the animations the command reads, footage,
    // and a name with an extension of no format.
    for name in ["a.gif", "a.webp", "a.tif", "a.mov", "a.MP4", "a.unknown", "plain"] {
        assert!(first_type_lists(request, name), "{name} is hidden when the dialog opens: {:?}", request.filters.first());
    }
    // The macOS panel has no type menu and reads no `*`: it allows only the extensions named.
    for ext in ["gif", "webp", "tif", "tiff"] {
        assert!(request.filters.iter().any(|f| f.extensions.iter().any(|e| e == ext)), ".{ext} cannot be picked on macOS: {:?}", request.filters);
    }
    // A second type narrows the list to footage.
    let footage: Vec<_> =
        request.filters.iter().skip(1).filter(|f| f.extensions.iter().any(|e| e == "mp4") && f.extensions.iter().any(|e| e == "mov")).collect();
    let [footage] = footage.as_slice() else { panic!("one footage type after the first, got {:?}", request.filters) };
    assert!(!footage.extensions.iter().any(|e| e == "*" || e == "gif" || e == "png"), "the footage type lists stills: {footage:?}");
}

#[test]
fn picking_one_animated_file_imports_each_of_its_frames() {
    let dir = tempfile::tempdir().unwrap();
    let gif = dir.path().join("three.gif");
    let gif_colors = [[255, 0, 0], [0, 255, 0], [0, 0, 255]];
    write_gif(&gif, &gif_colors);
    let webp = dir.path().join("two.webp");
    let webp_colors = [[255, 0, 0], [0, 0, 255]];
    write_webp(&webp, &webp_colors);
    let tiff = dir.path().join("four.tif");
    let levels = [0, 255, 0, 255];
    write_tiff(&tiff, &levels);
    let tiff_colors = levels.map(|level| [level; 3]);
    // Other stills beside the picked file stay out: the file is imported, not its folder.
    write_png(&dir.path().join("beside.png"));
    for (file, colors) in [(&gif, gif_colors.as_slice()), (&webp, webp_colors.as_slice()), (&tiff, tiff_colors.as_slice())] {
        let (mut app, _) = app_picking(vec![picked(file)]);
        let (layers, states) = state(&app);
        choose(&mut app, json!({}));
        assert!(!app.ui.status_error, "{}: {}", file.display(), app.ui.status);
        assert_eq!(state(&app), (layers + colors.len(), states + 1), "{}: one layer per frame, in one history state", file.display());
        let doc = &app.session.active().unwrap().doc;
        for (i, expected) in colors.iter().enumerate() {
            let layer = &doc.layers[layers + i];
            assert_eq!(layer.name, format!("Frame {}", i + 1));
            let pixel = layer.surface().unwrap().pixel(0, 0);
            let rgb = [pixel[0], pixel[1], pixel[2]].map(|v| (v * 255.0).round() as u8);
            assert_eq!(&rgb, expected, "{}: {}", file.display(), layer.name);
        }
    }
}

#[test]
fn the_dialog_leaves_its_start_folder_to_the_last_pick() {
    let dir = tempfile::tempdir().unwrap();
    let gif = dir.path().join("two.gif");
    write_gif(&gif, &[[255, 0, 0], [0, 255, 0]]);
    let (mut app, files) = app_picking(vec![picked(&gif), Picked::Cancelled]);
    let recent = dir.path().join("elsewhere").join("opened.psd");
    *app.ui.recent_files = vec![recent.to_string_lossy().into_owned()];
    choose(&mut app, json!({}));
    choose(&mut app, json!({}));
    let asked = files.requests();
    let [first, second] = asked.as_slice() else { panic!("two dialogs, got {asked:?}") };
    // The file service starts a request in the folder of the last file picked for the same
    // purpose unless the request names a folder. A folder named here (that of the most recent
    // document, as other pickers name it) would win over the last import's folder.
    for request in [first, second] {
        assert_eq!(request.directory, None, "a named folder overrides the folder of the last import");
        assert_eq!(request.default_directory.as_deref(), recent.parent(), "before any import: the folder of the most recent file");
    }
    assert_eq!(first.purpose, second.purpose);
    // Other open dialogs do not move this one: File › Open's purpose is another.
    app.open_dialog_file().unwrap();
    let asked = files.requests();
    let open = asked.last().unwrap();
    assert_ne!(open.purpose, first.purpose, "File › Open shares the import's remembered folder");
}

#[test]
fn a_folder_passed_as_path_still_imports_as_an_image_sequence_without_a_dialog() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["f01.png", "f02.png", "f03.png"] {
        write_png(&dir.path().join(name));
    }
    let (mut app, files) = app_picking(vec![]);
    let (layers, _) = state(&app);
    choose(&mut app, json!({"path": dir.path().to_string_lossy()}));
    assert_eq!(files.requests(), [], "a path asks nothing");
    assert_eq!(state(&app).0, layers + 3, "one layer per still of the folder");
}

#[test]
fn cancelling_the_dialog_changes_nothing() {
    let (mut app, files) = app_picking(vec![Picked::Cancelled]);
    let before = state(&app);
    let status = app.ui.status.clone();
    choose(&mut app, json!({}));
    assert_eq!(files.requests().len(), 1, "the dialog was shown");
    assert_eq!(state(&app), before);
    assert_eq!((app.ui.status.as_str(), app.ui.status_error), (status.as_str(), false), "a cancel reports nothing");
    assert!(!app.file_dialog_open(), "the dialog is done: the next one can open");
}

#[test]
fn the_frames_go_to_the_document_the_item_was_chosen_in() {
    let dir = tempfile::tempdir().unwrap();
    let gif = dir.path().join("three.gif");
    write_gif(&gif, &[[255, 0, 0], [0, 255, 0], [0, 0, 255]]);
    let (mut app, _) = app_picking(vec![picked(&gif)]);
    let asked_in = app.active_doc_id().unwrap();
    let before = state(&app);
    let ctx = app.ctx().clone();
    super::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    // Another document becomes active while the dialog is open, as a script can make one.
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let other = app.active_doc_id().unwrap();
    // What the user targets and selects there is theirs: they never left that document.
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    assert!(app.ui.mask_target, "a new mask is targeted");
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[1, 1], [6, 1], [6, 6]]}]}})).unwrap();
    app.ui.tool = crate::state::Tool::DirectSelection;
    app.ui.selected_path = Some("work".into());
    app.sync_views();
    let owner = crate::direct_select::Owner::current(&app);
    app.ui.direct_selection =
        crate::direct_select::DirectSelection { target: Some(crate::direct_select::PathRef::Work), anchors: vec![[0, 1]], owner, ..Default::default() };
    let other_before = state(&app);
    app.ui.status = "Previous command failed".into();
    app.ui.status_error = true;
    app.poll_file_dialog();
    assert!(app.ui.status.is_empty());
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(app.active_doc_id(), Ok(other), "the answer changed which document is active");
    assert_eq!(state(&app), other_before, "the frames went to the document that was active when the dialog was answered");
    app.sync_views();
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"), "the import cleared the Paths panel selection of the document the user is in");
    assert!(app.ui.mask_target && app.session.tools.mask_targeted, "the import dropped the mask target of the document the user is in");
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]], "the import dropped the anchors selected in the document the user is in");
    app.refocus(asked_in).unwrap();
    assert_eq!(state(&app), (before.0 + 3, before.1 + 1), "one layer per frame in the document the item was chosen in");
}

#[test]
fn an_import_into_another_document_keeps_the_gradient_mode_of_the_document_the_user_is_in() {
    use photocraft_doc::BlendMode;
    let dir = tempfile::tempdir().unwrap();
    let gif = dir.path().join("two.gif");
    write_gif(&gif, &[[255, 0, 0], [0, 255, 0]]);
    let files = Arc::new(ScriptedFiles::answering(vec![picked(&gif)]));
    let mut app = PhotocraftApp::new(Session::new(), Services { files: Some(files), ..Default::default() });
    // The document the item is chosen in greys Hue in the Gradient tool's Mode list (#17543).
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "grayscale", "depth": 16})).unwrap();
    let asked_in = app.active_doc_id().unwrap();
    let layers = state(&app).0;
    let ctx = app.ctx().clone();
    super::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    // The user is in an RGB document, which allows Hue, when the dialog answers.
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    app.ui.tool_options.gradient_blend_mode = BlendMode::Hue;
    app.poll_file_dialog();
    assert!(!app.ui.status_error, "{}", app.ui.status);
    app.sync_views();
    assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Hue, "the import reset the Gradient mode of a document that allows it");
    app.refocus(asked_in).unwrap();
    assert!(state(&app).0 > layers, "the frames went to the document the item was chosen in");
}
