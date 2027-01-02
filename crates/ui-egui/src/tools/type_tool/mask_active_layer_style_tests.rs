//! #12077: with a text layer active, the Horizontal Type Mask starts a new mask in that layer's
//! type settings - the font, style and size the options bar shows for the layer - and not in the
//! tool's fresh defaults; the text layer is not changed and stays active after the commit.
//!
//! The issue's *not measured* rows keep today's behaviour, pinned here: the Vertical Type Mask, a
//! paragraph (box) drag, a mixed orientation (a vertical text layer active), a non-text active
//! layer, and the tool options after the mask. Clicks and the box drag go through the canvas's
//! tool events.

use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::json;

use super::super::commit;
use super::super::mask_replace_selection_tests::{bounds, click, new_app, selection};
use super::super::{current_text, text_layer};
use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;

/// The layer's first character run, which is what `bar_character_values` names the layer by.
fn char_style(app: &PhotocraftApp, id: LayerId) -> photocraft_doc::text::CharStyle {
    let t = text_layer(&app.session.active().unwrap().doc, id).expect("a type layer");
    t.char_runs().into_iter().next().expect("a first character run").style
}

const TOOL: (&str, &str, f32) = ("Tool Font", "Regular", 48.0);

fn named((font, style, size): (&str, &str, f32)) -> (String, String, f32) {
    (font.into(), style.into(), size)
}

/// What the options bar shows for the layer: its first character run's family, style name and size.
fn style(app: &PhotocraftApp, id: LayerId) -> (String, String, f32) {
    let c = char_style(app, id);
    (c.font_family, c.font_style, c.size_pt)
}

/// The working layer the open mask session is typing into.
fn mask_style(app: &PhotocraftApp) -> (String, String, f32) {
    let ed = app.ui.text_edit.as_ref().expect("an open mask session");
    style(app, LayerId(ed.layer))
}

fn active_layer(app: &PhotocraftApp) -> Option<LayerId> {
    app.session.active().and_then(|st| st.active_layer)
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

/// [`new_app`]'s document with the tool's own options set to [`TOOL`], deliberately different from the layers'.
fn app() -> Box<PhotocraftApp> {
    let mut app = new_app();
    // The active text layer's contextual task bar would sit over some of the clicks.
    app.ui.panels.context_task_bar = false;
    app.ui.tool_options.type_font = TOOL.0.into();
    app.ui.tool_options.type_style = TOOL.1.into();
    app.ui.tool_options.type_size = TOOL.2;
    app
}

/// Adds the type layer `params` describe, Inter Bold "TXT" unless they say otherwise, which becomes active.
fn add_text(app: &mut PhotocraftApp, params: serde_json::Value) -> LayerId {
    let mut p = json!({"text": "TXT", "x": 60, "y": 120, "font": "Inter", "fontStyle": "Bold"});
    p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    LayerId(app.run("type.create", p).unwrap()["layer"].as_u64().unwrap())
}

/// Start a mask with a click at `at` and type `s`.
fn mask(app: &mut PhotocraftApp, at: (f64, f64), s: &str) {
    click(app, at.0, at.1, Modifiers::NONE);
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask && ed.created), "a new mask session at {at:?}");
    super::super::host::type_text(app, s);
}

/// A paragraph mask dragged from `from` to `to` (both ways over 4 screen pixels).
fn box_mask(app: &mut PhotocraftApp, from: (f64, f64), to: (f64, f64), s: &str) {
    tool_event(app, ToolEvent::Down { x: from.0, y: from.1, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: to.0, y: to.1 }, Modifiers::NONE);
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask && ed.created), "a new mask box {from:?} to {to:?}");
    super::super::host::type_text(app, s);
}

/// The measured rows: the mask starts in the font, style and size the options bar shows for the layer; the commit
/// leaves the text layer unchanged and active, no layer behind, and the tool's own options as they were.
#[test]
fn a_mask_click_takes_the_active_layers_font_style_and_size_and_changes_nothing() {
    let mut app = app();
    let id = add_text(&mut app, json!({"size": 80}));
    let (before_style, before_text, count) = (style(&app, id), current_text(&app, id), layers(&app));
    mask(&mut app, (60.0, 300.0), "MASK");
    assert_eq!(mask_style(&app), named(("Inter", "Bold", 80.0)), "the layer's font, style and size");
    commit(&mut app);
    assert!(app.ui.text_edit.is_none(), "the session ended");
    assert_eq!(current_text(&app, id), before_text, "\"TXT\" is not changed");
    assert_eq!(style(&app, id), before_style, "nor its font, style or size");
    assert_eq!(active_layer(&app), Some(id), "and it is the active layer again after the commit");
    assert_eq!(layers(&app), count, "no layer is left behind");
    // Taller than the tool's 48 pt could make it, and not the 100 px rectangle the document started with.
    let selected = bounds(&selection(&app)).expect("a selection");
    assert!(selected.height() > TOOL.2 as u32 && selected.height() < 100, "the 80 pt outline: {selected:?}");
    let o = &app.ui.tool_options;
    assert_eq!((o.type_font.as_str(), o.type_style.as_str(), o.type_size), TOOL, "the tool options are untouched");
}

#[test]
fn a_mask_takes_what_the_options_bar_shows_for_the_layer_and_nothing_else() {
    let mut app = app();
    // Not measured, so they stay behind: leading, tracking, baseline shift and underline.
    add_text(&mut app, json!({"size": 80, "leading": 100, "tracking": 200, "baselineShift": 5, "underline": true}));
    mask(&mut app, (60.0, 300.0), "M");
    let c = char_style(&app, LayerId(app.ui.text_edit.as_ref().unwrap().layer));
    assert_eq!((c.leading_pt, c.tracking, c.baseline_shift_pt, c.underline), (None, 0.0, 0.0, false), "only font, style and size move over");
    assert_eq!((c.font_family, c.font_style, c.size_pt), named(("Inter", "Bold", 80.0)), "those three do");
    commit(&mut app);

    add_text(&mut app, json!({"text": "", "size": 70}));
    mask(&mut app, (60.0, 300.0), "M");
    assert_eq!(mask_style(&app), named(("Inter", "Bold", 70.0)), "a layer with no characters still has the one run the bar shows");
    commit(&mut app);

    // Empty names stand for "the default", so no empty name reaches `type.create`.
    add_text(&mut app, json!({"font": "", "fontStyle": "", "size": 60}));
    mask(&mut app, (60.0, 300.0), "M");
    assert_eq!(mask_style(&app), named((TOOL.0, TOOL.1, 60.0)), "the size is taken, the empty names are not");
    commit(&mut app);

    let id = add_text(&mut app, json!({"size": 12}));
    app.run("type.edit", json!({"layer": id.0, "transform": [2.0, 0.0, 0.0, 2.0, 60.0, 120.0]})).unwrap();
    mask(&mut app, (60.0, 300.0), "M");
    assert_eq!(mask_style(&app), named(("Inter", "Bold", 24.0)), "12 pt at 200 % reads 24 pt, as the bar shows it");
}

/// The third measured row (a pixel layer active), and the rows that are not measured: today's tool options still apply.
#[test]
fn other_active_layers_the_vertical_mask_and_a_paragraph_drag_keep_the_tool_options() {
    let mut app = app();
    let horizontal = add_text(&mut app, json!({"size": 80}));
    app.ui.tool = Tool::VerticalTypeMask;
    mask(&mut app, (600.0, 100.0), "M");
    assert_eq!(mask_style(&app), named(TOOL), "the Vertical Type Mask");
    commit(&mut app);

    app.ui.tool = Tool::HorizontalTypeMask;
    assert_eq!(active_layer(&app), Some(horizontal));
    box_mask(&mut app, (60.0, 250.0), (400.0, 340.0), "M");
    assert_eq!(mask_style(&app), named(TOOL), "a paragraph drag");
    commit(&mut app);

    app.run("layer.new.layer", json!({})).unwrap();
    mask(&mut app, (600.0, 300.0), "M");
    assert_eq!(mask_style(&app), named(TOOL), "a pixel layer active");
    commit(&mut app);

    app.run("select.deselectLayers", json!({})).unwrap();
    assert_eq!(active_layer(&app), None);
    mask(&mut app, (600.0, 300.0), "M");
    assert_eq!(mask_style(&app), named(TOOL), "no active layer");
    commit(&mut app);

    // Last: above, the only text below the active layer is one a wrong fallback would take the style from.
    add_text(&mut app, json!({"size": 70, "orientation": "vertical"}));
    mask(&mut app, (600.0, 300.0), "M");
    assert_eq!(mask_style(&app), named(TOOL), "a vertical text layer active");
}

/// A document as a corrupt file can leave it: the active layer's runs carry `bad` as their size, a
/// value no `type` command writes (the commands keep the size within 0.1-1296 pt).
fn corrupt_layer_size(app: &mut PhotocraftApp, id: LayerId, bad: f32) {
    let st = app.session.active_mut().unwrap();
    let mut doc = (*st.doc).clone();
    if let Some(photocraft_doc::LayerContent::Text(t)) = doc.layer_mut(id).map(|l| &mut l.content) {
        t.size_pt = bad;
        for r in &mut t.runs {
            r.style.size_pt = bad;
        }
    }
    *st.doc_mut() = std::sync::Arc::new(doc);
    st.revision += 1;
}

/// A size `type.create` would refuse stays out of the create parameters, so the mask still starts - at the tool's own
/// size, with the layer's font and style taken. Otherwise the whole create fails and the click does nothing at all.
/// Red without the check in `mask_style_from_active_layer`.
#[test]
fn a_shown_layer_size_the_create_refuses_keeps_the_tool_size() {
    let mut app = app();
    let id = add_text(&mut app, json!({"size": 80}));
    // Not a finite number, which JSON turns into `null`, and below the accepted minimum.
    for bad in [f32::NAN, 0.0] {
        corrupt_layer_size(&mut app, id, bad);
        mask(&mut app, (60.0, 300.0), "M");
        assert_eq!(mask_style(&app), named(("Inter", "Bold", TOOL.2)), "{bad} pt");
        commit(&mut app);
    }
    // A plain document reaches the too-large case: 800 pt is a size the commands write, and the transform shows it at
    // 1360 pt. The glyphs then sit right of x = 400, clear of the click.
    let id = add_text(&mut app, json!({"size": 800}));
    app.run("type.edit", json!({"layer": id.0, "transform": [4.0, 0.0, 0.0, 1.7, 400.0, 120.0]})).unwrap();
    mask(&mut app, (60.0, 300.0), "M");
    assert_eq!(mask_style(&app), named(("Inter", "Bold", TOOL.2)), "1360 pt");
}
