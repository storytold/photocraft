//! #28438: Layer › Rename Layer brings the Layers panel into view with the name field open, wherever the panel was:
//! behind another tab, closed, collapsed to its tab bar, or hidden with the others by Tab or Shift+Tab. The real window,
//! the menu's command and the real keys; what shows is read from the accessibility tree.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::control::{ControlRequest, Reply, handle};
use crate::layers_panel_nodes::{H, harness};
use crate::panel_docking::{is_front, is_shown, show_panel};

const NAME: &str = "Old name";

/// The window on a document whose active layer is [`NAME`].
fn window() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": NAME})).unwrap();
    harness(s)
}

fn invoke(h: &mut H, method: &str, params: Value) {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("{method}: expected an immediate reply") };
    assert_eq!(reply["ok"], true, "{method}: {reply}");
    h.run_steps(6);
}

fn rename(h: &mut H) {
    invoke(h, "ui.menu.invoke", json!({"id": "layer.renameLayer"}));
}

/// The name field that holds `name`.
fn field_holding<'a>(h: &'a H, name: &'a str) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_role(Role::TextInput).find(|node| node.accesskit_node().value().as_deref() == Some(name))
}

/// The name field is open on the active layer, its name not yet typed over.
fn field_open(h: &H) -> bool {
    field_holding(h, NAME).is_some()
}

/// The Layers panel's body is drawn.
fn layers_drawn(h: &H) -> bool {
    h.query_all_by_label_contains("Create a new layer").next().is_some()
}

/// The tab of `panel` is drawn.
fn tab_drawn(h: &H, panel: &str) -> bool {
    h.query_all_by_role(Role::Tab).any(|node| node.accesskit_node().label().as_deref() == Some(panel))
}

fn tools_drawn(h: &H) -> bool {
    h.query_all_by_label_contains("Move Tool").next().is_some()
}

fn press(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(6);
}

/// Types a name over the open field's and commits it: the active layer has it, and the panel stays.
fn type_the_name(h: &mut H) {
    assert!(field_open(h), "the name field is open");
    h.event(egui::Event::Text("New name".into()));
    h.run_steps(2);
    press(h, Modifiers::NONE, Key::Enter);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "New name");
    assert!(field_holding(h, "New name").is_none() && layers_drawn(h), "Enter closes the field and leaves the panel");
    assert!(h.state().layers_rename.is_none(), "no request is left");
}

#[test]
fn behind_another_tab_the_panel_comes_to_the_front() {
    let mut h = window();
    show_panel(h.state_mut(), "channels", Some(true)).unwrap();
    h.run_steps(6);
    assert!(!layers_drawn(&h));
    rename(&mut h);
    type_the_name(&mut h);
}

#[test]
fn a_closed_panel_opens_and_stays() {
    let mut h = window();
    show_panel(h.state_mut(), "layers", Some(false)).unwrap();
    h.run_steps(6);
    assert!(!is_shown(h.state(), "layers"));
    rename(&mut h);
    type_the_name(&mut h);
}

#[test]
fn a_panel_collapsed_to_its_tab_bar_expands_and_stays() {
    let mut h = window();
    invoke(&mut h, "ui.set", json!({"dock": {"collapsed": ["layers"]}}));
    assert!(!is_front(h.state(), "layers") && !layers_drawn(&h));
    rename(&mut h);
    type_the_name(&mut h);
}

#[test]
fn in_a_column_collapsed_to_icons_the_flyout_opens_with_the_field() {
    let mut h = window();
    invoke(&mut h, "ui.menu.invoke", json!({"id": "window.panel.iconic", "params": {"panel": "layers", "iconic": true}}));
    assert!(!layers_drawn(&h));
    rename(&mut h);
    assert!(field_open(&h), "the name field is open in the flyout");
    press(&mut h, Modifiers::NONE, Key::Escape);

    // The flyout hides with the panels and opens again with the field.
    h.ctx.memory_mut(|memory| memory.stop_text_input());
    h.run_steps(2);
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(!layers_drawn(&h));
    rename(&mut h);
    type_the_name(&mut h);
}

/// With the panels hidden by `hide`, only the Layers group shows; Tab brings the others back, and hides Layers with them
/// the next time.
fn hidden_panels_show_the_layers_group_alone(hide: Modifiers, tools: bool) {
    let mut h = window();
    assert!(tab_drawn(&h, "Properties"));
    press(&mut h, hide, Key::Tab);
    assert!(!layers_drawn(&h) && !tab_drawn(&h, "Properties"));
    rename(&mut h);
    let alone = |h: &H| tab_drawn(h, "Channels") && !tab_drawn(h, "Properties") && tools_drawn(h) == tools;
    assert!(alone(&h), "the Layers group shows alone");
    type_the_name(&mut h);
    assert!(alone(&h), "and still does after Enter");

    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(layers_drawn(&h) && tab_drawn(&h, "Properties") && tools_drawn(&h), "Tab brings the other panels back");
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(!layers_drawn(&h) && !tab_drawn(&h, "Properties"), "and hides them all again");

    // Escape ends a rename as Enter does.
    rename(&mut h);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(layers_drawn(&h) && !tab_drawn(&h, "Properties"), "the group stays after Escape");
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(tab_drawn(&h, "Properties"), "Tab brings the other panels back");
}

/// The name field of the layer after [`NAME`]'s.
fn next_field(h: &H) -> Option<egui_kittest::Node<'_>> {
    field_holding(h, "Next name")
}

/// Tab in the name field goes on to the next layer's name: a click in that field only moves its caret, and the Enter
/// after it still gives the focus back, so the next Tab brings the other panels back. The next layer's lock icon makes its
/// field narrower than the first.
#[test]
fn a_click_in_the_next_layers_field_after_tab_keeps_the_rename() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Next name"})).unwrap();
    s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();
    s.execute("layer.new.layer", json!({"name": NAME})).unwrap();
    let mut h = harness(s);
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(!layers_drawn(&h) && !tab_drawn(&h, "Properties"));
    rename(&mut h);
    assert!(field_open(&h), "the name field is open");
    let right = |h: &H, name: &str| {
        let mut fields = h.query_all_by_role(Role::TextInput);
        fields.find(|node| node.accesskit_node().value().as_deref() == Some(name)).unwrap().rect().right()
    };
    let first = right(&h, NAME);
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(next_field(&h).is_some() && !field_open(&h), "Tab goes on to the next layer's name");
    assert!(right(&h, "Next name") < first, "the lock icon narrows the field");
    next_field(&h).unwrap().click();
    h.run_steps(6);
    assert!(next_field(&h).is_some(), "the click keeps the field open");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(next_field(&h).is_none(), "Enter closes the field");
    assert!(layers_drawn(&h) && !tab_drawn(&h, "Properties"), "the group stays");
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(layers_drawn(&h) && tab_drawn(&h, "Properties") && tools_drawn(&h), "Tab brings the other panels back");
}

/// A name field scrolled mostly out of the list still takes a click in what shows of it: the rename goes on, and the
/// next Tab after Enter brings the other panels back.
#[test]
fn a_click_in_a_mostly_scrolled_out_name_field_keeps_the_rename() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    // More rows than the list holds, the renamed one at its top.
    for _ in 0..40 {
        s.execute("layer.new.layer", json!({})).unwrap();
    }
    s.execute("layer.new.layer", json!({"name": NAME})).unwrap();
    let mut h = harness(s);
    press(&mut h, Modifiers::NONE, Key::Tab);
    rename(&mut h);
    let shown = |h: &H| field_holding(h, NAME).map(|field| field.rect());
    let whole = shown(&h).unwrap();
    h.event(egui::Event::PointerMoved(whole.center()));
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -whole.height() * 0.6),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(30);
    let part = shown(&h).unwrap();
    assert!(part.height() < whole.height() / 2.0, "most of the field is scrolled out");
    let at = egui::pos2(part.center().x, part.bottom() - 2.0);
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(6);
    assert!(field_open(&h), "the click keeps the field open");
    press(&mut h, Modifiers::NONE, Key::Enter);
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(tab_drawn(&h, "Properties"), "Tab brings the other panels back");
}

#[test]
fn after_tab_the_layers_group_shows_alone() {
    hidden_panels_show_the_layers_group_alone(Modifiers::NONE, false);
}

#[test]
fn after_shift_tab_the_layers_group_shows_beside_the_tools() {
    hidden_panels_show_the_layers_group_alone(Modifiers::SHIFT, true);
}

/// Full Screen, which hides the panels itself, without its notice.
fn full_screen(h: &mut H) {
    h.state_mut().session.edit_prefs(|p| {
        p.dialogs.insert(crate::dialogs::full_screen_notice::PREF.into(), json!({"skip": true}));
    });
    invoke(h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreen"}));
}

/// Rests the pointer at `x` of the window's width, long enough for an edge reveal to start or end.
fn rest(h: &mut H, x: f32) {
    let window = h.ctx.content_rect();
    h.event(egui::Event::PointerMoved(egui::pos2(window.min.x + window.width() * x, window.center().y)));
    h.run_steps(90);
}

#[test]
fn in_full_screen_the_layers_group_shows_alone() {
    let mut h = window();
    full_screen(&mut h);
    assert!(!layers_drawn(&h));
    rename(&mut h);
    assert!(tab_drawn(&h, "Channels") && !tab_drawn(&h, "Properties"), "the Layers group shows alone");
    type_the_name(&mut h);
}

/// The canvas goes on as Full Screen shows it: the selection's task bar neither goes nor comes with the Layers group.
#[test]
fn in_full_screen_the_selection_bar_stays_as_it_was_beside_the_shown_group() {
    let bar = |h: &H| h.query_all_by_label("Modify selection").next().is_some();
    let mut h = window();
    h.state_mut().run("select.all", json!({})).unwrap();
    full_screen(&mut h);
    let before = bar(&h);
    rename(&mut h);
    assert!(field_open(&h) && layers_drawn(&h));
    assert_eq!(bar(&h), before, "the shown group changes nothing on the canvas");
}

/// Shift+Tab after Tab in Full Screen hides the end dock alone, with Layers in it.
#[test]
fn in_full_screen_with_only_the_end_dock_hidden_layers_shows_again() {
    let mut h = window();
    full_screen(&mut h);
    press(&mut h, Modifiers::NONE, Key::Tab);
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    assert!(!layers_drawn(&h) && tools_drawn(&h));
    rename(&mut h);
    assert!(tools_drawn(&h), "what Tab showed stays");
    type_the_name(&mut h);
}

/// Shift+Tab in Full Screen shows every docked panel but the toolbar, and Layers is in the start dock.
#[test]
fn in_full_screen_with_only_the_end_dock_shown_layers_shows_from_the_start_dock() {
    let mut h = window();
    invoke(&mut h, "ui.menu.invoke", json!({"id": "window.panel.dock", "params": {"panel": "layers", "side": "start"}}));
    full_screen(&mut h);
    assert!(!layers_drawn(&h));
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    assert!(layers_drawn(&h) && tab_drawn(&h, "Properties") && !tools_drawn(&h), "Shift+Tab shows the docks without the toolbar");
    rename(&mut h);
    assert!(tab_drawn(&h, "Properties") && !tools_drawn(&h), "the end dock stays and the toolbar stays hidden");
    type_the_name(&mut h);
    assert!(!tools_drawn(&h), "the toolbar stays hidden");
}

/// With Layers floating, Shift+Tab in Full Screen hides it with the other floating windows; the rename shows it and its
/// group beside the docks, and nothing else.
#[test]
fn in_full_screen_after_shift_tab_a_floating_layers_shows_without_the_toolbar_or_other_windows() {
    let mut h = window();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", json!({"panel": "layers", "x": 300, "y": 120, "width": 300, "height": 400})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", json!({"panel": "info", "x": 700, "y": 120, "width": 300, "height": 300})).unwrap();
    h.run_steps(6);
    // The panel's own body and the other window's tab, as drawn in the window.
    let info_drawn = |h: &H| tab_drawn(h, "Info");
    assert!(layers_drawn(&h) && info_drawn(&h), "both windows show");
    full_screen(&mut h);
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    assert!(!layers_drawn(&h) && !info_drawn(&h) && !tools_drawn(&h), "floating windows are hidden");
    assert!(tab_drawn(&h, "Properties"), "the docks show");
    rename(&mut h);
    assert!(field_open(&h) && layers_drawn(&h), "Layers shows with the field");
    assert!(tab_drawn(&h, "Properties"), "the docks stay");
    assert!(!tools_drawn(&h), "the toolbar stays hidden");
    assert!(!info_drawn(&h), "another floating window stays hidden");
    type_the_name(&mut h);
}

/// The pointer at the window edge shows every panel for a moment; the Layers group stays when it leaves.
#[test]
fn the_layers_group_stays_after_an_edge_reveal() {
    let mut h = window();
    press(&mut h, Modifiers::NONE, Key::Tab);
    rename(&mut h);
    type_the_name(&mut h);
    rest(&mut h, 0.999);
    assert!(tab_drawn(&h, "Properties"), "the edge reveals the dock");
    rest(&mut h, 0.4);
    assert!(layers_drawn(&h) && !tab_drawn(&h, "Properties"), "the Layers group shows alone again");
}

/// A row's own rename in the flyout of a column that an edge reveal shows, with no command that keeps the group.
#[test]
fn in_a_flyout_of_an_edge_reveal_a_row_rename_opens_the_field() {
    let mut h = window();
    invoke(&mut h, "ui.menu.invoke", json!({"id": "window.panel.iconic", "params": {"panel": "layers", "iconic": true}}));
    press(&mut h, Modifiers::NONE, Key::Tab);
    rest(&mut h, 0.999);
    h.state_mut().ui.flyout = Some("layers".into());
    h.run_steps(6);
    assert!(layers_drawn(&h), "the flyout is open");
    let layer = h.state().session.active().unwrap().active_layer;
    h.state_mut().layers_rename = layer;
    h.run_steps(6);
    assert!(field_open(&h) && h.state().layers_rename.is_none(), "the name field is open");
}

/// A flyout that a pass dismissed is not one the next frame's rename may use: it opens again in that frame and takes its
/// first focus at the end of it.
#[test]
fn a_flyout_a_pass_dismissed_is_not_shown_when_a_rename_reopens_it() {
    let mut h = window();
    invoke(&mut h, "ui.menu.invoke", json!({"id": "window.panel.iconic", "params": {"panel": "layers", "iconic": true}}));
    h.state_mut().ui.flyout = Some("layers".into());
    h.run_steps(6);
    assert!(layers_drawn(&h), "the flyout is open");
    let layer = h.state().session.active().unwrap().active_layer;
    h.state_mut().layers_rename = layer;
    assert!(crate::panel_docking::renamed_layer(h.state()).is_some(), "an open flyout takes the rename");

    // A press on the panel's icon dismisses it.
    h.state_mut().layers_rename = None;
    h.get_by_role_and_label(Role::Button, "Layers").click();
    // Only the frame of the press: a later pass would store the dismissal anyway.
    h.step();
    assert!(h.state().ui.flyout.is_none(), "the press dismissed the flyout");

    // The command lands before the next dock pass.
    h.state_mut().ui.flyout = Some("layers".into());
    h.state_mut().layers_rename = layer;
    assert!(crate::panel_docking::renamed_layer(h.state()).is_none(), "the rename waits for the pass that opens the flyout");
}
