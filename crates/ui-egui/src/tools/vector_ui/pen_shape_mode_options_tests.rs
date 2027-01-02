//! #12907: the Pen (and Freeform / Curvature Pen) Shape-mode options bar shows Fill and Stroke
//! swatches with the shape tools' popups, stroke width and type, W / H, and Align Edges, in the
//! reference's order: Fill: swatch, Stroke: swatch, width, type, W:, H:, Align Edges (on).
//! W and H read 0 px with no shape and the live size of the shape being drawn (200 x 200 for a
//! 200 x 200 triangle); a one-anchor or a flat (line) draft keeps 0 px on its flat axis, and a
//! Freeform Pen trace still under the pointer is measured from that tool's own outline points. The
//! not-measured cases (the stroke default, typing into W / H) keep today's behaviour.

use egui::Modifiers;
use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::{LayerContent, ShapeLayer};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// The options bar of `tool` (the bar follows `app.ui.tool`) on a 400 x 300 RGB document,
/// with the dialogs the chip popups open drawn as the app draws them.
fn bar(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    app.sync_views(); // the Pen tools' own stroke comes with the tool
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1800.0, 700.0)).with_step_dt(0.25).with_context(ctx).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::screen_picker::tick(app, ui.ctx());
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            let tool = app.ui.tool;
            ui.horizontal(|ui| super::options_bar(app, ui, tool));
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// The Pen options bar switched to Shape mode through its mode dropdown.
fn shape_bar() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = bar(Tool::Pen);
    pick_mode(&mut h, "Shape");
    h
}

/// The Pen-family mode dropdown: the one showing a Pen mode.
fn dropdown<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>) -> egui_kittest::Node<'a> {
    let modes = ["Shape", "Path"];
    h.query_all_by_role(Role::ComboBox).find(|n| n.value().is_some_and(|v| modes.contains(&v.as_str()))).expect("the mode dropdown")
}

/// Clicks the mode dropdown and picks its `entry`, as a hand does.
fn pick_mode(h: &mut Harness<'static, Box<PhotocraftApp>>, entry: &str) {
    let at = dropdown(h).rect().center();
    crate::layers_panel_nodes::click(h, at, Modifiers::NONE);
    h.get_by_role_and_label(Role::ListBoxOption, entry).click();
    h.run_steps(2);
}

/// The chip of the paint named `label` (a colour well, as in the shape tools' bar).
fn chip<'h>(h: &'h Harness<'static, Box<PhotocraftApp>>, label: &'h str) -> egui_kittest::Node<'h> {
    h.get_by_role_and_label(Role::ColorWell, label)
}

/// Opens the chip `label` and picks its kind button `kind` ("No Color", "Solid").
fn pick_kind(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str, kind: &str) {
    chip(h, label).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::RadioButton, kind).click();
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
}

/// Clicks the popover's swatch named `name` (a list item "<name>, <hex>" in the Swatches list).
/// The list is the Solid paint's, and a group's rows show once its header is open.
fn click_swatch(h: &mut Harness<'static, Box<PhotocraftApp>>, name: &str) {
    let prefix = format!("{name}, #");
    let found = |h: &Harness<'static, Box<PhotocraftApp>>| {
        h.query_all_by_role(Role::ListItem).any(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.starts_with(&prefix)))
    };
    if !found(h) {
        let group = name.split(' ').next().unwrap_or(name);
        if h.query_by_role_and_label(Role::Button, group).is_none() {
            h.get_by_role_and_label(Role::RadioButton, "Solid").click();
            h.run_steps(2);
        }
        if !found(h) {
            h.get_by_role_and_label(Role::Button, group).click();
            h.run_steps(2);
        }
    }
    h.query_all_by_role(Role::ListItem)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.starts_with(&prefix)))
        .unwrap_or_else(|| panic!("the swatch {name}"))
        .click();
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
}

/// The SpinButton field labelled `label`.
fn field<'h>(h: &'h Harness<'static, Box<PhotocraftApp>>, label: &'h str) -> egui_kittest::Node<'h> {
    h.get_by_role_and_label(Role::SpinButton, label)
}

/// The number the field labelled `label` shows: its accessible value without the unit after it ("200 px" reads
/// "200").
fn field_text(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> String {
    let value = field(h, label).value().unwrap_or_else(|| panic!("the {label} field shows a value"));
    value.split(' ').next().unwrap_or_default().to_owned()
}

/// The number the view field labelled `label` shows, as a `f64` for the cases whose size comes
/// back through the document's screen mapping and is not a round integer. The parse is deliberately
/// dot-based: the harness runs with the built-in (en) locale, so the field shows `0.5`; a locale
/// switch in the framework would show `0,5` and this would need a locale pin, not a new parser.
fn field_number(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> f64 {
    let shown = field_text(h, label);
    shown.parse().unwrap_or_else(|e| panic!("the {label} field shows a number, not {shown:?} ({e})"))
}

/// Clicks a closed square with the Pen: four corners and the click back on the first anchor.
fn square(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let app = h.state_mut();
    for (x, y) in [(20.0, 20.0), (220.0, 20.0), (220.0, 220.0), (20.0, 220.0)] {
        testing::click(app, [x, y], Modifiers::NONE);
    }
    testing::click(app, [20.5, 20.5], Modifiers::NONE); // close
    h.run_steps(3);
}

/// The document's only shape layer; panics unless there is exactly one.
fn the_shape(h: &Harness<'static, Box<PhotocraftApp>>) -> ShapeLayer {
    let st = h.state().session.active().unwrap();
    let shapes: Vec<&ShapeLayer> = st
        .doc
        .walk()
        .iter()
        .filter_map(|(_, _, l)| match &l.content {
            LayerContent::Shape(sh) => Some(sh),
            _ => None,
        })
        .collect();
    assert_eq!(shapes.len(), 1, "exactly one shape layer");
    shapes[0].clone()
}

fn color_of(f: &photocraft_doc::Fill) -> [f32; 4] {
    let photocraft_doc::Fill::Solid(c) = f else { panic!("a solid fill") };
    let [r, g, b] = c.to_rgb();
    [r, g, b, c.alpha]
}

// ---------------------------------------------------------------------------------------------
// Done when 1, 2 and 3 together: the measured row of the Shape-mode bar

/// The measured row: Fill swatch, Stroke swatch, stroke width, stroke type, W, H, Align Edges —
/// all present and left to right in that order.
#[test]
fn shape_mode_bar_shows_fill_stroke_wh_and_align_edges_in_measured_order() {
    let h = shape_bar();
    let fill = chip(&h, "Fill:").rect();
    let stroke = chip(&h, "Stroke:").rect();
    let width = field(&h, "Stroke width").rect();
    let style = h.get_by_role_and_label(Role::Button, "Stroke style").rect();
    let w = field(&h, "W:").rect();
    let hh = field(&h, "H:").rect();
    let align = h.get_by_label("Align Edges");
    assert!(!align.accesskit_node().is_disabled(), "Align Edges is enabled in Shape mode");
    assert_eq!(align.accesskit_node().toggled(), Some(Toggled::True), "Align Edges is on in Shape mode");
    let left = [fill, stroke, width, style, w, hh, align.rect()];
    for pair in left.windows(2) {
        assert!(pair[0].min.x < pair[1].min.x, "the row order puts {:?} left of {:?}", pair[0], pair[1]);
    }
}

// ---------------------------------------------------------------------------------------------
// Done when 1: a fill picked in the Pen bar paints the next Pen shape, whatever the foreground

/// The reference (#12907): with the foreground set to #3366CC, a fill picked in the Pen bar's Fill
/// swatch fills the next Pen shape; the foreground colour does not win.
#[test]
fn a_fill_picked_in_the_pen_bar_paints_the_next_pen_shape() {
    let mut h = shape_bar();
    h.state_mut().run("tools.setColors", json!({"foreground": [0.2, 0.4, 0.8, 1.0]})).unwrap();
    h.run_steps(2);
    chip(&h, "Fill:").click();
    h.run_steps(4);
    click_swatch(&mut h, "RGB Green");
    square(&mut h);
    let sh = the_shape(&h);
    assert_eq!(sh.fill.as_ref().map(color_of), Some([0.0, 1.0, 0.0, 1.0]), "the picked swatch fills the Pen shape");
}

/// No Color in the Fill swatch leaves the next Pen shape unfilled.
#[test]
fn no_colour_in_the_pen_fill_swatch_leaves_the_next_pen_shape_unfilled() {
    let mut h = shape_bar();
    pick_kind(&mut h, "Fill:", "No Color");
    square(&mut h);
    assert!(the_shape(&h).fill.is_none(), "No Color: the Pen shape has no fill");
}

/// The Pen bar with a rectangle shape layer selected: red fill, blue 20 px stroke, 200 x 100 px,
/// while the tool's own defaults for the next shape are a 36 px red stroke.
fn bar_with_selected_shape() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = shape_bar();
    let app = h.state_mut();
    app.ui.tool_options.stroke_width = 36.0;
    app.ui.tool_options.shape_stroke_color = [1.0, 0.0, 0.0, 1.0];
    app.run("shape.create", json!({"kind": "rect", "rect": [20, 20, 200, 100], "fill": "#ff0000", "stroke": {"width": 20, "color": "#0000ff"}})).unwrap();
    h.run_steps(2);
    h
}

/// #26846, measured: with a shape layer selected the Pen's Shape-mode bar shows that layer's
/// stroke width and size, the values the Properties panel shows, not the next shape's defaults.
#[test]
fn the_pen_bar_shows_the_selected_shape_layers_stroke_and_size() {
    let h = bar_with_selected_shape();
    assert_eq!(field_text(&h, "Stroke width"), "20", "the layer's stroke width, not the tool's 36 px");
    assert_eq!((field_number(&h, "W:"), field_number(&h, "H:")), (200.0, 100.0), "the layer's size");
}

/// #26846, measured: a Fill pick in the Pen bar changes the selected shape layer's fill at once,
/// as the Shape tools' bar does; the pick still sets the next shape's fill.
#[test]
fn a_pen_bar_pick_edits_the_selected_shape_layer() {
    let mut h = bar_with_selected_shape();
    let before = h.state().session.active().unwrap().history.past_len();
    chip(&h, "Fill:").click();
    h.run_steps(4);
    click_swatch(&mut h, "RGB Green");
    let app = h.state();
    assert_eq!(color_of(the_shape(&h).fill.as_ref().expect("a fill")), [0.0, 1.0, 0.0, 1.0], "the selected layer takes the picked fill");
    assert!(app.session.active().unwrap().history.past_len() > before, "the edit is a History step");
    assert_eq!(app.ui.tool_options.shape_fill_color, [0.0, 1.0, 0.0, 1.0], "the pick also sets the next shape's fill");
    assert_eq!(app.session.tools.foreground, [0.0, 0.0, 0.0, 1.0], "the foreground is left alone (#6695)");
}

/// #26846: a stroke width typed into the Pen bar changes the selected layer's stroke.
#[test]
fn a_pen_bar_stroke_width_edits_the_selected_shape_layer() {
    let mut h = bar_with_selected_shape();
    field(&h, "Stroke width").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("5".into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(the_shape(&h).stroke.expect("the layer keeps its stroke").width, 5.0, "the layer takes the typed width");
}

/// #26846 review: a locked selected layer refuses a Pen-bar edit, and the next shape's paint and
/// stroke stay as they were, as with the full Color Picker.
#[test]
fn a_locked_selected_layer_leaves_the_pen_bar_defaults_alone() {
    let mut h = bar_with_selected_shape();
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    h.run_steps(2);
    let options = h.state().ui.tool_options.clone();
    chip(&h, "Fill:").click();
    h.run_steps(4);
    click_swatch(&mut h, "RGB Green");
    field(&h, "Stroke width").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("5".into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let sh = the_shape(&h);
    assert_eq!(color_of(sh.fill.as_ref().expect("a fill")), [1.0, 0.0, 0.0, 1.0], "the locked layer keeps its fill");
    assert_eq!(sh.stroke.expect("a stroke").width, 20.0, "the locked layer keeps its width");
    let o = &h.state().ui.tool_options;
    assert_eq!((o.shape_fill_color, o.stroke_width), (options.shape_fill_color, options.stroke_width), "the next shape's defaults are unchanged");
}

// ---------------------------------------------------------------------------------------------
// Done when 2: W and H show 0 px with no shape and the live size while drawing

/// The measured 200 x 200: W and H read 0 before the first click and the triangle's live size while it is being
/// drawn. One anchor and a flat line stay at 0 px on their flat axis, not at a negative or missing number.
#[test]
fn w_and_h_show_zero_for_no_shape_and_the_live_size_while_drawing() {
    let mut h = shape_bar();
    let shown = |h: &Harness<'static, Box<PhotocraftApp>>| [field_text(h, "W:"), field_text(h, "H:")];
    assert_eq!(shown(&h), ["0", "0"], "no shape");
    for (at, want) in [([20.0, 20.0], ["0", "0"]), ([220.0, 20.0], ["200", "0"]), ([120.0, 220.0], ["200", "200"])] {
        testing::click(h.state_mut(), at, Modifiers::NONE);
        h.run_steps(2);
        assert_eq!(shown(&h), want, "after the click at {at:?}");
    }
}

/// #33438: a curved shape's sizes are those of its curve, here the pixels it fills, not of the handles that reach
/// past it: in the bar while it is drawn and once it is a layer, and in Properties for the layer and its component.
#[test]
fn a_curved_shape_is_measured_along_its_curve() {
    let mut h = bar(Tool::CurvaturePen);
    pick_mode(&mut h, "Shape");
    for at in [[200.0, 70.0], [300.0, 120.0], [240.0, 230.0]] {
        testing::click(h.state_mut(), at, Modifiers::NONE);
    }
    h.run_steps(2);
    let drawn = super::pen_path(h.state().ui.pen.as_ref().expect("still being drawn"));
    let ((x0, _, x1, _), width) = (drawn.control_bounds().unwrap(), field_number(&h, "W:"));
    assert!(width < x1 - x0 - 1.0, "the open curve reads {width}, its handles span {}", x1 - x0);

    testing::click(h.state_mut(), [200.0, 70.0], Modifiers::NONE); // close
    h.run_steps(3);
    let shown = [field_number(&h, "W:"), field_number(&h, "H:")];
    let app = h.state_mut();
    let st = app.session.active().unwrap();
    let id = st.active_layer.unwrap();
    let filled = photocraft_compose::bounds::content_bounds(st.doc.layer(id).unwrap().surface().unwrap());
    let filled = [filled.x0, filled.y0, filled.x1, filled.y1].map(f64::from);
    let frame = crate::layer_props_ui::current_frame(app, id).unwrap();
    assert!(frame.iter().zip(filled).all(|(a, b)| (a - b).abs() <= 1.0), "Properties reads {frame:?}, the shape fills {filled:?}");
    let [x0, y0, x1, y1] = frame;
    assert!((shown[0] - (x1 - x0)).abs() < 1.0 && (shown[1] - (y1 - y0)).abs() < 1.0, "the bar reads {shown:?}, Properties {frame:?}");

    // What a typed W runs: the curve, not its handles, gets the size.
    app.run("edit.transform", json!({"layer": id.0, "rect": frame, "quad": [[x0, y0], [x0 + 50.0, y0], [x0 + 50.0, y1], [x0, y1]]})).unwrap();
    let narrow = crate::layer_props_ui::current_frame(app, id).unwrap();
    assert!(narrow.iter().zip([x0, y0, x0 + 50.0, y1]).all(|(a, b)| (a - b).abs() < 0.01), "50 px wide from {frame:?}: {narrow:?}");
    app.ui.tool = Tool::PathSelection;
    testing::click(app, [x0 + 25.0, 150.0], Modifiers::NONE);
    assert_eq!(crate::layer_props_ui::component_box(app), Some(narrow), "its component reads the same");
}

/// A Freeform Pen trace that is still under the pointer (#12907 review): while a trace is being
/// dragged its points live in the Freeform tool's own outline draft, and the shared pen draft holds
/// nothing until the pass ends, so the row measures the trace being drawn. The number itself is not
/// a measured case (the issue's measured live size is the click-drawn 200 x 200 triangle above, and
/// a freehand run has no reference number), so this pins the one thing the row must do here: follow
/// the trace instead of reading 0 px while it is still under the pointer.
#[test]
fn w_and_h_follow_a_freeform_trace_still_under_the_pointer() {
    let mut h = bar(Tool::FreeformPen);
    pick_mode(&mut h, "Shape");
    assert_eq!(field_number(&h, "W:"), 0.0, "no trace: 0 px");
    assert_eq!(field_number(&h, "H:"), 0.0, "no trace: 0 px");
    let app = h.state_mut();
    testing::press(app, [20.0, 20.0], Modifiers::NONE);
    for at in [[120.0, 20.0], [220.0, 20.0], [220.0, 120.0], [220.0, 220.0]] {
        testing::move_to(app, at, Modifiers::NONE);
    }
    assert!(app.canvas_tools.vector.freeform.draft.is_open(), "the trace is still being dragged");
    assert!(app.ui.pen.is_none(), "and the shared pen draft holds nothing yet");
    h.run_steps(2);
    assert!((field_number(&h, "W:") - 200.0).abs() < 1.0, "the trace in progress is 200 px wide, not 0");
    assert!((field_number(&h, "H:") - 200.0).abs() < 1.0, "the trace in progress is 200 px tall, not 0");
}

// ---------------------------------------------------------------------------------------------
// Done when 3: Align Edges on in Shape mode, greyed in Path mode

/// The checkbox is on and toggles in Shape mode; Path mode has no Fill / Stroke swatch, no W / H,
/// and its Align Edges is greyed rather than hidden (main's #11756 model; the issue allows
/// "absent or greyed").
#[test]
fn align_edges_is_on_in_shape_mode_and_greyed_in_path_mode() {
    let mut h = shape_bar();
    h.get_by_label("Align Edges").click();
    h.run_steps(3);
    assert!(!h.state().ui.tool_options.align_edges, "clicking toggles the option");
    assert_eq!(h.get_by_label("Align Edges").accesskit_node().toggled(), Some(Toggled::False));
    pick_mode(&mut h, "Path");
    assert!(h.query_by_label("Align Edges").is_some_and(|n| n.accesskit_node().is_disabled()), "Path mode: Align Edges greyed");
    assert!(h.query_by_role_and_label(Role::ColorWell, "Fill:").is_none(), "Path mode: no Fill swatch");
    assert!(h.query_by_role_and_label(Role::ColorWell, "Stroke:").is_none(), "Path mode: no Stroke swatch");
    assert!(h.query_by_label("W:").is_none(), "Path mode: no W");
    assert!(h.query_by_label("H:").is_none(), "Path mode: no H");
}

// ---------------------------------------------------------------------------------------------
// Done when 4: the stroke stays as it is today (not measured until the default is settled)

/// The Pen's stroke width field still starts at 0 px and its edit still reaches the tool options; the
/// Stroke style button is still there. The shape tools' 1 px default (#31020) is not taken.
#[test]
fn the_stroke_width_and_type_stay_as_they_are_today() {
    assert_eq!(bar(Tool::Rectangle).state().ui.tool_options.stroke_width, 1.0, "the shape tools' own default");
    let mut h = shape_bar();
    assert_eq!(h.state().ui.tool_options.stroke_width, 0.0, "the bar opens without changing the width");
    assert_eq!(field_text(&h, "Stroke width"), "0", "the width field reads 0 px");
    field(&h, "Stroke width").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("5".into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().ui.tool_options.stroke_width, 5.0, "the width field still edits the tool option");
    assert!(h.query_by_role_and_label(Role::Button, "Stroke style").is_some(), "the stroke type button stays");
}

/// #35685: in Pen tool Shape mode, clicking the Fill popover's Eyedropper button starts a screen
/// pick, invalidates the memoized options bar version when it starts and completes, and applies the
/// sampled colour to the next Pen shape (and to a selected shape layer).
#[test]
fn pen_shape_mode_fill_eyedropper_samples_and_moves_options_bar_version() {
    use craft::theme::Srgba;

    let mut h = shape_bar();
    h.state_mut().services.screen_capture =
        Some(std::sync::Arc::new(|| Box::new(craft::color_ui::ui::StillCapture::color(Srgba::rgb(1.0, 136.0 / 255.0, 0.0)))));
    let version_before = crate::panels::region_versions::options_bar(h.state());
    chip(&h, "Fill:").click();
    h.run_steps(3);
    h.get_by_label("Sample color from the screen").click();
    h.run_steps(1);
    let version_during = crate::panels::region_versions::options_bar(h.state());
    assert_ne!(version_during, version_before, "starting a screen pick moves the options bar version");
    h.run_steps(6);
    let [r, g, b, _] = h.state().ui.tool_options.shape_fill_color;
    assert!((r - 1.0).abs() < 0.01 && (g - 136.0 / 255.0).abs() < 0.01 && b < 0.01, "sampled orange becomes the Pen fill default, got {r} {g} {b}");
    square(&mut h);
    let [sr, sg, sb, _] = color_of(the_shape(&h).fill.as_ref().expect("the Pen shape has a fill"));
    assert!((sr - 1.0).abs() < 0.01 && (sg - 136.0 / 255.0).abs() < 0.01 && sb < 0.01, "the next Pen shape uses the sampled orange, got {sr} {sg} {sb}");
}

/// #35685: when a screen pick finishes in `screen_picker::tick`, the options bar, Properties and
/// Gradient Editor panel versions all advance so `AppShell` re-runs them to consume the sampled colour.
#[test]
fn screen_picker_completion_advances_options_bar_and_properties_versions() {
    use craft::color_ui::ui::ScreenPickGesture;
    use craft::theme::Srgba;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.ui.tool = Tool::Pen;
    app.ui.tool_options.vector_mode = craft::draw::ui::shape::VectorMode::Shape;
    app.services.screen_capture = Some(std::sync::Arc::new(|| Box::new(craft::color_ui::ui::StillCapture::color(Srgba::rgb(0.25, 0.5, 0.75)))));
    let ctx = app.ctx().clone();
    let bar_before = crate::panels::region_versions::options_bar(&app);
    let props_before = crate::panels::region_versions::panel(&app, "properties");
    let grad_before = crate::panels::region_versions::panel(&app, "gradientEditor");
    let canvas_before = crate::panels::region_versions::canvas(&app);

    crate::screen_picker::hold(&mut app, &ctx, ("pen-bar", craft::draw::ui::shape::ShapePaint::Fill), ScreenPickGesture::Clicked);
    assert!(crate::screen_picker::busy(&app));
    let bar_armed = crate::panels::region_versions::options_bar(&app);
    let props_armed = crate::panels::region_versions::panel(&app, "properties");
    let grad_armed = crate::panels::region_versions::panel(&app, "gradientEditor");
    assert_ne!(bar_armed, bar_before, "starting a pick moves options_bar version");
    assert_ne!(props_armed, props_before, "starting a pick moves properties version");
    assert_ne!(grad_armed, grad_before, "starting a pick moves gradientEditor version");
    let canvas_armed = crate::panels::region_versions::canvas(&app);
    assert_ne!(canvas_armed, canvas_before, "starting a pick moves the canvas version (the task bars' eyedroppers run inside it)");

    // Tick starts the StillCapture and settles its colour in the same pass.
    let still_busy = crate::screen_picker::tick(&mut app, &ctx);
    assert!(!still_busy, "StillCapture settles immediately");
    let bar_done = crate::panels::region_versions::options_bar(&app);
    let props_done = crate::panels::region_versions::panel(&app, "properties");
    let grad_done = crate::panels::region_versions::panel(&app, "gradientEditor");
    assert_ne!(bar_done, bar_armed, "completing a pick moves options_bar version");
    assert_ne!(props_done, props_armed, "completing a pick moves properties version");
    assert_ne!(grad_done, grad_armed, "completing a pick moves gradientEditor version");
    assert_ne!(bar_done, bar_before, "completed options_bar version differs from before the pick");
    assert_ne!(props_done, props_before, "completed properties version differs from before the pick");
    assert_ne!(grad_done, grad_before, "completed gradientEditor version differs from before the pick");
    let canvas_done = crate::panels::region_versions::canvas(&app);
    assert_ne!(canvas_done, canvas_armed, "completing a pick moves the canvas version");
    assert_ne!(canvas_done, canvas_before, "completed canvas version differs from before the pick");
    let taken = crate::screen_picker::take(&mut app, ("pen-bar", craft::draw::ui::shape::ShapePaint::Fill));
    assert!(taken.is_some(), "the completed sample waits for its owner");
}

/// #35685: a held drag on the Fill popover's screen-pick button inside the app window returns the
/// live sample without queueing a committed `take()` or bumping `screen_pick_revision`; only the
/// release inside the window queues the sampled colour once and applies it.
#[test]
fn screen_picker_hold_queues_sample_only_on_in_window_release() {
    use egui::{Color32, ColorImage, Event, PointerButton, ViewportCommand, ViewportId, pos2};

    let mut h = shape_bar();
    chip(&h, "Fill:").click();
    h.run_steps(3);
    let button = h.get_by_label("Sample color from the screen").rect().center();
    let drag_a = button + vec2(40.0, 40.0);
    let drag_b = drag_a + vec2(4.0, 0.0);
    let ctx = h.ctx.clone();
    let size = vec2(1800.0, 700.0);
    let mut time = 10.0;
    let mut step = |app: &mut PhotocraftApp, events: Vec<Event>| {
        time += 0.25;
        let rect = egui::Rect::from_min_size(pos2(0.0, 0.0), size);
        let mut raw = egui::RawInput { screen_rect: Some(rect), time: Some(time), events, ..Default::default() };
        let vp = raw.viewports.entry(ViewportId::ROOT).or_default();
        vp.inner_rect = Some(rect);
        vp.native_pixels_per_point = Some(1.0);
        let mut out = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                crate::screen_picker::tick(app, ui.ctx());
                app.framework.windows.note_main(ui);
                let tool = app.ui.tool;
                ui.horizontal(|ui| super::options_bar(app, ui, tool));
                crate::dialogs::run(app, ui);
            });
        });
        out.textures_delta.clear();
        out
    };

    // Press on the eyedropper button, then drag inside the window to trigger a viewport screenshot.
    let _ = step(
        h.state_mut(),
        vec![Event::PointerMoved(button), Event::PointerButton { pos: button, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }],
    );
    let out = step(h.state_mut(), vec![Event::PointerMoved(drag_a)]);
    let mut completed = false;
    if let Some(vp) = out.viewport_output.get(&ViewportId::ROOT) {
        for cmd in &vp.commands {
            if let ViewportCommand::Screenshot(cb) = cmd {
                cb.clone().complete(std::sync::Arc::new(ColorImage::filled([1800, 700], Color32::from_rgb(20, 180, 90))));
                completed = true;
            }
        }
    }
    assert!(completed, "Held drag inside the window issues a viewport screenshot");

    // Second Held pass: samples the completed frame, but must NOT queue take() or bump revision or edit fill.
    let rev_before = h.state().screen_pick_revision;
    let fill_before = h.state().ui.tool_options.shape_fill_color;
    let _ = step(h.state_mut(), vec![Event::PointerMoved(drag_b)]);
    assert_eq!(h.state().screen_pick_revision, rev_before, "Held drag must not bump screen_pick_revision");
    assert_eq!(h.state().ui.tool_options.shape_fill_color, fill_before, "Held drag must not commit the fill colour");
    assert!(
        crate::screen_picker::take(h.state_mut(), ("pen-bar", craft::draw::ui::shape::ShapePaint::Fill)).is_none(),
        "Held drag must not queue a committed take() sample"
    );

    // Release inside the window: queues the sampled colour once and bumps revision.
    let _ = step(h.state_mut(), vec![Event::PointerButton { pos: drag_b, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    assert_ne!(h.state().screen_pick_revision, rev_before, "Release inside the window bumps screen_pick_revision");
    // Next pass: options_bar takes the queued sample and applies it to the Pen fill colour.
    let _ = step(h.state_mut(), Vec::new());
    let [r, g, b, _] = h.state().ui.tool_options.shape_fill_color;
    assert!(
        (r - 20.0 / 255.0).abs() < 0.01 && (g - 180.0 / 255.0).abs() < 0.01 && (b - 90.0 / 255.0).abs() < 0.01,
        "in-window release applies sampled green, got {r} {g} {b}"
    );
    assert!(crate::screen_picker::take(h.state_mut(), ("pen-bar", craft::draw::ui::shape::ShapePaint::Fill)).is_none(), "queued sample is consumed once");
}

/// #35685: an in-window release queues its sample for the document/layer active at release; if
/// another document becomes active before the owner takes it, the sample is dropped and does not
/// edit the new document's selected shape.
#[test]
fn screen_picker_in_window_release_sample_is_dropped_when_document_changes() {
    use egui::{Color32, ColorImage, Event, PointerButton, ViewportCommand, ViewportId, pos2};

    let mut h = shape_bar();
    // Create a second document B with its own shape layer, then switch back to document A.
    h.state_mut().run("file.new", json!({"width": 200, "height": 150})).unwrap();
    square(&mut h);
    let doc_b_fill_before = color_of(the_shape(&h).fill.as_ref().expect("doc B shape has a fill"));
    assert!(h.state_mut().session.set_active(0));

    chip(&h, "Fill:").click();
    h.run_steps(3);
    let button = h.get_by_label("Sample color from the screen").rect().center();
    let drag_a = button + vec2(40.0, 40.0);
    let ctx = h.ctx.clone();
    let size = vec2(1800.0, 700.0);
    let mut time = 10.0;
    let mut step = |app: &mut PhotocraftApp, events: Vec<Event>| {
        time += 0.25;
        let rect = egui::Rect::from_min_size(pos2(0.0, 0.0), size);
        let mut raw = egui::RawInput { screen_rect: Some(rect), time: Some(time), events, ..Default::default() };
        let vp = raw.viewports.entry(ViewportId::ROOT).or_default();
        vp.inner_rect = Some(rect);
        vp.native_pixels_per_point = Some(1.0);
        let mut out = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                crate::screen_picker::tick(app, ui.ctx());
                app.framework.windows.note_main(ui);
                let tool = app.ui.tool;
                ui.horizontal(|ui| super::options_bar(app, ui, tool));
                crate::dialogs::run(app, ui);
            });
        });
        out.textures_delta.clear();
        out
    };

    // Press, drag inside the window to capture a green frame, then release over document A.
    let _ = step(
        h.state_mut(),
        vec![Event::PointerMoved(button), Event::PointerButton { pos: button, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }],
    );
    let out = step(h.state_mut(), vec![Event::PointerMoved(drag_a)]);
    let mut completed = false;
    if let Some(vp) = out.viewport_output.get(&ViewportId::ROOT) {
        for cmd in &vp.commands {
            if let ViewportCommand::Screenshot(cb) = cmd {
                cb.clone().complete(std::sync::Arc::new(ColorImage::filled([1800, 700], Color32::from_rgb(20, 180, 90))));
                completed = true;
            }
        }
    }
    assert!(completed, "Held drag inside the window issues a viewport screenshot");
    let fill_default_before = h.state().ui.tool_options.shape_fill_color;
    let _ = step(h.state_mut(), vec![Event::PointerButton { pos: drag_a, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);

    // This sequence's release must have queued the green sample for the Fill owner (peeked, not taken).
    let owner = craft::color_ui::ui::ScreenPick::key(("pen-bar", craft::draw::ui::shape::ShapePaint::Fill));
    let (queued_owner, _, queued) = h.state().screen_pick_sample.expect("in-window release queued a sample");
    assert_eq!(queued_owner, owner, "the queued sample belongs to the Fill popover");
    let [r, g, b, _] = queued.to_array();
    assert!(
        (r - 20.0 / 255.0).abs() < 0.01 && (g - 180.0 / 255.0).abs() < 0.01 && (b - 90.0 / 255.0).abs() < 0.01,
        "queued sample is the sampled green, got {r} {g} {b}"
    );

    // Switch to document B before the next pass consumes the queued sample.
    assert!(h.state_mut().session.set_active(1));
    let _ = step(h.state_mut(), Vec::new());

    let doc_b_fill_after = color_of(the_shape(&h).fill.as_ref().expect("doc B shape still has a fill"));
    assert_eq!(doc_b_fill_after, doc_b_fill_before, "in-window sample from doc A must not edit doc B's selected shape");
    assert_eq!(h.state().ui.tool_options.shape_fill_color, fill_default_before, "dropped sample must not update the Pen fill default");
    // Switching back to doc A must not resurrect the dropped sample.
    assert!(h.state_mut().session.set_active(0));
    assert!(
        crate::screen_picker::take(h.state_mut(), ("pen-bar", craft::draw::ui::shape::ShapePaint::Fill)).is_none(),
        "dropped sample stays gone after returning to doc A"
    );
}
