//! #18144: Fixed Ratio and Fixed Size each keep their own Width and Height, so picking the other Style and back shows
//! the values entered before. A tool reset puts both back to 1 : 1 and 64 x 64 px. #33536: the Rectangular and the
//! Elliptical Marquee each keep their own Style, values and units.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::SavedPrefsExt as _;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::{MarqueeOptions, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

fn new_app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

/// The options bar of `tool` over a new document, with the marquee's Style and pair set to `style`, `w` and `h`.
fn bar(tool: Tool, style: &str, w: f32, h: f32) -> H {
    let mut app = new_app();
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.ui.tool = tool;
    let marquee = app.ui.tool_options.marquee_mut(tool).unwrap();
    (marquee.style, marquee.width, marquee.height) = (style.into(), w, h);
    let mut h = Harness::builder().with_size(vec2(1600.0, 480.0)).build_app(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// Picks `label` from the Style dropdown.
fn pick(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Style").click();
    h.run_steps(2);
    h.get_by_label(label).click();
    h.run_steps(3);
}

/// The stored pair and what the Width and Height fields show.
fn pair(h: &H) -> ([f32; 2], Vec<f64>) {
    let marquee = current(h);
    let shown = h.query_all_by_role(Role::SpinButton).filter_map(|n| n.accesskit_node().numeric_value()).collect();
    ([marquee.width, marquee.height], shown)
}

/// The options of the marquee that is the tool.
fn current(h: &H) -> &MarqueeOptions {
    let ui = &h.state().ui;
    ui.tool_options.marquee(ui.tool).unwrap()
}

/// A click on the canvas with the tool.
fn click(app: &mut PhotocraftApp) {
    for event in [ToolEvent::Down { x: 200.0, y: 20.0, pressure: 1.0 }, ToolEvent::Up { x: 200.0, y: 20.0 }] {
        tool_event(app, event, Modifiers::NONE);
    }
}

/// Types `text` over the Width or Height field, with no Enter.
fn type_side(h: &mut H, label: &str, text: &str) {
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label);
    h.query_all_by_role(Role::SpinButton).find(named).unwrap().click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
}

#[test]
fn a_ratio_and_a_size_come_back_after_the_other_styles() {
    let mut h = bar(Tool::RectMarquee, "fixedRatio", 3.0, 2.0);
    pick(&mut h, "Fixed Size");
    assert_eq!(pair(&h).0, [64.0, 64.0], "Fixed Size starts at 64 x 64 px");
    let marquee = h.state_mut().ui.tool_options.marquee_mut(Tool::RectMarquee).unwrap();
    (marquee.width, marquee.height) = (100.0, 50.0);
    pick(&mut h, "Fixed Ratio");
    let (stored, shown) = pair(&h);
    assert_eq!(stored, [3.0, 2.0], "the ratio entered before");
    assert!(shown.contains(&3.0) && shown.contains(&2.0), "the fields show it: {shown:?}");
    pick(&mut h, "Fixed Size");
    assert_eq!(pair(&h).0, [100.0, 50.0], "the size entered before");
    pick(&mut h, "Normal");
    pick(&mut h, "Fixed Size");
    assert_eq!(pair(&h).0, [100.0, 50.0], "Normal in between keeps it too");

    let ui = &mut h.state_mut().ui;
    ui.tool = Tool::EllipseMarquee;
    let ellipse = ui.tool_options.marquee_mut(Tool::EllipseMarquee).unwrap();
    (ellipse.style, ellipse.width, ellipse.height) = ("fixedSize".into(), 70.0, 90.0);
    h.run_steps(3);
    pick(&mut h, "Fixed Ratio");
    assert_eq!(pair(&h).0, [1.0, 1.0], "Fixed Ratio starts at 1 : 1");
}

/// The report's steps, both ways round: the size typed for one marquee is not the other's, not even while its field
/// is still being edited, and Reset Tool resets one of them.
#[test]
fn each_marquee_keeps_its_own_style_values_and_units() {
    for (first, other) in [(Tool::EllipseMarquee, Tool::RectMarquee), (Tool::RectMarquee, Tool::EllipseMarquee)] {
        let mut h = bar(first, "normal", 1.0, 1.0);
        pick(&mut h, "Fixed Size");
        type_side(&mut h, "Width", "100");
        h.key_press(Key::Enter);
        h.run_steps(2);
        type_side(&mut h, "Height", "2 in");
        h.key_press(Key::Enter);
        h.run_steps(2);
        let set = current(&h).clone();
        assert_eq!((set.style.as_str(), set.unit.as_str(), set.height_unit()), ("fixedSize", "pixels", "inches"), "{first:?}");
        assert_eq!((set.width, set.height), (100.0, 144.0), "2 in at the document's 72 ppi");
        click(h.state_mut());
        let bounds = h.state().session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
        assert_eq!((bounds.width(), bounds.height()), (100, 144), "a click with {first:?} selects its size");
        h.state_mut().run("select.deselect", json!({})).unwrap();

        h.state_mut().ui.tool = other;
        h.run_steps(3);
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Style").value().as_deref(), Some("Normal"), "{other:?}'s bar");
        click(h.state_mut());
        assert!(h.state().session.active().unwrap().doc.selection.is_none(), "a click with {other:?} selects nothing");

        // A Width still being typed when the tool changes never reaches the other tool.
        pick(&mut h, "Fixed Size");
        type_side(&mut h, "Width", "30");
        h.state_mut().ui.tool = first;
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(2);
        assert_eq!(*current(&h), set, "{first:?} has its own options again");

        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, crate::tools::tool_reset::RESET, json!({})).unwrap();
        assert_eq!(*current(&h), MarqueeOptions::default(), "Reset Tool puts {first:?} back to Normal, 1 : 1 and 64 x 64 px");
        h.state_mut().ui.tool = other;
        assert_eq!(current(&h).style, "fixedSize", "and leaves {other:?} alone");
    }
}

/// Settings and tool presets from when the marquees shared one set still load: settings into both, a preset into its
/// own tool. A value that doesn't read is left out alone.
#[test]
fn older_settings_reach_both_marquees_and_an_older_preset_its_own() {
    let mut session = photocraft_engine::Session::new();
    let old = json!({"marquee_style": "fixedSize", "marquee_width": 100.0, "marquee_height": 1e300, "marquee_unit": "mm"});
    session.load_prefs_json(&json!({"toolOptions": old}).to_string()).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    for tool in [Tool::RectMarquee, Tool::EllipseMarquee] {
        let marquee = app.ui.tool_options.marquee(tool).unwrap();
        assert_eq!((marquee.style.as_str(), marquee.width, marquee.height, marquee.height_unit()), ("fixedSize", 100.0, 1.0, "mm"), "{tool:?}");
    }

    let before = app.ui.tool_options.rect_marquee.clone();
    let options = json!({"toolOptions": {"marquee_style": "fixedRatio", "marquee_width": 3.0, "marquee_height": 2.0}});
    app.run("tool.presets.new", json!({"name": "Old", "tool": Tool::EllipseMarquee.id(), "options": options})).unwrap();
    assert!(crate::panels::preset_panels::tool_presets::select(&mut app, "Old"));
    let ellipse = &app.ui.tool_options.ellipse_marquee;
    assert_eq!((ellipse.style.as_str(), ellipse.width, ellipse.height), ("fixedRatio", 3.0, 2.0));
    assert_eq!(app.ui.tool_options.rect_marquee, before, "the preset is not the Rectangular Marquee's");
}

#[test]
fn ui_set_switches_style_like_the_dropdown() {
    let mut app = new_app();
    let ctx = app.ctx().clone();
    let mut set = |params: serde_json::Value| {
        let (req, _rx) = crate::control::ControlRequest::new("ui.set", params);
        match crate::control::handle(&mut app, &ctx, &req) {
            crate::control::Reply::Done(v) => assert_eq!(v["ok"], true, "{v}"),
            _ => panic!("expected an immediate reply"),
        }
        [&app.ui.tool_options.rect_marquee, &app.ui.tool_options.ellipse_marquee].map(|marquee| [marquee.width, marquee.height])
    };
    // With a tool that is no marquee, both take it.
    set(json!({"marqueeStyle": "fixedRatio", "marqueeSize": [3, 2]}));
    assert_eq!(set(json!({"marqueeStyle": "fixedSize"})), [[64.0, 64.0]; 2]);
    assert_eq!(set(json!({"marqueeStyle": "fixedRatio"})), [[3.0, 2.0]; 2]);
    assert_eq!(set(json!({"tool": "ellipse-marquee", "marqueeSize": [5, 4]})), [[3.0, 2.0], [5.0, 4.0]], "the picked marquee's alone");
}
