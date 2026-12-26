//! #19757: the font size, the stroke width and the Line tool's W and H change their text or shape only when the field's
//! value commits (Enter, or the field losing the focus), not on every typed digit or arrow step; Escape keeps the old
//! value, and a commit is one history state. The Line tool's Weight still applies as it is typed.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LayerId, LiveShape};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of `tool` over an 800 x 600 document, after `prepare`.
fn bar(tool: Tool, prepare: impl FnOnce(&mut PhotocraftApp)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    prepare(&mut app);
    app.sync_views();
    app.ui.tool = tool;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(2400.0, 300.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// The field named `label`, with or without its caption's colon.
fn field<'a>(h: &'a H, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
}

/// Clicks into the field and selects its text.
fn focus(h: &mut H, label: &str) {
    field(h, label).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
}

/// Types `text` over the focused field's selection, one character a pass.
fn type_text(h: &mut H, text: &str) {
    for c in text.chars() {
        h.event(egui::Event::Text(c.to_string()));
        h.run_steps(1);
    }
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(3);
}

fn history_len(h: &H) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

/// A live horizontal line from 50,300, `length` px long and `weight` px thick, and its layer.
fn with_line(length: f64, weight: f64) -> impl FnOnce(&mut PhotocraftApp) {
    move |app| {
        app.run("shape.create", json!({"kind": "line", "from": [50, 300], "to": [50.0 + length, 300], "weight": weight})).unwrap();
    }
}

fn line_layer(h: &H) -> LayerId {
    h.state().session.active().unwrap().active_layer.expect("the line's layer")
}

/// The line's length and thickness.
fn line(h: &H, id: LayerId) -> (f64, f64) {
    match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => match &sh.live {
            Some(LiveShape::Line { from, to, weight }) => ((to[0] - from[0]).hypot(to[1] - from[1]), *weight),
            other => panic!("a live line, got {other:?}"),
        },
        _ => panic!("a shape layer"),
    }
}

#[test]
fn the_font_size_changes_on_enter_not_while_typing_or_stepping() {
    let mut h = bar(Tool::Type, |app| app.ui.tool_options.type_size = 50.0);
    let size = |h: &H| h.state().ui.tool_options.type_size;

    focus(&mut h, "Set font size");
    type_text(&mut h, "30");
    assert_eq!(size(&h), 50.0, "typed digits change only the field's text");
    press(&mut h, Key::Enter);
    assert_eq!(size(&h), 30.0, "Enter applies the typed size");

    focus(&mut h, "Set font size");
    for _ in 0..3 {
        press(&mut h, Key::ArrowUp);
    }
    assert_eq!(size(&h), 30.0, "Up three times changes only the field's text");
    press(&mut h, Key::Enter);
    assert_eq!(size(&h), 33.0, "Enter applies the stepped size");

    focus(&mut h, "Set font size");
    type_text(&mut h, "12");
    press(&mut h, Key::ArrowUp);
    press(&mut h, Key::Escape);
    assert_eq!(size(&h), 33.0, "Escape keeps the size the field had");
}

#[test]
fn the_stroke_width_changes_when_the_field_commits() {
    let mut h = bar(Tool::Rectangle, |app| app.ui.tool_options.stroke_width = 3.0);
    let width = |h: &H| h.state().ui.tool_options.stroke_width;

    focus(&mut h, "Stroke width");
    type_text(&mut h, "8");
    press(&mut h, Key::ArrowUp);
    assert_eq!(width(&h), 3.0, "typing and Up change only the field's text");
    press(&mut h, Key::Tab);
    assert_eq!(width(&h), 9.0, "the focus leaving the field applies the width");

    focus(&mut h, "Stroke width");
    type_text(&mut h, "20");
    press(&mut h, Key::Escape);
    assert_eq!(width(&h), 9.0, "Escape keeps the width");
}

#[test]
fn cancelled_stroke_width_does_not_replace_the_first_ellipse_stroke() {
    for tool in [Tool::Line, Tool::Pen] {
        let mut h = bar(tool, |app| app.ui.tool_options.vector_mode = craft::draw::ui::VectorMode::Shape);
        let before = h.state().ui.tool_options.stroke_width;
        focus(&mut h, "Stroke width");
        type_text(&mut h, "4");
        press(&mut h, Key::ArrowUp);
        assert_eq!(h.state().ui.tool_options.stroke_width, before, "{tool:?}: the pending text hasn't committed");
        press(&mut h, Key::Escape);
        assert_eq!(h.state().ui.tool_options.stroke_width, before, "{tool:?}: Escape keeps the existing width");
        crate::tool_memory::select(h.state_mut(), Tool::EllipseShape);
        assert_eq!(h.state().ui.tool_options.stroke_width, 1.0, "{tool:?}: the cancelled width isn't an explicit stroke");
    }
}

#[test]
fn the_line_size_changes_on_enter_in_one_history_state() {
    for (label, typed) in [("W", "300"), ("H", "6")] {
        let mut h = bar(Tool::Line, with_line(200.0, 2.0));
        let id = line_layer(&h);
        let before = line(&h, id);
        let states = history_len(&h);

        focus(&mut h, label);
        type_text(&mut h, typed);
        press(&mut h, Key::ArrowUp);
        assert_eq!(line(&h, id), before, "{label}: typing and Up leave the line as it was");
        assert_eq!(history_len(&h), states, "{label}: no history state before the commit");

        press(&mut h, Key::Enter);
        let after = line(&h, id);
        let want: f64 = typed.parse::<f64>().unwrap() + 1.0;
        let got = if label == "W" { after.0 } else { after.1 };
        assert!((got - want).abs() < 1e-6, "{label}: Enter applies {want}, got {got}");
        assert_eq!(history_len(&h), states + 1, "{label}: the commit is one history state");

        focus(&mut h, label);
        type_text(&mut h, "50");
        press(&mut h, Key::Escape);
        assert_eq!(line(&h, id), after, "{label}: Escape keeps the line");
    }
}

#[test]
fn the_line_weight_still_applies_as_it_is_typed() {
    let mut h = bar(Tool::Line, |app| app.ui.tool_options.line_weight = 1.0);
    focus(&mut h, "Weight");
    type_text(&mut h, "7");
    assert_eq!(h.state().ui.tool_options.line_weight, 7.0, "the Weight applies before Enter");
    press(&mut h, Key::Enter);
}
