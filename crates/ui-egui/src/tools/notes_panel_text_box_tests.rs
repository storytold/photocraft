//! #31276 The note text takes the space above the footer.
use crate::PhotocraftApp;
use egui_kittest::kittest::Queryable;
use serde_json::json;

fn bounds(w: f32, h: f32) -> f32 {
    bounds_with_author(w, h, "")
}

fn bounds_with_author(w: f32, h: f32, author: &str) -> f32 {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("notes.add", json!({"x": 10, "y": 10, "author": author, "text":"a long note\n".repeat(250)})).unwrap();
    super::select_note(&mut app, Some(0));
    let height = h;
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(w, h)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                super::notes_panel::body(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(5);
    let field = h.get_by_label("Notes").rect();
    let button = h.get_by_label("Delete note").rect();
    assert!(field.width() >= w - 16.0, "{field:?}");
    assert!(field.bottom() <= button.top(), "{field:?}, {button:?}");
    assert!((0.0..=16.0).contains(&(height - button.bottom())), "{button:?}, {height}");
    field.height()
}

#[test]
fn the_field_grows_and_a_long_note_keeps_the_footer_in_view() {
    let short = bounds(290.0, 240.0);
    let tall = bounds(290.0, 440.0);
    assert!(tall - short > 190.0);
    bounds(460.0, 330.0);
}

#[test]
fn a_wrapping_author_leaves_the_editor_and_navigation_reachable() {
    let author = "A very long author name that wraps ".repeat(60);
    for (w, h) in [(290.0, 240.0), (290.0, 160.0), (200.0, 200.0)] {
        let field = bounds_with_author(w, h, &author);
        assert!(field > 0.0, "{w}x{h}: the editor keeps a height");
    }
}
