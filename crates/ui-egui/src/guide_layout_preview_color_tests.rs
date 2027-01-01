//! New Guide Layout's preview leaves the colour of existing guides alone, also those without a stored colour (a PSD
//! opened without any), while the layout's own guides follow the dialog's colour.

use egui_kittest::Harness;
use photocraft_doc::{GuideColor, Guides};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::guide_layout_ui::{canvas_key, open, preview};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Guides preference's colour in these tests, not the default, so a colour fixed in the preview would show.
const GUIDES: [u8; 3] = [255, 0, 255];
/// The Artboard preference's colour in these tests.
const BOARD: [u8; 3] = [0, 255, 128];

fn harness() -> H {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width":1200,"height":800})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.session.prefs.edit(|prefs| {
        prefs.guides_grid_and_slices.guide_color = "#ff00ff".into();
        prefs.guides_grid_and_slices.artboard_guide_color = "#00ff80".into();
    });
    Harness::<'static, Box<PhotocraftApp>>::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app)
}

fn set(h: &mut H, id: craft::ui::dialog::DialogId, field: &str, value: serde_json::Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
    h.run_steps(2);
}

/// The colour the canvas draws a guide of the preview in. Every guide of the preview carries its own: the canvas
/// would otherwise draw one without in the dialog's colour.
fn drawn(guides: &Guides, vertical: bool, position: f64) -> [u8; 3] {
    guides.color(vertical, position).unwrap_or_else(|| panic!("the preview guide at {position} has no colour of its own"))
}

#[test]
fn preview_keeps_the_colour_of_existing_guides_and_colours_the_layout() {
    let mut h = harness();
    // Two guides as a PSD without colours has them, and one with a colour of its own.
    std::sync::Arc::make_mut(h.state_mut().session.active_mut().unwrap().doc_mut()).guides = Guides {
        horizontal: vec![100.0],
        vertical: vec![700.0, 710.0],
        colors: vec![GuideColor { vertical: true, position: 710.0, rgb: [10, 20, 30], nth: 0 }],
    };
    let id = open(h.state_mut()).unwrap();
    h.run_steps(2);
    let red = [255u8, 0, 0];
    for chosen in [json!({"r":0.0,"g":1.0,"b":0.0,"a":1.0}), json!({"r":1.0,"g":0.0,"b":0.0,"a":1.0})] {
        set(&mut h, id, "color", chosen);
    }
    let doc = &h.state().session.active().unwrap().doc;
    let (shown, _) = preview(h.state(), doc).unwrap();
    assert_eq!(drawn(&shown, false, 100.0), GUIDES, "a guide without a colour keeps the preference colour");
    assert_eq!(drawn(&shown, true, 700.0), GUIDES);
    assert_eq!(drawn(&shown, true, 710.0), [10, 20, 30], "a stored colour stays");
    let mut layout = 0;
    for (vertical, positions) in [(true, &shown.vertical), (false, &shown.horizontal)] {
        for &p in positions {
            if [(false, 100.0), (true, 700.0), (true, 710.0)].contains(&(vertical, p)) {
                continue;
            }
            layout += 1;
            assert_eq!(drawn(&shown, vertical, p), red, "the layout's guide at {p} follows the dialog colour");
        }
    }
    assert!(layout > 0, "the layout adds guides");
    // The canvas redraws when the colour changes.
    let before = canvas_key(h.state());
    set(&mut h, id, "color", json!({"r":0.0,"g":0.0,"b":1.0,"a":1.0}));
    assert_ne!(canvas_key(h.state()), before);
}

#[test]
fn preview_keeps_the_artboard_colour_of_existing_guides_on_a_board() {
    let mut h = harness();
    let made = h.state_mut().run("layer.new.artboard", json!({"rect": [0, 0, 600, 800]})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": made["layer"].as_u64().unwrap()})).unwrap();
    std::sync::Arc::make_mut(h.state_mut().session.active_mut().unwrap().doc_mut()).guides =
        Guides { horizontal: vec![], vertical: vec![300.0, 900.0], colors: vec![] };
    let id = open(h.state_mut()).unwrap();
    h.run_steps(2);
    set(&mut h, id, "color", json!({"r":1.0,"g":0.0,"b":0.0,"a":1.0}));
    let doc = &h.state().session.active().unwrap().doc;
    let (shown, _) = preview(h.state(), doc).unwrap();
    assert_eq!(drawn(&shown, true, 300.0), BOARD, "a guide on the active board keeps the Artboard colour");
    assert_eq!(drawn(&shown, true, 900.0), GUIDES, "a guide on no board keeps the Guides colour");
}
