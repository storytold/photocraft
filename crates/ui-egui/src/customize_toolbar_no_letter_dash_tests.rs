//! #14823: in the Customize Toolbar dialog a tool with no shortcut letter (Single Row Marquee, Blur, …) shows "-" at the
//! end of its row instead of an empty cell, in Toolbar and in Extra Tools (there in the list's dimmed ink, like the rest
//! of the row). A double-click on the "-" still opens the letter's editor, empty.

use egui::{Modifiers, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn dialog(app: &PhotocraftApp) -> &CustomizeToolbarDialog {
    app.framework.dialogs.get::<CustomizeToolbarDialog>().expect("Customize Toolbar is open")
}

fn dialog_mut(app: &mut PhotocraftApp) -> &mut CustomizeToolbarDialog {
    app.framework.dialogs.get_mut::<CustomizeToolbarDialog>().expect("Customize Toolbar is open")
}

fn harness() -> H {
    let app = app();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_step_dt(1.0 / 60.0)
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.state().ctx().clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.toolbar", json!({})).expect("Edit › Toolbar… opens a dialog");
    h.run_steps(4);
    h
}

/// The rect of `tool`'s row.
fn row_rect(h: &H, tool: Tool) -> egui::Rect {
    h.query_all_by_label(name(tool)).map(|n| n.rect()).next().expect("the tool's row")
}

/// Every text drawn this frame: where, what and in which colour.
fn drawn(h: &H) -> Vec<(egui::Rect, String, egui::Color32)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(egui::Rect, String, egui::Color32)>) {
        match shape {
            egui::Shape::Text(text) => {
                let color = text.galley.job.sections.first().map_or(text.fallback_color, |s| s.format.color);
                let color = if color == egui::Color32::PLACEHOLDER { text.fallback_color } else { color };
                let color = text.override_text_color.unwrap_or(color).gamma_multiply(text.opacity_factor);
                out.push((shape.visual_bounding_rect(), text.galley.job.text.clone(), color));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| collect(&clipped.shape, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &h.output().shapes {
        collect(&clipped.shape, &mut out);
    }
    out
}

/// The texts drawn in `tool`'s row, left to right, with their colours.
fn row_texts(h: &H, tool: Tool) -> Vec<(String, egui::Color32)> {
    let row = row_rect(h, tool);
    let mut texts: Vec<(f32, String, egui::Color32)> =
        drawn(h).into_iter().filter(|(rect, ..)| row.contains(rect.center())).map(|(rect, text, color)| (rect.left(), text, color)).collect();
    texts.sort_by(|a, b| a.0.total_cmp(&b.0));
    texts.into_iter().map(|(_, text, color)| (text, color)).collect()
}

/// The text drawn at the end of `tool`'s row: its letter or "-".
fn row_end(h: &H, tool: Tool) -> Option<String> {
    let texts = row_texts(h, tool);
    (texts.len() > 1).then(|| texts.last().map(|(text, _)| text.clone())).flatten()
}

/// The accessible name of `tool`'s letter spot ("Keyboard Shortcut: <tool> <letter>").
fn spot_name(h: &H, tool: Tool) -> String {
    let prefix = format!("Keyboard Shortcut: {} ", name(tool));
    h.query_all_by_label_contains(&prefix).filter_map(|n| n.accesskit_node().label()).next().expect("the letter's spot")
}

fn double_click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(3);
}

#[test]
fn a_tool_without_a_letter_shows_a_dash_and_one_with_a_letter_its_letter() {
    let h = harness();
    assert_eq!(dialog(h.state()).letters.get(&Tool::SingleRowMarquee), None, "Single Row Marquee has no letter by default");
    assert_eq!(row_end(&h, Tool::SingleRowMarquee).as_deref(), Some("-"));
    assert_eq!(spot_name(&h, Tool::SingleRowMarquee), "Keyboard Shortcut: Single Row Marquee -");
    assert_eq!(row_end(&h, Tool::RectMarquee).as_deref(), Some("M"), "a tool with a letter keeps it");
    assert_eq!(row_end(&h, Tool::SingleColumnMarquee).as_deref(), Some("-"));
}

#[test]
fn a_tool_whose_letter_is_removed_shows_a_dash() {
    let mut h = harness();
    dialog_mut(h.state_mut()).set_letter(Tool::Move, "").unwrap();
    h.run_steps(4);
    assert_eq!(row_end(&h, Tool::Move).as_deref(), Some("-"));
}

#[test]
fn a_letterless_tool_in_extra_tools_shows_a_dash_too() {
    let mut h = harness();
    let lists = &mut dialog_mut(h.state_mut()).lists;
    let at = lists
        .toolbar
        .iter()
        .position(|group| group.iter().any(|tool| Tool::from_name(tool) == Some(Tool::SingleRowMarquee)))
        .expect("the marquee group is in Toolbar");
    let group = lists.toolbar.remove(at);
    lists.extras.push(group);
    h.run_steps(4);
    let extras = dialog(h.state()).lists.extras.clone();
    assert!(extras.iter().flatten().any(|tool| Tool::from_name(tool) == Some(Tool::SingleRowMarquee)), "moved to Extra Tools");
    assert_eq!(row_end(&h, Tool::SingleRowMarquee).as_deref(), Some("-"));
    assert_eq!(row_end(&h, Tool::RectMarquee).as_deref(), Some("M"));
    // The dash takes the ink a letter has in its list: in Extra Tools the row's dimmed ink, the same as the tool's
    // name there and fainter than a Toolbar row's name; in Toolbar the ink the letters have.
    let extra = row_texts(&h, Tool::SingleRowMarquee);
    let (Some((_, name_ink)), Some((_, dash_ink))) = (extra.first(), extra.last()) else { panic!("the row draws its name and dash: {extra:?}") };
    assert_eq!(dash_ink, name_ink, "the dash is drawn in the Extra Tools row's ink");
    let with_letter = row_texts(&h, Tool::Move);
    assert_eq!(with_letter.last().map(|(text, _)| text.as_str()), Some("V"));
    assert_ne!(with_letter.first().map(|(_, ink)| ink), Some(name_ink), "Extra Tools rows are dimmed");
    dialog_mut(h.state_mut()).set_letter(Tool::Move, "").unwrap();
    h.run_steps(4);
    let toolbar = row_texts(&h, Tool::Move);
    assert_eq!(toolbar.last().map(|(text, _)| text.as_str()), Some("-"));
    assert_eq!(toolbar.last().map(|(_, ink)| ink), with_letter.last().map(|(_, ink)| ink), "a Toolbar dash has the letters' ink");
}

#[test]
fn a_double_click_on_the_dash_opens_an_empty_letter_editor() {
    let mut h = harness();
    let row = row_rect(&h, Tool::SingleRowMarquee);
    let spot = h
        .query_all_by_label_contains("Keyboard Shortcut: Single Row Marquee ")
        .map(|n| n.rect())
        .find(|rect| rect.center().y > row.top() && rect.center().y < row.bottom())
        .expect("the letter's spot");
    double_click(&mut h, spot.center());
    let editor = dialog(h.state()).editor.as_ref().expect("the double-click opened the editor");
    assert_eq!(editor.tool, Tool::SingleRowMarquee);
    assert_eq!(editor.draft, "", "the field opens empty, not holding the dash");
}

#[test]
fn shown_letter_puts_a_dash_only_in_place_of_no_letter() {
    assert_eq!(shown_letter(""), "-");
    assert_eq!(shown_letter("M"), "M");
}
