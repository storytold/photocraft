//! #28380: with several paths selected in the Paths panel, the image task bar's Free Transform icon opens one box
//! around all of them and Done changes them together in one `Transform Path` step. Paths are selected with clicks in
//! the real panel, beside the real canvas.

use craft::behavior::kurbo::Rect;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::vector::Path;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// 800 x 600 with a pixel layer active, the saved path "Tri" (150,350 / 350,350 / 250,550) and the work path
/// 450,100-700,300: the document the reference was measured on.
fn harness() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let closed = |knots: serde_json::Value| json!({"subpaths": [{"closed": true, "knots": knots}]});
    app.run("path.set", json!({"name": "Tri", "path": closed(json!([[150, 350], [350, 350], [250, 550]]))})).unwrap();
    app.run("path.set", json!({"name": "work", "path": closed(json!([[450, 100], [700, 100], [700, 300], [450, 300]]))})).unwrap();
    app.ui.selected_path = None;
    app.sync_views();
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1400.0, 900.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::Panel::left("paths").exact_size(300.0).show(ui, |ui| crate::vector_ui::paths_panel(app, ui));
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(6);
    h
}

fn click(h: &mut AppHarness, label: &str, modifiers: Modifiers) {
    let node = h.query_all_by_label(label).next().unwrap_or_else(|| panic!("{label} shows"));
    if modifiers == Modifiers::NONE {
        node.click()
    } else {
        node.click_modifiers(modifiers)
    }
    h.run_steps(4);
}

fn anchors(path: &Path) -> Vec<[i64; 2]> {
    path.subpaths.iter().flat_map(|s| &s.knots).map(|k| [k.anchor.x.round() as i64, k.anchor.y.round() as i64]).collect()
}

/// The anchors of "Tri" and of the work path.
fn both(h: &AppHarness) -> [Vec<[i64; 2]>; 2] {
    let doc = &h.state().session.active().unwrap().doc;
    [anchors(&doc.paths[0].path), anchors(doc.work_path.as_ref().unwrap())]
}

fn steps(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn flip(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.flipHorizontal", json!({})).unwrap();
    h.run_steps(2);
}

#[test]
fn flipping_two_selected_paths_mirrors_both_about_their_common_centre_in_one_step() {
    for add in [Modifiers::SHIFT, Modifiers::COMMAND] {
        let mut h = harness();
        click(&mut h, "Tri", Modifiers::NONE);
        click(&mut h, "Work Path", add);
        let (before, n) = (both(&h), steps(&h));
        click(&mut h, "Free Transform", Modifiers::NONE);
        let frame = h.state().ui.transform.as_ref().map(|t| t.session.rect());
        assert_eq!(frame, Some(Rect::new(150.0, 100.0, 700.0, 550.0)), "one box around both paths");
        flip(&mut h);
        crate::transform_tool::commit(h.state_mut());
        assert!(h.state().ui.transform.is_none(), "the box closed: {}", h.state().ui.status);
        assert_eq!(
            both(&h),
            [vec![[700, 350], [500, 350], [600, 550]], vec![[400, 100], [150, 100], [150, 300], [400, 300]]],
            "measured in the reference: both mirrored about x = 425"
        );
        assert_eq!(steps(&h), n + 1, "one step for the two paths");
        assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Transform Path"));
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(both(&h), before, "one undo restores both");
    }
}

#[test]
fn escape_leaves_both_paths_and_the_history_alone() {
    let mut h = harness();
    click(&mut h, "Work Path", Modifiers::NONE);
    click(&mut h, "Tri", Modifiers::SHIFT);
    let (before, n) = (both(&h), steps(&h));
    click(&mut h, "Free Transform", Modifiers::NONE);
    flip(&mut h);
    // The click in the Paths panel left the key focus there; the box takes it.
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "one press closes the box");
    assert_eq!(both(&h), before);
    assert_eq!(steps(&h), n, "no step was added");
    let (params, _) = crate::vector_ui::task_bar_free_transform_path(h.state()).expect("a path to transform");
    let names: Vec<&str> = params["paths"].as_array().expect("a list of paths").iter().filter_map(|name| name.as_str()).collect();
    assert!(names.len() == 2 && names.contains(&"Tri") && names.contains(&"work"), "both paths stay selected: {names:?}");
}

/// Back to one selected path, the icon frames that path alone, as on main (#28377).
#[test]
fn the_box_is_on_one_path_again_after_a_plain_click() {
    let mut h = harness();
    click(&mut h, "Tri", Modifiers::NONE);
    click(&mut h, "Work Path", Modifiers::SHIFT);
    click(&mut h, "Tri", Modifiers::NONE);
    click(&mut h, "Free Transform", Modifiers::NONE);
    let frame = h.state().ui.transform.as_ref().map(|t| t.session.rect());
    assert_eq!(frame, Some(Rect::new(150.0, 350.0, 350.0, 550.0)), "the box is around Tri alone");
}
