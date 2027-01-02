//! #28934: in Classic gradient a click on the options bar's gradient preview opens the Gradient Editor as a modal,
//! resizable dialog with OK and Cancel, in the whole app. OK stores the gradient in the tool, Cancel and Escape leave
//! it; none adds a history state. The canvas takes no drag while it is open, Smoothness is 100 % and greyed, Save As
//! Preset stays, and a selected gradient fill layer keeps its rows in the Properties panel.

use craft::ui::dialog::StackDialog as _;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt as _;
use photocraft_engine::presets::gradients::StopColor;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The id of the Gradient tool's Gradient Editor dialog.
fn dialog() -> craft::ui::dialog::DialogId {
    craft::ui::dialog::dialog_id("photocraft.gradientTool.gradientEditor")
}

/// The whole app over a 400 x 300 white document, the Gradient tool in Classic gradient with the Method `method`.
fn app_with(method: &str) -> H {
    let method = method.to_owned();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.prefs.edit(|prefs| {
            prefs.tools.enable_flick_panning = false;
            prefs.general.animated_zoom = false;
        });
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = true;
        app.ui.tool_options.gradient_method = method;
        app
    });
    h.run_steps(8);
    h
}

fn app() -> H {
    app_with("perceptual")
}

fn is_open(h: &H) -> bool {
    h.state().framework.dialogs.get_dyn(dialog()).is_some()
}

/// A pointer click at `at`: a move, a press and a release, each in a frame of its own.
fn click_at(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// A drag from `from` to `to` in four moves, the button held.
fn drag(h: &mut H, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=4 {
        h.event(Event::PointerMoved(from + (to - from) * (step as f32 / 4.0)));
        h.run_steps(1);
    }
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
}

/// Clicks the options bar's gradient preview.
fn click_preview(h: &mut H) {
    let at = h.get_by_label("Gradient picker").rect().center();
    click_at(h, at);
}

/// The rect of the open Gradient Editor window.
fn window(h: &H) -> Rect {
    h.get_by_role_and_label(Role::Dialog, "Gradient Editor").rect()
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn tool_stops(h: &H) -> Vec<(f32, StopColor)> {
    h.state().session.presets().gradient.stops.clone()
}

fn rgb(hex: u32) -> StopColor {
    let channel = |shift: u32| ((hex >> shift) & 0xff) as f32 / 255.0;
    StopColor::Rgb([channel(16), channel(8), channel(0)])
}

/// Sets the open editor's colour stops, as automation does.
fn set_stops(h: &mut H, stops: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog(), "stops", stops).unwrap();
    h.run_steps(3);
}

fn edited() -> Value {
    json!([[0, "#112233"], [0.6, "#aa5500"], [1, "#336699"]])
}

fn edited_stops() -> Vec<(f32, StopColor)> {
    vec![(0.0, rgb(0x112233)), (0.6, rgb(0xaa5500)), (1.0, rgb(0x336699))]
}

fn same_stops(a: &[(f32, StopColor)], b: &[(f32, StopColor)]) -> bool {
    let near = |x: f32, y: f32| (x - y).abs() < 1e-4;
    a.len() == b.len()
        && a.iter().zip(b).all(|((ta, ca), (tb, cb))| {
            near(*ta, *tb)
                && match (ca, cb) {
                    (StopColor::Rgb(x), StopColor::Rgb(y)) => x.iter().zip(y).all(|(x, y)| near(*x, *y)),
                    _ => ca == cb,
                }
        })
}

#[test]
fn a_click_on_the_preview_opens_a_modal_resizable_dialog_that_keeps_its_size() {
    let mut h = app();
    click_preview(&mut h);
    assert!(is_open(&h), "the preview opened the Gradient Editor dialog");
    assert!(!crate::panel_docking::is_shown(h.state(), "gradientEditor"), "no Gradient Editor panel");
    assert!(h.state().framework.dialogs.shows_modal(), "the dialog is modal");
    let opened = window(&h);

    // The bottom right corner's grip resizes the window.
    let grip = opened.right_bottom() - vec2(2.0, 2.0);
    drag(&mut h, grip, grip + vec2(140.0, 110.0));
    let resized = window(&h).size();
    assert!(resized.x > opened.width() + 100.0 && resized.y > opened.height() + 80.0, "the window grew from {:?} to {resized:?}", opened.size());

    // Escape closes it; the next opening has the size the user left it at.
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(!is_open(&h), "Escape closed the dialog");
    click_preview(&mut h);
    assert!(is_open(&h), "the preview opens it again");
    let reopened = window(&h).size();
    assert!((reopened - resized).length() < 2.0, "the next opening keeps {resized:?}, got {reopened:?}");
}

#[test]
fn ok_stores_the_gradient_and_cancel_and_escape_leave_it_with_no_history_state() {
    let mut h = app();
    let steps = history(&h);
    let before = tool_stops(&h);
    let ctx = h.ctx.clone();

    click_preview(&mut h);
    set_stops(&mut h, edited());
    assert_eq!(tool_stops(&h), before, "nothing reaches the tool before OK");
    crate::dialogs::cancel(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    assert!(!is_open(&h));
    assert_eq!(tool_stops(&h), before, "Cancel leaves the tool's gradient as it was");

    click_preview(&mut h);
    set_stops(&mut h, edited());
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(!is_open(&h), "Escape closed the dialog");
    assert_eq!(tool_stops(&h), before, "Escape leaves the tool's gradient as it was");

    click_preview(&mut h);
    set_stops(&mut h, edited());
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    assert!(!is_open(&h));
    assert!(same_stops(&tool_stops(&h), &edited_stops()), "OK stored the gradient: {:?}", tool_stops(&h));
    assert_eq!(history(&h), steps, "no history state");
}

#[test]
fn a_canvas_drag_draws_nothing_while_the_dialog_is_open() {
    let mut h = app();
    let canvas = h.state().last_canvas_rect;
    // The canvas's left strip, clear of the dialog, which opens in the middle of the window.
    let (from, to) = (Pos2::new(canvas.left() + 30.0, canvas.top() + 60.0), Pos2::new(canvas.left() + 90.0, canvas.bottom() - 60.0));
    let steps = history(&h);
    let doc = h.state().session.active().unwrap().doc.clone();

    click_preview(&mut h);
    assert!(is_open(&h), "the dialog is open");
    assert!(!window(&h).contains(from) && !window(&h).contains(to), "the drag is clear of the dialog");
    drag(&mut h, from, to);
    assert_eq!(history(&h), steps, "the drag drew nothing");
    assert_eq!(h.state().session.active().unwrap().doc, doc, "the document is unchanged");
    assert!(is_open(&h), "the dialog stays open");

    // The same drag draws once the dialog is closed.
    h.key_press(Key::Escape);
    h.run_steps(4);
    drag(&mut h, from, to);
    assert_eq!(history(&h), steps + 1, "without the dialog the drag draws a gradient");
}

#[test]
fn smoothness_is_100_percent_and_greyed_from_the_gradient_tool() {
    for method in ["smooth", "classic"] {
        let mut h = app_with(method);
        click_preview(&mut h);
        assert!(is_open(&h), "{method}: the dialog is open");
        let field = h
            .get_all_by_role(Role::SpinButton)
            .find(|n| n.accesskit_node().label().as_deref() == Some("Smoothness"))
            .unwrap_or_else(|| panic!("{method}: the dialog shows Smoothness"));
        let node = field.accesskit_node();
        assert!(node.value().is_some_and(|v| v.contains("100")), "{method}: Smoothness reads 100 %: {:?}", node.value());
        assert!(node.is_disabled(), "{method}: Smoothness is greyed");
        let ctx = h.ctx.clone();
        let refused = h.state_mut().framework.dialogs.set_json_field(&ctx, dialog(), "smoothness", json!(50));
        assert!(refused.is_err(), "{method}: automation cannot change the greyed Smoothness");
    }
}

#[test]
fn a_selected_gradient_fill_layer_keeps_its_rows_in_the_properties_panel() {
    let mut h = app();
    h.state_mut().run("layer.newFillLayer.gradient", json!({})).unwrap();
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(4);
    let layers = h.state().session.active().unwrap().doc.layers.len();
    let markers = |h: &H| h.query_all_by_role(Role::GraphicsObject).count();
    let hidden = markers(&h);
    click_preview(&mut h);
    assert!(!is_open(&h), "no Gradient Editor dialog over a gradient fill layer");
    assert!(crate::panel_docking::is_shown(h.state(), "properties"), "the preview shows the Properties panel");
    assert!(markers(&h) > hidden, "Properties shows the fill layer's gradient stops");
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), layers, "nothing was added");
}

/// With one of the fill layer's masks targeted, Properties draws that mask's page; the preview click asks for the
/// layer's own page, whose gradient stops are drawn again.
#[test]
fn a_selected_gradient_fill_layer_shows_its_rows_with_a_mask_targeted() {
    for vector in [false, true] {
        let mut h = app();
        h.state_mut().run("layer.newFillLayer.gradient", json!({})).unwrap();
        {
            let st = h.state_mut().session.active_mut().unwrap();
            let id = st.active_layer.unwrap();
            let doc = std::sync::Arc::make_mut(st.doc_mut());
            let layer = doc.layer_mut(id).unwrap();
            layer.mask.get_or_insert_with(photocraft_doc::LayerMask::reveal_all);
            if vector {
                layer.vector_mask = Some(photocraft_doc::vector::VectorMask::new(Default::default()));
            }
        }
        crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
        let app = h.state_mut();
        // The Layers panel's own path for each thumbnail.
        app.ui.properties_layer = None;
        if vector {
            app.ui.vector_mask_target = true;
            app.ui.mask_target = false;
        } else {
            app.ui.mask_target = true;
            app.ui.vector_mask_target = false;
        }
        app.sync_mask_targets();
        h.run_steps(4);
        let markers = |h: &H| h.query_all_by_role(Role::GraphicsObject).count();
        let mask_page = markers(&h);
        click_preview(&mut h);
        assert!(!is_open(&h), "vector {vector}: no Gradient Editor dialog over a gradient fill layer");
        assert!(markers(&h) > mask_page, "vector {vector}: Properties shows the fill layer's gradient stops, not the mask's page");
        assert_eq!(h.state().ui.mask_target, !vector, "vector {vector}: the layer mask target is as it was");
        assert_eq!(h.state().ui.vector_mask_target, vector, "vector {vector}: the vector mask target is as it was");
    }
}

/// A vector mask added to a gradient fill layer is targeted and Properties shows its Density and Feather, whether the
/// layer page was asked for by the layer's creation or by a preview click with the layer mask targeted.
#[test]
fn a_vector_mask_added_to_a_gradient_fill_layer_shows_its_density_and_feather() {
    for preview_click in [false, true] {
        let mut h = app();
        h.state_mut().run("layer.newFillLayer.gradient", json!({})).unwrap();
        crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
        h.run_steps(4);
        assert!(h.query_all_by_label("Feather").next().is_none(), "preview click {preview_click}: the layer page has no Feather row");
        if preview_click {
            click_preview(&mut h);
        }
        h.state_mut().run("layer.vectorMask.revealAll", json!({})).unwrap();
        h.run_steps(4);
        assert!(h.state().ui.vector_mask_target, "preview click {preview_click}: the vector mask is targeted");
        assert!(h.query_all_by_label("Feather").next().is_some(), "preview click {preview_click}: Properties shows the vector mask's Feather");
    }
}

/// An explicit channel target of the layer mask after a preview click shows the mask's Density and Feather again.
#[test]
fn targeting_the_layer_mask_after_a_preview_click_shows_its_density_and_feather() {
    let mut h = app();
    h.state_mut().run("layer.newFillLayer.gradient", json!({})).unwrap();
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(4);
    click_preview(&mut h);
    assert!(h.query_all_by_label("Feather").next().is_none(), "the layer page has no Feather row");
    h.state_mut().run("channel.target.layerMask", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.mask_target, "the layer mask is targeted");
    assert!(h.query_all_by_label("Feather").next().is_some(), "Properties shows the layer mask's Feather");
}

#[test]
fn save_as_preset_adds_the_edited_gradient_and_keeps_the_dialog_open() {
    let mut h = app();
    let count = |h: &H| h.state().session.presets().gradients.iter().map(|g| g.items.len()).sum::<usize>();
    let presets = count(&h);
    let before = tool_stops(&h);
    click_preview(&mut h);
    set_stops(&mut h, edited());
    let at = h.get_by_role_and_label(Role::Button, "Save As Preset").rect().center();
    click_at(&mut h, at);
    assert_eq!(count(&h), presets + 1, "one preset was added");
    let saved = h.state().session.presets().gradients.iter().flat_map(|g| g.items.iter()).any(|g| same_stops(&g.stops, &edited_stops()));
    assert!(saved, "the new preset holds the edited gradient");
    assert!(is_open(&h), "the dialog stays open");
    assert_eq!(tool_stops(&h), before, "the tool's gradient waits for OK");
}

/// The window size check needs a real size: a zero-sized rect would pass the reopen comparison.
#[test]
fn the_dialog_opens_at_the_reference_size() {
    let mut h = app();
    click_preview(&mut h);
    let size: Vec2 = window(&h).size();
    assert!((size - vec2(477.0, 540.0)).length() < 12.0, "the dialog opens at about 477 x 540: {size:?}");
}

/// The default gradient runs from the foreground to the background colour: both stops follow those colours.
fn live_tool_gradient(h: &mut H) {
    h.state_mut().run("gradient.presets.stop", json!({"action": "set", "stops": [[0, "foreground"], [1, "background"]]})).unwrap();
    h.run_steps(2);
}

#[test]
fn a_colour_picked_for_a_foreground_stop_in_the_popover_stays_that_colour_after_ok() {
    let mut h = app();
    live_tool_gradient(&mut h);
    click_preview(&mut h);
    let at = h.get_by_label("Color stop 1 of 2").rect().center();
    click_at(&mut h, at);
    // The selected stop's Color well opens the colour popover; its hex field takes the new colour.
    let inside = window(&h);
    let well = h.query_all_by_role(Role::ColorWell).map(|n| n.rect()).find(|r| inside.contains_rect(*r)).expect("the stop's Color well").center();
    click_at(&mut h, well);
    let hex = h
        .query_all_by_role(Role::TextInput)
        .filter(|n| n.accesskit_node().label().as_deref() == Some("Hex color"))
        .map(|n| n.rect())
        // The Color panel has one too: the popover's is the one by the well.
        .min_by(|a, b| a.center().distance(well).total_cmp(&b.center().distance(well)))
        .expect("the popover's hex field");
    click_at(&mut h, hex.center());
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("ff0000".into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
    let shown = crate::gradient_ui::editor::open_dialog(h.state()).expect("the editor is open").current().stops.color[0];
    assert!(shown.color.r > 0.99 && shown.color.g < 0.01 && shown.color.b < 0.01, "the popover recoloured the stop: {shown:?}");
    // The stop bar shows the red before OK too: the stop no longer follows the foreground colour.
    let listed = crate::gradient_ui::editor::open_dialog(h.state()).expect("the editor is open").json_fields().expect("the editor lists its fields");
    assert_eq!(listed["stops"][0][1], json!("#ff0000"), "the recoloured stop is listed as its colour: {listed}");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    let stops = tool_stops(&h);
    assert!(same_stops(&stops[..1], &[(0.0, rgb(0xff0000))]), "the picked red is kept, not the foreground link: {stops:?}");
    assert_eq!(stops[1].1, StopColor::Background, "the other stop still follows the background colour");
}

#[test]
fn an_opacity_edit_by_automation_keeps_the_live_stops() {
    let mut h = app();
    live_tool_gradient(&mut h);
    click_preview(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog(), "opacityStops", json!([[0, 50], [1, 100]])).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    let stops = tool_stops(&h);
    assert_eq!(stops.iter().map(|(_, c)| *c).collect::<Vec<_>>(), [StopColor::Foreground, StopColor::Background], "both stops stay live");
    assert!(h.state().session.presets().gradient.opacity.len() == 2, "the transparency was stored");
}

#[test]
fn automation_takes_as_many_stops_as_the_tool_keeps() {
    let mut h = app();
    click_preview(&mut h);
    let many = |n: usize| Value::Array((0..n).map(|i| json!([i as f64 / (n - 1) as f64, "#336699"])).collect());
    let ctx = h.ctx.clone();
    let dialogs = &mut h.state_mut().framework.dialogs;
    assert!(dialogs.set_json_field(&ctx, dialog(), "stops", many(300)).is_ok(), "more stops than a layer style takes");
    assert!(dialogs.set_json_field(&ctx, dialog(), "stops", many(1025)).is_err(), "more than the tool's gradient keeps");
    let bad = json!([[0, "#336699"], [1, "nope"]]);
    assert!(dialogs.set_json_field(&ctx, dialog(), "stops", bad).is_err(), "a colour the command cannot read");
}

#[test]
fn ok_without_an_edit_keeps_a_gradient_automation_chose_meanwhile() {
    let mut h = app();
    click_preview(&mut h);
    h.state_mut().run("gradient.presets.stop", json!({"action": "set", "stops": [[0, "#112233"], [1, "#445566"]]})).unwrap();
    let chosen = tool_stops(&h);
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    assert_eq!(tool_stops(&h), chosen, "an unedited OK runs nothing");
}

#[test]
fn an_edit_is_not_stored_over_a_gradient_automation_chose_meanwhile() {
    let mut h = app();
    click_preview(&mut h);
    set_stops(&mut h, edited());
    h.state_mut().run("gradient.presets.stop", json!({"action": "set", "stops": [[0, "#112233"], [1, "#445566"]]})).unwrap();
    let chosen = tool_stops(&h);
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    assert_eq!(tool_stops(&h), chosen, "the edit is not mixed into the other gradient");
    assert!(h.state().ui.status_error && h.state().ui.status.contains("was not stored"), "{:?}", h.state().ui.status);
}

#[test]
fn save_as_preset_names_the_saved_preset_in_the_status_bar() {
    let mut h = app();
    let names = |h: &H| h.state().session.presets().gradients.iter().flat_map(|g| g.items.iter().map(|p| p.name.clone())).collect::<Vec<_>>();
    let before = names(&h);
    click_preview(&mut h);
    let at = h.get_by_role_and_label(Role::Button, "Save As Preset").rect().center();
    click_at(&mut h, at);
    let added: Vec<String> = names(&h).into_iter().filter(|n| !before.contains(n)).collect();
    assert_eq!(added.len(), 1, "one preset was added");
    let status = h.state().ui.status.clone();
    assert!(status.contains(&format!("Gradient {} saved", added[0])) && !h.state().ui.status_error, "{status:?} names {added:?}");
}

#[test]
fn automation_keeps_a_stop_live_by_its_word_and_fixes_one_given_a_colour() {
    let mut h = app();
    live_tool_gradient(&mut h);
    click_preview(&mut h);
    let ctx = h.ctx.clone();
    let listed = crate::gradient_ui::editor::open_dialog(h.state()).unwrap().json_fields().expect("the editor lists its fields");
    assert_eq!(listed["stops"], json!([[0.0, "foreground"], [1.0, "background"]]), "live stops are listed by their words");
    // A stop added between them leaves both live, wherever they are in the list.
    let added = json!([[0, "foreground"], [0.5, "#ff0000"], [1, "background"]]);
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog(), "stops", added).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    let colours: Vec<StopColor> = tool_stops(&h).iter().map(|(_, c)| *c).collect();
    assert_eq!((colours[0], colours[2]), (StopColor::Foreground, StopColor::Background), "both ends stay live: {colours:?}");
    assert!(same_stops(&tool_stops(&h)[1..2], &[(0.5, rgb(0xff0000))]), "the stop between stays fixed: {colours:?}");

    // A fixed stop before a live one at the same location keeps its colour, and the live one its link.
    click_preview(&mut h);
    let hard = json!([[0, "#ff0000"], [0, "foreground"], [1, "background"]]);
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog(), "stops", hard).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    let hard = tool_stops(&h);
    assert!(hard.iter().any(|(t, c)| *t == 0.0 && *c == StopColor::Foreground), "the live stop at 0: {hard:?}");
    let fixed: Vec<(f32, StopColor)> = hard.iter().filter(|(_, c)| matches!(c, StopColor::Rgb(_))).copied().collect();
    assert!(same_stops(&fixed, &[(0.0, rgb(0xff0000))]), "the red stop at 0: {hard:?}");

    // The colour the foreground shows, given as a colour, is a fixed stop.
    click_preview(&mut h);
    let fixed = json!([[0, "#000000"], [1, "background"]]);
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog(), "stops", fixed).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    assert!(matches!(tool_stops(&h)[0].1, StopColor::Rgb(_)), "a colour makes the stop fixed: {:?}", tool_stops(&h));
}

#[test]
fn live_stops_follow_a_foreground_change_while_the_dialog_is_open() {
    let mut h = app();
    live_tool_gradient(&mut h);
    click_preview(&mut h);
    h.state_mut().session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    h.run_steps(3);
    let first = crate::gradient_ui::editor::open_dialog(h.state()).unwrap().current().stops.color[0];
    assert!(first.color.r > 0.99 && first.color.g < 0.01, "the live stop shows the new foreground: {first:?}");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    assert_eq!(tool_stops(&h)[0].1, StopColor::Foreground, "and stays live");
}
