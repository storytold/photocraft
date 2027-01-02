//! #12081: while a Type Mask is being edited the text colour applies to nothing. The options bar's well and the
//! Character panel's Color well show "?" instead of a colour, their click still opens the Color Picker (Text Color),
//! and its OK changes nothing: no text colour, no style change, no history step, no tool colour. A Swatches or Color
//! panel pick changes the foreground only. Idle with the mask tool, the plain Type tool's bar, and a mask click that
//! edits an existing text layer keep the well as it is today.
//!
//! The wells are drawn by the framework (`TypeBar`, `CharacterControls`); PhotoCraft owns which state it asks them for
//! and what a pick may do. These tests drive the real bar and panel in a harness and click the well by name.

use craft::ui::dialog::DialogId;
use egui::Modifiers;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use super::super::mask_replace_selection_tests::{click, new_app};
use super::super::text_layer;
use super::super::vertical_align_buttons_tests::bar;
use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::color_picker_ui::PickTarget;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The issue's document: 800x400, the mask tool in hand, type size 48 pt.
fn with_tool(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = new_app();
    app.ui.tool = tool;
    app
}

/// Starts a Type Mask session with a click, types into it and selects what was typed, as the measured case had its
/// placeholder selected. Returns the app with the mask's working layer.
fn mask_session(tool: Tool) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = with_tool(tool);
    click(&mut app, 400.0, 100.0, Modifiers::NONE);
    super::super::host::type_text(&mut app, "MASK");
    let ed = app.ui.text_edit.as_mut().filter(|ed| ed.mask).expect("a mask session");
    (ed.anchor, ed.caret) = (0, 4);
    let work = LayerId(ed.layer);
    (app, work)
}

/// The mask's working layer: the runs its glyphs are laid out from.
fn runs(app: &PhotocraftApp, work: LayerId) -> Vec<photocraft_doc::text::TextRun> {
    text_layer(&app.session.active().unwrap().doc, work).expect("the mask's working layer").char_runs()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn tool_colours(app: &PhotocraftApp) -> ([f32; 4], [f32; 4]) {
    (app.session.tools.foreground, app.session.tools.background)
}

/// The colour value the "Text color" well reports, `None` for a well that shows no colour.
fn well_value(h: &H) -> Option<String> {
    h.get_by_label("Text color").accesskit_node().value().map(|value| value.to_string())
}

/// Clicks the "Text color" well and returns the picker it opened.
fn click_well(h: &mut H) -> Option<DialogId> {
    h.get_by_label("Text color").click();
    h.run_steps(2);
    crate::color_picker_ui::find(h.state(), |_| true).map(|(id, _)| id)
}

fn applies(h: &H, picker: DialogId) -> bool {
    !matches!(crate::color_picker_ui::target(h.state(), picker), Some(PickTarget::Inapplicable))
}

/// The Character panel, as Window › Character shows it.
fn character_panel(app: Box<PhotocraftApp>) -> H {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(420.0, 900.0))
        .build_app(|ui, app: &mut PhotocraftApp| super::super::panel::character_panel(app, ui, false), app);
    h.run_steps(3);
    h
}

/// The picker of a mask edit's well applies to nothing, and its OK with red leaves the mask's glyphs, the history and
/// the tool colours as they were.
fn ok_with_red_changes_nothing(h: &mut H, picker: DialogId, work: LayerId, what: &str) {
    assert!(!applies(h, picker), "{what}: the picker applies to nothing");
    let app = h.state_mut();
    let (before, history, tools) = (runs(app, work), steps(app), tool_colours(app));
    crate::color_picker_ui::testing::set_color(app, picker, "#ff0000");
    crate::dialogs::testing::confirm(app, picker).unwrap();
    assert!(crate::color_picker_ui::find(app, |_| true).is_none(), "{what}: OK closes the picker");
    assert_eq!(runs(app, work), before, "{what}: no text colour and no style change on the mask's glyphs");
    assert_eq!(steps(app), history, "{what}: no history step");
    assert_eq!(tool_colours(app), tools, "{what}: no tool colour change");
}

/// The measured row, for both mask tools (the Vertical Type Mask is expected to match): the bar's well shows no
/// colour, its click opens the Color Picker (Text Color), and that picker's OK changes nothing.
#[test]
fn a_mask_edits_bar_well_shows_no_colour_and_its_pick_changes_nothing() {
    for tool in [Tool::HorizontalTypeMask, Tool::VerticalTypeMask] {
        let (app, work) = mask_session(tool);
        let mut h = bar(app);
        assert_eq!(well_value(&h), None, "{tool:?}: the well shows \"?\", not a colour");
        let picker = click_well(&mut h).unwrap_or_else(|| panic!("{tool:?}: the \"?\" well still opens the picker"));
        ok_with_red_changes_nothing(&mut h, picker, work, &format!("{tool:?} options bar"));
    }
}

/// The Character panel's Color well behaves as the bar's: "?" during a mask edit, and its picker changes nothing.
#[test]
fn a_mask_edits_character_panel_well_behaves_as_the_bars() {
    let (app, work) = mask_session(Tool::HorizontalTypeMask);
    let mut h = character_panel(app);
    assert_eq!(well_value(&h), None, "the Character panel's well shows \"?\", not a colour");
    let picker = click_well(&mut h).expect("the \"?\" well still opens the picker");
    ok_with_red_changes_nothing(&mut h, picker, work, "Character panel");
}

/// A Swatches or Color panel pick during a mask edit sets the foreground and leaves the mask's characters alone.
#[test]
fn a_swatch_picked_during_a_mask_edit_changes_only_the_foreground() {
    let (mut app, work) = mask_session(Tool::HorizontalTypeMask);
    let (before, history, (fg, _)) = (runs(&app, work), steps(&app), tool_colours(&app));
    app.run("tools.setColors", json!({"foreground": [0.0, 0.0, 1.0]})).unwrap();
    crate::apply_color::swatch_picked(&mut app);
    assert_ne!(tool_colours(&app).0, fg, "the foreground changes");
    assert_eq!(runs(&app, work), before, "the mask's characters keep their colour");
    assert_eq!(steps(&app), history, "no style step in the session");
}

/// Idle with a mask tool, a plain Type edit, and a mask click that edits an existing text layer keep both the colour
/// the well shows and the picker its click opens today.
#[test]
fn every_other_case_keeps_the_wells_colour_and_its_picker() {
    // Idle with the mask tool: no session in hand.
    let mut h = bar(with_tool(Tool::HorizontalTypeMask));
    assert!(well_value(&h).is_some(), "an idle mask tool's well shows a colour");
    let picker = click_well(&mut h).expect("an idle mask tool still opens its picker");
    assert!(applies(&h, picker), "and that picker applies");

    // A plain Type edit, the well naming the selected character.
    let mut app = with_tool(Tool::Type);
    let id = LayerId(app.run("type.create", json!({"text": "TXT", "x": 400, "y": 100, "color": "#ff0000"})).unwrap()["layer"].as_u64().unwrap());
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 1,
        anchor: 0,
        session: "mask-colour-type-edit".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    let mut h = bar(app);
    assert_eq!(well_value(&h).as_deref(), Some("#ff0000"), "the Type edit shows the layer's colour");
    let picker = click_well(&mut h).expect("a plain Type edit still opens its picker");
    assert!(
        matches!(crate::color_picker_ui::target(h.state(), picker), Some(PickTarget::Command { command, .. }) if command == "type.setStyle"),
        "and that picker sets the text colour"
    );

    // A mask click on an existing text layer's glyphs edits that layer as the Type tool does (#12075), and that edit
    // keeps its colour and its picker: the mask's own session is the only case the well stops offering a colour.
    let mut app = with_tool(Tool::Type);
    app.run("select.deselect", json!({})).unwrap();
    click(&mut app, 100.0, 200.0, Modifiers::NONE);
    super::super::host::type_text(&mut app, "TXT");
    super::super::commit(&mut app);
    let id = app.session.active().unwrap().active_layer.expect("the typed layer is active");
    app.ui.tool = Tool::HorizontalTypeMask;
    let x = (100..200)
        .map(f64::from)
        .find(|&x| super::super::layout::hit_layer(&mut app, x, 185.0) == Some(id) && super::super::layout::offset_at(&mut app, id, x, 185.0) == 1)
        .expect("a point after the first letter");
    click(&mut app, x, 185.0, Modifiers::NONE);
    let mut h = bar(app);
    assert!(h.state().ui.text_edit.as_ref().is_some_and(|ed| !ed.mask), "the mask click edits the layer itself, no mask session");
    assert!(well_value(&h).is_some(), "that edit's well shows the layer's colour");
    let picker = click_well(&mut h).expect("that edit keeps its picker");
    assert!(applies(&h, picker), "and that picker applies");
}
