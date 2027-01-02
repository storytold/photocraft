//! The Properties panel's Transform fields while a transform box is open (#17887).
//!
//! Typed into W, H, X or Y under an open Free Transform box, a value ran `edit.transform` or `layer.translate` on the
//! layer behind the box: a "Free Transform" step the box did not show, which Cancel kept and Done applied the box on
//! top of. A caret in a panel field also held Escape, so the transform did not cancel. Now the section only reads
//! while a box is open: no caret, no edit, a live shape's fields greyed.
//!
//! Each test drives the whole window with key and pointer events and reads back the document, the box and History.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::kittest::NodeT;
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The panel's four Transform fields.
const FIELDS: [&str; 4] = ["Width", "Height", "X position", "Y position"];

/// What the document holds besides its background.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// A pixel layer filled 200 × 150 at (100, 100), the issue's test layer.
    Pixels,
    /// A live rectangle of 200 × 150 at (300, 350).
    Shape,
}

/// A 800 × 600 document with one layer of `kind`, selected, under the Move tool, beside the Properties panel alone.
fn harness(kind: Kind) -> H {
    window(kind, true)
}

/// As [`harness`], with every panel of the default workspace unless `properties_alone`.
fn window(kind: Kind, properties_alone: bool) -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        match kind {
            Kind::Pixels => {
                app.run("layer.new.layer", json!({"name": "Color"})).unwrap();
                app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
                app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
                app.run("select.deselect", json!({})).unwrap();
            }
            Kind::Shape => {
                app.run("shape.create", json!({"kind": "rect", "rect": [300, 350, 200, 150], "fill": "#cc6644"})).unwrap();
            }
        }
        app.ui.tool = Tool::Move;
        app.ui.extras.snap = false;
        if properties_alone {
            crate::panel_docking::probe::only_documents(&mut app);
            crate::panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
        }
        app
    });
    h.run_steps(5);
    h
}

fn open(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(is_open(h), "Free Transform is open");
}

fn is_open(h: &H) -> bool {
    h.state().ui.transform.is_some()
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

/// Where the number field `label` stands: in the options bar (the first the window lists) or in the Properties panel
/// (below the bar).
fn field_at(h: &H, label: &str, panel: bool) -> Pos2 {
    h.query_all_by_role_and_label(Role::SpinButton, label)
        .find(|node| !panel || node.rect().min.y > 100.0)
        .unwrap_or_else(|| panic!("the {label} field (panel: {panel})"))
        .rect()
        .center()
}

/// Whether a text field has the caret.
fn caret(h: &H) -> bool {
    h.ctx.text_edit_focused() || h.query_all_by_role(Role::SpinButton).any(|node| node.is_focused())
}

/// Selects all in the focused field and types `text`.
fn type_over(h: &mut H, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text(text.into()));
    h.run_steps(2);
}

/// What a person does to set a value in Properties: click the field, select all, type `text`, press Tab. Without a
/// caret the select-all and the digits would be the tools' and menus' keys, so only the Tab is pressed then.
fn type_in_panel(h: &mut H, label: &str, text: &str) {
    let at = field_at(h, label, true);
    click(h, at);
    if caret(h) {
        type_over(h, text);
    }
    h.key_press(Key::Tab);
    h.run_steps(4);
}

/// Clicks the panel's W under the open box, which makes the fields hold Enter.
fn hold(h: &mut H) -> Pos2 {
    let at = field_at(h, "Width", true);
    click(h, at);
    assert!(h.state().properties_transform_holds_enter, "a click in the fields holds Enter");
    at
}

/// The toggle in the header of the panel's Transform section.
fn toggle(h: &H) -> egui_kittest::Node<'_> {
    h.query_all_by_role_and_label(Role::Button, "Transform").find(|node| node.rect().min.y > 100.0).expect("the Transform section's toggle")
}

/// Whether the Transform section shows its fields. "X position" is that section's alone: a live shape's own section
/// below carries a Width field too.
fn section_open(h: &H) -> bool {
    h.query_all_by_role_and_label(Role::SpinButton, "X position").any(|node| node.rect().min.y > 100.0)
}

/// Sets the options bar's W and H to `percent`, each ended with Tab.
fn scale_in_bar(h: &mut H, percent: &str) {
    for label in ["Width", "Height"] {
        let at = field_at(h, label, false);
        click(h, at);
        assert!(caret(h), "a click puts the caret in the bar's {label}");
        type_over(h, percent);
        h.key_press(Key::Tab);
        h.run_steps(4);
    }
}

/// The Properties panel's W, H, X and Y: each value and whether it is greyed.
fn panel(h: &H) -> [(f64, bool); 4] {
    FIELDS.map(|label| {
        let node = h
            .query_all_by_role_and_label(Role::SpinButton, label)
            .find(|node| node.rect().min.y > 100.0)
            .unwrap_or_else(|| panic!("Properties shows no {label} field"));
        let n = node.accesskit_node();
        (n.value().and_then(|value| number(&value)).unwrap_or(f64::NAN), n.is_disabled())
    })
}

/// The number at the start of a shown value ("150 px").
fn number(text: &str) -> Option<f64> {
    let text = text.trim().replace('−', "-").replace(',', "");
    let end = text.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(text.len());
    text.get(..end)?.parse().ok()
}

/// The open box's corners.
fn quad(h: &H) -> [[f64; 2]; 4] {
    h.state().ui.transform.as_ref().expect("the box is open").session.quad().map(|p| [p.x, p.y])
}

/// History's entries, oldest first, the current one last.
fn history(h: &H) -> Vec<String> {
    h.state().session.active().unwrap().history.entries()
}

/// The active layer as it is now.
fn layer(h: &H) -> photocraft_doc::Layer {
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().clone()
}

/// The active layer's pixel bounds: [x0, y0, x1, y1].
fn bounds(h: &H) -> [i32; 4] {
    let b = layer(h).surface().map(|s| s.content_bounds()).expect("the layer has pixels");
    [b.x0, b.y0, b.x1, b.y1]
}

/// Waits for an apply that runs as a job.
fn settle(h: &mut H) {
    for _ in 0..200 {
        h.run_steps(1);
        if !is_open(h) && crate::transform_tool::committing(h.state()).is_none() {
            break;
        }
    }
    h.run_steps(4);
}

/// The issue's steps: Ctrl+T on the 200 × 150 layer, W and H 125 % in the options bar, then 400 typed into each of the
/// panel's fields and Tab. Nothing changes under the box: no step, the layer and the box as they were. A click on the
/// canvas then gives Enter back to the box (#18645), and it applies as one "Free Transform" step: 250 × 188 at 75, 81.
#[test]
fn values_typed_in_properties_under_the_box_change_nothing_and_enter_on_the_canvas_applies_the_box_once() {
    let mut h = harness(Kind::Pixels);
    let (before, steps) = (layer(&h), history(&h));
    open(&mut h);
    scale_in_bar(&mut h, "125");
    let boxed = quad(&h);
    for label in FIELDS {
        type_in_panel(&mut h, label, "400");
        assert_eq!(history(&h), steps, "{label}: no step under the open box");
        assert!(layer(&h) == before, "{label}: the layer under the box is as it was");
        assert!(is_open(&h), "{label}: the box stays open");
        assert_eq!(quad(&h), boxed, "{label}: the box is as it was");
    }
    let inside = crate::canvas::testing::to_screen(h.state(), [200.0, 175.0]);
    click(&mut h, inside);
    assert!(is_open(&h), "a click inside the box commits nothing");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert!(!is_open(&h), "Enter applies the box");
    let after = history(&h);
    assert_eq!(after.len(), steps.len() + 1, "one step: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Free Transform"));
    assert_eq!(bounds(&h), [75, 81, 325, 269], "the box's result: 250 × 188 at 75, 81");
}

/// Clicking a Properties Transform field while a transform box is open puts no caret there and keeps Enter in the panel:
/// pressing it once or twice does not commit the box, and one Escape still cancels with no step (#18645).
#[test]
fn enter_after_clicking_a_properties_transform_field_does_not_commit_and_escape_cancels() {
    let mut h = harness(Kind::Pixels);
    let (before, steps) = (layer(&h), history(&h));
    open(&mut h);
    scale_in_bar(&mut h, "125");
    for label in FIELDS {
        let at = field_at(&h, label, true);
        click(&mut h, at);
        assert!(!caret(&h), "{label}: no caret in the panel under the box");
        for press in 1..=2 {
            h.key_press(Key::Enter);
            h.run_steps(4);
            assert!(is_open(&h), "{label}: Enter #{press} must not commit the transform");
        }
    }
    assert_eq!(history(&h), steps, "Enter adds no step");
    h.key_press(Key::Escape);
    h.run_steps(6);
    assert!(!is_open(&h), "Escape after Enter cancels the transform");
    assert_eq!(history(&h), steps, "Escape adds no step");
    assert!(layer(&h) == before, "the layer is exactly as before Ctrl+T");
}

/// On a live shape the panel's Transform fields are greyed while the box is open, with their values kept, and enabled
/// again after Cancel and after Done. The section's header toggle stays enabled and still closes the section
/// (CodeRabbit on #18639).
#[test]
fn a_live_shapes_transform_fields_but_not_their_header_are_greyed_while_the_box_is_open() {
    let mut h = harness(Kind::Shape);
    let own = panel(&h);
    assert!(own.iter().all(|(_, greyed)| !greyed), "editable without a box: {own:?}");
    assert_eq!(own.map(|(v, _)| v), [200.0, 150.0, 300.0, 350.0], "the rectangle's own numbers");
    for done in [false, true] {
        open(&mut h);
        let boxed = panel(&h);
        assert!(boxed.iter().all(|(_, greyed)| *greyed), "greyed while the box is open: {boxed:?}");
        assert_eq!(boxed.map(|(v, _)| v), own.map(|(v, _)| v), "the values stay");
        if done {
            crate::transform_tool::commit(h.state_mut());
            settle(&mut h);
        } else {
            crate::transform_tool::cancel(h.state_mut());
            h.run_steps(4);
        }
        assert!(!is_open(&h));
        assert!(panel(&h).iter().all(|(_, greyed)| !greyed), "enabled again after {}", if done { "Done" } else { "Cancel" });
    }
    open(&mut h);
    assert!(!toggle(&h).accesskit_node().is_disabled(), "the header toggle stays enabled");
    toggle(&h).click();
    h.run_steps(4);
    assert!(!section_open(&h), "the toggle closed the section");
    assert!(is_open(&h), "the box stays open");
}

/// Outside a transform the panel's fields work as before: W resizes the layer and X moves it, one step each, by Enter
/// and by Tab. A caret the panel holds when a box opens goes, so one Escape cancels the box, and the fields edit again
/// after it.
#[test]
fn without_a_box_the_panel_edits_the_layer() {
    let mut h = harness(Kind::Pixels);
    let steps = history(&h).len();
    let width = field_at(&h, "Width", true);
    click(&mut h, width);
    assert!(caret(&h), "without a box a click puts the caret in the panel's W");
    type_over(&mut h, "400");
    h.key_press(Key::Enter);
    h.run_steps(6);
    assert_eq!(bounds(&h), [100, 100, 500, 400], "W 400, linked: 400 × 300 from the top left");
    assert_eq!(history(&h).len(), steps + 1);
    type_in_panel(&mut h, "X position", "50");
    assert_eq!(bounds(&h)[0], 50, "X 50 moves the layer");
    assert_eq!(history(&h).len(), steps + 2);

    click(&mut h, width);
    assert!(caret(&h), "the caret is in the panel's W");
    open(&mut h);
    assert!(!caret(&h), "the box takes the caret from the panel");
    h.key_press(Key::Escape);
    h.run_steps(6);
    assert!(!is_open(&h), "one Escape cancels the transform");
    assert_eq!(history(&h).len(), steps + 2, "no step for the cancelled box");

    type_in_panel(&mut h, "Height", "150");
    assert_eq!(history(&h).len(), steps + 3, "the panel edits again after the box closed");
}

/// The section's header toggle can take keyboard focus while the box is open: only the number fields give theirs up, so
/// a keyboard user who reaches the toggle can still open and close the section. A section the user closed stays closed
/// while a box is open and after it closes: it is the same one with or without a box.
#[test]
fn the_transform_headers_toggle_takes_focus_under_the_box_and_a_closed_section_stays_closed() {
    let mut h = harness(Kind::Pixels);
    open(&mut h);
    let at = field_at(&h, "Width", true);
    click(&mut h, at);
    assert!(!caret(&h), "the fields take no caret");
    toggle(&h).focus();
    h.run_steps(4);
    assert!(toggle(&h).is_focused(), "the toggle takes focus under the box");
    assert!(is_open(&h), "the box stays open");
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);

    assert!(section_open(&h), "the section starts open");
    toggle(&h).click();
    h.run_steps(4);
    assert!(!section_open(&h), "closed by its toggle");
    open(&mut h);
    assert!(!section_open(&h), "still closed under the box");
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    assert!(!section_open(&h), "still closed after the box");
}

/// The panel moves while the section and the panel replay at their new place: the rect that decides which click holds
/// Enter follows the fields, so a click where they were does not hold it (#18645).
#[test]
fn the_transform_fields_rect_follows_the_panel_when_it_moves() {
    use craft::behavior::dock::Action;
    let mut h = window(Kind::Pixels, false);
    open(&mut h);
    let width = |h: &H| field_at(h, "Width", true);
    let (before, old) = (width(&h), h.state().properties_transform_rect.expect("the fields show").1);
    assert!(old.expand(1.0).contains(egui::pos2(before.x, before.y)), "the rect holds the fields");
    crate::panel_docking::apply(h.state_mut(), vec![Action::set_minimized("color".to_owned(), true)]).unwrap();
    h.run_steps(6);
    let after = width(&h);
    assert!((after.y - before.y).abs() > 1.0, "the minimized Color panel moves the Properties fields");
    let (_, rect, _) = h.state().properties_transform_rect.expect("the fields still show");
    assert!(rect.expand(1.0).contains(egui::pos2(after.x, after.y)), "the rect holds the fields where they are now");
    assert!(!rect.expand(1.0).contains(egui::pos2(before.x, before.y)), "and not where they were");
    click(&mut h, before);
    assert!(!h.state().properties_transform_holds_enter, "a click where the fields were holds nothing");
}

/// The panel's body scrolls: the part of the fields scrolled out of sight takes no click, so a click on what shows in
/// its place does not hold Enter (#18645).
#[test]
fn a_click_where_scrolled_out_transform_fields_would_be_holds_nothing() {
    let mut h = harness(Kind::Pixels);
    h.set_size(vec2(1400.0, 320.0));
    h.run_steps(4);
    open(&mut h);
    let rect = |h: &H| h.state().properties_transform_rect.expect("the fields show").1;
    let whole = rect(&h);
    h.hover_at(whole.center());
    h.run_steps(1);
    const SCROLL_STEPS: usize = 4;
    // The section's header scrolls out first: scroll on until the panel cuts the fields.
    for _ in 0..20 {
        h.event(Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -10.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        });
        h.run_steps(SCROLL_STEPS);
        if rect(&h).height() < whole.height() - 4.0 {
            break;
        }
    }
    let shown = rect(&h);
    assert!(shown.is_positive() && shown.height() < whole.height() - 4.0, "part of the fields is scrolled out: {whole:?} -> {shown:?}");
    // The hidden part stands above the shown one, over the panel's header.
    click(&mut h, egui::pos2(shown.center().x, shown.min.y - 4.0));
    assert!(!h.state().properties_transform_holds_enter, "a click above the shown part holds nothing");
}

/// What ends the hold a click in the fields has on Enter, so that Enter applies the box again (#18645). One window goes
/// through all of it, with a new box and a new click for each.
#[test]
fn leaving_the_fields_gives_enter_back_to_the_box() {
    let mut h = harness(Kind::Pixels);

    // A right click away from the fields ends the hold as a click does; one on them keeps it.
    open(&mut h);
    let at = hold(&mut h);
    let right_click = |h: &mut H, at: Pos2| {
        h.hover_at(at);
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
        h.state().properties_transform_holds_enter
    };
    assert!(right_click(&mut h, at), "on the fields Enter stays held");
    let header = egui::pos2(at.x, h.state().properties_transform_rect.expect("the fields show").1.min.y - 12.0);
    assert!(!right_click(&mut h, header), "a right click on the section's header ends the hold");

    // A box opened in the frame that ended the one before it starts without that one's hold.
    hold(&mut h);
    crate::transform_tool::cancel(h.state_mut());
    open(&mut h);
    h.key_press(Key::Enter);
    settle(&mut h);
    assert!(!is_open(&h), "Enter applies the new box");

    // A screen reader's click on the bar's commit button applies the box: the hold is on the key, not on the button.
    open(&mut h);
    hold(&mut h);
    h.get_by_role_and_label(Role::Button, "Commit transform").click_accesskit();
    settle(&mut h);
    assert!(!is_open(&h), "the commit button applies the box");

    // Shift+Tab hides the panels without a change of their layout.
    open(&mut h);
    hold(&mut h);
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(4);
    assert!(crate::view_cmds::chrome_hiding(h.state()), "Shift+Tab hides the panels");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert!(!is_open(&h), "Enter applies the box with the panel hidden");
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(4);
    assert!(!crate::view_cmds::chrome_hiding(h.state()), "Shift+Tab shows the panels again");

    // Shift+Tab leaves the fields at the end of its pass: an Enter after it in the same batch of events gets the box. A
    // plain Tab stays in the panel (#25387).
    open(&mut h);
    hold(&mut h);
    for (key, modifiers) in [(Key::Tab, Modifiers::SHIFT), (Key::Enter, Modifiers::NONE)] {
        for pressed in [true, false] {
            h.event(Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers });
        }
    }
    settle(&mut h);
    assert!(!is_open(&h), "the Enter that follows the Shift+Tab applies the box");
}
