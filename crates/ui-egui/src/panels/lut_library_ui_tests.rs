//! UI tests for the Color Lookup LUT browser: the whole app with a LUT library attached, a Color
//! Lookup layer selected, and an installed pack chosen through real pointer input.

use craft::cms::lutfile::{LutFile, write_cube};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent};
use photocraft_engine::lut_library::{LutLibrary, LutLibraryExt};
use serde_json::json;

use crate::PhotocraftApp;

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("photocraft-lutui-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Color Lookup editor (compact picker, then the library toggle and list) for the active
/// layer, drawn on its own every step, with `library` attached and the list open or closed. Each
/// step first ends a stale preview, as the app's frame does. A step that finds no active Color
/// Lookup layer (another layer was selected) draws nothing, like Properties would not.
fn harness(library: LutLibrary) -> H {
    harness_with(library, 640.0, true)
}

fn harness_with(library: LutLibrary, height: f32, open: bool) -> H {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    let layer = s.execute("layer.newAdjustmentLayer.colorLookup", json!({})).unwrap();
    s.execute("layer.setAdjustment", json!({"layer": layer["layer"], "lut": "none"})).unwrap();
    assert!(s.set_lut_library(Some(library)));
    let app = PhotocraftApp::new(s, crate::Services::default());
    app.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("lutlib-expanded"), open));
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(360.0, height)).with_max_steps(64).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let ctx = ui.ctx().clone();
            crate::lut_library_ui::end_stale_preview(app, &ctx);
            let Some(st) = app.session.active() else { return };
            let Some(id) = st.active_layer else { return };
            let Some(LayerContent::Adjustment(adj @ Adjustment::ColorLookup { .. })) = st.doc.layer(id).map(|l| l.content.clone()) else { return };
            crate::adjust_ui::color_lookup_editor(app, ui, id, &adj);
            crate::lut_library_ui::finish(ui, id);
        },
        app,
    );
    h.run_steps(8);
    h
}

fn lut_size(h: &H) -> u32 {
    lut_size_of(h, h.state().session.active().unwrap().active_layer.unwrap())
}

fn lut_size_of(h: &H, layer: photocraft_doc::LayerId) -> u32 {
    let st = h.state().session.active().unwrap();
    match &st.doc.layer(layer).unwrap().content {
        LayerContent::Adjustment(Adjustment::ColorLookup { size, .. }) => *size,
        other => panic!("{other:?}"),
    }
}

#[test]
fn installing_needs_a_library() {
    let h = harness(LutLibrary::new(temp("empty")));
    assert!(h.query_by_label("Install Pack…").is_some());
}

fn pack_source(name: &str) -> std::path::PathBuf {
    let src = temp(name);
    std::fs::write(src.join("Small.cube"), write_cube(&LutFile::identity(3).unwrap())).unwrap();
    std::fs::write(src.join("Medium.cube"), write_cube(&LutFile::identity(5).unwrap())).unwrap();
    std::fs::create_dir_all(src.join("Film")).unwrap();
    std::fs::write(src.join("Film").join("Large.cube"), write_cube(&LutFile::identity(7).unwrap())).unwrap();
    src
}

#[test]
fn installed_luts_sit_in_the_list_by_pack_and_folder_with_plain_names() {
    let library = LutLibrary::new(temp("pick-lib"));
    library.install(&pack_source("pick-src"), Some("Packs"), true, &mut |_, _| true).unwrap();
    let mut h = harness(library);
    assert_ne!(lut_size(&h), 7);
    // Sections start closed: only the pack header shows.
    assert!(h.query_by_label("Small").is_none());
    h.get_by_label_contains("Packs (3)").click_accesskit();
    h.run_steps(4);
    // File names only, no pack name beside them.
    assert!(h.query_by_label("Small").is_some());
    assert!(h.query_by_label_contains("(Packs)").is_none());
    h.get_by_label("Film").click_accesskit();
    h.run_steps(4);
    h.get_by_label("Large").click_accesskit();
    h.run_steps(4);
    assert_eq!(lut_size(&h), 7, "the chosen LUT's table is in the layer");
}

#[test]
fn up_and_down_step_through_the_luts() {
    let library = LutLibrary::new(temp("keys-lib"));
    library.install(&pack_source("keys-src"), Some("Packs"), true, &mut |_, _| true).unwrap();
    let mut h = harness(library);
    h.get_by_label_contains("Packs (3)").click_accesskit();
    h.run_steps(4);
    h.get_by_label("Medium").click_accesskit();
    h.run_steps(4);
    assert_eq!(lut_size(&h), 5);
    // Arrows move a cursor and only preview; Enter applies it.
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(4);
    assert_eq!(lut_size(&h), 5, "Down previews without changing the layer");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(lut_size(&h), 3, "Enter applies the LUT Down moved to (Small)");
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(lut_size(&h), 5, "Up and Enter go back");
}

#[test]
fn the_list_grows_with_the_room_it_is_given() {
    let visible_looks = |height: f32| {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        let layer = s.execute("layer.newAdjustmentLayer.colorLookup", json!({"lut": "none"})).unwrap()["layer"].as_u64().unwrap();
        assert!(s.set_lut_library(Some(LutLibrary::new(temp("height-lib")))));
        let app = PhotocraftApp::new(s, crate::Services::default());
        let looks = photocraft_engine::adjust_cmds::LOOKS;
        let mut h = Harness::builder().with_size(vec2(360.0, height)).build_ui_state(
            move |ui, app: &mut Box<PhotocraftApp>| {
                let _ = super::browser(app, ui, photocraft_doc::LayerId(layer), &super::Current { look: "none", name: "" }, &looks);
            },
            app,
        );
        h.run_steps(4);
        looks.iter().filter(|(_, label)| h.query_by_label(label).is_some()).count()
    };
    let (short, tall) = (visible_looks(260.0), visible_looks(520.0));
    assert!(short < tall, "more room shows more rows ({short} vs {tall})");
}

#[test]
fn a_picked_lut_shows_up_under_recent_and_a_starred_one_under_favorites() {
    let library = LutLibrary::new(temp("recent-lib"));
    library.install(&pack_source("recent-src"), Some("Packs"), true, &mut |_, _| true).unwrap();
    let mut h = harness(library);
    assert!(h.query_by_label_contains("Recent").is_none());
    h.get_by_label_contains("Packs (3)").click_accesskit();
    h.run_steps(4);
    h.get_by_label("Small").click_accesskit();
    h.run_steps(4);
    assert!(h.query_by_label("Recent (1)").is_some(), "the LUT just applied is listed under Recent");
    h.state_mut().run("lut.favorite", json!({"id": "Packs/Medium.cube"})).unwrap();
    h.run_steps(4);
    assert!(h.query_by_label("Favorites (1)").is_some());
}

/// benandez (photocraft#1171): reading the packs walks the library on the UI thread, so a star or an
/// applied LUT keeps the listing that is there.
#[test]
fn starring_or_applying_a_lut_does_not_read_the_library_again() {
    let library = LutLibrary::new(temp("reread-lib"));
    library.install(&pack_source("reread-src"), Some("Packs"), false, &mut |_, _| true).unwrap();
    let mut h = harness(library);
    let packs = |h: &H| h.ctx.data(|d| d.get_temp::<super::rows::Listing>(egui::Id::unique("lutlib-listing"))).unwrap().packs;
    let before = packs(&h);
    h.get_by_label_contains("Packs (3)").click_accesskit();
    h.run_steps(4);
    h.get_by_label("Small").click_accesskit();
    h.run_steps(4);
    h.state_mut().run("lut.favorite", json!({"id": "Packs/Medium.cube"})).unwrap();
    h.run_steps(4);
    assert!(h.query_by_label("Recent (1)").is_some() && h.query_by_label("Favorites (1)").is_some());
    assert!(std::sync::Arc::ptr_eq(&before, &packs(&h)), "the packs were read again");

    h.state_mut().run("lut.rescan", json!({})).unwrap();
    h.run_steps(4);
    assert!(!std::sync::Arc::ptr_eq(&before, &packs(&h)), "a rescan reads them again");
}

fn drop_on(h: &mut H, path: &std::path::Path) {
    let ctx = h.ctx.clone();
    let mut f = craft::ui::runtime::drag::OsFile::default();
    f.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    f.path = Some(path.to_path_buf());
    h.state_mut().open_dropped(&ctx, vec![f], crate::file_open::DropTo::Window);
}

fn pack_names(h: &H) -> Vec<String> {
    h.state().session.lut_library().and_then(|l| l.list().ok()).unwrap_or_default().into_iter().map(|p| p.name).collect()
}

#[test]
fn a_folder_dropped_on_the_lut_list_installs_as_a_pack() {
    let mut h = harness(LutLibrary::new(temp("drop-lib")));
    let dir = pack_source("drop-src");
    let ctx = h.ctx.clone();
    assert!(crate::lut_library_ui::is_pack_drop(h.state(), &ctx, &dir));
    assert!(!crate::lut_library_ui::is_pack_drop(h.state(), &ctx, &dir.join("Small.cube")));
    drop_on(&mut h, &dir);
    let names = pack_names(&h);
    assert!(names.len() == 1 && names[0].ends_with("drop-src"), "the list was showing, so the folder installed: {names:?}");
}

#[test]
fn a_folder_dropped_when_the_lut_list_is_not_showing_is_not_installed() {
    // A document with no Color Lookup layer: the list is never drawn.
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert!(s.set_lut_library(Some(LutLibrary::new(temp("nodrop-lib")))));
    let app = PhotocraftApp::new(s, crate::Services::default());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(8);
    let dir = pack_source("nodrop-src");
    let ctx = h.ctx.clone();
    assert!(!crate::lut_library_ui::is_pack_drop(h.state(), &ctx, &dir));
    drop_on(&mut h, &dir);
    assert!(pack_names(&h).is_empty(), "nothing was installed");
    // It went down the old route instead: a folder is not an image, so opening it fails.
    assert!(h.state().ui.status_error, "{}", h.state().ui.status);
}

#[test]
fn the_lut_list_stops_taking_drops_two_frames_after_it_was_last_drawn() {
    let h = harness(LutLibrary::new(temp("stale-lib")));
    let dir = pack_source("stale-src");
    let ctx = egui::Context::default();
    assert!(!crate::lut_library_ui::is_pack_drop(h.state(), &ctx, &dir), "never drawn");
    super::install::mark_shown(&ctx);
    assert!(crate::lut_library_ui::is_pack_drop(h.state(), &ctx, &dir));
    let pass = || ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
    pass();
    assert!(crate::lut_library_ui::is_pack_drop(h.state(), &ctx, &dir), "one frame later still counts");
    pass();
    assert!(!crate::lut_library_ui::is_pack_drop(h.state(), &ctx, &dir));
}

#[test]
fn a_lut_added_by_hand_shows_up_without_a_restart() {
    let root = temp("hand-lib");
    let library = LutLibrary::new(&root);
    library.install(&pack_source("hand-src"), Some("Packs"), true, &mut |_, _| true).unwrap();
    let mut h = harness(library);
    assert!(h.query_by_label("Packs (3)").is_some());
    std::fs::write(root.join("Packs").join("Extra.cube"), write_cube(&LutFile::identity(4).unwrap())).unwrap();
    // The check runs on a worker every two seconds of UI time; give it a few real moments too.
    for _ in 0..200 {
        h.run_steps(2);
        if h.query_by_label("Packs (4)").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.query_by_label("Packs (4)").is_some(), "the new file is listed");
}

fn history_len(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// FredApps (photocraft#1171): the compact 3D LUT File picker stays the default control; the
/// library list opens only when asked for.
#[test]
fn the_compact_picker_is_the_default_and_the_library_opens_on_request() {
    let mut h = harness_with(LutLibrary::new(temp("default-lib")), 900.0, false);
    assert!(h.query_by_label_contains("Browse LUT Library").is_some(), "the toggle is offered");
    assert!(h.query_by_label("Install Pack…").is_none(), "the library list starts closed");
    h.get_by_label_contains("Browse LUT Library").click_accesskit();
    h.run_steps(4);
    assert!(h.query_by_label("Install Pack…").is_some(), "the toggle opens the list");
}

/// Browsing only previews; leaving the layer, or closing the list, puts the committed LUT back.
#[test]
fn closing_the_library_or_leaving_the_layer_restores_the_committed_lut() {
    let library = LutLibrary::new(temp("restore-lib"));
    library.install(&pack_source("restore-src"), Some("Packs"), true, &mut |_, _| true).unwrap();
    let mut h = harness(library);
    h.get_by_label_contains("Packs (3)").click_accesskit();
    h.run_steps(4);
    let preview_after_choosing = |h: &mut H, steps: usize| {
        // Once applied, Medium is listed under Recent as well as in its pack: take the pack's row.
        h.query_all_by_label("Medium").last().expect("Medium in its pack").click_accesskit();
        h.run_steps(4);
        assert_eq!(lut_size(h), 5);
        let steps = steps.max(history_len(h));
        h.key_press(egui::Key::ArrowDown);
        h.run_steps(4);
        assert!(h.state().live_adjust.is_some(), "Down previews the next LUT");
        assert_eq!(history_len(h), steps, "a preview adds no history step");
        steps
    };
    let steps = preview_after_choosing(&mut h, 0);
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    let background = h.state().session.active().unwrap().doc.layers[0].id.0;
    h.state_mut().run("layer.select", json!({"layer": background})).unwrap();
    h.run_steps(4);
    assert!(h.state().live_adjust.is_none(), "leaving the layer ends the preview");
    assert_eq!(lut_size_of(&h, layer), 5, "the layer keeps its committed LUT");

    h.state_mut().run("layer.select", json!({"layer": layer.0})).unwrap();
    h.run_steps(4);
    let steps = preview_after_choosing(&mut h, steps);
    h.get_by_label_contains("Browse LUT Library").click_accesskit();
    h.run_steps(4);
    assert!(h.state().live_adjust.is_none(), "closing the list ends the preview");
    assert_eq!((lut_size(&h), history_len(&h)), (5, steps), "the committed LUT is back, nothing applied");
}

fn selected(h: &H, label: &str) -> bool {
    h.query_all_by_label(label).any(|row| row.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True))
}

/// FredApps (photocraft#1171): a pick counts as applied only once the layer took it. Color Lookup
/// refuses a LUT with an input range of its own, which a pack may hold.
#[test]
fn a_refused_lut_is_neither_marked_applied_nor_added_to_recent() {
    let src = pack_source("refused-src");
    let wide = write_cube(&LutFile::identity(4).unwrap()).replacen("LUT_3D_SIZE 4", "LUT_3D_SIZE 4\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2", 1);
    std::fs::write(src.join("Wide.cube"), wide).unwrap();
    let library = LutLibrary::new(temp("refused-lib"));
    library.install(&src, Some("Packs"), false, &mut |_, _| true).unwrap();
    // Tall enough for every row: only the rows in view are drawn.
    let mut h = harness_with(library, 900.0, true);
    h.get_by_label_contains("Packs (4)").click_accesskit();
    h.run_steps(4);
    let recent = |h: &H| h.state().session.lut_library().unwrap().recent().to_vec();

    h.get_by_label("Wide").click_accesskit();
    h.run_steps(4);
    assert!(h.state().ui.status_error, "the refusal is reported: {}", h.state().ui.status);
    assert!(recent(&h).is_empty() && !selected(&h, "Wide"));

    // With another LUT applied, that one stays the layer's, the marked and the recent one.
    h.get_by_label("Small").click_accesskit();
    h.run_steps(4);
    assert!(selected(&h, "Small"));
    let steps = history_len(&h);
    h.get_by_label("Wide").click_accesskit();
    h.run_steps(4);
    assert!(h.state().ui.status_error);
    assert_eq!((lut_size(&h), history_len(&h)), (3, steps), "the layer is unchanged");
    assert!(selected(&h, "Small") && !selected(&h, "Wide"));
    assert_eq!(recent(&h), ["Packs/Small.cube"]);
}

/// Press and release the primary button at `pos`.
fn click_at(h: &mut H, pos: egui::Pos2) {
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
}

#[test]
fn remove_pack_asks_again_after_another_click_or_after_the_list_was_closed() {
    let library = LutLibrary::new(temp("confirm-lib"));
    library.install(&pack_source("confirm-src"), Some("Packs"), false, &mut |_, _| true).unwrap();
    let mut h = harness(library);
    let on_remove = |h: &H| h.get_by_label("Packs (3)").rect().right_center() - vec2(20.0, 0.0);

    // Asked, then a click elsewhere: the next click on Remove Pack only asks again.
    let at = on_remove(&h);
    click_at(&mut h, at);
    let elsewhere = h.get_by_label("None").rect().center();
    click_at(&mut h, elsewhere);
    let at = on_remove(&h);
    click_at(&mut h, at);
    assert_eq!(pack_names(&h), ["Packs"]);

    // That question is open now. It ends with the list, however the list was closed.
    let open = |h: &H, open: bool| h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("lutlib-expanded"), open));
    open(&h, false);
    h.run_steps(4);
    open(&h, true);
    h.run_steps(4);
    let at = on_remove(&h);
    click_at(&mut h, at);
    assert_eq!(pack_names(&h), ["Packs"]);

    // The second click in a row deletes.
    let at = on_remove(&h);
    click_at(&mut h, at);
    assert!(pack_names(&h).is_empty());
}

/// An 8-bit CMYK document keeps its pixels whatever 3D LUT a layer holds (#25617), so the library greys
/// with the 3DLUT File row there, even when it was left open.
#[test]
fn the_library_is_greyed_where_a_lut_changes_nothing() {
    let mut h = harness(LutLibrary::new(temp("cmyk-lib")));
    assert!(h.query_by_label("Install Pack…").is_some());
    h.state_mut().run("file.new", json!({"width": 32, "height": 32, "mode": "cmyk"})).unwrap();
    h.state_mut().run("layer.newAdjustmentLayer.colorLookup", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.get_by_label_contains("Browse LUT Library").accesskit_node().is_disabled());
    assert!(h.query_by_label("Install Pack…").is_none());
}
