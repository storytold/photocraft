//! #17508: a right-click with the Gradient tool opens the gradient preset picker whatever the active layer is
//! (Background, group, hidden, fully locked, type, smart object, solid colour fill), in both modes, with no alert and no
//! history state; also with a selection (inside and outside it), with Alt held and on the pasteboard outside the
//! image. Only a live gradient fill layer opens nothing. It opens in 16 bits, CMYK and
//! Grayscale too (#32952); 32 bits were not measured and keep #12013's rule.

use super::*;

/// The paint test harness with the Gradient tool, in Classic gradient mode or not, after `setup` ran on the app.
fn gradient_harness(classic: bool, setup: impl FnOnce(&mut PhotocraftApp)) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(None);
    setup(h.state_mut());
    h.state_mut().ui.tool = Tool::Gradient;
    h.state_mut().ui.tool_options.gradient_classic = classic;
    h.run_steps(2);
    h
}

/// The screen point of document point `doc`.
fn screen_of(h: &Harness<'static, Box<PhotocraftApp>>, doc: [f32; 2]) -> Pos2 {
    let app = h.state();
    let v = &app.ui.views[0];
    app.last_canvas_rect.center() + vec2(doc[0] - v.center[0], doc[1] - v.center[1]) * v.zoom
}

/// A right-click at screen point `p` with `mods` held.
fn right_click_at(h: &mut Harness<'static, Box<PhotocraftApp>>, p: Pos2, mods: Modifiers) {
    h.event(egui::Event::ModifiersChanged(mods));
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: true, modifiers: mods });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: false, modifiers: mods });
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
}

fn history(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn pasteboard_menu_open(h: &Harness<'static, Box<PhotocraftApp>>) -> bool {
    h.state().ui.canvas_tool_menu.as_ref().is_some_and(|m| matches!(m.kind, crate::canvas_tool_menu::MenuKind::Pasteboard))
}

/// A right-click at document point `doc` with `mods` opens the gradient preset picker at the pointer and nothing
/// else: no other popup, no alert, no history state.
fn opens_the_picker(h: &mut Harness<'static, Box<PhotocraftApp>>, doc: [f32; 2], mods: Modifiers, case: &str) {
    let before = history(h);
    let p = screen_of(h, doc);
    assert!(h.state().last_canvas_rect.contains(p), "{case}: the point is on the canvas");
    right_click_at(h, p, mods);
    assert_eq!(h.state().ui.gradient_picker, Some([p.x, p.y]), "{case}: the picker opens at the pointer");
    assert!(h.state().ui.canvas_tool_menu.is_none() && picker_at(h).is_none(), "{case}: no other popup");
    assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "{case}: no alert");
    assert_eq!(history(h), before, "{case}: no history state");
}

fn active(app: &PhotocraftApp) -> u64 {
    app.session.active().unwrap().active_layer.unwrap().0
}

const CENTRE: [f32; 2] = [200.0, 150.0];
const PASTEBOARD: [f32; 2] = [-20.0, 150.0];

#[test]
fn the_picker_opens_on_every_layer_kind_in_both_modes() {
    type Setup = fn(&mut PhotocraftApp);
    let cases: [(&str, Setup); 7] = [
        ("Background", |app| {
            let bg = app.session.active().unwrap().doc.background().unwrap().id.0;
            app.run("layer.select", json!({"layer": bg})).unwrap();
        }),
        ("group", |app| {
            app.run("layer.new.group", json!({})).unwrap();
        }),
        ("hidden layer", |app| {
            let layer = active(app);
            app.run("layer.setProps", json!({"layer": layer, "visible": false})).unwrap();
        }),
        ("fully locked layer", |app| {
            let layer = active(app);
            app.run("layer.setProps", json!({"layer": layer, "locks": {"all": true}})).unwrap();
        }),
        ("type layer", |app| {
            app.run("type.create", json!({"text": "Hi", "x": 20, "y": 40})).unwrap();
        }),
        ("smart object", |app| {
            app.run("select.rect", json!({"x": 100, "y": 50, "width": 200, "height": 100})).unwrap();
            app.run("edit.fill", json!({"contents": "black"})).unwrap();
            app.run("select.deselect", json!({})).unwrap();
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }),
        ("solid colour fill layer", |app| {
            app.run("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap();
        }),
    ];
    for classic in [false, true] {
        for (name, setup) in cases {
            let mut h = gradient_harness(classic, setup);
            opens_the_picker(&mut h, CENTRE, Modifiers::NONE, &format!("{name}, classic {classic}"));
        }
    }
}

#[test]
fn the_picker_opens_inside_and_outside_a_selection() {
    for (case, rect) in [("inside", json!({"x": 150, "y": 100, "width": 100, "height": 100})), ("outside", json!({"x": 0, "y": 0, "width": 50, "height": 50}))]
    {
        let mut h = gradient_harness(false, |app| {
            app.run("select.rect", rect).unwrap();
        });
        opens_the_picker(&mut h, CENTRE, Modifiers::NONE, case);
    }
}

#[test]
fn alt_right_click_opens_the_picker() {
    let mut h = gradient_harness(false, |_| {});
    opens_the_picker(&mut h, CENTRE, Modifiers::ALT, "Alt");
}

#[test]
fn the_pasteboard_opens_the_picker_not_the_pasteboard_menu() {
    for classic in [false, true] {
        let mut h = gradient_harness(classic, |_| {});
        opens_the_picker(&mut h, PASTEBOARD, Modifiers::NONE, &format!("pasteboard, classic {classic}"));
    }
}

#[test]
fn a_live_gradient_fill_layer_opens_nothing_in_both_modes() {
    for classic in [false, true] {
        let mut h = gradient_harness(classic, |app| {
            app.run("gradient.fill.create", json!({"from": [100, 150], "to": [300, 150]})).unwrap();
        });
        assert!(crate::gradient_ui::fill_layer_active(h.state()), "the fill layer is live");
        let p = screen_of(&h, CENTRE);
        right_click_at(&mut h, p, Modifiers::NONE);
        assert!(h.state().ui.gradient_picker.is_none() && h.state().ui.canvas_tool_menu.is_none(), "classic {classic}: nothing opens");
    }
}

/// Not only in 8-bit RGB (#32952).
#[test]
fn the_picker_opens_in_16_bit_cmyk_and_grayscale_documents() {
    let mut h = gradient_harness(false, |_| {});
    for command in ["image.mode.bits16", "image.mode.cmyk", "image.mode.grayscale"] {
        h.state_mut().run(command, json!({})).unwrap();
        h.run_steps(2);
        opens_the_picker(&mut h, CENTRE, Modifiers::NONE, command);
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(h.state().ui.gradient_picker.is_none(), "{command}: closed again");
    }
}

/// A 32-bit document was not measured: a group keeps opening nothing and the pasteboard keeps its colour menu, as
/// #12013 left them.
#[test]
fn an_unmeasured_bit_depth_keeps_the_earlier_behaviour() {
    let mut h = gradient_harness(false, |app| {
        app.run("image.mode.bits32", json!({})).unwrap();
        app.run("layer.new.group", json!({})).unwrap();
    });
    let p = screen_of(&h, CENTRE);
    right_click_at(&mut h, p, Modifiers::NONE);
    assert!(h.state().ui.gradient_picker.is_none(), "a group in 32 bit: no picker");
    let p = screen_of(&h, PASTEBOARD);
    right_click_at(&mut h, p, Modifiers::NONE);
    assert!(h.state().ui.gradient_picker.is_none() && pasteboard_menu_open(&h), "32 bit pasteboard: its colour menu");
}

#[test]
fn other_tools_keep_the_pasteboard_menu() {
    let mut h = harness(None);
    let p = screen_of(&h, PASTEBOARD);
    right_click_at(&mut h, p, Modifiers::NONE);
    assert!(pasteboard_menu_open(&h), "the Brush tool's pasteboard menu");
}
