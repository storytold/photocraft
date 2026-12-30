//! #2849: a complete secondary tap can arrive in one frame. Keep its opening press from
//! dismissing a canvas menu whose position rounds to a physical pixel.

use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;

use crate::canvas_tool_menu::MenuKind;
use crate::{PhotocraftApp, Services, Tool};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Popup {
    Tool,
    Layers,
}

fn harness(tool: Tool, selection: bool, scale: f32) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_pixels_per_point(scale).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.run("layer.new.layer", json!({"name": "Color"})).unwrap();
        app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
        if selection {
            app.run("select.rect", json!({"x": 40, "y": 40, "width": 200, "height": 100})).unwrap();
        }
        app.ui.tool = tool;
        // The selection's contextual task bar (#16752) hangs under the selection and would take the presses below.
        app.ui.panels.context_task_bar = false;
        app
    });
    h.run_steps(5);
    h
}

fn fractional_point(h: &Harness<'_, Box<PhotocraftApp>>, scale: f32) -> Pos2 {
    let center = crate::canvas::testing::view(h.state()).expect("the canvas shows a view").rect.center();
    pos2(((center.x * scale).floor() + 0.75) / scale, ((center.y * scale).floor() + 0.75) / scale)
}

fn press(h: &mut Harness<'_, Box<PhotocraftApp>>, at: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) {
    h.input_mut().events.push(Event::PointerButton { pos: at, button, pressed, modifiers });
}

fn tap(h: &mut Harness<'_, Box<PhotocraftApp>>, at: Pos2, modifiers: Modifiers, same_frame: bool) {
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    for pressed in [true, false] {
        // Harness::event separates queued events into frames; RawInput preserves a quick tap.
        press(h, at, PointerButton::Secondary, pressed, modifiers);
        if !same_frame {
            h.run_steps(1);
        }
    }
    h.run_steps(3);
}

fn document_state(h: &Harness<'_, Box<PhotocraftApp>>) -> impl PartialEq + use<> {
    let state = h.state().session.active().unwrap();
    let strokes = h.state().session.journal.iter().filter(|(id, _)| id == "paint.stroke").count();
    (state.doc.clone(), state.revision, state.history.past_len(), state.active_layer, state.selected_layers().to_vec(), strokes)
}

fn is_open(h: &Harness<'_, Box<PhotocraftApp>>, popup: Popup) -> bool {
    let layers = |m: &crate::canvas_tool_menu::CanvasToolMenu| matches!(m.kind, MenuKind::Layers { .. });
    match popup {
        Popup::Tool => h.state().ui.canvas_tool_menu.as_ref().is_some_and(|m| !layers(m)),
        Popup::Layers => h.state().ui.canvas_tool_menu.as_ref().is_some_and(layers),
    }
}

fn dismiss_outside(h: &mut Harness<'_, Box<PhotocraftApp>>, popup: Popup) {
    // The status-bar corner is outside every popup and does not edit the document.
    let at = pos2(1190.0, 790.0);
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    press(h, at, PointerButton::Primary, true, Modifiers::NONE);
    h.run_steps(1);
    assert!(!is_open(h, popup), "a later outside press closes immediately");
    press(h, at, PointerButton::Primary, false, Modifiers::NONE);
    h.run_steps(2);
}

/// A macOS Control-click reaches the canvas as raw Ctrl+primary presses; the runtime's input filter turns
/// them into a secondary click. It opens the same menu as a plain right-click and paints nothing. The
/// filter reads the shell's OS, which is the build's, so only a macOS build runs this.
#[cfg(target_os = "macos")]
#[test]
fn control_clicks_open_the_right_click_menus() {
    for (tool, popup) in [(Tool::RectMarquee, Popup::Tool), (Tool::Pen, Popup::Tool), (Tool::Move, Popup::Layers)] {
        let mut h = harness(tool, true, 1.0);
        let at = fractional_point(&h, 1.0);
        let before = document_state(&h);
        h.event(Event::ModifiersChanged(Modifiers::CTRL));
        h.event(Event::PointerMoved(at));
        h.run_steps(2);
        for pressed in [true, false] {
            press(&mut h, at, PointerButton::Primary, pressed, Modifiers::CTRL);
            h.run_steps(1);
        }
        h.run_steps(3);
        assert!(is_open(&h, popup), "{tool:?}");
        assert!(document_state(&h) == before, "{tool:?}: a Control-click paints nothing");
    }
}

#[test]
fn reopened_canvas_menus_still_choose_their_actions() {
    let mut h = harness(Tool::RectMarquee, true, 1.0);
    let at = fractional_point(&h, 1.0);
    tap(&mut h, at, Modifiers::NONE, true);
    assert!(is_open(&h, Popup::Tool));
    dismiss_outside(&mut h, Popup::Tool);
    tap(&mut h, at, Modifiers::NONE, true);
    assert!(is_open(&h, Popup::Tool));
    h.get_by_label(crate::i18n::t("Deselect")).click();
    h.run_steps(3);
    assert!(!is_open(&h, Popup::Tool));
    assert!(h.state().session.active().unwrap().doc.selection.is_none());
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(2);
    tap(&mut h, at, Modifiers::NONE, true);
    assert!(is_open(&h, Popup::Layers));
    dismiss_outside(&mut h, Popup::Layers);
    tap(&mut h, at, Modifiers::NONE, true);
    assert!(is_open(&h, Popup::Layers));
    h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Background").click();
    h.run_steps(3);
    assert!(!is_open(&h, Popup::Layers));
    let state = h.state().session.active().unwrap();
    assert_eq!(state.doc.layer(state.active_layer.unwrap()).unwrap().name, "Background");
}

/// The automation request opens the menu through the frames the harness runs, as a user's click does.
fn control_tap(h: &mut Harness<'_, Box<PhotocraftApp>>, at: Pos2, popup: Popup) {
    use crate::control::{ControlRequest, Reply, handle};

    let doc = crate::canvas::document_display::active_view(h.state()).expect("the canvas shows a view").to_doc(at);
    let (x, y) = (doc.x, doc.y);
    let (req, _) = ControlRequest::new("ui.pointer", json!({"button":"secondary", "events":[{"kind":"down", "x":x, "y":y}, {"kind":"up", "x":x, "y":y}]}));
    let ctx = h.ctx.clone();
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &req) else { panic!("ui.pointer replies at once") };
    assert_eq!(reply["ok"], json!(true), "{reply:?}");
    h.run_steps(3);
    assert!(is_open(h, popup));
}

/// #7324: an agent's right-click on committed type opens the type layer menu, as on the canvas.
#[test]
fn control_channel_right_click_on_committed_type_opens_the_type_layer_menu() {
    let mut h = harness(Tool::Type, false, 1.0);
    h.state_mut().run("type.create", json!({"text": "Hello", "size": 72, "x": 100, "y": 180})).unwrap();
    h.run_steps(3);
    let at = fractional_point(&h, 1.0);
    let before = document_state(&h);
    control_tap(&mut h, at, Popup::Tool);
    let menu = h.state().ui.canvas_tool_menu.clone().unwrap();
    assert!(matches!(menu.kind, MenuKind::TypeLayer { .. }));
    assert!(h.state().ui.text_edit.is_none());
    // The new type is already the active layer, so the menu selects nothing either.
    assert!(document_state(&h) == before, "opening the menu changes nothing");
}

/// #8484: with the Move tool, Alt+right-click selects the topmost layer under the pointer at
/// once, without the layer menu, also inside a group with Auto-Select on Group (the reference application).
/// A plain right-click still opens the menu.
#[test]
fn alt_right_click_with_the_move_tool_selects_the_layer_under_the_pointer() {
    let mut h = harness(Tool::Move, false, 1.0);
    let color = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("layer.groupLayers", json!({"name": "Grp"})).unwrap();
    h.state_mut().ui.tool_options.move_target = "group".into();
    let bg = h.state().session.active().unwrap().doc.layers.first().unwrap().id;
    h.state_mut().run("layer.select", json!({"layer": bg.0})).unwrap();
    h.run_steps(3);
    let at = fractional_point(&h, 1.0);
    tap(&mut h, at, Modifiers::ALT, false);
    assert!(!is_open(&h, Popup::Layers), "no menu with Alt");
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(color), "the layer itself, not its group");
    h.state_mut().run("layer.select", json!({"layer": bg.0})).unwrap();
    h.run_steps(2);
    tap(&mut h, at, Modifiers::NONE, false);
    assert!(is_open(&h, Popup::Layers), "a plain right-click opens the layer menu");
}

/// #8484: the Alt that decides Alt+right-click is the one held when the button went down (egui
/// reports the click on release, after Alt may be up) or latched in the Modifier Keys panel.
#[test]
fn alt_right_click_with_the_move_tool_reads_press_time_and_latched_alt() {
    let mut h = harness(Tool::Move, false, 1.0);
    let color = h.state().session.active().unwrap().active_layer.unwrap();
    let bg = h.state().session.active().unwrap().doc.layers.first().unwrap().id;
    let at = fractional_point(&h, 1.0);
    let select_bg = |h: &mut Harness<'_, Box<PhotocraftApp>>| {
        h.state_mut().run("layer.select", json!({"layer": bg.0})).unwrap();
        h.run_steps(2);
    };
    // Alt goes up in a frame of its own while the right button is still down.
    select_bg(&mut h);
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    press(&mut h, at, PointerButton::Secondary, true, Modifiers::ALT);
    h.run_steps(1);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(1);
    press(&mut h, at, PointerButton::Secondary, false, Modifiers::NONE);
    h.run_steps(3);
    assert!(!is_open(&h, Popup::Layers), "Alt at the press: no menu");
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(color), "Alt at the press picks the layer");
    // Alt latched in the Modifier Keys panel, no key held.
    select_bg(&mut h);
    h.state_mut().ui.shell.latched = craft::keymap::Mods { alt: true, ..Default::default() };
    tap(&mut h, at, Modifiers::NONE, false);
    assert!(!is_open(&h, Popup::Layers), "latched Alt: no menu");
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(color), "latched Alt picks the layer");
}

/// #10447 review: a quick Alt+right-click whose press, Alt release and button release all land in
/// one frame still reads the Alt carried by the press event, not the frame's (already released) Alt.
#[test]
fn alt_right_click_with_the_move_tool_reads_alt_from_a_same_frame_press() {
    let mut h = harness(Tool::Move, false, 1.0);
    let color = h.state().session.active().unwrap().active_layer.unwrap();
    let bg = h.state().session.active().unwrap().doc.layers.first().unwrap().id;
    let at = fractional_point(&h, 1.0);
    h.state_mut().run("layer.select", json!({"layer": bg.0})).unwrap();
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    press(&mut h, at, PointerButton::Secondary, true, Modifiers::ALT);
    press(&mut h, at, PointerButton::Secondary, false, Modifiers::NONE);
    h.run_steps(3);
    assert!(!is_open(&h, Popup::Layers), "Alt on the press event: no menu");
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(color), "Alt on the press event picks the layer");
}

/// #10447 review (mirror case): Alt that goes down after the right button, in the press's own frame,
/// is not Alt+right-click even though the frame's modifiers end with Alt: the plain right-click
/// opens the layer menu and the selection is unchanged. Released in that frame or a later one.
#[test]
fn alt_after_the_right_press_in_the_same_frame_is_a_plain_right_click() {
    let mut h = harness(Tool::Move, false, 1.0);
    let bg = h.state().session.active().unwrap().doc.layers.first().unwrap().id;
    let at = fractional_point(&h, 1.0);
    for release_later in [false, true] {
        h.state_mut().ui.canvas_tool_menu = None;
        h.state_mut().run("layer.select", json!({"layer": bg.0})).unwrap();
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        h.event(Event::PointerMoved(at));
        h.run_steps(2);
        press(&mut h, at, PointerButton::Secondary, true, Modifiers::NONE);
        h.input_mut().events.push(Event::ModifiersChanged(Modifiers::ALT));
        if release_later {
            h.run_steps(1);
        }
        press(&mut h, at, PointerButton::Secondary, false, Modifiers::ALT);
        h.run_steps(3);
        assert!(is_open(&h, Popup::Layers), "no Alt on the press event: the layer menu (release later: {release_later})");
        assert_eq!(h.state().session.active().unwrap().active_layer, Some(bg), "selection unchanged (release later: {release_later})");
    }
}

/// #8484: with the Move tool, Alt+right-click on the pasteboard opens its colour menu, also where a
/// fill layer (which covers every point) would be hit; nothing is selected. A plain right-click
/// there still lists the layers.
#[test]
fn alt_right_click_with_the_move_tool_on_the_pasteboard_opens_its_menu() {
    let mut h = harness(Tool::Move, false, 1.0);
    h.state_mut().run("layer.newFillLayer.solidColor", json!({"color": "#3366cc"})).unwrap();
    let bg = h.state().session.active().unwrap().doc.layers.first().unwrap().id;
    h.state_mut().run("layer.select", json!({"layer": bg.0})).unwrap();
    h.run_steps(3);
    let at = fractional_point(&h, 1.0) + vec2(240.0, 0.0);
    tap(&mut h, at, Modifiers::ALT, false);
    assert!(h.state().ui.canvas_tool_menu.as_ref().is_some_and(|m| matches!(m.kind, MenuKind::Pasteboard)), "the pasteboard menu");
    assert!(!is_open(&h, Popup::Layers));
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(bg), "no layer picked");
    h.state_mut().ui.canvas_tool_menu = None;
    h.run_steps(2);
    // A fill layer does not reach the pasteboard (#10665), so a plain right-click there opens the pasteboard menu too;
    // over the image it lists the fill layer, as before.
    tap(&mut h, at, Modifiers::NONE, false);
    assert!(h.state().ui.canvas_tool_menu.as_ref().is_some_and(|m| matches!(m.kind, MenuKind::Pasteboard)), "the pasteboard menu");
    h.state_mut().ui.canvas_tool_menu = None;
    h.run_steps(2);
    let image = fractional_point(&h, 1.0);
    tap(&mut h, image, Modifiers::NONE, false);
    assert!(is_open(&h, Popup::Layers), "a plain right-click on the image lists the fill layer, as before");
}
