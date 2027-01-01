//! #19548: the text colour well of a mixed target. With characters of different colours in the target — the whole
//! type layer while not editing, or the edit selection while editing — the colour request that reaches the picker
//! opens Color Picker (Text Color) at white. One colour in the target keeps today's picker start. OK applies the
//! chosen colour to every targeted character in one history step; Cancel changes nothing.
//!
//! #21480: the well of such a target paints a black "?" on white on the options bar, the Character panel and the
//! task bar, and still reads "Mixed"; one colour in the target keeps its colour well.

use crate::app::framework::BuildApp;
use craft::color_ui::ui::{ColorPickerDialog, PickedColor};
use craft::theme::Srgba;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use super::{PhotocraftApp, options_bar, text_layer};

/// The options bar over `app`: the production bar, so the well's request takes the production routing.
fn bar_harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    // Wait for the font scan: while it runs the bar repaints every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1100.0, 600.0)).with_max_steps(64).build_app(
        |ui, app: &mut PhotocraftApp| {
            ui.horizontal(|ui| options_bar(app, ui));
        },
        app,
    );
    h.run_steps(4);
    h
}

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
    app.run("file.new", json!({"width": 640, "height": 320, "background": "transparent"})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = crate::state::Tool::Type;
    app
}

/// A type layer "Hello" in `color`.
fn create(app: &mut PhotocraftApp, color: &str) -> LayerId {
    let layer =
        app.run("type.create", json!({"text": "Hello", "font": "Inter", "size": 24, "x": 40.0, "y": 60.0, "color": color})).unwrap()["layer"].as_u64().unwrap();
    LayerId(layer)
}

/// Recolours characters `a..b` of layer `id`.
fn recolour(app: &mut PhotocraftApp, id: LayerId, a: usize, b: usize, color: &str) {
    app.run("type.setStyle", json!({"layer": id.0, "range": [a, b], "color": color})).unwrap();
}

fn select(app: &mut PhotocraftApp, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        app.run("layer.select", json!({"layer": id.0, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
}

/// The colour of each character run of layer `id`, as 8-bit RGBA.
fn run_colors(app: &PhotocraftApp, id: LayerId) -> Vec<[u8; 4]> {
    let t = text_layer(&app.session.active().unwrap().doc, id).expect("a type layer");
    t.char_runs().iter().map(|r| r.style.color.to_rgba8()).collect()
}

fn history_len(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

/// The open colour picker's dialog id.
fn picker(h: &Harness<'static, Box<PhotocraftApp>>) -> craft::ui::dialog::DialogId {
    h.state().framework.dialogs.stack().top().expect("the colour picker is open")
}

/// Clicks the well, which opens Color Picker (Text Color).
fn click_well(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.get_by_label("Text color").click();
    h.run();
    assert!(h.state().framework.dialogs.stack().top().is_some(), "the colour picker opened");
}

/// The colour the open picker starts at, as hex.
fn opening(h: &Harness<'static, Box<PhotocraftApp>>) -> String {
    let id = picker(h);
    let picked = h.state().framework.dialogs.get_by_id::<ColorPickerDialog>(id).and_then(|d| d.opening()).expect("the picker knows its opening colour");
    crate::color_picker_ui::hex(picked.color.to_rgb_array())
}

/// Picks `color` in the open picker.
fn pick(h: &mut Harness<'static, Box<PhotocraftApp>>, color: &str) {
    let id = picker(h);
    let srgba = Srgba::from_hex(color).expect("a hex colour");
    h.state_mut().framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id).expect("the picker is open").set_color(PickedColor::rgb(srgba));
}

#[test]
fn mixed_colors_in_the_layer_start_the_picker_at_white() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#ffffff", "a mixed layer opens the picker at white, not at the foreground");
}

#[test]
fn one_color_in_the_layer_keeps_the_picker_start() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    select(&mut app, &[id]);
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#00ff00", "one colour in the target keeps its picker start");
}

/// An extension of the measured case, not a kept neighbour: two single-colour layers are mixed across the target, so
/// the well has no colour and the picker starts at white. Before this change that pair opened the picker at the
/// black foreground.
#[test]
fn mixed_colors_across_selected_layers_start_the_picker_at_white() {
    let mut app = new_app();
    let a = create(&mut app, "#00ff00");
    let b = create(&mut app, "#0000ff");
    select(&mut app, &[a, b]);
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#ffffff", "the colours differ across the selected type layers");
}

#[test]
fn mixed_colors_in_an_edit_selection_start_the_picker_at_white() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 4,
        anchor: 1,
        session: "mixed-edit".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#ffffff", "the selection covers both colours");
}

#[test]
fn one_color_in_an_edit_selection_keeps_the_picker_start() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 5,
        anchor: 2,
        session: "single-edit".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#0000ff", "the selection is one colour, so its picker start stays");
}

#[test]
fn mixed_well_ok_recolours_every_targeted_character_in_one_step() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    let mut h = bar_harness(app);
    let steps = history_len(&h);
    click_well(&mut h);
    pick(&mut h, "#ff0000");
    let dialog = picker(&h);
    crate::dialogs::testing::confirm(h.state_mut(), dialog).expect("OK is enabled");
    assert_eq!(run_colors(h.state(), id), vec![[0xff, 0x00, 0x00, 0xff]], "every character of the layer takes the picked colour");
    assert_eq!(history_len(&h), steps + 1, "one history step for the whole answer");
}

#[test]
fn mixed_well_cancel_changes_nothing() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    let before = run_colors(app.as_ref(), id);
    let mut h = bar_harness(app);
    let steps = history_len(&h);
    click_well(&mut h);
    pick(&mut h, "#ff0000");
    let dialog = picker(&h);
    crate::dialogs::testing::cancel(h.state_mut(), dialog).expect("Cancel is enabled");
    assert!(h.state().framework.dialogs.stack().top().is_none(), "the picker closed");
    assert_eq!(run_colors(h.state(), id), before, "Cancel recoloured nothing");
    assert_eq!(history_len(&h), steps, "Cancel wrote no history step");
}

/// The Character panel (Window ▸ Character) over `app`: the production panel, so its colour well takes the same
/// routing as the options bar.
fn panel_harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(760.0, 900.0)).with_max_steps(64).build_app(
        |ui, app: &mut PhotocraftApp| {
            ui.set_width(340.0);
            super::character_panel(app, ui, false);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The Type tool's contextual task bar, drawn by the real canvas pass under the app's own context.
fn task_bar_harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().allow_missing_glyphs().with_context(app.ctx().clone()).with_size(vec2(1200.0, 800.0)).with_max_steps(64).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    h
}

/// An open text-edit session on layer `id` with the caret at `caret` and the selection end at `anchor`, as the
/// editor holds it; the contextual task bar shows while such a session is live.
fn session(app: &mut PhotocraftApp, id: LayerId, caret: usize, anchor: usize) {
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret,
        anchor,
        session: "mixed-task-bar".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    app.ui.panels.context_task_bar = true;
    app.sync_views();
}

/// Clicks a colour well labelled `label`.
fn click(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str) {
    h.get_by_label(label).click();
    h.run();
    assert!(h.state().framework.dialogs.stack().top().is_some(), "the colour picker opened for {label}");
}

#[test]
fn mixed_colors_in_the_character_panel_well_start_the_picker_at_white() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    let mut h = panel_harness(app);
    click(&mut h, "Text color");
    assert_eq!(opening(&h), "#ffffff", "the Character panel's mixed well opens the picker at white");
}

#[test]
fn one_color_in_the_character_panel_well_keeps_the_picker_start() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    select(&mut app, &[id]);
    let mut h = panel_harness(app);
    click(&mut h, "Text color");
    assert_eq!(opening(&h), "#00ff00", "the Character panel's single colour well keeps its picker start");
}

#[test]
fn mixed_colors_in_the_task_bar_swatch_start_the_picker_at_white() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    session(&mut app, id, 4, 1);
    let mut h = task_bar_harness(app);
    click(&mut h, "Set text color");
    assert_eq!(opening(&h), "#ffffff", "the task bar's swatch opens the picker at white, not at the first run's colour");
}

#[test]
fn one_color_in_the_task_bar_swatch_keeps_the_picker_start() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    session(&mut app, id, 0, 0);
    let mut h = task_bar_harness(app);
    click(&mut h, "Set text color");
    assert_eq!(opening(&h), "#00ff00", "one colour in the target keeps its picker start on the task bar");
}

/// The swatch follows the same rule as the picker and the options bar well: a target whose characters differ reads
/// `Mixed`, not the run at the selection start.
#[test]
fn mixed_colors_in_the_task_bar_swatch_read_mixed() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    session(&mut app, id, 4, 1);
    let h = task_bar_harness(app);
    assert_eq!(
        h.get_by_label("Set text color").accesskit_node().value().as_deref(),
        Some("Mixed"),
        "the task bar swatch reports Mixed for a selection covering both colours"
    );
}

#[test]
fn one_color_in_the_task_bar_swatch_shows_that_color() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    session(&mut app, id, 0, 0);
    let h = task_bar_harness(app);
    assert_eq!(
        h.get_by_label("Set text color").accesskit_node().value().as_deref(),
        Some("#00ff00"),
        "one colour in the target is the swatch's accessible value"
    );
}

/// The options bar and Character panel wells name the mixed state too (the black "?" on white is drawn by the
/// shared well from the same mark), and a single colour reads as that colour.
#[test]
fn mixed_colors_read_mixed_in_the_options_bar_and_panel_wells() {
    for panel in [false, true] {
        let mut app = new_app();
        let id = create(&mut app, "#00ff00");
        recolour(&mut app, id, 2, 5, "#0000ff");
        select(&mut app, &[id]);
        let h = if panel { panel_harness(app) } else { bar_harness(app) };
        assert_eq!(h.get_by_label("Text color").accesskit_node().value().as_deref(), Some("Mixed"), "the well reports Mixed (panel: {panel})");
    }
}

/// A target with no type layer is untouched: the well still opens the picker and the type layer keeps its colour.
/// The colour the host hands `open_color_picker` is dropped there (no type target means the foreground picker), so
/// this pins only that nothing recolours and no white rule reaches a non-type target.
#[test]
fn a_non_type_layer_target_is_untouched() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    let new = app.run("layer.new.layer", json!({})).unwrap();
    let pixel = LayerId(new["layer"].as_u64().unwrap());
    select(&mut app, &[id]);
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#00ff00", "the selected type layer is one colour");
    let dialog = picker(&h);
    crate::dialogs::testing::cancel(h.state_mut(), dialog).expect("Cancel is enabled");
    select(h.state_mut(), &[pixel]);
    let steps = history_len(&h);
    let before = h.state().session.tools.foreground;
    click_well(&mut h);
    let dialog = picker(&h);
    pick(&mut h, "#ff0000");
    crate::dialogs::testing::confirm(h.state_mut(), dialog).expect("OK is enabled");
    assert_eq!(run_colors(h.state(), id), vec![[0x00, 0xff, 0x00, 0xff]], "the type layer keeps its colour");
    assert_eq!(h.state().session.tools.foreground, [1.0, 0.0, 0.0, 1.0], "the answer still goes to the tool foreground, as today");
    assert_ne!(h.state().session.tools.foreground, before, "the non-type target answers through the foreground picker");
    assert_eq!(history_len(&h), steps, "the answer wrote no type history step");
}

/// Every shape the last frame painted, with nested groups flattened.
fn painted_shapes(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<egui::Shape> {
    fn collect(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| collect(&clipped.shape, out)),
            shape => out.push(shape.clone()),
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| collect(&clipped.shape, &mut out));
    out
}

/// What the last frame painted in the well labelled `label`: the colours of the question marks centred inside it, and
/// the fills of the rects that cover its centre while staying inside it (to a point of slack), its own face.
fn well_face(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> (Vec<egui::Color32>, Vec<egui::Color32>) {
    let well = h.get_by_label(label).rect();
    let shapes = painted_shapes(h);
    let marks = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == "?" && well.contains(egui::Rect::from_min_size(text.pos, text.galley.size()).center()) => {
                text.galley.job.sections.first().map(|section| section.format.color)
            }
            _ => None,
        })
        .collect();
    let fills = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.rect.contains(well.center()) && well.expand(1.0).contains_rect(rect.rect) => Some(rect.fill),
            _ => None,
        })
        .collect();
    (marks, fills)
}

/// The well labelled `label` is a mixed one in the reference application's look: one black question mark on a white
/// face, with at least the 3:1 a control needs, and it still reads "Mixed" to assistive technology.
fn assert_question_on_white(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) {
    let (white, black) = (egui::Color32::from(Srgba::WHITE), egui::Color32::from(Srgba::BLACK));
    assert_eq!(h.get_by_label(label).accesskit_node().value().as_deref(), Some("Mixed"), "{label}: the mixed well still reads Mixed");
    let (marks, fills) = well_face(h, label);
    assert_eq!(marks, vec![black], "{label}: one question mark, in black, inside the well");
    assert!(fills.contains(&white), "{label}: the well under the mark is white: {fills:?}");
    let ratio = craft::theme::contrast_ratio(craft::theme::Rgba::from(marks[0]), craft::theme::Rgba::from(white));
    assert!(ratio >= 3.0, "{label}: the mark has 3:1 on its well: {ratio}");
}

/// The well labelled `label` shows its one colour: it names it, and paints no question mark and no white face.
fn assert_plain_color(h: &Harness<'static, Box<PhotocraftApp>>, label: &str, color: &str) {
    let white = egui::Color32::from(Srgba::WHITE);
    assert_eq!(h.get_by_label(label).accesskit_node().value().as_deref(), Some(color), "{label}: the well names its colour");
    let (marks, fills) = well_face(h, label);
    assert!(marks.is_empty(), "{label}: one colour shows no question mark: {marks:?}");
    assert!(!fills.contains(&white), "{label}: and keeps its own colour, not the white face: {fills:?}");
}

#[test]
fn the_options_bar_well_of_mixed_colors_is_a_black_question_mark_on_white() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    let h = bar_harness(app);
    assert_question_on_white(&h, "Text color");
}

#[test]
fn the_options_bar_well_of_one_color_keeps_that_color() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    select(&mut app, &[id]);
    let h = bar_harness(app);
    assert_plain_color(&h, "Text color", "#00ff00");
}

/// The edit selection is the target while editing: a selection over both colours is mixed.
#[test]
fn the_options_bar_well_of_a_mixed_edit_selection_is_a_black_question_mark_on_white() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 4,
        anchor: 1,
        session: "mixed-mark-edit".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    let h = bar_harness(app);
    assert_question_on_white(&h, "Text color");
}

#[test]
fn the_character_panel_well_of_mixed_colors_is_a_black_question_mark_on_white() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    let h = panel_harness(app);
    assert_question_on_white(&h, "Text color");
}

#[test]
fn the_character_panel_well_of_one_color_keeps_that_color() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    select(&mut app, &[id]);
    let h = panel_harness(app);
    assert_plain_color(&h, "Text color", "#00ff00");
}

#[test]
fn the_task_bar_swatch_of_mixed_colors_is_a_black_question_mark_on_white() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    session(&mut app, id, 4, 1);
    let h = task_bar_harness(app);
    assert_question_on_white(&h, "Set text color");
}

#[test]
fn the_task_bar_swatch_of_one_color_keeps_that_color() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    session(&mut app, id, 0, 0);
    let h = task_bar_harness(app);
    assert_plain_color(&h, "Set text color", "#00ff00");
}
