//! #30066: Filter Gallery's Load Texture…: a PSD file as the texture of Conté Crayon, Glass, Rough Pastels, Texturizer and
//! Underpainting, in the window and through the commands. Every texture file is made here.

use std::path::Path;
use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;

use super::*;

/// The filters with a Texture list.
const TEXTURED: [&str; 5] = ["conteCrayon", "glass", "roughPastels", "texturizer", "underpainting"];
const SIDE: i32 = 64;

/// A PSD of `w` x `h` grey pixels whose brightness is `height(x, y)`, written to `dir/name`.
fn texture_psd(dir: &Path, name: &str, (w, h): (i32, i32), height: impl Fn(i32, i32) -> f32) -> String {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": w, "height": h})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 0..h {
            for x in 0..w {
                let v = height(x, y);
                surface.write_pixel(x, y, &[v, v, v, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    let bytes = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

/// Dark and light stripes across x, 4 px each: the height repeats every 8 px and does not change along y.
fn stripes(dir: &Path) -> String {
    texture_psd(dir, "stripes.psd", (8, 8), |x, _| if x < 4 { 0.2 } else { 0.8 })
}

/// An app with one `SIDE` x `SIDE` layer painted by `paint`, and that layer.
fn app_with(services: crate::Services, paint: impl Fn(i32, i32) -> [f32; 4]) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.session.execute("file.new", json!({"width": SIDE, "height": SIDE})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..SIDE {
                for x in 0..SIDE {
                    surface.write_pixel(x, y, &paint(x, y));
                }
            }
            Ok(())
        })
        .unwrap();
    app.sync_views();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    (app, layer)
}

/// Flat mid grey: only the texture's relief changes it.
fn grey_app() -> (Box<PhotocraftApp>, LayerId) {
    app_with(Default::default(), |_, _| [0.5, 0.5, 0.5, 1.0])
}

/// A checkerboard of colours, which Glass visibly moves.
fn checker(x: i32, y: i32) -> [f32; 4] {
    let v = ((x / 5 + y / 5) % 2) as f32;
    [v, 0.4, 1.0 - v, 1.0]
}

/// The layer's pixels (RGBA, row by row).
fn pixels(app: &PhotocraftApp, layer: LayerId) -> Vec<f32> {
    let doc = &app.session.active().unwrap().doc;
    doc.layer(layer).unwrap().surface().unwrap().read_region(Rect::new(0, 0, SIDE, SIDE))
}

/// The red of pixel `(x, y)`.
fn red(px: &[f32], x: i32, y: i32) -> f32 {
    px[((y * SIDE + x) * 4) as usize]
}

/// The layer after `command` ran with `params`, undone again so the next run starts from the same pixels.
fn filtered(app: &mut PhotocraftApp, layer: LayerId, command: &str, params: Value) -> Vec<f32> {
    app.run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
    let out = pixels(app, layer);
    app.run("edit.undo", json!({})).unwrap();
    out
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn the_flattened_brightness_is_the_height_and_tiles() {
    let dir = tempfile::tempdir().unwrap();
    let stripes = stripes(dir.path());
    let flat = texture_psd(dir.path(), "flat.psd", (8, 8), |_, _| 0.6);
    let (mut app, layer) = grey_app();
    let source = pixels(&app, layer);
    let run = |app: &mut PhotocraftApp, file: &str, scaling: u32| {
        filtered(app, layer, "filter.gallery.texturizer", json!({"textureFile": file, "relief": 50, "light": "left", "scaling": scaling}))
    };

    // At 100 % the relief repeats every 8 px across and is the same on every row.
    let out = run(&mut app, &stripes, 100);
    assert!((0..8).any(|x| (red(&out, x, 5) - 0.5).abs() > 0.02), "the stripes give relief");
    for x in 0..SIDE - 8 {
        assert_eq!(red(&out, x, 5), red(&out, x + 8, 5), "x {x}: the 8 px texture repeats edge to edge");
        assert_eq!(red(&out, x, 5), red(&out, x, 40), "x {x}: the stripes run down the picture");
    }
    // At 200 % the period doubles.
    let out = run(&mut app, &stripes, 200);
    for x in 0..SIDE - 16 {
        assert_eq!(red(&out, x, 5), red(&out, x + 16, 5), "x {x}: 200 % repeats every 16 px");
    }
    assert!((0..16).any(|x| red(&out, x, 5) != red(&out, x + 8, 5)), "and no longer every 8 px");
    // A file of one brightness is flat: no relief at all.
    assert_eq!(run(&mut app, &flat, 100), source, "an even brightness is an even height");
}

#[test]
fn scaling_invert_relief_and_light_change_a_loaded_texture() {
    let dir = tempfile::tempdir().unwrap();
    let stripes = stripes(dir.path());
    let (mut app, layer) = grey_app();
    let source = pixels(&app, layer);
    let mut run = |extra: Value| {
        let mut p = json!({"textureFile": stripes, "relief": 40, "light": "left"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        filtered(&mut app, layer, "filter.gallery.texturizer", p)
    };
    let plain = run(json!({}));
    let inverted = run(json!({"invert": true}));
    // Invert turns the relief over: what got lighter gets darker by about as much.
    let mut turned = 0;
    for x in 0..8 {
        let (a, b) = (red(&plain, x, 3) - 0.5, red(&inverted, x, 3) - 0.5);
        assert!((a + b).abs() <= 2.5 / 255.0, "x {x}: {a} and {b} mirror");
        turned += usize::from(a.abs() > 0.02);
    }
    assert!(turned > 0);
    assert_eq!(run(json!({"relief": 0})), source, "Relief 0 leaves the picture");
    // Light from the top runs along the stripes: they cast no relief.
    assert_eq!(run(json!({"light": "top"})), source, "the light's direction counts");
    assert_ne!(run(json!({"relief": 10})), plain, "Relief sets the depth");
    assert_ne!(run(json!({"scaling": 150})), plain, "Scaling sizes the texture");

    // Glass has Scaling and Invert only; both act on the loaded file.
    let (mut app, layer) = app_with(Default::default(), checker);
    let mut glass = |extra: Value| {
        let mut p = json!({"textureFile": stripes, "distortion": 10});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        filtered(&mut app, layer, "filter.gallery.glass", p)
    };
    let plain = glass(json!({}));
    assert_ne!(glass(json!({"invert": true})), plain);
    assert_ne!(glass(json!({"scaling": 200})), plain);
}

#[test]
fn filter_gallery_commands_take_a_texture_file() {
    let dir = tempfile::tempdir().unwrap();
    let stripes = stripes(dir.path());
    let (mut app, layer) = app_with(Default::default(), checker);
    for key in TEXTURED {
        let command = format!("filter.gallery.{key}");
        let settings = if key == "glass" { json!({"distortion": 10}) } else { json!({"relief": 30}) };
        let built_in = filtered(&mut app, layer, &command, settings.clone());
        let mut with_file = settings.clone();
        with_file["textureFile"] = json!(stripes);
        let loaded = filtered(&mut app, layer, &command, with_file.clone());
        assert_ne!(loaded, built_in, "{key}: the file replaces the built-in texture");
        // The same effect inside a stack gives the same pixels.
        let stacked = filtered(&mut app, layer, KEY, json!({"effects": [{"filter": key, "params": with_file}]}));
        assert_eq!(stacked, loaded, "{key}: filter.filterGallery takes it inside effects");
        // An empty path names no file.
        let mut none = settings.clone();
        none["textureFile"] = json!("");
        assert_eq!(filtered(&mut app, layer, &command, none), built_in, "{key}");
    }
}

#[test]
fn an_unreadable_texture_file_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("picture.psd");
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    std::fs::write(&png, photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes).unwrap();
    let garbage = dir.path().join("garbage.psd");
    std::fs::write(&garbage, b"8BPS but nothing after it").unwrap();
    let missing = dir.path().join("missing.psd");
    let (mut app, layer) = app_with(Default::default(), checker);
    let source = pixels(&app, layer);
    let steps = history(&app);
    for file in [&png, &garbage, &missing, &dir.path().to_path_buf()] {
        let file = file.to_string_lossy().into_owned();
        for (command, params) in
            [("filter.gallery.texturizer", json!({"textureFile": file})), (KEY, json!({"effects": [{"filter": "glass", "params": {"textureFile": file}}]}))]
        {
            let error = app.run(command, params).expect_err(&file);
            let name = Path::new(&file).file_name().unwrap().to_string_lossy().into_owned();
            assert!(error.contains(&name), "{command}: the error names the file: {error}");
            assert_eq!((pixels(&app, layer), history(&app)), (source.clone(), steps), "{command} {file}: nothing changed");
        }
    }
}

#[test]
fn bad_texture_file_params_are_refused() {
    let (mut app, layer) = app_with(Default::default(), checker);
    let source = pixels(&app, layer);
    let long = "x".repeat(10_000);
    for bad in [json!(3), json!({}), json!([]), json!(true), json!("\u{0}"), json!(long)] {
        assert!(app.run("filter.gallery.conteCrayon", json!({"textureFile": bad})).is_err(), "{bad}");
        assert!(app.run(KEY, json!({"effects": [{"filter": "underpainting", "params": {"textureFile": bad}}]})).is_err(), "{bad}");
    }
    assert_eq!(pixels(&app, layer), source);
}

#[test]
fn built_in_textures_keep_their_pixels() {
    // Hashes of each filter's defaults on the checkerboard, computed before the texture file existed.
    let (mut app, layer) = app_with(Default::default(), checker);
    let hash = |px: &[f32]| px.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| (h ^ u64::from((v * 255.0).round() as u8)).wrapping_mul(0x100_0000_01b3));
    let got: Vec<(&str, u64)> = TEXTURED.iter().map(|key| (*key, hash(&filtered(&mut app, layer, &format!("filter.gallery.{key}"), json!({}))))).collect();
    assert_eq!(got, BUILT_IN_HASHES);
    // A stored effect without a texture file still decodes.
    let old: photocraft_algo::GalleryEffect = serde_json::from_value(json!({"filter": "texturizer", "values": {"relief": 4.0}})).unwrap();
    assert_eq!((old.texture_file.as_deref(), old.get("relief"), old.choice("texture")), (None, 4.0, "canvas"));
}

const BUILT_IN_HASHES: [(&str, u64); 5] = [
    ("conteCrayon", 12846638071974329790),
    ("glass", 14385270235489403889),
    ("roughPastels", 8819867150631931846),
    ("texturizer", 8108330904784876513),
    ("underpainting", 15656444636182396405),
];

/// The first smart filter of the smart object `layer` rendered again from its recorded params, as a re-render of the
/// smart object runs it, and with `edit` applied to those params first.
fn rerendered(app: &PhotocraftApp, layer: LayerId, edit: impl Fn(&mut Value)) -> Vec<f32> {
    let doc = &app.session.active().unwrap().doc;
    let photocraft_doc::LayerContent::Smart(sm) = &doc.layer(layer).unwrap().content else { panic!("not a smart object") };
    let f = &sm.smart_filters[0];
    let below = photocraft_engine::smart_cmds::render_below_filter(doc, sm, 0).unwrap().unwrap();
    let mut params = f.params.clone();
    edit(&mut params);
    let canvas = doc.bounds();
    let out = photocraft_engine::filters::apply_filter_to_surface(&f.command, &params, &below, canvas, None, canvas).unwrap().expect("the filter renders");
    out.read_region(canvas)
}

#[test]
fn a_texture_smart_filter_renders_again_the_same_and_says_when_the_file_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let stripes = stripes(dir.path());
    let (mut app, _) = app_with(Default::default(), checker);
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.run("filter.gallery.texturizer", json!({"textureFile": stripes, "relief": 30})).unwrap();
    let recorded = |app: &PhotocraftApp| match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        photocraft_doc::LayerContent::Smart(sm) => sm.smart_filters[0].params.clone(),
        _ => panic!("not a smart object"),
    };
    assert_eq!(recorded(&app)["textureFile"], json!(stripes), "the smart filter records the file");
    let without_file = |p: &mut Value| {
        p.as_object_mut().unwrap().remove("textureFile");
    };
    let built_in = rerendered(&app, layer, without_file);
    let first = rerendered(&app, layer, |_| {});
    assert_ne!(first, built_in);
    assert_eq!(rerendered(&app, layer, |_| {}), first, "rendered again, the file gives the same pixels");
    // Editing the smart filter to a file that cannot be read is refused, as the command is.
    let steps = history(&app);
    let missing = dir.path().join("missing.psd").to_string_lossy().into_owned();
    let error = app.run("layer.smartFilter.setParams", json!({"layer": layer.0, "index": 0, "params": {"textureFile": missing}})).unwrap_err();
    assert!(error.contains("missing.psd"), "{error}");
    assert_eq!((history(&app), recorded(&app)["textureFile"].clone()), (steps, json!(stripes)));

    // Saved, the file gone: the built-in texture of the list stands in, and opening the document says so.
    let saved = dir.path().join("doc.pcraft");
    app.run("file.saveACopy", json!({"path": saved.to_string_lossy()})).unwrap();
    std::fs::remove_file(&stripes).unwrap();
    assert_eq!(rerendered(&app, layer, |_| {}), built_in, "a missing file falls back to the list's texture");
    let opened = app.session.execute("file.openAs", json!({"path": saved.to_string_lossy()})).unwrap();
    let warnings = opened["warnings"].to_string();
    assert!(warnings.contains("stripes.psd"), "the open names the missing texture: {opened}");
}

// ---- The window ----

type H = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// The gallery open on a checkerboard, drawn by a harness that answers its requests (`take`) each pass, with a
/// scripted file picker.
fn gallery() -> (H, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let (mut app, _) = app_with(crate::Services { files: Some(files.clone()), ..Default::default() }, checker);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, KEY, json!({})).unwrap();
    let mut h = egui_kittest::Harness::builder().with_context(ctx).with_size(egui::vec2(1500.0, 950.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.framework.dialogs.run(ui);
            take(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    (h, files)
}

fn pick_filter(h: &mut H, key: &str) {
    let ctx = h.ctx.clone();
    crate::control::dialogs::workspace_ui(h.state_mut(), &ctx, KEY, &json!({"filter": key})).unwrap();
    h.run_steps(3);
}

fn set_params(h: &mut H, params: Value) {
    let ctx = h.ctx.clone();
    crate::control::dialogs::workspace_ui(h.state_mut(), &ctx, KEY, &json!({"params": params})).unwrap();
    h.run_steps(3);
}

/// The selected effect's settings as the workspace holds them.
fn settings(h: &H) -> Value {
    describe(h.state()).unwrap()["effects"][0]["params"].clone()
}

/// What OK would run for the stack.
fn command(h: &H) -> Value {
    let g = h.state().gallery.as_ref().unwrap();
    let hosted = h.state().framework.dialogs.get_by_id::<Hosted>(g.id).unwrap();
    g.source.command_params(&hosted.workspace().session().effects)
}

/// Opens the Load Texture menu and runs its entry with the keyboard.
fn load_by_keyboard(h: &mut H) {
    h.get_by_role_and_label(Role::Button, "Load Texture").focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    h.get_by_role_and_label(Role::MenuItem, "Load Texture…").focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

fn answer(h: &mut H, files: &ScriptedFiles, picked: Picked) {
    files.answer(picked).unwrap();
    h.run_steps(4);
}

#[test]
fn load_texture_menu_sits_beside_the_texture_list_in_the_five_filters() {
    let (mut h, _) = gallery();
    for key in TEXTURED {
        pick_filter(&mut h, key);
        let list = h.get_by_role_and_label(Role::ComboBox, "Texture").rect();
        let button = h.get_by_role_and_label(Role::Button, "Load Texture").rect();
        assert!(button.min.x >= list.max.x - 1.0, "{key}: the button follows the list ({list:?}, {button:?})");
        assert!(button.center().y > list.min.y && button.center().y < list.max.y, "{key}: on the list's line ({list:?}, {button:?})");
    }
    for key in ["dryBrush", "neonGlow", "patchwork"] {
        pick_filter(&mut h, key);
        assert!(h.query_by_role_and_label(Role::Button, "Load Texture").is_none(), "{key} has no texture to load");
    }
}

#[test]
fn load_texture_opens_a_psd_picker_by_keyboard() {
    let (mut h, files) = gallery();
    pick_filter(&mut h, "texturizer");
    // Tab goes from the Texture list to the button.
    h.get_by_role_and_label(Role::ComboBox, "Texture").focus();
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::Button, "Load Texture").is_focused(), "Tab reaches the menu button");
    load_by_keyboard(&mut h);
    let requests = files.requests();
    let pick = requests.last().expect("the entry opens a file dialog");
    assert_eq!(pick.kind, PickKind::Open);
    assert_eq!(pick.title.as_deref(), Some("Load Texture"));
    let extensions: Vec<&str> = pick.filters.iter().flat_map(|f| f.extensions.iter().map(String::as_str)).collect();
    assert_eq!(extensions, ["psd"], "PSD files only");
}

#[test]
fn a_loaded_texture_shows_the_same_in_preview_and_result() {
    let dir = tempfile::tempdir().unwrap();
    let stripes = stripes(dir.path());
    let (mut h, files) = gallery();
    pick_filter(&mut h, "texturizer");
    set_params(&mut h, json!({"relief": 30}));
    load_by_keyboard(&mut h);
    answer(&mut h, &files, Picked::Paths(vec![stripes.clone().into()]));
    let params = command(&h);
    assert_eq!(params["effects"][0]["params"]["textureFile"], json!(stripes), "the picked file is the texture");
    let g = h.state().gallery.as_ref().unwrap();
    let source = g.source.clone();
    let layer = g.layer;
    let full = Rect::new(0, 0, SIDE, SIDE);
    let preview = preview_pixels(&source.src, source.canvas, &params, full, 1, &Interrupt::NONE).unwrap();
    let ctx = h.ctx.clone();
    crate::control::dialogs::workspace_ui(h.state_mut(), &ctx, KEY, &json!({"commit": true})).unwrap();
    h.run_steps(3);
    assert!(h.state().gallery.is_none());
    let result = pixels(h.state(), layer);
    let shown = preview.read_region(full);
    let worst = shown.iter().zip(&result).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst <= 1.0 / 255.0 + 1e-6, "the preview is the result (worst difference {worst})");
    assert_eq!(h.state().session.journal.last().unwrap().1["effects"][0]["params"]["textureFile"], json!(stripes));
}

#[test]
fn the_row_names_the_loaded_file_and_a_built_in_choice_drops_it() {
    let dir = tempfile::tempdir().unwrap();
    let stripes = stripes(dir.path());
    let (mut h, files) = gallery();
    pick_filter(&mut h, "conteCrayon");
    load_by_keyboard(&mut h);
    answer(&mut h, &files, Picked::Paths(vec![stripes.clone().into()]));
    assert!(h.query_by_label("stripes.psd").is_some(), "the window names the loaded file");
    // Picking another built-in texture goes back to it.
    set_params(&mut h, json!({"texture": "brick"}));
    assert_eq!(settings(&h)["texture"], json!("brick"));
    assert!(command(&h)["effects"][0]["params"].get("textureFile").is_none_or(|f| f == ""), "{}", command(&h));
    h.run_steps(2);
    assert!(h.query_by_label("stripes.psd").is_none(), "the name goes with the file");
    // A file automation sets goes the same way.
    set_params(&mut h, json!({"textureFile": stripes}));
    assert_eq!(command(&h)["effects"][0]["params"]["textureFile"], json!(stripes));
    set_params(&mut h, json!({"texture": "burlap"}));
    assert!(command(&h)["effects"][0]["params"].get("textureFile").is_none(), "{}", command(&h));
}

#[test]
fn cancelling_the_picker_changes_nothing() {
    let (mut h, files) = gallery();
    pick_filter(&mut h, "glass");
    let before = command(&h);
    load_by_keyboard(&mut h);
    assert_eq!(files.open(), 1, "the file dialog is up");
    answer(&mut h, &files, Picked::Cancelled);
    assert_eq!(command(&h), before);
    assert!(h.state().gallery.is_some(), "back in the gallery");
    assert!(!h.state().ui.status_error);
}

#[test]
fn a_bad_file_gives_a_message_and_keeps_the_texture() {
    let dir = tempfile::tempdir().unwrap();
    let stripes = stripes(dir.path());
    let not_psd = dir.path().join("picture.psd");
    std::fs::write(&not_psd, b"\x89PNG\r\n\x1a\n not a photoshop file").unwrap();
    let (mut h, files) = gallery();
    pick_filter(&mut h, "roughPastels");
    load_by_keyboard(&mut h);
    answer(&mut h, &files, Picked::Paths(vec![stripes.clone().into()]));
    let loaded = command(&h);
    for bad in [not_psd.clone(), dir.path().join("missing.psd"), dir.path().to_path_buf()] {
        h.state_mut().ui.status_error = false;
        load_by_keyboard(&mut h);
        answer(&mut h, &files, Picked::Paths(vec![bad.clone()]));
        assert!(h.state().ui.status_error, "{bad:?}: a message");
        let name = bad.file_name().unwrap().to_string_lossy().into_owned();
        assert!(h.state().ui.status.contains(&name), "{bad:?}: the message names the file: {}", h.state().ui.status);
        assert_eq!(command(&h), loaded, "{bad:?}: the texture used before stays");
    }
}
