//! #23441: hovering a family in the Type task bar's font list previews it on the text being edited, as the options
//! bar and the Character panel do, and leaving the list's rows shows the committed font again.

use egui::accesskit::Role;
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::state::Tool;

/// A new text layer being edited with all its text selected (the preview shows on the selection), the task bar under it.
fn editing() -> Harness<'static, Box<PhotocraftApp>> {
    editing_in(None)
}

/// [`editing`], the text set in `family` when given.
fn editing_in(family: Option<&str>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Type;
    if let Some(family) = family {
        app.ui.tool_options.type_font = family.into();
    }
    app.ui.panels.context_task_bar = true;
    let mut h = app_harness(app);
    let pos = h.state().last_canvas_rect.center();
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.event(egui::Event::Text("Lorem".into()));
    h.run_steps(2);
    tap(&mut h, egui::Key::A, Modifiers::COMMAND);
    h
}

/// The family the canvas shows for the edited layer's first character: the live preview's when one is on.
fn shown_font(h: &mut Harness<'static, Box<PhotocraftApp>>) -> String {
    let layer = h.state().ui.text_edit.as_ref().expect("a text edit is live").layer;
    let (shown, _) = crate::canvas::display_doc(h.state_mut(), 0);
    let text = super::super::text_layer(&shown, super::super::LayerId(layer)).expect("a text layer");
    text.char_runs()[0].style.font_family.clone()
}

/// The task bar's Font field: the node named Font that stands inside the bar (an open list adds others).
fn bar_font<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>) -> egui_kittest::Node<'a> {
    let [x0, y0, x1, y1] = h.state().ui.task_bar_shown.expect("the task bar is shown");
    let bar = egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1));
    h.query_all_by_label("Font").find(|n| bar.contains_rect(n.rect())).expect("the task bar's Font field")
}

#[test]
fn hovering_a_family_in_the_task_bar_previews_it_on_the_text() {
    let mut h = editing();
    let before = shown_font(&mut h);
    let other = if before == "JetBrains Mono" { "Inter" } else { "JetBrains Mono" };

    bar_font(&h).click();
    h.run_steps(2);
    bar_font(&h).type_text(other);
    h.run_steps(2);
    h.get_by_role_and_label(Role::ListBoxOption, &format!("{other} Regular")).hover();
    h.run_steps(2);
    assert_eq!(shown_font(&mut h), other, "the hovered family shows on the canvas");
    assert!(h.state().ui.text_edit.is_some(), "the text edit stays open");

    bar_font(&h).hover();
    h.run_steps(2);
    assert_eq!(shown_font(&mut h), before, "leaving the rows shows the committed font again");
}

/// The family the edited layer holds: what a pick commits.
fn layer_font(h: &Harness<'static, Box<PhotocraftApp>>) -> String {
    let app = h.state();
    let layer = app.ui.text_edit.as_ref().expect("a text edit is live").layer;
    let doc = &app.session.active().expect("a document").doc;
    super::super::text_layer(doc, super::super::LayerId(layer)).expect("a text layer").char_runs()[0].style.font_family.clone()
}

#[test]
fn a_family_clicked_in_the_task_bar_list_applies_to_the_text() {
    let mut h = editing();
    let before = layer_font(&h);
    let other = if before == "JetBrains Mono" { "Inter" } else { "JetBrains Mono" };

    bar_font(&h).click();
    h.run_steps(2);
    bar_font(&h).type_text(other);
    h.run_steps(2);
    h.get_by_role_and_label(Role::ListBoxOption, &format!("{other} Regular")).click();
    h.run_steps(3);
    assert_eq!(layer_font(&h), other, "the picked family is the layer's");
    assert!(h.state().ui.text_edit.is_some(), "the text edit stays open");
}

#[test]
fn a_style_row_clicked_in_an_expanded_family_applies_its_style() {
    // Bundled fonts only (test runs scan no installed fonts): text in JetBrains Mono Regular, then an Inter style other
    // than Regular, which a family-only pick would keep.
    let mut h = editing_in(Some("JetBrains Mono"));
    assert_eq!(layer_font(&h), "JetBrains Mono", "the text starts in JetBrains Mono");
    let family = "Inter".to_string();
    let style = super::super::fonts::styles(&family).into_iter().find(|s| s != "Regular").expect("Inter has a bundled style besides Regular");

    bar_font(&h).click();
    h.run_steps(2);
    h.get_by_label(&format!("Expand {family}")).click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TreeItem, &style).click();
    h.run_steps(3);

    let app = h.state();
    let layer = app.ui.text_edit.as_ref().expect("a text edit is live").layer;
    let doc = &app.session.active().expect("a document").doc;
    let run = super::super::text_layer(doc, super::super::LayerId(layer)).expect("a text layer").char_runs()[0].style.clone();
    assert_eq!((run.font_family, run.font_style), (family, style), "the style row's family and style are the layer's");
}

#[test]
fn searching_a_specific_face_in_the_task_bar_applies_its_style() {
    // Bundled fonts only (test runs scan no installed fonts): text in JetBrains Mono Regular, then an Inter style other
    // than Regular, which a family-only pick would keep.
    let mut h = editing_in(Some("JetBrains Mono"));
    assert_eq!(layer_font(&h), "JetBrains Mono", "the text starts in JetBrains Mono");
    let family = "Inter".to_string();
    let style = super::super::fonts::styles(&family).into_iter().find(|s| s != "Regular").expect("Inter has a bundled style besides Regular");

    bar_font(&h).click();
    h.run_steps(2);
    bar_font(&h).type_text(&format!("{family} {style}"));
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, &format!("{family} {style}")).click();
    h.run_steps(3);

    let app = h.state();
    let layer = app.ui.text_edit.as_ref().expect("a text edit is live").layer;
    let doc = &app.session.active().expect("a document").doc;
    let run = super::super::text_layer(doc, super::super::LayerId(layer)).expect("a text layer").char_runs()[0].style.clone();
    assert_eq!((run.font_family, run.font_style), (family, style), "the style row's family and style are the layer's");
}
